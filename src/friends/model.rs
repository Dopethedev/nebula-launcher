//! Friend data model + local persistence. No server; stored as JSON locally.

use std::{fs, path::PathBuf, sync::Mutex};

use anyhow::{Context, Result};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Friend {
    /// Persistent Iroh `EndpointId` (string form).
    pub id: String,
    pub name: String,
    /// Friend's Minecraft (offline) username, used for world invites.
    #[serde(default)]
    pub mc_username: String,
    /// Last known presence.
    #[serde(default)]
    pub presence: Presence,
    /// Unix seconds when added.
    #[serde(default)]
    pub added_unix: u64,
}

/// Live presence (not persisted; refreshed by direct connection).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Presence {
    /// Connected + responsive.
    Online,
    /// Online and in a shared world.
    InGame,
    #[default]
    Offline,
}

impl Presence {
    pub fn label(self) -> &'static str {
        match self {
            Presence::Online => "Online",
            Presence::InGame => "In-game",
            Presence::Offline => "Offline",
        }
    }
}

/// A pending friend request (incoming or outgoing).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FriendRequest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mc_username: String,
    pub direction: Direction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Incoming,
    Outgoing,
}

/// A persisted friends list + pending requests.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FriendsData {
    #[serde(default)]
    pub friends: Vec<Friend>,
    #[serde(default)]
    pub incoming: Vec<FriendRequest>,
    #[serde(default)]
    pub outgoing: Vec<FriendRequest>,
}

const MAX_INCOMING_REQUESTS: usize = 64;

impl FriendsData {
    fn path(directory: &std::path::Path) -> PathBuf {
        directory.join("friends.json")
    }

    pub fn load(directory: &std::path::Path) -> Self {
        let path = Self::path(directory);
        let Ok(text) = fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str(&text) {
            Ok(data) => data,
            Err(_) => {
                // Preserve corrupt friends.json as a backup before starting fresh.
                let backup = directory.join("friends.json.corrupt.bak");
                if !backup.exists() {
                    let _ = fs::copy(&path, backup);
                }
                Self::default()
            }
        }
    }

    pub fn save(&self, directory: &std::path::Path) -> Result<()> {
        static SAVE_LOCK: Mutex<()> = Mutex::new(());

        let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        fs::create_dir_all(directory).context("Could not create friends folder.")?;
        let json = serde_json::to_string_pretty(self)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        std::io::Write::write_all(&mut temporary, json.as_bytes())?;
        std::io::Write::flush(&mut temporary)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(temporary.path(), fs::Permissions::from_mode(0o600));
        }
        temporary.persist(Self::path(directory))?;
        Ok(())
    }

    pub fn has_outgoing(&self, id: &str) -> bool {
        self.outgoing.iter().any(|request| request.id == id)
    }

    pub fn add_outgoing(&mut self, id: &str, name: &str, mc_username: &str) {
        if let Ok(id) = normalize_id(id)
            && !self.has_outgoing(&id)
        {
            self.outgoing.push(FriendRequest {
                id,
                name: clean_name(name),
                mc_username: mc_username.trim().chars().take(32).collect(),
                direction: Direction::Outgoing,
            });
        }
    }

    /// Update a placeholder name/mc_username when a peer accepts or replies.
    pub fn update_friend_identity(
        &mut self,
        id: &str,
        name: &str,
        mc_username: &str,
        placeholder_name: &str,
    ) -> bool {
        let Some(friend) = self.friends.iter_mut().find(|f| f.id == id) else {
            return false;
        };
        let mut changed = false;
        let clean_display = name.trim();
        if !clean_display.is_empty() && (friend.name == "Friend" || friend.name == placeholder_name)
        {
            friend.name = clean_name(clean_display);
            changed = true;
        }
        let clean_mc = mc_username.trim();
        if !clean_mc.is_empty() && friend.mc_username.trim().is_empty() {
            friend.mc_username = clean_mc.chars().take(32).collect();
            changed = true;
        }
        changed
    }

    pub fn is_friend(&self, id: &str) -> bool {
        self.friends.iter().any(|friend| friend.id == id)
    }

    /// Add by `EndpointId` or friend invite (see `invite`). Idempotent.
    pub fn add_friend(
        &mut self,
        id: &str,
        name: &str,
        mc_username: &str,
        added_unix: u64,
    ) -> Result<bool> {
        let id = normalize_id(id)?;
        if self.is_friend(&id) {
            return Ok(false);
        }
        let name = clean_name(name);
        // clear any matching pending requests
        self.incoming
            .retain(|request| normalize_id_or_self(&request.id, &id) != id);
        self.outgoing
            .retain(|request| normalize_id_or_self(&request.id, &id) != id);
        self.friends.push(Friend {
            id,
            name,
            mc_username: mc_username.trim().chars().take(32).collect(),
            presence: Presence::Offline,
            added_unix,
        });
        Ok(true)
    }

    pub fn remove_friend(&mut self, id: &str) {
        self.friends.retain(|friend| friend.id != id);
    }

    /// Accept an incoming request -> becomes a friend.
    pub fn accept(&mut self, id: &str, added_unix: u64) -> Result<bool> {
        let id = normalize_id(id)?;
        let Some(pos) = self.incoming.iter().position(|request| request.id == id) else {
            return Ok(false);
        };
        let request = self.incoming.remove(pos);
        let mc = if request.mc_username.is_empty() {
            request.name.clone()
        } else {
            request.mc_username.clone()
        };
        self.add_friend(&request.id, &request.name, &mc, added_unix)
    }

    /// Decline an incoming request.
    pub fn decline(&mut self, id: &str) -> bool {
        let before = self.incoming.len();
        self.incoming.retain(|request| request.id != id);
        before != self.incoming.len()
    }

    /// Record an incoming request (dedup; ignore self + existing friends).
    pub fn add_incoming(&mut self, id: &str, name: &str, mc_username: &str, own_id: &str) -> bool {
        let Ok(id) = normalize_id(id) else {
            return false;
        };
        if id == own_id || self.is_friend(&id) {
            return false;
        }
        if self.incoming.iter().any(|request| request.id == id)
            || self.incoming.len() >= MAX_INCOMING_REQUESTS
        {
            return false;
        }
        self.incoming.push(FriendRequest {
            id,
            name: clean_name(name),
            mc_username: strip_unsafe_chars(mc_username),
            direction: Direction::Incoming,
        });
        true
    }

    pub fn online_first(&mut self) {
        self.friends.sort_by(|a, b| {
            presence_rank(b.presence)
                .cmp(&presence_rank(a.presence))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }
}

fn presence_rank(presence: Presence) -> u8 {
    match presence {
        Presence::InGame => 2,
        Presence::Online => 1,
        Presence::Offline => 0,
    }
}

/// Validate + canonicalize an `EndpointId` string.
pub fn normalize_id(id: &str) -> Result<String> {
    let id = id.trim();
    // accept raw id OR `nebula-friend1:` invite handled by caller; here raw id.
    let parsed: EndpointId = id
        .parse()
        .with_context(|| "Not a valid Nebula friend ID.".to_owned())?;
    Ok(parsed.to_string())
}

fn normalize_id_or_self(id: &str, _self: &str) -> String {
    normalize_id(id).unwrap_or_else(|_| id.to_owned())
}

fn strip_unsafe_chars(input: &str) -> String {
    input
        .trim()
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    *c,
                    '\u{200E}'
                        | '\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                        | '\u{FEFF}'
                )
        })
        .take(32)
        .collect()
}

pub(crate) fn clean_name(name: &str) -> String {
    let cleaned = strip_unsafe_chars(name);
    if cleaned.is_empty() {
        "Friend".to_owned()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_id() -> String {
        // generate a real EndpointId string
        iroh::SecretKey::generate().public().to_string()
    }

    #[test]
    fn add_accept_decline_and_persist() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let own = sample_id();
        let friend = sample_id();
        let mut data = FriendsData::default();

        // incoming request -> accept -> friend
        assert!(data.add_incoming(&friend, "Alex", "AlexMC", &own));
        assert!(!data.add_incoming(&friend, "Alex", "AlexMC", &own)); // dedup
        assert!(!data.add_incoming(&own, "Me", "Me", &own)); // not self
        assert_eq!(data.incoming.len(), 1);
        assert!(data.accept(&friend, 123)?);
        assert!(data.is_friend(&friend));
        assert!(data.incoming.is_empty());

        // persistence round-trip
        data.save(directory.path())?;
        let loaded = FriendsData::load(directory.path());
        assert!(loaded.is_friend(&friend));

        // incoming decline
        let other = sample_id();
        assert!(data.add_incoming(&other, "Sam", "SamMC", &own));
        assert!(data.decline(&other));
        assert!(!data.is_friend(&other));
        Ok(())
    }

    #[test]
    fn add_friend_clears_matching_pending_incoming() -> Result<()> {
        let own = sample_id();
        let friend = sample_id();
        let mut data = FriendsData::default();
        assert!(data.add_incoming(&friend, "Alex", "AlexMC", &own));
        assert_eq!(data.incoming.len(), 1);
        // Adding the friend manually must not leave a stale pending request.
        data.add_friend(&friend, "Alex", "AlexMC", 1)?;
        assert!(data.is_friend(&friend));
        assert!(data.incoming.is_empty());
        Ok(())
    }
}
