//! SKLauncher 4.0-inspired Instance Manager:
//! Create, configure, duplicate, repair, and delete isolated Minecraft instances
//! across any Minecraft version (Releases + Snapshots) and mod loader
//! (Vanilla, Fabric, Quilt, Forge, NeoForge).

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Result, ensure};
use eframe::egui::{self, Button, Color32, Context as EguiContext, Margin, RichText, TextEdit};
use serde::{Deserialize, Serialize};
use tokio::{runtime::Runtime, sync::watch, task::JoinHandle};

use crate::{
    offline::{self, OfflineProfile, safe_segment},
    paths, primary_button,
    setup::{
        self, Progress,
        loaders::{self, LoaderKind, LoaderVersion, McVersionEntry, McVersionType},
    },
    theme,
};

const INSTANCE_META: &str = ".nebula-instance.json";
const ICON_SWATCHES: [[u8; 3]; 5] = [
    [37, 108, 204],
    [118, 74, 224],
    [16, 148, 106],
    [196, 118, 16],
    [204, 52, 86],
];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct InstanceConfig {
    pub id: String,
    pub name: String,
    pub mc_version: String,
    pub loader: LoaderKind,
    pub loader_version: Option<String>,
    /// Resolved version JSON id under `game-files/versions/<version_id>/<version_id>.json`.
    pub version_id: String,
    pub java_path: String,
    pub ram_mb: Option<u32>,
    pub jvm_args: String,
    pub wrapper_command: String,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub favorite: bool,
    pub icon_color: [u8; 3],
    pub installed: bool,
    pub last_played_unix: Option<u64>,
    pub playtime_secs: u64,
}

impl Default for InstanceConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "New Instance".to_owned(),
            mc_version: offline::VANILLA_ID.to_owned(),
            loader: LoaderKind::Vanilla,
            loader_version: None,
            version_id: offline::VANILLA_ID.to_owned(),
            java_path: String::new(),
            ram_mb: None,
            jvm_args: String::new(),
            wrapper_command: String::new(),
            window_width: None,
            window_height: None,
            favorite: false,
            icon_color: [56, 130, 224],
            installed: false,
            last_played_unix: None,
            playtime_secs: 0,
        }
    }
}

impl InstanceConfig {
    pub fn game_dir(&self, root: &Path) -> PathBuf {
        root.join("instances").join(&self.id).join("game")
    }

    pub fn meta_path(&self, root: &Path) -> PathBuf {
        root.join("instances").join(&self.id).join(INSTANCE_META)
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let dir = root.join("instances").join(&self.id);
        fs::create_dir_all(&dir)?;
        fs::create_dir_all(self.game_dir(root))?;
        let bytes = serde_json::to_vec_pretty(self)?;
        setup::write_atomic(&self.meta_path(root), &bytes)?;
        Ok(())
    }

    pub fn to_offline_profile(&self, root: &Path, base: &OfflineProfile) -> OfflineProfile {
        OfflineProfile {
            username: base.username.clone(),
            install_directory: root.join("game-files").display().to_string(),
            game_directory: self.game_dir(root).display().to_string(),
            java: if !self.java_path.trim().is_empty() {
                self.java_path.clone()
            } else {
                base.java.clone()
            },
            version: if self.version_id.trim().is_empty() {
                loaders::expected_version_id(
                    &self.mc_version,
                    self.loader,
                    self.loader_version.as_deref(),
                )
            } else {
                self.version_id.clone()
            },
            managed_edition: None,
            ram_mb: self.ram_mb.unwrap_or(base.ram_mb),
            skin_path: base.skin_path.clone(),
            skin_slim: base.skin_slim,
            jvm_args: if !self.jvm_args.trim().is_empty() {
                self.jvm_args.clone()
            } else {
                base.jvm_args.clone()
            },
            low_end_mode: base.low_end_mode,
            jvm_preset: base.jvm_preset,
            wrapper_command: if !self.wrapper_command.trim().is_empty() {
                self.wrapper_command.clone()
            } else {
                base.wrapper_command.clone()
            },
            window_width: self.window_width.or(base.window_width),
            window_height: self.window_height.or(base.window_height),
            loader: self.loader,
            loader_version: self.loader_version.clone(),
        }
    }

    pub fn needs_install(&self, root: &Path) -> bool {
        if !self.installed || !self.game_dir(root).is_dir() {
            return true;
        }
        let files = root.join("game-files");
        let base_jar = files
            .join("versions")
            .join(&self.mc_version)
            .join(format!("{}.jar", self.mc_version));
        let vid = if self.version_id.is_empty() {
            &self.mc_version
        } else {
            &self.version_id
        };
        let ver_json = files.join("versions").join(vid).join(format!("{vid}.json"));
        let has_java = if self.java_path.trim().is_empty() {
            let java_bin = crate::paths::exe_name("java");
            crate::setup::runtime::resolve_java_executable(&java_bin).is_some()
                || has_managed_java(&files.join("runtime"))
        } else {
            crate::setup::runtime::resolve_java_executable(&self.java_path).is_some()
        };
        !base_jar.is_file() || !ver_json.is_file() || !has_java
    }
}

fn has_managed_java(runtime_dir: &Path) -> bool {
    let bin_name = crate::paths::exe_name("java");
    let Ok(entries) = fs::read_dir(runtime_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.join("bin").join(&bin_name).is_file()
            || path
                .join("Contents")
                .join("Home")
                .join("bin")
                .join(&bin_name)
                .is_file()
        {
            return true;
        }
    }
    false
}

pub fn load_instances(root: &Path) -> Vec<InstanceConfig> {
    let dir = root.join("instances");
    let mut list: Vec<InstanceConfig> = fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let id = entry.file_name().into_string().ok()?;
            if !entry.file_type().ok()?.is_dir() || !safe_segment(&id) {
                return None;
            }
            let bytes = fs::read(entry.path().join(INSTANCE_META)).ok()?;
            let mut inst: InstanceConfig = serde_json::from_slice(&bytes).ok()?;
            inst.id = id;
            Some(inst)
        })
        .collect();
    list.sort_by(|a, b| {
        b.favorite
            .cmp(&a.favorite)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

fn slugify_instance_id(name: &str, existing: &[InstanceConfig]) -> String {
    let mut base: String = name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while base.contains("--") {
        base = base.replace("--", "-");
    }
    let mut base = base.trim_matches('-').to_owned();
    if base.len() > 64 {
        base.truncate(64);
        base = base.trim_matches('-').to_owned();
    }
    let upper = base.to_ascii_uppercase();
    let reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    let base = if base.is_empty() || reserved {
        "instance".to_owned()
    } else {
        base
    };
    let mut candidate = base.clone();
    let mut n = 2usize;
    while existing.iter().any(|i| i.id == candidate) {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    candidate
}

pub enum InstanceEvent {
    Ready(String),
    Error(String),
}

struct InstallJob {
    instance_id: String,
    task: JoinHandle<Result<(String, PathBuf)>>,
    progress: watch::Receiver<Progress>,
}

pub struct InstanceManager {
    pub root: PathBuf,
    pub instances: Vec<InstanceConfig>,
    pub create_open: bool,
    pub edit_id: Option<String>,
    // Create dialog state
    draft_name: String,
    draft_mc: String,
    draft_loader: LoaderKind,
    draft_loader_ver: Option<String>,
    mc_filter: String,
    show_snapshots: bool,
    show_historical: bool,
    // Cached catalogs
    mc_versions: Vec<McVersionEntry>,
    mc_task: Option<JoinHandle<Result<Vec<McVersionEntry>>>>,
    mc_error: Option<String>,
    loader_versions_for: Option<(String, LoaderKind)>,
    loader_versions: Vec<LoaderVersion>,
    loader_task: Option<JoinHandle<Result<Vec<LoaderVersion>>>>,
    loader_error: Option<String>,
    // Active install task
    install: Option<InstallJob>,
    // Active .mrpack export task
    export_task: Option<JoinHandle<Result<Option<String>>>>,
    // Edit draft
    edit_draft: Option<InstanceConfig>,
    edit_width_str: String,
    edit_height_str: String,
    confirm_delete_id: Option<String>,
    pending_error: Option<String>,
}

impl InstanceManager {
    pub fn new(root: PathBuf) -> Self {
        let instances = load_instances(&root);
        Self {
            root,
            instances,
            create_open: false,
            edit_id: None,
            draft_name: String::new(),
            draft_mc: offline::VANILLA_ID.to_owned(),
            draft_loader: LoaderKind::Fabric,
            draft_loader_ver: None,
            mc_filter: String::new(),
            show_snapshots: false,
            show_historical: false,
            mc_versions: Vec::new(),
            mc_task: None,
            mc_error: None,
            loader_versions_for: None,
            loader_versions: Vec::new(),
            loader_task: None,
            loader_error: None,
            install: None,
            export_task: None,
            edit_draft: None,
            edit_width_str: String::new(),
            edit_height_str: String::new(),
            confirm_delete_id: None,
            pending_error: None,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.install.is_some() || self.export_task.is_some()
    }

    pub fn progress(&self) -> Option<Progress> {
        self.install.as_ref().map(|j| *j.progress.borrow())
    }

    pub fn find(&self, id: Option<&str>) -> Option<&InstanceConfig> {
        let id = id?;
        self.instances.iter().find(|i| i.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut InstanceConfig> {
        self.instances.iter_mut().find(|i| i.id == id)
    }

    pub fn open_create(&mut self, runtime: &Runtime) {
        self.create_open = true;
        self.draft_name = format!("Minecraft {}", self.draft_mc);
        if self.mc_versions.is_empty() && self.mc_task.is_none() {
            self.fetch_mc_versions(runtime);
        }
        self.ensure_loader_versions(runtime);
    }

    pub fn open_edit(&mut self, id: &str) {
        if let Some(inst) = self.instances.iter().find(|i| i.id == id).cloned() {
            self.edit_width_str = inst.window_width.map(|v| v.to_string()).unwrap_or_default();
            self.edit_height_str = inst
                .window_height
                .map(|v| v.to_string())
                .unwrap_or_default();
            self.edit_id = Some(id.to_owned());
            self.edit_draft = Some(inst);
        }
    }

    pub fn toggle_favorite(&mut self, id: &str) {
        if let Some(inst) = self.instances.iter_mut().find(|i| i.id == id) {
            inst.favorite = !inst.favorite;
            let _ = inst.save(&self.root);
        }
    }

    pub fn update_ram(&mut self, id: &str, ram_mb: u32) {
        if let Some(inst) = self.instances.iter_mut().find(|i| i.id == id) {
            inst.ram_mb = Some(ram_mb);
            let _ = inst.save(&self.root);
        }
    }

    pub fn record_session(&mut self, id: &str, elapsed_secs: u64) {
        if elapsed_secs == 0 {
            return;
        }
        if let Some(inst) = self.instances.iter_mut().find(|i| i.id == id) {
            inst.playtime_secs = inst.playtime_secs.saturating_add(elapsed_secs);
            inst.last_played_unix = Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
            );
            let _ = inst.save(&self.root);
        }
    }

    pub fn total_playtime_secs(&self) -> u64 {
        self.instances.iter().map(|i| i.playtime_secs).sum()
    }

    pub fn create_and_install(
        &mut self,
        runtime: &Runtime,
        name: &str,
        mc_version: &str,
        loader: LoaderKind,
        loader_version: Option<String>,
    ) -> Result<String> {
        let trimmed_name = name.trim();
        ensure!(!trimmed_name.is_empty(), "Instance name cannot be empty.");
        let id = slugify_instance_id(trimmed_name, &self.instances);
        let color = ICON_SWATCHES[self.instances.len() % ICON_SWATCHES.len()];
        let inst = InstanceConfig {
            id: id.clone(),
            name: trimmed_name.to_owned(),
            mc_version: mc_version.to_owned(),
            loader,
            loader_version: loader_version.clone(),
            version_id: loaders::expected_version_id(mc_version, loader, loader_version.as_deref()),
            icon_color: color,
            ..Default::default()
        };
        inst.save(&self.root)?;
        self.instances.push(inst);
        self.start_install(runtime, &id);
        Ok(id)
    }

    pub fn start_install(&mut self, runtime: &Runtime, id: &str) {
        if self.install.is_some() {
            return;
        }
        let Some(inst) = self.instances.iter().find(|i| i.id == id).cloned() else {
            return;
        };
        let root = self.root.clone();
        let game_dir = inst.game_dir(&root);
        let (tx, rx) = watch::channel(Progress::phase("Preparing instance"));
        let mc = inst.mc_version.clone();
        let loader = inst.loader;
        let lv = inst.loader_version.clone();
        let task = runtime.spawn(async move {
            setup::install_versioned(&root, &game_dir, &mc, loader, lv.as_deref(), &tx).await
        });
        self.install = Some(InstallJob {
            instance_id: id.to_owned(),
            task,
            progress: rx,
        });
    }

    pub fn duplicate(&mut self, id: &str) -> Result<String> {
        let Some(orig) = self.instances.iter().find(|i| i.id == id).cloned() else {
            anyhow::bail!("Instance not found.");
        };
        let new_name = format!("{} Copy", orig.name);
        let new_id = slugify_instance_id(&new_name, &self.instances);
        let mut copy = orig.clone();
        copy.id = new_id.clone();
        copy.name = new_name;
        copy.favorite = false;
        copy.playtime_secs = 0;
        copy.last_played_unix = None;
        copy.save(&self.root)?;
        // Copy mods/options/config if present (leave heavy saves untouched or copy? Copy mods & config!)
        let src_game = orig.game_dir(&self.root);
        let dst_game = copy.game_dir(&self.root);
        for folder in ["mods", "config", "resourcepacks", "shaderpacks"] {
            let from = src_game.join(folder);
            if from.is_dir() {
                copy_dir_recursive(&from, &dst_game.join(folder))?;
            }
        }
        for file in ["options.txt", "servers.dat"] {
            let from = src_game.join(file);
            if from.is_file() {
                let _ = fs::copy(&from, dst_game.join(file));
            }
        }
        self.instances.push(copy);
        Ok(new_id)
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        ensure!(safe_segment(id), "Invalid instance id.");
        let dir = self.root.join("instances").join(id);
        if dir.is_dir() {
            fs::remove_dir_all(&dir)?;
        }
        self.instances.retain(|i| i.id != id);
        if self.edit_id.as_deref() == Some(id) {
            self.edit_id = None;
            self.edit_draft = None;
        }
        if self.confirm_delete_id.as_deref() == Some(id) {
            self.confirm_delete_id = None;
        }
        Ok(())
    }

    fn start_export_mrpack(
        &mut self,
        runtime: &Runtime,
        name: String,
        game_dir: PathBuf,
        mc_version: String,
        loader: LoaderKind,
        loader_version: Option<String>,
    ) {
        if self.is_busy() {
            return;
        }
        self.export_task = Some(runtime.spawn(async move {
            let default_file = crate::content::default_mrpack_filename(&name);
            let Some(file) = rfd::AsyncFileDialog::new()
                .add_filter("Modrinth Modpack", &["mrpack"])
                .set_file_name(&default_file)
                .save_file()
                .await
            else {
                return Ok(None);
            };
            let report = crate::content::export_mrpack(
                &name,
                &game_dir,
                &mc_version,
                loader,
                loader_version.as_deref(),
                file.path(),
            )
            .await?;
            Ok(Some(format!(
                "Exported {} ({} Modrinth mods, {} override files).",
                file.path()
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("modpack.mrpack"),
                report.modrinth_files,
                report.override_files
            )))
        }));
    }

    fn fetch_mc_versions(&mut self, runtime: &Runtime) {
        self.mc_error = None;
        self.mc_task = Some(runtime.spawn(async move {
            let client = reqwest::Client::builder()
                .https_only(true)
                .user_agent(concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")))
                .timeout(Duration::from_secs(15))
                .build()?;
            loaders::fetch_mc_versions(&client).await
        }));
    }

    fn ensure_loader_versions(&mut self, runtime: &Runtime) {
        if self.draft_loader == LoaderKind::Vanilla {
            self.loader_versions.clear();
            self.loader_versions_for = Some((self.draft_mc.clone(), LoaderKind::Vanilla));
            self.draft_loader_ver = None;
            return;
        }
        let key = (self.draft_mc.clone(), self.draft_loader);
        if self.loader_versions_for.as_ref() == Some(&key) {
            return;
        }
        self.loader_versions_for = Some(key.clone());
        self.loader_versions.clear();
        self.loader_error = None;
        self.draft_loader_ver = None;
        if let Some(t) = self.loader_task.take() {
            t.abort();
        }
        self.loader_task = Some(runtime.spawn(async move {
            let client = reqwest::Client::builder()
                .https_only(true)
                .user_agent(concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")))
                .timeout(Duration::from_secs(15))
                .build()?;
            loaders::fetch_loader_versions(&client, key.1, &key.0).await
        }));
    }

    pub fn poll(&mut self, ctx: &EguiContext, runtime: &Runtime) -> Option<InstanceEvent> {
        if let Some(err) = self.pending_error.take() {
            return Some(InstanceEvent::Error(err));
        }
        if let Some(task) = &self.mc_task {
            if task.is_finished() {
                let task = self.mc_task.take().unwrap();
                match runtime.block_on(task) {
                    Ok(Ok(versions)) => self.mc_versions = versions,
                    Ok(Err(e)) => self.mc_error = Some(format!("{e:#}")),
                    Err(e) => self.mc_error = Some(format!("Version lookup stopped: {e}")),
                }
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
        if let Some(task) = &self.loader_task {
            if task.is_finished() {
                let task = self.loader_task.take().unwrap();
                match runtime.block_on(task) {
                    Ok(Ok(versions)) => {
                        self.draft_loader_ver = versions
                            .iter()
                            .find(|v| v.stable)
                            .or_else(|| versions.first())
                            .map(|v| v.version.clone());
                        self.loader_versions = versions;
                    }
                    Ok(Err(e)) => self.loader_error = Some(format!("{e:#}")),
                    Err(e) => self.loader_error = Some(format!("Loader lookup stopped: {e}")),
                }
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }

        if let Some(task) = &self.export_task {
            if task.is_finished() {
                let task = self.export_task.take().expect("active mrpack export");
                ctx.request_repaint();
                match runtime.block_on(task) {
                    Ok(Ok(Some(msg))) => return Some(InstanceEvent::Ready(msg)),
                    Ok(Ok(None)) => {}
                    Ok(Err(e)) => return Some(InstanceEvent::Error(format!("{e:#}"))),
                    Err(e) => {
                        return Some(InstanceEvent::Error(format!("Modpack export stopped: {e}")));
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }

        let job = self.install.as_ref()?;
        if !job.task.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(120));
            return None;
        }
        let job = self.install.take().expect("active instance install");
        ctx.request_repaint();
        match runtime.block_on(job.task) {
            Ok(Ok((version_id, java_path))) => {
                let root = self.root.clone();
                if let Some(inst) = self.find_mut(&job.instance_id) {
                    inst.version_id = version_id;
                    inst.java_path = java_path.display().to_string();
                    inst.installed = true;
                    let _ = inst.save(&root);
                    return Some(InstanceEvent::Ready(format!(
                        "{} is ready to play.",
                        inst.name
                    )));
                }
                Some(InstanceEvent::Ready(
                    "Instance is ready to play.".to_owned(),
                ))
            }
            Ok(Err(e)) => Some(InstanceEvent::Error(format!("{e:#}"))),
            Err(e) => Some(InstanceEvent::Error(format!(
                "Instance installation stopped: {e}"
            ))),
        }
    }

    /// Show Create Instance and Edit Instance windows; returns `Some(id)` if a new instance was created & installed.
    pub fn show_modals(
        &mut self,
        ctx: &EguiContext,
        runtime: &Runtime,
        active_instance: &mut Option<String>,
    ) -> Option<String> {
        let mut created_id = None;
        let p = theme::palette(ctx);

        if self.create_open {
            let mut open = true;
            egui::Window::new("Create Instance")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(520.0)
                .show(ctx, |ui| {
                    ui.label(theme::semibold("Instance Name"));
                    ui.add(
                        TextEdit::singleline(&mut self.draft_name)
                            .hint_text("e.g. Survival 1.21.1, Create NeoForge")
                            .desired_width(ui.available_width())
                            .margin(Margin::symmetric(10, 7)),
                    );
                    ui.add_space(10.0);

                    ui.label(theme::semibold("Mod Loader"));
                    ui.horizontal_wrapped(|ui| {
                        for loader in LoaderKind::ALL {
                            let selected = self.draft_loader == loader;
                            let btn =
                                Button::new(RichText::new(loader.label()).color(if selected {
                                    Color32::WHITE
                                } else {
                                    p.text
                                }))
                                .fill(if selected { p.accent } else { p.elevated })
                                .corner_radius(255);
                            if ui.add(btn).clicked() {
                                self.draft_loader = loader;
                                self.ensure_loader_versions(runtime);
                            }
                        }
                    });
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.label(theme::semibold("Minecraft Version"));
                        ui.checkbox(&mut self.show_snapshots, "Snapshots");
                        ui.checkbox(&mut self.show_historical, "Old Beta/Alpha");
                        if ui.button("Refresh").clicked() {
                            self.fetch_mc_versions(runtime);
                        }
                    });
                    ui.add(
                        TextEdit::singleline(&mut self.mc_filter)
                            .hint_text("Filter version (e.g. 1.21.1, 1.20.1, 1.12.2)…")
                            .desired_width(ui.available_width()),
                    );
                    if let Some(err) = &self.mc_error {
                        ui.label(RichText::new(err).color(p.error).size(12.0));
                    }

                    let filter = self.mc_filter.trim().to_ascii_lowercase();
                    let versions: Vec<(String, McVersionType)> = self
                        .mc_versions
                        .iter()
                        .filter(|v| {
                            let type_ok = match v.kind {
                                McVersionType::Release => true,
                                McVersionType::Snapshot => self.show_snapshots,
                                McVersionType::OldBeta | McVersionType::OldAlpha => {
                                    self.show_historical
                                }
                            };
                            type_ok
                                && (filter.is_empty()
                                    || v.id.to_ascii_lowercase().contains(&filter))
                        })
                        .take(120)
                        .map(|v| (v.id.clone(), v.kind))
                        .collect();

                    let mut clicked_mc: Option<String> = None;
                    egui::Frame::new()
                        .fill(p.sidebar)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(155.0)
                                .show(ui, |ui| {
                                    if self.mc_task.is_some() && self.mc_versions.is_empty() {
                                        ui.horizontal(|ui| {
                                            ui.spinner();
                                            ui.label("Loading Mojang versions…");
                                        });
                                    } else if versions.is_empty() {
                                        ui.label(
                                            RichText::new(format!(
                                                "Using version: {}",
                                                self.draft_mc
                                            ))
                                            .color(p.muted),
                                        );
                                    } else {
                                        for (id, kind) in &versions {
                                            let sel = self.draft_mc == *id;
                                            let tag = if *kind != McVersionType::Release {
                                                format!("  ·  {}", kind.label())
                                            } else {
                                                String::new()
                                            };
                                            if ui
                                                .selectable_label(sel, format!("{id}{tag}"))
                                                .clicked()
                                            {
                                                clicked_mc = Some(id.clone());
                                            }
                                        }
                                    }
                                });
                        });
                    if let Some(mc) = clicked_mc {
                        self.draft_mc = mc;
                        if self.draft_name.starts_with("Minecraft ")
                            || self.draft_name.trim().is_empty()
                        {
                            self.draft_name = format!("Minecraft {}", self.draft_mc);
                        }
                        self.ensure_loader_versions(runtime);
                    }

                    if self.draft_loader != LoaderKind::Vanilla {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(theme::semibold(format!(
                                "{} Version",
                                self.draft_loader.label()
                            )));
                            if self.loader_task.is_some() {
                                ui.spinner();
                            }
                        });
                        if let Some(err) = &self.loader_error {
                            ui.label(RichText::new(err).color(p.error).size(12.0));
                        } else if self.loader_versions.is_empty() && self.loader_task.is_none() {
                            ui.label(
                                RichText::new(format!(
                                    "No {} builds found for Minecraft {}.",
                                    self.draft_loader.label(),
                                    self.draft_mc
                                ))
                                .color(p.warn)
                                .size(12.5),
                            );
                        } else if !self.loader_versions.is_empty() {
                            let selected_text = self
                                .draft_loader_ver
                                .as_deref()
                                .unwrap_or("Select loader version");
                            egui::ComboBox::from_id_salt("create_loader_ver")
                                .selected_text(selected_text)
                                .width(260.0)
                                .show_ui(ui, |ui| {
                                    for lv in self.loader_versions.iter().take(60) {
                                        let label = if lv.stable {
                                            format!("{} (Recommended)", lv.version)
                                        } else {
                                            lv.version.clone()
                                        };
                                        ui.selectable_value(
                                            &mut self.draft_loader_ver,
                                            Some(lv.version.clone()),
                                            label,
                                        );
                                    }
                                });
                        }
                    }

                    ui.add_space(12.0);
                    let valid_name = !self.draft_name.trim().is_empty();
                    let loader_ok =
                        self.draft_loader == LoaderKind::Vanilla || self.draft_loader_ver.is_some();
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                valid_name && loader_ok && !self.is_busy(),
                                primary_button("Create & Install"),
                            )
                            .clicked()
                            && let Ok(id) = self.create_and_install(
                                runtime,
                                &self.draft_name.clone(),
                                &self.draft_mc.clone(),
                                self.draft_loader,
                                self.draft_loader_ver.clone(),
                            )
                        {
                            *active_instance = Some(id.clone());
                            self.create_open = false;
                            created_id = Some(id);
                        }
                        if ui.button("Cancel").clicked() {
                            self.create_open = false;
                        }
                    });
                });
            if !open {
                self.create_open = false;
            }
        }

        if let Some(mut draft) = self.edit_draft.take() {
            let mut open = true;
            let mut save = false;
            let mut delete = false;
            let mut repair = false;
            let mut dup = false;
            let mut export_pack = false;
            egui::Window::new(format!("Instance Settings · {}", draft.name))
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(470.0)
                .show(ctx, |ui| {
                    ui.label(theme::semibold("Instance Name"));
                    ui.add(
                        TextEdit::singleline(&mut draft.name).desired_width(ui.available_width()),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "Minecraft {}  ·  {}{}",
                            draft.mc_version,
                            draft.loader.label(),
                            draft
                                .loader_version
                                .as_deref()
                                .map(|v| format!(" {v}"))
                                .unwrap_or_default()
                        ))
                        .color(p.muted),
                    );
                    ui.add_space(8.0);
                    ui.label(theme::semibold("Memory (RAM)"));
                    let mut ram = draft.ram_mb.unwrap_or_else(offline::default_ram_mb);
                    crate::first_run::render_ram_slider(ui, &mut ram);
                    draft.ram_mb = Some(ram);

                    ui.add_space(8.0);
                    ui.label(theme::semibold("Custom JVM Arguments"));
                    ui.add(
                        TextEdit::singleline(&mut draft.jvm_args)
                            .hint_text("-XX:+UseG1GC -XX:+UnlockExperimentalVMOptions")
                            .desired_width(ui.available_width()),
                    );

                    ui.add_space(8.0);
                    ui.label(theme::semibold("Wrapper Command (optional)"));
                    ui.add(
                        TextEdit::singleline(&mut draft.wrapper_command)
                            .hint_text("e.g. gamemoderun mangohud")
                            .desired_width(ui.available_width()),
                    );

                    ui.add_space(8.0);
                    ui.label(theme::semibold("Java Executable Override"));
                    ui.add(
                        TextEdit::singleline(&mut draft.java_path)
                            .hint_text("Leave empty to use auto-detected Java")
                            .desired_width(ui.available_width()),
                    );

                    ui.add_space(8.0);
                    ui.label(theme::semibold("Window Resolution (optional)"));
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.edit_width_str)
                                    .hint_text("Width (e.g. 1280)")
                                    .desired_width(120.0),
                            )
                            .changed()
                        {
                            draft.window_width = self
                                .edit_width_str
                                .trim()
                                .parse::<u32>()
                                .ok()
                                .filter(|&v| v >= 320);
                        }
                        ui.label("×");
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.edit_height_str)
                                    .hint_text("Height (e.g. 720)")
                                    .desired_width(120.0),
                            )
                            .changed()
                        {
                            draft.window_height = self
                                .edit_height_str
                                .trim()
                                .parse::<u32>()
                                .ok()
                                .filter(|&v| v >= 240);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (label, w, h) in [
                            ("720p", 1280, 720),
                            ("1080p", 1920, 1080),
                            ("1440p", 2560, 1440),
                        ] {
                            if ui.small_button(label).clicked() {
                                draft.window_width = Some(w);
                                draft.window_height = Some(h);
                                self.edit_width_str = w.to_string();
                                self.edit_height_str = h.to_string();
                            }
                        }
                        if (draft.window_width.is_some()
                            || draft.window_height.is_some()
                            || !self.edit_width_str.is_empty()
                            || !self.edit_height_str.is_empty())
                            && ui.small_button("Clear").clicked()
                        {
                            draft.window_width = None;
                            draft.window_height = None;
                            self.edit_width_str.clear();
                            self.edit_height_str.clear();
                        }
                    });

                    ui.add_space(8.0);
                    ui.label(theme::semibold("Instance Badge Color"));
                    ui.horizontal_wrapped(|ui| {
                        for swatch in ICON_SWATCHES {
                            let selected = draft.icon_color == swatch;
                            let btn = Button::new("")
                                .fill(Color32::from_rgb(swatch[0], swatch[1], swatch[2]))
                                .stroke(egui::Stroke::new(
                                    if selected { 2.0_f32 } else { 1.0_f32 },
                                    if selected { p.text } else { p.border },
                                ))
                                .min_size(egui::vec2(24.0, 24.0))
                                .corner_radius(255);
                            if ui.add(btn).clicked() {
                                draft.icon_color = swatch;
                            }
                        }
                        ui.color_edit_button_srgb(&mut draft.icon_color);
                    });

                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(primary_button("Save")).clicked() {
                            save = true;
                        }
                        if ui
                            .add_enabled(!self.is_busy(), Button::new("Export .mrpack…"))
                            .clicked()
                        {
                            export_pack = true;
                        }
                        if ui
                            .add_enabled(!self.is_busy(), Button::new("Repair / Reinstall"))
                            .clicked()
                        {
                            repair = true;
                        }
                        if ui
                            .add_enabled(!self.is_busy(), Button::new("Duplicate"))
                            .clicked()
                        {
                            dup = true;
                        }
                        if ui.button("Open folder").clicked() {
                            crate::open_folder(&draft.game_dir(&self.root));
                        }
                        if self.confirm_delete_id.as_deref() == Some(draft.id.as_str()) {
                            ui.label(
                                RichText::new("Delete forever (worlds & backups)?")
                                    .color(p.error)
                                    .size(12.0),
                            );
                            if ui
                                .add_enabled(
                                    !self.is_busy(),
                                    Button::new(
                                        RichText::new("Confirm delete").color(Color32::WHITE),
                                    )
                                    .fill(p.error),
                                )
                                .clicked()
                            {
                                delete = true;
                            }
                            if ui.button("Cancel").clicked() {
                                self.confirm_delete_id = None;
                            }
                        } else if ui
                            .add_enabled(
                                !self.is_busy(),
                                Button::new(RichText::new("Delete").color(Color32::WHITE))
                                    .fill(p.error),
                            )
                            .clicked()
                        {
                            self.confirm_delete_id = Some(draft.id.clone());
                        }
                    });
                });

            if save {
                let id = draft.id.clone();
                let root = self.root.clone();
                if let Some(existing) = self.find_mut(&id) {
                    *existing = draft;
                    let _ = existing.save(&root);
                }
                self.edit_id = None;
            } else if export_pack {
                let id = draft.id.clone();
                let root = self.root.clone();
                let name = draft.name.clone();
                let game_dir = draft.game_dir(&root);
                let mc_version = draft.mc_version.clone();
                let loader = draft.loader;
                let loader_version = draft.loader_version.clone();
                if let Some(existing) = self.find_mut(&id) {
                    *existing = draft;
                    let _ = existing.save(&root);
                }
                self.start_export_mrpack(
                    runtime,
                    name,
                    game_dir,
                    mc_version,
                    loader,
                    loader_version,
                );
                self.edit_id = None;
            } else if repair {
                let id = draft.id.clone();
                let root = self.root.clone();
                if let Some(existing) = self.find_mut(&id) {
                    *existing = draft;
                    let _ = existing.save(&root);
                }
                self.start_install(runtime, &id);
                self.edit_id = None;
            } else if dup {
                let id = draft.id.clone();
                if let Err(err) = self.duplicate(&id) {
                    self.pending_error = Some(format!("Could not duplicate instance: {err:#}"));
                }
                self.edit_id = None;
            } else if delete {
                let id = draft.id.clone();
                if let Err(err) = self.delete(&id) {
                    self.pending_error = Some(format!("Could not delete instance: {err:#}"));
                } else if active_instance.as_deref() == Some(&id) {
                    *active_instance = None;
                }
            } else if open {
                self.edit_draft = Some(draft);
            } else {
                self.edit_id = None;
                self.confirm_delete_id = None;
            }
        }

        created_id
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

pub fn default_root() -> PathBuf {
    paths::minecraft_dir()
}

pub fn format_playtime(secs: u64) -> String {
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    if hours > 0 {
        format!("{hours}h {mins}m")
    } else if mins > 0 {
        format!("{mins}m")
    } else if secs > 0 {
        format!("{secs}s")
    } else {
        "0m".to_owned()
    }
}

/// Lightweight per-game-directory screenshot viewer (newest first, lazy thumbnails).
#[derive(Default)]
pub struct ScreenshotGallery {
    game_dir: Option<PathBuf>,
    entries: Vec<(PathBuf, String)>,
    textures: std::collections::HashMap<PathBuf, Option<egui::TextureHandle>>,
}

impl ScreenshotGallery {
    pub fn refresh(&mut self, game_dir: Option<&Path>) {
        self.game_dir = game_dir.map(Path::to_path_buf);
        self.entries.clear();
        self.textures.clear();
        let Some(dir) = game_dir else {
            return;
        };
        let shots_dir = dir.join("screenshots");
        let Ok(read) = fs::read_dir(&shots_dir) else {
            return;
        };
        let mut items: Vec<(std::time::SystemTime, PathBuf, String)> = read
            .flatten()
            .filter_map(|entry| {
                let ft = entry.file_type().ok()?;
                if !ft.is_file() {
                    return None;
                }
                let name = entry.file_name().into_string().ok()?;
                let lower = name.to_ascii_lowercase();
                if !lower.ends_with(".png") && !lower.ends_with(".jpg") && !lower.ends_with(".jpeg")
                {
                    return None;
                }
                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                Some((modified, entry.path(), name))
            })
            .collect();
        items.sort_by_key(|item| std::cmp::Reverse(item.0));
        items.truncate(24);
        self.entries = items.into_iter().map(|(_, p, n)| (p, n)).collect();
    }

    pub fn show(&mut self, ui: &mut egui::Ui, game_dir: Option<&Path>) {
        if self.game_dir.as_deref() != game_dir {
            self.refresh(game_dir);
        }
        let p = theme::palette(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Refresh").clicked() {
                self.refresh(game_dir);
            }
            if let Some(dir) = game_dir
                && ui.small_button("Open folder").clicked()
            {
                let shots = dir.join("screenshots");
                let _ = fs::create_dir_all(&shots);
                crate::launcher::open_folder(&shots);
            }
        });
        if self.entries.is_empty() {
            ui.label(
                RichText::new("No screenshots found yet. Press F2 in Minecraft to capture one.")
                    .small()
                    .color(p.muted),
            );
            return;
        }
        let mut delete_path: Option<PathBuf> = None;
        let ctx = ui.ctx().clone();
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .id_salt("screenshots_gallery_scroll")
            .max_height(260.0)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (path, name) in &self.entries {
                        let tex = self.textures.entry(path.clone()).or_insert_with(|| {
                            let meta = fs::metadata(path).ok()?;
                            if !meta.is_file() || meta.len() > 24 * 1024 * 1024 {
                                return None;
                            }
                            let bytes = fs::read(path).ok()?;
                            let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
                                .with_guessed_format()
                                .ok()?;
                            let mut limits = image::Limits::default();
                            limits.max_image_width = Some(8192);
                            limits.max_image_height = Some(8192);
                            limits.max_alloc = Some(128 * 1024 * 1024);
                            reader.limits(limits);
                            let img = reader.decode().ok()?;
                            let thumb = img.thumbnail(220, 130).to_rgba8();
                            let size = [thumb.width() as usize, thumb.height() as usize];
                            Some(ctx.load_texture(
                                format!("shot:{}", path.display()),
                                egui::ColorImage::from_rgba_unmultiplied(size, thumb.as_raw()),
                                egui::TextureOptions::LINEAR,
                            ))
                        });
                        egui::Frame::new()
                            .fill(p.panel)
                            .stroke(egui::Stroke::new(1.0_f32, p.border))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_width(170.0);
                                if let Some(handle) = tex.as_ref() {
                                    ui.add(
                                        egui::Image::new(handle)
                                            .fit_to_exact_size(egui::vec2(170.0, 96.0))
                                            .corner_radius(6),
                                    );
                                }
                                ui.label(RichText::new(name).small().color(p.muted));
                                ui.horizontal(|ui| {
                                    if ui.small_button("Open").clicked() {
                                        open_screenshot_file(path);
                                    }
                                    if ui.small_button("Copy path").clicked() {
                                        ui.ctx().copy_text(path.display().to_string());
                                    }
                                    if ui.small_button("Del").clicked() {
                                        delete_path = Some(path.clone());
                                    }
                                });
                            });
                    }
                });
            });
        if let Some(target) = delete_path {
            let _ = fs::remove_file(&target);
            self.refresh(game_dir);
        }
    }
}

fn open_screenshot_file(path: &Path) {
    if !path.is_file() {
        return;
    }
    let opener = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(path).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_playtime_human_readably() {
        assert_eq!(format_playtime(0), "0m");
        assert_eq!(format_playtime(45), "45s");
        assert_eq!(format_playtime(780), "13m");
        assert_eq!(format_playtime(8100), "2h 15m");
    }

    #[test]
    fn slugifies_unique_instance_ids() {
        let existing = vec![InstanceConfig {
            id: "survival".to_owned(),
            ..Default::default()
        }];
        assert_eq!(slugify_instance_id("Survival", &existing), "survival-2");
        assert_eq!(
            slugify_instance_id("Create Modpack!", &existing),
            "create-modpack"
        );
    }
}
