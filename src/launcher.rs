use std::{
    io,
    net::{IpAddr, SocketAddr},
    process::{Child, Command},
};

use serde::{Deserialize, Serialize};

use crate::offline::OfflineProfile;

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Serialize)]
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
    /// UI theme preset (Midnight / OLED / Light).
    #[serde(default)]
    pub theme_preset: crate::theme::ThemePreset,
    /// UI accent color preset.
    #[serde(default)]
    pub accent_preset: crate::theme::AccentPreset,
    /// Installed library view mode (`true` = Grid, `false` = List).
    #[serde(default = "default_true")]
    pub library_grid_view: bool,
    /// Active custom instance ID (from Instance Manager), if selected.
    #[serde(default)]
    pub active_instance: Option<String>,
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
            first_run_complete: false,
            language: default_language(),
            check_for_updates: true,
            friends_enabled: true,
            auto_host_lan: true,
            setups: std::collections::BTreeMap::new(),
            theme_preset: crate::theme::ThemePreset::default(),
            accent_preset: crate::theme::AccentPreset::default(),
            library_grid_view: true,
            active_instance: None,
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
    ) -> Result<Child, String> {
        match self.mode {
            LaunchMode::Offline => {
                return pack
                    .unwrap_or(&self.offline)
                    .command(address, skin_port)
                    .and_then(|mut command| {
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
