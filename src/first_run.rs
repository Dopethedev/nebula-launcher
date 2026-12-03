//! Short first-run welcome wizard (Phase 3).
//!
//! Choose a username, pick RAM, pick a game directory, install the game, see
//! "You're ready to play". **Offline profile is the default**; Microsoft sign-in
//! is not in first-run (and is hidden unless `microsoft_login` is enabled).
//! Your real Minecraft saves are never touched. Language-ready via `i18n::tr`.

use eframe::egui::{self, Button, RichText, Ui};
use tokio::runtime::Runtime;

use crate::{
    ERROR, MUTED, PRIMARY,
    i18n::tr,
    launcher::{LaunchMode, valid_username},
    setup_page::{Event, SetupPage},
};

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Step {
    #[default]
    Username,
    Ram,
    GameDir,
    Install,
    Ready,
}

pub struct FirstRun {
    step: Step,
}

impl FirstRun {
    pub fn new() -> Self {
        Self {
            step: Step::Username,
        }
    }

    /// Returns `Some(Event)` from `SetupPage` (`Started`/`Ready`/`Error`).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        profile: &mut crate::launcher::Profile,
        setup: &mut SetupPage,
        runtime: &Runtime,
    ) -> Option<Event> {
        let lang = crate::i18n::language(&profile.language).to_owned();
        let mut event = None;

        egui::Frame::new()
            .fill(crate::theme::PANEL_BASE)
            .stroke(egui::Stroke::new(1.0_f32, crate::theme::GLASS_BORDER))
            .corner_radius(16)
            .inner_margin(24.0)
            .show(ui, |ui| {
                ui.set_width(560.0);
                ui.label(
                    RichText::new(tr(&lang, "first_run.title"))
                        .size(24.0)
                        .strong(),
                );
                ui.label(RichText::new(tr(&lang, "first_run.subtitle")).color(MUTED));
                ui.add_space(16.0);
                profile.mode = LaunchMode::Offline; // offline default

                match self.step {
                    Step::Username => {
                        ui.label(RichText::new(tr(&lang, "first_run.username")).strong());
                        ui.add(
                            egui::TextEdit::singleline(&mut profile.offline.username)
                                .hint_text(tr(&lang, "first_run.username_hint"))
                                .desired_width(280.0)
                                .char_limit(16),
                        );
                        if !profile.offline.username.trim().is_empty()
                            && !valid_username(profile.offline.username.trim())
                        {
                            ui.label(
                                RichText::new(tr(&lang, "first_run.username_hint")).color(MUTED),
                            );
                        }
                        ui.add_space(12.0);
                        if ui
                            .add_enabled(
                                valid_username(profile.offline.username.trim()),
                                primary(tr(&lang, "first_run.next")),
                            )
                            .clicked()
                        {
                            self.step = Step::Ram;
                        }
                    }
                    Step::Ram => {
                        ui.label(RichText::new(tr(&lang, "first_run.ram")).strong());
                        ui.label(RichText::new(tr(&lang, "first_run.ram_hint")).color(MUTED));
                        let mut ram = profile.offline.ram_mb;
                        ui.add(
                            egui::Slider::new(&mut ram, 512..=16384)
                                .step_by(512.0)
                                .suffix(" MiB"),
                        );
                        profile.offline.ram_mb = ram;
                        nav(ui, &lang, &mut self.step, Step::Username, Step::GameDir);
                    }
                    Step::GameDir => {
                        ui.label(RichText::new(tr(&lang, "first_run.gamedir")).strong());
                        ui.label(RichText::new(tr(&lang, "first_run.gamedir_hint")).color(MUTED));
                        let default = crate::paths::minecraft_dir().display().to_string();
                        let mut dir = if profile.offline.game_directory.is_empty() {
                            default.clone()
                        } else {
                            profile.offline.game_directory.clone()
                        };
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut dir).desired_width(380.0));
                            if ui.add(Button::new("Choose…")).clicked()
                                && let Some(picked) = rfd::FileDialog::new().pick_folder()
                            {
                                dir = picked.display().to_string();
                            }
                        });
                        profile.offline.game_directory = dir;
                        // install directory = Nebula managed install; game dir chosen
                        nav(ui, &lang, &mut self.step, Step::Ram, Step::Install);
                    }
                    Step::Install => {
                        if setup.progress().is_some() {
                            ui.label(RichText::new("Installing Minecraft 1.21.1…").color(MUTED));
                        }
                        // reuse SetupPage Play/Repair + install controls
                        if let Some(ev) =
                            setup.show_quick_play(ui, &mut profile.offline, runtime, true, false)
                        {
                            event = Some(ev);
                        }
                        ui.add_space(12.0);
                        if !setup.is_busy()
                            && profile.offline.is_configured()
                            && !setup.needs_repair(&profile.offline)
                            && setup.last_error().is_none()
                        {
                            self.step = Step::Ready;
                        }
                        ui.horizontal(|ui| {
                            if ui.add(Button::new(tr(&lang, "first_run.back"))).clicked() {
                                self.step = Step::GameDir;
                            }
                        });
                    }
                    Step::Ready => {
                        ui.label(
                            RichText::new(tr(&lang, "first_run.ready"))
                                .size(20.0)
                                .strong()
                                .color(PRIMARY),
                        );
                        ui.add_space(12.0);
                        if ui.add(primary(tr(&lang, "first_run.start"))).clicked() {
                            profile.first_run_complete = true;
                        }
                    }
                }

                if let Some(error) = setup.last_error() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(error).color(ERROR).size(13.0));
                }
            });

        event
    }
}

fn primary(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).strong().color(egui::Color32::WHITE))
        .fill(PRIMARY)
        .corner_radius(8)
}

fn nav(ui: &mut Ui, lang: &str, step: &mut Step, back: Step, next: Step) {
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(Button::new(tr(lang, "first_run.back"))).clicked() {
            *step = back;
        }
        if ui.add(primary(tr(lang, "first_run.next"))).clicked() {
            *step = next;
        }
    });
}
