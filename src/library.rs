//! Visual Installed library: one card per setup (base + modpacks).
//!
//! Cards show artwork, Minecraft version, loader and a Play button, plus a
//! favorite star, per-setup RAM and shortcuts to saves and logs. Everything
//! here is UI state; worlds, mods and settings stay in their isolated folders.

use eframe::egui::{self, RichText, TextureHandle, Ui, vec2};

use crate::{MUTED, content::Pack, launcher::Profile, offline, theme};

struct Card {
    id: String,
    title: String,
    version: String,
    loader: String,
    favorite: bool,
    ram_mb: u32,
    saves: std::path::PathBuf,
    logs: std::path::PathBuf,
    active: bool,
    play_enabled: bool,
}

#[derive(Default)]
pub struct Library;

impl Library {
    /// Render the library. `on_play` receives `None` for the base setup and a
    /// pack id for an isolated modpack setup.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        profile: &mut Profile,
        packs: &[Pack],
        artwork: Option<&TextureHandle>,
        play_enabled: bool,
    ) -> Option<Option<String>> {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Installed").size(22.0).strong());
            ui.label(
                RichText::new("Each setup keeps its own worlds, mods and settings.").color(MUTED),
            );
        });
        ui.add_space(8.0);

        let mut cards: Vec<Card> = Vec::new();
        let base_favorite = profile
            .setups
            .get("main")
            .is_some_and(|prefs| prefs.favorite);
        cards.push(Card {
            id: "main".to_owned(),
            title: "Minecraft 1.21.1".to_owned(),
            version: profile.offline.version.clone(),
            loader: match profile.offline.managed_edition {
                Some(crate::setup::Edition::Fabric) => "Fabric".to_owned(),
                Some(crate::setup::Edition::Vanilla) | None => "Vanilla".to_owned(),
            },
            favorite: base_favorite,
            ram_mb: profile
                .setups
                .get("main")
                .and_then(|prefs| prefs.ram_mb)
                .unwrap_or(profile.offline.ram_mb),
            saves: std::path::PathBuf::from(&profile.offline.game_directory).join("saves"),
            logs: std::path::PathBuf::from(&profile.offline.game_directory).join("logs"),
            active: profile.active_pack.is_none(),
            play_enabled,
        });
        for pack in packs {
            let prefs = profile.setups.get(&pack.id);
            cards.push(Card {
                id: pack.id.clone(),
                title: pack.name.clone(),
                version: "1.21.1".to_owned(),
                loader: pack.loader_name().to_owned(),
                favorite: prefs.is_some_and(|p| p.favorite),
                ram_mb: prefs
                    .and_then(|p| p.ram_mb)
                    .unwrap_or_else(offline::default_ram_mb),
                saves: pack.game_dir().join("saves"),
                logs: pack.game_dir().join("logs"),
                active: profile.active_pack.as_deref() == Some(pack.id.as_str()),
                play_enabled,
            });
        }
        cards.sort_by(|a, b| {
            b.favorite
                .cmp(&a.favorite)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });

        let width = ui.available_width();
        let columns = if width > 720.0 {
            3
        } else if width > 440.0 {
            2
        } else {
            1
        };
        let gap = 12.0;
        let card_width = (width - gap * (columns - 1) as f32) / columns as f32;
        let mut changed_favorite: Option<(String, bool)> = None;
        let mut changed_ram: Option<(String, u32)> = None;
        let mut play: Option<Option<String>> = None;
        for row in cards.chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for card in row {
                    ui.allocate_ui_with_layout(
                        vec2(card_width, 0.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            library_card(
                                ui,
                                card,
                                card_width,
                                artwork,
                                &mut play,
                                &mut changed_favorite,
                                &mut changed_ram,
                            );
                        },
                    );
                }
            });
            ui.add_space(gap);
        }

        if let Some((id, favorite)) = changed_favorite {
            profile.setups.entry(id).or_default().favorite = favorite;
        }
        if let Some((id, ram)) = changed_ram {
            if id == "main" {
                profile.offline.ram_mb = ram;
            } else {
                profile.setups.entry(id).or_default().ram_mb = Some(ram);
            }
        }
        play
    }
}

fn library_card(
    ui: &mut Ui,
    card: &Card,
    width: f32,
    artwork: Option<&TextureHandle>,
    play: &mut Option<Option<String>>,
    favorite: &mut Option<(String, bool)>,
    ram: &mut Option<(String, u32)>,
) {
    let id = card.id.clone();
    let mut is_favorite = card.favorite;
    let mut mb = card.ram_mb;
    theme::glass().show(ui, |ui| {
        ui.set_width(width - 2.0);
        ui.spacing_mut().item_spacing.y = 4.0;

        // Artwork strip: shared Nebula artwork, tinted per setup.
        let height = 92.0;
        let (rect, _) = ui.allocate_exact_size(vec2(width - 2.0, height), egui::Sense::hover());
        let tint = theme::ACCENT_VIOLET.lerp_to_gamma(theme::ACCENT_ICON, 0.45_f32);
        ui.painter()
            .rect_filled(rect, theme::CARD_RADIUS - 1, tint.gamma_multiply(0.45_f32));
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
                .paint_at(ui, rect);
        } else {
            let center = rect.center();
            theme::icon(ui.painter(), center, theme::Icon::Cube, theme::ACCENT_ICON);
        }
        if card.active {
            ui.painter().rect_stroke(
                rect.expand(1.0_f32),
                theme::CARD_RADIUS,
                egui::Stroke::new(2.0_f32, theme::ACCENT_ICON),
                egui::StrokeKind::Inside,
            );
        }

        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(&card.title).strong().size(17.0)).truncate());
            if ui
                .button(if is_favorite { "\u{2605}" } else { "\u{2606}" })
                .on_hover_text("Favorite this setup")
                .clicked()
            {
                is_favorite = !is_favorite;
                *favorite = Some((id.clone(), is_favorite));
            }
        });
        ui.label(RichText::new(format!("{} · {}", card.version, card.loader)).color(MUTED));

        ui.add_space(2.0);
        ui.label(RichText::new("RAM").color(MUTED).size(12.0));
        crate::first_run::render_ram_slider(ui, &mut mb);
        if mb != card.ram_mb {
            *ram = Some((id.clone(), mb));
        }

        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(card.play_enabled, crate::primary_button("Play"))
                .clicked()
            {
                *play = Some(if card.id == "main" {
                    None
                } else {
                    Some(card.id.clone())
                });
            }
            if ui
                .button("Saves")
                .on_hover_text("Open this setup's saves")
                .clicked()
            {
                open_folder(&card.saves);
            }
            if ui
                .button("Logs")
                .on_hover_text("Open this setup's game log")
                .clicked()
            {
                open_folder(&card.logs);
            }
        });
    });
}

fn open_folder(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    let program = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(path).spawn();
}
