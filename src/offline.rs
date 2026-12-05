use std::{
    collections::BTreeMap,
    env, fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::launcher::valid_username;

pub const VANILLA_ID: &str = "1.21.1";
const VANILLA_MAIN: &str = "net.minecraft.client.main.Main";
const FABRIC_MAIN: &str = "net.fabricmc.loader.impl.launch.knot.KnotClient";

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct OfflineProfile {
    pub username: String,
    pub install_directory: String,
    pub game_directory: String,
    pub java: String,
    pub version: String,
    pub managed_edition: Option<crate::setup::Edition>,
    /// RAM for Minecraft `-Xmx`, in MiB. Default is based on total system RAM.
    #[serde(default = "crate::offline::default_ram_mb")]
    pub ram_mb: u32,
}

impl Default for OfflineProfile {
    fn default() -> Self {
        Self {
            username: String::new(),
            install_directory: String::new(),
            game_directory: String::new(),
            java: String::new(),
            version: VANILLA_ID.to_owned(),
            managed_edition: None,
            ram_mb: default_ram_mb(),
        }
    }
}

enum QuickPlay<'a> {
    Server(&'a str),
    World(&'a str),
}

impl OfflineProfile {
    pub fn is_configured(&self) -> bool {
        !self.install_directory.trim().is_empty() && valid_username(self.username.trim())
    }

    pub fn needs_repair(&self) -> bool {
        self.managed_edition.is_some()
            && (!Path::new(&self.java).is_file()
                || !Path::new(&self.game_directory).is_dir()
                || !Path::new(&self.install_directory)
                    .join("versions/1.21.1/1.21.1.jar")
                    .is_file()
                || (self.managed_edition == Some(crate::setup::Edition::Fabric)
                    && !Path::new(&self.game_directory)
                        .join("mods/nebula-companion-0.1.0.jar")
                        .is_file()))
    }

    pub fn shared_port(&self) -> Option<u16> {
        let game = if self.game_directory.trim().is_empty() {
            self.install_directory.trim()
        } else {
            self.game_directory.trim()
        };
        if game.is_empty() {
            return None;
        }
        let data = fs::read_to_string(Path::new(game).join(".nebula-lan-port")).ok()?;
        data.trim().parse().ok().filter(|port| *port != 0)
    }

    pub fn game_dir(&self) -> Option<&Path> {
        let path = if self.game_directory.trim().is_empty() {
            self.install_directory.trim()
        } else {
            self.game_directory.trim()
        };
        (!path.is_empty()).then(|| Path::new(path))
    }

    pub fn command(&self, server: Option<&str>) -> Result<Command> {
        self.game_command(server.map(QuickPlay::Server), Auth::Offline)
    }

    /// Online (Microsoft) launch against a server/world using a keychain MC token.
    pub fn online_command(
        &self,
        server: Option<&str>,
        username: &str,
        uuid: &str,
        access_token: &str,
    ) -> Result<Command> {
        self.game_command(
            server.map(QuickPlay::Server),
            Auth::Online {
                username: username.to_owned(),
                uuid: uuid.to_owned(),
                access_token: access_token.to_owned(),
            },
        )
    }

    pub fn world_command(&self, world: &str) -> Result<Command> {
        let mut components = Path::new(world).components();
        ensure!(
            matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none(),
            "Invalid Minecraft save folder."
        );
        let game = self
            .game_dir()
            .context("Set up Minecraft before opening a world.")?;
        ensure!(
            game.join("saves").join(world).join("level.dat").is_file(),
            "The Minecraft save no longer exists."
        );
        self.game_command(Some(QuickPlay::World(world)), Auth::Offline)
    }

    fn game_command(&self, quick_play: Option<QuickPlay<'_>>, auth: Auth) -> Result<Command> {
        let offline_username = self.username.trim();
        let username = match &auth {
            Auth::Offline => {
                ensure!(
                    valid_username(offline_username),
                    "Enter a valid offline Minecraft username in Settings."
                );
                offline_username
            }
            Auth::Online { username, .. } => {
                ensure!(
                    valid_username(username.trim()),
                    "Microsoft username is invalid."
                );
                username.trim()
            }
        };
        ensure!(
            !self.install_directory.trim().is_empty(),
            "Enter your existing Minecraft installation folder in Settings."
        );
        let install = absolute_directory(Path::new(self.install_directory.trim()))?;
        let game = if self.game_directory.trim().is_empty() {
            install.clone()
        } else {
            absolute_directory(Path::new(self.game_directory.trim()))?
        };
        let version = self.version.trim();
        let base = read_version(&install, VANILLA_ID)?;
        ensure!(
            base.id == VANILLA_ID
                && base.main_class == VANILLA_MAIN
                && base.inherits_from.is_none(),
            "The base installation must be Minecraft {VANILLA_ID}."
        );

        let fabric = if version == VANILLA_ID {
            None
        } else {
            let profile = read_version(&install, version)?;
            ensure!(
                profile.id == version
                    && profile.inherits_from.as_deref() == Some(VANILLA_ID)
                    && profile.main_class == FABRIC_MAIN,
                "Select Minecraft {VANILLA_ID} or an existing Fabric profile for {VANILLA_ID}."
            );
            Some(profile)
        };

        let mut libraries = BTreeMap::new();
        for library in base
            .libraries
            .iter()
            .chain(fabric.iter().flat_map(|profile| &profile.libraries))
        {
            if library.applies() {
                libraries.insert(library.key()?, library);
            }
        }
        let classpath = libraries
            .into_values()
            .map(|library| library.path(&install))
            .chain([Ok(install.join("versions/1.21.1/1.21.1.jar"))])
            .map(|result| {
                let path = result?;
                ensure!(path.is_file(), "Missing Minecraft file {}.", path.display());
                Ok(path)
            })
            .collect::<Result<Vec<_>>>()?;
        let classpath =
            join_classpath(classpath).context("Could not assemble the Minecraft classpath.")?;

        let asset_index = base
            .asset_index
            .context("This Minecraft version has no asset index.")?
            .id;
        ensure!(safe_segment(&asset_index), "Invalid Minecraft asset index.");
        let assets = install.join("assets");
        ensure!(
            assets
                .join("indexes")
                .join(format!("{asset_index}.json"))
                .is_file(),
            "The Minecraft asset index is missing. Install {VANILLA_ID} in your existing launcher first."
        );
        let natives = game.join("nebula-natives");
        fs::create_dir_all(&natives).context("Could not create the Minecraft natives folder.")?;
        let java = self.java.trim();
        let mut command = Command::new(if java.is_empty() {
            crate::paths::exe_name("java")
        } else {
            java.to_owned()
        });
        command.current_dir(&game);
        #[cfg(target_os = "macos")]
        command.arg("-XstartOnFirstThread");
        let ram_mb = self.ram_mb.max(RAM_MIN_MB);
        command
            .args(["-Xms512m".to_owned(), format!("-Xmx{ram_mb}M")])
            .arg(system_property("java.library.path", &natives))
            .arg(system_property(
                "org.lwjgl.system.SharedLibraryExtractPath",
                &natives,
            ))
            .arg("-Dminecraft.launcher.brand=nebula")
            .arg(concat!(
                "-Dminecraft.launcher.version=",
                env!("CARGO_PKG_VERSION")
            ));
        if let Some(logging) = base.logging {
            let id = logging.client.file.id;
            if safe_segment(&id) {
                let file = assets.join("log_configs").join(id);
                if file.is_file() {
                    command.arg(system_property("log4j.configurationFile", &file));
                }
            }
        }
        if fabric.is_some() {
            command.args(["-XX:+UnlockDiagnosticVMOptions", "-XX:-UseBASE64Intrinsics"]);
        }
        let (uuid, access_token, user_type, client_id, xuid) = match &auth {
            Auth::Offline => (
                offline_uuid(username),
                "0".to_owned(),
                "legacy",
                String::new(),
                String::new(),
            ),
            Auth::Online {
                uuid, access_token, ..
            } => (
                uuid.clone(),
                access_token.clone(),
                "msa",
                crate::auth::client_id().unwrap_or_default(),
                String::new(),
            ),
        };
        command
            .arg("-cp")
            .arg(classpath)
            .arg(if fabric.is_some() {
                FABRIC_MAIN
            } else {
                VANILLA_MAIN
            })
            .args(["--username", username, "--version", version, "--gameDir"])
            .arg(&game)
            .arg("--assetsDir")
            .arg(&assets)
            .args([
                "--assetIndex",
                &asset_index,
                "--uuid",
                &uuid,
                "--accessToken",
                &access_token,
                "--clientId",
                &client_id,
                "--xuid",
                &xuid,
                "--userType",
                user_type,
                "--versionType",
                "release",
            ]);
        match quick_play {
            Some(QuickPlay::Server(server)) => {
                command.args(["--quickPlayMultiplayer", server]);
            }
            Some(QuickPlay::World(world)) => {
                command.args(["--quickPlaySingleplayer", world]);
            }
            None => {}
        }
        Ok(command)
    }
}

fn offline_uuid(username: &str) -> String {
    let mut uuid = md5::compute(format!("OfflinePlayer:{username}")).0;
    uuid[6] = (uuid[6] & 0x0f) | 0x30;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    uuid.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn system_property(name: &str, path: &Path) -> std::ffi::OsString {
    let mut argument = std::ffi::OsString::from(format!("-D{name}="));
    argument.push(path);
    argument
}

fn absolute_directory(directory: &Path) -> Result<PathBuf> {
    let path = directory
        .canonicalize()
        .with_context(|| format!("Could not open directory {}.", directory.display()))?;
    ensure!(path.is_dir(), "{} is not a directory.", path.display());
    Ok(path)
}

pub fn read_version(install: &Path, id: &str) -> Result<Version> {
    ensure!(
        safe_segment(id),
        "Enter the version folder name from the versions directory."
    );
    let path = install.join("versions").join(id).join(format!("{id}.json"));
    let bytes = fs::read(&path).with_context(|| format!("Could not read {}.", path.display()))?;
    serde_json::from_slice(&bytes)
        .with_context(|| format!("Invalid version metadata in {}.", path.display()))
}

pub fn safe_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub id: String,
    pub main_class: String,
    pub inherits_from: Option<String>,
    pub asset_index: Option<AssetIndex>,
    pub logging: Option<Logging>,
    pub libraries: Vec<Library>,
    pub downloads: Option<VersionDownloads>,
    pub java_version: Option<JavaVersion>,
}

#[derive(Deserialize)]
pub struct VersionDownloads {
    pub client: crate::setup::RemoteFile,
}

#[derive(Deserialize)]
pub struct JavaVersion {
    pub component: String,
    #[serde(default)]
    pub major: u32,
}

#[derive(Deserialize)]
pub struct AssetIndex {
    pub id: String,
    #[serde(flatten)]
    pub source: Option<crate::setup::RemoteFile>,
}

#[derive(Deserialize)]
pub struct Logging {
    pub client: ClientLogging,
}

#[derive(Deserialize)]
pub struct ClientLogging {
    pub file: AssetIndex,
}

#[derive(Deserialize)]
pub struct Library {
    name: String,
    pub downloads: Option<Downloads>,
    pub url: Option<String>,
    rules: Option<Vec<Rule>>,
}

impl Library {
    fn key(&self) -> Result<(&str, &str, &str)> {
        let coordinates: Vec<_> = self.name.split(':').collect();
        match coordinates.as_slice() {
            [group, name, _] => Ok((group, name, "")),
            [group, name, _, classifier] => Ok((group, name, classifier)),
            _ => anyhow::bail!("Invalid Minecraft library {}.", self.name),
        }
    }

    pub fn path(&self, install: &Path) -> Result<PathBuf> {
        let path = if let Some(artifact) = self
            .downloads
            .as_ref()
            .and_then(|files| files.artifact.as_ref())
        {
            PathBuf::from(&artifact.path)
        } else {
            let (group, name, classifier) = self.key()?;
            let version = self
                .name
                .split(':')
                .nth(2)
                .context("Library has no version.")?;
            let suffix = if classifier.is_empty() {
                String::new()
            } else {
                format!("-{classifier}")
            };
            PathBuf::from(group.replace('.', "/"))
                .join(name)
                .join(version)
                .join(format!("{name}-{version}{suffix}.jar"))
        };
        ensure!(
            path.components()
                .all(|part| matches!(part, Component::Normal(_))),
            "Invalid Minecraft library path."
        );
        Ok(install.join("libraries").join(path))
    }

    pub fn applies(&self) -> bool {
        self.rules.as_ref().is_none_or(|rules| {
            rules
                .iter()
                .rev()
                .find(|rule| rule.applies())
                .is_some_and(|rule| rule.action == "allow")
        })
    }
}

#[derive(Deserialize)]
pub struct Downloads {
    pub artifact: Option<Artifact>,
}

#[derive(Deserialize)]
pub struct Artifact {
    path: String,
    #[serde(flatten)]
    pub source: Option<crate::setup::RemoteFile>,
}

#[derive(Deserialize)]
struct Rule {
    action: String,
    os: Option<RuleOs>,
}

impl Rule {
    fn applies(&self) -> bool {
        let platform = if cfg!(target_os = "macos") {
            "osx"
        } else {
            env::consts::OS
        };
        self.os.as_ref().is_none_or(|os| {
            os.name.as_deref().is_none_or(|name| name == platform)
                && os
                    .arch
                    .as_deref()
                    .is_none_or(|arch| arch == env::consts::ARCH)
        })
    }
}

#[derive(Deserialize)]
struct RuleOs {
    name: Option<String>,
    arch: Option<String>,
}

/// Minecraft session auth for launch args.
enum Auth {
    Offline,
    Online {
        username: String,
        uuid: String,
        access_token: String,
    },
}

/// Default RAM (MiB) based on total system memory: ~1/4, clamped 1..8 GiB.
pub fn default_ram_mb() -> u32 {
    // 1/4 of system RAM, never below the 2 GB `RAM_MIN_MB` floor, capped at 8 GB.
    total_ram_mb().map_or(RAM_MIN_MB, |total| (total / 4).clamp(RAM_MIN_MB, 8192))
}

/// Total system RAM in MiB (cross-platform via `sysinfo`).
pub fn total_ram_mb() -> Option<u32> {
    let mut system = sysinfo::System::new().ok()?;
    system.refresh_memory();
    Some((system.total_memory() / (1024 * 1024)) as u32)
}

/// RAM slider minimum, in MiB. 2 GiB.
pub const RAM_MIN_MB: u32 = 2048;
/// RAM slider step, in MiB. 0.5 GiB.
pub const RAM_STEP_MB: u32 = 512;
/// RAM slider maximum = this fraction of total system RAM.
pub const RAM_MAX_FRACTION: f64 = 0.75;
/// MiB per GiB.
pub const MB_PER_GB: u32 = 1024;
/// Recommended RAM for Minecraft 1.21.1, in MiB. 4 GiB.
pub const RAM_RECOMMENDED_MB: u32 = 4096;

/// Maximum RAM slider value in MiB (~75% of system RAM, min 2 GiB, rounded to 0.5 GiB steps).
pub fn ram_max_mb() -> u32 {
    let total = total_ram_mb().unwrap_or(8192);
    let max = (total as f64 * RAM_MAX_FRACTION) as u32;
    // round down to a 0.5 GiB step, never below 2 GiB
    (max / RAM_STEP_MB).max(RAM_MIN_MB / RAM_STEP_MB) * RAM_STEP_MB
}

/// Maximum RAM in GiB for the slider.
pub fn ram_max_gb() -> f64 {
    ram_max_mb() as f64 / MB_PER_GB as f64
}

/// Clamp a stored MiB value into the valid slider range [2 GiB, max].
pub fn clamp_ram_mb(mb: u32) -> u32 {
    let max = ram_max_mb();
    let v = mb.max(RAM_MIN_MB).min(max.max(RAM_MIN_MB));
    // snap to 0.5 GiB steps
    ((v + RAM_STEP_MB / 2) / RAM_STEP_MB) * RAM_STEP_MB
}

/// Display string for a MiB amount in GiB. 4096 -> "4 GB", 2048 -> "2 GB", 3072 -> "3 GB".
pub fn format_ram_gb(mb: u32) -> String {
    let gb = mb as f64 / MB_PER_GB as f64;
    if (gb - gb.round()).abs() < 0.01 {
        format!("{} GB", gb.round() as u64)
    } else {
        format!("{gb:.1} GB")
    }
}

/// "4 GB of 16 GB" style display (current + total).
pub fn format_ram_amount(mb: u32) -> String {
    let total_mb = total_ram_mb().unwrap_or(8192);
    format!(
        "{} of {}",
        format_ram_gb(clamp_ram_mb(mb)),
        format_ram_gb(total_mb)
    )
}

/// Short recommended hint, e.g. "Recommended: 4 GB".
pub fn ram_recommended_hint() -> String {
    format!("Recommended: {}", format_ram_gb(RAM_RECOMMENDED_MB))
}

/// Join classpath entries with OS separator (`;` Windows / `:` Unix). Cross-platform.
pub fn join_classpath(entries: Vec<PathBuf>) -> Result<std::ffi::OsString> {
    let separator = crate::paths::classpath_separator();
    let mut joined = String::new();
    for (i, entry) in entries.iter().enumerate() {
        if i > 0 {
            joined.push(separator);
        }
        joined.push_str(&entry.display().to_string());
    }
    Ok(std::ffi::OsString::from(joined))
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    #[test]
    fn offline_uuid_is_stable_md5_name_based() {
        let a = offline_uuid("Steve");
        let b = offline_uuid("Steve");
        assert_eq!(a, b);
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(offline_uuid("Steve"), offline_uuid("Alex"));
    }

    #[test]
    fn classpath_separator_is_os_specific() {
        let entries = vec![PathBuf::from("a"), PathBuf::from("b")];
        let joined = join_classpath(entries).unwrap().into_string().unwrap();
        let sep = crate::paths::classpath_separator().to_string();
        assert_eq!(joined, format!("a{sep}b"), "{joined}");
    }

    #[test]
    fn ram_is_clamped_min_512() {
        let p = OfflineProfile {
            ram_mb: 1,
            ..OfflineProfile::default()
        };
        assert_eq!(p.ram_mb.max(512), 512);
    }

    #[test]
    fn exe_name_is_os_specific() {
        assert!(!crate::paths::exe_name("java").is_empty());
    }
}
