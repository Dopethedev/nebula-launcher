use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use eframe::egui::{
    self, Color32, Context, FontFamily, FontId, Frame, Margin, Painter, Pos2, Rect, RichText,
    Stroke, pos2, vec2,
};
use serde::{Deserialize, Serialize};

static LIVE_ACCENT: AtomicU32 = AtomicU32::new(0);
static LIVE_BORDER_GLOW: AtomicU32 = AtomicU32::new(0);
static LIVE_CORNER_MODE: AtomicU8 = AtomicU8::new(0); // 0 = Pixel, 1 = Soft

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

pub fn live_button_radius() -> u8 {
    if LIVE_CORNER_MODE.load(Ordering::Relaxed) == 0 {
        3
    } else {
        7
    }
}

/// Default Obsidian neutral-graphite palette (used as static fallback).
pub const PANEL_BASE: Color32 = Color32::from_rgb(22, 22, 26);
pub const GLASS: Color32 = PANEL_BASE;
pub const GLASS_ELEVATED: Color32 = Color32::from_rgb(31, 31, 37);
pub const GLASS_BORDER: Color32 = Color32::from_rgb(44, 44, 52);
pub const GLASS_BORDER_GLOW: Color32 = Color32::from_rgb(132, 146, 255);
/// Primary action fill with crisp white text.
pub const ACCENT: Color32 = Color32::from_rgb(99, 102, 241);
/// Crisp high-contrast accent for icons, links, and active rails.
pub const ACCENT_ICON: Color32 = Color32::from_rgb(148, 158, 255);
pub const TEXT: Color32 = Color32::from_rgb(244, 244, 246);
pub const MUTED: Color32 = Color32::from_rgb(156, 156, 168);
pub const ERROR: Color32 = Color32::from_rgb(248, 113, 133);

pub const SPACING: f32 = 8.0;
/// Base card corner radius (tight, crafted — never bloated 16px bubbles).
pub const CARD_RADIUS: u8 = 4;

/// UI geometry style: crisp pixel-sharp corners vs sleek modern soft corners.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum CornerStyle {
    #[default]
    Pixel,
    Soft,
}

impl CornerStyle {
    pub const ALL: [Self; 2] = [Self::Pixel, Self::Soft];

    pub fn label(self) -> &'static str {
        match self {
            Self::Pixel => "Pixel Sharp",
            Self::Soft => "Modern Soft",
        }
    }

    pub fn card_radius(self) -> u8 {
        match self {
            Self::Pixel => 3,
            Self::Soft => 9,
        }
    }

    pub fn widget_radius(self) -> u8 {
        match self {
            Self::Pixel => 2,
            Self::Soft => 6,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum ThemePreset {
    #[default]
    #[serde(alias = "Midnight")]
    Obsidian,
    Smash,
    Ender,
    Nether,
    Moss,
    Twilight,
    Oled,
    #[serde(alias = "Paper")]
    Light,
}

impl ThemePreset {
    pub const ALL: [Self; 8] = [
        Self::Obsidian,
        Self::Smash,
        Self::Ender,
        Self::Nether,
        Self::Moss,
        Self::Twilight,
        Self::Oled,
        Self::Light,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Obsidian => "Obsidian",
            Self::Smash => "Smash",
            Self::Ender => "Ender",
            Self::Nether => "Nether",
            Self::Moss => "Moss",
            Self::Twilight => "Twilight",
            Self::Oled => "OLED Black",
            Self::Light => "Paper",
        }
    }

    pub fn tagline(self) -> &'static str {
        match self {
            Self::Obsidian => "Neutral graphite",
            Self::Smash => "Crimson & gold arcade",
            Self::Ender => "Void plum & amethyst",
            Self::Nether => "Basalt & ember lava",
            Self::Moss => "Overworld pine green",
            Self::Twilight => "Dusk coral & apricot",
            Self::Oled => "True #000000 pitch",
            Self::Light => "Warm daylight stone",
        }
    }

    /// Signature accent RGB for this theme when `AccentPreset::ThemeDefault` is active.
    pub fn signature_accent(self) -> [u8; 3] {
        match self {
            Self::Obsidian => [94, 106, 210],
            Self::Smash => [204, 34, 54],
            Self::Ender => [124, 58, 237],
            Self::Nether => [209, 82, 16],
            Self::Moss => [22, 138, 76],
            Self::Twilight => [196, 48, 88],
            Self::Oled => [64, 120, 236],
            Self::Light => [194, 65, 12],
        }
    }

    /// Secondary highlight RGB (used for subtle active accents / arcade pops).
    pub fn highlight(self) -> Color32 {
        match self {
            Self::Obsidian => Color32::from_rgb(129, 140, 248),
            Self::Smash => Color32::from_rgb(255, 210, 63),
            Self::Ender => Color32::from_rgb(103, 232, 249),
            Self::Nether => Color32::from_rgb(251, 191, 36),
            Self::Moss => Color32::from_rgb(134, 239, 172),
            Self::Twilight => Color32::from_rgb(253, 186, 116),
            Self::Oled => Color32::from_rgb(147, 197, 253),
            Self::Light => Color32::from_rgb(154, 52, 18),
        }
    }

    /// Which embedded pixel-art hero banner best matches this theme.
    pub fn hero_variant(self) -> HeroVariant {
        match self {
            Self::Smash | Self::Nether | Self::Twilight => HeroVariant::Smash,
            Self::Moss => HeroVariant::Moss,
            Self::Obsidian | Self::Ender | Self::Oled | Self::Light => HeroVariant::Nebula,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeroVariant {
    Nebula,
    Smash,
    Moss,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum AccentPreset {
    #[default]
    ThemeDefault,
    NebulaBlue,
    CosmicViolet,
    AuroraGreen,
    SolarAmber,
    CrimsonRose,
    Custom([u8; 3]),
}

impl AccentPreset {
    pub const PRESETS: [Self; 6] = [
        Self::ThemeDefault,
        Self::NebulaBlue,
        Self::CosmicViolet,
        Self::AuroraGreen,
        Self::SolarAmber,
        Self::CrimsonRose,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ThemeDefault => "Theme",
            Self::NebulaBlue => "Cobalt",
            Self::CosmicViolet => "Amethyst",
            Self::AuroraGreen => "Emerald",
            Self::SolarAmber => "Amber",
            Self::CrimsonRose => "Crimson",
            Self::Custom(_) => "Custom",
        }
    }

    pub fn rgb_for(self, theme: ThemePreset) -> [u8; 3] {
        match self {
            Self::ThemeDefault => theme.signature_accent(),
            Self::NebulaBlue => [59, 130, 246],
            Self::CosmicViolet => [116, 62, 232],
            Self::AuroraGreen => [22, 163, 74],
            Self::SolarAmber => [217, 119, 6],
            Self::CrimsonRose => [225, 29, 72],
            Self::Custom(rgb) => rgb,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub preset: ThemePreset,
    pub corner_style: CornerStyle,
    pub background: Color32,
    pub sidebar: Color32,
    pub panel: Color32,
    pub elevated: Color32,
    pub border: Color32,
    pub border_glow: Color32,
    pub accent: Color32,
    pub accent_icon: Color32,
    pub highlight: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub error: Color32,
    pub warn: Color32,
    pub online: Color32,
    pub is_light: bool,
}

impl Default for Palette {
    fn default() -> Self {
        Self::from_presets(ThemePreset::Obsidian, AccentPreset::ThemeDefault)
    }
}

impl Palette {
    pub fn from_presets(preset: ThemePreset, accent: AccentPreset) -> Self {
        Self::from_all(preset, accent, CornerStyle::Pixel)
    }

    pub fn from_all(preset: ThemePreset, accent: AccentPreset, corner_style: CornerStyle) -> Self {
        let [ar, ag, ab] = accent.rgb_for(preset);
        let base_accent = Color32::from_rgb(ar, ag, ab);
        let is_light = preset == ThemePreset::Light;
        let is_default_accent = accent == AccentPreset::ThemeDefault;
        let highlight = if is_default_accent {
            preset.highlight()
        } else if is_light {
            darken_for_contrast(ar, ag, ab, Color32::from_rgb(245, 242, 235), 4.6)
        } else {
            Color32::from_rgb(
                ar.saturating_add(((255 - ar) as f32 * 0.42) as u8),
                ag.saturating_add(((255 - ag) as f32 * 0.42) as u8),
                ab.saturating_add(((255 - ab) as f32 * 0.42) as u8),
            )
        };
        let button_accent = if contrast_ratio(base_accent, Color32::WHITE) >= 4.5 {
            base_accent
        } else {
            darken_for_contrast(ar, ag, ab, Color32::WHITE, 4.6)
        };
        let accent_icon = if is_light {
            darken_for_contrast(ar, ag, ab, Color32::from_rgb(255, 253, 249), 4.6)
        } else {
            Color32::from_rgb(
                ar.saturating_add(((255 - ar) as f32 * 0.36) as u8),
                ag.saturating_add(((255 - ag) as f32 * 0.36) as u8),
                ab.saturating_add(((255 - ab) as f32 * 0.36) as u8),
            )
        };
        let border_glow = accent_icon.lerp_to_gamma(base_accent, 0.35);

        match preset {
            ThemePreset::Obsidian => Self {
                preset,
                corner_style,
                background: Color32::from_rgb(14, 14, 17),
                sidebar: Color32::from_rgb(9, 9, 11),
                panel: Color32::from_rgb(21, 21, 25),
                elevated: Color32::from_rgb(31, 31, 37),
                border: Color32::from_rgb(44, 44, 52),
                border_glow,
                accent: button_accent,
                accent_icon,
                highlight,
                text: Color32::from_rgb(244, 244, 246),
                muted: Color32::from_rgb(154, 154, 166),
                error: Color32::from_rgb(248, 113, 133),
                warn: Color32::from_rgb(250, 204, 21),
                online: Color32::from_rgb(74, 222, 128),
                is_light: false,
            },
            ThemePreset::Smash => Self {
                preset,
                corner_style,
                background: Color32::from_rgb(17, 10, 14),
                sidebar: Color32::from_rgb(11, 6, 9),
                panel: Color32::from_rgb(28, 17, 22),
                elevated: Color32::from_rgb(42, 24, 31),
                border: Color32::from_rgb(72, 34, 44),
                border_glow: if is_default_accent {
                    Color32::from_rgb(255, 198, 66)
                } else {
                    border_glow
                },
                accent: button_accent,
                accent_icon: if is_default_accent {
                    Color32::from_rgb(255, 107, 120)
                } else {
                    accent_icon
                },
                highlight,
                text: Color32::from_rgb(255, 247, 245),
                muted: Color32::from_rgb(194, 156, 162),
                error: Color32::from_rgb(255, 120, 130),
                warn: Color32::from_rgb(255, 210, 63),
                online: Color32::from_rgb(110, 231, 183),
                is_light: false,
            },
            ThemePreset::Ender => Self {
                preset,
                corner_style,
                background: Color32::from_rgb(11, 8, 19),
                sidebar: Color32::from_rgb(7, 5, 13),
                panel: Color32::from_rgb(21, 15, 34),
                elevated: Color32::from_rgb(33, 24, 52),
                border: Color32::from_rgb(56, 40, 84),
                border_glow,
                accent: button_accent,
                accent_icon,
                highlight,
                text: Color32::from_rgb(245, 240, 255),
                muted: Color32::from_rgb(168, 154, 196),
                error: Color32::from_rgb(251, 113, 133),
                warn: Color32::from_rgb(253, 224, 71),
                online: Color32::from_rgb(103, 232, 249),
                is_light: false,
            },
            ThemePreset::Nether => Self {
                preset,
                corner_style,
                background: Color32::from_rgb(18, 11, 9),
                sidebar: Color32::from_rgb(11, 7, 6),
                panel: Color32::from_rgb(29, 18, 14),
                elevated: Color32::from_rgb(44, 27, 20),
                border: Color32::from_rgb(74, 44, 32),
                border_glow: if is_default_accent {
                    Color32::from_rgb(251, 191, 36)
                } else {
                    border_glow
                },
                accent: button_accent,
                accent_icon: if is_default_accent {
                    Color32::from_rgb(253, 158, 92)
                } else {
                    accent_icon
                },
                highlight,
                text: Color32::from_rgb(255, 244, 236),
                muted: Color32::from_rgb(190, 156, 138),
                error: Color32::from_rgb(255, 128, 114),
                warn: Color32::from_rgb(251, 191, 36),
                online: Color32::from_rgb(134, 239, 172),
                is_light: false,
            },
            ThemePreset::Moss => Self {
                preset,
                corner_style,
                background: Color32::from_rgb(10, 17, 13),
                sidebar: Color32::from_rgb(6, 11, 8),
                panel: Color32::from_rgb(17, 28, 22),
                elevated: Color32::from_rgb(26, 42, 33),
                border: Color32::from_rgb(42, 68, 53),
                border_glow,
                accent: button_accent,
                accent_icon,
                highlight,
                text: Color32::from_rgb(240, 250, 243),
                muted: Color32::from_rgb(148, 178, 158),
                error: Color32::from_rgb(251, 113, 133),
                warn: Color32::from_rgb(250, 204, 21),
                online: Color32::from_rgb(74, 222, 128),
                is_light: false,
            },
            ThemePreset::Twilight => Self {
                preset,
                corner_style,
                background: Color32::from_rgb(17, 13, 27),
                sidebar: Color32::from_rgb(11, 8, 18),
                panel: Color32::from_rgb(27, 21, 41),
                elevated: Color32::from_rgb(39, 31, 58),
                border: Color32::from_rgb(64, 49, 88),
                border_glow: if is_default_accent {
                    Color32::from_rgb(253, 186, 116)
                } else {
                    border_glow
                },
                accent: button_accent,
                accent_icon,
                highlight,
                text: Color32::from_rgb(252, 242, 246),
                muted: Color32::from_rgb(178, 160, 194),
                error: Color32::from_rgb(255, 130, 148),
                warn: Color32::from_rgb(253, 186, 116),
                online: Color32::from_rgb(110, 231, 183),
                is_light: false,
            },
            ThemePreset::Oled => Self {
                preset,
                corner_style,
                background: Color32::from_rgb(0, 0, 0),
                sidebar: Color32::from_rgb(0, 0, 0),
                panel: Color32::from_rgb(11, 11, 14),
                elevated: Color32::from_rgb(21, 21, 26),
                border: Color32::from_rgb(36, 36, 44),
                border_glow,
                accent: button_accent,
                accent_icon,
                highlight,
                text: Color32::from_rgb(248, 248, 250),
                muted: Color32::from_rgb(148, 148, 160),
                error: Color32::from_rgb(248, 113, 133),
                warn: Color32::from_rgb(250, 204, 21),
                online: Color32::from_rgb(74, 222, 128),
                is_light: false,
            },
            ThemePreset::Light => Self {
                preset,
                corner_style,
                background: Color32::from_rgb(245, 242, 235),
                sidebar: Color32::from_rgb(235, 230, 220),
                panel: Color32::from_rgb(255, 253, 249),
                elevated: Color32::from_rgb(228, 222, 210),
                border: Color32::from_rgb(208, 200, 186),
                border_glow,
                accent: button_accent,
                accent_icon,
                highlight,
                text: Color32::from_rgb(28, 25, 23),
                muted: Color32::from_rgb(98, 92, 84),
                error: Color32::from_rgb(190, 24, 58),
                warn: Color32::from_rgb(180, 83, 9),
                online: Color32::from_rgb(21, 128, 61),
                is_light: true,
            },
        }
    }

    pub fn card_radius(self) -> u8 {
        self.corner_style.card_radius()
    }

    pub fn widget_radius(self) -> u8 {
        self.corner_style.widget_radius()
    }

    /// Subtle border color for resting surfaces (avoids harsh wireframe card soup).
    pub fn subtle_border(self) -> Color32 {
        if self.is_light {
            self.border.gamma_multiply(0.85)
        } else if self.preset == ThemePreset::Smash {
            self.border.gamma_multiply(0.80)
        } else {
            self.border.gamma_multiply(0.65)
        }
    }
}

fn srgb_channel_to_linear(c: u8) -> f32 {
    let s = c as f32 / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(c: Color32) -> f32 {
    0.2126 * srgb_channel_to_linear(c.r())
        + 0.7152 * srgb_channel_to_linear(c.g())
        + 0.0722 * srgb_channel_to_linear(c.b())
}

pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Picks crisp white or dark ink text depending on which has stronger WCAG contrast.
pub fn on_accent_color(bg: Color32) -> Color32 {
    let dark = Color32::from_rgb(18, 16, 20);
    if contrast_ratio(bg, Color32::WHITE) >= contrast_ratio(bg, dark) {
        Color32::WHITE
    } else {
        dark
    }
}

fn darken_for_contrast(r: u8, g: u8, b: u8, against: Color32, min_ratio: f32) -> Color32 {
    let mut scale = 0.92_f32;
    while scale > 0.12 {
        let candidate = Color32::from_rgb(
            (r as f32 * scale) as u8,
            (g as f32 * scale) as u8,
            (b as f32 * scale) as u8,
        );
        if contrast_ratio(candidate, against) >= min_ratio {
            return candidate;
        }
        scale -= 0.08;
    }
    Color32::from_rgb(
        (r as f32 * 0.16) as u8,
        (g as f32 * 0.16) as u8,
        (b as f32 * 0.16) as u8,
    )
}

pub fn ease_out_quint(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(5)
}

/// Smooth exponential value interpolation clamped to safe frame deltas.
pub fn smooth_value(ctx: &Context, id: egui::Id, target: f32, duration_secs: f32) -> f32 {
    let anim_time = ctx.global_style().animation_time;
    if anim_time <= 0.001 || duration_secs <= 0.001 {
        ctx.data_mut(|d| d.insert_temp(id, target));
        return target;
    }
    let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.05);
    let current = ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or(target);
    let alpha = 1.0 - (-dt * (6.0 / duration_secs)).exp();
    let next = current + (target - current) * alpha;
    if (target - next).abs() < 0.004 {
        ctx.data_mut(|d| d.insert_temp(id, target));
        target
    } else {
        ctx.data_mut(|d| d.insert_temp(id, next));
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
        next
    }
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
#[cfg(test)]
pub fn apply_visuals(
    ctx: &Context,
    preset: ThemePreset,
    accent: AccentPreset,
    reduce_motion: bool,
) {
    apply_visuals_with_style(ctx, preset, accent, CornerStyle::Pixel, reduce_motion);
}

/// Apply full theme visuals including corner style (Pixel Sharp vs Modern Soft).
pub fn apply_visuals_with_style(
    ctx: &Context,
    preset: ThemePreset,
    accent: AccentPreset,
    corner_style: CornerStyle,
    reduce_motion: bool,
) {
    let key = (preset, accent, corner_style, reduce_motion);
    if ctx.data(|d| d.get_temp::<(ThemePreset, AccentPreset, CornerStyle, bool)>(visuals_key_id()))
        == Some(key)
    {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(visuals_key_id(), key));
    let p = Palette::from_all(preset, accent, corner_style);
    let wr = corner_style.widget_radius();
    LIVE_ACCENT.store(pack_rgb(p.accent), Ordering::Relaxed);
    LIVE_BORDER_GLOW.store(pack_rgb(p.border_glow), Ordering::Relaxed);
    LIVE_CORNER_MODE.store(
        u8::from(corner_style == CornerStyle::Soft),
        Ordering::Relaxed,
    );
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
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.subtle_border());
    visuals.widgets.inactive.bg_fill = p.elevated;
    visuals.widgets.inactive.weak_bg_fill = p.panel;
    visuals.widgets.hovered.bg_fill = p.elevated.lerp_to_gamma(p.text, 0.06);
    visuals.widgets.hovered.weak_bg_fill = p.elevated;
    visuals.widgets.active.bg_fill = p.elevated.lerp_to_gamma(p.accent, 0.16);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.highlight);
    visuals.widgets.open.bg_fill = p.elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.subtle_border());
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(wr);
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(wr);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(wr);
    visuals.widgets.open.corner_radius = egui::CornerRadius::same(wr);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    visuals.hyperlink_color = p.accent_icon;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_glow.gamma_multiply(0.75));
    visuals.window_fill = p.panel;
    visuals.panel_fill = p.background;
    visuals.faint_bg_color = p.elevated;
    visuals.window_stroke = Stroke::new(1.0_f32, p.subtle_border());
    visuals.window_corner_radius = egui::CornerRadius::same(corner_style.card_radius());
    visuals.extreme_bg_color = p.sidebar;
    ctx.set_visuals(visuals);
    ctx.global_style_mut(|style| {
        style.animation_time = if reduce_motion { 0.0 } else { 0.22 };
        style.spacing.item_spacing = vec2(7.0, 7.0);
        style.spacing.button_padding = vec2(11.0, 6.0);
    });
}

pub fn glass() -> Frame {
    Frame::new()
        .fill(GLASS)
        .stroke(Stroke::new(1.0_f32, GLASS_BORDER.gamma_multiply(0.65)))
        .corner_radius(CARD_RADIUS)
        .inner_margin(Margin::same(14))
}

pub fn glass_for(ctx: &Context) -> Frame {
    let p = palette(ctx);
    Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0_f32, p.subtle_border()))
        .corner_radius(p.card_radius())
        .inner_margin(Margin::same(14))
}

pub fn glass_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let p = palette(ui.ctx());
    let resp = glass_for(ui.ctx()).show(ui, add_contents).response;
    if p.corner_style == CornerStyle::Pixel {
        paint_pixel_corner_ticks(ui.painter(), resp.rect, p.border.gamma_multiply(0.95));
    }
}

/// Subtle 2px pixel-craft corner notches on Pixel Sharp cards (tasteful, non-noisy).
fn paint_pixel_corner_ticks(painter: &Painter, rect: Rect, color: Color32) {
    if rect.width() < 40.0 || rect.height() < 28.0 {
        return;
    }
    let s = 2.0_f32;
    let corners = [
        pos2(rect.left(), rect.top()),
        pos2(rect.right() - s, rect.top()),
        pos2(rect.left(), rect.bottom() - s),
        pos2(rect.right() - s, rect.bottom() - s),
    ];
    for c in corners {
        painter.rect_filled(Rect::from_min_size(c, vec2(s, s)), 0.0, color);
    }
}

/// Interactive card with silky hover elevation and crisp active accent rail.
pub fn interactive_card(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    active: bool,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let p = palette(ui.ctx());
    let persist_id = ui.make_persistent_id(id);
    let hovered_prev = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(persist_id.with("h")).unwrap_or(false));
    let glow_t = smooth_value(
        ui.ctx(),
        persist_id.with("anim"),
        if active {
            1.0
        } else if hovered_prev {
            0.75
        } else {
            0.0
        },
        0.18,
    );
    let fill = if active {
        p.panel.lerp_to_gamma(p.elevated, 0.45)
    } else if glow_t > 0.01 {
        p.panel.lerp_to_gamma(p.elevated, 0.35 * glow_t)
    } else {
        p.panel
    };
    let cr = p.card_radius();
    let frame = Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, p.subtle_border()))
        .corner_radius(cr)
        .inner_margin(Margin::same(14));
    let resp = frame.show(ui, add_contents).response;
    let hovered = resp.hovered();
    ui.ctx()
        .data_mut(|d| d.insert_temp(persist_id.with("h"), hovered));
    if glow_t > 0.02 || active {
        let color = if active {
            p.accent_icon
        } else {
            p.subtle_border().lerp_to_gamma(p.border_glow, glow_t)
        };
        let stroke_w = if active { 1.5 } else { 1.0 + 0.3 * glow_t };
        ui.painter().rect_stroke(
            resp.rect,
            cr,
            Stroke::new(stroke_w, color),
            egui::StrokeKind::Inside,
        );
    }
    if p.corner_style == CornerStyle::Pixel {
        let tick = if active {
            p.highlight
        } else {
            p.border.gamma_multiply(0.95)
        };
        paint_pixel_corner_ticks(ui.painter(), resp.rect, tick);
    }
    resp
}

/// Custom pixel-styled animated toggle switch (replaces faint default egui checkboxes).
pub fn toggle_switch(ui: &mut egui::Ui, value: &mut bool, label: &str) -> egui::Response {
    let p = palette(ui.ctx());
    let enabled = ui.is_enabled();
    ui.horizontal(|ui| {
        let desired = vec2(32.0, 17.0);
        let (rect, mut resp) = ui.allocate_exact_size(desired, egui::Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *value, label)
        });
        let mut lbl_resp: Option<egui::Response> = None;
        if !label.is_empty() {
            let text_color = if enabled {
                p.text
            } else {
                p.muted.gamma_multiply(0.65)
            };
            let lbl = ui.add(
                egui::Label::new(RichText::new(label).size(13.0).color(text_color))
                    .sense(egui::Sense::click()),
            );
            lbl_resp = Some(lbl);
        }
        let clicked =
            enabled && (resp.clicked() || lbl_resp.as_ref().is_some_and(egui::Response::clicked));
        let hovered = resp.hovered() || lbl_resp.as_ref().is_some_and(egui::Response::hovered);
        if clicked {
            *value = !*value;
            resp.mark_changed();
        }
        let anim_t = smooth_value(
            ui.ctx(),
            resp.id.with("toggle"),
            if *value { 1.0 } else { 0.0 },
            0.15,
        );
        let cr = if p.corner_style == CornerStyle::Pixel {
            2.0
        } else {
            8.5
        };
        let track_off = p.elevated;
        let track_on = p.accent;
        let mut track = track_off.lerp_to_gamma(track_on, anim_t);
        if !enabled {
            track = track.gamma_multiply(0.5);
        }
        let border = if resp.has_focus() {
            p.highlight
        } else if enabled && (*value || hovered) {
            p.border_glow.gamma_multiply(0.75)
        } else {
            p.subtle_border()
        };
        ui.painter().rect_filled(rect, cr, track);
        ui.painter().rect_stroke(
            rect,
            cr,
            Stroke::new(if resp.has_focus() { 1.5_f32 } else { 1.0_f32 }, border),
            egui::StrokeKind::Inside,
        );
        let knob_size = 11.0;
        let pad = 3.0;
        let knob_x = rect.left() + pad + (rect.width() - knob_size - pad * 2.0) * anim_t;
        let knob_rect = Rect::from_min_size(
            pos2(knob_x, rect.center().y - knob_size * 0.5),
            vec2(knob_size, knob_size),
        );
        let knob_cr = if p.corner_style == CornerStyle::Pixel {
            1.0
        } else {
            5.5
        };
        let mut knob_color = if *value {
            on_accent_color(track_on)
        } else {
            p.muted.lerp_to_gamma(p.text, 0.35)
        };
        if !enabled {
            knob_color = knob_color.gamma_multiply(0.55);
        }
        ui.painter().rect_filled(knob_rect, knob_cr, knob_color);
        match lbl_resp {
            Some(lbl) => resp.union(lbl),
            None => resp,
        }
    })
    .inner
}

/// Interactive theme preview card showing real miniature UI colors (sidebar/bg/card/accent/highlight).
pub fn theme_card(
    ui: &mut egui::Ui,
    preset: ThemePreset,
    selected: bool,
    width: f32,
) -> egui::Response {
    let preview = Palette::from_presets(preset, AccentPreset::ThemeDefault);
    let active_p = palette(ui.ctx());
    let desired = vec2(width, 78.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let t = smooth_value(
        ui.ctx(),
        resp.id.with("theme_hover"),
        if selected {
            1.0
        } else if resp.hovered() {
            0.55
        } else {
            0.0
        },
        0.16,
    );
    let cr = active_p.card_radius();
    let painter = ui.painter();

    // Base preview surface
    painter.rect_filled(rect, cr, preview.background);
    // Mini sidebar strip (rounded left corners only so inner edge stays flush in Soft mode).
    let side = Rect::from_min_max(rect.min, pos2(rect.left() + 26.0, rect.bottom()));
    painter.rect_filled(
        side,
        egui::CornerRadius {
            nw: cr,
            sw: cr,
            ne: 0,
            se: 0,
        },
        preview.sidebar,
    );
    // Mini nav bars inside sidebar
    for i in 0..3 {
        let y = side.top() + 14.0 + i as f32 * 9.0;
        let c = if i == 0 {
            preview.highlight
        } else {
            preview.muted.gamma_multiply(0.35)
        };
        painter.rect_filled(
            Rect::from_min_size(pos2(side.left() + 6.0, y), vec2(14.0, 3.0)),
            1.0,
            c,
        );
    }
    // Mini hero/card block
    let mini_card = Rect::from_min_max(
        pos2(side.right() + 7.0, rect.top() + 9.0),
        pos2(rect.right() - 8.0, rect.top() + 36.0),
    );
    painter.rect_filled(mini_card, 2.0, preview.panel);
    painter.rect_stroke(
        mini_card,
        2.0,
        Stroke::new(1.0_f32, preview.border),
        egui::StrokeKind::Inside,
    );
    // Accent CTA bar + highlight pixel dot
    painter.rect_filled(
        Rect::from_min_size(
            pos2(mini_card.left() + 6.0, mini_card.bottom() - 10.0),
            vec2(26.0, 5.0),
        ),
        1.0,
        preview.accent,
    );
    painter.rect_filled(
        Rect::from_min_size(
            pos2(mini_card.right() - 11.0, mini_card.top() + 6.0),
            vec2(5.0, 5.0),
        ),
        0.0,
        preview.highlight,
    );
    // Theme name + short tagline clipped cleanly to the card body.
    let text_clip = Rect::from_min_max(
        pos2(side.right() + 4.0, rect.top() + 36.0),
        pos2(rect.right() - 6.0, rect.bottom() - 2.0),
    );
    let tp = painter.with_clip_rect(text_clip);
    tp.text(
        pos2(side.right() + 7.0, rect.bottom() - 25.0),
        egui::Align2::LEFT_CENTER,
        preset.label(),
        FontId::new(12.5, FontFamily::Name("bold".into())),
        preview.text,
    );
    tp.text(
        pos2(side.right() + 7.0, rect.bottom() - 11.0),
        egui::Align2::LEFT_CENTER,
        preset.tagline(),
        FontId::new(10.0, FontFamily::Proportional),
        preview.muted,
    );

    // Selection / hover border
    let stroke_color = if selected {
        active_p.highlight
    } else {
        active_p.border.lerp_to_gamma(active_p.border_glow, t)
    };
    let stroke_w = if selected { 2.0 } else { 1.0 + 0.4 * t };
    painter.rect_stroke(
        rect,
        cr,
        Stroke::new(stroke_w, stroke_color),
        egui::StrokeKind::Inside,
    );
    if selected && active_p.corner_style == CornerStyle::Pixel {
        paint_pixel_corner_ticks(painter, rect, active_p.highlight);
    }
    resp
}

pub fn semibold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name("semibold".into()))
}

pub fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(FontFamily::Name("bold".into()))
}

pub fn heading(text: impl Into<String>, size: f32) -> RichText {
    bold(text).size(size)
}

/// Compact, crisp micro-tag (replaces bloated glowing pill badges).
pub fn badge_pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    let p = palette(ui.ctx());
    let cr = if p.corner_style == CornerStyle::Pixel {
        2
    } else {
        4
    };
    let fill = color.gamma_multiply(if p.is_light { 0.10 } else { 0.14 });
    let text_color = if p.is_light && contrast_ratio(color, p.panel) < 4.6 {
        darken_for_contrast(color.r(), color.g(), color.b(), p.panel, 4.8)
    } else {
        color
    };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.32)))
        .corner_radius(cr)
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(label)
                    .family(FontFamily::Name("mono-bold".into()))
                    .size(10.0)
                    .color(text_color),
            );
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

/// Draw a razor-sharp pixel-art bitmap icon centered at `center`.
fn draw_pixel_bitmap(painter: &Painter, center: Pos2, rows: &[&str], px: f32, color: Color32) {
    let h = rows.len() as f32;
    let w = rows.first().map_or(0, |r| r.len()) as f32;
    let origin = pos2(
        (center.x - w * px * 0.5).round(),
        (center.y - h * px * 0.5).round(),
    );
    for (y, row) in rows.iter().enumerate() {
        for (x, ch) in row.bytes().enumerate() {
            if ch == b'#' {
                let r = Rect::from_min_size(
                    pos2(origin.x + x as f32 * px, origin.y + y as f32 * px),
                    vec2(px, px),
                );
                painter.rect_filled(r, 0.0, color);
            }
        }
    }
}

pub fn icon(painter: &Painter, center: Pos2, icon: Icon, color: Color32) {
    // Authentic crisp 9x9 / 11x9 pixel-art icons (integer-snapped at 1.5–1.6px per pixel).
    let px = 1.6_f32;
    match icon {
        Icon::Play => draw_pixel_bitmap(
            painter,
            center,
            &[
                ".#.......",
                ".###.....",
                ".#####...",
                ".#######.",
                ".########",
                ".#######.",
                ".#####...",
                ".###.....",
                ".#.......",
            ],
            px,
            color,
        ),
        Icon::Mods => draw_pixel_bitmap(
            painter,
            center,
            &[
                "...###...",
                "..#####..",
                ".##...##.",
                "###...###",
                ".##...##.",
                "##.#.#.##",
                ".##.#.##.",
                "..#####..",
                "...###...",
            ],
            px,
            color,
        ),
        Icon::Worlds => draw_pixel_bitmap(
            painter,
            center,
            &[
                "..#####..",
                ".##...##.",
                "##.#.#.##",
                "#...#...#",
                "#########",
                "#...#...#",
                "##.#.#.##",
                ".##...##.",
                "..#####..",
            ],
            px,
            color,
        ),
        Icon::Invites => draw_pixel_bitmap(
            painter,
            center,
            &[
                ".........",
                "#########",
                "##.....##",
                "#.#...#.#",
                "#..###..#",
                "#.......#",
                "#.......#",
                "#########",
                ".........",
            ],
            px,
            color,
        ),
        Icon::Friends => draw_pixel_bitmap(
            painter,
            center,
            &[
                ".###..##.",
                ".###..##.",
                ".###.....",
                "..#..###.",
                "####.###.",
                "#..#..#..",
                "#..#.###.",
                ".....#.#.",
                ".........",
            ],
            px,
            color,
        ),
        Icon::Settings => draw_pixel_bitmap(
            painter,
            center,
            &[
                "...###...",
                ".#..#..#.",
                "..#####..",
                ".##...##.",
                "##..#..##",
                ".##...##.",
                "..#####..",
                ".#..#..#.",
                "...###...",
            ],
            px,
            color,
        ),
        Icon::Search => draw_pixel_bitmap(
            painter,
            center,
            &[
                "..###....",
                ".#...#...",
                "#.....#..",
                "#.....#..",
                ".#...#...",
                "..###.#..",
                ".......#.",
                "........#",
                ".........",
            ],
            1.4,
            color,
        ),
        Icon::Cube => draw_pixel_bitmap(
            painter,
            center,
            &[
                "..#####..",
                ".#..#..#.",
                "#...#...#",
                "#########",
                "#...#...#",
                "#...#...#",
                "#...#...#",
                ".#..#..#.",
                "..#####..",
            ],
            px,
            color,
        ),
        Icon::Console => draw_pixel_bitmap(
            painter,
            center,
            &[
                ".........",
                "#########",
                "#.......#",
                "#.#.....#",
                "#..#....#",
                "#.#.###.#",
                "#.......#",
                "#########",
                ".........",
            ],
            px,
            color,
        ),
    }
}

pub fn mark(painter: &Painter, rect: Rect) {
    mark_with_palette(painter, rect, Palette::default());
}

/// Crisp pixel-art Nebula logo emblem (matches the space & voxel aesthetic).
pub fn mark_with_palette(painter: &Painter, rect: Rect, p: Palette) {
    let r_corner = if p.corner_style == CornerStyle::Pixel {
        3.0
    } else {
        7.0
    };
    let bg = if p.is_light {
        Color32::from_rgb(20, 18, 28)
    } else {
        p.background
            .lerp_to_gamma(Color32::from_rgb(12, 10, 20), 0.7)
    };
    painter.rect_filled(rect, r_corner, bg);
    painter.rect_stroke(
        rect,
        r_corner,
        Stroke::new(1.0_f32, p.accent.gamma_multiply(0.8)),
        egui::StrokeKind::Inside,
    );

    // 9x9 pixel-art ringed planet + star glint
    let grid: &[&str] = &[
        ".......w.",
        "...hhh...",
        "..h###h.a",
        ".a#####a.",
        "a#h#w#h#a",
        ".a#####a.",
        "a.h###h..",
        "...hhh...",
        ".........",
    ];
    let px = (rect.width().min(rect.height()) / 11.0).max(1.0);
    let total = px * 9.0;
    let origin = pos2(rect.center().x - total * 0.5, rect.center().y - total * 0.5);
    let core = p.accent.lerp_to_gamma(Color32::from_rgb(38, 24, 64), 0.45);
    let ring = p.accent_icon;
    let hi = p.highlight;
    for (y, row) in grid.iter().enumerate() {
        for (x, ch) in row.bytes().enumerate() {
            let color = match ch {
                b'#' => core,
                b'h' => ring,
                b'a' => hi,
                b'w' => Color32::WHITE,
                _ => continue,
            };
            let cell = Rect::from_min_size(
                pos2(origin.x + x as f32 * px, origin.y + y as f32 * px),
                vec2(px + 0.1, px + 0.1),
            );
            painter.rect_filled(cell, 0.0, color);
        }
    }
}

/// Embedded fonts (compiled into the binary; no OS font dependency).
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

/// Install embedded fonts.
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
        style.spacing.item_spacing = vec2(7.0, 7.0);
        style.spacing.button_padding = vec2(11.0, 6.0);
        style.spacing.window_margin = Margin::same(10);
        style.spacing.menu_margin = Margin::same(6);
        style.text_styles.insert(
            egui::TextStyle::Heading,
            FontId::new(20.0, FontFamily::Name("bold".into())),
        );
        style.text_styles.insert(
            egui::TextStyle::Body,
            FontId::new(13.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            FontId::new(13.0, FontFamily::Name("medium".into())),
        );
        style.text_styles.insert(
            egui::TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        );
        style.text_styles.insert(
            egui::TextStyle::Monospace,
            FontId::new(12.0, FontFamily::Monospace),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_presets_produce_distinct_backgrounds_and_contrasts() {
        for accent in AccentPreset::PRESETS {
            let obs = Palette::from_presets(ThemePreset::Obsidian, accent);
            let smash = Palette::from_presets(ThemePreset::Smash, accent);
            let oled = Palette::from_presets(ThemePreset::Oled, accent);
            let light = Palette::from_presets(ThemePreset::Light, accent);
            assert!(!obs.is_light && !smash.is_light && !oled.is_light && light.is_light);
            assert!(oled.background.r() < obs.background.r());
            assert_ne!(smash.background, obs.background);
            assert!(light.background.r() > 230 && light.text.r() < 40);
        }
    }

    #[test]
    fn legacy_midnight_alias_deserializes_to_obsidian() {
        let parsed: ThemePreset = serde_json::from_str("\"Midnight\"").unwrap();
        assert_eq!(parsed, ThemePreset::Obsidian);
        let light: ThemePreset = serde_json::from_str("\"Paper\"").unwrap();
        assert_eq!(light, ThemePreset::Light);
    }

    #[test]
    fn all_themes_and_accents_meet_wcag_contrast() {
        for preset in ThemePreset::ALL {
            for accent in AccentPreset::PRESETS {
                let p = Palette::from_presets(preset, accent);
                assert!(
                    contrast_ratio(p.accent, on_accent_color(p.accent)) >= 4.5,
                    "button contrast low for {preset:?} + {accent:?}"
                );
                assert!(
                    contrast_ratio(p.highlight, p.panel) >= 4.5,
                    "highlight/panel contrast low for {preset:?} + {accent:?}: {}",
                    contrast_ratio(p.highlight, p.panel)
                );
                assert!(
                    contrast_ratio(p.accent_icon, p.panel) >= 4.5,
                    "accent_icon/panel contrast low for {preset:?} + {accent:?}: {}",
                    contrast_ratio(p.accent_icon, p.panel)
                );
            }
        }
    }
}
