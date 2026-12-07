mod minecraft;

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, RwLock},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{
    Endpoint, EndpointAddr,
    endpoint::{Connection, RecvStream, SendStream, presets},
};
use minecraft::LOOPBACK;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{self, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::{interval, timeout},
};

use crate::launcher::valid_username;

const ALPN: &[u8] = b"nebula-world/1";
const CODE_PREFIX: &str = "nebula1:";
const CHECK_INVITE: u8 = 1;
const JOIN_WORLD: u8 = 2;
const ACCEPTED: u8 = 1;
const REJECTED: u8 = 0;
const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PEERS: usize = 16;
const MAX_STREAMS: usize = 4;
type Token = [u8; 32];
type Invites = Arc<RwLock<HashMap<Token, String>>>;

#[derive(Serialize, Deserialize)]
pub struct Invite {
    host: EndpointAddr,
    token: Token,
    name: String,
}

impl Invite {
    fn encode(&self) -> Result<String> {
        Ok(format!(
            "{CODE_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(postcard::to_allocvec(self)?)
        ))
    }

    pub fn parse(code: &str) -> Result<Self> {
        let code = code
            .trim()
            .strip_prefix(CODE_PREFIX)
            .context("Paste a Nebula invite code.")?;
        ensure!(code.len() <= 4096, "This invite code is too long.");
        let bytes = URL_SAFE_NO_PAD
            .decode(code)
            .context("This invite code is invalid.")?;
        let invite: Self = postcard::from_bytes(&bytes).context("This invite code is invalid.")?;
        ensure!(
            valid_username(&invite.name),
            "This invite has an invalid username."
        );
        Ok(invite)
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

pub struct Host {
    endpoint: Endpoint,
    invites: Invites,
    task: JoinHandle<()>,
    _stop: oneshot::Sender<()>,
}

impl Host {
    pub async fn start(port: u16) -> Result<Self> {
        let address = SocketAddr::from((LOOPBACK, port));
        check_world(address).await?;
        let endpoint = Endpoint::builder(presets::N0)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .context("Could not start Nebula sharing.")?;
        // A direct address can work even if the public relay is unreachable.
        let _ = timeout(Duration::from_secs(4), endpoint.online()).await;
        Ok(Self::with_endpoint(endpoint, address))
    }

    fn with_endpoint(endpoint: Endpoint, address: SocketAddr) -> Self {
        let invites = Invites::default();
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(accept_guests(
            endpoint.clone(),
            address,
            invites.clone(),
            stopped,
        ));
        Self {
            endpoint,
            invites,
            task,
            _stop: stop,
        }
    }

    pub fn make_invite(&self, name: &str) -> Result<String> {
        ensure!(
            valid_username(name),
            "This friend has an invalid Minecraft username."
        );
        let mut token = Token::default();
        getrandom::fill(&mut token)
            .map_err(|error| anyhow::anyhow!("Could not generate an invite. {error}"))?;
        let code = Invite {
            host: self.endpoint.addr(),
            token,
            name: name.to_owned(),
        }
        .encode()?;

        let mut invites = self.invites.write().expect("invite list poisoned");
        invites.retain(|_, invited| !invited.eq_ignore_ascii_case(name));
        invites.insert(token, name.to_owned());
        Ok(code)
    }

    pub fn revoke(&self, name: &str) {
        self.invites
            .write()
            .expect("invite list poisoned")
            .retain(|_, invited| !invited.eq_ignore_ascii_case(name));
    }

    pub fn world_closed(&self) -> bool {
        self.task.is_finished()
    }
}

pub struct Guest {
    connection: Connection,
    _endpoint: Endpoint,
    address: SocketAddr,
    task: JoinHandle<()>,
}

impl Guest {
    pub async fn connect(invite: Invite) -> Result<Self> {
        let endpoint = Endpoint::bind(presets::N0)
            .await
            .context("Could not start Nebula networking.")?;
        Self::with_endpoint(endpoint, invite).await
    }

    async fn with_endpoint(endpoint: Endpoint, invite: Invite) -> Result<Self> {
        let connection = timeout(TIMEOUT, endpoint.connect(invite.host, ALPN))
            .await
            .context("The host did not respond. Check that their world is still open.")?
            .context("Could not reach the host.")?;
        let (mut send, _) = timeout(
            TIMEOUT,
            authenticate(&connection, CHECK_INVITE, &invite.token),
        )
        .await
        .context("The host did not verify the invite in time.")??;
        send.finish()?;
        let listener = TcpListener::bind((LOOPBACK, 0)).await?;
        let address = listener.local_addr()?;
        let task = tokio::spawn(serve_local_game(listener, connection.clone(), invite.token));
        Ok(Self {
            connection,
            _endpoint: endpoint,
            address,
            task,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn is_closed(&self) -> bool {
        self.connection.close_reason().is_some()
    }

    pub fn connection_status(&self) -> String {
        if self.is_closed() {
            return "Disconnected from host".to_owned();
        }
        let paths = self.connection.paths();
        match paths.iter().find(|path| path.is_selected()) {
            Some(path) => {
                let route = if path.remote_addr().is_relay() {
                    "Relayed"
                } else {
                    "Direct"
                };
                format!("{route} · {} ms", path.rtt().as_millis())
            }
            None => "Connecting".to_owned(),
        }
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        self.connection.close(0_u32.into(), b"Guest left");
        self.task.abort();
    }
}

async fn check_world(address: SocketAddr) -> Result<()> {
    timeout(TIMEOUT, TcpStream::connect(address))
        .await
        .context("The world did not respond.")?
        .context("Open your world to LAN with Nebula Companion and check the port.")?;
    Ok(())
}

async fn accept_guests(
    endpoint: Endpoint,
    address: SocketAddr,
    invites: Invites,
    mut stopped: oneshot::Receiver<()>,
) {
    let mut peers = JoinSet::new();
    let mut world_check = interval(Duration::from_secs(3));
    loop {
        tokio::select! {
            _ = &mut stopped => break,
            _ = world_check.tick() => {
                if check_world(address).await.is_err() {
                    break;
                }
            }
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                if peers.len() >= MAX_PEERS {
                    incoming.refuse();
                    continue;
                }
                let invites = invites.clone();
                peers.spawn(async move {
                    if let Ok(Ok(connection)) = timeout(TIMEOUT, incoming).await {
                        serve_guest(connection, address, invites).await;
                    }
                });
            }
            _ = peers.join_next(), if !peers.is_empty() => {}
        }
    }
    peers.shutdown().await;
    endpoint.close().await;
}

async fn serve_guest(connection: Connection, address: SocketAddr, invites: Invites) {
    let Ok(Ok((send, recv))) = timeout(TIMEOUT, connection.accept_bi()).await else {
        return;
    };
    match accept_stream(send, recv, address, &invites, false).await {
        Ok(true) => {}
        Ok(false) => {
            // Keep the connection alive until the guest has received the rejection and left.
            let _ = timeout(TIMEOUT, connection.closed()).await;
            return;
        }
        Err(_) => return,
    }

    let mut streams = JoinSet::new();
    loop {
        tokio::select! {
            stream = connection.accept_bi() => {
                let Ok((send, recv)) = stream else { break };
                if streams.len() >= MAX_STREAMS {
                    continue;
                }
                let invites = invites.clone();
                streams.spawn(async move {
                    let _ = accept_stream(send, recv, address, &invites, true).await;
                });
            }
            _ = streams.join_next(), if !streams.is_empty() => {}
        }
    }
}

async fn accept_stream(
    mut send: SendStream,
    mut recv: RecvStream,
    address: SocketAddr,
    invites: &Invites,
    allow_game: bool,
) -> Result<bool> {
    let mut header = [0; 33];
    timeout(TIMEOUT, recv.read_exact(&mut header)).await??;
    let (operation, token) = header.split_first().expect("fixed-size invite header");
    let name = invites
        .read()
        .expect("invite list poisoned")
        .get(token)
        .cloned();
    let Some(name) = name else {
        send.write_all(&[REJECTED]).await?;
        send.finish()?;
        return Ok(false);
    };

    match *operation {
        CHECK_INVITE => {
            let response = if check_world(address).await.is_ok() {
                ACCEPTED
            } else {
                REJECTED
            };
            send.write_all(&[response]).await?;
            send.finish()?;
            Ok(response == ACCEPTED)
        }
        JOIN_WORLD if allow_game => {
            send.write_all(&[ACCEPTED]).await?;
            let prefix = timeout(TIMEOUT, minecraft::check_guest(&mut recv, &name)).await??;
            let mut game = timeout(TIMEOUT, TcpStream::connect(address)).await??;
            game.write_all(&prefix).await?;
            bridge(game, send, recv).await?;
            Ok(true)
        }
        _ => bail!("Unexpected invite operation"),
    }
}

async fn authenticate(
    connection: &Connection,
    operation: u8,
    token: &Token,
) -> Result<(SendStream, RecvStream)> {
    let (mut send, mut recv) = connection.open_bi().await?;
    let mut header = [0; 33];
    header[0] = operation;
    header[1..].copy_from_slice(token);
    send.write_all(&header).await?;
    ensure!(
        recv.read_u8().await? == ACCEPTED,
        "This invite is no longer valid or the host's world is closed. Ask the host for a new code."
    );
    Ok((send, recv))
}

async fn serve_local_game(listener: TcpListener, connection: Connection, token: Token) {
    let mut streams = JoinSet::new();
    loop {
        tokio::select! {
            _ = connection.closed() => break,
            local = listener.accept() => {
                let Ok((game, _)) = local else { break };
                if streams.len() >= MAX_STREAMS {
                    continue;
                }
                let connection = connection.clone();
                streams.spawn(async move {
                    if let Ok(Ok((send, recv))) =
                        timeout(TIMEOUT, authenticate(&connection, JOIN_WORLD, &token)).await
                    {
                        let _ = bridge(game, send, recv).await;
                    }
                });
            }
            _ = streams.join_next(), if !streams.is_empty() => {}
        }
    }
}

async fn bridge(game: TcpStream, mut send: SendStream, mut recv: RecvStream) -> Result<()> {
    game.set_nodelay(true)?;
    let (mut game_read, mut game_write) = game.into_split();
    tokio::try_join!(
        async {
            io::copy(&mut game_read, &mut send).await?;
            AsyncWriteExt::shutdown(&mut send).await
        },
        async {
            io::copy(&mut recv, &mut game_write).await?;
            game_write.shutdown().await
        }
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
