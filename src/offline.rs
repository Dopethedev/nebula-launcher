use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    env, fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::launcher::valid_username;
use crate::setup::loaders::LoaderKind;

pub const VANILLA_ID: &str = "1.21.1";
const FABRIC_MAIN: &str = "net.fabricmc.loader.impl.launch.knot.KnotClient";

#[derive(Clone, Deserialize, Serialize)]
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
    /// Optional local 64x64 or 64x32 PNG skin path for offline avatar preview & in-game skin.
    #[serde(default)]
    pub skin_path: String,
    /// Use slim (Alex) arm model when rendering custom offline skin in-game.
    #[serde(default)]
    pub skin_slim: bool,
    /// Optional extra JVM arguments per setup.
    #[serde(default)]
    pub jvm_args: String,
    /// Enable tuned low-overhead G1GC JVM flags for low-end PCs.
    #[serde(default)]
    pub low_end_mode: bool,
    /// Smart garbage-collector preset (`Auto`, `LowEndG1`, `StandardG1`, `HighEndZgc`).
    #[serde(default)]
    pub jvm_preset: JvmPreset,
    /// Optional wrapper command prefix (e.g. `gamemoderun mangohud`).
    #[serde(default)]
    pub wrapper_command: String,
    /// Optional window resolution override.
    #[serde(default)]
    pub window_width: Option<u32>,
    #[serde(default)]
    pub window_height: Option<u32>,
    /// Mod loader used by this profile (Vanilla / Fabric / Quilt / Forge / NeoForge).
    #[serde(default)]
    pub loader: LoaderKind,
    /// Specific loader version string (e.g. "0.16.14", "52.0.38", "21.1.77").
    #[serde(default)]
    pub loader_version: Option<String>,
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
            skin_path: String::new(),
            skin_slim: false,
            jvm_args: String::new(),
            low_end_mode: false,
            jvm_preset: JvmPreset::Auto,
            wrapper_command: String::new(),
            window_width: None,
            window_height: None,
            loader: LoaderKind::Vanilla,
            loader_version: None,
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
        let base_id = self.base_mc_version();
        self.managed_edition.is_some()
            && (crate::setup::runtime::resolve_java_executable(&self.java).is_none()
                || !Path::new(&self.game_directory).is_dir()
                || !Path::new(&self.install_directory)
                    .join("versions")
                    .join(base_id.as_ref())
                    .join(format!("{base_id}.jar"))
                    .is_file()
                || (self.managed_edition == Some(crate::setup::Edition::Fabric)
                    && base_id.as_ref() == VANILLA_ID
                    && !Path::new(&self.game_directory)
                        .join("mods/nebula-companion-0.1.0.jar")
                        .is_file()))
    }

    pub fn base_mc_version(&self) -> Cow<'_, str> {
        let install = Path::new(self.install_directory.trim());
        let v = self.version.trim();
        if !v.is_empty()
            && let Ok(meta) = read_version(install, v)
            && let Some(parent) = meta.inherits_from
        {
            return Cow::Owned(parent);
        }
        // Fast non-allocating inference when version JSON isn't read yet
        if let Some(rest) = v.strip_prefix("fabric-loader-")
            && let Some((_, mc)) = rest.rsplit_once('-')
        {
            return Cow::Borrowed(mc);
        }
        if let Some(rest) = v.strip_prefix("quilt-loader-")
            && let Some((_, mc)) = rest.rsplit_once('-')
        {
            return Cow::Borrowed(mc);
        }
        if let Some((mc, _)) = v.split_once("-forge-") {
            return Cow::Borrowed(mc);
        }
        Cow::Borrowed(if v.is_empty() { VANILLA_ID } else { v })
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

    pub fn command(&self, server: Option<&str>, skin_port: Option<u16>) -> Result<Command> {
        self.game_command(server.map(QuickPlay::Server), Auth::Offline, skin_port)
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
            None,
        )
    }

    pub fn world_command(&self, world: &str, skin_port: Option<u16>) -> Result<Command> {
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
        let base_id = self.base_mc_version().trim().to_owned();
        ensure!(
            supports_quick_play(&base_id),
            "Direct singleplayer world launch requires Minecraft 1.20 or newer."
        );
        self.game_command(Some(QuickPlay::World(world)), Auth::Offline, skin_port)
    }

    fn game_command(
        &self,
        quick_play: Option<QuickPlay<'_>>,
        auth: Auth,
        skin_port: Option<u16>,
    ) -> Result<Command> {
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
        let primary = read_version(&install, version)?;
        let (base, loader_profile) = if let Some(parent_id) = &primary.inherits_from {
            let parent = read_version(&install, parent_id)?;
            ensure!(
                parent.inherits_from.is_none(),
                "Nested version inheritance is not supported."
            );
            (parent, Some(primary))
        } else {
            (primary, None)
        };
        let base_id = base.id.clone();

        // Merge libraries: loader libraries override matching base coordinates.
        let mut libraries = BTreeMap::new();
        for library in base
            .libraries
            .iter()
            .chain(loader_profile.iter().flat_map(|profile| &profile.libraries))
        {
            if library.applies() {
                libraries.insert(library.key()?, library);
            }
        }

        let natives = game.join("nebula-natives");
        fs::create_dir_all(&natives).context("Could not create the Minecraft natives folder.")?;

        let mut cp_entries = Vec::new();
        for library in libraries.into_values() {
            if let Some(native_path) = library.native_path(&install)? {
                ensure!(
                    native_path.is_file(),
                    "Missing Minecraft native file {}.",
                    native_path.display()
                );
                extract_native_jar(
                    &native_path,
                    &natives,
                    library
                        .extract
                        .as_ref()
                        .map(|e| e.exclude.as_slice())
                        .unwrap_or(&[]),
                )?;
            }
            let has_artifact = library
                .downloads
                .as_ref()
                .is_none_or(|d| d.artifact.is_some() || d.classifiers.is_none());
            if has_artifact {
                let path = library.path(&install)?;
                ensure!(path.is_file(), "Missing Minecraft file {}.", path.display());
                cp_entries.push(path);
            }
        }
        let client_jar = install
            .join("versions")
            .join(&base_id)
            .join(format!("{base_id}.jar"));
        ensure!(
            client_jar.is_file(),
            "Missing Minecraft file {}.",
            client_jar.display()
        );
        cp_entries.push(client_jar);

        let classpath =
            join_classpath(cp_entries).context("Could not assemble the Minecraft classpath.")?;

        let asset_index = base
            .asset_index
            .clone()
            .context("This Minecraft version has no asset index.")?
            .id;
        ensure!(safe_segment(&asset_index), "Invalid Minecraft asset index.");
        let assets = install.join("assets");
        ensure!(
            assets
                .join("indexes")
                .join(format!("{asset_index}.json"))
                .is_file(),
            "The Minecraft asset index is missing. Install {base_id} first."
        );

        let java = self.java.trim();
        let java_bin = if java.is_empty() {
            crate::paths::exe_name("java")
        } else {
            java.to_owned()
        };
        let mut command = build_launch_command(&self.wrapper_command, &java_bin);
        // Prevent external JVM env overrides from leaking into Minecraft (matches SKLauncher 4.0).
        command
            .env_remove("JAVA_TOOL_OPTIONS")
            .env_remove("_JAVA_OPTIONS")
            .env_remove("JAVA_OPTIONS");
        command.current_dir(&game);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());

        let ram_mb = self.ram_mb.max(RAM_MIN_MB);
        let java_major = detect_java_major(Path::new(&java_bin));
        let use_matched_xms =
            self.low_end_mode || self.jvm_preset != JvmPreset::Auto || ram_mb >= 2048;
        let xms_mb = if use_matched_xms { ram_mb } else { 512 };
        command.args([format!("-Xms{xms_mb}M"), format!("-Xmx{ram_mb}M")]);

        if let Some(logging) = base
            .logging
            .as_ref()
            .or_else(|| loader_profile.as_ref().and_then(|l| l.logging.as_ref()))
        {
            let id = &logging.client.file.id;
            if safe_segment(id) {
                let file = assets.join("log_configs").join(id);
                if file.is_file() {
                    command.arg(system_property("log4j.configurationFile", &file));
                }
            }
        }

        let main_class = loader_profile
            .as_ref()
            .map(|l| l.main_class.as_str())
            .unwrap_or(base.main_class.as_str());
        if main_class == FABRIC_MAIN || main_class.contains("quilt") {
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

        let mut features = HashMap::new();
        features.insert("is_demo_user", false);
        let custom_res = self.window_width.is_some() && self.window_height.is_some();
        features.insert("has_custom_resolution", custom_res);
        features.insert(
            "has_quick_plays_support",
            quick_play.is_some() && supports_quick_play(&base_id),
        );
        features.insert(
            "is_quick_play_singleplayer",
            matches!(quick_play, Some(QuickPlay::World(_))) && supports_quick_play(&base_id),
        );
        features.insert(
            "is_quick_play_multiplayer",
            matches!(quick_play, Some(QuickPlay::Server(_))) && supports_quick_play(&base_id),
        );

        let mut vars = HashMap::new();
        vars.insert("auth_player_name", username.to_owned());
        vars.insert("version_name", version.to_owned());
        vars.insert("game_directory", game.display().to_string());
        vars.insert("assets_root", assets.display().to_string());
        vars.insert("assets_dir", assets.display().to_string());
        vars.insert(
            "game_assets",
            assets.join("virtual/legacy").display().to_string(),
        );
        vars.insert("assets_index_name", asset_index.clone());
        vars.insert("auth_uuid", uuid);
        vars.insert("auth_access_token", access_token);
        vars.insert("auth_session", "0".to_owned());
        vars.insert("clientid", client_id);
        vars.insert("auth_xuid", xuid);
        vars.insert("user_type", user_type.to_owned());
        vars.insert("user_properties", "{}".to_owned());
        vars.insert(
            "version_type",
            base.version_type
                .clone()
                .unwrap_or_else(|| "release".to_owned()),
        );
        vars.insert("natives_directory", natives.display().to_string());
        vars.insert("launcher_name", "nebula".to_owned());
        vars.insert("launcher_version", env!("CARGO_PKG_VERSION").to_owned());
        vars.insert("classpath", classpath.to_string_lossy().into_owned());
        vars.insert(
            "library_directory",
            install.join("libraries").display().to_string(),
        );
        vars.insert(
            "classpath_separator",
            crate::paths::classpath_separator().to_string(),
        );
        if let (Some(w), Some(h)) = (self.window_width, self.window_height) {
            vars.insert("resolution_width", w.to_string());
            vars.insert("resolution_height", h.to_string());
        }
        if let Some(QuickPlay::World(world)) = quick_play {
            vars.insert("quickPlaySingleplayer", world.to_owned());
        }
        if let Some(QuickPlay::Server(server)) = quick_play {
            vars.insert("quickPlayMultiplayer", server.to_owned());
        }

        if matches!(auth, Auth::Offline)
            && let Some(port) = skin_port
        {
            let agent_root = install.parent().unwrap_or(&install);
            if let Ok(agent_jar) = crate::skin_server::ensure_skin_agent(agent_root) {
                command.arg(format!("-javaagent:{}", agent_jar.display()));
                command.arg(format!("-Dnebula.skin.port={port}"));
                command.arg(format!(
                    "-Dminecraft.api.session.host=http://127.0.0.1:{port}"
                ));
                command.arg(format!(
                    "-Dminecraft.api.services.host=http://127.0.0.1:{port}"
                ));
            }
        }

        // Smart JVM GC preset flags (skipped if user supplied a custom GC flag).
        command.args(jvm_preset_args(
            self.jvm_preset,
            ram_mb,
            self.low_end_mode,
            &self.jvm_args,
            java_major,
        ));

        // Extra user-supplied JVM args (before Mojang/loader JVM args).
        for arg in split_shell_args(&self.jvm_args) {
            command.arg(arg);
        }

        // JVM arguments: if neither base nor loader supplies `arguments.jvm`, add standard defaults.
        let mut has_jvm_args = false;
        let mut added_cp = false;
        for arg_list in [
            base.arguments.as_ref().map(|a| &a.jvm),
            loader_profile
                .as_ref()
                .and_then(|l| l.arguments.as_ref())
                .map(|a| &a.jvm),
        ]
        .into_iter()
        .flatten()
        {
            if !arg_list.is_empty() {
                has_jvm_args = true;
            }
            for item in arg_list {
                for expanded in item.expand(&features, &vars) {
                    if expanded == "-cp" || expanded == "-classpath" {
                        added_cp = true;
                    }
                    command.arg(expanded);
                }
            }
        }
        if !has_jvm_args {
            #[cfg(target_os = "macos")]
            command.arg("-XstartOnFirstThread");
            command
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
        }
        if !added_cp {
            command.arg("-cp").arg(&classpath);
        }

        command.arg(main_class);

        // Game arguments: modern `arguments.game` OR legacy `minecraftArguments`.
        let mut has_game_args = false;
        for arg_list in [
            base.arguments.as_ref().map(|a| &a.game),
            loader_profile
                .as_ref()
                .and_then(|l| l.arguments.as_ref())
                .map(|a| &a.game),
        ]
        .into_iter()
        .flatten()
        {
            if !arg_list.is_empty() {
                has_game_args = true;
                for item in arg_list {
                    for expanded in item.expand(&features, &vars) {
                        command.arg(expanded);
                    }
                }
            }
        }
        if !has_game_args {
            let legacy_str = loader_profile
                .as_ref()
                .and_then(|l| l.minecraft_arguments.as_deref())
                .or(base.minecraft_arguments.as_deref());
            if let Some(legacy) = legacy_str {
                for token in legacy.split_whitespace() {
                    command.arg(substitute_vars(token, &vars));
                }
            } else {
                command
                    .args(["--username", username, "--version", version, "--gameDir"])
                    .arg(&game)
                    .arg("--assetsDir")
                    .arg(&assets)
                    .args([
                        "--assetIndex",
                        &asset_index,
                        "--uuid",
                        &vars["auth_uuid"],
                        "--accessToken",
                        &vars["auth_access_token"],
                        "--clientId",
                        &vars["clientid"],
                        "--xuid",
                        &vars["auth_xuid"],
                        "--userType",
                        user_type,
                        "--versionType",
                        &vars["version_type"],
                    ]);
            }
        }

        // Ensure custom resolution / QuickPlay work even on versions whose manifest omits them.
        if custom_res
            && !has_game_args
            && let (Some(w), Some(h)) = (self.window_width, self.window_height)
        {
            command.args(["--width", &w.to_string(), "--height", &h.to_string()]);
        }
        match quick_play {
            Some(QuickPlay::Server(server)) => {
                if !supports_quick_play(&base_id) {
                    let (host, port) = split_legacy_server_address(server);
                    command.args(["--server", host, "--port", port]);
                } else if !has_game_args {
                    command.args(["--quickPlayMultiplayer", server]);
                }
            }
            Some(QuickPlay::World(world)) if supports_quick_play(&base_id) && !has_game_args => {
                command.args(["--quickPlaySingleplayer", world]);
            }
            Some(QuickPlay::World(_)) | None => {}
        }
        Ok(command)
    }
}

/// Hardware-aware JVM garbage-collector presets.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum JvmPreset {
    /// Picks LowEndG1 (≤4 GB or low-end mode), HighEndZgc (≥10 GB), or StandardG1.
    #[default]
    Auto,
    /// Tuned low-overhead G1GC for low-end PCs and 2–4 GB heaps.
    LowEndG1,
    /// Modern Aikar-style G1GC baseline for 4–8 GB modded setups and servers.
    StandardG1,
    /// Generational ZGC for 10 GB+ heaps on modern multi-core CPUs.
    HighEndZgc,
}

impl JvmPreset {
    pub const ALL: &[Self] = &[
        Self::Auto,
        Self::LowEndG1,
        Self::StandardG1,
        Self::HighEndZgc,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (Recommended)",
            Self::LowEndG1 => "Low-End G1GC (2–4 GB)",
            Self::StandardG1 => "Standard G1GC (4–8 GB)",
            Self::HighEndZgc => "High-End Gen ZGC (10 GB+)",
        }
    }

    pub fn resolve(self, ram_mb: u32, low_end_mode: bool) -> Self {
        match self {
            Self::Auto => {
                if low_end_mode || ram_mb <= 4096 {
                    Self::LowEndG1
                } else if ram_mb >= 10_240 {
                    Self::HighEndZgc
                } else {
                    Self::StandardG1
                }
            }
            explicit => explicit,
        }
    }
}

/// Low-overhead G1GC JVM flags tuned for low-end PCs and smaller heaps.
pub const LOW_END_JVM_ARGS: &[&str] = &[
    "-XX:+UseG1GC",
    "-XX:+ParallelRefProcEnabled",
    "-XX:MaxGCPauseMillis=100",
    "-XX:+UnlockExperimentalVMOptions",
    "-XX:+DisableExplicitGC",
    "-XX:G1NewSizePercent=20",
    "-XX:G1ReservePercent=15",
    "-XX:G1HeapRegionSize=16M",
    "-XX:G1MixedGCCountTarget=4",
    "-XX:InitiatingHeapOccupancyPercent=20",
];

/// Modern Aikar-style G1GC baseline for medium/modded setups (4–8 GB).
pub const STANDARD_G1_JVM_ARGS: &[&str] = &[
    "-XX:+UseG1GC",
    "-XX:+ParallelRefProcEnabled",
    "-XX:MaxGCPauseMillis=200",
    "-XX:+UnlockExperimentalVMOptions",
    "-XX:+DisableExplicitGC",
    "-XX:+AlwaysPreTouch",
    "-XX:G1NewSizePercent=30",
    "-XX:G1MaxNewSizePercent=40",
    "-XX:G1HeapRegionSize=8M",
    "-XX:G1ReservePercent=20",
    "-XX:G1HeapWastePercent=5",
    "-XX:G1MixedGCCountTarget=4",
    "-XX:InitiatingHeapOccupancyPercent=15",
    "-XX:G1MixedGCLiveThresholdPercent=90",
    "-XX:G1RSetUpdatingPauseTimePercent=5",
    "-XX:SurvivorRatio=32",
];

/// Generational ZGC preset for high-RAM modern PCs (10 GB+).
/// Note: `-XX:+ZGenerational` is only passed on Java <23 because Java 23 made
/// Generational ZGC default and Java 24/25 removed the legacy flag (JEP 490).
pub const HIGH_END_ZGC_JVM_ARGS: &[&str] = &[
    "-XX:+UseZGC",
    "-XX:+AlwaysPreTouch",
    "-XX:+UnlockExperimentalVMOptions",
];

/// Returns `true` if `existing_jvm_args` already explicitly selects a GC algorithm.
fn has_custom_gc_flag(existing_jvm_args: &str) -> bool {
    split_shell_args(existing_jvm_args).iter().any(|arg| {
        matches!(
            arg.as_str(),
            "-XX:+UseG1GC"
                | "-XX:+UseZGC"
                | "-XX:+UseShenandoahGC"
                | "-XX:+UseParallelGC"
                | "-XX:+UseSerialGC"
                | "-XX:+UseConcMarkSweepGC"
        )
    })
}

/// Returns `LOW_END_JVM_ARGS` unless `existing_jvm_args` already selects a GC algorithm.
#[cfg(test)]
pub fn low_end_jvm_args(existing_jvm_args: &str) -> &'static [&'static str] {
    if has_custom_gc_flag(existing_jvm_args) {
        &[]
    } else {
        LOW_END_JVM_ARGS
    }
}

/// Compute JVM tuning flags for the selected preset, adding `-XX:+UseCompactObjectHeaders`
/// on Java 25+ runtimes. Returns empty if the user already specified a GC algorithm.
pub fn jvm_preset_args(
    preset: JvmPreset,
    ram_mb: u32,
    low_end_mode: bool,
    existing_jvm_args: &str,
    java_major: Option<u32>,
) -> Vec<&'static str> {
    if has_custom_gc_flag(existing_jvm_args) {
        return Vec::new();
    }
    let mut resolved = preset.resolve(ram_mb, low_end_mode);
    if matches!(preset, JvmPreset::Auto)
        && matches!(resolved, JvmPreset::HighEndZgc)
        && !java_major.is_some_and(|v| v >= 21)
    {
        // Only auto-select ZGC when the detected runtime supports Generational ZGC (Java 21+).
        resolved = JvmPreset::StandardG1;
    }
    let mut args: Vec<&'static str> = match resolved {
        JvmPreset::LowEndG1 | JvmPreset::Auto => LOW_END_JVM_ARGS.to_vec(),
        JvmPreset::StandardG1 => STANDARD_G1_JVM_ARGS.to_vec(),
        JvmPreset::HighEndZgc => {
            if java_major.is_some_and(|v| v < 15) {
                // ZGC is unavailable/experimental on Java 8/11; fall back to G1GC.
                STANDARD_G1_JVM_ARGS.to_vec()
            } else {
                let mut zgc = HIGH_END_ZGC_JVM_ARGS.to_vec();
                // `-XX:+ZGenerational` was introduced in Java 21 (JEP 439), made default in 23,
                // and removed in 24/25 (JEP 490).
                if java_major.is_some_and(|v| (21..23).contains(&v)) {
                    zgc.insert(1, "-XX:+ZGenerational");
                }
                zgc
            }
        }
    };
    if java_major.is_some_and(|v| v >= 25) {
        args.push("-XX:+UseCompactObjectHeaders");
    }
    args
}

/// Parse the major Java version number from `java -version` output (e.g. `21`, `25`, `8`).
pub fn parse_java_major(version_output: &str) -> Option<u32> {
    let line = version_output.lines().find(|l| l.contains("version \""))?;
    let quoted = line.split("version \"").nth(1)?.split('"').next()?;
    if let Some(rest) = quoted.strip_prefix("1.") {
        rest.split('.').next()?.parse::<u32>().ok()
    } else {
        quoted
            .split(['.', '-', '+', '_'])
            .next()?
            .parse::<u32>()
            .ok()
    }
}

fn detect_java_major(java_bin: &Path) -> Option<u32> {
    let out = Command::new(java_bin).arg("-version").output().ok()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    parse_java_major(&combined)
}

fn build_launch_command(wrapper_command: &str, java_bin: &str) -> Command {
    let wrapper_args = split_shell_args(wrapper_command);
    if let Some((program, rest)) = wrapper_args.split_first() {
        let mut command = Command::new(program);
        command.args(rest);
        command.arg(java_bin);
        command
    } else {
        Command::new(java_bin)
    }
}

fn split_legacy_server_address(server: &str) -> (&str, &str) {
    let trimmed = server.trim();
    if let Ok(sock) = trimmed.parse::<std::net::SocketAddr>() {
        if let Some(rest) = trimmed.strip_prefix('[')
            && let Some((host, port)) = rest.split_once("]:")
        {
            return (host, port);
        }
        if let Some((host, port)) = trimmed.rsplit_once(':')
            && matches!(sock, std::net::SocketAddr::V4(_))
        {
            return (host, port);
        }
    }
    if trimmed.parse::<std::net::IpAddr>().is_ok() {
        return (trimmed, "25565");
    }
    if let Some(bare) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return (bare, "25565");
    }
    trimmed.rsplit_once(':').unwrap_or((trimmed, "25565"))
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
    #[serde(default)]
    pub libraries: Vec<Library>,
    pub downloads: Option<VersionDownloads>,
    pub java_version: Option<JavaVersion>,
    pub arguments: Option<VersionArguments>,
    pub minecraft_arguments: Option<String>,
    #[serde(rename = "type")]
    pub version_type: Option<String>,
}

#[derive(Deserialize)]
pub struct VersionArguments {
    #[serde(default)]
    pub game: Vec<ArgumentItem>,
    #[serde(default)]
    pub jvm: Vec<ArgumentItem>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum ArgumentItem {
    Plain(String),
    Conditional {
        #[serde(default)]
        rules: Vec<Rule>,
        value: StringOrVec,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum StringOrVec {
    One(String),
    Many(Vec<String>),
}

impl ArgumentItem {
    fn expand(&self, features: &HashMap<&str, bool>, vars: &HashMap<&str, String>) -> Vec<String> {
        match self {
            Self::Plain(s) => vec![substitute_vars(s, vars)],
            Self::Conditional { rules, value } => {
                let allowed = rules_allow(rules, features);
                if !allowed {
                    return Vec::new();
                }
                match value {
                    StringOrVec::One(s) => vec![substitute_vars(s, vars)],
                    StringOrVec::Many(list) => {
                        list.iter().map(|s| substitute_vars(s, vars)).collect()
                    }
                }
            }
        }
    }
}

fn substitute_vars(input: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = input.to_owned();
    for (k, v) in vars {
        let needle = format!("${{{k}}}");
        if out.contains(&needle) {
            out = out.replace(&needle, v);
        }
    }
    out
}

fn split_shell_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

fn supports_quick_play(mc_version: &str) -> bool {
    let parts: Vec<u32> = mc_version
        .split('.')
        .filter_map(|p| p.parse().ok())
        .collect();
    match parts.as_slice() {
        [1, minor, ..] => *minor >= 20,
        [major, ..] => *major >= 2,
        _ => true,
    }
}

fn extract_native_jar(jar: &Path, natives_dir: &Path, excludes: &[String]) -> Result<()> {
    let file = fs::File::open(jar)?;
    let mut archive = ZipArchive::new(file)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.into_owned();
        if excludes.iter().any(|ex| name.starts_with(ex.as_str())) || name.starts_with("META-INF/")
        {
            continue;
        }
        let rel = Path::new(&name);
        if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            continue;
        }
        let dest = natives_dir.join(rel);
        if dest.is_file() && dest.metadata().is_ok_and(|m| m.len() == entry.size()) {
            continue;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut temp = tempfile::NamedTempFile::new_in(dest.parent().context("no parent")?)?;
        std::io::copy(&mut entry.by_ref().take(64 * 1024 * 1024), &mut temp)?;
        temp.persist(&dest)?;
    }
    Ok(())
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

#[derive(Clone, Deserialize)]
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
    pub name: String,
    pub downloads: Option<Downloads>,
    pub url: Option<String>,
    pub natives: Option<HashMap<String, String>>,
    pub extract: Option<ExtractRules>,
    rules: Option<Vec<Rule>>,
}

#[derive(Deserialize)]
pub struct ExtractRules {
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl Library {
    fn key(&self) -> Result<(&str, &str, &str)> {
        let (base, _) = self.name.split_once('@').unwrap_or((&self.name, "jar"));
        let coordinates: Vec<_> = base.split(':').collect();
        match coordinates.as_slice() {
            [group, name, _] => Ok((group, name, "")),
            [group, name, _, classifier] => Ok((group, name, classifier)),
            _ => anyhow::bail!("Invalid Minecraft library {}.", self.name),
        }
    }

    pub fn native_classifier(&self) -> Option<String> {
        let os_key = if cfg!(target_os = "windows") {
            "windows"
        } else if cfg!(target_os = "macos") {
            "osx"
        } else {
            "linux"
        };
        let raw = self.natives.as_ref()?.get(os_key)?;
        let arch_bits = if cfg!(target_pointer_width = "64") {
            "64"
        } else {
            "32"
        };
        Some(raw.replace("${arch}", arch_bits))
    }

    pub fn native_artifact(&self) -> Option<&Artifact> {
        let classifier = self.native_classifier()?;
        self.downloads
            .as_ref()?
            .classifiers
            .as_ref()?
            .get(&classifier)
    }

    pub fn native_path(&self, install: &Path) -> Result<Option<PathBuf>> {
        let Some(artifact) = self.native_artifact() else {
            return Ok(None);
        };
        let path = PathBuf::from(&artifact.path);
        ensure!(
            path.components()
                .all(|part| matches!(part, Component::Normal(_))),
            "Invalid Minecraft native library path."
        );
        Ok(Some(install.join("libraries").join(path)))
    }

    pub fn path(&self, install: &Path) -> Result<PathBuf> {
        let path = if let Some(artifact) = self
            .downloads
            .as_ref()
            .and_then(|files| files.artifact.as_ref())
        {
            PathBuf::from(&artifact.path)
        } else {
            let (base, ext) = self.name.split_once('@').unwrap_or((&self.name, "jar"));
            let (group, name, classifier) = self.key()?;
            let version = base.split(':').nth(2).context("Library has no version.")?;
            let suffix = if classifier.is_empty() {
                String::new()
            } else {
                format!("-{classifier}")
            };
            PathBuf::from(group.replace('.', "/"))
                .join(name)
                .join(version)
                .join(format!("{name}-{version}{suffix}.{ext}"))
        };
        ensure!(
            path.components()
                .all(|part| matches!(part, Component::Normal(_))),
            "Invalid Minecraft library path."
        );
        Ok(install.join("libraries").join(path))
    }

    pub fn applies(&self) -> bool {
        let empty = HashMap::new();
        self.rules
            .as_ref()
            .is_none_or(|rules| rules_allow(rules, &empty))
    }
}

fn rules_allow(rules: &[Rule], features: &HashMap<&str, bool>) -> bool {
    if rules.is_empty() {
        return true;
    }
    let mut allowed = false;
    for rule in rules {
        if rule.applies_with(features) {
            allowed = rule.action == "allow";
        }
    }
    allowed
}

#[derive(Deserialize)]
pub struct Downloads {
    pub artifact: Option<Artifact>,
    pub classifiers: Option<HashMap<String, Artifact>>,
}

#[derive(Deserialize)]
pub struct Artifact {
    pub path: String,
    #[serde(flatten)]
    pub source: Option<crate::setup::RemoteFile>,
}

#[derive(Deserialize)]
pub struct Rule {
    action: String,
    os: Option<RuleOs>,
    features: Option<HashMap<String, bool>>,
}

impl Rule {
    fn applies_with(&self, active_features: &HashMap<&str, bool>) -> bool {
        let platform = if cfg!(target_os = "macos") {
            "osx"
        } else {
            env::consts::OS
        };
        let os_ok = self.os.as_ref().is_none_or(|os| {
            os.name.as_deref().is_none_or(|name| name == platform)
                && os.arch.as_deref().is_none_or(|arch| {
                    arch == env::consts::ARCH || (arch == "x86" && cfg!(target_arch = "x86"))
                })
        });
        let features_ok = self.features.as_ref().is_none_or(|req| {
            req.iter()
                .all(|(k, v)| active_features.get(k.as_str()).copied().unwrap_or(false) == *v)
        });
        os_ok && features_ok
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
    // All RAM controls share one sample for a short interval, including across frames.
    static TOTAL_RAM: Mutex<Option<(Instant, Option<u32>)>> = Mutex::new(None);
    let mut cached = TOTAL_RAM.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((measured_at, ram_mb)) = *cached
        && measured_at.elapsed() < Duration::from_secs(30)
    {
        return ram_mb;
    }

    let ram_mb = sysinfo::System::new().ok().map(|mut system| {
        system.refresh_memory();
        (system.total_memory() / (1024 * 1024)) as u32
    });
    *cached = Some((Instant::now(), ram_mb));
    ram_mb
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

    #[test]
    fn splits_quoted_jvm_args() {
        assert_eq!(
            split_shell_args(r#"-XX:+UseG1GC "-Dfoo=bar baz" -Xms1G"#),
            vec!["-XX:+UseG1GC", "-Dfoo=bar baz", "-Xms1G"]
        );
    }

    #[test]
    fn quick_play_supported_on_modern_versions_only() {
        assert!(supports_quick_play("1.21.1"));
        assert!(supports_quick_play("1.20.4"));
        assert!(!supports_quick_play("1.19.4"));
        assert!(!supports_quick_play("1.12.2"));
    }

    #[test]
    fn substitutes_assets_root_and_assets_dir() {
        let mut vars = HashMap::new();
        vars.insert("assets_root", "/tmp/mc/assets".to_owned());
        vars.insert("assets_dir", "/tmp/mc/assets".to_owned());
        vars.insert("assets_index_name", "17".to_owned());
        assert_eq!(substitute_vars("${assets_root}", &vars), "/tmp/mc/assets");
        assert_eq!(substitute_vars("${assets_dir}", &vars), "/tmp/mc/assets");
        assert_eq!(substitute_vars("${assets_index_name}", &vars), "17");
    }

    #[test]
    fn splits_legacy_ipv4_ipv6_and_host_addresses() {
        assert_eq!(split_legacy_server_address("::1"), ("::1", "25565"));
        assert_eq!(split_legacy_server_address("[::1]"), ("::1", "25565"));
        assert_eq!(split_legacy_server_address("[::1]:25577"), ("::1", "25577"));
        assert_eq!(
            split_legacy_server_address("127.0.0.1:25566"),
            ("127.0.0.1", "25566")
        );
        assert_eq!(
            split_legacy_server_address("play.example.net"),
            ("play.example.net", "25565")
        );
    }

    #[test]
    fn wrapper_command_wraps_java_invocation() {
        let direct = build_launch_command("   ", "/opt/jdk/bin/java");
        assert_eq!(direct.get_program(), "/opt/jdk/bin/java");
        assert_eq!(direct.get_args().count(), 0);

        let wrapped = build_launch_command(
            r#"gamemoderun env "MANGOHUD_CONFIG=fps_limit=60" mangohud"#,
            "java",
        );
        assert_eq!(wrapped.get_program(), "gamemoderun");
        let args: Vec<_> = wrapped
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec!["env", "MANGOHUD_CONFIG=fps_limit=60", "mangohud", "java"]
        );
    }

    #[test]
    fn low_end_jvm_args_respect_custom_gc_flags() {
        assert!(!OfflineProfile::default().low_end_mode);
        assert_eq!(low_end_jvm_args(""), LOW_END_JVM_ARGS);
        assert_eq!(low_end_jvm_args("-Dfoo=bar"), LOW_END_JVM_ARGS);
        assert!(low_end_jvm_args("-XX:+UseZGC").is_empty());
        assert!(low_end_jvm_args("-Dfoo=1 -XX:+UseG1GC").is_empty());
    }

    #[test]
    fn jvm_presets_resolve_and_add_java25_compact_headers() {
        assert_eq!(JvmPreset::Auto.resolve(3072, false), JvmPreset::LowEndG1);
        assert_eq!(JvmPreset::Auto.resolve(6144, false), JvmPreset::StandardG1);
        assert_eq!(JvmPreset::Auto.resolve(12288, false), JvmPreset::HighEndZgc);
        assert_eq!(JvmPreset::Auto.resolve(12288, true), JvmPreset::LowEndG1);

        let zgc_21 = jvm_preset_args(JvmPreset::HighEndZgc, 12288, false, "", Some(21));
        assert!(zgc_21.contains(&"-XX:+UseZGC"));
        assert!(zgc_21.contains(&"-XX:+ZGenerational"));
        assert!(!zgc_21.contains(&"-XX:+UseCompactObjectHeaders"));

        // Java 8/11/17/unknown must never receive `-XX:+ZGenerational`, and Auto falls back to G1GC.
        let auto_17 = jvm_preset_args(JvmPreset::Auto, 12288, false, "", Some(17));
        assert!(auto_17.contains(&"-XX:+UseG1GC"));
        assert!(!auto_17.contains(&"-XX:+ZGenerational"));
        let auto_8 = jvm_preset_args(JvmPreset::Auto, 12288, false, "", Some(8));
        assert!(auto_8.contains(&"-XX:+UseG1GC"));
        assert!(!auto_8.contains(&"-XX:+UseZGC"));
        let auto_none = jvm_preset_args(JvmPreset::Auto, 12288, false, "", None);
        assert!(auto_none.contains(&"-XX:+UseG1GC"));
        assert!(!auto_none.contains(&"-XX:+UseZGC"));
        let zgc_17 = jvm_preset_args(JvmPreset::HighEndZgc, 12288, false, "", Some(17));
        assert!(zgc_17.contains(&"-XX:+UseZGC"));
        assert!(!zgc_17.contains(&"-XX:+ZGenerational"));
        let zgc_8 = jvm_preset_args(JvmPreset::HighEndZgc, 12288, false, "", Some(8));
        assert!(zgc_8.contains(&"-XX:+UseG1GC"));
        assert!(!zgc_8.contains(&"-XX:+UseZGC"));
        let zgc_23 = jvm_preset_args(JvmPreset::HighEndZgc, 12288, false, "", Some(23));
        assert!(zgc_23.contains(&"-XX:+UseZGC"));
        assert!(!zgc_23.contains(&"-XX:+ZGenerational"));

        let zgc_25 = jvm_preset_args(JvmPreset::HighEndZgc, 12288, false, "", Some(25));
        assert!(zgc_25.contains(&"-XX:+UseZGC"));
        assert!(
            !zgc_25.contains(&"-XX:+ZGenerational"),
            "Java 24/25 removed -XX:+ZGenerational (JEP 490)"
        );
        assert!(zgc_25.contains(&"-XX:+UseCompactObjectHeaders"));

        let std_g1 = jvm_preset_args(JvmPreset::StandardG1, 6144, false, "", Some(21));
        assert!(std_g1.contains(&"-XX:+UseG1GC"));
        assert!(!std_g1.contains(&"-XX:+UseCompactObjectHeaders"));

        assert!(
            jvm_preset_args(
                JvmPreset::HighEndZgc,
                12288,
                false,
                "-XX:+UseG1GC",
                Some(25)
            )
            .is_empty()
        );

        assert_eq!(
            parse_java_major(r#"openjdk version "21.0.4" 2024-07-16"#),
            Some(21)
        );
        assert_eq!(
            parse_java_major(r#"openjdk version "25-ea" 2025-09-16"#),
            Some(25)
        );
        assert_eq!(parse_java_major(r#"java version "1.8.0_421""#), Some(8));
        assert_eq!(
            parse_java_major(
                "NOTE: picking \"fast\" mode\nopenjdk version \"25.0.1\" 2025-10-21\n"
            ),
            Some(25)
        );
        let zgc_unknown = jvm_preset_args(JvmPreset::HighEndZgc, 12288, false, "", None);
        assert!(zgc_unknown.contains(&"-XX:+UseZGC"));
        assert!(!zgc_unknown.contains(&"-XX:+ZGenerational"));
    }
}
