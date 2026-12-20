//! Live virtualized Minecraft game console and smart crash analyzer
//! (masks sensitive session tokens, formats hex exit codes, diagnoses common crashes).

use std::{
    collections::VecDeque,
    io::{BufRead, BufReader},
    path::Path,
    process::Child,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use eframe::egui::{self, Button, RichText, ScrollArea, TextEdit, Ui};
use serde::Deserialize;
use tokio::runtime::Runtime;

use crate::theme;

const MAX_LINES: usize = 5000;
const MCLOGS_UPLOAD_URL: &str = "https://api.mclo.gs/1/log";
const MCLOGS_MAX_LINES: usize = 25_000;
const MCLOGS_MAX_BYTES: usize = 9 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
    Debug,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub text: String,
    pub level: LogLevel,
}

#[derive(Clone, Default)]
pub struct LogBuffer {
    lines: Arc<Mutex<VecDeque<LogLine>>>,
    lan_port: Arc<Mutex<Option<u16>>>,
}

impl LogBuffer {
    pub fn push_raw(&self, raw: &str) {
        let masked = mask_sensitive(raw);
        if let Some(port) = parse_lan_port(&masked) {
            *self.lan_port.lock().unwrap_or_else(PoisonError::into_inner) = Some(port);
        } else if masked.contains("Stopping singleplayer server") {
            *self.lan_port.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
        let level = detect_level(&masked);
        let mut guard = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.len() >= MAX_LINES {
            guard.pop_front();
        }
        guard.push_back(LogLine {
            text: masked,
            level,
        });
    }

    pub fn detected_lan_port(&self) -> Option<u16> {
        *self.lan_port.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn clear_lan_port(&self) {
        *self.lan_port.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub fn push_launcher(&self, msg: &str) {
        self.push_raw(&format!("[Nebula] {msg}"));
    }

    pub fn snapshot(&self) -> Vec<LogLine> {
        self.lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    pub fn clear(&self) {
        self.lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.clear_lan_port();
    }

    pub fn full_text(&self) -> String {
        let guard = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Attach background reader threads to a spawned Minecraft process's piped stdout/stderr.
pub fn attach_child_logs(child: &mut Child, buffer: &LogBuffer, ctx: Option<egui::Context>) {
    fn pump_stream(
        stream: impl std::io::Read + Send + 'static,
        buffer: LogBuffer,
        ctx: Option<egui::Context>,
    ) {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut raw = Vec::with_capacity(512);
            loop {
                raw.clear();
                match reader.read_until(b'\n', &mut raw) {
                    Ok(0) => break,
                    Ok(_) => {
                        while matches!(raw.last(), Some(b'\n' | b'\r')) {
                            raw.pop();
                        }
                        let line = String::from_utf8_lossy(&raw);
                        buffer.push_raw(&line);
                        if let Some(c) = &ctx {
                            c.request_repaint();
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
    }
    if let Some(stdout) = child.stdout.take() {
        pump_stream(stdout, buffer.clone(), ctx.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        pump_stream(stderr, buffer.clone(), ctx);
    }
}

pub fn mask_sensitive(line: &str) -> String {
    type StopFn = fn(char) -> bool;
    let mut out = line.to_owned();
    let markers: &[(&str, StopFn)] = &[
        ("--accessToken ", char::is_whitespace),
        ("--accessToken=", char::is_whitespace),
        ("XBL3.0 x=", char::is_whitespace),
        ("Bearer ", |c| {
            c.is_whitespace() || matches!(c, '"' | ',' | ';')
        }),
        ("Session ID is token:", |c| c.is_whitespace() || c == ')'),
        ("\"access_token\":\"", |c| c == '"'),
        ("\"accessToken\":\"", |c| c == '"'),
        ("\"refresh_token\":\"", |c| c == '"'),
    ];
    for &(marker, is_stop) in markers {
        let mut cursor = 0;
        while let Some(rel_pos) = out[cursor..].find(marker) {
            let start = cursor + rel_pos + marker.len();
            let end = out[start..]
                .find(is_stop)
                .map(|i| start + i)
                .unwrap_or(out.len());
            out.replace_range(start..end, "<redacted>");
            cursor = start + "<redacted>".len();
        }
    }
    out
}

fn detect_level(line: &str) -> LogLevel {
    if line.contains("/ERROR]")
        || line.contains("/FATAL]")
        || line.contains("Exception")
        || line.contains("Caused by:")
        || line.contains("ERROR")
    {
        LogLevel::Error
    } else if line.contains("/WARN]") || line.contains("WARNING") {
        LogLevel::Warn
    } else if line.contains("/DEBUG]") || line.contains("/TRACE]") {
        LogLevel::Debug
    } else {
        LogLevel::Info
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrashFixAction {
    BumpRam4Gb,
    OpenSettings,
    OpenMods,
    EnableLowEnd,
}

impl CrashFixAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::BumpRam4Gb => "Bump RAM to 4 GB",
            Self::OpenSettings => "Open Settings (Java)",
            Self::OpenMods => "Open Mods",
            Self::EnableLowEnd => "Enable Low-End Mode",
        }
    }
}

#[derive(Clone, Debug)]
pub struct CrashDiagnosis {
    pub title: String,
    pub suggestion: String,
    pub fix: Option<CrashFixAction>,
}

#[derive(Clone, Debug, Default)]
pub struct MclogsInsights {
    pub software: Option<String>,
    pub problems: Vec<(String, Vec<String>)>,
}

#[derive(Clone, Debug)]
struct UploadResult {
    url: String,
    insights: Option<MclogsInsights>,
}

pub fn format_exit_code(status: std::process::ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("exit code {code} (0x{:08X})", code as u32),
        None => format!("signal ({status})"),
    }
}

pub fn analyze_crash(lines: &[LogLine]) -> Vec<CrashDiagnosis> {
    let joined: String = lines
        .iter()
        .rev()
        .take(250)
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let lower = joined.to_ascii_lowercase();
    let mut findings = Vec::new();

    if lower.contains("outofmemoryerror") || lower.contains("insufficient memory") {
        findings.push(CrashDiagnosis {
            title: "Out of Memory (RAM exhausted)".to_owned(),
            suggestion: "Increase allocated RAM for this setup in its card or Settings (e.g. 4–6 GB for modpacks).".to_owned(),
            fix: Some(CrashFixAction::BumpRam4Gb),
        });
    }
    if lower.contains("unsupportedclassversionerror") || lower.contains("class file version") {
        findings.push(CrashDiagnosis {
            title: "Incompatible Java Version".to_owned(),
            suggestion: "This Minecraft or mod version needs a different Java release (Java 8 for ≤1.16.5, Java 17 for 1.17–1.20.4, Java 21 for ≥1.20.5). Clear Java override or run Repair.".to_owned(),
            fix: Some(CrashFixAction::OpenSettings),
        });
    }
    if lower.contains("modresolutionexception")
        || lower.contains("missing or unsupported mandatory dependencies")
        || lower.contains("requires any version of")
    {
        findings.push(CrashDiagnosis {
            title: "Missing Mod Dependency".to_owned(),
            suggestion: "Check the highlighted error lines for the missing mod (such as Fabric API or a library mod) and install it from Mods.".to_owned(),
            fix: Some(CrashFixAction::OpenMods),
        });
    }
    if lower.contains("duplicate mods") || lower.contains("provides the same mod") {
        findings.push(CrashDiagnosis {
            title: "Duplicate Mod Detected".to_owned(),
            suggestion: "Remove the older duplicate .jar from the instance's mods folder."
                .to_owned(),
            fix: Some(CrashFixAction::OpenMods),
        });
    }
    if lower.contains("glfw error")
        || lower.contains("pixel format not accelerated")
        || lower.contains("exception_access_violation")
    {
        findings.push(CrashDiagnosis {
            title: "Graphics / OpenGL Driver Fault".to_owned(),
            suggestion: "Update your GPU drivers or disable incompatible shader/rendering mods."
                .to_owned(),
            fix: Some(CrashFixAction::EnableLowEnd),
        });
    }
    findings
}

pub struct ConsoleState {
    search: String,
    show_info: bool,
    show_warn: bool,
    show_error: bool,
    show_debug: bool,
    auto_scroll: bool,
    pub last_crash: Option<(String, Vec<CrashDiagnosis>)>,
    upload_task: Option<tokio::task::JoinHandle<Result<UploadResult>>>,
    uploaded_url: Option<String>,
    uploaded_insights: Option<MclogsInsights>,
    upload_error: Option<String>,
}

impl Default for ConsoleState {
    fn default() -> Self {
        Self {
            search: String::new(),
            show_info: true,
            show_warn: true,
            show_error: true,
            show_debug: true,
            auto_scroll: true,
            last_crash: None,
            upload_task: None,
            uploaded_url: None,
            uploaded_insights: None,
            upload_error: None,
        }
    }
}

impl ConsoleState {
    fn poll_upload(&mut self, ui: &mut Ui, runtime: &Runtime) {
        let Some(handle) = self.upload_task.as_ref() else {
            return;
        };
        if !handle.is_finished() {
            ui.ctx().request_repaint_after(Duration::from_millis(80));
            return;
        }
        if let Some(handle) = self.upload_task.take() {
            match runtime.block_on(handle) {
                Ok(Ok(res)) => {
                    ui.ctx().copy_text(res.url.clone());
                    self.uploaded_url = Some(res.url);
                    self.uploaded_insights = res.insights;
                    self.upload_error = None;
                }
                Ok(Err(err)) => {
                    self.upload_error = Some(format!("{err:#}"));
                }
                Err(err) => {
                    self.upload_error = Some(format!("Upload task failed: {err}"));
                }
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        runtime: &Runtime,
        buffer: &LogBuffer,
        is_running: bool,
        latest_log: Option<&Path>,
    ) -> Option<CrashFixAction> {
        self.poll_upload(ui, runtime);
        let p = theme::palette(ui.ctx());
        let all_lines = buffer.snapshot();
        let mut requested_fix = None;

        let mut dismiss_crash = false;
        if let Some((code_text, diagnoses)) = &self.last_crash {
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        theme::bold(format!("Last game exit: {code_text}"))
                            .size(16.0)
                            .color(p.error),
                    );
                    if ui.button("Dismiss").clicked() {
                        dismiss_crash = true;
                    }
                });
                if diagnoses.is_empty() {
                    ui.label(
                        RichText::new(
                            "Inspect the filtered ERROR lines below or open latest.log for details.",
                        )
                        .color(p.muted),
                    );
                } else {
                    for d in diagnoses {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(theme::semibold(&d.title).color(p.warn));
                            if let Some(fix) = d.fix
                                && ui.small_button(fix.label()).clicked()
                            {
                                requested_fix = Some(fix);
                            }
                        });
                        ui.label(RichText::new(&d.suggestion).color(p.muted));
                    }
                }
            });
            ui.add_space(8.0);
        }
        if dismiss_crash {
            self.last_crash = None;
        }

        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::heading("Live Game Console", 18.0));
                if is_running {
                    theme::badge_pill(ui, "LIVE", p.online);
                } else {
                    theme::badge_pill(ui, "IDLE", p.muted);
                }
                ui.add_space(8.0);
                ui.add(
                    TextEdit::singleline(&mut self.search)
                        .hint_text("Filter logs…")
                        .desired_width(210.0),
                );
                let wr = p.widget_radius();
                for (flag, label, color) in [
                    (&mut self.show_info, "Info", p.accent_icon),
                    (&mut self.show_warn, "Warn", p.warn),
                    (&mut self.show_error, "Error", p.error),
                    (&mut self.show_debug, "Debug", p.muted),
                ] {
                    let active = *flag;
                    let fill = if active {
                        color.gamma_multiply(if p.is_light { 0.14 } else { 0.20 })
                    } else {
                        p.elevated.gamma_multiply(0.45)
                    };
                    let stroke = if active {
                        color.gamma_multiply(0.65)
                    } else {
                        p.subtle_border()
                    };
                    let text_color = if active {
                        if p.is_light && theme::contrast_ratio(color, p.panel) < 4.5 {
                            p.text
                        } else {
                            color
                        }
                    } else {
                        p.muted
                    };
                    if ui
                        .add(
                            Button::new(RichText::new(label).size(12.0).color(text_color))
                                .fill(fill)
                                .stroke(egui::Stroke::new(1.0_f32, stroke))
                                .corner_radius(wr),
                        )
                        .clicked()
                    {
                        *flag = !*flag;
                    }
                }
                theme::toggle_switch(ui, &mut self.auto_scroll, "Auto-scroll");
            });

            ui.add_space(6.0);
            let uploading = self.upload_task.is_some();
            ui.horizontal_wrapped(|ui| {
                if ui.add(Button::new("Copy redacted log")).clicked() {
                    ui.ctx().copy_text(buffer.full_text());
                }
                let upload_label = if uploading {
                    "Uploading to mclo.gs…"
                } else {
                    "Upload to mclo.gs"
                };
                if ui
                    .add_enabled(!uploading, Button::new(upload_label))
                    .on_hover_text(
                        "Uploads the redacted console log (or latest.log) to mclo.gs and copies the link.",
                    )
                    .clicked()
                {
                    self.upload_error = None;
                    let live_text = buffer.full_text();
                    let fallback_path = latest_log.map(Path::to_path_buf);
                    self.upload_task = Some(runtime.spawn(async move {
                        let raw = if !live_text.trim().is_empty() {
                            live_text
                        } else if let Some(path) = fallback_path {
                            use tokio::io::{AsyncReadExt, AsyncSeekExt};
                            let mut file = tokio::fs::File::open(&path)
                                .await
                                .context("Could not read latest.log.")?;
                            let len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
                            let max = MCLOGS_MAX_BYTES as u64;
                            if len > max {
                                let _ = file.seek(std::io::SeekFrom::End(-(max as i64))).await;
                            }
                            let mut bytes = Vec::new();
                            file.take(max)
                                .read_to_end(&mut bytes)
                                .await
                                .context("Could not read latest.log.")?;
                            String::from_utf8_lossy(&bytes).into_owned()
                        } else {
                            String::new()
                        };
                        let content = prepare_mclogs_payload(&raw)?;
                        upload_to_mclogs(content).await
                    }));
                }
                if ui.add(Button::new("Clear")).clicked() {
                    buffer.clear();
                    self.last_crash = None;
                    self.uploaded_url = None;
                    self.uploaded_insights = None;
                    self.upload_error = None;
                }
                if let Some(log) = latest_log
                    && ui.add(Button::new("Open latest.log")).clicked()
                {
                    let opener = if cfg!(target_os = "windows") {
                        "notepad"
                    } else if cfg!(target_os = "macos") {
                        "open"
                    } else {
                        "xdg-open"
                    };
                    let _ = std::process::Command::new(opener).arg(log).spawn();
                }
                if uploading {
                    ui.spinner();
                }
            });

            if let Some(url) = self.uploaded_url.clone() {
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Uploaded (copied):")
                            .color(p.online)
                            .size(12.5),
                    );
                    ui.hyperlink_to(RichText::new(&url).size(12.5), &url);
                    if ui.small_button("Copy link").clicked() {
                        ui.ctx().copy_text(url);
                    }
                    if ui.small_button("Dismiss").clicked() {
                        self.uploaded_url = None;
                        self.uploaded_insights = None;
                    }
                });
                if let Some(insights) = &self.uploaded_insights
                    && (insights.software.is_some() || !insights.problems.is_empty())
                {
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(p.panel)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            if let Some(sw) = &insights.software {
                                ui.label(
                                    theme::semibold(format!("mclo.gs detected: {sw}"))
                                        .size(12.0)
                                        .color(p.accent_icon),
                                );
                            }
                            for (problem, solutions) in &insights.problems {
                                ui.label(
                                    RichText::new(format!("• {problem}"))
                                        .size(12.0)
                                        .color(p.warn),
                                );
                                for sol in solutions {
                                    ui.label(
                                        RichText::new(format!("  -> {sol}"))
                                            .size(11.5)
                                            .color(p.muted),
                                    );
                                }
                            }
                        });
                }
            } else if let Some(err) = &self.upload_error {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("mclo.gs upload failed: {err}"))
                        .color(p.error)
                        .size(12.0),
                );
            }

            ui.add_space(8.0);
            let needle = self.search.trim().to_ascii_lowercase();
            let filtered: Vec<&LogLine> = all_lines
                .iter()
                .filter(|line| {
                    let level_ok = match line.level {
                        LogLevel::Info => self.show_info,
                        LogLevel::Warn => self.show_warn,
                        LogLevel::Error => self.show_error,
                        LogLevel::Debug => self.show_debug,
                    };
                    level_ok
                        && (needle.is_empty() || line.text.to_ascii_lowercase().contains(&needle))
                })
                .collect();

            let row_height = 18.0;
            egui::Frame::new()
                .fill(p.sidebar)
                .stroke(egui::Stroke::new(1.0_f32, p.border))
                .corner_radius(10)
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let height = (ui.available_height() - 20.0).max(280.0);
                    if filtered.is_empty() {
                        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
                            ui.label(
                                RichText::new("No console output yet. Launch Minecraft to stream live logs (tokens automatically masked).")
                                    .color(p.muted),
                            );
                        });
                    } else {
                        ScrollArea::vertical()
                            .max_height(height)
                            .stick_to_bottom(self.auto_scroll)
                            .show_rows(ui, row_height, filtered.len(), |ui, row_range| {
                                for idx in row_range {
                                    let line = filtered[idx];
                                    let color = match line.level {
                                        LogLevel::Error => p.error,
                                        LogLevel::Warn => p.warn,
                                        LogLevel::Debug => p.muted,
                                        LogLevel::Info => p.text,
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&line.text)
                                                .monospace()
                                                .size(12.0)
                                                .color(color),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                }
                            });
                    }
                });
        });
        requested_fix
    }
}

pub fn parse_lan_port(line: &str) -> Option<u16> {
    let idx = line.find("Local game hosted on port ")?;
    let rest = &line[idx + "Local game hosted on port ".len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u16>().ok().filter(|port| *port != 0)
}

pub fn prepare_mclogs_payload(raw: &str) -> Result<String> {
    ensure!(
        !raw.trim().is_empty(),
        "No console output or log file to upload yet."
    );
    let masked: Vec<String> = raw.lines().map(mask_sensitive).collect();
    let start_line = masked.len().saturating_sub(MCLOGS_MAX_LINES);
    let mut kept_rev = Vec::new();
    let mut total_bytes = 0usize;
    for line in masked[start_line..].iter().rev() {
        let added = line.len() + usize::from(!kept_rev.is_empty());
        if total_bytes + added > MCLOGS_MAX_BYTES && !kept_rev.is_empty() {
            break;
        }
        if line.len() > MCLOGS_MAX_BYTES {
            let truncated: String = line.chars().take(16_384).collect();
            kept_rev.push(truncated);
            break;
        }
        total_bytes += added;
        kept_rev.push(line.clone());
    }
    kept_rev.reverse();
    let out = kept_rev.join("\n");
    ensure!(!out.trim().is_empty(), "Log content is empty.");
    Ok(out)
}

#[derive(Deserialize)]
struct MclogsResponse {
    success: bool,
    id: Option<String>,
    url: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize, Default)]
struct MclogsInsightsResponse {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    analysis: Option<MclogsAnalysis>,
}

#[derive(Deserialize, Default)]
struct MclogsAnalysis {
    #[serde(default)]
    problems: Vec<MclogsProblem>,
}

#[derive(Deserialize, Default)]
struct MclogsProblem {
    #[serde(default)]
    message: String,
    #[serde(default)]
    solutions: Vec<MclogsSolution>,
}

#[derive(Deserialize, Default)]
struct MclogsSolution {
    #[serde(default)]
    message: String,
}

fn parse_mclogs_insights(raw: MclogsInsightsResponse) -> MclogsInsights {
    let software = match (raw.name, raw.version) {
        (Some(name), Some(ver)) if !name.trim().is_empty() && !ver.trim().is_empty() => {
            Some(format!("{name} {ver}"))
        }
        (Some(name), _) if !name.trim().is_empty() => Some(name),
        _ => None,
    };
    let problems = raw
        .analysis
        .map(|a| {
            a.problems
                .into_iter()
                .filter(|p| !p.message.trim().is_empty())
                .take(5)
                .map(|p| {
                    let sols = p
                        .solutions
                        .into_iter()
                        .map(|s| s.message)
                        .filter(|s| !s.trim().is_empty())
                        .take(3)
                        .collect();
                    (p.message, sols)
                })
                .collect()
        })
        .unwrap_or_default();
    MclogsInsights { software, problems }
}

async fn upload_to_mclogs(content: String) -> Result<UploadResult> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .https_only(true)
        .user_agent(concat!("NebulaLauncher/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(25))
        .build()?;
    let resp = client
        .post(MCLOGS_UPLOAD_URL)
        .json(&serde_json::json!({ "content": content }))
        .send()
        .await?
        .error_for_status()?;
    let body: MclogsResponse = resp.json().await?;
    if !body.success {
        bail!(
            "{}",
            body.error
                .unwrap_or_else(|| "mclo.gs rejected the log upload.".to_owned())
        );
    }
    let url = body
        .url
        .context("mclo.gs response did not include a URL.")?;
    ensure!(
        url.starts_with("https://mclo.gs/"),
        "Unexpected mclo.gs URL returned."
    );
    let log_id = body
        .id
        .or_else(|| url.strip_prefix("https://mclo.gs/").map(str::to_owned))
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()));
    let insights = if let Some(id) = log_id {
        let insights_url = format!("https://api.mclo.gs/1/insights/{id}");
        match client
            .get(insights_url)
            .timeout(Duration::from_secs(6))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r
                .json::<MclogsInsightsResponse>()
                .await
                .ok()
                .map(parse_mclogs_insights),
            _ => None,
        }
    } else {
        None
    };
    Ok(UploadResult { url, insights })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_sensitive_tokens() {
        let line = "Args: --username Steve --accessToken super_secret_jwt_123 --userType msa";
        let masked = mask_sensitive(line);
        assert!(!masked.contains("super_secret_jwt_123"));
        assert!(masked.contains("--accessToken <redacted>"));
        let multi = mask_sensitive(
            r#"--accessToken tokA --accessToken tokB Bearer eyJ.foo {"access_token":"jtok","refresh_token":"rtok"}"#,
        );
        assert!(!multi.contains("tokA"));
        assert!(!multi.contains("tokB"));
        assert!(!multi.contains("eyJ.foo"));
        assert!(!multi.contains("jtok"));
        assert!(!multi.contains("rtok"));
    }

    #[test]
    fn analyzes_common_crashes() {
        let lines = vec![LogLine {
            text: "java.lang.OutOfMemoryError: Java heap space".to_owned(),
            level: LogLevel::Error,
        }];
        let diagnoses = analyze_crash(&lines);
        assert!(diagnoses.iter().any(
            |d| d.title.contains("Out of Memory") && d.fix == Some(CrashFixAction::BumpRam4Gb)
        ));
    }

    #[test]
    fn parses_mclogs_insights_defensively() {
        let json = serde_json::json!({
            "name": "Fabric",
            "version": "1.21.1",
            "analysis": {
                "problems": [{
                    "message": "Missing dependency fabric-api",
                    "solutions": [{"message": "Install Fabric API"}]
                }]
            }
        });
        let raw: MclogsInsightsResponse = serde_json::from_value(json).unwrap();
        let parsed = parse_mclogs_insights(raw);
        assert_eq!(parsed.software.as_deref(), Some("Fabric 1.21.1"));
        assert_eq!(parsed.problems.len(), 1);
        assert_eq!(parsed.problems[0].1, vec!["Install Fabric API"]);
    }

    #[test]
    fn detects_lan_port_from_game_logs() {
        let buf = LogBuffer::default();
        assert_eq!(buf.detected_lan_port(), None);
        buf.push_raw("[14:22:01] [Server thread/INFO]: Local game hosted on port 45123");
        assert_eq!(buf.detected_lan_port(), Some(45123));
        buf.push_raw("[14:25:00] [Server thread/INFO]: Stopping singleplayer server");
        assert_eq!(buf.detected_lan_port(), None);
    }

    #[test]
    fn prepares_redacted_and_tail_truncated_mclogs_payload() {
        assert!(prepare_mclogs_payload("   \n ").is_err());
        let mut lines = Vec::with_capacity(MCLOGS_MAX_LINES + 50);
        lines.push("earliest dropped line".to_owned());
        for i in 0..MCLOGS_MAX_LINES + 48 {
            lines.push(format!("line {i}"));
        }
        lines.push("final --accessToken secret_token_xyz crash".to_owned());
        let prepared = prepare_mclogs_payload(&lines.join("\n")).unwrap();
        assert!(!prepared.contains("earliest dropped line"));
        assert!(!prepared.contains("secret_token_xyz"));
        assert!(prepared.contains("--accessToken <redacted>"));
        assert!(prepared.ends_with("crash"));
    }
}
