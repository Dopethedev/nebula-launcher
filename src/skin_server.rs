//! Loopback Yggdrasil skin & local P2P session HTTP server.
//!
//! Serves offline player skins (self + synced friends) and authorizes local P2P
//! offline world logins on `127.0.0.1` so custom skins appear in-game across
//! Vanilla, Fabric, Quilt, Forge, and NeoForge without requiring online auth.

use std::{
    collections::{HashMap, HashSet},
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::{Arc, PoisonError, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Client;
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    runtime::Runtime,
    sync::Semaphore,
    task::JoinHandle,
};

use crate::skin;

pub const SKIN_AGENT_NAME: &str = "nebula-skin-agent.jar";
const SKIN_AGENT_BYTES: &[u8] = include_bytes!("../skin-agent/dist/nebula-skin-agent.jar");
const MAX_HTTP_REQ: usize = 16 * 1024;
const MAX_CONCURRENT_CONNS: usize = 64;
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone)]
struct StoredSkin {
    name: String,
    png_bytes: Vec<u8>,
    slim: bool,
}

#[derive(Default)]
struct SkinRegistry {
    by_uuid: HashMap<String, StoredSkin>,
    by_name: HashMap<String, String>,
    allowed_sessions: HashSet<String>,
}

pub struct SkinServer {
    port: u16,
    state: Arc<RwLock<SkinRegistry>>,
    task: JoinHandle<()>,
}

impl Drop for SkinServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub fn ensure_skin_agent(root: &Path) -> Result<std::path::PathBuf> {
    let dir = root.join("runtime");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(SKIN_AGENT_NAME);
    if let Ok(meta) = std::fs::symlink_metadata(&path)
        && meta.file_type().is_symlink()
    {
        std::fs::remove_file(&path)?;
    }
    let needs_write = std::fs::read(&path)
        .map(|existing| existing != SKIN_AGENT_BYTES)
        .unwrap_or(true);
    if needs_write {
        crate::setup::write_atomic(&path, SKIN_AGENT_BYTES)?;
    }
    Ok(path)
}

pub fn undashed_offline_uuid(username: &str) -> String {
    let mut hash = md5::compute(format!("OfflinePlayer:{username}").as_bytes()).0;
    hash[6] = (hash[6] & 0x0f) | 0x30;
    hash[8] = (hash[8] & 0x3f) | 0x80;
    hex::encode(hash)
}

impl SkinServer {
    pub fn start(runtime: &Runtime) -> Result<Self> {
        let std_listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        std_listener.set_nonblocking(true)?;
        let port = std_listener.local_addr()?.port();
        let mut token_bytes = [0u8; 16];
        getrandom::fill(&mut token_bytes)
            .map_err(|err| anyhow::anyhow!("Could not generate skin server token: {err}"))?;
        let skin_token: Arc<str> = hex::encode(token_bytes).into();
        let state = Arc::new(RwLock::new(SkinRegistry::default()));
        let state_clone = state.clone();
        let conn_limit = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNS));
        let client = Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(3))
            .build()?;

        let task = runtime.spawn(async move {
            let Ok(listener) = TcpListener::from_std(std_listener) else {
                return;
            };
            while let Ok((stream, _)) = listener.accept().await {
                let Ok(permit) = conn_limit.clone().try_acquire_owned() else {
                    drop(stream);
                    continue;
                };
                let state = state_clone.clone();
                let client = client.clone();
                let skin_token = skin_token.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ = handle_connection(stream, port, &skin_token, state, client).await;
                });
            }
        });

        Ok(Self { port, state, task })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn set_self_skin(&self, username: &str, skin_path: &str, slim: bool) {
        let name = username.trim();
        let mut reg = self.state.write().unwrap_or_else(PoisonError::into_inner);
        if name.is_empty() {
            return;
        }
        let key = name.to_ascii_lowercase();
        let uuid = undashed_offline_uuid(name);
        if skin_path.trim().is_empty() {
            reg.by_uuid.remove(&uuid);
            reg.by_name.remove(&key);
            return;
        }
        match skin::read_validated_skin_png(Path::new(skin_path.trim())) {
            Ok(png_bytes) => {
                reg.by_name.insert(key, uuid.clone());
                reg.by_uuid.insert(
                    uuid,
                    StoredSkin {
                        name: name.to_owned(),
                        png_bytes,
                        slim,
                    },
                );
            }
            Err(_) => {
                reg.by_uuid.remove(&uuid);
                reg.by_name.remove(&key);
            }
        }
    }

    pub fn set_friend_skin(&self, username: &str, png_bytes: Vec<u8>, slim: bool) -> Result<()> {
        let name = username.trim();
        if name.is_empty() {
            return Ok(());
        }
        let _ = skin::validate_skin_png_bytes(&png_bytes)?;
        let uuid = undashed_offline_uuid(name);
        let mut reg = self.state.write().unwrap_or_else(PoisonError::into_inner);
        reg.by_name.insert(name.to_ascii_lowercase(), uuid.clone());
        reg.by_uuid.insert(
            uuid,
            StoredSkin {
                name: name.to_owned(),
                png_bytes,
                slim,
            },
        );
        Ok(())
    }

    pub fn set_allowed_sessions(&self, names: impl IntoIterator<Item = String>) {
        let mut reg = self.state.write().unwrap_or_else(PoisonError::into_inner);
        reg.allowed_sessions.clear();
        for name in names {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                reg.allowed_sessions.insert(trimmed.to_ascii_lowercase());
            }
        }
    }
}

async fn handle_connection(
    mut stream: TcpStream,
    port: u16,
    skin_token: &str,
    state: Arc<RwLock<SkinRegistry>>,
    client: Client,
) -> Result<()> {
    let mut buf = vec![0u8; MAX_HTTP_REQ];
    let mut read = 0usize;
    let mut header_end = None;
    loop {
        let Ok(n) = tokio::time::timeout(HTTP_READ_TIMEOUT, stream.read(&mut buf[read..])).await
        else {
            return Ok(());
        };
        let n = n?;
        if n == 0 {
            break;
        }
        read += n;
        if let Some(pos) = buf[..read].windows(4).position(|w| w == b"\r\n\r\n") {
            let end = pos + 4;
            header_end = Some(end);
            let header_text = String::from_utf8_lossy(&buf[..end]);
            let content_len = header_text
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0)
                .min(MAX_HTTP_REQ);
            while read < end + content_len && read < MAX_HTTP_REQ {
                let Ok(more) =
                    tokio::time::timeout(HTTP_READ_TIMEOUT, stream.read(&mut buf[read..])).await
                else {
                    return Ok(());
                };
                let more = more?;
                if more == 0 {
                    break;
                }
                read += more;
            }
            break;
        }
        if read >= MAX_HTTP_REQ {
            write_response(
                &mut stream,
                "413 Payload Too Large",
                "application/json",
                b"{}",
            )
            .await?;
            return Ok(());
        }
    }

    let req = String::from_utf8_lossy(&buf[..header_end.unwrap_or(read)]);
    let mut lines = req.lines();
    let Some(first_line) = lines.next() else {
        return Ok(());
    };
    if !validate_local_headers(lines, port) {
        write_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden").await?;
        return Ok(());
    }
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");
    let (path, query) = raw_target.split_once('?').unwrap_or((raw_target, ""));

    match (method, path) {
        ("GET", "/publickeys") => {
            let body = br#"{"playerCertificateKeys":[],"profilePropertyKeys":[]}"#;
            write_response(&mut stream, "200 OK", "application/json", body).await?;
        }
        ("POST", "/session/minecraft/join") => {
            write_response(&mut stream, "204 No Content", "application/json", b"").await?;
        }
        ("GET", "/session/minecraft/hasJoined") => {
            let Some(username) = query_param(query, "username") else {
                write_response(&mut stream, "204 No Content", "application/json", b"").await?;
                return Ok(());
            };
            let allowed = {
                let reg = state.read().unwrap_or_else(PoisonError::into_inner);
                let lower = username.to_ascii_lowercase();
                if reg.allowed_sessions.contains(&lower) {
                    let uuid = reg
                        .by_name
                        .get(&lower)
                        .cloned()
                        .unwrap_or_else(|| undashed_offline_uuid(&username));
                    let skin = reg.by_uuid.get(&uuid).cloned();
                    Some((uuid, username, skin))
                } else {
                    None
                }
            };
            match allowed {
                Some((uuid, name, maybe_skin)) => {
                    let body =
                        build_profile_json(port, skin_token, &uuid, &name, maybe_skin.as_ref());
                    write_response(&mut stream, "200 OK", "application/json", body.as_bytes())
                        .await?;
                }
                None => {
                    write_response(&mut stream, "204 No Content", "application/json", b"").await?;
                }
            }
        }
        ("GET", p) if p.starts_with("/session/minecraft/profile/") => {
            let raw_uuid = p
                .trim_start_matches("/session/minecraft/profile/")
                .replace('-', "")
                .to_ascii_lowercase();
            if !is_hex_uuid(&raw_uuid) {
                write_response(&mut stream, "204 No Content", "application/json", b"").await?;
                return Ok(());
            }
            let stored = {
                let reg = state.read().unwrap_or_else(PoisonError::into_inner);
                reg.by_uuid.get(&raw_uuid).cloned()
            };
            if let Some(skin) = stored {
                let body = build_profile_json(port, skin_token, &raw_uuid, &skin.name, Some(&skin));
                write_response(&mut stream, "200 OK", "application/json", body.as_bytes()).await?;
            } else if let Ok(resp) = client
                .get(format!(
                    "https://sessionserver.mojang.com/session/minecraft/profile/{raw_uuid}"
                ))
                .send()
                .await
                && resp.status().is_success()
                && let Ok(bytes) = resp.bytes().await
                && bytes.len() <= 64 * 1024
            {
                write_response(&mut stream, "200 OK", "application/json", &bytes).await?;
            } else {
                write_response(&mut stream, "204 No Content", "application/json", b"").await?;
            }
        }
        ("GET", p) if p.starts_with("/nebula-skin/") && p.ends_with(".png") => {
            let rest = p
                .trim_start_matches("/nebula-skin/")
                .trim_end_matches(".png");
            let Some((tok, raw_uuid)) = rest.split_once('/') else {
                write_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden").await?;
                return Ok(());
            };
            if !constant_time_eq(tok.as_bytes(), skin_token.as_bytes()) {
                write_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden").await?;
                return Ok(());
            }
            let uuid = raw_uuid.to_ascii_lowercase();
            if !is_hex_uuid(&uuid) {
                write_response(&mut stream, "404 Not Found", "text/plain", b"").await?;
                return Ok(());
            }
            let png = {
                let reg = state.read().unwrap_or_else(PoisonError::into_inner);
                reg.by_uuid.get(&uuid).map(|s| s.png_bytes.clone())
            };
            match png {
                Some(bytes) => write_response(&mut stream, "200 OK", "image/png", &bytes).await?,
                None => write_response(&mut stream, "404 Not Found", "text/plain", b"").await?,
            }
        }
        _ => {
            write_response(&mut stream, "404 Not Found", "text/plain", b"").await?;
        }
    }
    Ok(())
}

fn validate_local_headers<'a>(lines: impl Iterator<Item = &'a str>, port: u16) -> bool {
    let expected_ip = format!("127.0.0.1:{port}");
    let expected_lh = format!("localhost:{port}");
    let expected_v6 = format!("[::1]:{port}");
    let mut host_valid = false;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        let Some((name, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = name.trim();
        let val = value.trim();
        if key.eq_ignore_ascii_case("host") {
            if host_valid {
                return false;
            }
            host_valid =
                val == expected_ip || val.eq_ignore_ascii_case(&expected_lh) || val == expected_v6;
            if !host_valid {
                return false;
            }
        } else if (key.eq_ignore_ascii_case("origin") || key.eq_ignore_ascii_case("referer"))
            && !val.is_empty()
        {
            // Block browser-initiated CSRF requests against the loopback daemon.
            return false;
        }
    }
    host_valid
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn build_profile_json(
    port: u16,
    skin_token: &str,
    uuid: &str,
    name: &str,
    skin: Option<&StoredSkin>,
) -> String {
    let mut properties = Vec::new();
    if let Some(s) = skin {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let url = format!("http://127.0.0.1:{port}/nebula-skin/{skin_token}/{uuid}.png");
        let skin_obj = if s.slim {
            json!({
                "url": url,
                "metadata": { "model": "slim" }
            })
        } else {
            json!({ "url": url })
        };
        let textures_payload = json!({
            "timestamp": now_ms,
            "profileId": uuid,
            "profileName": name,
            "textures": {
                "SKIN": skin_obj
            }
        });
        let encoded = STANDARD.encode(textures_payload.to_string().as_bytes());
        properties.push(json!({
            "name": "textures",
            "value": encoded
        }));
    }
    json!({
        "id": uuid,
        "name": name,
        "properties": properties,
        "profileActions": []
    })
    .to_string()
}

fn is_hex_uuid(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        if k == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(val) = u8::from_str_radix(&String::from_utf8_lossy(&bytes[i + 1..i + 3]), 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    if !body.is_empty() {
        stream.write_all(body).await?;
    }
    stream.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, codecs::png::PngEncoder};

    fn sample_skin_png() -> Vec<u8> {
        let mut buf = Vec::new();
        let pixels = vec![128u8; 64 * 64 * 4];
        PngEncoder::new(&mut buf)
            .write_image(&pixels, 64, 64, image::ExtendedColorType::Rgba8)
            .unwrap();
        buf
    }

    #[test]
    fn skin_server_serves_profile_png_and_has_joined() -> Result<()> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let server = SkinServer::start(&rt)?;
        let png = sample_skin_png();
        server.set_friend_skin("Alice", png.clone(), true)?;
        server.set_allowed_sessions(["Alice".to_owned()]);
        let uuid = undashed_offline_uuid("Alice");

        rt.block_on(async {
            let client = Client::new();
            let base = format!("http://127.0.0.1:{}", server.port());

            let keys = client.get(format!("{base}/publickeys")).send().await?;
            assert_eq!(keys.status().as_u16(), 200);

            let prof: serde_json::Value = client
                .get(format!("{base}/session/minecraft/profile/{uuid}"))
                .send()
                .await?
                .json()
                .await?;
            assert_eq!(prof["name"], "Alice");
            let val = prof["properties"][0]["value"].as_str().unwrap();
            let decoded: serde_json::Value = serde_json::from_slice(&STANDARD.decode(val)?)?;
            let url = decoded["textures"]["SKIN"]["url"].as_str().unwrap();
            assert_eq!(decoded["textures"]["SKIN"]["metadata"]["model"], "slim");

            let fetched_png = client.get(url).send().await?.bytes().await?;
            assert_eq!(fetched_png.as_ref(), png.as_slice());

            // Wrong skin token must be rejected with 403.
            let bad_token = client
                .get(format!("{base}/nebula-skin/badtoken/{uuid}.png"))
                .send()
                .await?;
            assert_eq!(bad_token.status().as_u16(), 403);

            // Browser CSRF (Origin header) and DNS rebinding (Host header) must be rejected with 403.
            let csrf = client
                .get(format!("{base}/publickeys"))
                .header("Origin", "https://evil.example")
                .send()
                .await?;
            assert_eq!(csrf.status().as_u16(), 403);

            let rebind = client
                .get(format!("{base}/publickeys"))
                .header("Host", "rebind.evil.example")
                .send()
                .await?;
            assert_eq!(rebind.status().as_u16(), 403);

            let joined = client
                .get(format!(
                    "{base}/session/minecraft/hasJoined?username=Alice&serverId=abc"
                ))
                .send()
                .await?;
            assert_eq!(joined.status().as_u16(), 200);

            let denied = client
                .get(format!(
                    "{base}/session/minecraft/hasJoined?username=Intruder&serverId=abc"
                ))
                .send()
                .await?;
            assert_eq!(denied.status().as_u16(), 204);

            // Valueless query params before username= must not break parsing.
            let joined_with_flag = client
                .get(format!(
                    "{base}/session/minecraft/hasJoined?flag&username=Alice&serverId=abc"
                ))
                .send()
                .await?;
            assert_eq!(joined_with_flag.status().as_u16(), 200);

            // Uppercase UUID hex lookup must match lowercase stored entry.
            let upper_uuid = uuid.to_ascii_uppercase();
            let prof_upper = client
                .get(format!("{base}/session/minecraft/profile/{upper_uuid}"))
                .send()
                .await?;
            assert_eq!(prof_upper.status().as_u16(), 200);
            Ok::<_, anyhow::Error>(())
        })?;
        // Setting an invalid/missing skin path clears a previously loaded self skin.
        let dir = tempfile::tempdir()?;
        let valid_path = dir.path().join("skin.png");
        std::fs::write(&valid_path, &png)?;
        server.set_self_skin("SelfUser", &valid_path.display().to_string(), false);
        assert!(
            server
                .state
                .read()
                .unwrap()
                .by_name
                .contains_key("selfuser")
        );
        server.set_self_skin("SelfUser", "/nonexistent/skin.png", false);
        assert!(
            !server
                .state
                .read()
                .unwrap()
                .by_name
                .contains_key("selfuser")
        );
        Ok(())
    }
}
