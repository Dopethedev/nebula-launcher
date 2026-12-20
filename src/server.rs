//! One-click headless Fabric Dedicated Server manager (ATLauncher-style).
//!
//! Runs a standalone Fabric server (`nogui`) so client rendering never competes
//! with server ticks for 10–20+ player sessions, then hands its local TCP port
//! straight to Nebula's existing Iroh private-world tunnel.

use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use eframe::egui::{self, Context as EguiContext, RichText, ScrollArea, TextEdit, Ui};
use serde::{Deserialize, Serialize};
use tokio::{runtime::Runtime, sync::watch, task::JoinHandle};

use crate::{
    offline, paths, primary_button,
    setup::{self, Progress, runtime::resolve_java_executable},
    theme,
};

const SERVER_JAR: &str = "fabric-server.jar";
const SERVER_JAR_META: &str = "fabric-server.meta";
const SERVER_CONFIG_FILE: &str = "server.json";
const MAX_SERVER_JAR_BYTES: u64 = 64 * 1024 * 1024;
const MAX_LOG_LINES: usize = 300;
const FABRIC_META: &str = "https://meta.fabricmc.net";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ServerConfig {
    pub mc_version: String,
    pub port: u16,
    pub ram_mb: u32,
    pub view_distance: u8,
    pub simulation_distance: u8,
    pub max_players: u16,
    pub motd: String,
    pub low_end_gc: bool,
    pub eula_accepted: bool,
    pub network_compression_threshold: i32,
    pub sync_chunk_writes: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            mc_version: offline::VANILLA_ID.to_owned(),
            port: 25565,
            ram_mb: 2048,
            view_distance: 8,
            simulation_distance: 6,
            max_players: 20,
            motd: "Nebula Dedicated Server".to_owned(),
            low_end_gc: true,
            eula_accepted: false,
            network_compression_threshold: 256,
            sync_chunk_writes: false,
        }
    }
}

pub enum ServerAction {
    SharePort(u16, String),
    Message(String, bool),
}

struct RunningServer {
    child: Child,
    stdin: Option<ChildStdin>,
    port: u16,
    motd: String,
    ready: Arc<Mutex<bool>>,
}

struct PrepareTask {
    task: JoinHandle<Result<PathBuf>>,
    progress: watch::Receiver<Progress>,
}

struct OptimizeTask {
    task: JoinHandle<Result<String>>,
    progress: watch::Receiver<Progress>,
}

pub struct ServerManager {
    root: PathBuf,
    pub config: ServerConfig,
    running: Option<RunningServer>,
    stopping: Option<thread::JoinHandle<()>>,
    preparing: Option<PrepareTask>,
    optimizing: Option<OptimizeTask>,
    optimize_status: Option<String>,
    client_only_mods: Vec<String>,
    logs: Arc<Mutex<VecDeque<String>>>,
    error: Option<String>,
}

impl Default for ServerManager {
    fn default() -> Self {
        Self::new(paths::data_dir().join("dedicated-server"))
    }
}

impl ServerManager {
    pub fn new(root: PathBuf) -> Self {
        let config = load_config(&root).unwrap_or_default();
        let client_only_mods = scan_client_only_mods(&root);
        Self {
            root,
            config,
            running: None,
            stopping: None,
            preparing: None,
            optimizing: None,
            optimize_status: None,
            client_only_mods,
            logs: Arc::new(Mutex::new(VecDeque::new())),
            error: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some() || self.stopping.is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.preparing.is_some() || self.optimizing.is_some()
    }

    pub fn save_config(&self) {
        if fs::create_dir_all(&self.root).is_ok()
            && let Ok(bytes) = serde_json::to_vec_pretty(&self.config)
        {
            let _ = setup::write_atomic(&self.root.join(SERVER_CONFIG_FILE), &bytes);
        }
    }

    pub fn poll(
        &mut self,
        ctx: &EguiContext,
        runtime: &Runtime,
        java_override: &str,
    ) -> Option<ServerAction> {
        // Clear finished background stop handle.
        if let Some(handle) = self.stopping.as_ref() {
            if handle.is_finished() {
                if let Some(h) = self.stopping.take() {
                    let _ = h.join();
                }
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }

        // Check exited server process.
        if let Some(running) = &mut self.running {
            match running.child.try_wait() {
                Ok(Some(status)) => {
                    let msg = format!("Dedicated server exited ({status}).");
                    self.running = None;
                    push_log(&self.logs, &msg);
                    ctx.request_repaint();
                    return Some(ServerAction::Message(msg, !status.success()));
                }
                Ok(None) => {
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
                Err(err) => {
                    self.running = None;
                    let msg = format!("Could not check dedicated server process: {err}");
                    self.error = Some(msg.clone());
                    return Some(ServerAction::Message(msg, true));
                }
            }
        }

        // Poll server optimization mod-bundle task.
        if let Some(opt) = self.optimizing.as_ref() {
            if !opt.task.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(120));
            } else if let Some(opt) = self.optimizing.take() {
                match runtime.block_on(opt.task) {
                    Ok(Ok(msg)) => {
                        // Persist tuned server properties only after optimization mods succeed.
                        self.config.view_distance = self.config.view_distance.min(8);
                        self.config.simulation_distance = self.config.simulation_distance.min(5);
                        self.config.network_compression_threshold = 256;
                        self.config.sync_chunk_writes = false;
                        self.config.low_end_gc = true;
                        self.save_config();
                        let _ = write_server_properties(&self.root, &self.config);
                        self.optimize_status = Some(msg.clone());
                        self.client_only_mods = scan_client_only_mods(&self.root);
                        self.error = None;
                        push_log(&self.logs, &msg);
                        return Some(ServerAction::Message(msg, false));
                    }
                    Ok(Err(err)) => {
                        let msg = format!("Server optimization failed: {err:#}");
                        self.error = Some(msg.clone());
                        return Some(ServerAction::Message(msg, true));
                    }
                    Err(err) => {
                        let msg = format!("Server optimization stopped: {err}");
                        self.error = Some(msg.clone());
                        return Some(ServerAction::Message(msg, true));
                    }
                }
            }
        }

        // Poll download/prepare task.
        let prep = self.preparing.as_ref()?;
        if !prep.task.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(120));
            return None;
        }
        let prep = self.preparing.take().expect("preparing server task");
        match runtime.block_on(prep.task) {
            Ok(Ok(jar_path)) => match self.spawn_server(&jar_path, java_override) {
                Ok(()) => Some(ServerAction::Message(
                    format!(
                        "Starting Fabric dedicated server on port {}…",
                        self.config.port
                    ),
                    false,
                )),
                Err(err) => {
                    let msg = format!("Could not start dedicated server: {err:#}");
                    self.error = Some(msg.clone());
                    Some(ServerAction::Message(msg, true))
                }
            },
            Ok(Err(err)) => {
                let msg = format!("Dedicated server setup failed: {err:#}");
                self.error = Some(msg.clone());
                Some(ServerAction::Message(msg, true))
            }
            Err(err) => {
                let msg = format!("Dedicated server setup stopped: {err}");
                self.error = Some(msg.clone());
                Some(ServerAction::Message(msg, true))
            }
        }
    }

    fn start_optimize(&mut self, runtime: &Runtime) {
        if self.is_busy() || self.is_running() {
            return;
        }
        self.error = None;
        self.optimize_status = None;
        let target = crate::content::ModrinthTarget {
            mc_version: self.config.mc_version.trim().to_owned(),
            loader: crate::setup::loaders::LoaderKind::Fabric,
        };
        let root = self.root.clone();
        let (tx, rx) = watch::channel(Progress::phase("Checking server optimization mods"));
        self.optimizing = Some(OptimizeTask {
            task: runtime.spawn(crate::content::install_server_optimization_mods(
                target, root, tx,
            )),
            progress: rx,
        });
    }

    fn start_prepare(&mut self, runtime: &Runtime) {
        if self.is_busy() || self.is_running() {
            return;
        }
        if !self.config.eula_accepted {
            self.error =
                Some("Accept Mojang's EULA checkbox before starting the server.".to_owned());
            return;
        }
        self.error = None;
        self.client_only_mods = scan_client_only_mods(&self.root);
        self.save_config();
        if let Ok(mut logs) = self.logs.lock() {
            logs.clear();
        }
        let root = self.root.clone();
        let cfg = self.config.clone();
        let (tx, rx) = watch::channel(Progress::phase("Preparing Fabric server"));
        self.preparing = Some(PrepareTask {
            task: runtime.spawn(prepare_server(root, cfg, tx)),
            progress: rx,
        });
    }

    fn spawn_server(&mut self, jar_path: &Path, java_override: &str) -> Result<()> {
        let java = resolve_java_executable(java_override)
            .context("Java 21 not found. Install Minecraft once or set a Java path in Settings.")?;
        let mut cmd = Command::new(java);
        cmd.current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.args(build_server_args(
            self.config.ram_mb,
            self.config.low_end_gc,
            jar_path,
        ));
        let mut child = cmd
            .spawn()
            .context("Failed to launch Fabric dedicated server Java process.")?;
        let stdin = child.stdin.take();
        let ready = Arc::new(Mutex::new(false));

        if let Some(stdout) = child.stdout.take() {
            let logs = self.logs.clone();
            let ready_flag = ready.clone();
            thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if is_server_ready_line(&line)
                        && let Ok(mut r) = ready_flag.lock()
                    {
                        *r = true;
                    }
                    push_log(&logs, &line);
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let logs = self.logs.clone();
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    push_log(&logs, &format!("[stderr] {line}"));
                }
            });
        }

        self.running = Some(RunningServer {
            child,
            stdin,
            port: self.config.port,
            motd: self.config.motd.clone(),
            ready,
        });
        Ok(())
    }

    pub fn stop_in_background(&mut self) {
        if let Some(mut running) = self.running.take() {
            let logs = self.logs.clone();
            push_log(&logs, "Stopping dedicated server…");
            let handle = thread::spawn(move || {
                if let Some(mut stdin) = running.stdin.take() {
                    let _ = stdin.write_all(b"stop\n");
                    let _ = stdin.flush();
                }
                let mut exited = false;
                for _ in 0..150 {
                    if matches!(running.child.try_wait(), Ok(Some(_))) {
                        exited = true;
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                if !exited {
                    let _ = running.child.kill();
                    let _ = running.child.wait();
                }
                push_log(&logs, "Dedicated server exited.");
            });
            self.stopping = Some(handle);
        }
    }

    pub fn stop(&mut self) {
        if let Some(handle) = self.stopping.take() {
            let _ = handle.join();
        }
        if let Some(mut running) = self.running.take() {
            if let Some(mut stdin) = running.stdin.take() {
                let _ = stdin.write_all(b"stop\n");
                let _ = stdin.flush();
            }
            push_log(&self.logs, "Sent 'stop' command to dedicated server…");
            // Give the server time to flush chunks before forcing termination.
            let mut exited = false;
            for _ in 0..150 {
                if matches!(running.child.try_wait(), Ok(Some(_))) {
                    exited = true;
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
            if !exited {
                let _ = running.child.kill();
                let _ = running.child.wait();
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        is_sharing: bool,
    ) -> Option<ServerAction> {
        let p = theme::palette(ui.ctx());
        let mut action = None;
        let server_ready = self
            .running
            .as_ref()
            .and_then(|r| r.ready.lock().ok().map(|v| *v))
            .unwrap_or(false);

        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::CollapsingHeader::new(theme::semibold(
                "Dedicated Server Mode (10–20+ players)",
            ))
            .default_open(self.is_running() || self.is_busy())
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    theme::badge_pill(ui, "HEADLESS · NO CLIENT LAG", p.accent_icon);
                    if self.is_running() {
                        theme::badge_pill(
                            ui,
                            if server_ready { "ONLINE" } else { "STARTING" },
                            if server_ready { p.online } else { p.warn },
                        );
                    }
                });
                ui.label(
                    RichText::new(
                        "Runs a separate headless Fabric server (no client rendering competing with server ticks) and shares it over Nebula's encrypted Iroh tunnel.",
                    )
                    .small()
                    .color(p.muted),
                );
                ui.add_space(6.0);

                let editable = !self.is_running() && !self.is_busy();
                ui.add_enabled_ui(editable, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("MC version:");
                        ui.add(
                            TextEdit::singleline(&mut self.config.mc_version)
                                .desired_width(82.0),
                        );
                        ui.label("Port:");
                        ui.add(
                            egui::DragValue::new(&mut self.config.port)
                                .range(1024..=65535)
                                .speed(1),
                        );
                        ui.label("Max players:");
                        ui.add(
                            egui::DragValue::new(&mut self.config.max_players)
                                .range(2..=100)
                                .speed(1),
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("RAM:");
                        let max_ram = offline::ram_max_mb();
                        ui.add(
                            egui::Slider::new(&mut self.config.ram_mb, 1024..=max_ram)
                                .step_by(512.0)
                                .text("MB"),
                        );
                        ui.label("View:");
                        ui.add(
                            egui::DragValue::new(&mut self.config.view_distance)
                                .range(4..=32),
                        );
                        ui.label("Sim:");
                        ui.add(
                            egui::DragValue::new(&mut self.config.simulation_distance)
                                .range(4..=16),
                        );
                        ui.label("Compress:");
                        ui.add(
                            egui::DragValue::new(&mut self.config.network_compression_threshold)
                                .range(-1..=1024)
                                .speed(8),
                        )
                        .on_hover_text(
                            "network-compression-threshold in server.properties (256 recommended for multiplayer).",
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("MOTD:");
                        ui.add(
                            TextEdit::singleline(&mut self.config.motd)
                                .desired_width(240.0),
                        );
                        ui.checkbox(&mut self.config.low_end_gc, "Low-end G1GC flags");
                        ui.checkbox(&mut self.config.sync_chunk_writes, "Sync chunk writes")
                            .on_hover_text("Keep unchecked for async disk I/O (much smoother multiplayer).");
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(
                            &mut self.config.eula_accepted,
                            "I agree to Mojang's Minecraft EULA",
                        );
                        ui.hyperlink_to("(aka.ms/MinecraftEULA)", "https://aka.ms/MinecraftEULA");
                    });
                });

                ui.add_space(6.0);
                if let Some(prep) = &self.preparing {
                    let prog = *prep.progress.borrow();
                    ui.label(RichText::new(format!("{}…", prog.label)).color(p.accent_icon));
                } else if let Some(opt) = &self.optimizing {
                    let prog = *opt.progress.borrow();
                    let count = if prog.total > 0 {
                        format!(" ({}/{})", prog.done, prog.total)
                    } else {
                        String::new()
                    };
                    ui.label(
                        RichText::new(format!("{}…{count}", prog.label)).color(p.accent_icon),
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        if let Some(running) = &self.running {
                            if ui
                                .add_enabled(
                                    server_ready && !is_sharing,
                                    primary_button("Share via Iroh"),
                                )
                                .on_hover_text(
                                    "Expose this dedicated server through Nebula's private invite codes.",
                                )
                                .clicked()
                            {
                                action = Some(ServerAction::SharePort(
                                    running.port,
                                    running.motd.clone(),
                                ));
                            }
                            if ui.button("Stop Server").clicked() {
                                self.stop_in_background();
                                action = Some(ServerAction::Message(
                                    "Stopping dedicated server…".to_owned(),
                                    false,
                                ));
                            }
                            if ui.button("Open folder").clicked() {
                                let _ = fs::create_dir_all(&self.root);
                                crate::open_folder(&self.root);
                            }
                        } else {
                            if ui
                                .add_enabled(
                                    self.config.eula_accepted,
                                    primary_button("Install & Start Server"),
                                )
                                .on_disabled_hover_text("Check the Minecraft EULA box above first.")
                                .clicked()
                            {
                                self.start_prepare(runtime);
                            }
                            if ui
                                .button("Optimize Server")
                                .on_hover_text(
                                    "Install Lithium, FerriteCore, ModernFix, ScalableLux, Krypton, ServerCore & VMP and tune server.properties for 10–20+ players.",
                                )
                                .clicked()
                            {
                                self.start_optimize(runtime);
                            }
                            if ui.button("Open folder").clicked() {
                                let _ = fs::create_dir_all(&self.root);
                                crate::open_folder(&self.root);
                            }
                        }
                    });
                }

                if !self.client_only_mods.is_empty() {
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(p.warn.gamma_multiply(0.11))
                        .stroke(egui::Stroke::new(1.0_f32, p.warn.gamma_multiply(0.45)))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Client-only mod(s) in server mods/: {} — remove them to prevent crashes.",
                                        self.client_only_mods.join(", ")
                                    ))
                                    .small()
                                    .color(p.warn),
                                );
                                if ui.small_button("Re-scan").clicked() {
                                    self.client_only_mods = scan_client_only_mods(&self.root);
                                }
                            });
                        });
                }
                if let Some(status) = &self.optimize_status {
                    ui.add_space(4.0);
                    ui.label(RichText::new(status).small().color(p.online));
                }

                if let Some(err) = &self.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(err).small().color(p.error));
                }

                if let Ok(logs) = self.logs.lock()
                    && !logs.is_empty()
                {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(p.sidebar)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            ScrollArea::vertical()
                                .id_salt("dedicated_server_logs")
                                .max_height(140.0)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    for line in logs.iter() {
                                        ui.label(
                                            RichText::new(line)
                                                .monospace()
                                                .size(11.0)
                                                .color(p.muted),
                                        );
                                    }
                                });
                        });
                }
            });
        });
        action
    }
}

impl Drop for ServerManager {
    fn drop(&mut self) {
        self.stop();
    }
}

fn load_config(root: &Path) -> Result<ServerConfig> {
    let bytes = fs::read(root.join(SERVER_CONFIG_FILE))?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn push_log(logs: &Arc<Mutex<VecDeque<String>>>, line: &str) {
    if let Ok(mut buf) = logs.lock() {
        buf.push_back(line.to_owned());
        while buf.len() > MAX_LOG_LINES {
            buf.pop_front();
        }
    }
}

fn is_server_ready_line(line: &str) -> bool {
    line.contains("Done (") && line.contains("For help, type")
}

/// Scan `server_root/mods/*.jar` for Fabric mods declaring `"environment": "client"`
/// so hosts get warned before launching a dedicated server with client-only mods.
pub fn scan_client_only_mods(server_root: &Path) -> Vec<String> {
    use std::io::Read;
    let mods_dir = server_root.join("mods");
    let Ok(entries) = fs::read_dir(mods_dir) else {
        return Vec::new();
    };
    let mut warnings = Vec::new();
    for entry in entries.flatten().take(250) {
        if !entry
            .file_type()
            .is_ok_and(|ft| !ft.is_symlink() && ft.is_file())
        {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".jar") {
            continue;
        }
        let Ok(file) = fs::File::open(&path) else {
            continue;
        };
        let Ok(mut zip) = zip::ZipArchive::new(file) else {
            continue;
        };
        let Ok(manifest) = zip.by_name("fabric.mod.json") else {
            continue;
        };
        let mut text = String::new();
        if manifest.take(128 * 1024).read_to_string(&mut text).is_err() {
            continue;
        }
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text)
            && json.get("environment").and_then(|v| v.as_str()) == Some("client")
        {
            warnings.push(name.to_owned());
        }
    }
    warnings.sort_by_key(|a| a.to_lowercase());
    warnings
}

fn build_server_args(ram_mb: u32, low_end_gc: bool, jar_path: &Path) -> Vec<String> {
    let heap = ram_mb.max(1024);
    let mut args = vec![format!("-Xms{heap}M"), format!("-Xmx{heap}M")];
    if low_end_gc {
        args.extend(offline::LOW_END_JVM_ARGS.iter().map(|s| (*s).to_owned()));
    }
    args.push("-jar".to_owned());
    args.push(jar_path.display().to_string());
    args.push("nogui".to_owned());
    args
}

fn write_eula(root: &Path, accepted: bool) -> Result<()> {
    ensure!(accepted, "Minecraft EULA must be accepted before starting.");
    fs::create_dir_all(root)?;
    let content = format!("eula={}\n", if accepted { "true" } else { "false" });
    setup::write_atomic(&root.join("eula.txt"), content.as_bytes())?;
    Ok(())
}

fn write_server_properties(root: &Path, cfg: &ServerConfig) -> Result<()> {
    fs::create_dir_all(root)?;
    let path = root.join("server.properties");
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let updates: Vec<(&str, String)> = vec![
        ("online-mode", "false".to_owned()),
        ("server-ip", "127.0.0.1".to_owned()),
        ("server-port", cfg.port.to_string()),
        ("view-distance", cfg.view_distance.to_string()),
        ("simulation-distance", cfg.simulation_distance.to_string()),
        ("max-players", cfg.max_players.to_string()),
        ("motd", cfg.motd.replace(['\r', '\n'], " ")),
        ("white-list", "false".to_owned()),
        (
            "network-compression-threshold",
            cfg.network_compression_threshold.to_string(),
        ),
        (
            "sync-chunk-writes",
            if cfg.sync_chunk_writes {
                "true"
            } else {
                "false"
            }
            .to_owned(),
        ),
    ];
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for line in existing.lines() {
        if let Some((raw_key, _)) = line.split_once('=') {
            let key = raw_key.trim();
            // Preserve user's explicit white-list setting if already configured.
            if key == "white-list" {
                seen.insert(key);
                out.push(line.to_owned());
                continue;
            }
            if let Some((_, val)) = updates.iter().find(|(k, _)| *k == key) {
                if seen.insert(key) {
                    out.push(format!("{key}={val}"));
                }
                continue;
            }
        }
        out.push(line.to_owned());
    }
    for (key, val) in &updates {
        if !seen.contains(key) {
            out.push(format!("{key}={val}"));
        }
    }
    let mut text = out.join("\n");
    text.push('\n');
    setup::write_atomic(&path, text.as_bytes())?;
    Ok(())
}

#[derive(Deserialize)]
struct FabricLoaderEntry {
    loader: FabricVersion,
}

#[derive(Deserialize)]
struct FabricInstallerEntry {
    version: String,
    stable: bool,
}

#[derive(Deserialize)]
struct FabricVersion {
    version: String,
    stable: bool,
}

async fn prepare_server(
    root: PathBuf,
    cfg: ServerConfig,
    progress: watch::Sender<Progress>,
) -> Result<PathBuf> {
    write_eula(&root, cfg.eula_accepted)?;
    write_server_properties(&root, &cfg)?;
    let mc = cfg.mc_version.trim();
    ensure!(
        !mc.is_empty()
            && mc
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_'),
        "Invalid Minecraft version string."
    );
    let jar_path = root.join(SERVER_JAR);
    let meta_path = root.join(SERVER_JAR_META);
    let cached_mc = fs::read_to_string(&meta_path).ok();
    if jar_path.is_file()
        && jar_path.metadata()?.len() > 100 * 1024
        && cached_mc.as_deref().map(str::trim) == Some(mc)
    {
        return Ok(jar_path);
    }

    progress.send_replace(Progress::phase("Querying Fabric server metadata"));
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .https_only(true)
        .user_agent(concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(12))
        .read_timeout(Duration::from_secs(60))
        .build()?;
    let loaders: Vec<FabricLoaderEntry> = client
        .get(format!("{FABRIC_META}/v2/versions/loader/{mc}"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let loader_ver = loaders
        .iter()
        .find(|e| e.loader.stable)
        .or_else(|| loaders.first())
        .map(|e| e.loader.version.clone())
        .context("No Fabric loader version available for that Minecraft version.")?;

    let installers: Vec<FabricInstallerEntry> = client
        .get(format!("{FABRIC_META}/v2/versions/installer"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let installer_ver = installers
        .iter()
        .find(|e| e.stable)
        .or_else(|| installers.first())
        .map(|e| e.version.clone())
        .context("No Fabric installer version available.")?;

    let url =
        format!("{FABRIC_META}/v2/versions/loader/{mc}/{loader_ver}/{installer_ver}/server/jar");
    progress.send_replace(Progress::phase("Downloading Fabric server launcher"));
    let mut resp = client.get(&url).send().await?.error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        ensure!(
            (bytes.len() + chunk.len()) as u64 <= MAX_SERVER_JAR_BYTES,
            "Fabric server JAR exceeded 64 MiB limit."
        );
        bytes.extend_from_slice(&chunk);
    }
    ensure!(
        bytes.starts_with(b"PK\x03\x04"),
        "Downloaded server JAR is not a valid archive."
    );
    setup::write_atomic(&jar_path, &bytes)?;
    setup::write_atomic(&meta_path, mc.as_bytes())?;
    if jar_path.is_file() {
        Ok(jar_path)
    } else {
        bail!("Failed to persist Fabric server JAR.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_eula_requires_explicit_acceptance() {
        let dir = tempfile::tempdir().unwrap();
        assert!(write_eula(dir.path(), false).is_err());
        assert!(!dir.path().join("eula.txt").exists());
        write_eula(dir.path(), true).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("eula.txt")).unwrap(),
            "eula=true\n"
        );
    }

    #[test]
    fn write_server_properties_updates_and_preserves_custom_keys() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("server.properties"),
            "level-name=my_smp\nview-distance=16\nonline-mode=true\npvp=false\n",
        )
        .unwrap();
        let cfg = ServerConfig {
            port: 25577,
            max_players: 25,
            view_distance: 8,
            simulation_distance: 6,
            motd: "Friends SMP".to_owned(),
            ..ServerConfig::default()
        };
        write_server_properties(dir.path(), &cfg).unwrap();
        let text = fs::read_to_string(dir.path().join("server.properties")).unwrap();
        assert!(text.contains("level-name=my_smp\n"));
        assert!(text.contains("pvp=false\n"));
        assert!(text.contains("online-mode=false\n"));
        assert!(text.contains("server-ip=127.0.0.1\n"));
        assert!(text.contains("server-port=25577\n"));
        assert!(text.contains("view-distance=8\n"));
        assert!(text.contains("simulation-distance=6\n"));
        assert!(text.contains("max-players=25\n"));
        assert!(text.contains("motd=Friends SMP\n"));
        assert!(text.contains("network-compression-threshold=256\n"));
        assert!(text.contains("sync-chunk-writes=false\n"));
        assert_eq!(text.matches("view-distance=").count(), 1);

        // Existing white-list=true and spaced keys must be preserved/updated cleanly;
        // exposed server-ip=0.0.0.0 must be forced back to loopback.
        fs::write(
            dir.path().join("server.properties"),
            "white-list=true\nview-distance = 12\nserver-ip=0.0.0.0\n",
        )
        .unwrap();
        write_server_properties(dir.path(), &cfg).unwrap();
        let text2 = fs::read_to_string(dir.path().join("server.properties")).unwrap();
        assert!(text2.contains("white-list=true\n"));
        assert!(!text2.contains("white-list=false\n"));
        assert!(text2.contains("server-ip=127.0.0.1\n"));
        assert!(!text2.contains("server-ip=0.0.0.0\n"));
        assert_eq!(text2.matches("view-distance=").count(), 1);
    }

    #[test]
    fn build_server_args_includes_nogui_and_low_end_gc() {
        let args = build_server_args(2048, true, Path::new("/srv/fabric-server.jar"));
        assert!(args.contains(&"-Xmx2048M".to_owned()));
        assert!(args.contains(&"-XX:+UseG1GC".to_owned()));
        assert!(args.contains(&"nogui".to_owned()));
        let plain = build_server_args(512, false, Path::new("/srv/fabric-server.jar"));
        assert!(plain.contains(&"-Xmx1024M".to_owned()));
        assert!(!plain.contains(&"-XX:+UseG1GC".to_owned()));
    }

    #[test]
    fn detects_client_only_fabric_mods_in_server_folder() {
        use std::io::Write;
        use zip::{ZipWriter, write::SimpleFileOptions};
        let dir = tempfile::tempdir().unwrap();
        let mods = dir.path().join("mods");
        fs::create_dir_all(&mods).unwrap();
        let write_jar = |name: &str, env: &str| {
            let file = fs::File::create(mods.join(name)).unwrap();
            let mut w = ZipWriter::new(file);
            w.start_file("fabric.mod.json", SimpleFileOptions::default())
                .unwrap();
            write!(
                w,
                r#"{{"schemaVersion":1,"id":"test","environment":"{env}"}}"#
            )
            .unwrap();
            w.finish().unwrap();
        };
        write_jar("sodium-client.jar", "client");
        write_jar("lithium-both.jar", "*");
        write_jar("servercore.jar", "server");
        assert_eq!(
            scan_client_only_mods(dir.path()),
            vec!["sodium-client.jar".to_owned()]
        );
    }

    #[test]
    fn detects_server_ready_log_line() {
        assert!(is_server_ready_line(
            "[12:00:01 INFO]: Done (4.213s)! For help, type \"help\""
        ));
        assert!(!is_server_ready_line(
            "[12:00:00 INFO]: Preparing spawn area: 45%"
        ));
    }
}
