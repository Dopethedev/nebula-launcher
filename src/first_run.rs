//! Short first-run welcome wizard (Phase 3).
//!
//! **5 ordered steps**: choose offline username → pick RAM (GB) → pick a game
//! directory → install Minecraft 1.21.1 → ready.
//!
//! **Offline profile is the default**; Microsoft sign-in is not in first-run
//! (hidden unless `microsoft_login` is enabled). Real Minecraft saves are never
//! touched. Language-ready via `i18n::tr`.
//!
//! ## Button invariant (regression-tested)
//! Every step renders its content **and** its buttons:
//! - **Back** on every step except step 1,
//! - **Next** (enabled only when the step is valid, with a short hint when it
//!   isn't) on every non-final step,
//! - **Finish** on the last step.
//!
//! No step can exist without a forward path.

use eframe::egui::{self, Button, RichText, TextureHandle, Ui};
use tokio::runtime::Runtime;

use crate::{
    PRIMARY, background,
    i18n::tr,
    launcher::{LaunchMode, Profile, valid_username},
    setup_page::{Event, SetupPage},
    theme,
};

/// The 5 ordered first-run steps.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Step {
    #[default]
    Username,
    Ram,
    GameDir,
    Install,
    Ready,
}

impl Step {
    /// All steps in order. (Used by tests + "no step without forward path".)
    pub const ALL: [Step; 5] = [
        Step::Username,
        Step::Ram,
        Step::GameDir,
        Step::Install,
        Step::Ready,
    ];

    /// Total number of steps.
    pub const COUNT: usize = Self::ALL.len();

    /// 1-based index for display.
    pub fn index(self) -> usize {
        match self {
            Step::Username => 1,
            Step::Ram => 2,
            Step::GameDir => 3,
            Step::Install => 4,
            Step::Ready => 5,
        }
    }

    /// Previous step, or `None` on step 1.
    pub fn prev(self) -> Option<Step> {
        match self {
            Step::Username => None,
            Step::Ram => Some(Step::Username),
            Step::GameDir => Some(Step::Ram),
            Step::Install => Some(Step::GameDir),
            Step::Ready => Some(Step::Install),
        }
    }

    /// Next step, or `None` on the last step.
    pub fn next(self) -> Option<Step> {
        match self {
            Step::Username => Some(Step::Ram),
            Step::Ram => Some(Step::GameDir),
            Step::GameDir => Some(Step::Install),
            Step::Install => Some(Step::Ready),
            Step::Ready => None,
        }
    }

    /// Step 1 has no Back.
    pub fn is_first(self) -> bool {
        matches!(self, Step::Username)
    }

    /// Last step (Ready) has Finish, not Next.
    pub fn is_last(self) -> bool {
        matches!(self, Step::Ready)
    }
}

pub struct FirstRun {
    step: Step,
    folder_picker: Option<tokio::task::JoinHandle<Option<std::path::PathBuf>>>,
    gamedir_initialized: bool,
}

impl FirstRun {
    pub fn new() -> Self {
        Self {
            step: Step::Username,
            folder_picker: None,
            gamedir_initialized: false,
        }
    }

    /// Current step (test only).
    #[cfg(test)]
    pub fn step(&self) -> Step {
        self.step
    }

    /// Returns `Some(Event)` from `SetupPage` (`Started`/`Ready`/`Error`).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        profile: &mut Profile,
        setup: &mut SetupPage,
        runtime: &Runtime,
        artwork: Option<&TextureHandle>,
    ) -> Option<Event> {
        let lang = crate::i18n::language(&profile.language).to_owned();
        let p = theme::palette(ui.ctx());
        let mut event = None;
        show_welcome(ui, &lang, artwork);
        ui.add_space(12.0);
        theme::glass_for(ui.ctx())
            .inner_margin(24.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                show_progress(ui, self.step);
                ui.add_space(17.0);
                profile.mode = LaunchMode::Offline; // offline default

                match self.step {
                    Step::Username => {
                        step_heading(ui, tr(&lang, "first_run.username"));
                        ui.add(
                            egui::TextEdit::singleline(&mut profile.offline.username)
                                .desired_width(280.0)
                                .char_limit(16),
                        );
                        // Short hint shown when Next can't be enabled.
                        if !can_advance_step(self.step, profile, setup) {
                            ui.label(
                                RichText::new(tr(&lang, "first_run.username_hint"))
                                    .color(p.muted)
                                    .size(12.0),
                            );
                        }
                    }
                    Step::Ram => {
                        step_heading(ui, tr(&lang, "first_run.ram"));
                        ui.label(RichText::new(tr(&lang, "first_run.ram_hint")).color(p.muted));
                        render_ram_slider(ui, &mut profile.offline.ram_mb);
                    }
                    Step::GameDir => {
                        step_heading(ui, tr(&lang, "first_run.gamedir"));
                        ui.label(RichText::new(tr(&lang, "first_run.gamedir_hint")).color(p.muted));
                        if !self.gamedir_initialized {
                            self.gamedir_initialized = true;
                            if profile.offline.game_directory.trim().is_empty() {
                                profile.offline.game_directory =
                                    crate::paths::minecraft_dir().display().to_string();
                            }
                        }
                        if let Some(picker) = &self.folder_picker {
                            if picker.is_finished() {
                                if let Ok(Some(picked)) = runtime
                                    .block_on(self.folder_picker.take().expect("active picker"))
                                {
                                    profile.offline.game_directory = picked.display().to_string();
                                }
                            } else {
                                ui.ctx()
                                    .request_repaint_after(std::time::Duration::from_millis(120));
                            }
                        }
                        ui.horizontal(|ui| {
                            let field_width = (ui.available_width() - 96.0).clamp(80.0, 380.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut profile.offline.game_directory)
                                    .desired_width(field_width),
                            );
                            let picking = self.folder_picker.is_some();
                            if ui.add_enabled(!picking, Button::new("Choose…")).clicked() {
                                let current = profile.offline.game_directory.trim().to_owned();
                                self.folder_picker = Some(runtime.spawn(async move {
                                    let mut dialog = rfd::AsyncFileDialog::new()
                                        .set_title("Choose your Minecraft game folder");
                                    let p = std::path::Path::new(&current);
                                    if p.is_dir() {
                                        dialog = dialog.set_directory(p);
                                    }
                                    dialog.pick_folder().await.map(|f| f.path().to_owned())
                                }));
                            }
                        });
                        // install directory = Nebula managed install; game dir chosen
                        if !can_advance_step(self.step, profile, setup) {
                            ui.label(
                                RichText::new("Pick a game directory.")
                                    .color(p.muted)
                                    .size(12.0),
                            );
                        }
                    }
                    Step::Install => {
                        if can_advance_step(self.step, profile, setup) {
                            ui.label("Minecraft 1.21.1 is ready to play.");
                        } else {
                            event = setup.show_first_run_install(ui, &profile.offline, runtime);
                            ui.label(
                                RichText::new("Finish installing Minecraft 1.21.1 to continue.")
                                    .color(p.muted)
                                    .size(12.0),
                            );
                        }
                    }
                    Step::Ready => {
                        ui.label(
                            RichText::new(tr(&lang, "first_run.ready"))
                                .size(20.0)
                                .strong()
                                .color(p.accent_icon),
                        );
                    }
                }

                ui.add_space(12.0);
                // ---- Navigation buttons: Back / Next / Finish ----
                ui.horizontal(|ui| {
                    if !self.step.is_first()
                        && let Some(prev) = self.step.prev()
                        && ui
                            .add(
                                Button::new(tr(&lang, "first_run.back"))
                                    .min_size(egui::vec2(72.0, 35.0)),
                            )
                            .clicked()
                    {
                        self.step = prev;
                    }
                    if self.step.is_last() {
                        if ui.add(primary(tr(&lang, "first_run.finish"))).clicked() {
                            profile.first_run_complete = true;
                        }
                    } else if let Some(next_step) = self.step.next() {
                        let enabled = can_advance_step(self.step, profile, setup);
                        let response =
                            ui.add_enabled(enabled, primary(tr(&lang, "first_run.next")));
                        if enabled && response.clicked() {
                            self.step = next_step;
                        }
                    }
                });

                if self.step != Step::Install
                    && let Some(error) = setup.last_error()
                {
                    ui.add_space(8.0);
                    ui.label(RichText::new(error).color(p.error).size(13.0));
                }
            });

        event
    }
}

fn show_welcome(ui: &mut Ui, lang: &str, artwork: Option<&TextureHandle>) {
    let p = theme::palette(ui.ctx());
    let compact = ui.ctx().content_rect().height() < 530.0;
    let height = if compact { 86.0 } else { 152.0 };
    let margin = if compact { 16.0 } else { 24.0 };
    let mut backdrop = None;
    let banner = theme::glass_for(ui.ctx())
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(height);
            backdrop = Some(ui.painter().add(egui::Shape::Noop));
            let text_width = (ui.available_width() * 0.62)
                .max(286.0)
                .min(ui.available_width());
            ui.allocate_ui(egui::vec2(text_width, 0.0), |ui| {
                ui.set_width(text_width);
                if !compact {
                    ui.add_space(14.0);
                    let (mark, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(30.0), egui::Sense::hover());
                    theme::mark(ui.painter(), mark);
                    ui.add_space(12.0);
                }
                ui.label(
                    RichText::new(tr(lang, "first_run.title"))
                        .size(if compact { 27.0 } else { 33.0 })
                        .strong()
                        .color(p.text),
                );
                ui.label(RichText::new(tr(lang, "first_run.subtitle")).color(p.muted));
            });
        });
    if let Some(index) = backdrop {
        background::paint(ui, index, banner.response.rect, artwork, false);
    }
}

fn show_progress(ui: &mut Ui, step: Step) {
    let p = theme::palette(ui.ctx());
    ui.label(
        RichText::new(format!("Step {} of {}", step.index(), Step::COUNT))
            .color(p.muted)
            .size(13.0),
    );
    ui.add_space(3.0);
    let (track, _) = ui.allocate_exact_size(egui::vec2(152.0, 4.0), egui::Sense::hover());
    let gap = 4.0;
    let segment = (track.width() - gap * (Step::COUNT - 1) as f32) / Step::COUNT as f32;
    for index in 0..Step::COUNT {
        let start = track.min + egui::vec2((segment + gap) * index as f32, 0.0);
        let rect = egui::Rect::from_min_size(start, egui::vec2(segment, track.height()));
        ui.painter().rect_filled(
            rect,
            2,
            if index < step.index() {
                p.accent_icon
            } else {
                p.elevated
            },
        );
    }
}

fn step_heading(ui: &mut Ui, label: &str) {
    ui.label(RichText::new(label).strong().size(21.0));
    ui.add_space(4.0);
}

/// Pure validity check for a step (drives **Next** enabled state + hints).
pub fn can_advance_step(step: Step, profile: &Profile, setup: &SetupPage) -> bool {
    match step {
        Step::Username => valid_username(profile.offline.username.trim()),
        Step::Ram => {
            let mb = profile.offline.ram_mb;
            mb >= crate::offline::RAM_MIN_MB && mb <= crate::offline::ram_max_mb()
        }
        Step::GameDir => !profile.offline.game_directory.trim().is_empty(),
        Step::Install => {
            !setup.is_busy()
                && profile.offline.is_configured()
                && !setup.needs_repair(&profile.offline)
                && setup.last_error().is_none()
        }
        Step::Ready => true,
    }
}

fn ram_slider_core(ui: &mut Ui, ram_mb: &mut u32, slider_width: Option<f32>) {
    let min_gb = crate::offline::RAM_MIN_MB as f64 / 1024.0;
    let max_gb = crate::offline::ram_max_gb().max(min_gb);
    *ram_mb = crate::offline::clamp_ram_mb(*ram_mb);
    let mut gb = *ram_mb as f64 / 1024.0;
    if let Some(w) = slider_width {
        ui.spacing_mut().slider_width = w;
    }
    ui.add(
        egui::Slider::new(&mut gb, min_gb..=max_gb)
            .step_by(0.5)
            .max_decimals(1)
            .suffix(" GB"),
    );
    let mb = (gb * 1024.0).round() as u32;
    *ram_mb = crate::offline::clamp_ram_mb(mb);
}

/// Compact horizontal RAM slider row (used on setup cards).
pub fn render_ram_slider_compact(ui: &mut Ui, ram_mb: &mut u32) {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.label(RichText::new("RAM").color(p.muted).size(12.0));
        let width = (ui.available_width() - 118.0).clamp(56.0, 140.0);
        ram_slider_core(ui, ram_mb, Some(width));
    });
}

/// RAM slider in **GB** (0.5 steps, min 2 GB, max ~75% system RAM); stored in MB.
pub fn render_ram_slider(ui: &mut Ui, ram_mb: &mut u32) {
    let p = theme::palette(ui.ctx());
    ram_slider_core(ui, ram_mb, None);
    // display: "4 GB of 16 GB" + recommendation
    ui.label(
        RichText::new(crate::offline::format_ram_amount(*ram_mb))
            .color(p.muted)
            .size(12.0),
    );
    ui.label(
        RichText::new(crate::offline::ram_recommended_hint())
            .color(p.muted)
            .size(12.0),
    );
}

fn primary(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).strong().color(egui::Color32::WHITE))
        .fill(PRIMARY)
        .corner_radius(8)
        .min_size(egui::vec2(88.0, 35.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    struct UiState {
        profile: Profile,
        setup: SetupPage,
        first: FirstRun,
        rt: tokio::runtime::Runtime,
    }

    fn harness() -> Harness<'static, UiState> {
        let profile = Profile::default();
        let setup = SetupPage::new(&profile.offline);
        let state = UiState {
            profile,
            setup,
            first: FirstRun::new(),
            rt: tokio::runtime::Runtime::new().expect("tokio runtime"),
        };
        let mut fonts_ready = false;
        let mut harness = Harness::new_ui_state(
            move |ui: &mut egui::Ui, s: &mut UiState| {
                if !fonts_ready {
                    crate::theme::install_fonts(ui.ctx());
                    fonts_ready = true;
                    ui.ctx().request_repaint();
                    return;
                }
                s.first.show(ui, &mut s.profile, &mut s.setup, &s.rt, None);
            },
            state,
        );
        harness.run();
        harness
    }

    /// `query_by_label` returns `Some` if a widget with this exact label exists.
    fn has(harness: &Harness<'static, UiState>, label: &str) -> bool {
        harness.query_by_label(label).is_some()
    }

    fn click(harness: &mut Harness<'static, UiState>, label: &str) {
        harness.get_by_label(label).click();
        harness.run();
    }

    /// Assert every step in `Step::ALL` has a forward path: Next (non-last) or
    /// Finish (last). No first-run step can exist without a forward path.
    #[test]
    fn no_first_run_step_without_forward_path() {
        assert_eq!(Step::COUNT, 5);
        assert_eq!(
            Step::ALL,
            [
                Step::Username,
                Step::Ram,
                Step::GameDir,
                Step::Install,
                Step::Ready,
            ]
        );
        for step in Step::ALL {
            let forward = step.is_last() || step.next().is_some();
            assert!(forward, "step {step:?} has no forward path");
            // Back except on step 1
            if step.is_first() {
                assert!(step.prev().is_none());
            } else {
                assert!(step.prev().is_some(), "step {step:?} missing Back");
            }
        }
        // ordering + numbering
        for (i, step) in Step::ALL.iter().enumerate() {
            assert_eq!(step.index(), i + 1);
        }
    }

    /// Walk the whole wizard as a user would. Each step renders its content +
    /// correct buttons (Back except step 1, Next when valid, Finish last).
    /// Clicking Next (enabling validity) reaches the final screen.
    #[test]
    fn first_run_flow_clicking_next_reaches_final_screen() {
        let mut h = harness();
        h.run();

        // ---- Step 1: Username. No Back. Next disabled until valid. ----
        assert!(h.state().first.step() == Step::Username);
        assert!(has(&h, "Next"), "step1 should have Next");
        assert!(!has(&h, "Back"), "step1 must NOT have Back");
        assert!(!has(&h, "Finish"), "step1 must NOT have Finish");
        // Next disabled with empty username
        let next = h.get_by_label("Next");
        assert!(
            next.accesskit_node().is_disabled(),
            "Next disabled when username invalid"
        );

        // type a username
        h.get_by_role(egui::accesskit::Role::TextInput).click();
        h.get_by_role(egui::accesskit::Role::TextInput)
            .type_text("PlayerOne");
        h.run();

        // step1 content
        assert!(has(&h, "Choose an offline username"));
        click(&mut h, "Next");

        // ---- Step 2: RAM. Back + Next. ----
        assert!(h.state().first.step() == Step::Ram);
        assert!(has(&h, "Back"));
        assert!(has(&h, "Next"));
        assert!(!has(&h, "Finish"));
        // RAM shown in GB, not MiB
        assert!(!has(&h, "MiB"));
        // value 4096 MB stored -> shows "4 GB"; default likely 4-ish
        let _ = h.state().profile.offline.ram_mb;
        click(&mut h, "Next");

        // ---- Step 3: Game folder. Back + Next. ----
        assert!(h.state().first.step() == Step::GameDir);
        assert!(has(&h, "Back"));
        assert!(has(&h, "Next"));
        assert!(has(&h, "Choose…"));
        click(&mut h, "Next");

        // ---- Step 4: Install. Back + Next (gated on valid install). ----
        assert!(h.state().first.step() == Step::Install);
        assert!(has(&h, "Back"));
        assert!(h.get_by_label("Next").accesskit_node().is_disabled());
        assert!(
            !h.get_by_label("Install Minecraft 1.21.1")
                .accesskit_node()
                .is_disabled()
        );
        assert!(!has(&h, "Offline username"));

        // Represent a completed installation without downloading game files.
        let install = tempfile::tempdir().unwrap();
        let game_files = install.path().join("game-files");
        let game_directory = install.path().join("instance");
        let java = install.path().join("java");
        let version_dir = game_files.join("versions/1.21.1");
        std::fs::create_dir_all(&version_dir).unwrap();
        std::fs::create_dir(&game_directory).unwrap();
        std::fs::write(version_dir.join("1.21.1.jar"), []).unwrap();
        std::fs::write(&java, []).unwrap();
        {
            let s = h.state_mut();
            crate::setup::Installed {
                game_files,
                game_directory,
                java,
                edition: crate::setup::Edition::Vanilla,
            }
            .activate(&mut s.profile.offline)
            .unwrap();
        }
        h.run();
        assert!(has(&h, "Next"), "Install step must have Next");
        assert!(!has(&h, "Install Minecraft 1.21.1"));
        // Next must be enabled now that the install is valid
        assert!(!h.get_by_label("Next").accesskit_node().is_disabled());
        click(&mut h, "Next");

        // ---- Step 5: Ready. Back + Finish. No Next. ----
        assert!(
            h.state().first.step() == Step::Ready,
            "clicking Next reaches final screen"
        );
        assert!(has(&h, "Back"));
        assert!(has(&h, "Finish"), "last step must have Finish");
        assert!(!has(&h, "Next"), "last step must NOT have Next");
        assert!(has(&h, "You're ready to play"));
        click(&mut h, "Finish");
        assert!(
            h.state().profile.first_run_complete,
            "Finish completes first-run"
        );
    }

    /// RAM slider: stored MB, shown in GB. 4096 MB -> "4 GB". 0.5 GB steps,
    /// min 2 GB, max ~75% system RAM. Recommended 4 GB.
    #[test]
    fn ram_display_4096_mb_shows_4_gb() {
        assert_eq!(crate::offline::format_ram_gb(4096), "4 GB");
        assert_eq!(crate::offline::format_ram_gb(2048), "2 GB");
        assert_eq!(crate::offline::format_ram_gb(3072), "3 GB");
        assert_eq!(crate::offline::format_ram_gb(8192), "8 GB");
        // 0.5 GB
        assert_eq!(crate::offline::format_ram_gb(2560), "2.5 GB");
        // stored MB internally
        assert_eq!(crate::offline::RAM_STEP_MB, 512);
        assert_eq!(crate::offline::RAM_MIN_MB, 2048);
        assert!((crate::offline::RAM_MAX_FRACTION - 0.75).abs() < 1e-9);
        // max ~75% system RAM
        let max = crate::offline::ram_max_mb();
        assert!(max >= crate::offline::RAM_MIN_MB);
        // recommended
        assert_eq!(crate::offline::ram_recommended_hint(), "Recommended: 4 GB");
        // "4 GB of 16 GB" style
        let amount = crate::offline::format_ram_amount(4096);
        assert!(amount.starts_with("4 GB of "), "got {amount}");
    }

    /// `can_advance_step`: username invalid -> Next disabled; valid -> enabled.
    #[test]
    fn can_advance_username() {
        let mut profile = Profile::default();
        let setup = SetupPage::new(&profile.offline);
        profile.offline.username = String::new();
        assert!(!can_advance_step(Step::Username, &profile, &setup));
        profile.offline.username = "ab".to_owned(); // too short
        assert!(!can_advance_step(Step::Username, &profile, &setup));
        profile.offline.username = "PlayerOne".to_owned();
        assert!(can_advance_step(Step::Username, &profile, &setup));
    }
}
