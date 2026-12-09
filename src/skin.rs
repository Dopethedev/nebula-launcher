//! Local offline Minecraft skin decoder and pixel-art avatar renderer.
//!
//! Supports standard 64x64 (modern) and 64x32 (legacy) PNG skins, extracting
//! the 8x8 face + hat overlay and a 16x32 full front body preview with
//! nearest-neighbor sampling so pixels stay razor-sharp.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};
use image::{Rgba, RgbaImage};

const MAX_SKIN_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Default)]
pub struct SkinPreview {
    loaded_key: String,
    pub head: Option<TextureHandle>,
    pub body: Option<TextureHandle>,
    pub error: Option<String>,
}

impl SkinPreview {
    /// Refresh textures if the skin path or username changed.
    pub fn ensure(&mut self, ctx: &egui::Context, skin_path: &str, username: &str) {
        let trimmed = skin_path.trim();
        let key = if trimmed.is_empty() {
            format!("default:{username}")
        } else {
            let mtime = std::fs::metadata(trimmed)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("file:{trimmed}:{mtime}")
        };
        if self.loaded_key == key {
            return;
        }
        self.loaded_key = key;
        self.error = None;
        if trimmed.is_empty() {
            let (head_img, body_img) = default_skin_images(username);
            self.head = Some(load_nearest(ctx, "nebula-skin-head", &head_img));
            self.body = Some(load_nearest(ctx, "nebula-skin-body", &body_img));
            return;
        }
        match load_skin_file(Path::new(trimmed)) {
            Ok((head_img, body_img)) => {
                self.head = Some(load_nearest(ctx, "nebula-skin-head", &head_img));
                self.body = Some(load_nearest(ctx, "nebula-skin-body", &body_img));
            }
            Err(err) => {
                self.error = Some(format!("{err:#}"));
                let (head_img, body_img) = default_skin_images(username);
                self.head = Some(load_nearest(ctx, "nebula-skin-head", &head_img));
                self.body = Some(load_nearest(ctx, "nebula-skin-body", &body_img));
            }
        }
    }
}

fn load_nearest(ctx: &egui::Context, name: &str, image: &RgbaImage) -> TextureHandle {
    let size = [image.width() as usize, image.height() as usize];
    ctx.load_texture(
        name,
        ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        TextureOptions::NEAREST,
    )
}

pub const MAX_SHARED_SKIN_BYTES: usize = 64 * 1024;

pub fn validate_skin_png_bytes(bytes: &[u8]) -> Result<RgbaImage> {
    ensure!(
        bytes.len() <= MAX_SKIN_BYTES as usize,
        "Skin PNG exceeds 2 MiB size limit."
    );
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(64);
    limits.max_image_height = Some(64);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode()?.into_rgba8();
    let (w, h) = img.dimensions();
    ensure!(
        (w == 64 && h == 64) || (w == 64 && h == 32),
        "Minecraft skins must be 64x64 or 64x32 PNGs (got {w}x{h})."
    );
    Ok(img)
}

pub fn read_validated_skin_png(path: &Path) -> Result<Vec<u8>> {
    let meta = std::fs::metadata(path)
        .with_context(|| format!("Could not open skin file {}.", path.display()))?;
    ensure!(meta.is_file(), "Skin path is not a file.");
    ensure!(
        meta.len() <= MAX_SKIN_BYTES,
        "Skin PNG exceeds 2 MiB size limit."
    );
    let bytes = std::fs::read(path)?;
    let _ = validate_skin_png_bytes(&bytes)?;
    Ok(bytes)
}

pub fn load_skin_file(path: &Path) -> Result<(RgbaImage, RgbaImage)> {
    let meta = std::fs::metadata(path)
        .with_context(|| format!("Could not open skin file {}.", path.display()))?;
    ensure!(meta.is_file(), "Skin path is not a file.");
    ensure!(
        meta.len() <= MAX_SKIN_BYTES,
        "Skin PNG exceeds 2 MiB size limit."
    );
    let mut reader = image::ImageReader::open(path)?
        .with_guessed_format()
        .context("Unsupported skin image format.")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(64);
    limits.max_image_height = Some(64);
    limits.max_alloc = Some(8 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode()?.into_rgba8();
    let (w, h) = img.dimensions();
    ensure!(
        (w == 64 && h == 64) || (w == 64 && h == 32),
        "Minecraft skins must be 64x64 or 64x32 PNGs (got {w}x{h})."
    );
    Ok(extract_head_and_body(&img))
}

pub fn extract_head_and_body(skin: &RgbaImage) -> (RgbaImage, RgbaImage) {
    let modern = skin.height() == 64;
    // 8x8 head + hat
    let mut head = RgbaImage::new(8, 8);
    blit_opaque(&mut head, skin, (0, 0), (8, 8), (8, 8));
    blit_alpha(&mut head, skin, (0, 0), (40, 8), (8, 8));

    // 16x32 front body preview
    let mut body = RgbaImage::new(16, 32);
    // Head (x: 4..12, y: 0..8)
    blit_opaque(&mut body, skin, (4, 0), (8, 8), (8, 8));
    blit_alpha(&mut body, skin, (4, 0), (40, 8), (8, 8));
    // Torso (x: 4..12, y: 8..20)
    blit_opaque(&mut body, skin, (4, 8), (20, 20), (8, 12));
    if modern {
        blit_alpha(&mut body, skin, (4, 8), (20, 36), (8, 12));
    }
    // Right arm (viewer left: x: 0..4, y: 8..20)
    blit_opaque(&mut body, skin, (0, 8), (44, 20), (4, 12));
    if modern {
        blit_alpha(&mut body, skin, (0, 8), (44, 36), (4, 12));
    }
    // Left arm (viewer right: x: 12..16, y: 8..20)
    if modern {
        blit_opaque(&mut body, skin, (12, 8), (36, 52), (4, 12));
        blit_alpha(&mut body, skin, (12, 8), (52, 52), (4, 12));
    } else {
        blit_opaque_flipped_x(&mut body, skin, (12, 8), (44, 20), (4, 12));
    }
    // Right leg (viewer left: x: 4..8, y: 20..32)
    blit_opaque(&mut body, skin, (4, 20), (4, 20), (4, 12));
    if modern {
        blit_alpha(&mut body, skin, (4, 20), (4, 36), (4, 12));
    }
    // Left leg (viewer right: x: 8..12, y: 20..32)
    if modern {
        blit_opaque(&mut body, skin, (8, 20), (20, 52), (4, 12));
        blit_alpha(&mut body, skin, (8, 20), (4, 52), (4, 12));
    } else {
        blit_opaque_flipped_x(&mut body, skin, (8, 20), (4, 20), (4, 12));
    }

    (head, body)
}

fn default_skin_images(username: &str) -> (RgbaImage, RgbaImage) {
    let hash = md5::compute(username.trim().to_ascii_lowercase().as_bytes()).0;
    let palettes = [
        (
            Color32::from_rgb(59, 130, 246),
            Color32::from_rgb(30, 64, 175),
        ),
        (
            Color32::from_rgb(139, 92, 246),
            Color32::from_rgb(91, 33, 182),
        ),
        (
            Color32::from_rgb(16, 185, 129),
            Color32::from_rgb(6, 95, 70),
        ),
        (
            Color32::from_rgb(245, 158, 11),
            Color32::from_rgb(146, 64, 14),
        ),
        (
            Color32::from_rgb(244, 63, 94),
            Color32::from_rgb(159, 18, 57),
        ),
    ];
    let (shirt, trim) = palettes[(hash[0] as usize) % palettes.len()];
    let skin_tones = [
        Rgba([224, 181, 145, 255]),
        Rgba([198, 148, 108, 255]),
        Rgba([241, 205, 176, 255]),
        Rgba([150, 104, 72, 255]),
    ];
    let hair_tones = [
        Rgba([45, 32, 24, 255]),
        Rgba([28, 30, 42, 255]),
        Rgba([94, 58, 34, 255]),
        Rgba([186, 128, 54, 255]),
    ];
    let face = skin_tones[(hash[1] as usize) % skin_tones.len()];
    let hair = hair_tones[(hash[2] as usize) % hair_tones.len()];
    let eye = Rgba([shirt.r(), shirt.g(), shirt.b(), 255]);
    let white = Rgba([245, 248, 255, 255]);
    let mouth = Rgba([156, 104, 82, 255]);

    let mut head = RgbaImage::from_pixel(8, 8, face);
    for x in 0..8 {
        head.put_pixel(x, 0, hair);
        head.put_pixel(x, 1, hair);
    }
    head.put_pixel(0, 2, hair);
    head.put_pixel(7, 2, hair);
    // eyes
    head.put_pixel(1, 4, white);
    head.put_pixel(2, 4, eye);
    head.put_pixel(5, 4, eye);
    head.put_pixel(6, 4, white);
    // nose/mouth
    head.put_pixel(3, 5, mouth);
    head.put_pixel(4, 5, mouth);
    head.put_pixel(2, 6, mouth);
    head.put_pixel(5, 6, mouth);

    let mut body = RgbaImage::new(16, 32);
    for y in 0..8 {
        for x in 0..8 {
            body.put_pixel(4 + x, y, *head.get_pixel(x, y));
        }
    }
    let shirt_px = Rgba([shirt.r(), shirt.g(), shirt.b(), 255]);
    let trim_px = Rgba([trim.r(), trim.g(), trim.b(), 255]);
    let pants_px = Rgba([38, 52, 82, 255]);
    let shoe_px = Rgba([30, 34, 42, 255]);
    for y in 8..20 {
        for x in 4..12 {
            body.put_pixel(x, y, if y == 19 { trim_px } else { shirt_px });
        }
        for x in [0, 1, 2, 3, 12, 13, 14, 15] {
            body.put_pixel(x, y, if y < 13 { shirt_px } else { face });
        }
    }
    for y in 20..32 {
        for x in 4..12 {
            body.put_pixel(x, y, if y >= 30 { shoe_px } else { pants_px });
        }
    }
    (head, body)
}

fn blit_opaque(
    dst: &mut RgbaImage,
    src: &RgbaImage,
    dst_xy: (u32, u32),
    src_xy: (u32, u32),
    size: (u32, u32),
) {
    for dy in 0..size.1 {
        for dx in 0..size.0 {
            let mut px = *src.get_pixel(src_xy.0 + dx, src_xy.1 + dy);
            px[3] = 255;
            dst.put_pixel(dst_xy.0 + dx, dst_xy.1 + dy, px);
        }
    }
}

fn blit_opaque_flipped_x(
    dst: &mut RgbaImage,
    src: &RgbaImage,
    dst_xy: (u32, u32),
    src_xy: (u32, u32),
    size: (u32, u32),
) {
    for dy in 0..size.1 {
        for dx in 0..size.0 {
            let mut px = *src.get_pixel(src_xy.0 + (size.0 - 1 - dx), src_xy.1 + dy);
            px[3] = 255;
            dst.put_pixel(dst_xy.0 + dx, dst_xy.1 + dy, px);
        }
    }
}

fn blit_alpha(
    dst: &mut RgbaImage,
    src: &RgbaImage,
    dst_xy: (u32, u32),
    src_xy: (u32, u32),
    size: (u32, u32),
) {
    for dy in 0..size.1 {
        for dx in 0..size.0 {
            let over = *src.get_pixel(src_xy.0 + dx, src_xy.1 + dy);
            let a = over[3] as f32 / 255.0;
            if a <= 0.01 {
                continue;
            }
            let under = *dst.get_pixel(dst_xy.0 + dx, dst_xy.1 + dy);
            let inv = 1.0 - a;
            let blended = Rgba([
                (over[0] as f32 * a + under[0] as f32 * inv).round() as u8,
                (over[1] as f32 * a + under[1] as f32 * inv).round() as u8,
                (over[2] as f32 * a + under[2] as f32 * inv).round() as u8,
                255,
            ]);
            dst.put_pixel(dst_xy.0 + dx, dst_xy.1 + dy, blended);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_64x64_and_64x32_skins() {
        // Transparent hat layer (alpha=0) so base face pixel (8, 8) shows through.
        let mut modern = RgbaImage::from_pixel(64, 64, Rgba([10, 20, 30, 0]));
        modern.put_pixel(8, 8, Rgba([200, 100, 50, 255]));
        let (head, body) = extract_head_and_body(&modern);
        assert_eq!(head.dimensions(), (8, 8));
        assert_eq!(body.dimensions(), (16, 32));
        assert_eq!(*head.get_pixel(0, 0), Rgba([200, 100, 50, 255]));

        let legacy = RgbaImage::from_pixel(64, 32, Rgba([40, 50, 60, 255]));
        let (head_l, body_l) = extract_head_and_body(&legacy);
        assert_eq!(head_l.dimensions(), (8, 8));
        assert_eq!(body_l.dimensions(), (16, 32));
    }
}
