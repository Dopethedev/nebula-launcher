//! File-based IPC bridge between Nebula Launcher and the in-game Java
//! companion (`nebula_companion`) for the In-Game Social Overlay (`[F8]` /
//! Pause & Title menu).
//!
//! Launcher -> Game: `<game_dir>/.nebula-overlay/state.json` (atomic replace)
//! Game -> Launcher: `<game_dir>/.nebula-overlay/inbox/*.json` (one JSON per action)

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::setup::write_atomic;

pub const OVERLAY_TOKEN_ENV: &str = "NEBULA_OVERLAY_TOKEN";
const OVERLAY_DIR: &str = ".nebula-overlay";
const STATE_FILE: &str = "state.json";
const INBOX_DIR: &str = "inbox";
const MAX_ACTION_BYTES: u64 = 16 * 1024;
const MAX_ACTIONS_PER_TICK: usize = 32;
const MAX_CHAT_ACTION_BYTES: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OverlayFriend {
    pub id: String,
    pub name: String,
    pub mc_username: String,
    pub status: String,
    pub invited: bool,
    pub unread: usize,
    pub last_messages: Vec<OverlayChatLine>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OverlayChatLine {
    pub from_me: bool,
    pub text: String,
    pub time_label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OverlayInvite {
    pub peer: String,
    pub from_name: String,
    pub world: String,
    pub summary: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OverlayToast {
    pub id: u64,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OverlayState {
    pub self_name: String,
    pub hosting: bool,
    pub guest_connected: bool,
    pub session_summary: String,
    pub friends: Vec<OverlayFriend>,
    pub invites: Vec<OverlayInvite>,
    pub toasts: Vec<OverlayToast>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OverlayAction {
    InviteFriend { peer_id: String },
    SendChat { peer_id: String, text: String },
    DismissInvite { peer_id: String },
    MarkChatRead { peer_id: String },
}

#[derive(Deserialize)]
struct AuthenticatedAction {
    #[serde(default)]
    token: String,
    #[serde(flatten)]
    action: OverlayAction,
}

/// Generate a fresh 256-bit hex token scoped to one Minecraft child session.
pub fn generate_session_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("CSPRNG failed: {e}"))?;
    Ok(hex::encode(bytes))
}

pub fn overlay_dir(game_dir: &Path) -> PathBuf {
    game_dir.join(OVERLAY_DIR)
}

pub fn write_state(game_dir: &Path, state: &OverlayState) -> anyhow::Result<()> {
    let dir = overlay_dir(game_dir);
    ensure_real_dir(&dir)?;
    let inbox = dir.join(INBOX_DIR);
    ensure_real_dir(&inbox)?;
    let state_path = dir.join(STATE_FILE);
    if let Ok(meta) = fs::symlink_metadata(&state_path)
        && meta.file_type().is_symlink()
    {
        fs::remove_file(&state_path)?;
    }
    let bytes = serde_json::to_vec(state)?;
    write_atomic(&state_path, &bytes)?;
    Ok(())
}

fn ensure_real_dir(path: &Path) -> anyhow::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        anyhow::ensure!(
            !meta.file_type().is_symlink() && meta.is_dir(),
            "Refusing symlinked overlay directory: {}",
            path.display()
        );
    } else {
        fs::create_dir_all(path)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

pub fn clear_state(game_dir: &Path) {
    let dir = overlay_dir(game_dir);
    let _ = fs::remove_file(dir.join(STATE_FILE));
    let inbox = dir.join(INBOX_DIR);
    if fs::symlink_metadata(&inbox).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
        && let Ok(entries) = fs::read_dir(&inbox)
    {
        for entry in entries.flatten() {
            if entry
                .file_type()
                .is_ok_and(|ft| !ft.is_symlink() && ft.is_file())
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

pub fn poll_actions(game_dir: &Path, expected_token: Option<&str>) -> Vec<OverlayAction> {
    let dir = overlay_dir(game_dir);
    if fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return Vec::new();
    }
    let inbox = dir.join(INBOX_DIR);
    if !fs::symlink_metadata(&inbox).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir()) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&inbox) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| {
            e.file_type()
                .is_ok_and(|ft| !ft.is_symlink() && ft.is_file())
        })
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|ext| ext == "json")
                && !p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
        })
        .collect();
    files.sort();

    let expected = expected_token.filter(|t| !t.is_empty());
    let mut actions = Vec::new();
    for path in files.into_iter().take(MAX_ACTIONS_PER_TICK) {
        if let Some(token) = expected
            && fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
            && let Ok(file) = fs::File::open(&path)
        {
            let mut bytes = Vec::new();
            if file
                .take(MAX_ACTION_BYTES + 1)
                .read_to_end(&mut bytes)
                .is_ok()
                && bytes.len() as u64 <= MAX_ACTION_BYTES
                && let Ok(envelope) = serde_json::from_slice::<AuthenticatedAction>(&bytes)
                && crate::skin_server::constant_time_eq(envelope.token.as_bytes(), token.as_bytes())
                && is_valid_action(&envelope.action)
            {
                actions.push(envelope.action);
            }
        }
        let _ = fs::remove_file(&path);
    }
    actions
}

fn is_valid_peer_id(peer_id: &str) -> bool {
    !peer_id.is_empty()
        && peer_id.len() <= 128
        && peer_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_valid_action(action: &OverlayAction) -> bool {
    match action {
        OverlayAction::InviteFriend { peer_id }
        | OverlayAction::DismissInvite { peer_id }
        | OverlayAction::MarkChatRead { peer_id } => is_valid_peer_id(peer_id),
        OverlayAction::SendChat { peer_id, text } => {
            is_valid_peer_id(peer_id)
                && !text.trim().is_empty()
                && text.len() <= MAX_CHAT_ACTION_BYTES
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_state_and_polls_inbox_actions_safely() {
        let dir = tempfile::tempdir().unwrap();
        let state = OverlayState {
            self_name: "Dopeyt".to_owned(),
            hosting: true,
            session_summary: "Hosting Survival · 1 guest".to_owned(),
            ..Default::default()
        };
        write_state(dir.path(), &state).unwrap();
        let state_json: serde_json::Value =
            serde_json::from_slice(&fs::read(overlay_dir(dir.path()).join(STATE_FILE)).unwrap())
                .unwrap();
        assert_eq!(state_json["self_name"], "Dopeyt");
        assert_eq!(state_json["hosting"], true);

        let token = generate_session_token().unwrap();
        let inbox = overlay_dir(dir.path()).join(INBOX_DIR);
        fs::write(
            inbox.join("001.json"),
            serde_json::to_vec(&serde_json::json!({
                "type": "invite_friend",
                "peer_id": "peer-123",
                "token": token,
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            inbox.join("002.json"),
            serde_json::to_vec(&serde_json::json!({
                "type": "send_chat",
                "peer_id": "peer-123",
                "text": "join now!",
                "token": token,
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            inbox.join("003.json"),
            br#"{"type":"invite_friend","peer_id":"evil","token":"wrong-token"}"#,
        )
        .unwrap();
        fs::write(
            inbox.join("004.json"),
            br#"{"type":"invite_friend","peer_id":"missing-token"}"#,
        )
        .unwrap();
        fs::write(inbox.join("005.json"), b"not-valid-json").unwrap();

        let actions = poll_actions(dir.path(), Some(&token));
        assert_eq!(
            actions,
            vec![
                OverlayAction::InviteFriend {
                    peer_id: "peer-123".to_owned()
                },
                OverlayAction::SendChat {
                    peer_id: "peer-123".to_owned(),
                    text: "join now!".to_owned()
                },
            ]
        );
        // Consumed and malformed files are cleaned up.
        assert!(poll_actions(dir.path(), Some(&token)).is_empty());

        // Polling without an active session token rejects even validly formatted actions.
        fs::write(
            inbox.join("006.json"),
            serde_json::to_vec(&serde_json::json!({
                "type": "invite_friend",
                "peer_id": "peer-123",
                "token": token,
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(poll_actions(dir.path(), None).is_empty());
        assert!(!inbox.join("006.json").exists());
    }
}
