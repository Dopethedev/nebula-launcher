//! Iroh protocol for Nebula Friends. No server; a persistent `Endpoint` with
//! `nebula-friends/1`. Messages are postcard-encoded; every message is framed
//! with a 4-byte big-endian length. Friend requests, chat, presence, and world
//! invites travel directly between launchers (relay fallback via Iroh).

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint, EndpointAddr, SecretKey,
    endpoint::{Connection, RecvStream, SendStream, presets},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use tokio::sync::mpsc;

use super::model::{FriendsData, Presence};

pub const FRIEND_ALPN: &[u8] = b"nebula-friends/1";
const MAX_MESSAGE: usize = 72 * 1024;
const MAX_CONCURRENT_FRIEND_CONNS: usize = 64;
const MAX_STREAMS_PER_CONN: usize = 8;
const MAX_CHAT_TEXT_BYTES: usize = 4096;
const MAX_CHAT_HISTORY: usize = 1000;
const MAX_TRACKED_RATE_PEERS: usize = 512;
const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum FriendMsg {
    /// "Add me as a friend" request.
    Request { name: String, mc_username: String },
    /// Accept an incoming request.
    Accept { name: String, mc_username: String },
    /// Decline an incoming request.
    Decline,
    /// Presence query.
    PresenceQuery,
    /// Presence response.
    Presence {
        online: bool,
        in_game: bool,
        name: String,
    },
    /// Chat message.
    Chat { text: String, unix: u64 },
    /// Chat ack (receiver got it).
    ChatAck { unix: u64 },
    /// Typing indicator.
    Typing,
    /// "Invite to my world": a Nebula world invite code (`nebula1:...`).
    WorldInvite {
        code: String,
        name: String,
        world: String,
    },
    /// Host stopped sharing or revoked this friend's world invite.
    WorldInviteRevoked,
    /// Optional rich setup metadata for smart invite matching / mod sync (`v0.1.7+`).
    WorldInviteMeta(InviteSetupInfo),
    /// Peer's offline custom skin PNG (`v0.1.7+`), visible in-game to friends.
    ProfileSkin {
        mc_username: String,
        slim: bool,
        png_bytes: Vec<u8>,
    },
    /// Request a missing local non-Modrinth `.jar` mod from an inviting friend (`v0.1.11+`).
    ModFileRequest { filename: String },
    /// Chunked response for `ModFileRequest` (chunk size capped below `MAX_MESSAGE`).
    ModFileChunk {
        ok: bool,
        sha512: String,
        total_size: u64,
        data: Vec<u8>,
        error: String,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct InviteSetupInfo {
    pub mc_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub pack_name: Option<String>,
    pub pack_project_id: Option<String>,
    pub pack_version_id: Option<String>,
    pub mod_count: u32,
    pub setup_json: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: u64,
    pub peer: String,
    pub from_me: bool,
    pub text: String,
    pub unix: u64,
}

/// Events surfaced to the UI.
#[derive(Clone, Debug)]
pub enum FriendEvent {
    RequestAdded {
        name: String,
    },
    RequestAccepted {
        name: String,
    },
    RequestDeclined,
    Chat {
        peer: String,
        message: ChatMessage,
    },
    Typing {
        peer: String,
    },
    PresenceChanged,
    WorldInvite {
        peer: String,
        name: String,
        world: String,
        code: String,
        unix: u64,
    },
    WorldInviteMeta {
        peer: String,
        setup: InviteSetupInfo,
    },
    WorldInviteRevoked {
        peer: String,
    },
    SkinReceived {
        peer: String,
        mc_username: String,
        slim: bool,
        png_bytes: Vec<u8>,
    },
}

#[derive(Clone, Default)]
struct ChatStore {
    messages: std::collections::HashMap<String, Vec<ChatMessage>>,
    unread: std::collections::HashMap<String, usize>,
    next_id: u64,
}

impl ChatStore {
    fn load(directory: &std::path::Path) -> Self {
        let mut store = Self::default();
        let chats_dir = directory.join("chats");
        if let Ok(entries) = std::fs::read_dir(&chats_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(messages) = serde_json::from_str::<Vec<ChatMessage>>(&text) else {
                    continue;
                };
                let peer = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_owned();
                store.next_id = store.next_id.max(
                    messages
                        .iter()
                        .map(|m| m.id.saturating_add(1))
                        .max()
                        .unwrap_or(0),
                );
                store.messages.insert(peer, messages);
            }
        }
        store
    }

    fn persist_peer(directory: &std::path::Path, peer: &str, messages: &[ChatMessage]) {
        static CHAT_LOCK: Mutex<()> = Mutex::new(());

        let _guard = CHAT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let chats_dir = directory.join("chats");
        let _ = std::fs::create_dir_all(&chats_dir);
        if let Ok(json) = serde_json::to_string_pretty(messages) {
            let safe = safe_peer_file(peer);
            if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&chats_dir)
                && std::io::Write::write_all(&mut tmp, json.as_bytes()).is_ok()
                && std::io::Write::flush(&mut tmp).is_ok()
            {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(
                        tmp.path(),
                        std::fs::Permissions::from_mode(0o600),
                    );
                }
                let _ = tmp.persist(chats_dir.join(format!("{safe}.json")));
            }
        }
    }
}

fn safe_peer_file(peer: &str) -> String {
    peer.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Shared friends runtime.
pub struct FriendsService {
    pub endpoint: Endpoint,
    pub data: Arc<RwLock<FriendsData>>,
    chats: Arc<RwLock<ChatStore>>,
    directory: PathBuf,
    own_name: Arc<RwLock<String>>,
    in_game: Arc<RwLock<bool>>,
    active_mods_dir: Arc<RwLock<Option<PathBuf>>>,
    invited_peers: Arc<RwLock<HashSet<String>>>,
    persist_lock: Arc<Mutex<()>>,
    invite_send_lock: Arc<tokio::sync::Mutex<()>>,
    shutdown: tokio::sync::watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
    presence: tokio::task::JoinHandle<()>,
}

impl FriendsService {
    pub async fn start(
        secret_key: SecretKey,
        directory: PathBuf,
        own_name: String,
    ) -> Result<(Self, mpsc::UnboundedReceiver<FriendEvent>)> {
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(secret_key)
            .alpns(vec![FRIEND_ALPN.to_vec()])
            .bind()
            .await
            .context("Could not start Nebula friends networking.")?;
        Self::start_with_endpoint(endpoint, directory, own_name).await
    }

    /// Build a service on an existing `Endpoint` (used by tests / custom setups).
    pub async fn start_with_endpoint(
        endpoint: Endpoint,
        directory: PathBuf,
        own_name: String,
    ) -> Result<(Self, mpsc::UnboundedReceiver<FriendEvent>)> {
        let data = Arc::new(RwLock::new(FriendsData::load(&directory)));
        let (events, receiver) = mpsc::unbounded_channel();
        let (shutdown, shutdown_rx) = tokio::sync::watch::channel(false);
        let persist_lock = Arc::new(Mutex::new(()));
        let active_mods_dir = Arc::new(RwLock::new(None));
        let invited_peers = Arc::new(RwLock::new(HashSet::new()));
        let service_state = ServiceState {
            endpoint: endpoint.clone(),
            data: data.clone(),
            chats: Arc::new(RwLock::new(ChatStore::load(&directory))),
            directory: directory.clone(),
            own_name: Arc::new(RwLock::new(own_name.clone())),
            in_game: Arc::new(RwLock::new(false)),
            active_mods_dir: active_mods_dir.clone(),
            invited_peers: invited_peers.clone(),
            rate_limiter: PeerRateLimiter::default(),
            persist_lock: persist_lock.clone(),
            shutdown: shutdown_rx.clone(),
            events: events.clone(),
        };
        let state_for_task = service_state.clone();
        let task = tokio::spawn(async move { serve(state_for_task).await });
        let presence = tokio::spawn(presence_loop(
            endpoint.clone(),
            data.clone(),
            service_state.in_game.clone(),
            shutdown_rx,
            events.clone(),
        ));
        let service = Self {
            endpoint,
            data,
            chats: service_state.chats.clone(),
            directory,
            own_name: service_state.own_name.clone(),
            in_game: service_state.in_game.clone(),
            active_mods_dir,
            invited_peers,
            persist_lock,
            invite_send_lock: Arc::new(tokio::sync::Mutex::new(())),
            shutdown,
            task,
            presence,
        };
        Ok((service, receiver))
    }

    pub fn id_string(&self) -> String {
        self.endpoint.id().to_string()
    }

    pub fn my_addr(&self) -> EndpointAddr {
        self.endpoint.addr()
    }

    pub fn set_own_name(&self, name: &str) {
        *self.own_name.write().expect("name poisoned") = name.to_owned();
    }

    pub fn set_in_game(&self, in_game: bool) {
        *self.in_game.write().expect("in_game poisoned") = in_game;
    }

    fn persist(&self) {
        let _guard = self.persist_lock.lock().unwrap_or_else(|e| e.into_inner());
        let data = self.data.read().expect("friends poisoned").clone();
        let _ = data.save(&self.directory);
    }

    /// Build a `nebula-friend1:` invite for adding us.
    pub fn friend_invite(&self, name: &str) -> Result<String> {
        super::invite::FriendInvite {
            host: self.my_addr(),
            name: name.to_owned(),
        }
        .encode()
    }

    /// Add a friend locally AND send them a request over Iroh.
    pub async fn add_friend(&self, id: &str, name: &str, mc_username: &str) -> Result<()> {
        let invite = super::invite::FriendInvite::parse(id)?;
        let id_string = invite.id_string();
        if id_string == self.id_string() {
            anyhow::bail!("You cannot add yourself as a friend.");
        }
        let mc = if mc_username.trim().is_empty() {
            if invite.name == "Friend" {
                String::new()
            } else {
                invite.name.clone()
            }
        } else {
            mc_username.trim().to_owned()
        };
        let display = if invite.name != "Friend" {
            invite.name.clone()
        } else if !name.trim().is_empty() && name.trim() != "Friend" {
            name.trim().to_owned()
        } else if !mc.is_empty() {
            mc.clone()
        } else {
            crate::truncate_id(&id_string)
        };
        let now = unix_now();
        {
            let mut data = self.data.write().expect("friends poisoned");
            let _ = data.add_friend(&id_string, &display, &mc, now);
            data.add_outgoing(&id_string, &display, &mc);
        }
        self.persist();
        // best-effort send request; if offline, friend still added locally
        let my_name = self.own_name.read().expect("name poisoned").clone();
        let my_mc = my_name.clone();
        let _ = send_to(
            &self.endpoint,
            invite.host,
            FriendMsg::Request {
                name: my_name,
                mc_username: my_mc,
            },
        )
        .await;
        Ok(())
    }

    /// Accept an incoming request (adds friend + notifies them).
    pub async fn accept(&self, id: &str) -> Result<()> {
        let now = unix_now();
        {
            let mut data = self.data.write().expect("friends poisoned");
            data.accept(id, now)?;
        }
        self.persist();
        let my_name = self.own_name.read().expect("name poisoned").clone();
        let my_mc = self.own_name.read().expect("name poisoned").clone();
        if let Ok(parsed) = id.parse::<iroh::EndpointId>() {
            let _ = send_to(
                &self.endpoint,
                EndpointAddr::new(parsed),
                FriendMsg::Accept {
                    name: my_name,
                    mc_username: my_mc,
                },
            )
            .await;
        }
        Ok(())
    }

    /// Decline an incoming request + notify them.
    pub async fn decline(&self, id: &str) -> Result<()> {
        {
            let mut data = self.data.write().expect("friends poisoned");
            data.decline(id);
        }
        self.persist();
        if let Ok(parsed) = id.parse::<iroh::EndpointId>() {
            let _ = send_to(
                &self.endpoint,
                EndpointAddr::new(parsed),
                FriendMsg::Decline,
            )
            .await;
        }
        Ok(())
    }

    /// Notify a friend we are typing.
    pub async fn send_typing(&self, id: &str) {
        if let Ok(parsed) = id.parse::<iroh::EndpointId>() {
            let _ = send_to(&self.endpoint, EndpointAddr::new(parsed), FriendMsg::Typing).await;
        }
    }

    /// Send a chat message to a friend.
    pub async fn send_chat(&self, id: &str, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        ensure!(
            text.len() <= MAX_CHAT_TEXT_BYTES,
            "Message is too long (max {MAX_CHAT_TEXT_BYTES} bytes)."
        );
        let parsed = id
            .parse::<iroh::EndpointId>()
            .context("Invalid friend id.")?;
        let unix = unix_now();
        let reply = send_to(
            &self.endpoint,
            EndpointAddr::new(parsed),
            FriendMsg::Chat {
                text: text.to_owned(),
                unix,
            },
        )
        .await?;
        ensure!(
            matches!(reply, Some(FriendMsg::ChatAck { .. })),
            "Message was not acknowledged by your friend."
        );
        self.record_chat(id, true, text, unix);
        Ok(())
    }

    fn record_chat(&self, peer: &str, from_me: bool, text: &str, unix: u64) -> ChatMessage {
        let mut chats = self.chats.write().expect("chats poisoned");
        let id = chats.next_id;
        chats.next_id = chats.next_id.saturating_add(1);
        let message = ChatMessage {
            id,
            peer: peer.to_owned(),
            from_me,
            text: text.to_owned(),
            unix,
        };
        let entry = chats.messages.entry(peer.to_owned()).or_default();
        entry.push(message.clone());
        if entry.len() > MAX_CHAT_HISTORY {
            let excess = entry.len() - MAX_CHAT_HISTORY;
            entry.drain(..excess);
        }
        if !from_me {
            *chats.unread.entry(peer.to_owned()).or_default() += 1;
        }
        let peer_key = peer.to_owned();
        let peer_messages = chats.messages.get(&peer_key).cloned().unwrap_or_default();
        drop(chats);
        ChatStore::persist_peer(&self.directory, &peer_key, &peer_messages);
        message
    }

    pub fn messages(&self, peer: &str) -> Vec<ChatMessage> {
        self.chats
            .read()
            .expect("chats poisoned")
            .messages
            .get(peer)
            .cloned()
            .unwrap_or_default()
    }

    pub fn unread(&self, peer: &str) -> usize {
        self.chats
            .read()
            .expect("chats poisoned")
            .unread
            .get(peer)
            .copied()
            .unwrap_or(0)
    }

    pub fn total_unread(&self) -> usize {
        self.chats
            .read()
            .expect("chats poisoned")
            .unread
            .values()
            .sum()
    }

    pub fn mark_read(&self, peer: &str) {
        self.chats
            .write()
            .expect("chats poisoned")
            .unread
            .insert(peer.to_owned(), 0);
    }

    /// Send "Invite to my world" followed by optional setup metadata (version/loader/mods).
    pub async fn send_world_invite_with_meta(
        &self,
        id: &str,
        code: &str,
        my_name: &str,
        world: &str,
        meta: Option<InviteSetupInfo>,
    ) -> Result<()> {
        let _guard = self.invite_send_lock.lock().await;
        let parsed = id
            .parse::<iroh::EndpointId>()
            .context("Invalid friend id.")?;
        let addr = EndpointAddr::new(parsed);
        send_to(
            &self.endpoint,
            addr.clone(),
            FriendMsg::WorldInvite {
                code: code.to_owned(),
                name: my_name.to_owned(),
                world: world.to_owned(),
            },
        )
        .await?;
        if let Some(info) = meta {
            // Best-effort: older peers ignore unknown trailing variant #10.
            let _ = send_to(&self.endpoint, addr, FriendMsg::WorldInviteMeta(info)).await;
        }
        Ok(())
    }

    /// Notify a friend that their world invite was revoked or sharing stopped.
    pub async fn send_world_invite_revoked(&self, id: &str) -> Result<()> {
        let parsed = id
            .parse::<iroh::EndpointId>()
            .context("Invalid friend id.")?;
        send_to(
            &self.endpoint,
            EndpointAddr::new(parsed),
            FriendMsg::WorldInviteRevoked,
        )
        .await?;
        Ok(())
    }

    /// Update the active setup's `mods/` directory so invited friends can
    /// pull local non-Modrinth JARs over P2P.
    pub fn set_active_mods_dir(&self, dir: Option<PathBuf>) {
        *self.active_mods_dir.write().expect("mods_dir poisoned") = dir;
    }

    /// Update the set of peers currently holding an active world invite from us.
    pub fn set_invited_peers(&self, peers: &HashSet<String>) {
        *self.invited_peers.write().expect("invited_peers poisoned") = peers.clone();
    }

    /// Download a local non-Modrinth `.jar` mod directly from an inviting friend.
    pub async fn request_mod_file(
        &self,
        peer_id: &str,
        filename: &str,
        destination: &Path,
    ) -> Result<()> {
        let parsed = peer_id
            .parse::<iroh::EndpointId>()
            .context("Invalid friend id.")?;
        download_mod_from_endpoint(
            &self.endpoint,
            EndpointAddr::new(parsed),
            filename,
            destination,
        )
        .await
    }

    /// Best-effort sync of our custom offline skin PNG to a friend.
    pub async fn send_profile_skin(
        &self,
        id: &str,
        mc_username: &str,
        slim: bool,
        png_bytes: Vec<u8>,
    ) {
        if png_bytes.len() > crate::skin::MAX_SHARED_SKIN_BYTES {
            return;
        }
        if let Ok(parsed) = id.parse::<iroh::EndpointId>() {
            let _ = send_to(
                &self.endpoint,
                EndpointAddr::new(parsed),
                FriendMsg::ProfileSkin {
                    mc_username: mc_username.to_owned(),
                    slim,
                    png_bytes,
                },
            )
            .await;
        }
    }
}

impl Drop for FriendsService {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        self.task.abort();
        self.presence.abort();
        let endpoint = self.endpoint.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                endpoint.close().await;
            });
        }
    }
}

#[derive(Clone, Default)]
struct PeerRateLimiter {
    friend_hits: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
    stranger_hits: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

impl PeerRateLimiter {
    fn allow_map(
        map: &Mutex<HashMap<String, VecDeque<Instant>>>,
        peer_id: &str,
        max_hits: usize,
        window: Duration,
    ) -> bool {
        let now = Instant::now();
        let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_TRACKED_RATE_PEERS && !guard.contains_key(peer_id) {
            guard.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) < window));
            if guard.len() >= MAX_TRACKED_RATE_PEERS {
                return false;
            }
        }
        let queue = guard.entry(peer_id.to_owned()).or_default();
        while queue
            .front()
            .is_some_and(|t| now.duration_since(*t) >= window)
        {
            queue.pop_front();
        }
        if queue.len() >= max_hits {
            return false;
        }
        queue.push_back(now);
        true
    }

    fn allow_friend(&self, peer_id: &str, max_hits: usize, window: Duration) -> bool {
        Self::allow_map(&self.friend_hits, peer_id, max_hits, window)
    }

    fn allow_stranger(&self, peer_id: &str, max_hits: usize, window: Duration) -> bool {
        Self::allow_map(&self.stranger_hits, peer_id, max_hits, window)
    }
}

#[derive(Clone)]
struct ServiceState {
    endpoint: Endpoint,
    data: Arc<RwLock<FriendsData>>,
    chats: Arc<RwLock<ChatStore>>,
    directory: PathBuf,
    own_name: Arc<RwLock<String>>,
    in_game: Arc<RwLock<bool>>,
    active_mods_dir: Arc<RwLock<Option<PathBuf>>>,
    invited_peers: Arc<RwLock<HashSet<String>>>,
    rate_limiter: PeerRateLimiter,
    persist_lock: Arc<Mutex<()>>,
    shutdown: tokio::sync::watch::Receiver<bool>,
    events: mpsc::UnboundedSender<FriendEvent>,
}

async fn serve(mut state: ServiceState) {
    const MAX_CONNS_PER_PEER: usize = 4;
    let conn_limit = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_FRIEND_CONNS));
    let peer_conns: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));
    loop {
        tokio::select! {
            _ = state.shutdown.changed() => {
                if *state.shutdown.borrow() {
                    break;
                }
            }
            incoming = state.endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                let Ok(permit) = conn_limit.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let state = state.clone();
                let peer_conns = peer_conns.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    if let Ok(Ok(connection)) = tokio::time::timeout(TIMEOUT, incoming).await {
                        let peer_key = connection.remote_id().to_string();
                        {
                            let mut counts = peer_conns.lock().unwrap_or_else(|e| e.into_inner());
                            let count = counts.entry(peer_key.clone()).or_default();
                            if *count >= MAX_CONNS_PER_PEER {
                                connection.close(0u32.into(), b"Too many connections");
                                return;
                            }
                            *count += 1;
                        }
                        let _ = handle_connection(connection, state).await;
                        let mut counts = peer_conns.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(count) = counts.get_mut(&peer_key) {
                            *count = count.saturating_sub(1);
                            if *count == 0 {
                                counts.remove(&peer_key);
                            }
                        }
                    }
                });
            }
        }
    }
}

async fn handle_connection(connection: Connection, mut state: ServiceState) -> Result<()> {
    let peer_id = connection.remote_id().to_string();
    let stream_limit = Arc::new(tokio::sync::Semaphore::new(MAX_STREAMS_PER_CONN));
    // Hold connection open, serve streams until closed, idle, or shutdown.
    const CONN_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
    loop {
        tokio::select! {
            _ = state.shutdown.changed() => {
                if *state.shutdown.borrow() {
                    connection.close(0u32.into(), b"Friends disabled");
                    break;
                }
            }
            _ = tokio::time::sleep(CONN_IDLE_TIMEOUT) => {
                break;
            }
            stream = connection.accept_bi() => {
                let Ok((send, recv)) = stream else { break };
                let Ok(permit) = stream_limit.clone().try_acquire_owned() else {
                    continue;
                };
                let state = state.clone();
                let peer_id = peer_id.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ = handle_stream(send, recv, state, peer_id).await;
                });
            }
        }
    }
    Ok(())
}

async fn handle_stream(
    mut send: SendStream,
    mut recv: RecvStream,
    state: ServiceState,
    peer_id: String,
) -> Result<()> {
    // Bound the wait for a complete framed message so a slow/garbage peer can't
    // hold a task (and its connection) open indefinitely.
    let message = match tokio::time::timeout(TIMEOUT, read_message(&mut recv)).await {
        Ok(Ok(message)) => message,
        Ok(Err(error)) => return Err(error),
        Err(_) => anyhow::bail!("timed out waiting for message"),
    };
    let is_known_friend = state
        .data
        .read()
        .expect("friends poisoned")
        .is_friend(&peer_id);
    if is_known_friend {
        ensure!(
            state
                .rate_limiter
                .allow_friend(&peer_id, 60, Duration::from_secs(10)),
            "Friend rate limit exceeded"
        );
    } else {
        ensure!(
            state
                .rate_limiter
                .allow_stranger(&peer_id, 6, Duration::from_secs(60)),
            "Peer rate limit exceeded"
        );
    }
    let response: Option<FriendMsg> = match message {
        FriendMsg::Request { name, mc_username } => {
            let added = {
                let _persist = state.persist_lock.lock().unwrap_or_else(|e| e.into_inner());
                let added = {
                    let mut data = state.data.write().expect("friends poisoned");
                    let own = state.endpoint.id().to_string();
                    data.add_incoming(&peer_id, &name, &mc_username, &own)
                };
                if added {
                    let snapshot = state.data.read().expect("friends poisoned").clone();
                    let _ = snapshot.save(&state.directory);
                }
                added
            };
            if added {
                let _ = state.events.send(FriendEvent::RequestAdded {
                    name: crate::friends::model::clean_name(&name),
                });
            }
            None
        }
        FriendMsg::Accept { name, mc_username } => {
            let authorized = {
                let _persist = state.persist_lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut data = state.data.write().expect("friends poisoned");
                let allowed = data.has_outgoing(&peer_id) || data.is_friend(&peer_id);
                if allowed {
                    let now = unix_now();
                    let placeholder = crate::truncate_id(&peer_id);
                    let mut changed = data
                        .add_friend(&peer_id, &name, &mc_username, now)
                        .unwrap_or(false);
                    changed |=
                        data.update_friend_identity(&peer_id, &name, &mc_username, &placeholder);
                    if data.has_outgoing(&peer_id) {
                        data.outgoing.retain(|r| r.id != peer_id);
                        changed = true;
                    }
                    if changed {
                        let snapshot = data.clone();
                        drop(data);
                        let _ = snapshot.save(&state.directory);
                    }
                }
                allowed
            };
            if authorized {
                let _ = state.events.send(FriendEvent::RequestAccepted {
                    name: crate::friends::model::clean_name(&name),
                });
            }
            None
        }
        FriendMsg::Decline => {
            let authorized = {
                let _persist = state.persist_lock.lock().unwrap_or_else(|e| e.into_inner());
                let mut data = state.data.write().expect("friends poisoned");
                let allowed = data.has_outgoing(&peer_id) || data.is_friend(&peer_id);
                if allowed && data.has_outgoing(&peer_id) {
                    data.outgoing.retain(|r| r.id != peer_id);
                    let snapshot = data.clone();
                    drop(data);
                    let _ = snapshot.save(&state.directory);
                }
                allowed
            };
            if authorized {
                let _ = state.events.send(FriendEvent::RequestDeclined);
            }
            None
        }
        FriendMsg::PresenceQuery => {
            let is_friend = state
                .data
                .read()
                .expect("friends poisoned")
                .is_friend(&peer_id);
            if !is_friend {
                None
            } else {
                let name = state.own_name.read().expect("name poisoned").clone();
                let in_game = *state.in_game.read().expect("in_game poisoned");
                Some(FriendMsg::Presence {
                    online: true,
                    in_game,
                    name,
                })
            }
        }
        FriendMsg::Typing => {
            if state
                .data
                .read()
                .expect("friends poisoned")
                .is_friend(&peer_id)
            {
                let _ = state.events.send(FriendEvent::Typing {
                    peer: peer_id.clone(),
                });
            }
            None
        }
        FriendMsg::Chat { text, unix } => {
            if !state
                .data
                .read()
                .expect("friends poisoned")
                .is_friend(&peer_id)
                || text.trim().is_empty()
                || text.len() > MAX_CHAT_TEXT_BYTES
            {
                None
            } else {
                // store + notify; ack
                let mut chats = state.chats.write().expect("chats poisoned");
                let id = chats.next_id;
                chats.next_id = chats.next_id.saturating_add(1);
                let message = ChatMessage {
                    id,
                    peer: peer_id.clone(),
                    from_me: false,
                    text: text.clone(),
                    unix,
                };
                let peer_messages = {
                    let entry = chats.messages.entry(peer_id.clone()).or_default();
                    entry.push(message.clone());
                    if entry.len() > MAX_CHAT_HISTORY {
                        let excess = entry.len() - MAX_CHAT_HISTORY;
                        entry.drain(..excess);
                    }
                    entry.clone()
                };
                *chats.unread.entry(peer_id.clone()).or_default() += 1;
                drop(chats);
                ChatStore::persist_peer(&state.directory, &peer_id, &peer_messages);
                let _ = state.events.send(FriendEvent::Chat {
                    peer: peer_id.clone(),
                    message,
                });
                Some(FriendMsg::ChatAck { unix })
            }
        }
        FriendMsg::WorldInvite { code, name, world } => {
            let valid_invite = crate::worlds::Invite::parse(&code).is_ok()
                && !name.trim().is_empty()
                && name.len() <= 128
                && !world.trim().is_empty()
                && world.len() <= 128;
            let is_friend = if valid_invite {
                let mut data = state.data.write().expect("friends poisoned");
                if let Some(friend) = data.friends.iter_mut().find(|f| f.id == peer_id) {
                    friend.presence = Presence::InGame;
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if is_friend {
                let _ = state.events.send(FriendEvent::WorldInvite {
                    peer: peer_id,
                    name,
                    world,
                    code,
                    unix: unix_now(),
                });
            }
            None
        }
        FriendMsg::WorldInviteRevoked => {
            if state
                .data
                .read()
                .expect("friends poisoned")
                .is_friend(&peer_id)
            {
                let _ = state
                    .events
                    .send(FriendEvent::WorldInviteRevoked { peer: peer_id });
            }
            None
        }
        FriendMsg::WorldInviteMeta(setup) => {
            if state
                .data
                .read()
                .expect("friends poisoned")
                .is_friend(&peer_id)
                && is_valid_invite_meta(&setup)
            {
                let _ = state.events.send(FriendEvent::WorldInviteMeta {
                    peer: peer_id,
                    setup,
                });
            }
            None
        }
        FriendMsg::ProfileSkin {
            mc_username,
            slim,
            png_bytes,
        } => {
            let trimmed_mc = mc_username.trim();
            let own_name = state.own_name.read().expect("name poisoned").clone();
            let allowed_user = {
                let data = state.data.read().expect("friends poisoned");
                data.is_friend(&peer_id)
                    && !trimmed_mc.is_empty()
                    && !trimmed_mc.eq_ignore_ascii_case(own_name.trim())
                    && !data.friends.iter().any(|f| {
                        f.id != peer_id
                            && !f.mc_username.trim().is_empty()
                            && f.mc_username.trim().eq_ignore_ascii_case(trimmed_mc)
                    })
            };
            if allowed_user
                && png_bytes.len() <= crate::skin::MAX_SHARED_SKIN_BYTES
                && crate::launcher::valid_username(trimmed_mc)
                && crate::skin::validate_skin_png_bytes(&png_bytes).is_ok()
            {
                let _ = state.events.send(FriendEvent::SkinReceived {
                    peer: peer_id,
                    mc_username: trimmed_mc.to_owned(),
                    slim,
                    png_bytes,
                });
            }
            None
        }
        FriendMsg::ModFileRequest { filename } => {
            stream_local_mod(&mut send, &state, &peer_id, &filename).await?;
            let _ = send.finish();
            return Ok(());
        }
        // responses arriving on a spawned stream are ignored here
        _ => None,
    };
    if let Some(response) = response {
        tokio::time::timeout(TIMEOUT, write_message(&mut send, &response))
            .await
            .context("Timed out sending friend response.")??;
    }
    let _ = send.finish();
    Ok(())
}

async fn send_to(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    message: FriendMsg,
) -> Result<Option<FriendMsg>> {
    // Bound the entire round-trip; `connect` has its own timeout but stream
    // setup, the write, and response read could otherwise stall.
    tokio::time::timeout(TIMEOUT, send_to_inner(endpoint, addr, message))
        .await
        .context("Friend did not respond.")?
}

async fn send_to_inner(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    message: FriendMsg,
) -> Result<Option<FriendMsg>> {
    let connection = tokio::time::timeout(TIMEOUT, endpoint.connect(addr, FRIEND_ALPN))
        .await
        .context("Friend did not respond.")?
        .context("Could not reach friend.")?;
    let (mut send, mut recv) = connection.open_bi().await?;
    write_message(&mut send, &message).await?;
    let _ = send.finish();
    // read optional response (e.g. presence / chat ack) with a bounded timeout
    let response = tokio::time::timeout(Duration::from_millis(3500), read_message(&mut recv))
        .await
        .ok()
        .and_then(|result| result.ok());
    Ok(response)
}

const MAX_SHARED_MOD_JAR: u64 = 64 * 1024 * 1024;
const MOD_CHUNK_BYTES: usize = 40 * 1024;

async fn send_mod_error(send: &mut SendStream, message: &str) -> Result<()> {
    write_message(
        send,
        &FriendMsg::ModFileChunk {
            ok: false,
            sha512: String::new(),
            total_size: 0,
            data: Vec::new(),
            error: message.to_owned(),
        },
    )
    .await
}

static MOD_TRANSFER_SEM: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> =
    std::sync::OnceLock::new();

async fn stream_local_mod(
    send: &mut SendStream,
    state: &ServiceState,
    peer_id: &str,
    filename: &str,
) -> Result<()> {
    let sem = MOD_TRANSFER_SEM
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(4)))
        .clone();
    let Ok(_transfer_permit) = sem.try_acquire_owned() else {
        return send_mod_error(send, "Host is busy transferring mods; retry shortly.").await;
    };
    let is_authorized = {
        let is_friend = state
            .data
            .read()
            .expect("friends poisoned")
            .is_friend(peer_id);
        let is_invited = state
            .invited_peers
            .read()
            .expect("invited_peers poisoned")
            .contains(peer_id);
        is_friend && is_invited
    };
    if !is_authorized {
        return send_mod_error(send, "Not invited to download host mods.").await;
    }
    if !crate::content::setup_share::is_shareable_jar_name(filename) {
        return send_mod_error(send, "Invalid mod filename.").await;
    }
    let Some(mods_dir) = state
        .active_mods_dir
        .read()
        .expect("mods_dir poisoned")
        .clone()
    else {
        return send_mod_error(send, "Host has no active mods folder.").await;
    };
    let path = mods_dir.join(filename);
    let loaded = tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, String)> {
        let link_meta = std::fs::symlink_metadata(&path).context("Mod file not found.")?;
        ensure!(
            !link_meta.file_type().is_symlink() && link_meta.is_file(),
            "Mod path is not a regular file."
        );
        let file = std::fs::File::open(&path).context("Mod file not found.")?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() <= MAX_SHARED_MOD_JAR,
            "Mod JAR exceeds 64 MiB limit."
        );
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(MAX_SHARED_MOD_JAR + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_SHARED_MOD_JAR,
            "Mod JAR exceeds 64 MiB limit."
        );
        let sha512 = hex::encode(Sha512::digest(&bytes));
        Ok((bytes, sha512))
    })
    .await?;

    let (bytes, sha512) = match loaded {
        Ok(pair) => pair,
        Err(err) => return send_mod_error(send, &err.to_string()).await,
    };
    let total_size = bytes.len() as u64;
    if bytes.is_empty() {
        tokio::time::timeout(
            TIMEOUT,
            write_message(
                send,
                &FriendMsg::ModFileChunk {
                    ok: true,
                    sha512,
                    total_size: 0,
                    data: Vec::new(),
                    error: String::new(),
                },
            ),
        )
        .await
        .context("Timed out sending mod chunk.")??;
        return Ok(());
    }
    for chunk in bytes.chunks(MOD_CHUNK_BYTES) {
        tokio::time::timeout(
            TIMEOUT,
            write_message(
                send,
                &FriendMsg::ModFileChunk {
                    ok: true,
                    sha512: sha512.clone(),
                    total_size,
                    data: chunk.to_vec(),
                    error: String::new(),
                },
            ),
        )
        .await
        .context("Timed out sending mod chunk.")??;
    }
    Ok(())
}

pub async fn download_mod_from_endpoint(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    filename: &str,
    destination: &Path,
) -> Result<()> {
    ensure!(
        crate::content::setup_share::is_shareable_jar_name(filename),
        "Invalid requested mod filename."
    );
    let parent = destination.parent().context("Missing mods folder.")?;
    std::fs::create_dir_all(parent)?;

    let connection = tokio::time::timeout(TIMEOUT, endpoint.connect(addr, FRIEND_ALPN))
        .await
        .context("Host friend did not respond.")?
        .context("Could not reach host friend for mod download.")?;
    let (mut send, mut recv) = connection.open_bi().await?;
    write_message(
        &mut send,
        &FriendMsg::ModFileRequest {
            filename: filename.to_owned(),
        },
    )
    .await?;
    let _ = send.finish();

    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let mut hash = Sha512::new();
    let mut expected_sha: Option<String> = None;
    let mut expected_size: Option<u64> = None;
    let mut written: u64 = 0;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    loop {
        ensure!(
            tokio::time::Instant::now() < deadline,
            "Mod download exceeded overall time limit."
        );
        let msg = tokio::time::timeout(Duration::from_secs(20), read_message(&mut recv))
            .await
            .context("Timed out downloading mod from friend.")??;
        let FriendMsg::ModFileChunk {
            ok,
            sha512,
            total_size,
            data,
            error,
        } = msg
        else {
            anyhow::bail!("Unexpected response while downloading {filename}.");
        };
        ensure!(ok, "Host declined {filename}: {error}");
        ensure!(
            total_size <= MAX_SHARED_MOD_JAR,
            "Host mod {filename} exceeds 64 MiB limit."
        );
        ensure!(
            !data.is_empty() || total_size == 0,
            "Empty mod chunk received from host."
        );
        if let Some(prev) = &expected_sha {
            ensure!(prev == &sha512, "Inconsistent hash during P2P transfer.");
        } else {
            expected_sha = Some(sha512);
        }
        if let Some(prev) = expected_size {
            ensure!(prev == total_size, "Inconsistent size during P2P transfer.");
        } else {
            expected_size = Some(total_size);
        }
        written = written.saturating_add(data.len() as u64);
        ensure!(
            written <= total_size,
            "Mod download exceeded advertised size."
        );
        hash.update(&data);
        temp.as_file_mut().write_all(&data)?;
        if written >= total_size {
            break;
        }
    }
    let expected = expected_sha.context("Missing mod checksum.")?;
    ensure!(
        hex::encode(hash.finalize()).eq_ignore_ascii_case(&expected),
        "Downloaded mod {filename} failed SHA-512 verification."
    );
    temp.as_file_mut().flush()?;
    // Verify the staged JAR is a valid Minecraft mod archive before persisting into `mods/`.
    let valid_mod = crate::content::open_archive(temp.path())
        .map(|mut archive| {
            [
                "fabric.mod.json",
                "quilt.mod.json",
                "META-INF/mods.toml",
                "META-INF/neoforge.mods.toml",
            ]
            .iter()
            .any(|marker| archive.by_name(marker).is_ok())
        })
        .unwrap_or(false);
    ensure!(
        valid_mod,
        "Received invalid mod JAR {filename} from friend."
    );
    temp.persist_noclobber(destination)?;
    Ok(())
}

async fn write_message(send: &mut SendStream, message: &FriendMsg) -> Result<()> {
    let bytes = postcard::to_allocvec(message)?;
    let len = u32::try_from(bytes.len()).context("message too large")?;
    send.write_all(&len.to_be_bytes()).await?;
    send.write_all(&bytes).await?;
    Ok(())
}

async fn read_message(recv: &mut RecvStream) -> Result<FriendMsg> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 || len > MAX_MESSAGE {
        anyhow::bail!("invalid message length");
    }
    let mut bytes = vec![0u8; len];
    recv.read_exact(&mut bytes).await?;
    Ok(postcard::from_bytes(&bytes)?)
}

fn is_valid_invite_meta(setup: &InviteSetupInfo) -> bool {
    setup.mc_version.len() <= 64
        && setup.loader.len() <= 32
        && setup.loader_version.as_ref().is_none_or(|v| v.len() <= 64)
        && setup.pack_name.as_ref().is_none_or(|n| n.len() <= 128)
        && setup.pack_project_id.as_ref().is_none_or(|p| p.len() <= 32)
        && setup.pack_version_id.as_ref().is_none_or(|v| v.len() <= 32)
        && setup.mod_count <= 512
        && setup
            .setup_json
            .as_ref()
            .is_none_or(|j| j.len() <= 64 * 1024)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

const PRESENCE_TIMEOUT: Duration = Duration::from_secs(4);
const PRESENCE_IDLE_INTERVAL: Duration = Duration::from_secs(15);
const PRESENCE_IN_GAME_INTERVAL: Duration = Duration::from_secs(30);
const MAX_CONCURRENT_PRESENCE_PROBES: usize = 6;

async fn presence_of(endpoint: &Endpoint, id: &str) -> Presence {
    let Ok(parsed) = id.parse::<iroh::EndpointId>() else {
        return Presence::Offline;
    };
    match tokio::time::timeout(
        PRESENCE_TIMEOUT,
        send_to(
            endpoint,
            EndpointAddr::new(parsed),
            FriendMsg::PresenceQuery,
        ),
    )
    .await
    {
        Ok(Ok(Some(FriendMsg::Presence {
            online, in_game, ..
        }))) if online => {
            if in_game {
                Presence::InGame
            } else {
                Presence::Online
            }
        }
        _ => Presence::Offline,
    }
}

async fn presence_loop(
    endpoint: Endpoint,
    data: Arc<RwLock<FriendsData>>,
    in_game: Arc<RwLock<bool>>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    events: mpsc::UnboundedSender<FriendEvent>,
) {
    loop {
        let interval = if *in_game.read().expect("in_game poisoned") {
            PRESENCE_IN_GAME_INTERVAL
        } else {
            PRESENCE_IDLE_INTERVAL
        };
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
            _ = tokio::time::sleep(interval) => {}
        }

        let ids: Vec<String> = data
            .read()
            .expect("friends poisoned")
            .friends
            .iter()
            .map(|f| f.id.clone())
            .collect();
        if ids.is_empty() {
            continue;
        }

        let mut changed = false;
        let mut pending = ids.into_iter();
        let mut probes = tokio::task::JoinSet::new();
        for id in pending.by_ref().take(MAX_CONCURRENT_PRESENCE_PROBES) {
            let ep = endpoint.clone();
            probes.spawn(async move {
                let presence = presence_of(&ep, &id).await;
                (id, presence)
            });
        }
        while let Some(res) = probes.join_next().await {
            if let Ok((id, presence)) = res {
                let mut guard = data.write().expect("friends poisoned");
                if let Some(friend) = guard.friends.iter_mut().find(|f| f.id == id)
                    && friend.presence != presence
                {
                    friend.presence = presence;
                    changed = true;
                }
            }
            if let Some(next_id) = pending.next() {
                let ep = endpoint.clone();
                probes.spawn(async move {
                    let presence = presence_of(&ep, &next_id).await;
                    (next_id, presence)
                });
            }
        }
        if changed {
            let _ = events.send(FriendEvent::PresenceChanged);
        }
    }
}

/// Human-readable timestamp: "2:14 PM" today, "Yesterday 2:14 PM", or a date.
pub fn format_time(unix: u64) -> String {
    use chrono::{Duration, Local, TimeZone};
    let Ok(secs) = i64::try_from(unix) else {
        return String::new();
    };
    let Some(dt) = Local.timestamp_opt(secs, 0).single() else {
        return String::new();
    };
    let now = Local::now();
    let day = dt.date_naive();
    let today = now.date_naive();
    let time = dt.format("%I:%M %p").to_string();
    let time = time.strip_prefix('0').unwrap_or(&time).to_owned();
    if day == today {
        time
    } else if day == today - Duration::days(1) {
        format!("Yesterday {time}")
    } else if day == today + Duration::days(1) {
        format!("Tomorrow {time}")
    } else if (today - day).num_days().abs() < 7 {
        format!("{} {time}", dt.format("%a"))
    } else {
        format!("{} {time}", dt.format("%b %-d, %Y"))
    }
}

#[cfg(test)]
mod e2e_tests {
    use super::*;
    use iroh::RelayMode;
    use std::net::{Ipv4Addr, SocketAddr};

    async fn local_service(
        name: &str,
    ) -> Result<(
        FriendsService,
        mpsc::UnboundedReceiver<FriendEvent>,
        tempfile::TempDir,
    )> {
        let directory = tempfile::tempdir()?;
        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .secret_key(SecretKey::generate())
            .alpns(vec![FRIEND_ALPN.to_vec()])
            .bind()
            .await?;
        let (service, receiver) = FriendsService::start_with_endpoint(
            endpoint,
            directory.path().to_owned(),
            name.to_owned(),
        )
        .await?;
        Ok((service, receiver, directory))
    }

    async fn next_event(
        rx: &mut mpsc::UnboundedReceiver<FriendEvent>,
        predicate: impl Fn(&FriendEvent) -> bool,
    ) -> FriendEvent {
        for _ in 0..50 {
            if let Ok(Some(event)) =
                tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                && predicate(&event)
            {
                return event;
            }
        }
        panic!("expected event not received");
    }

    #[tokio::test]
    async fn two_instances_add_friend_chat_and_world_invite() -> Result<()> {
        let (alice, _alice_rx, _a) = local_service("Alice").await?;
        let (bob, mut bob_rx, _b) = local_service("Bob").await?;

        // Alice learns Bob's local address for a relay-less direct connection.
        let mut bob_addr = bob.my_addr();
        if let Some(port) = bob
            .endpoint
            .bound_sockets()
            .into_iter()
            .find(SocketAddr::is_ipv4)
            .map(|a| a.port())
        {
            bob_addr = iroh::EndpointAddr::new(bob.endpoint.id())
                .with_ip_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        }
        let code = super::super::invite::FriendInvite {
            host: bob_addr.clone(),
            name: "Bob".to_owned(),
        }
        .encode()?;

        // 1) add friend (sends request; Bob receives it)
        alice.add_friend(&code, "Alice", "AliceMC").await?;
        next_event(&mut bob_rx, |e| {
            matches!(e, FriendEvent::RequestAdded { .. })
        })
        .await;
        assert!(
            bob.data
                .read()
                .expect("poisoned")
                .incoming
                .iter()
                .any(|r| r.id == alice.id_string())
        );

        // accept -> friend on both sides
        bob.accept(&alice.id_string()).await?;
        assert!(
            bob.data
                .read()
                .expect("poisoned")
                .is_friend(&alice.id_string())
        );

        // 2) chat end to end
        let alice_id = alice.id_string();
        let bob_id = bob.id_string();
        alice.send_chat(&bob_id, "hello nebula").await?;
        let event = next_event(&mut bob_rx, |e| matches!(e, FriendEvent::Chat { .. })).await;
        match event {
            FriendEvent::Chat { message, .. } => assert_eq!(message.text, "hello nebula"),
            _ => unreachable!(),
        }
        assert_eq!(
            bob.messages(&alice_id).last().expect("message").text,
            "hello nebula"
        );
        assert!(bob.unread(&alice_id) >= 1);
        // history persisted per friend
        assert!(!bob.messages(&alice_id).is_empty());

        // 3) "Invite to my world": world invite card to Bob
        //    (fake LAN world so worlds::Host::start can verify it)
        let backend = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let mc_port = backend.local_addr()?.port();
        let backend_task = tokio::spawn(async move {
            loop {
                if let Ok((mut socket, _)) = backend.accept().await {
                    let _ = tokio::io::AsyncWriteExt::shutdown(&mut socket).await;
                }
            }
        });
        let host = crate::worlds::Host::start(mc_port).await?;
        let world_code = host.make_invite("Bob")?;
        assert!(world_code.starts_with("nebula1:"));
        let meta = InviteSetupInfo {
            mc_version: "1.21.1".to_owned(),
            loader: "Fabric".to_owned(),
            loader_version: Some("0.16.14".to_owned()),
            pack_name: None,
            pack_project_id: None,
            pack_version_id: None,
            mod_count: 3,
            setup_json: None,
        };
        alice
            .send_world_invite_with_meta(&bob_id, &world_code, "Alice", "world", Some(meta.clone()))
            .await?;
        let event = next_event(&mut bob_rx, |e| {
            matches!(e, FriendEvent::WorldInvite { .. })
        })
        .await;
        match event {
            FriendEvent::WorldInvite { peer, code, .. } => {
                assert_eq!(peer, alice_id);
                assert_eq!(code, world_code);
                // existing private-world flow can parse it
                let invite = crate::worlds::Invite::parse(&code)?;
                assert_eq!(invite.name(), "Bob");
            }
            _ => unreachable!(),
        }
        let meta_event = next_event(&mut bob_rx, |e| {
            matches!(e, FriendEvent::WorldInviteMeta { .. })
        })
        .await;
        match meta_event {
            FriendEvent::WorldInviteMeta { peer, setup } => {
                assert_eq!(peer, alice_id);
                assert_eq!(setup, meta);
            }
            _ => unreachable!(),
        }
        let mut skin_png = Vec::new();
        let pixels = vec![200u8; 64 * 64 * 4];
        <image::codecs::png::PngEncoder<&mut Vec<u8>> as image::ImageEncoder>::write_image(
            image::codecs::png::PngEncoder::new(&mut skin_png),
            &pixels,
            64,
            64,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
        alice
            .send_profile_skin(&bob_id, "AliceMC", true, skin_png.clone())
            .await;
        let skin_event = next_event(&mut bob_rx, |e| {
            matches!(e, FriendEvent::SkinReceived { .. })
        })
        .await;
        match skin_event {
            FriendEvent::SkinReceived {
                peer,
                mc_username,
                slim,
                png_bytes,
            } => {
                assert_eq!(peer, alice_id);
                assert_eq!(mc_username, "AliceMC");
                assert!(slim);
                assert_eq!(png_bytes, skin_png);
            }
            _ => unreachable!(),
        }
        alice.send_world_invite_revoked(&bob_id).await?;
        let revoked = next_event(&mut bob_rx, |e| {
            matches!(e, FriendEvent::WorldInviteRevoked { .. })
        })
        .await;
        match revoked {
            FriendEvent::WorldInviteRevoked { peer } => assert_eq!(peer, alice_id),
            _ => unreachable!(),
        }
        backend_task.abort();
        Ok(())
    }

    #[tokio::test]
    async fn ignores_unsolicited_accept_and_chat_from_non_friends() -> Result<()> {
        let (alice, _alice_rx, _a) = local_service("Alice").await?;
        let (stranger, _stranger_rx, _s) = local_service("Stranger").await?;

        let mut alice_addr = alice.my_addr();
        if let Some(port) = alice
            .endpoint
            .bound_sockets()
            .into_iter()
            .find(SocketAddr::is_ipv4)
            .map(|a| a.port())
        {
            alice_addr = iroh::EndpointAddr::new(alice.endpoint.id())
                .with_ip_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        }

        // Unsolicited Accept must not add Stranger to Alice's friends list.
        let _ = send_to(
            &stranger.endpoint,
            alice_addr.clone(),
            FriendMsg::Accept {
                name: "Stranger".to_owned(),
                mc_username: "StrangerMC".to_owned(),
            },
        )
        .await;
        // Unsolicited Chat must not be stored for non-friends.
        let _ = send_to(
            &stranger.endpoint,
            alice_addr,
            FriendMsg::Chat {
                text: "spam".to_owned(),
                unix: unix_now(),
            },
        )
        .await;
        tokio::time::sleep(Duration::from_millis(120)).await;

        assert!(
            !alice
                .data
                .read()
                .expect("poisoned")
                .is_friend(&stranger.id_string())
        );
        assert!(alice.messages(&stranger.id_string()).is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn streams_local_mod_jar_only_to_invited_friend() -> Result<()> {
        let (alice, _alice_rx, _a) = local_service("Alice").await?;
        let (bob, _bob_rx, _b) = local_service("Bob").await?;
        let alice_mods = tempfile::tempdir()?;
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())?;
            zip.write_all(br#"{"schemaVersion":1,"id":"custom","version":"1.0.0"}"#)?;
            zip.finish()?;
        }
        let payload = cursor.into_inner();
        std::fs::write(alice_mods.path().join("custom-friend-mod.jar"), &payload)?;
        std::fs::write(alice_mods.path().join("not-a-mod.jar"), b"not-a-zip")?;
        alice.set_active_mods_dir(Some(alice_mods.path().to_owned()));

        let mut alice_addr = alice.my_addr();
        if let Some(port) = alice
            .endpoint
            .bound_sockets()
            .into_iter()
            .find(SocketAddr::is_ipv4)
            .map(|a| a.port())
        {
            alice_addr = iroh::EndpointAddr::new(alice.endpoint.id())
                .with_ip_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        }

        let bob_dest = tempfile::tempdir()?;
        // Denied before Bob is an invited friend.
        let denied = download_mod_from_endpoint(
            &bob.endpoint,
            alice_addr.clone(),
            "custom-friend-mod.jar",
            &bob_dest.path().join("denied.jar"),
        )
        .await;
        assert!(denied.is_err());

        // Make Bob a friend + mark invited.
        {
            let mut data = alice.data.write().expect("poisoned");
            data.add_friend(&bob.id_string(), "Bob", "BobMC", unix_now())?;
        }
        alice.set_invited_peers(&HashSet::from([bob.id_string()]));

        // Non-mod files must be rejected before persisting to destination.
        let bad_dest = bob_dest.path().join("not-a-mod.jar");
        assert!(
            download_mod_from_endpoint(
                &bob.endpoint,
                alice_addr.clone(),
                "not-a-mod.jar",
                &bad_dest
            )
            .await
            .is_err()
        );
        assert!(!bad_dest.exists());

        let ok_dest = bob_dest.path().join("custom-friend-mod.jar");
        download_mod_from_endpoint(&bob.endpoint, alice_addr, "custom-friend-mod.jar", &ok_dest)
            .await?;
        assert_eq!(std::fs::read(&ok_dest)?, payload);
        Ok(())
    }
}
