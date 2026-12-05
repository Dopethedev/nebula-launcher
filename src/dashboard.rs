use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{
    self, Align, Button, Color32, Context, Layout, Margin, RichText, Stroke, TextEdit,
    TextureHandle, Ui, Vec2, epaint::RectShape, vec2,
};

use crate::{
    ACCENT, BORDER, ERROR, MUTED, Nebula, PANEL, Page, TEXT, background, friends,
    launcher::LaunchMode, primary_button, setup, theme, truncate_id, world_page::QuickAction,
};

impl Nebula {
    pub(super) fn navigation(&mut self, ui: &mut Ui) {
        // small ring logo + "Nebula" (22px)
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::hover());
            theme::mark(ui.painter(), rect);
            ui.label(RichText::new("Nebula").size(22.0).strong());
        });
        ui.add_space(22.0);

        for (page, icon) in [
            (Page::Play, theme::Icon::Play),
            (Page::Mods, theme::Icon::Mods),
            (Page::Worlds, theme::Icon::Worlds),
            (Page::Friends, theme::Icon::Friends),
            (Page::Settings, theme::Icon::Settings),
        ] {
            let selected = self.page == page;
            let width = ui.available_width();
            let button = Button::new(RichText::new(page.label()).color(Color32::TRANSPARENT))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE);
            let response = ui.add_sized([width, 38.0], button);
            let rect = response.rect;
            let painter = ui.painter();
            // active: filled pill #1E1633 + small purple marker on left
            if selected {
                painter.rect_filled(rect, 9, theme::GLASS_ELEVATED);
                let rail = egui::Rect::from_center_size(
                    egui::pos2(rect.left() + 3.0, rect.center().y),
                    egui::vec2(3.0, 16.0),
                );
                painter.rect_filled(rail, 2, theme::ACCENT_ICON);
            } else if response.hovered() || response.has_focus() {
                painter.rect_filled(rect, 9, Color32::from_rgba_premultiplied(30, 22, 51, 120));
            }
            let color = if selected { theme::ACCENT_ICON } else { MUTED };
            theme::icon(
                painter,
                egui::pos2(rect.left() + 18.0, rect.center().y),
                icon,
                color,
            );
            painter.text(
                egui::pos2(rect.left() + 35.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                page.label(),
                egui::FontId::proportional(14.0),
                if selected { TEXT } else { MUTED },
            );
            if response.clicked() {
                self.navigate(page);
            }
        }

        let username = self.profile.offline.username.trim();
        let (title, detail) = match self.profile.mode {
            LaunchMode::Offline if !username.is_empty() => (username.to_owned(), "Offline profile"),
            LaunchMode::Offline => ("Set up profile".to_owned(), "Offline play"),
            LaunchMode::Prism => ("Prism Launcher".to_owned(), "Linked profile"),
            LaunchMode::Microsoft if !self.profile.microsoft_username.is_empty() => {
                (self.profile.microsoft_username.clone(), "Microsoft account")
            }
            LaunchMode::Microsoft => ("Microsoft account".to_owned(), "Online play"),
        };
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            let width = ui.available_width();
            // In bottom_up, items added first sit higher. Profile card added last → bottom.
            let response = ui.add_sized(
                [width, 58.0],
                Button::new(
                    RichText::new(format!("{title}\n{detail}")).color(Color32::TRANSPARENT),
                )
                .fill(PANEL)
                .stroke(Stroke::new(1.0_f32, BORDER))
                .corner_radius(10),
            );
            let rect = response.rect;
            let center = egui::pos2(rect.left() + 23.0, rect.center().y);
            let profile_painter = ui.painter().with_clip_rect(rect.shrink(7.0));
            profile_painter.circle_filled(center, 14.0, theme::GLASS_ELEVATED);
            profile_painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                title
                    .chars()
                    .next()
                    .unwrap_or('N')
                    .to_uppercase()
                    .to_string(),
                egui::FontId::proportional(14.0),
                theme::ACCENT_ICON,
            );
            profile_painter.text(
                egui::pos2(rect.left() + 45.0, rect.center().y - 8.0),
                egui::Align2::LEFT_CENTER,
                &title,
                egui::FontId::proportional(13.0),
                TEXT,
            );
            profile_painter.text(
                egui::pos2(rect.left() + 45.0, rect.center().y + 10.0),
                egui::Align2::LEFT_CENTER,
                detail,
                egui::FontId::proportional(11.0),
                MUTED,
            );
            if response.clicked() {
                self.navigate(Page::Settings);
            }
            // "Copy friend ID" button sits above the profile card.
            ui.add_space(6.0);
            if let Some(identity) = &self.identity {
                let id = identity.id_string();
                let button = Button::new(RichText::new("Copy friend ID").color(TEXT))
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .corner_radius(8);
                if ui
                    .add_sized([width, 30.0], button)
                    .on_hover_text(truncate_id(&id))
                    .clicked()
                {
                    ui.ctx().copy_text(id);
                    self.set_message("Friend ID copied.", false);
                }
            }
        });
    }

    pub(super) fn header(&mut self, ui: &mut Ui) {
        // Page title left (22px); search field right (220px, dark glass, thin border).
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.page.label()).size(22.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let width = 220.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(width, 32.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        egui::Frame::new()
                            .fill(theme::GLASS)
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .corner_radius(8)
                            .inner_margin(Margin::symmetric(9, 3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (rect, _) = ui.allocate_exact_size(
                                        Vec2::splat(15.0),
                                        egui::Sense::hover(),
                                    );
                                    theme::icon(
                                        ui.painter(),
                                        rect.center(),
                                        theme::Icon::Search,
                                        MUTED,
                                    );
                                    ui.add(
                                        TextEdit::singleline(&mut self.world_search)
                                            .hint_text(self.page.search_hint())
                                            .frame(egui::Frame::NONE)
                                            .desired_width(width - 45.0)
                                            .margin(Margin::symmetric(2, 6)),
                                    );
                                });
                            });
                    },
                );
            });
        });
    }

    pub(super) fn status_bar(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let progress = self.setup.progress().or_else(|| self.mods.progress());
            let (status, color) = if let Some(progress) = progress {
                (progress.label, ACCENT)
            } else if let Some((message, error)) = &self.message {
                (message.as_str(), if *error { ERROR } else { TEXT })
            } else if self.child.is_some() {
                ("Minecraft is running", theme::ONLINE)
            } else if self.worlds.is_sharing() {
                ("Private world is open", theme::ONLINE)
            } else {
                ("Launcher ready", MUTED)
            };
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.0, color);
            let progress = progress.filter(|progress| progress.total > 0);
            let version_width = 126.0;
            let remaining = (ui.available_width() - version_width).max(88.0);
            let progress_width = if progress.is_some() && remaining > 260.0 {
                (remaining * 0.38).min(230.0)
            } else {
                0.0
            };
            let small = egui::TextStyle::Small.resolve(ui.style());
            let natural_width = ui
                .painter()
                .layout_no_wrap(status.to_owned(), small, color)
                .size()
                .x;
            let text_width = natural_width.min((remaining - progress_width - 12.0).max(40.0));
            ui.allocate_ui_with_layout(
                Vec2::new(text_width, 18.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(text_width);
                    ui.add(
                        egui::Label::new(RichText::new(status).small().color(color))
                            .truncate()
                            .sense(egui::Sense::hover()),
                    )
                    .on_hover_text(status);
                },
            );
            if let Some(progress) = progress
                && progress_width > 0.0
            {
                let fraction = if progress.total == 0 {
                    0.0
                } else {
                    (progress.done as f32 / progress.total as f32).clamp(0.0, 1.0)
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(progress_width)
                        .desired_height(6.0),
                )
                .on_hover_text(format!("{} of {} files", progress.done, progress.total));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new("Minecraft Java 1.21.1").small().color(MUTED));
            });
        });
    }

    pub(super) fn play_page(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let gap = 24.0;
        if width >= 728.0 {
            // two columns: left ~70%, right ~30%, 24px gap
            let main = (width - gap) * 0.70;
            let rail = (width - gap) * 0.30;
            let area = ui.available_rect_before_wrap();
            let left =
                egui::Rect::from_min_max(area.min, egui::pos2(area.left() + main, area.bottom()));
            let right =
                egui::Rect::from_min_max(egui::pos2(left.right() + gap, area.top()), area.max);
            let _ = rail;
            let mut main_ui = dashboard_column(ui, "dashboard_main", left);
            self.play_main(&mut main_ui);
            let mut rail_ui = dashboard_column(ui, "dashboard_rail", right);
            self.multiplayer_panel(&mut rail_ui);
            let bottom = main_ui.min_rect().bottom().max(rail_ui.min_rect().bottom());
            ui.advance_cursor_after_rect(egui::Rect::from_min_max(
                area.min,
                egui::pos2(area.right(), bottom),
            ));
        } else {
            self.play_main(ui);
            ui.add_space(gap);
            self.multiplayer_panel(ui);
        }
        let can_change = self.can_change_content();
        if self.page == Page::Play {
            let packs = self.mods.packs();
            let artwork = self.artwork.as_ref();
            let selected =
                self.library
                    .show(ui, &mut self.profile, packs, artwork, !self.mods.is_busy());
            if let Some(pack) = selected {
                self.profile.active_pack = pack;
                if self.can_launch() {
                    self.launch(None);
                }
            }
            if self.mods.show_featured(ui, &self.runtime, can_change) {
                self.navigate(Page::Mods);
            }
        }
        if self.profile.mode == LaunchMode::Offline {
            ui.add_space(14.0);
            self.play_recent_worlds(ui);
        }
    }

    fn play_main(&mut self, ui: &mut Ui) {
        self.play_banner(ui);

        if self.profile.mode == LaunchMode::Offline
            && self.setup.progress().is_none()
            && self.active_pack().is_none()
        {
            ui.add_space(8.0);
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                egui::CollapsingHeader::new(RichText::new("Installation options").strong())
                    .default_open(false)
                    .show(ui, |ui| {
                        let enabled = self.child.is_none()
                            && !self.worlds.is_busy()
                            && !self.worlds.is_sharing()
                            && !self.mods.is_busy();
                        if let Some(event) = self.setup.show_options(
                            ui,
                            &self.profile.offline,
                            &self.runtime,
                            enabled,
                        ) {
                            self.setup_event(event);
                        }
                    });
            });
        }
    }

    fn play_recent_worlds(&mut self, ui: &mut Ui) {
        let world_directory = self.active_pack().map(crate::content::Pack::game_dir);
        self.world_shelf.refresh(
            ui.ctx(),
            world_directory
                .as_deref()
                .or_else(|| self.profile.offline.game_dir()),
        );
        ui.ctx().request_repaint_after(Duration::from_secs(3));
        if let Some(world) = self
            .world_shelf
            .show(ui, &self.world_search, self.can_launch())
        {
            self.launch_world(&world);
        }
    }

    fn play_banner(&mut self, ui: &mut Ui) {
        let mut artwork = None;
        let response = theme::glass()
            .fill(theme::GLASS)
            .inner_margin(Margin::symmetric(24, 22))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(230.0);
                artwork = Some(ui.painter().add(egui::Shape::Noop));
                let width = ui.available_width();
                let details_width = (width * 0.63).max(238.0).min(width);
                ui.allocate_ui_with_layout(
                    Vec2::new(details_width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(details_width);
                        let pack = self
                            .active_pack()
                            .map(|pack| (pack.name.clone(), pack.loader.is_some()));
                        ui.label(
                            RichText::new(
                                pack.as_ref()
                                    .map_or("Minecraft: Java Edition", |(name, _)| name),
                            )
                            .size(36.0)
                            .strong()
                            .color(TEXT),
                        );
                        let detail = match self.profile.mode {
                            LaunchMode::Offline if pack.is_some() => {
                                let fabric = pack.as_ref().is_some_and(|(_, fabric)| *fabric);
                                format!(
                                    "Minecraft 1.21.1  ·  {} modpack",
                                    if fabric { "Fabric" } else { "Vanilla" }
                                )
                            }
                            LaunchMode::Offline => {
                                let flavor = self.profile.offline.managed_edition.map_or_else(
                                    || {
                                        if self.profile.offline.version.starts_with("fabric") {
                                            "Fabric"
                                        } else {
                                            "Vanilla"
                                        }
                                    },
                                    |edition| match edition {
                                        setup::Edition::Vanilla => "Vanilla",
                                        setup::Edition::Fabric => "Fabric",
                                    },
                                );
                                format!("1.21.1  ·  {flavor}")
                            }
                            LaunchMode::Prism if self.profile.is_configured() => {
                                format!("Prism  ·  {}", self.profile.instance.trim())
                            }
                            LaunchMode::Prism => "Prism Launcher".to_owned(),
                            LaunchMode::Microsoft => "Minecraft 1.21.1  ·  Microsoft".to_owned(),
                        };
                        ui.label(RichText::new(detail).color(MUTED));
                        ui.add_space(13.0);
                        if pack.is_some() {
                            if !crate::launcher::valid_username(
                                self.profile.offline.username.trim(),
                            ) {
                                ui.label(RichText::new("Offline username").strong());
                                ui.add(
                                    TextEdit::singleline(&mut self.profile.offline.username)
                                        .hint_text("Enter your Minecraft name")
                                        .char_limit(16)
                                        .desired_width(220.0),
                                );
                            }
                            ui.horizontal_wrapped(|ui| {
                                let label = if self.child.is_some() {
                                    "Minecraft is running"
                                } else {
                                    "Play modpack"
                                };
                                if ui
                                    .add_enabled(self.can_launch(), primary_button(label))
                                    .clicked()
                                {
                                    self.launch(None);
                                }
                                if ui.button("Switch installation").clicked() {
                                    self.mods.open_installed();
                                    self.navigate(Page::Mods);
                                }
                            });
                        } else if self.profile.mode == LaunchMode::Offline {
                            let enabled = self.child.is_none()
                                && !self.worlds.is_busy()
                                && !self.worlds.is_sharing()
                                && !self.mods.is_busy();
                            if let Some(event) = self.setup.show_quick_play(
                                ui,
                                &mut self.profile.offline,
                                &self.runtime,
                                enabled,
                                self.child.is_some(),
                            ) {
                                self.setup_event(event);
                            }
                        } else if self.profile.is_configured() {
                            if ui
                                .add_enabled(
                                    self.can_launch(),
                                    primary_button("Play Minecraft")
                                        .min_size(egui::vec2(166.0, 43.0)),
                                )
                                .clicked()
                            {
                                self.launch(None);
                            }
                        } else if ui.add(primary_button("Configure Prism")).clicked() {
                            self.navigate(Page::Settings);
                        }
                    },
                );
            });
        if let Some(index) = artwork {
            background::paint(
                ui,
                index,
                response.response.rect,
                self.artwork.as_ref(),
                !self.profile.reduce_motion,
            );
        }
    }

    fn multiplayer_panel(&mut self, ui: &mut Ui) {
        // Quick path into a world: Share World / Join Invite within easy reach.
        let pack = self.pack_profile().ok().flatten();
        let detected_port = if self.profile.mode == LaunchMode::Offline {
            pack.as_ref()
                .or(Some(&self.profile.offline))
                .and_then(|profile| profile.shared_port())
        } else {
            None
        };
        let can_launch = self.can_launch();
        let busy = self.setup.is_busy() || self.mods.is_busy();
        if let Some(action) = self.worlds.show_quick(
            ui,
            &self.runtime,
            &self.profile,
            detected_port,
            can_launch,
            busy,
        ) {
            match action {
                QuickAction::Share(port) => {
                    self.worlds
                        .share(&self.runtime, port, self.world_shelf.latest_name());
                    self.set_message("Starting private sharing…".to_owned(), false);
                }
                QuickAction::FocusJoin => self.navigate(Page::Worlds),
            }
        }
        ui.add_space(8.0);

        let sharing = self.worlds.is_sharing();
        let session = self.worlds.status();
        let mut stop = false;
        let mut navigate = false;
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                theme::icon(ui.painter(), rect.center(), theme::Icon::Cube, ACCENT);
                ui.label(RichText::new("World session").size(17.0).strong());
            });
            let status = session.as_deref().unwrap_or("No active world");
            ui.label(RichText::new(status).color(if session.is_some() {
                theme::ONLINE
            } else {
                MUTED
            }));
            ui.add_space(4.0);
            // full-width "Host or join →"
            if rail_button(ui, "Host or join \u{2192}").clicked() {
                navigate = true;
            }
            // when active, show world name + Stop
            if sharing {
                ui.add_space(4.0);
                let full = ui.add_sized(
                    [ui.available_width(), 32.0],
                    Button::new(RichText::new("Stop").strong().color(Color32::WHITE))
                        .fill(ERROR)
                        .corner_radius(8),
                );
                if full.clicked() {
                    stop = true;
                }
            }
        });
        if navigate {
            self.navigate(Page::Worlds);
        }
        if stop {
            self.worlds.stop_sharing();
            self.worlds.disconnect();
        }

        ui.add_space(7.0);
        let snapshot = self.friends_service.as_ref().and_then(|service| {
            let data = service.data.read().ok()?;
            let online = data
                .friends
                .iter()
                .filter(|friend| friend.presence != friends::model::Presence::Offline)
                .count();
            let mut contacts = data.friends.clone();
            contacts.sort_by_key(|friend| match friend.presence {
                friends::model::Presence::InGame => 0,
                friends::model::Presence::Online => 1,
                friends::model::Presence::Offline => 2,
            });
            Some((online, data.incoming.len(), contacts))
        });
        theme::glass_card(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                theme::icon(ui.painter(), rect.center(), theme::Icon::Friends, ACCENT);
                ui.label(RichText::new("Friends").size(17.0).strong());
            });
            if let Some((online, requests, contacts)) = snapshot {
                if contacts.is_empty() {
                    ui.label(RichText::new("Add friends to see them here.").color(MUTED));
                } else {
                    ui.label(RichText::new(format!("{online} online")).color(MUTED));
                    let mut open_chat = None;
                    let mut invite = None;
                    for friend in contacts.iter().take(5) {
                        ui.horizontal(|ui| {
                            let (dot, _) =
                                ui.allocate_exact_size(Vec2::splat(9.0), egui::Sense::hover());
                            let color = if friend.presence == friends::model::Presence::Offline {
                                BORDER
                            } else {
                                theme::ONLINE
                            };
                            ui.painter().circle_filled(dot.center(), 3.0, color);
                            ui.add(egui::Label::new(&friend.name).truncate());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Invite").clicked() {
                                    invite = Some(friend.id.clone());
                                }
                                if ui.small_button("Chat").clicked() {
                                    open_chat = Some(friend.id.clone());
                                }
                            });
                        });
                    }
                    if let Some(id) = open_chat {
                        self.open_chat_with(&id);
                    }
                    if let Some(id) = invite {
                        self.invite_friend_to_world(&id);
                    }
                }
                if requests > 0 {
                    ui.label(RichText::new(format!("Friend requests · {requests}")).color(ACCENT));
                }
            } else {
                ui.label(RichText::new("Friends unavailable").color(MUTED));
            }
            ui.add_space(4.0);
            if rail_button(ui, "Open friends \u{2192}").clicked() {
                self.navigate(Page::Friends);
            }
        });
    }
}

fn rail_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add_sized(
        [ui.available_width(), 34.0],
        Button::new(label)
            .fill(theme::GLASS_ELEVATED)
            .corner_radius(7),
    )
}

fn dashboard_column(parent: &mut Ui, id: &'static str, rect: egui::Rect) -> Ui {
    let mut child = parent.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_width(rect.width());
    let mut clip = parent.clip_rect();
    clip.min.x = clip.min.x.max(rect.left());
    clip.max.x = clip.max.x.min(rect.right());
    child.set_clip_rect(clip);
    child
}

#[derive(Default)]
pub struct WorldShelf {
    directory: Option<PathBuf>,
    checked_at: Option<Instant>,
    saves: Vec<Save>,
}

struct Save {
    name: String,
    modified: SystemTime,
    thumbnail: Option<TextureHandle>,
}

impl WorldShelf {
    /// Name of the most recently played world (used as the shared world label).
    pub fn latest_name(&self) -> Option<String> {
        self.saves.first().map(|save| save.name.clone())
    }

    pub fn refresh(&mut self, ctx: &Context, game: Option<&Path>) {
        let directory = game.map(|path| path.join("saves"));
        if self.directory == directory
            && self
                .checked_at
                .is_some_and(|time| time.elapsed() < Duration::from_secs(3))
        {
            return;
        }
        let previous = std::mem::take(&mut self.saves);
        let same_directory = self.directory == directory;
        self.directory = directory;
        self.checked_at = Some(Instant::now());
        let Some(path) = &self.directory else {
            return;
        };
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        let mut saves: Vec<_> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let meta = entry.path().join("level.dat").metadata().ok()?;
                let name = entry.file_name().into_string().ok()?;
                meta.is_file()
                    .then_some((name, meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
            })
            .collect();
        saves
            .sort_unstable_by(|(a, time_a), (b, time_b)| time_b.cmp(time_a).then_with(|| a.cmp(b)));
        self.saves = saves
            .into_iter()
            .take(24)
            .map(|(name, modified)| {
                let cached = same_directory
                    .then(|| {
                        previous
                            .iter()
                            .find(|save| save.name == name && save.modified == modified)
                    })
                    .flatten();
                let thumbnail = match cached {
                    Some(save) => save.thumbnail.clone(),
                    None => thumbnail(ctx, &path.join(&name).join("icon.png")),
                };
                Save {
                    name,
                    modified,
                    thumbnail,
                }
            })
            .collect();
    }

    pub fn show(&self, ui: &mut Ui, search: &str, can_play: bool) -> Option<String> {
        ui.heading("Recent worlds");
        ui.add_space(4.0);
        let filter = search.trim().to_lowercase();
        let saves: Vec<_> = self
            .saves
            .iter()
            .filter(|save| filter.is_empty() || save.name.to_lowercase().contains(&filter))
            .collect();

        if saves.is_empty() {
            theme::glass().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    badge(ui, None);
                    ui.vertical(|ui| {
                        if self.saves.is_empty() {
                            ui.label(RichText::new("No local worlds yet").strong());
                            ui.label(
                                RichText::new("Create a single-player world in Minecraft.")
                                    .color(MUTED),
                            );
                        } else {
                            ui.label(RichText::new("No worlds match your search.").color(MUTED));
                        }
                    });
                });
            });
            return None;
        }

        let mut selected = None;
        let columns = if ui.available_width() >= 478.0 { 2 } else { 1 };
        for row in saves.chunks(columns) {
            let area = ui.available_rect_before_wrap();
            let gap = 12.0;
            let width = (area.width() - gap * (columns - 1) as f32) / columns as f32;
            let mut bottom = area.top();
            for (index, save) in row.iter().enumerate() {
                let left = area.left() + index as f32 * (width + gap);
                let rect = egui::Rect::from_min_max(
                    egui::pos2(left, area.top()),
                    egui::pos2(left + width, area.bottom()),
                );
                let mut cell = dashboard_column(
                    ui,
                    if index == 0 {
                        "left_save"
                    } else {
                        "right_save"
                    },
                    rect,
                );
                if cell
                    .push_id(&save.name, |ui| show_save(ui, save, can_play))
                    .inner
                {
                    selected = Some(save.name.clone());
                }
                bottom = bottom.max(cell.min_rect().bottom());
            }
            ui.advance_cursor_after_rect(egui::Rect::from_min_max(
                area.min,
                egui::pos2(area.right(), bottom),
            ));
            ui.add_space(4.0);
        }
        selected
    }
}

fn show_save(ui: &mut Ui, save: &Save, can_play: bool) -> bool {
    theme::glass()
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                badge(ui, save.thumbnail.as_ref());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let control = ui.add_enabled(
                        can_play,
                        Button::new("Play")
                            .fill(theme::GLASS_ELEVATED)
                            .small()
                            .min_size(vec2(44.0, 29.0)),
                    );
                    let clicked = control
                        .on_disabled_hover_text("Set up Minecraft or close the active game first.")
                        .clicked();
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.add(egui::Label::new(RichText::new(&save.name).strong()).truncate());
                        let date = chrono::DateTime::<chrono::Local>::from(save.modified);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("Saved {}", date.format("%b %e")))
                                    .small()
                                    .color(MUTED),
                            )
                            .truncate(),
                        );
                    });
                    clicked
                })
                .inner
            })
            .inner
        })
        .inner
}

fn badge(ui: &mut Ui, image: Option<&TextureHandle>) {
    let (rect, _) = ui.allocate_exact_size(vec2(46.0, 46.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 9, theme::GLASS_ELEVATED);
    if let Some(thumb) = image {
        ui.painter()
            .add(RectShape::filled(rect, 9, Color32::WHITE).with_texture(
                thumb.id(),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            ));
    } else {
        theme::icon(
            ui.painter(),
            rect.center(),
            theme::Icon::Worlds,
            theme::ACCENT,
        );
    }
}

fn thumbnail(ctx: &Context, path: &Path) -> Option<TextureHandle> {
    if path.metadata().ok()?.len() > 1024 * 1024 {
        return None;
    }
    let mut reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(512);
    limits.max_image_height = Some(512);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(ctx.load_texture(
        path.display().to_string(),
        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        egui::TextureOptions::LINEAR,
    ))
}
