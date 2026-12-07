//! Visual Installed library: unified Grid/List view for setups (main + modpacks + custom instances).

use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, TextureHandle, Ui, vec2};

use crate::{
    content::Pack,
    instances::{InstanceConfig, InstanceManager},
    launcher::Profile,
    offline, theme,
};

pub enum LibraryAction {
    PlayMain,
    PlayPack(String),
    PlayInstance(String),
    InstallInstance(String),
    EditInstance(String),
    CreateInstance,
}

enum CardKind {
    Main,
    Pack(String),
    Instance { id: String, needs_install: bool },
}

struct Card {
    key: String,
    kind: CardKind,
    title: String,
    version: String,
    loader: String,
    favorite: bool,
    ram_mb: u32,
    saves: PathBuf,
    logs: PathBuf,
    active: bool,
    accent: Color32,
    play_enabled: bool,
}

#[derive(Default)]
pub struct Library;

impl Library {
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        profile: &mut Profile,
        packs: &[Pack],
        instance_mgr: &mut InstanceManager,
        search: &str,
        artwork: Option<&TextureHandle>,
        play_enabled: bool,
    ) -> Option<LibraryAction> {
        let instances: &[InstanceConfig] = &instance_mgr.instances;
        let instance_root = &instance_mgr.root;
        let p = theme::palette(ui.ctx());
        let mut action: Option<LibraryAction> = None;

        ui.horizontal_wrapped(|ui| {
            ui.label(theme::heading("Installed & Instances", 21.0).color(p.text));
            ui.label(
                RichText::new("Isolated worlds, mods, and settings per setup.").color(p.muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(crate::primary_button("+ New Instance")).clicked() {
                    action = Some(LibraryAction::CreateInstance);
                }
                let view_label = if profile.library_grid_view {
                    "List view"
                } else {
                    "Grid view"
                };
                if ui.button(view_label).clicked() {
                    profile.library_grid_view = !profile.library_grid_view;
                }
            });
        });
        ui.add_space(8.0);

        let mut cards: Vec<Card> = Vec::new();
        let base_favorite = profile
            .setups
            .get("main")
            .is_some_and(|prefs| prefs.favorite);
        let main_game = profile
            .offline
            .game_dir()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(crate::paths::minecraft_dir);
        cards.push(Card {
            key: "main".to_owned(),
            kind: CardKind::Main,
            title: "Main Installation".to_owned(),
            version: profile.offline.base_mc_version().into_owned(),
            loader: match profile.offline.managed_edition {
                Some(crate::setup::Edition::Fabric) => "Fabric".to_owned(),
                Some(crate::setup::Edition::Vanilla) | None => "Vanilla".to_owned(),
            },
            favorite: base_favorite,
            ram_mb: profile.offline.ram_mb,
            saves: main_game.join("saves"),
            logs: main_game.join("logs"),
            active: profile.active_pack.is_none() && profile.active_instance.is_none(),
            accent: p.accent,
            play_enabled,
        });

        for inst in instances {
            let needs_install = inst.needs_install(instance_root);
            let game = inst.game_dir(instance_root);
            cards.push(Card {
                key: format!("inst:{}", inst.id),
                kind: CardKind::Instance {
                    id: inst.id.clone(),
                    needs_install,
                },
                title: inst.name.clone(),
                version: inst.mc_version.clone(),
                loader: inst.loader.label().to_owned(),
                favorite: inst.favorite,
                ram_mb: inst.ram_mb.unwrap_or(profile.offline.ram_mb),
                saves: game.join("saves"),
                logs: game.join("logs"),
                active: profile.active_instance.as_deref() == Some(inst.id.as_str()),
                accent: Color32::from_rgb(
                    inst.icon_color[0],
                    inst.icon_color[1],
                    inst.icon_color[2],
                ),
                play_enabled,
            });
        }

        for pack in packs {
            let prefs = profile.setups.get(&pack.id);
            cards.push(Card {
                key: pack.id.clone(),
                kind: CardKind::Pack(pack.id.clone()),
                title: pack.name.clone(),
                version: offline::VANILLA_ID.to_owned(),
                loader: if pack.loader.is_some() {
                    format!("Fabric {}", pack.loader_name())
                } else {
                    "Vanilla".to_owned()
                },
                favorite: prefs.is_some_and(|pr| pr.favorite),
                ram_mb: prefs
                    .and_then(|pr| pr.ram_mb)
                    .unwrap_or_else(offline::default_ram_mb),
                saves: pack.game_dir().join("saves"),
                logs: pack.game_dir().join("logs"),
                active: profile.active_instance.is_none()
                    && profile.active_pack.as_deref() == Some(pack.id.as_str()),
                accent: p.accent_icon,
                play_enabled,
            });
        }

        let needle = search.trim().to_ascii_lowercase();
        if !needle.is_empty() {
            cards.retain(|c| {
                c.title.to_ascii_lowercase().contains(&needle)
                    || c.version.to_ascii_lowercase().contains(&needle)
                    || c.loader.to_ascii_lowercase().contains(&needle)
            });
        }

        cards.sort_by(|a, b| {
            b.favorite
                .cmp(&a.favorite)
                .then_with(|| b.active.cmp(&a.active))
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });

        let mut changed_favorite: Option<(String, bool)> = None;
        let mut changed_ram: Option<(String, u32)> = None;

        if profile.library_grid_view {
            let width = ui.available_width();
            let columns = if width > 740.0 {
                3
            } else if width > 450.0 {
                2
            } else {
                1
            };
            let gap = 12.0;
            let card_width = (width - gap * (columns - 1) as f32) / columns as f32;
            for row in cards.chunks(columns) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for card in row {
                        ui.allocate_ui_with_layout(
                            vec2(card_width, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                library_card_grid(
                                    ui,
                                    card,
                                    artwork,
                                    &mut action,
                                    &mut changed_favorite,
                                    &mut changed_ram,
                                );
                            },
                        );
                    }
                });
                ui.add_space(gap);
            }
        } else {
            for card in &cards {
                library_card_list(
                    ui,
                    card,
                    &mut action,
                    &mut changed_favorite,
                    &mut changed_ram,
                );
                ui.add_space(6.0);
            }
        }

        if let Some((key, favorite)) = changed_favorite {
            if let Some(inst_id) = key.strip_prefix("inst:") {
                instance_mgr.toggle_favorite(inst_id);
            } else {
                profile.setups.entry(key).or_default().favorite = favorite;
            }
        }
        if let Some((key, ram)) = changed_ram {
            if let Some(inst_id) = key.strip_prefix("inst:") {
                instance_mgr.update_ram(inst_id, ram);
            } else {
                if key == "main" {
                    profile.offline.ram_mb = ram;
                }
                profile.setups.entry(key).or_default().ram_mb = Some(ram);
            }
        }
        action
    }
}

fn library_card_grid(
    ui: &mut Ui,
    card: &Card,
    artwork: Option<&TextureHandle>,
    action: &mut Option<LibraryAction>,
    favorite: &mut Option<(String, bool)>,
    ram: &mut Option<(String, u32)>,
) {
    let p = theme::palette(ui.ctx());
    let mut is_favorite = card.favorite;
    let mut mb = card.ram_mb;
    theme::interactive_card(ui, &card.key, card.active, |ui| {
        let inner_w = ui.available_width().max(120.0);
        ui.set_width(inner_w);
        ui.spacing_mut().item_spacing.y = 5.0;

        let height = 72.0;
        let (rect, _) = ui.allocate_exact_size(vec2(inner_w, height), egui::Sense::hover());
        ui.painter().rect_filled(
            rect,
            theme::CARD_RADIUS - 1,
            p.elevated.lerp_to_gamma(card.accent, 0.25),
        );
        if let Some(art) = artwork {
            let ratio = art.aspect_ratio();
            let target = rect.width() / rect.height();
            let uv = if ratio > target {
                let w = target / ratio;
                egui::Rect::from_min_max(
                    egui::pos2((1.0 - w) * 0.5, 0.0),
                    egui::pos2((1.0 + w) * 0.5, 1.0),
                )
            } else {
                let h = ratio / target;
                egui::Rect::from_min_max(
                    egui::pos2(0.0, (1.0 - h) * 0.5),
                    egui::pos2(1.0, (1.0 + h) * 0.5),
                )
            };
            egui::Image::from_texture(art)
                .uv(uv)
                .corner_radius(theme::CARD_RADIUS - 1)
                .tint(if p.is_light {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 210)
                } else {
                    Color32::from_rgba_unmultiplied(220, 230, 255, 185)
                })
                .paint_at(ui, rect);
        } else {
            theme::icon(ui.painter(), rect.center(), theme::Icon::Cube, card.accent);
        }

        ui.horizontal(|ui| {
            ui.add(
                egui::Label::new(theme::semibold(&card.title).size(16.5).color(p.text)).truncate(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(if is_favorite { "\u{2605}" } else { "\u{2606}" })
                    .on_hover_text("Favorite this setup")
                    .clicked()
                {
                    is_favorite = !is_favorite;
                    *favorite = Some((card.key.clone(), is_favorite));
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            theme::badge_pill(ui, &card.version, p.accent_icon);
            theme::badge_pill(ui, &card.loader, p.muted);
        });

        ui.add_space(2.0);
        crate::first_run::render_ram_slider_compact(ui, &mut mb);
        if mb != card.ram_mb {
            *ram = Some((card.key.clone(), mb));
        }

        ui.horizontal_wrapped(|ui| {
            match &card.kind {
                CardKind::Main => {
                    if ui
                        .add_enabled(card.play_enabled, crate::primary_button("Play"))
                        .clicked()
                    {
                        *action = Some(LibraryAction::PlayMain);
                    }
                }
                CardKind::Pack(id) => {
                    if ui
                        .add_enabled(card.play_enabled, crate::primary_button("Play"))
                        .clicked()
                    {
                        *action = Some(LibraryAction::PlayPack(id.clone()));
                    }
                }
                CardKind::Instance { id, needs_install } => {
                    let label = if *needs_install { "Install" } else { "Play" };
                    if ui
                        .add_enabled(card.play_enabled, crate::primary_button(label))
                        .clicked()
                    {
                        *action = Some(if *needs_install {
                            LibraryAction::InstallInstance(id.clone())
                        } else {
                            LibraryAction::PlayInstance(id.clone())
                        });
                    }
                    if ui.button("Edit").clicked() {
                        *action = Some(LibraryAction::EditInstance(id.clone()));
                    }
                }
            }
            if ui
                .button("Saves")
                .on_hover_text("Open this setup's saves")
                .clicked()
            {
                crate::open_folder(&card.saves);
            }
            if ui
                .button("Logs")
                .on_hover_text("Open this setup's game log")
                .clicked()
            {
                crate::open_folder(&card.logs);
            }
        });
    });
}

fn library_card_list(
    ui: &mut Ui,
    card: &Card,
    action: &mut Option<LibraryAction>,
    favorite: &mut Option<(String, bool)>,
    ram: &mut Option<(String, u32)>,
) {
    let p = theme::palette(ui.ctx());
    let _ = ram;
    theme::interactive_card(ui, &card.key, card.active, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(30.0, 30.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(dot, 8, card.accent.gamma_multiply(0.25));
            theme::icon(ui.painter(), dot.center(), theme::Icon::Cube, card.accent);

            ui.vertical(|ui| {
                ui.label(theme::semibold(&card.title).size(16.0).color(p.text));
                ui.horizontal(|ui| {
                    theme::badge_pill(ui, &card.version, p.accent_icon);
                    theme::badge_pill(ui, &card.loader, p.muted);
                    ui.label(
                        RichText::new(offline::format_ram_gb(card.ram_mb))
                            .color(p.muted)
                            .small(),
                    );
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                match &card.kind {
                    CardKind::Main => {
                        if ui
                            .add_enabled(card.play_enabled, crate::primary_button("Play"))
                            .clicked()
                        {
                            *action = Some(LibraryAction::PlayMain);
                        }
                    }
                    CardKind::Pack(id) => {
                        if ui
                            .add_enabled(card.play_enabled, crate::primary_button("Play"))
                            .clicked()
                        {
                            *action = Some(LibraryAction::PlayPack(id.clone()));
                        }
                    }
                    CardKind::Instance { id, needs_install } => {
                        let label = if *needs_install { "Install" } else { "Play" };
                        if ui
                            .add_enabled(card.play_enabled, crate::primary_button(label))
                            .clicked()
                        {
                            *action = Some(if *needs_install {
                                LibraryAction::InstallInstance(id.clone())
                            } else {
                                LibraryAction::PlayInstance(id.clone())
                            });
                        }
                        if ui.button("Edit").clicked() {
                            *action = Some(LibraryAction::EditInstance(id.clone()));
                        }
                    }
                }
                if ui.button("Saves").clicked() {
                    crate::open_folder(&card.saves);
                }
                if ui.button("Logs").clicked() {
                    crate::open_folder(&card.logs);
                }
                if ui
                    .button(if card.favorite {
                        "\u{2605}"
                    } else {
                        "\u{2606}"
                    })
                    .clicked()
                {
                    *favorite = Some((card.key.clone(), !card.favorite));
                }
            });
        });
    });
}
