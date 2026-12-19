//! Solar-flare artwork and the subtle star motion confined to the Play banner.

use eframe::egui::{
    self, Color32, ColorImage, Context, Rect, Shape, TextureHandle, TextureOptions, Ui,
    epaint::{Mesh, RectShape, Vertex, WHITE_UV},
    pos2, vec2,
};

use crate::theme;

const ART: &[u8] = include_bytes!("../assets/hero-solar-flare.jpg");
const ART_START: f32 = 0.18;

pub fn load(ctx: &Context) -> Option<TextureHandle> {
    let image = image::load_from_memory(ART).ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(ctx.load_texture(
        "solar-flare-nebula",
        ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        TextureOptions::LINEAR,
    ))
}

pub fn paint(
    ui: &Ui,
    index: egui::layers::ShapeIdx,
    rect: Rect,
    art: Option<&TextureHandle>,
    animate: bool,
) {
    let rect = rect.shrink(1.0);
    if !rect.is_positive() {
        return;
    }
    let image_rect = Rect::from_min_max(
        pos2(rect.left() + rect.width() * ART_START, rect.top()),
        rect.max,
    );
    if !image_rect.is_positive() {
        return;
    }
    let mut shapes = Vec::new();
    match art {
        Some(art) => {
            let ratio = art.aspect_ratio();
            // fit to cover, right-aligned
            let crop = image_rect.aspect_ratio();
            let uv_size = if ratio > crop {
                vec2(crop / ratio, 1.0)
            } else {
                vec2(1.0, ratio / crop)
            };
            // Favor the flare and moon on the upper-right of the image.
            let uv_x = (1.0 - uv_size.x).clamp(0.0, 1.0);
            let uv_y = (1.0 - uv_size.y) * 0.27;
            let uv = Rect::from_min_max(pos2(uv_x, uv_y), pos2(uv_x + uv_size.x, uv_y + uv_size.y));
            shapes.push(Shape::Rect(
                RectShape::filled(image_rect, 13, Color32::from_gray(238))
                    .with_texture(art.id(), uv),
            ));
        }
        None => {
            shapes.extend(procedural_black_hole(image_rect));
        }
    }
    shapes.push(text_scrim(ui.ctx(), rect));

    let palette = theme::palette(ui.ctx());
    let t = if animate && ui.ctx().input(|input| input.focused) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
        ui.ctx().input(|input| input.time) as f32
    } else {
        0.0
    };
    if !palette.is_light {
        let drift_x = (t * 0.35).sin() * rect.width() * 0.02;
        let drift_y = (t * 0.28).cos() * rect.height() * 0.04;
        shapes.push(Shape::circle_filled(
            rect.min
                + vec2(
                    rect.width() * 0.72 + drift_x,
                    rect.height() * 0.30 + drift_y,
                ),
            rect.height() * 0.58,
            palette.accent_icon.gamma_multiply(0.055),
        ));
        shapes.push(Shape::circle_filled(
            rect.min
                + vec2(
                    rect.width() * 0.86 - drift_x,
                    rect.height() * 0.72 - drift_y,
                ),
            rect.height() * 0.45,
            Color32::from_rgb(168, 85, 247).gamma_multiply(0.05),
        ));
    }
    for (x, y, phase, radius) in [
        (0.43, 0.14, 2.2, 1.15),
        (0.59, 0.78, 0.6, 1.05),
        (0.81, 0.10, 1.1, 1.35),
        (0.94, 0.32, 2.8, 1.15),
        (0.72, 0.45, 1.9, 1.25),
    ] {
        let intensity = 0.26 + 0.22 * (t * 1.15 + phase).sin();
        shapes.push(Shape::circle_filled(
            rect.min + vec2(rect.width() * x, rect.height() * y),
            radius,
            palette.accent_icon.gamma_multiply(intensity),
        ));
    }
    ui.painter().set(index, Shape::Vec(shapes));
}

fn text_scrim(ctx: &Context, rect: Rect) -> Shape {
    let mut mesh = Mesh::default();
    let p = theme::palette(ctx);
    let [r, g, b, _] = p.panel.to_array();
    let right_alpha = if p.is_light { 130 } else { 0 };
    for (x, alpha) in [
        (ART_START, 255),
        (
            if p.is_light { 0.42 } else { 0.35 },
            if p.is_light { 255 } else { 245 },
        ),
        (
            if p.is_light { 0.58 } else { 0.54 },
            if p.is_light { 238 } else { 185 },
        ),
        (0.68, if p.is_light { 185 } else { 67 }),
        (0.83, right_alpha),
        (1.0, right_alpha),
    ] {
        let x = rect.left() + rect.width() * x;
        let color = Color32::from_rgba_unmultiplied(r, g, b, alpha);
        for y in [rect.top(), rect.bottom()] {
            mesh.vertices.push(Vertex {
                pos: pos2(x, y),
                uv: WHITE_UV,
                color,
            });
        }
    }
    for i in (0..mesh.vertices.len() as u32 - 2).step_by(2) {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 2, i + 1, i + 3);
    }
    Shape::mesh(mesh)
}

/// Keep a space motif if the embedded artwork cannot be decoded.
fn procedural_black_hole(rect: Rect) -> Vec<Shape> {
    let span = rect.width().max(rect.height());
    let center = rect.left_top() + vec2(rect.width() * 0.66, rect.height() * 0.5);
    let horizon = span * 0.20;
    let ring_rx = horizon * 1.5;
    let ring_ry = horizon * 0.42; // tilted accretion ring
    let mut shapes = Vec::new();
    let mut mesh = Mesh::default();
    let base = theme::PANEL_BASE;
    let glow = theme::GLASS_ELEVATED;
    mesh.vertices.push(Vertex {
        pos: rect.left_top(),
        uv: WHITE_UV,
        color: base,
    });
    mesh.vertices.push(Vertex {
        pos: rect.right_top(),
        uv: WHITE_UV,
        color: glow,
    });
    mesh.vertices.push(Vertex {
        pos: rect.right_bottom(),
        uv: WHITE_UV,
        color: base,
    });
    mesh.vertices.push(Vertex {
        pos: rect.left_bottom(),
        uv: WHITE_UV,
        color: base,
    });
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    shapes.push(Shape::mesh(mesh));
    for (scale, opacity) in [(1.7_f32, 0.06), (1.4, 0.09), (1.15, 0.14)] {
        shapes.push(Shape::circle_filled(
            center,
            ring_rx * scale,
            theme::ACCENT_ICON.gamma_multiply(opacity),
        ));
    }
    // tilted glowing accretion ring (ellipse)
    shapes.push(Shape::ellipse_stroke(
        center,
        vec2(ring_rx, ring_ry),
        eframe::egui::Stroke::new(7.0_f32, theme::ACCENT_ICON.gamma_multiply(0.3)),
    ));
    shapes.push(Shape::ellipse_stroke(
        center,
        vec2(ring_rx, ring_ry),
        eframe::egui::Stroke::new(3.0_f32, theme::ACCENT_ICON.gamma_multiply(0.6)),
    ));
    shapes.push(Shape::ellipse_stroke(
        center,
        vec2(ring_rx, ring_ry),
        eframe::egui::Stroke::new(1.4_f32, theme::ACCENT_ICON),
    ));
    // event horizon: black disc + bright rim
    shapes.push(Shape::circle_filled(center, horizon, Color32::BLACK));
    shapes.push(Shape::circle_stroke(
        center,
        horizon,
        eframe::egui::Stroke::new(2.0_f32, theme::ACCENT_ICON.gamma_multiply(0.55)),
    ));
    shapes
}
