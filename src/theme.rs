use eframe::egui::{self, Color32, Frame, Margin, Painter, Pos2, Rect, Stroke, pos2, vec2};

/// Window background #0D0A17.
pub const BACKGROUND: Color32 = Color32::from_rgb(13, 10, 23);
/// Sidebar, slightly darker than the page.
pub const SIDEBAR: Color32 = Color32::from_rgb(9, 7, 15);
pub const PANEL_BASE: Color32 = Color32::from_rgb(21, 15, 34);
/// Card fill #150F22.
pub const GLASS: Color32 = Color32::from_rgb(21, 15, 34);
pub const GLASS_ELEVATED: Color32 = Color32::from_rgb(30, 22, 51); // active pill #1E1633
/// Card border #2A2140 (1px).
pub const GLASS_BORDER: Color32 = Color32::from_rgb(42, 33, 64);
pub const GLASS_BORDER_GLOW: Color32 = Color32::from_rgb(139, 108, 240);
/// Primary accent purple #6D4AE0.
pub const ACCENT_VIOLET: Color32 = Color32::from_rgb(109, 74, 224);
pub const ACCENT_MAGENTA: Color32 = Color32::from_rgb(139, 108, 240);
/// Primary button accent #6D4AE0.
pub const ACCENT: Color32 = Color32::from_rgb(109, 74, 224);
/// Icon / active-state accent #8B6CF0.
pub const ACCENT_ICON: Color32 = Color32::from_rgb(139, 108, 240);
/// Titles: white.
pub const TEXT: Color32 = Color32::from_rgb(255, 255, 255);
/// Secondary text #A79FC0.
pub const MUTED: Color32 = Color32::from_rgb(167, 159, 192);
pub const ERROR: Color32 = Color32::from_rgb(255, 150, 172);
pub const ONLINE: Color32 = Color32::from_rgb(111, 220, 180);

pub const SPACING: f32 = 8.0;
/// Card corner radius 16px.
pub const CARD_RADIUS: u8 = 16;
/// Text scale multiplier (~15% larger type).
pub const TEXT_SCALE: f32 = 1.15;

pub fn glass() -> Frame {
    Frame::new()
        .fill(GLASS)
        .stroke(Stroke::new(1.0_f32, GLASS_BORDER))
        .corner_radius(CARD_RADIUS)
        .inner_margin(Margin::same(16))
}

/// Flat calm card: #150F22 fill, 1px #2A2140 border, 16px radius. No glow.
pub fn glass_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    glass().show(ui, add_contents);
}

#[derive(Clone, Copy)]
pub enum Icon {
    Play,
    Mods,
    Worlds,
    Friends,
    Settings,
    Search,
    Cube,
}

pub fn icon(painter: &Painter, center: Pos2, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.35_f32, color);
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
            // simple 3D cube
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
    }
}

pub fn mark(painter: &Painter, rect: Rect) {
    let center = rect.center();
    painter.rect_filled(rect, 9, Color32::from_rgb(37, 25, 66));
    painter.circle_stroke(center, 7.0, Stroke::new(1.45_f32, ACCENT));
    painter.line_segment(
        [
            pos2(center.x - 11.0, center.y + 3.4),
            pos2(center.x + 10.5, center.y - 3.4),
        ],
        Stroke::new(1.15_f32, ACCENT_MAGENTA),
    );
    painter.circle_filled(center, 4.6, BACKGROUND);
    painter.circle_filled(center + vec2(8.0, -8.0), 1.5, TEXT);
}

/// Embedded fonts (compiled into the binary; no OS font dependency).
/// Proportional: Inter (SIL OFL 1.1). Monospace: JetBrains Mono (SIL OFL 1.1).
/// Emoji fallbacks appended; egui's built-ins remain as final fallback.
pub const PROPORTIONAL_FONT: &str = "nebula-inter";
pub const MONOSPACE_FONT: &str = "nebula-jetbrains-mono";

static FONT_INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
static FONT_JETBRAINS_MONO: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf");
static FONT_NOTO_EMOJI: &[u8] = include_bytes!("../assets/fonts/NotoEmoji-Regular.ttf");
static FONT_EMOJI_ICONS: &[u8] = include_bytes!("../assets/fonts/emoji-icon-font.ttf");

/// Install embedded fonts. Keeps egui's built-ins as a fallback. OS text
/// scaling (`pixels_per_point` / HiDPI zoom) is left untouched, and fonts are
/// rasterized at the current scale factor by egui.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        PROPORTIONAL_FONT.to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(FONT_INTER)),
    );
    fonts.font_data.insert(
        MONOSPACE_FONT.to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(FONT_JETBRAINS_MONO)),
    );
    fonts.font_data.insert(
        "nebula-noto-emoji".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(FONT_NOTO_EMOJI)),
    );
    fonts.font_data.insert(
        "nebula-emoji-icons".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(FONT_EMOJI_ICONS)),
    );

    let proportional = fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default();
    proportional.insert(0, PROPORTIONAL_FONT.to_owned());
    proportional.push("nebula-noto-emoji".to_owned());
    proportional.push("nebula-emoji-icons".to_owned());

    let monospace = fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default();
    monospace.insert(0, MONOSPACE_FONT.to_owned());
    monospace.push("nebula-noto-emoji".to_owned());

    ctx.set_fonts(fonts);
}
