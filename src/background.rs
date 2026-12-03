//! Black-hole artwork and the subtle motion confined to the Play banner.

use eframe::egui::{
    self, Color32, ColorImage, Context, Rect, Shape, TextureHandle, TextureOptions, Ui,
    epaint::{Mesh, RectShape, Vertex, WHITE_UV},
    pos2, vec2,
};

const ART: &[u8] = include_bytes!("../assets/hero-blackhole.jpg");

pub fn load(ctx: &Context) -> Option<TextureHandle> {
    let image = image::load_from_memory(ART).ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(ctx.load_texture(
        "black-hole-nebula",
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
    let image_rect = Rect::from_min_max(
        pos2(rect.left() + rect.width() * 0.18, rect.top()),
        rect.max,
    );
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
            // right-aligned crop
            let uv_x = (1.0 - uv_size.x).clamp(0.0, 1.0);
            let uv = Rect::from_min_max(
                pos2(uv_x, (1.0 - uv_size.y) * 0.5),
                pos2(uv_x + uv_size.x, (1.0 + uv_size.y) * 0.5),
            );
            shapes.push(Shape::Rect(
                RectShape::filled(image_rect, 13, Color32::from_gray(232))
                    .with_texture(art.id(), uv),
            ));
        }
        None => {
            // procedural black hole fallback: black disc, tilted glowing accretion ring, violet gradient
            shapes.extend(procedural_black_hole(image_rect));
        }
    }
    shapes.push(text_scrim(rect));

    let t = if animate && ui.ctx().input(|input| input.focused) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(75));
        ui.ctx().input(|input| input.time) as f32
    } else {
        0.0
    };
    for (x, y, phase) in [
        (0.54, 0.15, 2.2),
        (0.65, 0.82, 0.6),
        (0.80, 0.12, 1.1),
        (0.94, 0.76, 2.8),
    ] {
        let alpha = (37.0 + 21.0 * (t * 0.8 + phase).sin()) as u8;
        shapes.push(Shape::circle_filled(
            rect.min + vec2(rect.width() * x, rect.height() * y),
            1.3,
            Color32::from_white_alpha(alpha),
        ));
    }
    ui.painter().set(index, Shape::Vec(shapes));
}

fn text_scrim(rect: Rect) -> Shape {
    let mut mesh = Mesh::default();
    let rect = rect.shrink(1.0);
    for (x, alpha) in [
        (0.0, 0_u8),
        (0.0, 248),
        (0.22, 235),
        (0.45, 180),
        (0.62, 40),
        (1.0, 0),
    ] {
        let x = rect.left() + rect.width() * x;
        let color = Color32::from_rgba_unmultiplied(22, 15, 33, alpha);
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

/// Procedural black hole fallback when `assets/hero-blackhole.jpg` is missing.
fn procedural_black_hole(rect: Rect) -> Vec<Shape> {
    let span = rect.width().max(rect.height());
    let center = rect.left_top() + vec2(rect.width() * 0.66, rect.height() * 0.5);
    let horizon = span * 0.20;
    let ring_rx = horizon * 1.5;
    let ring_ry = horizon * 0.42; // tilted accretion ring
    let mut shapes = Vec::new();
    // violet gradient background
    let mut mesh = Mesh::default();
    let base = Color32::from_rgb(21, 15, 34);
    let glow = Color32::from_rgb(60, 30, 110);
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
    // soft violet glow
    for (scale, alpha) in [(1.7_f32, 14_u8), (1.4, 22), (1.15, 34)] {
        shapes.push(Shape::circle_filled(
            center,
            ring_rx * scale,
            Color32::from_rgba_premultiplied(150, 90, 255, alpha),
        ));
    }
    // tilted glowing accretion ring (ellipse)
    shapes.push(Shape::ellipse_stroke(
        center,
        vec2(ring_rx, ring_ry),
        eframe::egui::Stroke::new(7.0_f32, Color32::from_rgba_premultiplied(200, 120, 255, 70)),
    ));
    shapes.push(Shape::ellipse_stroke(
        center,
        vec2(ring_rx, ring_ry),
        eframe::egui::Stroke::new(
            3.0_f32,
            Color32::from_rgba_premultiplied(235, 190, 255, 150),
        ),
    ));
    shapes.push(Shape::ellipse_stroke(
        center,
        vec2(ring_rx, ring_ry),
        eframe::egui::Stroke::new(1.4_f32, crate::theme::ACCENT_MAGENTA),
    ));
    // event horizon: black disc + bright rim
    shapes.push(Shape::circle_filled(center, horizon, Color32::BLACK));
    shapes.push(Shape::circle_stroke(
        center,
        horizon,
        eframe::egui::Stroke::new(
            2.0_f32,
            Color32::from_rgba_premultiplied(210, 170, 255, 130),
        ),
    ));
    shapes
}
