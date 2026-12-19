mod minecraft;

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use iroh::{
    Endpoint, EndpointAddr,
    endpoint::{
        AckFrequencyConfig, Connection, QuicTransportConfig, RecvStream, SendStream, VarInt,
        presets,
    },
};
use minecraft::LOOPBACK;
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

use crate::launcher::valid_username;

const ALPN: &[u8] = b"nebula-world/1";
const CODE_PREFIX: &str = "nebula1:";
const CHECK_INVITE: u8 = 1;
const JOIN_WORLD: u8 = 2;
const ACCEPTED: u8 = 1;
const REJECTED: u8 = 0;
const TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const WORLD_CHECK_INTERVAL: Duration = Duration::from_secs(5);
const WORLD_CHECK_TIMEOUT: Duration = Duration::from_secs(3);
const BRIDGE_BUF_SIZE: usize = 64 * 1024;
const MAX_PEERS: usize = 16;
const MAX_STREAMS: usize = 16;

/// QUIC transport configuration tuned for low-latency, jitter-resistant
/// Minecraft co-op tunneling across different networks and NATs.
fn world_transport_config() -> QuicTransportConfig {
    let mut ack = AckFrequencyConfig::default();
    // Acknowledge every other packet during bursts, within 3ms on sparse 20Hz game ticks,
    // and immediately on out-of-order packets for fast loss recovery.
    ack.ack_eliciting_threshold(VarInt::from_u32(1));
    ack.max_ack_delay(Some(Duration::from_millis(3)));
    ack.reordering_threshold(VarInt::from_u32(1));

    QuicTransportConfig::builder()
        .ack_frequency_config(Some(ack))
        .initial_rtt(Duration::from_millis(80))
        .stream_receive_window(VarInt::from_u32(4 * 1024 * 1024))
        .send_window(16 * 1024 * 1024)
        .keep_alive_interval(Duration::from_secs(4))
        .default_path_keep_alive_interval(Duration::from_secs(4))
        .default_path_max_idle_timeout(Duration::from_secs(15))
        .send_observed_address_reports(true)
        .receive_observed_address_reports(true)
        .build()
}
type Token = [u8; 32];
struct InviteEntry {
    name: String,
    created: Instant,
}
type Invites = Arc<RwLock<HashMap<Token, InviteEntry>>>;
type ActiveGuests = Arc<RwLock<HashMap<u64, ActiveGuestEntry>>>;
const MAX_TOKENS_PER_NAME: usize = 4;

struct ActiveGuestEntry {
    username: String,
    connection: Connection,
    connected_at: Instant,
}

/// Live connected guest tracked by the host tunnel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConnectedGuest {
    pub username: String,
    pub route: String,
    pub is_relay: bool,
    pub rtt_ms: Option<u64>,
    pub connected_secs: u64,
}

/// Host NAT/relay telemetry summary for diagnostics UI.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HostNetworkInfo {
    pub direct_addrs: usize,
    pub relay_count: usize,
    pub relayed_guests: usize,
    pub avg_rtt_ms: Option<u64>,
}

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
        let (invite, rest): (Self, &[u8]) =
            postcard::take_from_bytes(&bytes).context("This invite code is invalid.")?;
        ensure!(rest.is_empty(), "This invite code is invalid.");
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
    active_guests: ActiveGuests,
    locked: Arc<AtomicBool>,
    task: JoinHandle<()>,
    _stop: oneshot::Sender<()>,
}

impl Host {
    pub async fn start(port: u16) -> Result<Self> {
        let address = SocketAddr::from((LOOPBACK, port));
        check_world(address).await?;
        let endpoint = Endpoint::builder(presets::N0)
            .alpns(vec![ALPN.to_vec()])
            .transport_config(world_transport_config())
            .bind()
            .await
            .context("Could not start Nebula sharing.")?;
        // A direct address can work even if the public relay is unreachable.
        let _ = timeout(Duration::from_secs(4), endpoint.online()).await;
        Ok(Self::with_endpoint(endpoint, address))
    }

    fn with_endpoint(endpoint: Endpoint, address: SocketAddr) -> Self {
        let invites = Invites::default();
        let active_guests = ActiveGuests::default();
        let locked = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(accept_guests(
            endpoint.clone(),
            address,
            invites.clone(),
            active_guests.clone(),
            locked.clone(),
            stopped,
        ));
        Self {
            endpoint,
            invites,
            active_guests,
            locked,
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
        // Keep up to MAX_TOKENS_PER_NAME recent tokens for this username so re-inviting
        // doesn't break an in-flight connection holding the previous invite code.
        let mut same_user: Vec<(Token, Instant)> = invites
            .iter()
            .filter(|(_, entry)| entry.name.eq_ignore_ascii_case(name))
            .map(|(tok, entry)| (*tok, entry.created))
            .collect();
        if same_user.len() >= MAX_TOKENS_PER_NAME {
            same_user.sort_by_key(|(_, created)| *created);
            for (old_tok, _) in same_user
                .iter()
                .take(same_user.len() - (MAX_TOKENS_PER_NAME - 1))
            {
                invites.remove(old_tok);
            }
        }
        invites.insert(
            token,
            InviteEntry {
                name: name.to_owned(),
                created: Instant::now(),
            },
        );
        Ok(code)
    }

    pub fn revoke(&self, name: &str) {
        self.invites
            .write()
            .expect("invite list poisoned")
            .retain(|_, entry| !entry.name.eq_ignore_ascii_case(name));
    }

    /// Disconnect any active tunnel connections for `name` and revoke their invite.
    pub fn kick(&self, name: &str) -> usize {
        self.revoke(name);
        let removed: Vec<Connection> = {
            let mut guests = self.active_guests.write().expect("guest list poisoned");
            let ids: Vec<u64> = guests
                .iter()
                .filter(|(_, entry)| entry.username.eq_ignore_ascii_case(name))
                .map(|(id, _)| *id)
                .collect();
            ids.into_iter()
                .filter_map(|id| guests.remove(&id).map(|entry| entry.connection))
                .collect()
        };
        let count = removed.len();
        for conn in removed {
            conn.close(0_u32.into(), b"Kicked by host");
        }
        count
    }

    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    pub fn set_locked(&self, locked: bool) {
        self.locked.store(locked, Ordering::Relaxed);
    }

    pub fn connected_guests(&self) -> Vec<ConnectedGuest> {
        let mut guests = self.active_guests.write().expect("guest list poisoned");
        guests.retain(|_, entry| entry.connection.close_reason().is_none());
        let mut list: Vec<ConnectedGuest> = guests
            .values()
            .map(|entry| {
                let (route, is_relay, rtt_ms) = inspect_connection_route(&entry.connection);
                ConnectedGuest {
                    username: entry.username.clone(),
                    route,
                    is_relay,
                    rtt_ms,
                    connected_secs: entry.connected_at.elapsed().as_secs(),
                }
            })
            .collect();
        list.sort_by_key(|a| a.username.to_lowercase());
        list
    }

    pub fn network_info(&self, guests: &[ConnectedGuest]) -> HostNetworkInfo {
        let addr = self.endpoint.addr();
        let direct_addrs = addr.ip_addrs().count();
        let relay_count = addr.relay_urls().count();
        let relayed_guests = guests.iter().filter(|g| g.is_relay).count();
        let rtts: Vec<u64> = guests.iter().filter_map(|g| g.rtt_ms).collect();
        let avg_rtt_ms = if rtts.is_empty() {
            None
        } else {
            Some(rtts.iter().sum::<u64>() / rtts.len() as u64)
        };
        HostNetworkInfo {
            direct_addrs,
            relay_count,
            relayed_guests,
            avg_rtt_ms,
        }
    }

    pub fn connected_count(&self) -> usize {
        let mut guests = self.active_guests.write().expect("guest list poisoned");
        guests.retain(|_, entry| entry.connection.close_reason().is_none());
        guests.len()
    }

    pub fn invited_usernames(&self) -> Vec<String> {
        let invites = self.invites.read().expect("invite list poisoned");
        let mut names: Vec<String> = invites.values().map(|entry| entry.name.clone()).collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names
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
        let endpoint = Endpoint::builder(presets::N0)
            .transport_config(world_transport_config())
            .bind()
            .await
            .context("Could not start Nebula networking.")?;
        // Give relay & reflexive address discovery a brief warmup so WAN hole-punching
        // starts with valid candidates instead of racing initial connect.
        let _ = timeout(Duration::from_secs(2), endpoint.online()).await;
        Self::with_endpoint(endpoint, invite).await
    }

    async fn with_endpoint(endpoint: Endpoint, invite: Invite) -> Result<Self> {
        ensure!(
            invite.host.id != endpoint.id(),
            "Cannot join your own world invite."
        );
        let connection = timeout(CONNECT_TIMEOUT, endpoint.connect(invite.host, ALPN))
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
        format_connection_route(&self.connection)
    }
}

fn inspect_connection_route(connection: &Connection) -> (String, bool, Option<u64>) {
    let paths = connection.paths();
    match paths.iter().find(|path| path.is_selected()) {
        Some(path) => {
            let is_relay = path.remote_addr().is_relay();
            let route = if is_relay { "Relayed" } else { "Direct" };
            let rtt_ms = path.rtt().as_millis() as u64;
            (format!("{route} · {rtt_ms} ms"), is_relay, Some(rtt_ms))
        }
        None => ("Connecting".to_owned(), false, None),
    }
}

fn format_connection_route(connection: &Connection) -> String {
    inspect_connection_route(connection).0
}

impl Drop for Guest {
    fn drop(&mut self) {
        self.connection.close(0_u32.into(), b"Guest left");
        self.task.abort();
        let endpoint = self._endpoint.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                endpoint.close().await;
            });
        }
    }
}

async fn check_world(address: SocketAddr) -> Result<()> {
    timeout(WORLD_CHECK_TIMEOUT, TcpStream::connect(address))
        .await
        .context("The world did not respond.")?
        .context("Open your world to LAN with Nebula Companion and check the port.")?;
    Ok(())
}

static NEXT_GUEST_ID: AtomicU64 = AtomicU64::new(1);

struct GuestGuard {
    id: u64,
    active_guests: ActiveGuests,
}

impl Drop for GuestGuard {
    fn drop(&mut self) {
        if let Ok(mut guests) = self.active_guests.write() {
            guests.remove(&self.id);
        }
    }
}

async fn accept_guests(
    endpoint: Endpoint,
    address: SocketAddr,
    invites: Invites,
    active_guests: ActiveGuests,
    locked: Arc<AtomicBool>,
    mut stopped: oneshot::Receiver<()>,
) {
    let mut peers = JoinSet::new();
    let mut world_check = tokio::time::interval_at(
        tokio::time::Instant::now() + WORLD_CHECK_INTERVAL,
        WORLD_CHECK_INTERVAL,
    );
    // Avoid kicking all friends over a single transient JVM GC pause on the host.
    let mut missed_checks: u8 = 0;
    loop {
        tokio::select! {
            _ = &mut stopped => break,
            _ = world_check.tick() => {
                if check_world(address).await.is_err() {
                    missed_checks = missed_checks.saturating_add(1);
                    if missed_checks >= 2 {
                        break;
                    }
                } else {
                    missed_checks = 0;
                }
            }
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                if peers.len() >= MAX_PEERS {
                    incoming.refuse();
                    continue;
                }
                let invites = invites.clone();
                let active_guests = active_guests.clone();
                let locked = locked.clone();
                peers.spawn(async move {
                    if let Ok(Ok(connection)) = timeout(TIMEOUT, incoming).await {
                        serve_guest(connection, address, invites, active_guests, locked).await;
                    }
                });
            }
            _ = peers.join_next(), if !peers.is_empty() => {}
        }
    }
    peers.shutdown().await;
    endpoint.close().await;
}

async fn serve_guest(
    connection: Connection,
    address: SocketAddr,
    invites: Invites,
    active_guests: ActiveGuests,
    locked: Arc<AtomicBool>,
) {
    let Ok(Ok((send, recv))) = timeout(TIMEOUT, connection.accept_bi()).await else {
        return;
    };
    let username = match accept_stream(send, recv, address, &invites, &locked, false, None).await {
        Ok(Some(name)) => name,
        Ok(None) => {
            // Brief grace window for the guest to read REJECTED before freeing the slot.
            let _ = timeout(Duration::from_millis(500), connection.closed()).await;
            return;
        }
        Err(_) => return,
    };

    let guest_id = NEXT_GUEST_ID.fetch_add(1, Ordering::Relaxed);
    {
        // Re-check invite validity under lock so a concurrent kick() cannot lose the race.
        let still_invited = invites
            .read()
            .expect("invite list poisoned")
            .values()
            .any(|entry| entry.name.eq_ignore_ascii_case(&username));
        if !still_invited || locked.load(Ordering::Relaxed) {
            connection.close(0_u32.into(), b"Invite revoked");
            return;
        }
        if let Ok(mut guests) = active_guests.write() {
            guests.insert(
                guest_id,
                ActiveGuestEntry {
                    username: username.clone(),
                    connection: connection.clone(),
                    connected_at: Instant::now(),
                },
            );
        }
    }
    let _guard = GuestGuard {
        id: guest_id,
        active_guests,
    };

    let mut streams = JoinSet::new();
    loop {
        tokio::select! {
            _ = connection.closed() => break,
            stream = connection.accept_bi() => {
                let Ok((send, recv)) = stream else { break };
                if streams.len() >= MAX_STREAMS {
                    continue;
                }
                let invites = invites.clone();
                let locked = locked.clone();
                let expected = username.clone();
                streams.spawn(async move {
                    let _ = accept_stream(
                        send,
                        recv,
                        address,
                        &invites,
                        &locked,
                        true,
                        Some(&expected),
                    )
                    .await;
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
    locked: &AtomicBool,
    allow_game: bool,
    expected_name: Option<&str>,
) -> Result<Option<String>> {
    let mut header = [0; 33];
    timeout(TIMEOUT, recv.read_exact(&mut header)).await??;
    let (operation, token) = header.split_first().expect("fixed-size invite header");
    let name = invites
        .read()
        .expect("invite list poisoned")
        .get(token)
        .map(|entry| entry.name.clone());
    let Some(name) = name else {
        send.write_all(&[REJECTED]).await?;
        send.finish()?;
        return Ok(None);
    };
    if let Some(expected) = expected_name
        && !name.eq_ignore_ascii_case(expected)
    {
        send.write_all(&[REJECTED]).await?;
        send.finish()?;
        return Ok(None);
    }

    match *operation {
        CHECK_INVITE => {
            let response = if !locked.load(Ordering::Relaxed) && check_world(address).await.is_ok()
            {
                ACCEPTED
            } else {
                REJECTED
            };
            send.write_all(&[response]).await?;
            send.finish()?;
            Ok((response == ACCEPTED).then_some(name))
        }
        JOIN_WORLD if allow_game => {
            send.write_all(&[ACCEPTED]).await?;
            let prefix = timeout(TIMEOUT, minecraft::check_guest(&mut recv, &name)).await??;
            let mut game = timeout(TIMEOUT, TcpStream::connect(address)).await??;
            let _ = game.set_nodelay(true);
            game.write_all(&prefix).await?;
            bridge(game, send, recv).await?;
            Ok(Some(name))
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
                let _ = game.set_nodelay(true);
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

async fn copy_buffered<R, W>(reader: &mut R, writer: &mut W) -> std::io::Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; BRIDGE_BUF_SIZE];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        writer.write_all(&buf[..n]).await?;
    }
}

async fn bridge(game: TcpStream, mut send: SendStream, mut recv: RecvStream) -> Result<()> {
    let _ = game.set_nodelay(true);
    let (mut game_read, mut game_write) = game.into_split();
    tokio::try_join!(
        async {
            copy_buffered(&mut game_read, &mut send).await?;
            AsyncWriteExt::shutdown(&mut send).await
        },
        async {
            copy_buffered(&mut recv, &mut game_write).await?;
            game_write.shutdown().await
        }
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
