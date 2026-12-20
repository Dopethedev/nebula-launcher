use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use eframe::egui::{self, Button, Context, Margin, RichText, TextEdit, Ui};
use tokio::{runtime::Runtime, sync::watch, task::JoinHandle};

use crate::{
    field,
    launcher::valid_username,
    offline::OfflineProfile,
    primary_button,
    setup::{self, Edition, ImportSource, Installed, Progress},
};

pub enum Event {
    Play,
    Started,
    Ready(String),
    Error(String),
}

struct Installation {
    task: JoinHandle<Result<Installed>>,
    progress: watch::Receiver<Progress>,
}

pub struct SetupPage {
    edition: Edition,
    import_open: bool,
    import_path: String,
    chooser: Option<JoinHandle<Option<PathBuf>>>,
    task: Option<Installation>,
    repair_needed: bool,
    /// Last install error, for a Retry button + clear message.
    last_error: Option<String>,
    /// Last action so Retry repeats it.
    retry_action: Option<RetryAction>,
}

#[derive(Clone)]
struct RetryAction {
    edition: Edition,
    source: Option<ImportSource>,
    game_dir: Option<PathBuf>,
}

impl SetupPage {
    pub fn new(profile: &OfflineProfile) -> Self {
        Self {
            edition: profile.managed_edition.unwrap_or_default(),
            import_open: false,
            import_path: String::new(),
            chooser: None,
            task: None,
            repair_needed: false,
            last_error: None,
            retry_action: None,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.task.is_some() || self.chooser.is_some()
    }

    pub fn needs_repair(&self, profile: &OfflineProfile) -> bool {
        profile.managed_edition.is_some() && (self.repair_needed || profile.needs_repair())
    }

    pub fn mark_for_repair(&mut self) {
        self.repair_needed = true;
    }

    pub fn progress(&self) -> Option<Progress> {
        self.task.as_ref().map(|install| *install.progress.borrow())
    }

    fn show_install_progress(&mut self, ui: &mut Ui) -> bool {
        let Some(progress) = self.progress() else {
            return false;
        };
        let p = crate::theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            ui.label(RichText::new(progress.label).color(p.muted));
            if ui.add(Button::new("Cancel")).clicked() {
                self.cancel();
            }
        });
        true
    }

    fn show_install_retry(&mut self, ui: &mut Ui, runtime: &Runtime) -> Option<Event> {
        if !self.has_retry() {
            return None;
        }
        let p = crate::theme::palette(ui.ctx());
        ui.add_space(crate::theme::SPACING);
        ui.label(RichText::new("Install failed").color(p.error));
        if let Some(error) = self.last_error() {
            ui.label(RichText::new(error).color(p.muted).size(13.0));
        }
        if ui.add(primary_button("Retry")).clicked() {
            return self.retry(runtime);
        }
        ui.add_space(crate::theme::SPACING);
        None
    }

    pub fn show_first_run_install(
        &mut self,
        ui: &mut Ui,
        profile: &OfflineProfile,
        runtime: &Runtime,
    ) -> Option<Event> {
        if self.show_install_progress(ui) {
            return None;
        }
        if let Some(event) = self.show_install_retry(ui, runtime) {
            return Some(event);
        }
        if self.needs_repair(profile) {
            return self.show_repair(ui, profile, runtime, self.chooser.is_none());
        }
        self.show_options(ui, profile, runtime, true)
    }

    pub fn show_quick_play(
        &mut self,
        ui: &mut Ui,
        profile: &mut OfflineProfile,
        runtime: &Runtime,
        enabled: bool,
        running: bool,
    ) -> Option<Event> {
        if self.show_install_progress(ui) {
            return None;
        }
        if let Some(event) = self.show_install_retry(ui, runtime) {
            return Some(event);
        }

        if !profile.is_configured() {
            ui.label(RichText::new("Offline username").strong());
            ui.add_enabled(
                enabled,
                TextEdit::singleline(&mut profile.username)
                    .hint_text("Enter your Minecraft name")
                    .desired_width(220.0)
                    .char_limit(16)
                    .margin(Margin::symmetric(10, 8)),
            );
            if !valid_username(profile.username.trim()) {
                let p = crate::theme::palette(ui.ctx());
                ui.label(
                    RichText::new("Use 3–16 letters, numbers, or underscores.").color(p.muted),
                );
            }
            return None;
        }

        let enabled = enabled && self.chooser.is_none();
        if self.needs_repair(profile) {
            return self.show_repair(ui, profile, runtime, enabled);
        }
        let label = if running {
            "Minecraft is running"
        } else {
            "Play Minecraft \u{25B6}"
        };
        let button = primary_button(label)
            .min_size(egui::vec2(180.0, 46.0))
            .corner_radius(10);
        let response = ui.add_enabled(enabled, button);
        // soft hover glow
        if response.hovered() && enabled {
            let p = crate::theme::palette(ui.ctx());
            ui.painter().rect_stroke(
                response.rect.expand(1.5),
                egui::CornerRadius::same(10),
                egui::Stroke::new(2.0_f32, p.accent_icon.gamma_multiply(0.5)),
                egui::StrokeKind::Outside,
            );
        }
        if response.clicked() {
            return Some(Event::Play);
        }
        None
    }

    fn show_repair(
        &mut self,
        ui: &mut Ui,
        profile: &OfflineProfile,
        runtime: &Runtime,
        enabled: bool,
    ) -> Option<Event> {
        if ui
            .add_enabled(enabled, primary_button("Repair installation"))
            .clicked()
        {
            return self.start(runtime, profile.managed_edition.unwrap_or_default(), None);
        }
        None
    }

    pub fn show_options(
        &mut self,
        ui: &mut Ui,
        profile: &OfflineProfile,
        runtime: &Runtime,
        enabled: bool,
    ) -> Option<Event> {
        if self.progress().is_some() {
            return None;
        }
        let enabled = enabled && valid_username(profile.username.trim()) && self.chooser.is_none();
        let repair = self.needs_repair(profile);
        let mut event = None;
        if profile.is_configured() {
            egui::CollapsingHeader::new("Installation options").show(ui, |ui| {
                event = self.install_options(ui, profile, runtime, enabled, repair);
            });
        } else {
            ui.label(RichText::new("Set up Minecraft").size(18.0).strong());
            event = self.install_options(ui, profile, runtime, enabled, repair);
        }
        event
    }

    fn install_options(
        &mut self,
        ui: &mut Ui,
        profile: &OfflineProfile,
        runtime: &Runtime,
        enabled: bool,
        needs_repair: bool,
    ) -> Option<Event> {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.edition, Edition::Vanilla, Edition::Vanilla.name());
            ui.selectable_value(&mut self.edition, Edition::Fabric, Edition::Fabric.name());
        });
        let p = crate::theme::palette(ui.ctx());
        ui.label(
            RichText::new(match self.edition {
                Edition::Vanilla => "Play solo or join a friend's vanilla world.",
                Edition::Fabric => "Includes Nebula Companion for hosting private worlds.",
            })
            .color(p.muted),
        );

        let mut event = None;
        ui.horizontal_wrapped(|ui| {
            let (label, show) = match profile.managed_edition {
                Some(edition) if edition == self.edition => ("Repair installation", !needs_repair),
                Some(_) if self.edition == Edition::Fabric => ("Install Fabric for hosting", true),
                Some(_) => ("Switch to Vanilla", true),
                None => ("Install Minecraft 1.21.1", true),
            };
            let custom_game_dir = (!profile.is_configured()
                && !profile.game_directory.trim().is_empty())
            .then(|| PathBuf::from(profile.game_directory.trim()));
            if show && ui.add_enabled(enabled, primary_button(label)).clicked() {
                event =
                    self.start_with_game_dir(runtime, self.edition, None, custom_game_dir.clone());
            }
            if ui
                .add_enabled(enabled, Button::new("Import existing Minecraft"))
                .clicked()
            {
                self.import_open = !self.import_open;
                if self.import_open && self.import_path.is_empty() {
                    self.import_path = suggested_install(profile).unwrap_or_default();
                }
            }
        });
        if self.import_open {
            field(
                ui,
                "Minecraft game folder",
                &mut self.import_path,
                "Select or paste a game folder",
            );
            ui.horizontal_wrapped(|ui| {
                let choosing = self.chooser.is_some();
                if ui
                    .add_enabled(!choosing, Button::new("Browse folders"))
                    .clicked()
                {
                    let mut dialog =
                        rfd::AsyncFileDialog::new().set_title("Choose your Minecraft game folder");
                    let current = Path::new(self.import_path.trim());
                    if current.is_dir() {
                        dialog = dialog.set_directory(current);
                    }
                    self.chooser = Some(runtime.spawn(async move {
                        dialog
                            .pick_folder()
                            .await
                            .map(|selected| selected.path().to_owned())
                    }));
                }
                if ui
                    .add_enabled(
                        enabled && !self.import_path.trim().is_empty(),
                        primary_button("Import and verify"),
                    )
                    .clicked()
                {
                    event = match ImportSource::open(Path::new(self.import_path.trim())) {
                        Ok(source) => self.start(runtime, self.edition, Some(source)),
                        Err(error) => Some(Event::Error(format!("{error:#}"))),
                    };
                }
            });
        }
        event
    }

    pub fn start_fabric(&mut self, runtime: &Runtime) -> Option<Event> {
        self.edition = Edition::Fabric;
        self.start(runtime, self.edition, None)
    }

    fn start(
        &mut self,
        runtime: &Runtime,
        edition: Edition,
        source: Option<ImportSource>,
    ) -> Option<Event> {
        self.start_with_game_dir(runtime, edition, source, None)
    }

    fn start_with_game_dir(
        &mut self,
        runtime: &Runtime,
        edition: Edition,
        source: Option<ImportSource>,
        custom_game_dir: Option<PathBuf>,
    ) -> Option<Event> {
        let minecraft = crate::paths::minecraft_dir();
        let (report, progress) = watch::channel(Progress::phase("Preparing installation"));
        self.retry_action = Some(RetryAction {
            edition,
            source: source.clone(),
            game_dir: custom_game_dir.clone(),
        });
        self.task = Some(Installation {
            task: runtime.spawn(setup::install_with_game_dir(
                minecraft,
                custom_game_dir,
                edition,
                source,
                report,
            )),
            progress,
        });
        self.last_error = None;
        Some(Event::Started)
    }

    /// Cancel an in-flight download/installation; nothing partial is kept.
    pub fn cancel(&mut self) {
        if let Some(install) = self.task.take() {
            install.task.abort();
            self.last_error = Some("Installation cancelled. You can Retry.".to_owned());
        }
    }

    /// Re-run the last installation; clears the prior error.
    pub fn retry(&mut self, runtime: &Runtime) -> Option<Event> {
        let action = self.retry_action.clone()?;
        self.start_with_game_dir(runtime, action.edition, action.source, action.game_dir)
    }

    pub fn has_retry(&self) -> bool {
        self.last_error.is_some() && self.task.is_none() && self.retry_action.is_some()
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn poll(
        &mut self,
        ctx: &Context,
        runtime: &Runtime,
        profile: &mut OfflineProfile,
    ) -> Option<Event> {
        if let Some(chooser) = &self.chooser {
            if chooser.is_finished() {
                ctx.request_repaint();
                if let Ok(Some(path)) =
                    runtime.block_on(self.chooser.take().expect("active folder picker"))
                {
                    self.import_path = path.display().to_string();
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
        }

        let install = self.task.as_ref()?;
        if !install.task.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(125));
            return None;
        }

        let install = self.task.take().expect("active installation");
        let result = runtime
            .block_on(install.task)
            .context("Nebula's installer stopped.")
            .and_then(|result| result)
            .and_then(|installed| installed.activate(profile));

        // The installer finished while this frame was rendering; ask egui to
        // draw again so the updated state (for example, Play) appears without
        // waiting for input.
        ctx.request_repaint();
        match result {
            Ok(()) => {
                self.import_open = false;
                self.repair_needed = false;
                self.last_error = None;
                Some(Event::Ready(
                    "Minecraft 1.21.1 is ready to play.".to_owned(),
                ))
            }
            Err(error) => {
                let message = format!("{error:#}");
                self.last_error = Some(message.clone());
                Some(Event::Error(message))
            }
        }
    }
}

fn suggested_install(profile: &OfflineProfile) -> Option<String> {
    if profile.managed_edition.is_none() {
        for candidate in [&profile.game_directory, &profile.install_directory] {
            if Path::new(candidate).is_dir() {
                return Some(candidate.to_owned());
            }
        }
    }
    // Minecraft's own standard location; resolve home/data dirs via `dirs`,
    // never a hard-coded `$HOME`/`%APPDATA%` string.
    let default = if cfg!(target_os = "windows") {
        dirs::data_dir()?.join(".minecraft")
    } else if cfg!(target_os = "macos") {
        dirs::home_dir()?.join("Library/Application Support/minecraft")
    } else {
        dirs::home_dir()?.join(".minecraft")
    };

    default.is_dir().then(|| default.display().to_string())
}
