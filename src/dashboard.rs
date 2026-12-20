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
    Nebula, Page, background, friends, launcher::LaunchMode, library::LibraryAction,
    primary_button, setup, theme, world_page::QuickAction,
};

impl Nebula {
    pub(super) fn navigation(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui.ctx());
        // Pixel-art ringed planet logo + crisp "NEBULA" wordmark.
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
            theme::mark_with_palette(ui.painter(), rect, p);
            ui.label(theme::heading("Nebula", 19.0).color(p.text));
        });
        ui.add_space(18.0);

        let nav_items = [
            (Page::Play, theme::Icon::Play),
            (Page::Mods, theme::Icon::Mods),
            (Page::Worlds, theme::Icon::Worlds),
            (Page::Invites, theme::Icon::Invites),
            (Page::Friends, theme::Icon::Friends),
            (Page::Console, theme::Icon::Console),
            (Page::Settings, theme::Icon::Settings),
        ];

        let mut active_center_y: Option<f32> = None;
        let mut active_left: f32 = ui.min_rect().left();
        for (page, icon) in nav_items {
            let selected = self.page == page;
            let width = ui.available_width();
            let button = Button::new(RichText::new(page.label()).color(Color32::TRANSPARENT))
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::NONE);
            let response = ui.add_sized([width, 34.0], button);
            let rect = response.rect;
            let painter = ui.painter();
            let nr = p.widget_radius();
            let hover_t = theme::smooth_value(
                ui.ctx(),
                ui.make_persistent_id(("nav_hover", page.label())),
                if response.hovered() || response.has_focus() {
                    1.0
                } else {
                    0.0
                },
                0.14,
            );
            let active_t = theme::smooth_value(
                ui.ctx(),
                ui.make_persistent_id(("nav_active", page.label())),
                if selected { 1.0 } else { 0.0 },
                0.18,
            );
            if active_t > 0.01 {
                painter.rect_filled(rect, nr, p.elevated.gamma_multiply(active_t));
            } else if hover_t > 0.01 {
                painter.rect_filled(rect, nr, p.panel.gamma_multiply(0.85 * hover_t));
            }
            let tint = active_t.max(hover_t * 0.65);
            let color = p
                .muted
                .lerp_to_gamma(if selected { p.highlight } else { p.accent_icon }, tint);
            if selected {
                active_center_y = Some(rect.center().y);
                active_left = rect.left();
            }
            theme::icon(
                painter,
                egui::pos2(rect.left() + 17.0, rect.center().y),
                icon,
                color,
            );
            let font_id = if selected {
                egui::FontId::new(13.5, egui::FontFamily::Name("semibold".into()))
            } else {
                egui::FontId::proportional(13.5)
            };
            painter.text(
                egui::pos2(rect.left() + 34.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                page.label(),
                font_id,
                p.muted.lerp_to_gamma(p.text, active_t.max(hover_t * 0.7)),
            );
            if page == Page::Invites && !self.live_invites.is_empty() {
                let count = self.live_invites.len().to_string();
                let pill_center = egui::pos2(rect.right() - 16.0, rect.center().y);
                let pill_rect = egui::Rect::from_center_size(pill_center, vec2(20.0, 16.0));
                painter.rect_filled(pill_rect, p.widget_radius(), p.online);
                painter.text(
                    pill_center,
                    egui::Align2::CENTER_CENTER,
                    count,
                    egui::FontId::new(10.5, egui::FontFamily::Name("bold".into())),
                    theme::on_accent_color(p.online),
                );
            }
            if response.clicked() {
                self.navigate(page);
            }
        }
        // Smoothly sliding pixel indicator rail along the active navigation item.
        if let Some(target_y) = active_center_y {
            let anim_y =
                theme::smooth_value(ui.ctx(), egui::Id::new("nebula_nav_rail_y"), target_y, 0.18);
            let rail = egui::Rect::from_center_size(
                egui::pos2(active_left + 2.0, anim_y),
                egui::vec2(3.0, 16.0),
            );
            ui.painter()
                .rect_filled(rail, p.widget_radius().min(2), p.highlight);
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
            let response = ui.add_sized(
                [width, 54.0],
                Button::new(
                    RichText::new(format!("{title}\n{detail}")).color(Color32::TRANSPARENT),
                )
                .fill(p.panel)
                .stroke(Stroke::new(1.0_f32, p.border))
                .corner_radius(10),
            );
            let rect = response.rect;
            let center = egui::pos2(rect.left() + 23.0, rect.center().y);
            let avatar_rect = egui::Rect::from_center_size(center, vec2(28.0, 28.0));
            let profile_painter = ui.painter().with_clip_rect(rect.shrink2(vec2(6.0, 3.0)));
            if let Some(head) = &self.skin_preview.head {
                profile_painter.add(
                    RectShape::filled(avatar_rect, 6, Color32::WHITE).with_texture(
                        head.id(),
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    ),
                );
                profile_painter.rect_stroke(
                    avatar_rect,
                    6,
                    Stroke::new(1.0_f32, p.border_glow),
                    egui::StrokeKind::Inside,
                );
            } else {
                profile_painter.circle_filled(center, 14.0, p.elevated);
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
                    p.accent_icon,
                );
            }
            profile_painter.text(
                egui::pos2(rect.left() + 45.0, rect.center().y - 7.0),
                egui::Align2::LEFT_CENTER,
                &title,
                egui::FontId::new(13.0, egui::FontFamily::Name("semibold".into())),
                p.text,
            );
            profile_painter.text(
                egui::pos2(rect.left() + 45.0, rect.center().y + 8.0),
                egui::Align2::LEFT_CENTER,
                detail,
                egui::FontId::proportional(11.0),
                p.muted,
            );
            paint_chevron_down(
                &profile_painter,
                egui::pos2(rect.right() - 14.0, rect.center().y),
                p.muted,
            );
            let popup = egui::Popup::from_toggle_button_response(&response)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            popup.show(|ui| {
                self.account_switcher_menu(ui);
            });
            let _ = response.on_hover_text("Switch offline profile or open skin settings");
        });
    }

    pub(super) fn header(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui.ctx());
        let wr = p.widget_radius();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(theme::heading(self.page.label(), 21.0).color(p.text));
                ui.label(
                    RichText::new(self.page.subtitle())
                        .size(12.0)
                        .color(p.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Quick live theme picker button (swatch square + theme name -> popup with all 8 themes).
                let label = self.profile.theme_preset.label();
                let font = egui::FontId::new(12.0, egui::FontFamily::Name("medium".into()));
                let text_w = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), p.text).size().x;
                let btn_w = (text_w + 34.0).max(86.0);
                let (btn_rect, theme_resp) =
                    ui.allocate_exact_size(vec2(btn_w, 30.0), egui::Sense::click());
                ui.painter().rect_filled(
                    btn_rect,
                    wr,
                    if theme_resp.hovered() { p.elevated } else { p.panel },
                );
                ui.painter().rect_stroke(
                    btn_rect,
                    wr,
                    Stroke::new(
                        1.0_f32,
                        if theme_resp.hovered() {
                            p.border_glow.gamma_multiply(0.7)
                        } else {
                            p.subtle_border()
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                let theme_resp = theme_resp
                    .on_hover_text("Switch theme (Obsidian / Smash / Ender / Nether / Moss / Twilight / OLED / Paper)");
                let dot_rect = egui::Rect::from_center_size(
                    egui::pos2(btn_rect.left() + 13.0, btn_rect.center().y),
                    vec2(8.0, 8.0),
                );
                ui.painter().rect_filled(
                    dot_rect,
                    if p.corner_style == theme::CornerStyle::Pixel { 0.0 } else { 4.0 },
                    p.accent,
                );
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(dot_rect.min + vec2(4.0, 0.0), vec2(4.0, 4.0)),
                    0.0,
                    p.highlight,
                );
                ui.painter().text(
                    egui::pos2(btn_rect.left() + 24.0, btn_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    font,
                    p.text,
                );
                egui::Popup::from_toggle_button_response(&theme_resp)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        ui.set_min_width(176.0);
                        ui.label(theme::semibold("Theme").size(12.0).color(p.muted));
                        ui.add_space(3.0);
                        for preset in theme::ThemePreset::ALL {
                            let active = self.profile.theme_preset == preset;
                            let sw = theme::Palette::from_presets(
                                preset,
                                theme::AccentPreset::ThemeDefault,
                            );
                            let (row_rect, row_resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 26.0),
                                egui::Sense::click(),
                            );
                            if active || row_resp.hovered() {
                                ui.painter().rect_filled(
                                    row_rect,
                                    wr,
                                    if active {
                                        p.elevated
                                    } else {
                                        p.elevated.gamma_multiply(0.55)
                                    },
                                );
                            }
                            let sq = egui::Rect::from_center_size(
                                egui::pos2(row_rect.left() + 12.0, row_rect.center().y),
                                vec2(10.0, 10.0),
                            );
                            ui.painter().rect_filled(sq, 1.0, sw.accent);
                            ui.painter().rect_filled(
                                egui::Rect::from_min_size(sq.min + vec2(5.0, 0.0), vec2(5.0, 5.0)),
                                0.0,
                                sw.highlight,
                            );
                            ui.painter().text(
                                egui::pos2(row_rect.left() + 26.0, row_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                preset.label(),
                                egui::FontId::new(
                                    12.5,
                                    egui::FontFamily::Name(if active { "semibold" } else { "medium" }.into()),
                                ),
                                if active { p.accent_icon } else { p.text },
                            );
                            if row_resp.clicked() {
                                self.profile.theme_preset = preset;
                                self.profile.accent_preset = theme::AccentPreset::ThemeDefault;
                            }
                        }
                    });

                // Contextual search bar on pages that filter content directly.
                if matches!(
                    self.page,
                    Page::Play | Page::Invites | Page::Friends | Page::Settings
                ) {
                    let width = 200.0;
                    ui.allocate_ui_with_layout(
                        Vec2::new(width, 30.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            egui::Frame::new()
                                .fill(p.panel)
                                .stroke(Stroke::new(1.0_f32, p.subtle_border()))
                                .corner_radius(wr)
                                .inner_margin(Margin::symmetric(8, 2))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let (rect, _) = ui.allocate_exact_size(
                                            Vec2::splat(14.0),
                                            egui::Sense::hover(),
                                        );
                                        theme::icon(
                                            ui.painter(),
                                            rect.center(),
                                            theme::Icon::Search,
                                            p.muted,
                                        );
                                        ui.add(
                                            TextEdit::singleline(&mut self.world_search)
                                                .hint_text(self.page.search_hint())
                                                .frame(egui::Frame::NONE)
                                                .desired_width(width - 42.0)
                                                .margin(Margin::symmetric(2, 5)),
                                        );
                                    });
                                });
                        },
                    );
                }
            });
        });
    }

    pub(super) fn account_switcher_menu(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui.ctx());
        ui.set_min_width(250.0);
        ui.set_max_width(290.0);
        ui.label(theme::semibold("Offline Profile & Skin").color(p.text));
        let can_switch = self.can_switch_offline_account();
        if self.render_saved_accounts_list(ui, can_switch) {
            ui.close();
        }
        ui.separator();
        if ui.button("Open skin & account settings…").clicked() {
            ui.close();
            self.navigate(Page::Settings);
        }
    }

    pub(super) fn status_bar(&self, ui: &mut Ui) {
        let p = theme::palette(ui.ctx());
        ui.horizontal(|ui| {
            let progress = self
                .setup
                .progress()
                .or_else(|| self.instances.progress())
                .or_else(|| self.mods.progress());
            let (status, color) = if let Some(progress) = progress {
                (progress.label, p.accent_icon)
            } else if let Some((message, error)) = &self.message {
                (message.as_str(), if *error { p.error } else { p.text })
            } else if self.child.is_some() {
                ("Minecraft is running", p.online)
            } else if self.worlds.is_sharing() {
                ("Private world is open", p.online)
            } else {
                ("Launcher ready", p.muted)
            };
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
            let pulse =
                if (progress.is_some() || self.child.is_some()) && !self.profile.reduce_motion {
                    let t = ui.ctx().input(|i| i.time) as f32;
                    ui.ctx().request_repaint_after(Duration::from_millis(33));
                    0.55 + 0.45 * (t * 4.0).sin()
                } else {
                    1.0
                };
            ui.painter()
                .circle_filled(dot.center(), 3.2, color.gamma_multiply(pulse));
            let progress = progress.filter(|progress| progress.total > 0);
            let version_text = format!("Minecraft {}", self.active_mc_version_label());
            let version_width = 160.0;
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
                let fraction = (progress.done as f32 / progress.total as f32).clamp(0.0, 1.0);
                let now = ui.ctx().input(|i| i.time);
                let stats_id = egui::Id::new("nebula_progress_stats");
                let (prev_label, started_at) = ui
                    .ctx()
                    .data(|d| d.get_temp::<(String, f64)>(stats_id))
                    .unwrap_or_else(|| (String::new(), now));
                let started_at = if prev_label != progress.label || progress.done == 0 {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(stats_id, (progress.label.to_owned(), now)));
                    now
                } else {
                    started_at
                };
                let elapsed = (now - started_at).max(0.05);
                let rate = if progress.done > 0 {
                    progress.done as f64 / elapsed
                } else {
                    0.0
                };
                let eta_text = if rate > 0.0 && progress.done < progress.total {
                    let remaining_secs = (progress.total - progress.done) as f64 / rate;
                    format!(" · {rate:.1}/s · {}", format_eta(remaining_secs))
                } else {
                    String::new()
                };
                let smooth_fraction = ui.ctx().animate_value_with_time(
                    egui::Id::new("nebula_progress_frac"),
                    fraction,
                    ui.style().animation_time.max(0.001),
                );
                let (bar_rect, bar_resp) =
                    ui.allocate_exact_size(Vec2::new(progress_width, 7.0), egui::Sense::hover());
                let painter = ui.painter();
                let bar_cr = if p.corner_style == theme::CornerStyle::Pixel {
                    1.0
                } else {
                    3.5
                };
                painter.rect_filled(bar_rect, bar_cr, p.elevated);
                let fill_w = (bar_rect.width() * smooth_fraction).max(if fraction > 0.0 {
                    6.0
                } else {
                    0.0
                });
                if fill_w > 0.0 {
                    let fill_rect = egui::Rect::from_min_size(
                        bar_rect.min,
                        Vec2::new(fill_w, bar_rect.height()),
                    );
                    painter.rect_filled(
                        fill_rect,
                        bar_cr,
                        p.accent.lerp_to_gamma(p.highlight, 0.25),
                    );
                    if !self.profile.reduce_motion {
                        let shimmer_x = ((now as f32 * 0.85) % 1.0) * fill_w;
                        let glow_rect = egui::Rect::from_center_size(
                            egui::pos2(bar_rect.left() + shimmer_x, bar_rect.center().y),
                            vec2(10.0, bar_rect.height()),
                        );
                        painter.rect_filled(glow_rect, bar_cr, p.highlight.gamma_multiply(0.55));
                        ui.ctx().request_repaint_after(Duration::from_millis(33));
                    }
                    painter.rect_filled(
                        egui::Rect::from_center_size(
                            egui::pos2(fill_rect.right() - 2.0, fill_rect.center().y),
                            vec2(4.0, bar_rect.height()),
                        ),
                        bar_cr,
                        p.highlight,
                    );
                }
                bar_resp.on_hover_text(format!(
                    "{} of {} files{eta_text}",
                    progress.done, progress.total
                ));
                if !eta_text.is_empty() && ui.available_width() > version_width + 135.0 {
                    ui.label(
                        RichText::new(eta_text.trim_start_matches(" · "))
                            .small()
                            .color(p.muted),
                    );
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(version_text).small().color(p.muted));
            });
        });
    }

    pub(super) fn play_page(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let gap = 24.0;
        if width >= 728.0 {
            let rail_width = ((width - gap) * 0.30).clamp(280.0, 420.0);
            let area = ui.available_rect_before_wrap();
            let rail_left = area.right() - rail_width;
            let left =
                egui::Rect::from_min_max(area.min, egui::pos2(rail_left - gap, area.bottom()));
            let right = egui::Rect::from_min_max(egui::pos2(rail_left, area.top()), area.max);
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
            let packs = self.mods.packs().to_vec();
            let artwork = self.artwork.as_ref();
            let play_enabled = self.child.is_none()
                && !self.setup.is_busy()
                && !self.mods.is_busy()
                && !self.instances.is_busy()
                && !self.worlds.is_busy()
                && crate::launcher::valid_username(self.profile.offline.username.trim());
            let action = self.library.show(
                ui,
                &mut self.profile,
                &packs,
                &mut self.instances,
                &self.world_search,
                artwork,
                play_enabled,
            );
            match action {
                Some(LibraryAction::PlayMain) => {
                    self.profile.mode = LaunchMode::Offline;
                    self.profile.active_instance = None;
                    self.profile.active_pack = None;
                    if self.can_launch() {
                        self.launch(None);
                    }
                }
                Some(LibraryAction::PlayPack(id)) => {
                    self.profile.mode = LaunchMode::Offline;
                    self.profile.active_instance = None;
                    self.profile.active_pack = Some(id);
                    if self.can_launch() {
                        self.launch(None);
                    }
                }
                Some(LibraryAction::PlayInstance(id)) => {
                    self.profile.mode = LaunchMode::Offline;
                    self.profile.active_pack = None;
                    self.profile.active_instance = Some(id);
                    if self.can_launch() {
                        self.launch(None);
                    }
                }
                Some(LibraryAction::InstallInstance(id)) => {
                    self.profile.active_pack = None;
                    self.profile.active_instance = Some(id.clone());
                    self.instances.start_install(&self.runtime, &id);
                }
                Some(LibraryAction::EditInstance(id)) => {
                    self.instances.open_edit(&id);
                }
                Some(LibraryAction::CreateInstance) => {
                    self.instances.open_create(&self.runtime);
                }
                None => {}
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
            && !self.instances.is_busy()
            && self.active_pack().is_none()
            && self.active_instance().is_none()
        {
            ui.add_space(8.0);
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                egui::CollapsingHeader::new(theme::semibold("Installation options"))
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
        let world_directory = self.active_game_dir();
        self.world_shelf
            .refresh(ui.ctx(), world_directory.as_deref());
        self.world_backups
            .refresh_counts(world_directory.as_deref());
        ui.ctx().request_repaint_after(Duration::from_secs(3));
        match self.world_shelf.show(
            ui,
            &self.world_search,
            self.can_launch(),
            &self.world_backups,
        ) {
            Some(WorldAction::Play(world)) => self.launch_world(&world),
            Some(WorldAction::Backups(world)) => {
                if let Some(dir) = world_directory.as_deref() {
                    self.world_backups.open(dir, &world);
                }
            }
            None => {}
        }
    }

    fn play_banner(&mut self, ui: &mut Ui) {
        let p = theme::palette(ui.ctx());
        let mut artwork = None;
        let response = theme::glass_for(ui.ctx())
            .inner_margin(Margin::symmetric(22, 18))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(198.0);
                artwork = Some(ui.painter().add(egui::Shape::Noop));
                let width = ui.available_width();
                let details_width = (width * 0.65).max(248.0).min(width);
                ui.allocate_ui_with_layout(
                    Vec2::new(details_width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(details_width);
                        let inst = self.active_instance().cloned();
                        let pack = if inst.is_none() {
                            self.active_pack().map(|pack| {
                                (
                                    pack.name.clone(),
                                    pack.mc_version.clone(),
                                    pack.loader_display(),
                                )
                            })
                        } else {
                            None
                        };
                        let title = if let Some(inst) = &inst {
                            inst.name.as_str()
                        } else if let Some((name, _, _)) = &pack {
                            name.as_str()
                        } else {
                            "Minecraft: Java Edition"
                        };
                        ui.label(theme::bold(title).size(29.0).color(p.text));
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if let Some(inst) = &inst {
                                theme::badge_pill(
                                    ui,
                                    &format!("Minecraft {}", inst.mc_version),
                                    p.accent_icon,
                                );
                                let loader_label = match &inst.loader_version {
                                    Some(v) => format!("{} {}", inst.loader.label(), v),
                                    None => inst.loader.label().to_owned(),
                                };
                                theme::badge_pill(ui, &loader_label, p.online);
                            } else if let Some((_, mc_version, loader_display)) = &pack {
                                theme::badge_pill(
                                    ui,
                                    &format!("Minecraft {mc_version}"),
                                    p.accent_icon,
                                );
                                theme::badge_pill(
                                    ui,
                                    &format!("{loader_display} modpack"),
                                    p.online,
                                );
                            } else {
                                match self.profile.mode {
                                    LaunchMode::Offline => {
                                        let flavor =
                                            self.profile.offline.managed_edition.map_or_else(
                                                || {
                                                    if self
                                                        .profile
                                                        .offline
                                                        .version
                                                        .starts_with("fabric")
                                                    {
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
                                        theme::badge_pill(
                                            ui,
                                            &format!(
                                                "Minecraft {}",
                                                self.profile.offline.base_mc_version()
                                            ),
                                            p.accent_icon,
                                        );
                                        theme::badge_pill(ui, flavor, p.online);
                                    }
                                    LaunchMode::Prism => {
                                        let label = if self.profile.is_configured() {
                                            format!("Prism · {}", self.profile.instance.trim())
                                        } else {
                                            "Prism Launcher".to_owned()
                                        };
                                        theme::badge_pill(ui, &label, p.accent_icon);
                                    }
                                    LaunchMode::Microsoft => {
                                        theme::badge_pill(
                                            ui,
                                            "Minecraft 1.21.1 · Microsoft",
                                            p.accent_icon,
                                        );
                                    }
                                }
                            }
                        });
                        ui.add_space(13.0);

                        if let Some(inst) = inst {
                            if !crate::launcher::valid_username(
                                self.profile.offline.username.trim(),
                            ) {
                                ui.label(theme::semibold("Offline username"));
                                ui.add(
                                    TextEdit::singleline(&mut self.profile.offline.username)
                                        .hint_text("Enter your Minecraft name")
                                        .char_limit(16)
                                        .desired_width(220.0),
                                );
                            }
                            let needs_install = inst.needs_install(&self.instances.root);
                            ui.horizontal_wrapped(|ui| {
                                if self.instances.is_busy() {
                                    ui.spinner();
                                    if let Some(prog) = self.instances.progress() {
                                        ui.label(RichText::new(prog.label).color(p.accent_icon));
                                    }
                                } else if needs_install {
                                    if ui.add(primary_button("Install Instance")).clicked() {
                                        self.instances.start_install(&self.runtime, &inst.id);
                                    }
                                } else {
                                    let label = if self.child.is_some() {
                                        "Minecraft is running"
                                    } else {
                                        "Play Minecraft \u{25B6}"
                                    };
                                    if ui
                                        .add_enabled(
                                            self.can_launch(),
                                            primary_button(label).min_size(vec2(170.0, 42.0)),
                                        )
                                        .clicked()
                                    {
                                        self.launch(None);
                                    }
                                }
                                if ui.button("Instance Settings").clicked() {
                                    self.instances.open_edit(&inst.id);
                                }
                                if ui.button("Console").clicked() {
                                    self.navigate(Page::Console);
                                }
                            });
                        } else if pack.is_some() {
                            if !crate::launcher::valid_username(
                                self.profile.offline.username.trim(),
                            ) {
                                ui.label(theme::semibold("Offline username"));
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
                                if ui.button("Console").clicked() {
                                    self.navigate(Page::Console);
                                }
                            });
                        } else if self.profile.mode == LaunchMode::Offline {
                            let enabled = self.child.is_none()
                                && !self.worlds.is_busy()
                                && !self.worlds.is_sharing()
                                && !self.mods.is_busy()
                                && !self.instances.is_busy();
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
                        } else if self.profile.mode == LaunchMode::Microsoft {
                            if ui
                                .add(primary_button("Configure Microsoft account"))
                                .clicked()
                            {
                                self.navigate(Page::Settings);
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
        let detected_port = self.detected_lan_port().map(|(port, _)| port);
        let can_launch = self.can_launch();
        let busy = self.setup.is_busy() || self.mods.is_busy() || self.worlds.is_busy();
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
        if !self.live_invites.is_empty() {
            let p = theme::palette(ui.ctx());
            let mut join_peer = None;
            let mut open_invites = false;
            let join_ready =
                can_launch && !busy && !self.worlds.is_busy() && !self.worlds.is_guest_connected();
            theme::glass_card(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(theme::semibold("Invite box").size(16.0));
                    theme::badge_pill(ui, &format!("{} live", self.live_invites.len()), p.online);
                });
                for invite in self.live_invites.iter().take(3) {
                    ui.horizontal(|ui| {
                        let cursor = if join_ready {
                            egui::CursorIcon::PointingHand
                        } else {
                            egui::CursorIcon::Default
                        };
                        let info_resp = ui
                            .scope_builder(
                                egui::UiBuilder::new().sense(egui::Sense::click()),
                                |ui| {
                                    if ui
                                        .add(
                                            egui::Label::new(theme::semibold(&invite.world))
                                                .truncate()
                                                .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(cursor)
                                        .clicked()
                                        && join_ready
                                    {
                                        join_peer = Some(invite.peer.clone());
                                    }
                                    if ui
                                        .add(
                                            egui::Label::new(
                                                RichText::new(format!("from {}", invite.from_name))
                                                    .color(p.muted)
                                                    .size(11.5),
                                            )
                                            .truncate()
                                            .sense(egui::Sense::click()),
                                        )
                                        .on_hover_cursor(cursor)
                                        .clicked()
                                        && join_ready
                                    {
                                        join_peer = Some(invite.peer.clone());
                                    }
                                },
                            )
                            .response
                            .on_hover_cursor(cursor);
                        if info_resp.clicked() && join_ready {
                            join_peer = Some(invite.peer.clone());
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_enabled(join_ready, Button::new("Join").small())
                                .clicked()
                            {
                                join_peer = Some(invite.peer.clone());
                            }
                        });
                    });
                }
                if rail_button(ui, "Open invites \u{2192}").clicked() {
                    open_invites = true;
                }
            });
            if let Some(peer) = join_peer {
                self.join_live_invite(&peer);
            }
            if open_invites {
                self.navigate(Page::Invites);
            }
            ui.add_space(8.0);
        }
        if self.profile.friends_enabled {
            let p = theme::palette(ui.ctx());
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
                    theme::icon(
                        ui.painter(),
                        rect.center(),
                        theme::Icon::Friends,
                        p.accent_icon,
                    );
                    ui.label(theme::semibold("Friends").size(17.0));
                });
                if let Some((online, requests, contacts)) = snapshot {
                    if contacts.is_empty() {
                        ui.label(RichText::new("Add friends to see them here.").color(p.muted));
                    } else {
                        ui.label(RichText::new(format!("{online} online")).color(p.muted));
                        let mut open_chat = None;
                        let mut invite = None;
                        for friend in contacts.iter().take(5) {
                            ui.horizontal(|ui| {
                                let (dot, _) =
                                    ui.allocate_exact_size(Vec2::splat(9.0), egui::Sense::hover());
                                let color = if friend.presence == friends::model::Presence::Offline
                                {
                                    p.border
                                } else {
                                    p.online
                                };
                                ui.painter().circle_filled(dot.center(), 3.0, color);
                                ui.add(egui::Label::new(&friend.name).truncate());
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let can_invite = self.worlds.is_sharing();
                                    let invite_label = if can_invite
                                        && self.invited_peers.contains_key(&friend.id)
                                    {
                                        "Resend"
                                    } else {
                                        "Invite"
                                    };
                                    if ui
                                        .add_enabled(can_invite, Button::new(invite_label).small())
                                        .on_disabled_hover_text(
                                            "Open a world to LAN and click Share World first.",
                                        )
                                        .clicked()
                                    {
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
                        ui.label(
                            RichText::new(format!("Friend requests · {requests}"))
                                .color(p.accent_icon),
                        );
                    }
                } else {
                    ui.label(RichText::new("Friends unavailable").color(p.muted));
                }
                ui.add_space(4.0);
                if rail_button(ui, "Open friends \u{2192}").clicked() {
                    self.navigate(Page::Friends);
                }
            });
        }
    }
}

fn rail_button(ui: &mut Ui, label: &str) -> egui::Response {
    let p = theme::palette(ui.ctx());
    ui.add_sized(
        [ui.available_width(), 34.0],
        Button::new(label).fill(p.elevated).corner_radius(7),
    )
}

fn format_eta(secs: f64) -> String {
    let total = secs.ceil().max(1.0) as u64;
    if total < 60 {
        format!("~{total}s left")
    } else if total < 3600 {
        format!("~{}m {:02}s left", total / 60, total % 60)
    } else {
        format!("~{}h {:02}m left", total / 3600, (total % 3600) / 60)
    }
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

pub enum WorldAction {
    Play(String),
    Backups(String),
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

    pub fn show(
        &self,
        ui: &mut Ui,
        search: &str,
        can_play: bool,
        backups: &crate::world_backup::WorldBackupManager,
    ) -> Option<WorldAction> {
        let p = theme::palette(ui.ctx());
        ui.heading("Recent worlds");
        ui.add_space(4.0);
        let filter = search.trim().to_lowercase();
        let saves: Vec<_> = self
            .saves
            .iter()
            .filter(|save| filter.is_empty() || save.name.to_lowercase().contains(&filter))
            .collect();

        if saves.is_empty() {
            theme::glass_for(ui.ctx()).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    badge(ui, None);
                    ui.vertical(|ui| {
                        if self.saves.is_empty() {
                            ui.label(theme::semibold("No local worlds yet"));
                            ui.label(
                                RichText::new("Create a single-player world in Minecraft.")
                                    .color(p.muted),
                            );
                        } else {
                            ui.label(RichText::new("No worlds match your search.").color(p.muted));
                        }
                    });
                });
            });
            return None;
        }

        let mut selected: Option<WorldAction> = None;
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
                let backup_count = backups.count_for(&save.name);
                if let Some(action) = cell
                    .push_id(&save.name, |ui| show_save(ui, save, can_play, backup_count))
                    .inner
                {
                    selected = Some(action);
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

fn show_save(ui: &mut Ui, save: &Save, can_play: bool, backup_count: usize) -> Option<WorldAction> {
    let p = theme::palette(ui.ctx());
    theme::glass_for(ui.ctx())
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                badge(ui, save.thumbnail.as_ref());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let control = ui.add_enabled(
                        can_play,
                        Button::new("Play")
                            .fill(p.elevated)
                            .small()
                            .min_size(vec2(44.0, 29.0)),
                    );
                    let play_clicked = control
                        .on_disabled_hover_text("Set up Minecraft or close the active game first.")
                        .clicked();
                    let backup_label = if backup_count > 0 {
                        format!("Backups ({backup_count})")
                    } else {
                        "Backups".to_owned()
                    };
                    let backups_clicked = ui
                        .add(Button::new(backup_label).small().min_size(vec2(56.0, 29.0)))
                        .on_hover_text("Create, restore, or manage zip backups for this world.")
                        .clicked();
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.add(egui::Label::new(theme::semibold(&save.name)).truncate());
                        let date = chrono::DateTime::<chrono::Local>::from(save.modified);
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("Saved {}", date.format("%b %e")))
                                    .small()
                                    .color(p.muted),
                            )
                            .truncate(),
                        );
                    });
                    if play_clicked {
                        Some(WorldAction::Play(save.name.clone()))
                    } else if backups_clicked {
                        Some(WorldAction::Backups(save.name.clone()))
                    } else {
                        None
                    }
                })
                .inner
            })
            .inner
        })
        .inner
}

fn badge(ui: &mut Ui, image: Option<&TextureHandle>) {
    let p = theme::palette(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(46.0, 46.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 9, p.elevated);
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
            p.accent_icon,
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

fn paint_chevron_down(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    painter.line_segment(
        [
            egui::pos2(center.x - 3.5, center.y - 1.5),
            egui::pos2(center.x, center.y + 2.0),
        ],
        Stroke::new(1.5_f32, color),
    );
    painter.line_segment(
        [
            egui::pos2(center.x, center.y + 2.0),
            egui::pos2(center.x + 3.5, center.y - 1.5),
        ],
        Stroke::new(1.5_f32, color),
    );
}
