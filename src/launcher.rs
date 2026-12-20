use std::{
    io,
    net::{IpAddr, SocketAddr},
    process::{Child, Command},
};

use serde::{Deserialize, Serialize};

use crate::offline::OfflineProfile;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum LaunchMode {
    #[default]
    Prism,
    Offline,
    /// Microsoft account (online servers). Tokens in OS keychain; public name/uuid here.
    Microsoft,
}

/// Per-setup preferences for the Installed library (no saves or game files).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct SetupPrefs {
    #[serde(default)]
    pub favorite: bool,
    /// RAM override in MB for this setup; `None` uses the launcher default.
    #[serde(default)]
    pub ram_mb: Option<u32>,
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Profile {
    pub mode: LaunchMode,
    pub offline: OfflineProfile,
    pub active_pack: Option<String>,
    pub prism_path: String,
    pub instance: String,
    /// Microsoft public account info (secret tokens live in OS keychain, not here).
    #[serde(default)]
    pub microsoft_username: String,
    #[serde(default)]
    pub microsoft_uuid: String,
    pub friends: Vec<Friend>,
    /// UI: disable animated background + transitions.
    pub reduce_motion: bool,
    /// UI: show the cosmic opening animation when the launcher starts.
    #[serde(default = "default_true")]
    pub show_opening_animation: bool,
    /// First-run welcome wizard completed.
    #[serde(default)]
    pub first_run_complete: bool,
    /// Language-ready; `en` currently. Strings go through `i18n::tr`.
    #[serde(default = "default_language")]
    pub language: String,
    /// Phase 7: check GitHub Releases for updates on start. Default on; user can disable.
    #[serde(default = "default_true")]
    pub check_for_updates: bool,
    /// Friends network: direct + optional public relay. User can turn off.
    #[serde(default = "default_true")]
    pub friends_enabled: bool,
    /// Automatically start world sharing when an Open to LAN port is detected.
    #[serde(default = "default_true")]
    pub auto_host_lan: bool,
    /// Per-setup favorites / RAM, keyed by pack id or `main` for the base setup.
    #[serde(default)]
    pub setups: std::collections::BTreeMap<String, SetupPrefs>,
    /// UI theme preset (Obsidian / Smash / Ender / Nether / Moss / Twilight / OLED / Paper).
    #[serde(default)]
    pub theme_preset: crate::theme::ThemePreset,
    /// UI accent color preset.
    #[serde(default)]
    pub accent_preset: crate::theme::AccentPreset,
    /// UI corner style (`Pixel Sharp` vs `Modern Soft`).
    #[serde(default)]
    pub corner_style: crate::theme::CornerStyle,
    /// Installed library view mode (`true` = Grid, `false` = List).
    #[serde(default = "default_true")]
    pub library_grid_view: bool,
    /// Active custom instance ID (from Instance Manager), if selected.
    #[serde(default)]
    pub active_instance: Option<String>,
    /// Saved offline player profiles (username + skin + Classic/Slim) for 1-click switching.
    #[serde(default)]
    pub saved_accounts: Vec<SavedOfflineAccount>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SavedOfflineAccount {
    pub username: String,
    #[serde(default)]
    pub skin_path: String,
    #[serde(default)]
    pub skin_slim: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            mode: LaunchMode::default(),
            offline: OfflineProfile::default(),
            active_pack: None,
            prism_path: String::new(),
            instance: String::new(),
            microsoft_username: String::new(),
            microsoft_uuid: String::new(),
            friends: Vec::new(),
            reduce_motion: false,
            show_opening_animation: true,
            first_run_complete: false,
            language: default_language(),
            check_for_updates: true,
            friends_enabled: true,
            auto_host_lan: true,
            setups: std::collections::BTreeMap::new(),
            theme_preset: crate::theme::ThemePreset::default(),
            accent_preset: crate::theme::AccentPreset::default(),
            corner_style: crate::theme::CornerStyle::default(),
            library_grid_view: true,
            active_instance: None,
            saved_accounts: Vec::new(),
        }
    }
}

fn default_language() -> String {
    "en".to_owned()
}
fn default_true() -> bool {
    true
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Friend {
    pub name: String,
    pub address: String,
}

impl Profile {
    pub fn save_current_offline_account(&mut self) -> Result<String, &'static str> {
        let name = self.offline.username.trim().to_owned();
        if !valid_username(&name) {
            return Err("Username must be 3-16 letters, numbers, or underscores.");
        }
        let entry = SavedOfflineAccount {
            username: name.clone(),
            skin_path: self.offline.skin_path.clone(),
            skin_slim: self.offline.skin_slim,
        };
        if let Some(existing) = self
            .saved_accounts
            .iter_mut()
            .find(|acc| acc.username.eq_ignore_ascii_case(&name))
        {
            *existing = entry;
        } else {
            self.saved_accounts.push(entry);
        }
        Ok(name)
    }

    pub fn add_and_select_offline_account(
        &mut self,
        username: &str,
    ) -> Result<String, &'static str> {
        let name = username.trim().to_owned();
        if !valid_username(&name) {
            return Err("Username must be 3-16 letters, numbers, or underscores.");
        }
        // Snapshot current active account before creating/switching if valid & unsaved.
        if valid_username(self.offline.username.trim())
            && !self.saved_accounts.iter().any(|a| {
                a.username
                    .eq_ignore_ascii_case(self.offline.username.trim())
            })
        {
            let _ = self.save_current_offline_account();
        }
        if let Some(existing) = self
            .saved_accounts
            .iter()
            .find(|a| a.username.eq_ignore_ascii_case(&name))
            .cloned()
        {
            self.mode = LaunchMode::Offline;
            self.offline.username = existing.username.clone();
            self.offline.skin_path = existing.skin_path;
            self.offline.skin_slim = existing.skin_slim;
            return Ok(existing.username);
        }
        self.mode = LaunchMode::Offline;
        self.offline.username = name.clone();
        self.offline.skin_path.clear();
        self.offline.skin_slim = false;
        self.saved_accounts.push(SavedOfflineAccount {
            username: name.clone(),
            skin_path: String::new(),
            skin_slim: false,
        });
        Ok(name)
    }

    pub fn select_offline_account(&mut self, username: &str) -> bool {
        let Some(chosen) = self
            .saved_accounts
            .iter()
            .find(|acc| acc.username.eq_ignore_ascii_case(username))
            .cloned()
        else {
            return false;
        };
        // Persist edits on the currently active saved account before switching away.
        let current = self.offline.username.trim().to_owned();
        if valid_username(&current) && !current.eq_ignore_ascii_case(&chosen.username) {
            let _ = self.save_current_offline_account();
        }
        self.mode = LaunchMode::Offline;
        self.offline.username = chosen.username;
        self.offline.skin_path = chosen.skin_path;
        self.offline.skin_slim = chosen.skin_slim;
        true
    }

    pub fn remove_saved_offline_account(&mut self, username: &str) {
        self.saved_accounts
            .retain(|acc| !acc.username.eq_ignore_ascii_case(username));
    }

    pub fn add_friend(&mut self, name: &str, address: &str) -> Result<(), &'static str> {
        let name = name.trim();
        let address = address.trim();

        if !valid_username(name) {
            return Err("Enter a Minecraft username with 3–16 letters, numbers, or underscores.");
        }

        if !address.is_empty() && !valid_address(address) {
            return Err("Enter a server address such as play.example.net:25565.");
        }

        if self
            .friends
            .iter()
            .any(|friend| friend.name.eq_ignore_ascii_case(name))
        {
            return Err("That friend is already saved. Use Edit to update their address.");
        }

        self.friends.push(Friend {
            name: name.to_owned(),
            address: address.to_owned(),
        });
        Ok(())
    }

    pub fn is_configured(&self) -> bool {
        match self.mode {
            LaunchMode::Prism => !self.instance.trim().is_empty(),
            LaunchMode::Offline => self.offline.is_configured(),
            LaunchMode::Microsoft => {
                !self.microsoft_username.trim().is_empty()
                    && !self.microsoft_uuid.trim().is_empty()
                    && !self.offline.install_directory.trim().is_empty()
            }
        }
    }

    pub fn launch(
        &self,
        address: Option<&str>,
        pack: Option<&OfflineProfile>,
        skin_port: Option<u16>,
        overlay_token: Option<&str>,
    ) -> Result<Child, String> {
        match self.mode {
            LaunchMode::Offline => {
                return pack
                    .unwrap_or(&self.offline)
                    .command(address, skin_port)
                    .and_then(|mut command| {
                        if let Some(token) = overlay_token {
                            command.env(crate::overlay::OVERLAY_TOKEN_ENV, token);
                        }
                        command
                            .spawn()
                            .map_err(|error| anyhow::anyhow!("Could not start Java. {error}"))
                    })
                    .map_err(|error| format!("{error:#}"));
            }
            LaunchMode::Microsoft => {
                let profile = pack.unwrap_or(&self.offline);
                let token = crate::auth::minecraft_token().map_err(|e| format!("{e:#}"))?;
                let username = self.microsoft_username.trim();
                let uuid = self.microsoft_uuid.trim();
                if username.is_empty() || uuid.is_empty() {
                    return Err("Sign in with Microsoft first.".to_owned());
                }
                return profile
                    .online_command(address, username, uuid, &token)
                    .and_then(|mut command| {
                        if let Some(overlay_tok) = overlay_token {
                            command.env(crate::overlay::OVERLAY_TOKEN_ENV, overlay_tok);
                        }
                        command
                            .spawn()
                            .map_err(|error| anyhow::anyhow!("Could not start Java. {error}"))
                    })
                    .map_err(|error| format!("{error:#}"));
            }
            LaunchMode::Prism => {}
        }

        let instance = self.instance.trim();
        if instance.is_empty() {
            return Err("Enter your Prism instance ID in Settings.".to_owned());
        }

        let mut command = prism_command(self.prism_path.trim());
        command.arg(format!("--launch={instance}"));
        if let Some(address) = address {
            command.arg(format!("--server={address}"));
        }
        if let Some(token) = overlay_token {
            command.env(crate::overlay::OVERLAY_TOKEN_ENV, token);
        }

        command.spawn().map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => {
                "Prism Launcher was not found. Set its executable path in Settings.".to_owned()
            }
            _ => format!("Could not start Prism Launcher. {error}"),
        })
    }
}

fn prism_command(path: &str) -> Command {
    if path == "flatpak" && cfg!(target_os = "linux") {
        let mut command = Command::new("flatpak");
        command.args(["run", "org.prismlauncher.PrismLauncher"]);
        return command;
    }

    if path.is_empty() {
        return Command::new(crate::paths::exe_name("prismlauncher"));
    }

    Command::new(path)
}

pub fn valid_username(name: &str) -> bool {
    (3..=16).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

pub fn open_folder(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

pub fn valid_address(address: &str) -> bool {
    if address.parse::<IpAddr>().is_ok() || address.parse::<SocketAddr>().is_ok() {
        return true;
    }

    let host = match address.split_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok_and(|port| port != 0) => host,
        Some(_) => return false,
        None => address,
    };

    let host = host.strip_suffix('.').unwrap_or(host);
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_offline_accounts_save_switch_and_remove() {
        let mut profile = Profile {
            mode: LaunchMode::Offline,
            offline: OfflineProfile {
                username: "PlayerOne".to_owned(),
                skin_path: "/tmp/one.png".to_owned(),
                skin_slim: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            profile.save_current_offline_account(),
            Ok("PlayerOne".to_owned())
        );
        assert_eq!(
            profile.add_and_select_offline_account("AltBuilder"),
            Ok("AltBuilder".to_owned())
        );
        assert_eq!(profile.offline.username, "AltBuilder");
        assert!(profile.offline.skin_path.is_empty());
        assert!(!profile.offline.skin_slim);
        assert_eq!(profile.saved_accounts.len(), 2);

        assert!(profile.select_offline_account("PlayerOne"));
        assert_eq!(profile.offline.username, "PlayerOne");
        assert_eq!(profile.offline.skin_path, "/tmp/one.png");
        assert!(profile.offline.skin_slim);

        profile.remove_saved_offline_account("AltBuilder");
        assert_eq!(profile.saved_accounts.len(), 1);
        assert_eq!(profile.saved_accounts[0].username, "PlayerOne");
    }

    #[test]
    fn saved_offline_accounts_persist_edits_and_reject_invalid_names() {
        let mut profile = Profile {
            mode: LaunchMode::Prism,
            offline: OfflineProfile {
                username: "  BuilderOne  ".to_owned(),
                skin_path: "/tmp/a.png".to_owned(),
                skin_slim: false,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            profile.save_current_offline_account(),
            Ok("BuilderOne".to_owned())
        );
        // Trimming + case-insensitive update avoids duplicates.
        profile.offline.username = "builderone".to_owned();
        profile.offline.skin_slim = true;
        assert_eq!(
            profile.save_current_offline_account(),
            Ok("builderone".to_owned())
        );
        assert_eq!(profile.saved_accounts.len(), 1);

        // Creating a second profile and editing it before switching back preserves edits.
        assert_eq!(
            profile.add_and_select_offline_account("BuilderTwo"),
            Ok("BuilderTwo".to_owned())
        );
        assert_eq!(profile.mode, LaunchMode::Offline);
        profile.offline.skin_path = "/tmp/two.png".to_owned();
        assert!(profile.select_offline_account("BUILDERONE"));
        assert!(profile.offline.skin_slim);

        assert!(profile.select_offline_account("BuilderTwo"));
        assert_eq!(profile.offline.skin_path, "/tmp/two.png");

        // Invalid usernames are rejected cleanly without modifying saved accounts.
        assert!(profile.add_and_select_offline_account("ab").is_err());
        assert!(profile.add_and_select_offline_account("bad name").is_err());
        assert_eq!(profile.saved_accounts.len(), 2);
    }
}
