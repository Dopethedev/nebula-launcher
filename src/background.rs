//! Crisp pixel-art hero banners and subtle twinkling pixel stars for the Play banner.

use eframe::egui::{
    self, Color32, ColorImage, Context, Pos2, Rect, Shape, TextureHandle, TextureOptions, Ui, Vec2,
    epaint::RectShape, pos2, vec2,
};

use crate::theme::{self, HeroVariant};

const HERO_NEBULA: &[u8] = include_bytes!("../assets/pixel-hero-nebula.jpg");
const HERO_SMASH: &[u8] = include_bytes!("../assets/pixel-hero-smash.jpg");
const HERO_MOSS: &[u8] = include_bytes!("../assets/pixel-hero-moss.jpg");
const THUMB_CABIN: &[u8] = include_bytes!("../assets/pixel-thumb-cabin.jpg");

fn decode_nearest(ctx: &Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let image = image::load_from_memory(bytes).ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(ctx.load_texture(
        name,
        ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        TextureOptions::NEAREST,
    ))
}

pub fn load(ctx: &Context) -> Option<TextureHandle> {
    decode_nearest(ctx, "pixel-thumb-cabin", THUMB_CABIN)
}

/// Load & cache the pixel-art hero banner matching the active theme variant.
pub fn load_hero(ctx: &Context, variant: HeroVariant) -> Option<TextureHandle> {
    let key = egui::Id::new(("nebula_hero_tex", variant));
    if let Some(tex) = ctx.data(|d| d.get_temp::<TextureHandle>(key)) {
        return Some(tex);
    }
    let (name, bytes) = match variant {
        HeroVariant::Nebula => ("pixel-hero-nebula", HERO_NEBULA),
        HeroVariant::Smash => ("pixel-hero-smash", HERO_SMASH),
        HeroVariant::Moss => ("pixel-hero-moss", HERO_MOSS),
    };
    let tex = decode_nearest(ctx, name, bytes)?;
    ctx.data_mut(|d| d.insert_temp(key, tex.clone()));
    Some(tex)
}

pub fn paint(
    ui: &Ui,
    index: egui::layers::ShapeIdx,
    rect: Rect,
    _fallback_art: Option<&TextureHandle>,
    animate: bool,
) {
    let rect = rect.shrink(1.0);
    if !rect.is_positive() {
        return;
    }
    let palette = theme::palette(ui.ctx());
    let art = load_hero(ui.ctx(), palette.preset.hero_variant());
    let cr = palette.card_radius().saturating_sub(1);
    let mut shapes = Vec::new();

    if let Some(art) = art.as_ref() {
        let ratio = art.aspect_ratio();
        let crop = rect.aspect_ratio();
        let uv_size = if ratio > crop {
            vec2(crop / ratio, 1.0)
        } else {
            vec2(1.0, ratio / crop)
        };
        // Anchor right edge so the floating voxel island is always framed sharply.
        let uv_x = (1.0 - uv_size.x).clamp(0.0, 1.0);
        let uv_y = ((1.0 - uv_size.y) * 0.5).clamp(0.0, 1.0);
        let uv = Rect::from_min_max(pos2(uv_x, uv_y), pos2(uv_x + uv_size.x, uv_y + uv_size.y));
        shapes.push(Shape::Rect(
            RectShape::filled(rect, cr, Color32::WHITE).with_texture(art.id(), uv),
        ));
    }

    // Smooth scrim on the left clipped to the exact rounded hero card corners.
    shapes.push(text_scrim(ui.ctx(), rect, cr));

    // Subtle crisp pixel-square twinkling stars (zero blurry bokeh blobs).
    let t = if animate && ui.ctx().input(|input| input.focused) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
        ui.ctx().input(|input| input.time) as f32
    } else {
        0.0
    };
    let star_color = if palette.is_light {
        Color32::from_rgb(255, 248, 228)
    } else {
        palette.highlight
    };
    for (x, y, phase, sz) in [
        (0.46, 0.16, 0.4, 2.0),
        (0.55, 0.72, 2.1, 2.0),
        (0.64, 0.24, 1.3, 3.0),
        (0.76, 0.12, 3.2, 2.0),
        (0.88, 0.28, 1.9, 2.0),
        (0.93, 0.64, 0.9, 3.0),
    ] {
        let twinkle = 0.25 + 0.55 * (0.5 + 0.5 * (t * 1.4 + phase).sin());
        let px = rect.left() + (rect.width() * x).round();
        let py = rect.top() + (rect.height() * y).round();
        let drift_y = if animate {
            ((t * 0.45 + phase).sin() * 2.5).round()
        } else {
            0.0
        };
        shapes.push(Shape::rect_filled(
            Rect::from_min_size(pos2(px, py + drift_y), vec2(sz, sz)),
            0.0,
            star_color.gamma_multiply(twinkle),
        ));
    }

    ui.painter().set(index, Shape::Vec(shapes));
}

fn text_scrim(ctx: &Context, rect: Rect, cr: u8) -> Shape {
    let p = theme::palette(ctx);
    let [r, g, b, _] = p.panel.to_array();
    let stops: &[(f32, f32)] = if p.is_light {
        &[
            (0.0, 252.0),
            (0.42, 232.0),
            (0.64, 128.0),
            (0.82, 22.0),
            (1.0, 0.0),
        ]
    } else {
        &[
            (0.0, 248.0),
            (0.38, 224.0),
            (0.60, 108.0),
            (0.78, 16.0),
            (1.0, 0.0),
        ]
    };
    let cache_id = egui::Id::new(("nebula_hero_scrim_tex", p.is_light, r, g, b));
    let tex = ctx
        .data(|d| d.get_temp::<TextureHandle>(cache_id))
        .unwrap_or_else(|| {
            const W: usize = 64;
            let mut pixels = Vec::with_capacity(W);
            for i in 0..W {
                let x = i as f32 / (W - 1) as f32;
                let mut alpha = 0.0_f32;
                for pair in stops.windows(2) {
                    let (x0, a0) = pair[0];
                    let (x1, a1) = pair[1];
                    if x >= x0 && x <= x1 {
                        let t = (x - x0) / (x1 - x0).max(f32::EPSILON);
                        alpha = a0 + (a1 - a0) * t;
                        break;
                    }
                }
                pixels.push(Color32::from_rgba_unmultiplied(
                    r,
                    g,
                    b,
                    alpha.round() as u8,
                ));
            }
            let image = ColorImage {
                size: [W, 1],
                source_size: Vec2::new(W as f32, 1.0),
                pixels,
            };
            let handle = ctx.load_texture("nebula-hero-scrim", image, TextureOptions::LINEAR);
            ctx.data_mut(|d| d.insert_temp(cache_id, handle.clone()));
            handle
        });
    Shape::Rect(
        RectShape::filled(rect, cr, Color32::WHITE)
            .with_texture(tex.id(), Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))),
    )
}
