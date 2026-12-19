use std::sync::atomic::{AtomicU32, Ordering};

use eframe::egui::{
    self, Color32, Context, FontFamily, FontId, Frame, Margin, Painter, Pos2, Rect, RichText,
    Stroke, pos2, vec2,
};
use serde::{Deserialize, Serialize};

static LIVE_ACCENT: AtomicU32 = AtomicU32::new(0);
static LIVE_BORDER_GLOW: AtomicU32 = AtomicU32::new(0);

fn pack_rgb(c: Color32) -> u32 {
    0xFF00_0000 | ((c.r() as u32) << 16) | ((c.g() as u32) << 8) | (c.b() as u32)
}

fn unpack_rgb(v: u32, fallback: Color32) -> Color32 {
    if v == 0 {
        fallback
    } else {
        Color32::from_rgb(
            ((v >> 16) & 0xFF) as u8,
            ((v >> 8) & 0xFF) as u8,
            (v & 0xFF) as u8,
        )
    }
}

pub fn live_accent() -> Color32 {
    unpack_rgb(LIVE_ACCENT.load(Ordering::Relaxed), ACCENT)
}

pub fn live_border_glow() -> Color32 {
    unpack_rgb(LIVE_BORDER_GLOW.load(Ordering::Relaxed), GLASS_BORDER_GLOW)
}

/// Default midnight-blue panel palette.
pub const PANEL_BASE: Color32 = Color32::from_rgb(16, 29, 48);
pub const GLASS: Color32 = PANEL_BASE;
pub const GLASS_ELEVATED: Color32 = Color32::from_rgb(22, 41, 68);
pub const GLASS_BORDER: Color32 = Color32::from_rgb(42, 64, 91);
pub const GLASS_BORDER_GLOW: Color32 = Color32::from_rgb(86, 152, 208);
/// Blue fill for primary actions with white labels.
pub const ACCENT: Color32 = Color32::from_rgb(35, 101, 176);
/// Ice-blue icons, links and active-state marks.
pub const ACCENT_ICON: Color32 = Color32::from_rgb(124, 200, 255);
pub const TEXT: Color32 = Color32::from_rgb(243, 248, 255);
pub const MUTED: Color32 = Color32::from_rgb(169, 190, 216);
pub const ERROR: Color32 = Color32::from_rgb(255, 150, 172);

pub const SPACING: f32 = 8.0;
/// Card corner radius 16px.
pub const CARD_RADIUS: u8 = 16;
/// Text scale multiplier (~12% larger type for clean readability).
pub const TEXT_SCALE: f32 = 1.12;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum ThemePreset {
    #[default]
    Midnight,
    Oled,
    Light,
}

impl ThemePreset {
    pub const ALL: [Self; 3] = [Self::Midnight, Self::Oled, Self::Light];

    pub fn label(self) -> &'static str {
        match self {
            Self::Midnight => "Nebula Midnight",
            Self::Oled => "Deep Space OLED",
            Self::Light => "Daylight Slate",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum AccentPreset {
    #[default]
    NebulaBlue,
    CosmicViolet,
    AuroraGreen,
    SolarAmber,
    CrimsonRose,
    Custom([u8; 3]),
}

impl AccentPreset {
    pub const PRESETS: [Self; 5] = [
        Self::NebulaBlue,
        Self::CosmicViolet,
        Self::AuroraGreen,
        Self::SolarAmber,
        Self::CrimsonRose,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NebulaBlue => "Nebula Blue",
            Self::CosmicViolet => "Cosmic Violet",
            Self::AuroraGreen => "Aurora Emerald",
            Self::SolarAmber => "Solar Amber",
            Self::CrimsonRose => "Crimson Nova",
            Self::Custom(_) => "Custom",
        }
    }

    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::NebulaBlue => [37, 108, 204],
            Self::CosmicViolet => [118, 74, 224],
            Self::AuroraGreen => [16, 148, 106],
            Self::SolarAmber => [196, 118, 16],
            Self::CrimsonRose => [204, 52, 86],
            Self::Custom(rgb) => rgb,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub background: Color32,
    pub sidebar: Color32,
    pub panel: Color32,
    pub elevated: Color32,
    pub border: Color32,
    pub border_glow: Color32,
    pub accent: Color32,
    pub accent_icon: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub error: Color32,
    pub warn: Color32,
    pub online: Color32,
    pub is_light: bool,
}

impl Default for Palette {
    fn default() -> Self {
        Self::from_presets(ThemePreset::Midnight, AccentPreset::NebulaBlue)
    }
}

impl Palette {
    pub fn from_presets(preset: ThemePreset, accent: AccentPreset) -> Self {
        let [ar, ag, ab] = accent.rgb();
        let base_accent = Color32::from_rgb(ar, ag, ab);
        let is_light = preset == ThemePreset::Light;
        // Darken custom bright accents slightly on button fills so white label stays legible.
        let button_accent = if luminance(ar, ag, ab) > 0.42 {
            Color32::from_rgb(
                (ar as f32 * 0.68) as u8,
                (ag as f32 * 0.68) as u8,
                (ab as f32 * 0.68) as u8,
            )
        } else {
            base_accent
        };
        let accent_icon = if is_light {
            // Deepen slightly on light backgrounds for strong contrast.
            Color32::from_rgb(
                (ar as f32 * 0.78) as u8,
                (ag as f32 * 0.78) as u8,
                (ab as f32 * 0.78) as u8,
            )
        } else {
            Color32::from_rgb(
                ar.saturating_add(((255 - ar) as f32 * 0.48) as u8),
                ag.saturating_add(((255 - ag) as f32 * 0.48) as u8),
                ab.saturating_add(((255 - ab) as f32 * 0.48) as u8),
            )
        };
        let border_glow = accent_icon.lerp_to_gamma(base_accent, 0.45);

        match preset {
            ThemePreset::Midnight => Self {
                background: Color32::from_rgb(8, 15, 30),
                sidebar: Color32::from_rgb(6, 12, 24),
                panel: Color32::from_rgb(16, 29, 48),
                elevated: Color32::from_rgb(22, 41, 68),
                border: Color32::from_rgb(42, 64, 91),
                border_glow,
                accent: button_accent,
                accent_icon,
                text: Color32::from_rgb(243, 248, 255),
                muted: Color32::from_rgb(169, 190, 216),
                error: Color32::from_rgb(255, 140, 164),
                warn: Color32::from_rgb(252, 211, 77),
                online: Color32::from_rgb(111, 220, 180),
                is_light: false,
            },
            ThemePreset::Oled => Self {
                background: Color32::from_rgb(3, 4, 7),
                sidebar: Color32::from_rgb(0, 0, 0),
                panel: Color32::from_rgb(11, 13, 20),
                elevated: Color32::from_rgb(19, 23, 35),
                border: Color32::from_rgb(34, 41, 58),
                border_glow,
                accent: button_accent,
                accent_icon,
                text: Color32::from_rgb(244, 247, 255),
                muted: Color32::from_rgb(154, 168, 192),
                error: Color32::from_rgb(255, 134, 158),
                warn: Color32::from_rgb(252, 211, 77),
                online: Color32::from_rgb(104, 224, 178),
                is_light: false,
            },
            ThemePreset::Light => Self {
                background: Color32::from_rgb(243, 246, 251),
                sidebar: Color32::from_rgb(233, 238, 247),
                panel: Color32::from_rgb(255, 255, 255),
                elevated: Color32::from_rgb(226, 233, 245),
                border: Color32::from_rgb(200, 210, 226),
                border_glow,
                accent: button_accent,
                accent_icon,
                text: Color32::from_rgb(17, 24, 39),
                muted: Color32::from_rgb(82, 96, 118),
                error: Color32::from_rgb(198, 32, 68),
                warn: Color32::from_rgb(180, 83, 9),
                online: Color32::from_rgb(13, 148, 104),
                is_light: true,
            },
        }
    }
}

fn luminance(r: u8, g: u8, b: u8) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

fn palette_id() -> egui::Id {
    egui::Id::new("nebula_live_palette")
}

fn visuals_key_id() -> egui::Id {
    egui::Id::new("nebula_visuals_key")
}

/// Get the active live palette from `egui::Context`.
pub fn palette(ctx: &Context) -> Palette {
    ctx.data(|d| d.get_temp::<Palette>(palette_id()))
        .unwrap_or_default()
}

/// Apply theme visuals + animations and store live palette on `ctx`.
/// Skips rebuilding `egui::Visuals` when preset, accent, and motion setting are unchanged.
pub fn apply_visuals(
    ctx: &Context,
    preset: ThemePreset,
    accent: AccentPreset,
    reduce_motion: bool,
) {
    let key = (preset, accent, reduce_motion);
    if ctx.data(|d| d.get_temp::<(ThemePreset, AccentPreset, bool)>(visuals_key_id())) == Some(key)
    {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(visuals_key_id(), key));
    let p = Palette::from_presets(preset, accent);
    LIVE_ACCENT.store(pack_rgb(p.accent), Ordering::Relaxed);
    LIVE_BORDER_GLOW.store(pack_rgb(p.border_glow), Ordering::Relaxed);
    ctx.data_mut(|d| d.insert_temp(palette_id(), p));
    let mut visuals = if p.is_light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    visuals.override_text_color = Some(p.text);
    visuals.selection.bg_fill = p.accent;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.slider_trailing_fill = true;
    visuals.widgets.inactive.bg_fill = p.elevated;
    visuals.widgets.inactive.weak_bg_fill = p.panel;
    visuals.widgets.hovered.bg_fill = p.elevated;
    visuals.widgets.hovered.weak_bg_fill = p.elevated;
    visuals.widgets.active.bg_fill = p.elevated;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2_f32, p.accent_icon);
    visuals.widgets.open.bg_fill = p.elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(9);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(9);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(9);
    visuals.widgets.open.corner_radius = egui::CornerRadius::same(9);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.hyperlink_color = p.accent_icon;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.2_f32, p.accent_icon);
    visuals.window_fill = p.panel;
    visuals.panel_fill = p.background;
    visuals.faint_bg_color = p.elevated;
    visuals.window_stroke = Stroke::new(1.0_f32, p.border);
    visuals.extreme_bg_color = p.sidebar;
    ctx.set_visuals(visuals);
    ctx.global_style_mut(|style| {
        style.animation_time = if reduce_motion { 0.0 } else { 0.20 };
    });
}

pub fn glass() -> Frame {
    Frame::new()
        .fill(GLASS)
        .stroke(Stroke::new(1.0_f32, GLASS_BORDER))
        .corner_radius(CARD_RADIUS)
        .inner_margin(Margin::same(16))
}

pub fn glass_for(ctx: &Context) -> Frame {
    let p = palette(ctx);
    Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CARD_RADIUS)
        .inner_margin(Margin::same(16))
}

fn paint_card_specular(painter: &Painter, rect: Rect, is_light: bool) {
    let sheen = if is_light {
        Color32::from_white_alpha(120)
    } else {
        Color32::from_white_alpha(20)
    };
    let inset = CARD_RADIUS as f32;
    if rect.width() > inset * 2.4 {
        painter.line_segment(
            [
                pos2(rect.left() + inset, rect.top() + 0.8),
                pos2(rect.right() - inset, rect.top() + 0.8),
            ],
            Stroke::new(1.0_f32, sheen),
        );
    }
}

pub fn glass_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let p = palette(ui.ctx());
    let resp = glass_for(ui.ctx()).show(ui, add_contents).response;
    paint_card_specular(ui.painter(), resp.rect, p.is_light);
}

/// Interactive card with subtle hover tonal elevation and border glow animation.
pub fn interactive_card(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    active: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let p = palette(ui.ctx());
    let persist_id = ui.make_persistent_id(id);
    let prev_glow = ui.ctx().animate_bool_with_time(
        persist_id,
        active
            || ui
                .ctx()
                .data(|d| d.get_temp::<bool>(persist_id.with("h")).unwrap_or(false)),
        ui.style().animation_time.max(0.001),
    );
    let fill = if active {
        p.panel.lerp_to_gamma(p.elevated, 0.35)
    } else if prev_glow > 0.01 {
        p.panel.lerp_to_gamma(p.elevated, 0.28 * prev_glow)
    } else {
        p.panel
    };
    let frame = Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CARD_RADIUS)
        .inner_margin(Margin::same(16));
    let resp = frame.show(ui, add_contents).response;
    let hovered = resp.hovered();
    ui.ctx()
        .data_mut(|d| d.insert_temp(persist_id.with("h"), hovered));
    paint_card_specular(ui.painter(), resp.rect, p.is_light);
    if prev_glow > 0.01 || hovered || active {
        let glow_t = if active { 1.0 } else { prev_glow };
        let color = if active {
            p.accent_icon
        } else {
            p.border.lerp_to_gamma(p.border_glow, glow_t)
        };
        let stroke_w = if active { 1.6 } else { 1.0 + 0.45 * glow_t };
        ui.painter().rect_stroke(
            resp.rect,
            CARD_RADIUS,
            Stroke::new(stroke_w, color),
            egui::StrokeKind::Inside,
        );
    }
    resp
}

pub fn semibold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name("semibold".into()))
}

pub fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name("bold".into()))
}

pub fn medium(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name("medium".into()))
}

pub fn heading(text: impl Into<String>, size: f32) -> RichText {
    bold(text).size(size)
}

pub fn badge_pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    Frame::new()
        .fill(color.gamma_multiply(0.18))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.45)))
        .corner_radius(255)
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(medium(label).size(11.5).color(color));
        });
}

#[derive(Clone, Copy)]
pub enum Icon {
    Play,
    Mods,
    Worlds,
    Invites,
    Friends,
    Settings,
    Search,
    Cube,
    Console,
}

pub fn icon(painter: &Painter, center: Pos2, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color);
    let point = |x, y| center + vec2(x, y);
    let line = |coordinates: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            coordinates.iter().map(|&(x, y)| point(x, y)).collect(),
            stroke,
        ));
    };
    match icon {
        Icon::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![point(-4.0, -6.0), point(6.0, 0.0), point(-4.0, 6.0)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Mods => {
            line(&[
                (-7.0, -4.0),
                (-1.0, -7.0),
                (6.0, -4.0),
                (0.0, -1.0),
                (-7.0, -4.0),
            ]);
            line(&[(-7.0, 0.0), (0.0, 3.0), (6.0, 0.0)]);
            line(&[(-7.0, 4.0), (0.0, 7.0), (6.0, 4.0)]);
        }
        Icon::Worlds => {
            line(&[
                (0.0, -7.0),
                (6.5, -3.5),
                (6.5, 3.5),
                (0.0, 7.0),
                (-6.5, 3.5),
                (-6.5, -3.5),
                (0.0, -7.0),
            ]);
            line(&[(-6.5, -3.5), (0.0, 0.0), (6.5, -3.5)]);
            line(&[(0.0, 0.0), (0.0, 7.0)]);
        }
        Icon::Invites => {
            painter.rect_stroke(
                Rect::from_center_size(center, vec2(14.0, 10.0)),
                2.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            line(&[(-6.5, -4.0), (0.0, 1.0), (6.5, -4.0)]);
        }
        Icon::Friends => {
            painter.circle_stroke(point(-2.0, -3.5), 2.7, stroke);
            painter.circle_stroke(point(5.3, -2.6), 1.9, stroke);
            line(&[
                (-7.0, 6.0),
                (-7.0, 4.0),
                (-4.0, 1.6),
                (0.0, 1.6),
                (3.0, 4.0),
                (3.0, 6.0),
            ]);
            line(&[(4.5, 2.1), (7.2, 2.7), (8.0, 4.5), (8.0, 5.8)]);
        }
        Icon::Settings => {
            painter.circle_stroke(center, 2.6, stroke);
            let teeth = (0..=24)
                .map(|i| {
                    let angle = i as f32 * std::f32::consts::TAU / 24.0;
                    let radius = if i % 3 == 0 { 7.4 } else { 6.0 };
                    point(angle.cos() * radius, angle.sin() * radius)
                })
                .collect();
            painter.add(egui::Shape::line(teeth, stroke));
        }
        Icon::Search => {
            painter.circle_stroke(point(-1.5, -1.5), 4.6, stroke);
            line(&[(2.0, 2.0), (6.0, 6.0)]);
        }
        Icon::Cube => {
            line(&[
                (-6.0, -3.0),
                (0.0, -6.0),
                (6.0, -3.0),
                (0.0, 0.0),
                (-6.0, -3.0),
            ]);
            line(&[(-6.0, -3.0), (-6.0, 3.0), (0.0, 6.0), (0.0, 0.0)]);
            line(&[(6.0, -3.0), (6.0, 3.0), (0.0, 6.0)]);
            line(&[(-6.0, 3.0), (0.0, 0.0), (6.0, 3.0)]);
        }
        Icon::Console => {
            painter.rect_stroke(
                Rect::from_center_size(center, vec2(14.0, 11.0)),
                2.5,
                stroke,
                egui::StrokeKind::Middle,
            );
            line(&[(-4.0, -2.0), (-1.5, 0.5), (-4.0, 3.0)]);
            line(&[(0.5, 3.0), (4.5, 3.0)]);
        }
    }
}

pub fn mark(painter: &Painter, rect: Rect) {
    mark_with_palette(painter, rect, Palette::default());
}

/// Layered vector nebula & space emblem matching `assets/app-icon.svg`.
pub fn mark_with_palette(painter: &Painter, rect: Rect, p: Palette) {
    let center = rect.center();
    let s = rect.width().min(rect.height()) / 28.0;
    let r_corner = (8.5 * s).clamp(5.0, 12.0);
    let bg = if p.is_light {
        Color32::from_rgb(13, 18, 38)
    } else {
        p.background
            .lerp_to_gamma(Color32::from_rgb(12, 16, 36), 0.7)
    };
    let violet = Color32::from_rgb(168, 85, 247);
    let cyan = Color32::from_rgb(56, 189, 248);

    // Tile base + subtle nebula rim
    painter.rect_filled(rect, r_corner, bg);
    painter.rect_stroke(
        rect,
        r_corner,
        Stroke::new(1.0_f32, p.accent_icon.gamma_multiply(0.35)),
        egui::StrokeKind::Inside,
    );

    // Soft ambient nebula cloud glows
    painter.circle_filled(
        center + vec2(-5.5 * s, -5.0 * s),
        9.0 * s,
        cyan.gamma_multiply(0.18),
    );
    painter.circle_filled(
        center + vec2(5.5 * s, 5.5 * s),
        9.0 * s,
        violet.gamma_multiply(0.22),
    );

    // Tilted glowing accretion orbit (rotated ellipse)
    let angle = -0.42_f32; // ~ -24 deg
    let (sa, ca) = angle.sin_cos();
    let rx = 10.6 * s;
    let ry = 3.5 * s;
    let ring_pts = |start: usize, end: usize| -> Vec<Pos2> {
        (start..=end)
            .map(|i| {
                let t = (i as f32 / 24.0) * std::f32::consts::TAU;
                let ex = t.cos() * rx;
                let ey = t.sin() * ry;
                pos2(center.x + ex * ca - ey * sa, center.y + ex * sa + ey * ca)
            })
            .collect()
    };

    // Back half of ring
    let back = ring_pts(12, 24);
    painter.add(egui::Shape::line(
        back.clone(),
        Stroke::new(2.6 * s, cyan.gamma_multiply(0.32)),
    ));
    painter.add(egui::Shape::line(
        back,
        Stroke::new(1.3 * s, cyan.lerp_to_gamma(violet, 0.35)),
    ));

    // Shadowed cosmic core / planet + crescent rim
    let core_r = 5.6 * s;
    painter.circle_filled(center, core_r, Color32::from_rgb(10, 13, 30));
    painter.circle_filled(
        center + vec2(-1.4 * s, -1.5 * s),
        core_r * 0.62,
        Color32::from_rgb(50, 52, 128).gamma_multiply(0.65),
    );
    painter.circle_stroke(
        center,
        core_r,
        Stroke::new(1.0 * s, p.accent_icon.gamma_multiply(0.6)),
    );

    // Front half of ring (passes in front of planet)
    let front = ring_pts(0, 12);
    painter.add(egui::Shape::line(
        front.clone(),
        Stroke::new(2.8 * s, violet.gamma_multiply(0.34)),
    ));
    painter.add(egui::Shape::line(
        front,
        Stroke::new(
            1.4 * s,
            cyan.lerp_to_gamma(Color32::from_rgb(244, 114, 182), 0.55),
        ),
    ));

    // Central pulsar star sparkle
    let star_r = 2.6 * s;
    painter.line_segment(
        [center + vec2(0.0, -star_r), center + vec2(0.0, star_r)],
        Stroke::new(1.15 * s, Color32::WHITE),
    );
    painter.line_segment(
        [center + vec2(-star_r, 0.0), center + vec2(star_r, 0.0)],
        Stroke::new(1.15 * s, Color32::WHITE),
    );
    painter.circle_filled(center, 1.1 * s, Color32::WHITE);

    // Signature upper-right star glint
    let glint = center + vec2(7.6 * s, -7.2 * s);
    painter.circle_filled(glint, 1.25 * s, Color32::from_rgb(240, 249, 255));
}

/// Embedded fonts (compiled into the binary; no OS font dependency).
/// Proportional: Inter Regular/Medium/SemiBold/Bold (SIL OFL 1.1).
/// Monospace: JetBrains Mono Regular/Medium/Bold (SIL OFL 1.1).
/// Emoji fallbacks appended; egui's built-ins remain as final fallback.
pub const PROPORTIONAL_FONT: &str = "nebula-inter";
pub const MONOSPACE_FONT: &str = "nebula-jetbrains-mono";

static FONT_INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
static FONT_INTER_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Inter-Medium.ttf");
static FONT_INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
static FONT_INTER_BOLD: &[u8] = include_bytes!("../assets/fonts/Inter-Bold.ttf");
static FONT_JETBRAINS_MONO: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf");
static FONT_JETBRAINS_MONO_BOLD: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf");
static FONT_NOTO_EMOJI: &[u8] = include_bytes!("../assets/fonts/NotoEmoji-Regular.ttf");
static FONT_EMOJI_ICONS: &[u8] = include_bytes!("../assets/fonts/emoji-icon-font.ttf");

/// Install embedded fonts. Keeps egui's built-ins as a fallback. OS text
/// scaling (`pixels_per_point` / HiDPI zoom) is left untouched, and fonts are
/// rasterized at the current scale factor by egui.
pub fn install_fonts(ctx: &Context) {
    let key = egui::Id::new("nebula_fonts_done");
    if ctx.data(|d| d.get_temp::<bool>(key).unwrap_or(false)) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(key, true));
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        (PROPORTIONAL_FONT, FONT_INTER),
        ("nebula-inter-medium", FONT_INTER_MEDIUM),
        ("nebula-inter-semibold", FONT_INTER_SEMIBOLD),
        ("nebula-inter-bold", FONT_INTER_BOLD),
        (MONOSPACE_FONT, FONT_JETBRAINS_MONO),
        ("nebula-jetbrains-mono-bold", FONT_JETBRAINS_MONO_BOLD),
        ("nebula-noto-emoji", FONT_NOTO_EMOJI),
        ("nebula-emoji-icons", FONT_EMOJI_ICONS),
    ] {
        fonts.font_data.insert(
            name.to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
    }

    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.insert(0, PROPORTIONAL_FONT.to_owned());
    proportional.push("nebula-noto-emoji".to_owned());
    proportional.push("nebula-emoji-icons".to_owned());

    let monospace = fonts.families.entry(FontFamily::Monospace).or_default();
    monospace.insert(0, MONOSPACE_FONT.to_owned());
    monospace.push("nebula-noto-emoji".to_owned());

    for (family_name, font_key) in [
        ("medium", "nebula-inter-medium"),
        ("semibold", "nebula-inter-semibold"),
        ("bold", "nebula-inter-bold"),
    ] {
        let fam = fonts
            .families
            .entry(FontFamily::Name(family_name.into()))
            .or_default();
        fam.insert(0, font_key.to_owned());
        fam.push(PROPORTIONAL_FONT.to_owned());
        fam.push("nebula-noto-emoji".to_owned());
        fam.push("nebula-emoji-icons".to_owned());
    }

    let mono_bold = fonts
        .families
        .entry(FontFamily::Name("mono-bold".into()))
        .or_default();
    mono_bold.insert(0, "nebula-jetbrains-mono-bold".to_owned());
    mono_bold.push(MONOSPACE_FONT.to_owned());

    ctx.set_fonts(fonts);
    ctx.global_style_mut(|style| {
        style.spacing.item_spacing = vec2(SPACING, SPACING);
        style.spacing.button_padding = vec2(12.0, 7.0);
        style.spacing.window_margin = Margin::same(SPACING as i8);
        style.spacing.menu_margin = Margin::same(SPACING as i8);
        style.text_styles.insert(
            egui::TextStyle::Heading,
            FontId::new(22.0, FontFamily::Name("bold".into())),
        );
        style.text_styles.insert(
            egui::TextStyle::Body,
            FontId::new(14.0 * TEXT_SCALE, FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            FontId::new(13.5 * TEXT_SCALE, FontFamily::Name("medium".into())),
        );
        style.text_styles.insert(
            egui::TextStyle::Small,
            FontId::new(12.0 * TEXT_SCALE, FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Monospace,
            FontId::new(12.5 * TEXT_SCALE, FontFamily::Monospace),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_presets_produce_distinct_backgrounds_and_contrasts() {
        for accent in AccentPreset::PRESETS {
            let mid = Palette::from_presets(ThemePreset::Midnight, accent);
            let oled = Palette::from_presets(ThemePreset::Oled, accent);
            let light = Palette::from_presets(ThemePreset::Light, accent);
            assert!(!mid.is_light && !oled.is_light && light.is_light);
            assert!(oled.background.r() < mid.background.r());
            assert!(light.background.r() > 230 && light.text.r() < 40);
        }
    }
}
