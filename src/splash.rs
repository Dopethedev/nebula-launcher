//! Animated cosmic opening screen ("Nebula" singularity + accretion rings).
//!
//! Plays briefly when the launcher starts so the window appears immediately
//! while background services (e.g. Iroh P2P networking) finish binding, then
//! cross-fades cleanly into the main launcher or first-run wizard.

use std::{
    f32::consts::{PI, TAU},
    time::Instant,
};

use eframe::egui::{
    self, Align2, Color32, Context, FontFamily, FontId, Order, Pos2, Rect, Shape, Stroke,
    StrokeKind,
    epaint::{Mesh, Vertex, WHITE_UV},
    pos2, vec2,
};

use crate::theme;

/// Total duration of the opening sequence (main choreography + portal dissolve).
pub const TOTAL_DURATION_SECS: f32 = 2.25;
/// Duration of the final cross-fade dissolve into the main UI.
pub const FADE_OUT_SECS: f32 = 0.42;
/// Timestamp when the cross-fade begins.
const FADE_START_SECS: f32 = TOTAL_DURATION_SECS - FADE_OUT_SECS;

/// Live startup context surfaced on the splash screen's status ticker.
#[derive(Clone, Copy, Debug)]
pub struct SplashStatus<'a> {
    pub friends_ready: bool,
    pub friends_enabled: bool,
    pub skin_server_ready: bool,
    pub reduce_motion: bool,
    pub show_opening_animation: bool,
    pub version: &'a str,
}

/// Stateful controller for the launcher opening animation.
#[derive(Debug)]
pub struct SplashScreen {
    started_at: Option<Instant>,
    finished: bool,
    /// Optional artificial elapsed override for deterministic tests.
    #[cfg(test)]
    test_elapsed_secs: Option<f32>,
}

impl Default for SplashScreen {
    fn default() -> Self {
        Self::new(true)
    }
}

impl SplashScreen {
    pub fn new(enabled: bool) -> Self {
        Self {
            started_at: None,
            finished: !enabled,
            #[cfg(test)]
            test_elapsed_secs: None,
        }
    }

    /// Replay the opening animation from the beginning (e.g. from Settings).
    pub fn restart(&mut self) {
        self.started_at = Some(Instant::now());
        self.finished = false;
        #[cfg(test)]
        {
            self.test_elapsed_secs = None;
        }
    }

    #[cfg(test)]
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Whether the main UI should be rendered underneath the splash this frame.
    /// During the initial choreography we skip rendering the dashboard to keep
    /// the intro crisp; during the final cross-fade we render both so the
    /// launcher reveals smoothly underneath.
    pub fn should_render_underlay(&self) -> bool {
        if self.finished {
            return true;
        }
        self.current_elapsed() >= FADE_START_SECS
    }

    fn current_elapsed(&self) -> f32 {
        #[cfg(test)]
        if let Some(secs) = self.test_elapsed_secs {
            return secs.max(0.0);
        }
        self.started_at
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0)
    }

    /// Advance and paint the opening animation overlay when active.
    pub fn show(&mut self, ctx: &Context, status: SplashStatus<'_>) {
        if self.finished {
            return;
        }

        // Respect accessibility preference or disabled setting immediately.
        if status.reduce_motion || !status.show_opening_animation {
            self.finished = true;
            return;
        }

        if self.started_at.is_none() {
            self.started_at = Some(Instant::now());
        }

        let elapsed = self.current_elapsed();
        if elapsed >= TOTAL_DURATION_SECS {
            self.finished = true;
            return;
        }

        // Allow skipping via Space / Enter / Escape.
        let key_skip = ctx.input(|i| {
            i.key_pressed(egui::Key::Space)
                || i.key_pressed(egui::Key::Enter)
                || i.key_pressed(egui::Key::Escape)
        });
        if key_skip {
            self.trigger_skip(elapsed);
            if self.finished {
                return;
            }
        }

        let elapsed = self.current_elapsed();
        let exit_t = ((elapsed - FADE_START_SECS) / FADE_OUT_SECS).clamp(0.0, 1.0);
        let exit_ease = ease_in_out_cubic(exit_t);
        let master_alpha = 1.0 - exit_ease;
        let exit_scale = 1.0 + 0.12 * exit_ease;

        let rect = ctx.content_rect();
        if rect.width() <= 1.0 || rect.height() <= 1.0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            return;
        }

        let mut clicked_skip = false;
        egui::Area::new(egui::Id::new("nebula_opening_splash"))
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_clip_rect(rect);
                let response = ui.allocate_rect(rect, egui::Sense::click());
                if response.clicked() {
                    clicked_skip = true;
                }
                paint_splash(
                    ui.painter(),
                    rect,
                    theme::palette(ctx),
                    elapsed,
                    master_alpha,
                    exit_scale,
                    exit_ease,
                    &status,
                );
            });

        if clicked_skip {
            self.trigger_skip(elapsed);
        }

        if !self.finished {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// Smoothly jump into the dissolve phase on first skip, or finish immediately
    /// if the user clicks/presses skip again during the fade-out.
    fn trigger_skip(&mut self, elapsed: f32) {
        if elapsed >= FADE_START_SECS {
            self.finished = true;
            return;
        }
        let target = std::time::Duration::from_secs_f32(FADE_START_SECS);
        match Instant::now().checked_sub(target) {
            Some(ts) => self.started_at = Some(ts),
            None => self.finished = true,
        }
        #[cfg(test)]
        if self.test_elapsed_secs.is_some() {
            self.test_elapsed_secs = Some(FADE_START_SECS);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_splash(
    painter: &egui::Painter,
    rect: Rect,
    p: theme::Palette,
    elapsed: f32,
    alpha: f32,
    exit_scale: f32,
    exit_ease: f32,
    status: &SplashStatus<'_>,
) {
    // 1. Deep cosmic backdrop + cinematic vignette.
    painter.rect_filled(rect, 0.0, fade(p.background, alpha));
    if !p.is_light {
        paint_vignette(painter, rect, alpha);
    }

    let center = pos2(rect.center().x, rect.center().y - 30.0);
    let min_span = rect.width().min(rect.height()).max(340.0);

    // 2. Drifting volumetric nebula clouds + central atmospheric bloom.
    paint_nebula_clouds(painter, center, min_span, p, elapsed, alpha, exit_scale);

    // 3. Two-layer parallax starfield with cross-flare hero stars.
    let warp_in = ease_out_cubic((elapsed / 1.35).clamp(0.0, 1.0));
    let star_fade = ease_out_cubic((elapsed / 0.45).clamp(0.0, 1.0)) * alpha;
    paint_starfield(
        painter, rect, center, p, elapsed, warp_in, exit_scale, star_fade,
    );

    // 4. Inward energy convergence streaks (0.00s..0.44s) -> ignition flash + dual shockwaves.
    paint_convergence_and_ignition(painter, center, p, elapsed, alpha, exit_scale);

    // 5. Centerpiece: Nebula dual counter-tilted accretion rings + gravitational core.
    paint_singularity(painter, center, p, elapsed, alpha, exit_scale);

    // 6. Kinetic staggered wordmark + sheen + expanding accent divider + subtitle.
    let wordmark_y = center.y + 92.0 * (1.0 + 0.04 * exit_ease);
    paint_wordmark(
        painter,
        center.x,
        wordmark_y,
        p,
        elapsed,
        alpha,
        status.version,
    );

    // 7. Gradient progress capsule + traveling shimmer + plasma tip + live status.
    paint_progress_capsule(
        painter,
        rect,
        center.x,
        wordmark_y + 70.0,
        p,
        elapsed,
        alpha,
        status,
    );

    // 8. Unobtrusive skip hint at the bottom.
    let hint_t = ease_out_cubic(((elapsed - 0.72) / 0.45).clamp(0.0, 1.0));
    if hint_t > 0.01 && rect.height() > 320.0 {
        painter.text(
            pos2(rect.center().x, rect.bottom() - 26.0),
            Align2::CENTER_CENTER,
            "Click or press Space to skip",
            FontId::new(11.0, FontFamily::Proportional),
            fade(p.muted, 0.50 * hint_t * alpha),
        );
    }
}

fn paint_vignette(painter: &egui::Painter, rect: Rect, alpha: f32) {
    let mut mesh = Mesh::default();
    let edge = fade(Color32::BLACK, 0.52 * alpha);
    let mid = Color32::TRANSPARENT;
    let c = rect.center();

    // Center vertex (transparent) + 4 corner vertices (darkened) for radial vignette.
    mesh.vertices.push(Vertex {
        pos: c,
        uv: WHITE_UV,
        color: mid,
    });
    for corner in [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ] {
        mesh.vertices.push(Vertex {
            pos: corner,
            uv: WHITE_UV,
            color: edge,
        });
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh.add_triangle(0, 3, 4);
    mesh.add_triangle(0, 4, 1);
    painter.add(Shape::mesh(mesh));
}

fn paint_nebula_clouds(
    painter: &egui::Painter,
    center: Pos2,
    min_span: f32,
    p: theme::Palette,
    elapsed: f32,
    alpha: f32,
    exit_scale: f32,
) {
    let bloom_in = ease_out_cubic(((elapsed - 0.08) / 0.80).clamp(0.0, 1.0));
    let breathe = 1.0 + 0.04 * (elapsed * 2.4).sin();
    let base_r = min_span * 0.25 * bloom_in * exit_scale * breathe;

    // Orbiting asymmetric nebula puffs for atmospheric depth.
    for (idx, (dist, angle_offset, speed, r_mul, color, layer_alpha)) in [
        (0.24, 0.4, 0.30, 1.45, p.accent, 0.065),
        (0.28, 2.5, -0.25, 1.25, p.border_glow, 0.060),
        (0.20, 4.4, 0.38, 1.05, p.accent_icon, 0.055),
    ]
    .into_iter()
    .enumerate()
    {
        let theta = angle_offset + elapsed * speed + idx as f32 * 0.5;
        let offset = vec2(
            theta.cos() * base_r * dist,
            theta.sin() * base_r * dist * 0.65,
        );
        painter.circle_filled(
            center + offset,
            base_r * r_mul,
            fade(color, layer_alpha * alpha),
        );
    }

    // Concentric central bloom layers.
    for (radius_mul, color, layer_alpha) in [
        (1.95, p.accent, 0.045),
        (1.42, p.accent, 0.075),
        (1.00, p.accent_icon, 0.11),
        (0.58, p.border_glow, 0.16),
    ] {
        painter.circle_filled(
            center,
            base_r * radius_mul,
            fade(color, layer_alpha * alpha),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_starfield(
    painter: &egui::Painter,
    rect: Rect,
    center: Pos2,
    p: theme::Palette,
    elapsed: f32,
    warp_in: f32,
    exit_scale: f32,
    alpha: f32,
) {
    if alpha <= 0.01 {
        return;
    }
    const STAR_COUNT: usize = 46;
    let half_w = rect.width() * 0.50;
    let half_h = rect.height() * 0.50;
    let golden_angle = 2.399_963_2_f32;

    for i in 0..STAR_COUNT {
        let fi = i as f32;
        let near = i % 3 == 0;
        let angle = fi * golden_angle + 0.37 + elapsed * if near { 0.025 } else { 0.010 };
        let base_r = 0.16 + 0.83 * ((fi + 0.5) / STAR_COUNT as f32).sqrt();
        let zoom = if near {
            (0.68 + 0.32 * warp_in) * (1.0 + (exit_scale - 1.0) * 1.4)
        } else {
            (0.82 + 0.18 * warp_in) * exit_scale
        };
        let r = base_r * zoom;
        let pos = pos2(
            center.x + angle.cos() * half_w * r,
            center.y + angle.sin() * half_h * r,
        );
        if !rect.contains(pos) {
            continue;
        }

        let twinkle = 0.45 + 0.55 * (elapsed * (1.7 + (i % 6) as f32 * 0.45) + fi * 1.3).sin();
        let star_r = if near {
            1.15 + (i % 3) as f32 * 0.45
        } else {
            0.70 + (i % 2) as f32 * 0.35
        };
        let color = if i % 5 == 0 { p.accent_icon } else { p.text };
        let star_alpha = if near { 0.42 } else { 0.24 } * twinkle * alpha;
        painter.circle_filled(pos, star_r, fade(color, star_alpha));

        // 4-point sparkle flare on select bright hero stars.
        if near && i % 6 == 0 {
            let flare_len = 4.5 + 2.5 * twinkle;
            let flare_color = fade(color, 0.32 * twinkle * alpha);
            painter.line_segment(
                [pos - vec2(flare_len, 0.0), pos + vec2(flare_len, 0.0)],
                Stroke::new(0.8_f32, flare_color),
            );
            painter.line_segment(
                [pos - vec2(0.0, flare_len), pos + vec2(0.0, flare_len)],
                Stroke::new(0.8_f32, flare_color),
            );
        }
    }
}

fn paint_convergence_and_ignition(
    painter: &egui::Painter,
    center: Pos2,
    p: theme::Palette,
    elapsed: f32,
    alpha: f32,
    exit_scale: f32,
) {
    // Inward energy streaks collapsing into the singularity (0.00s..0.42s).
    if elapsed < 0.44 {
        let t = (elapsed / 0.42).clamp(0.0, 1.0);
        let ease = ease_in_cubic(t);
        let streak_alpha = (1.0 - t * 0.35) * (t * 4.0).clamp(0.0, 1.0) * 0.65 * alpha;
        const STREAKS: usize = 12;
        for i in 0..STREAKS {
            let angle = (i as f32 / STREAKS as f32) * TAU + 0.22;
            let head_r = (145.0 * (1.0 - ease)).max(4.0);
            let tail_r = (head_r + 28.0 * (1.0 - t)).min(165.0);
            let dir = vec2(angle.cos(), angle.sin());
            let color = if i % 2 == 0 {
                p.accent_icon
            } else {
                p.border_glow
            };
            painter.line_segment(
                [center + dir * tail_r, center + dir * head_r],
                Stroke::new(1.5_f32, fade(color, streak_alpha)),
            );
        }
    }

    // Ignition flash right as streaks converge (0.14s..0.52s).
    if (0.14..0.55).contains(&elapsed) {
        let ft = ((elapsed - 0.14) / 0.41).clamp(0.0, 1.0);
        let flash_alpha = (1.0 - ft).powi(2) * 0.85 * alpha;
        let flash_r = 4.0 + 34.0 * ease_out_cubic(ft);
        painter.circle_filled(center, flash_r, fade(p.accent_icon, 0.35 * flash_alpha));
        painter.circle_filled(center, flash_r * 0.45, fade(Color32::WHITE, flash_alpha));
    }

    // Dual expanding shockwave rings.
    for (start, duration, max_r, color, width, max_op) in [
        (
            0.18_f32,
            0.85_f32,
            138.0_f32,
            p.accent_icon,
            2.0_f32,
            0.58_f32,
        ),
        (
            0.28_f32,
            0.90_f32,
            108.0_f32,
            p.border_glow,
            1.4_f32,
            0.42_f32,
        ),
    ] {
        if elapsed >= start && elapsed <= start + duration {
            let wt = ((elapsed - start) / duration).clamp(0.0, 1.0);
            let wr = 14.0 + max_r * ease_out_cubic(wt) * exit_scale;
            let wa = (1.0 - wt).powf(2.2) * max_op * alpha;
            painter.circle_stroke(
                center,
                wr,
                Stroke::new(width * (1.0 - wt * 0.45), fade(color, wa)),
            );
        }
    }
}

fn paint_singularity(
    painter: &egui::Painter,
    center: Pos2,
    p: theme::Palette,
    elapsed: f32,
    alpha: f32,
    exit_scale: f32,
) {
    let core_in = ease_out_back(((elapsed - 0.16) / 0.50).clamp(0.0, 1.0));
    let ring_in = ease_out_cubic(((elapsed - 0.22) / 0.62).clamp(0.0, 1.0));
    let outer_sweep = ease_in_out_cubic(((elapsed - 0.28) / 0.72).clamp(0.0, 1.0));

    let core_r = 26.0 * core_in * exit_scale;
    let rx = 66.0 * (0.50 + 0.50 * ring_in) * exit_scale;
    let ry = 19.0 * (0.50 + 0.50 * ring_in) * exit_scale;
    let tilt = -0.28_f32; // Nebula's signature -16 deg tilt

    let outer_rx = 82.0 * (0.65 + 0.35 * ring_in) * exit_scale;
    let outer_ry = 25.0 * (0.65 + 0.35 * ring_in) * exit_scale;
    let outer_tilt = 0.20_f32;

    let ring_alpha = ring_in * alpha;
    if ring_alpha > 0.01 {
        // Secondary outer orbital sweep (back arc).
        if outer_sweep > 0.02 {
            let max_end = PI + PI * outer_sweep;
            paint_tilted_arc(
                painter,
                center,
                outer_rx,
                outer_ry,
                outer_tilt,
                PI,
                max_end.min(TAU),
                fade(p.border_glow, 0.32 * ring_alpha),
                1.2_f32,
            );
        }

        // Primary accretion ring (back arc behind the event horizon).
        paint_tilted_arc(
            painter,
            center,
            rx,
            ry,
            tilt,
            PI,
            TAU,
            fade(p.border_glow, 0.34 * ring_alpha),
            7.0_f32,
        );
        paint_tilted_arc(
            painter,
            center,
            rx,
            ry,
            tilt,
            PI,
            TAU,
            fade(p.accent_icon, 0.78 * ring_alpha),
            2.2_f32,
        );
    }

    // Event horizon disc + gravitational lens rim.
    if core_r > 0.5 {
        let horizon_fill = if p.is_light { p.text } else { Color32::BLACK };
        let core_op = core_in.clamp(0.0, 1.0);
        painter.circle_filled(center, core_r + 5.0, fade(p.accent, 0.24 * core_op * alpha));
        painter.circle_filled(center, core_r, fade(horizon_fill, alpha));
        painter.circle_stroke(
            center,
            core_r,
            Stroke::new(2.2_f32, fade(p.border_glow, 0.90 * core_op * alpha)),
        );
        // Subtle inner photon ring glint.
        painter.circle_stroke(
            center,
            (core_r - 2.2).max(1.0),
            Stroke::new(0.8_f32, fade(p.accent_icon, 0.45 * core_op * alpha)),
        );
    }

    if ring_alpha > 0.01 {
        // Primary accretion ring (front arc wrapping over the event horizon).
        paint_tilted_arc(
            painter,
            center,
            rx,
            ry,
            tilt,
            0.0,
            PI,
            fade(p.accent_icon, 0.28 * ring_alpha),
            7.5_f32,
        );
        paint_tilted_arc(
            painter,
            center,
            rx,
            ry,
            tilt,
            0.0,
            PI,
            fade(p.accent_icon, 0.95 * ring_alpha),
            2.5_f32,
        );
        // Relativistic bright approaching-limb highlight on left-front quadrant.
        paint_tilted_arc(
            painter,
            center,
            rx,
            ry,
            tilt,
            0.45,
            2.25,
            fade(Color32::WHITE, 0.42 * ring_alpha),
            1.4_f32,
        );

        // Secondary outer orbital ring (front arc).
        if outer_sweep > 0.02 {
            let front_end = (PI * outer_sweep * 1.4).min(PI);
            paint_tilted_arc(
                painter,
                center,
                outer_rx,
                outer_ry,
                outer_tilt,
                0.0,
                front_end,
                fade(p.accent_icon, 0.36 * ring_alpha),
                1.2_f32,
            );
        }

        // Primary orbiting luminous mote with 10-step ribbon trail.
        let orbit_theta = -0.50 + elapsed * 2.75;
        paint_orbital_mote(
            painter,
            center,
            rx,
            ry,
            tilt,
            orbit_theta,
            p.accent_icon,
            Color32::WHITE,
            2.6,
            ring_alpha,
        );

        // Smaller counter-orbiting satellite mote on the outer ring.
        if outer_sweep > 0.35 {
            let sat_alpha = ((outer_sweep - 0.35) / 0.65).clamp(0.0, 1.0) * ring_alpha;
            let sat_theta = 2.1 - elapsed * 1.85;
            paint_orbital_mote(
                painter,
                center,
                outer_rx,
                outer_ry,
                outer_tilt,
                sat_theta,
                p.border_glow,
                p.accent_icon,
                1.8,
                sat_alpha * 0.85,
            );
        }
    }

    // Signature upper-right 4-point star gleam (echoing theme::mark).
    let gleam_t = ease_out_back(((elapsed - 0.42) / 0.38).clamp(0.0, 1.0));
    if gleam_t > 0.01 {
        let gleam_pos = center + vec2(38.0, -34.0) * exit_scale;
        let twinkle = 0.78 + 0.22 * (elapsed * 5.2).sin();
        let arm = 7.0 * gleam_t;
        painter.circle_filled(
            gleam_pos,
            5.5 * gleam_t,
            fade(p.accent_icon, 0.28 * twinkle * alpha),
        );
        painter.line_segment(
            [gleam_pos - vec2(arm, 0.0), gleam_pos + vec2(arm, 0.0)],
            Stroke::new(1.1_f32, fade(p.text, 0.85 * twinkle * alpha)),
        );
        painter.line_segment(
            [gleam_pos - vec2(0.0, arm), gleam_pos + vec2(0.0, arm)],
            Stroke::new(1.1_f32, fade(p.text, 0.85 * twinkle * alpha)),
        );
        painter.circle_filled(
            gleam_pos,
            2.2 * gleam_t,
            fade(Color32::WHITE, twinkle * alpha),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_orbital_mote(
    painter: &egui::Painter,
    center: Pos2,
    rx: f32,
    ry: f32,
    tilt: f32,
    theta: f32,
    trail_color: Color32,
    head_color: Color32,
    head_radius: f32,
    alpha: f32,
) {
    const TRAIL_STEPS: usize = 10;
    for step in (0..TRAIL_STEPS).rev() {
        let frac = 1.0 - step as f32 / TRAIL_STEPS as f32;
        let a = theta - step as f32 * 0.075;
        let pt = tilted_ellipse_point(center, rx, ry, tilt, a);
        painter.circle_filled(
            pt,
            0.8 + head_radius * 0.75 * frac,
            fade(trail_color, 0.52 * frac * frac * alpha),
        );
    }
    let head = tilted_ellipse_point(center, rx, ry, tilt, theta);
    painter.circle_filled(head, head_radius * 2.2, fade(trail_color, 0.30 * alpha));
    painter.circle_filled(head, head_radius, fade(head_color, alpha));
}

fn paint_wordmark(
    painter: &egui::Painter,
    center_x: f32,
    wordmark_y: f32,
    p: theme::Palette,
    elapsed: f32,
    alpha: f32,
    version: &str,
) {
    const WORD: &str = "Nebula";
    let font = FontId::new(38.0, FontFamily::Name("bold".into()));
    let full_w = painter
        .layout_no_wrap(WORD.to_owned(), font.clone(), p.text)
        .size()
        .x;
    let start_x = center_x - full_w * 0.5;

    // Specular sheen position sweeping across the wordmark from left to right.
    let sheen_x = ((elapsed - 0.88) / 0.55).clamp(-0.2, 1.2);

    for (idx, (byte_idx, ch)) in WORD.char_indices().enumerate() {
        let delay = 0.42 + idx as f32 * 0.042;
        let lt = ease_out_cubic(((elapsed - delay) / 0.42).clamp(0.0, 1.0));
        if lt <= 0.01 {
            continue;
        }
        let prev_w = if byte_idx == 0 {
            0.0
        } else {
            painter
                .layout_no_wrap(WORD[..byte_idx].to_owned(), font.clone(), p.text)
                .size()
                .x
        };
        let char_norm = (prev_w / full_w.max(1.0)).clamp(0.0, 1.0);
        let sheen_boost = (1.0 - ((char_norm - sheen_x) * 4.5).abs()).clamp(0.0, 1.0);
        let base_color = if p.is_light {
            p.text.lerp_to_gamma(p.accent, sheen_boost * 0.45)
        } else {
            p.text.lerp_to_gamma(p.accent_icon, sheen_boost * 0.55)
        };
        let y_off = (1.0 - lt) * 16.0;
        let mut glyph = [0u8; 4];
        let glyph_str = ch.encode_utf8(&mut glyph);
        painter.text(
            pos2(start_x + prev_w, wordmark_y + y_off),
            Align2::LEFT_CENTER,
            glyph_str,
            font.clone(),
            fade(base_color, lt * alpha),
        );
    }

    // Expanding glowing hairline divider under "Nebula".
    let line_t = ease_out_cubic(((elapsed - 0.62) / 0.45).clamp(0.0, 1.0));
    if line_t > 0.01 {
        let half_len = 76.0 * line_t;
        let line_y = wordmark_y + 21.0;
        let mut mesh = Mesh::default();
        let edge_c = Color32::TRANSPARENT;
        let mid_c = fade(p.accent_icon, 0.72 * line_t * alpha);
        let h = 0.75_f32;
        for (x, color) in [
            (center_x - half_len, edge_c),
            (center_x, mid_c),
            (center_x + half_len, edge_c),
        ] {
            mesh.vertices.push(Vertex {
                pos: pos2(x, line_y - h),
                uv: WHITE_UV,
                color,
            });
            mesh.vertices.push(Vertex {
                pos: pos2(x, line_y + h),
                uv: WHITE_UV,
                color,
            });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(2, 1, 3);
        mesh.add_triangle(2, 3, 4);
        mesh.add_triangle(4, 3, 5);
        painter.add(Shape::mesh(mesh));
    }

    // Subtitle reveal.
    let sub_t = ease_out_cubic(((elapsed - 0.66) / 0.44).clamp(0.0, 1.0));
    if sub_t > 0.01 {
        let subtitle = format!("MINECRAFT: JAVA EDITION  •  v{version}");
        painter.text(
            pos2(center_x, wordmark_y + 37.0 + (1.0 - sub_t) * 7.0),
            Align2::CENTER_CENTER,
            subtitle,
            FontId::new(11.5, FontFamily::Name("semibold".into())),
            fade(p.muted, 0.88 * sub_t * alpha),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_progress_capsule(
    painter: &egui::Painter,
    rect: Rect,
    center_x: f32,
    bar_y: f32,
    p: theme::Palette,
    elapsed: f32,
    alpha: f32,
    status: &SplashStatus<'_>,
) {
    let bar_t = ease_out_cubic(((elapsed - 0.68) / 0.38).clamp(0.0, 1.0));
    if bar_t <= 0.01 {
        return;
    }
    let bar_alpha = bar_t * alpha;
    let progress = compute_visual_progress(elapsed);
    let bar_w = (rect.width() * 0.32).clamp(190.0, 264.0);
    let bar_h = 5.0;
    let bar_center = pos2(center_x, bar_y);
    let track_rect = Rect::from_center_size(bar_center, vec2(bar_w, bar_h));

    // Glass track + subtle outer border.
    painter.rect_filled(track_rect, 255.0, fade(p.elevated, 0.95 * bar_alpha));
    painter.rect_stroke(
        track_rect,
        255.0,
        Stroke::new(0.8_f32, fade(p.border, 0.65 * bar_alpha)),
        StrokeKind::Outside,
    );

    // Gradient fill bar (accent -> border_glow -> accent_icon).
    let fill_w = (bar_w * progress).max(bar_h);
    let fill_rect = Rect::from_min_size(track_rect.min, vec2(fill_w, bar_h));
    painter.rect_filled(fill_rect, 255.0, fade(p.accent, bar_alpha));

    if fill_w > bar_h + 2.0 {
        let mut grad = Mesh::default();
        let left_c = fade(p.accent, bar_alpha);
        let right_c = fade(p.accent_icon, bar_alpha);
        let inset = fill_rect.shrink2(vec2(1.5, 0.4));
        grad.vertices.push(Vertex {
            pos: inset.left_top(),
            uv: WHITE_UV,
            color: left_c,
        });
        grad.vertices.push(Vertex {
            pos: inset.left_bottom(),
            uv: WHITE_UV,
            color: left_c,
        });
        grad.vertices.push(Vertex {
            pos: inset.right_top(),
            uv: WHITE_UV,
            color: right_c,
        });
        grad.vertices.push(Vertex {
            pos: inset.right_bottom(),
            uv: WHITE_UV,
            color: right_c,
        });
        grad.add_triangle(0, 1, 2);
        grad.add_triangle(2, 1, 3);
        painter.add(Shape::mesh(grad));

        // Traveling shimmer glint along the filled bar.
        let shimmer_frac = ((elapsed * 1.15) % 1.35) - 0.15;
        if (0.0..=1.0).contains(&shimmer_frac) {
            let sx = fill_rect.left() + fill_w * shimmer_frac;
            let glint_w = (fill_w * 0.24).clamp(10.0, 34.0);
            let glint_rect = Rect::from_center_size(pos2(sx, bar_center.y), vec2(glint_w, bar_h))
                .intersect(fill_rect);
            if glint_rect.width() > 1.0 {
                painter.rect_filled(glint_rect, 255.0, fade(Color32::WHITE, 0.35 * bar_alpha));
            }
        }
    }

    // 3-layer plasma flare at the leading progress tip.
    let tip = pos2(fill_rect.right().min(track_rect.right()), bar_center.y);
    painter.circle_filled(tip, 8.0, fade(p.accent_icon, 0.16 * bar_alpha));
    painter.circle_filled(tip, 4.4, fade(p.accent_icon, 0.40 * bar_alpha));
    painter.circle_filled(tip, 2.2, fade(Color32::WHITE, 0.95 * bar_alpha));

    // Live status ticker.
    let label = status_message(elapsed, status);
    painter.text(
        pos2(center_x, bar_center.y + 19.0),
        Align2::CENTER_CENTER,
        label,
        FontId::new(12.0, FontFamily::Proportional),
        fade(p.muted, 0.88 * bar_alpha),
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_tilted_arc(
    painter: &egui::Painter,
    center: Pos2,
    rx: f32,
    ry: f32,
    tilt: f32,
    start_angle: f32,
    end_angle: f32,
    color: Color32,
    width: f32,
) {
    if end_angle <= start_angle {
        return;
    }
    const SEGMENTS: usize = 32;
    let points: Vec<Pos2> = (0..=SEGMENTS)
        .map(|i| {
            let t = i as f32 / SEGMENTS as f32;
            let theta = start_angle + (end_angle - start_angle) * t;
            tilted_ellipse_point(center, rx, ry, tilt, theta)
        })
        .collect();
    painter.add(Shape::line(points, Stroke::new(width, color)));
}

fn tilted_ellipse_point(center: Pos2, rx: f32, ry: f32, tilt: f32, theta: f32) -> Pos2 {
    let lx = rx * theta.cos();
    let ly = ry * theta.sin();
    let (sin_t, cos_t) = tilt.sin_cos();
    pos2(
        center.x + lx * cos_t - ly * sin_t,
        center.y + lx * sin_t + ly * cos_t,
    )
}

fn compute_visual_progress(elapsed: f32) -> f32 {
    let t = ((elapsed - 0.18) / (FADE_START_SECS - 0.26)).clamp(0.0, 1.0);
    ease_in_out_cubic(t)
}

fn status_message(elapsed: f32, status: &SplashStatus<'_>) -> &'static str {
    if elapsed < 0.65 {
        "Initializing workspace…"
    } else if elapsed < 1.25 {
        if status.friends_enabled && !status.friends_ready {
            "Starting encrypted P2P node…"
        } else if !status.skin_server_ready {
            "Starting offline skin bridge…"
        } else {
            "Loading instances & mod cache…"
        }
    } else if elapsed < 1.62 {
        "Preparing launcher…"
    } else {
        "Ready"
    }
}

fn fade(color: Color32, factor: f32) -> Color32 {
    if !factor.is_finite() {
        return Color32::TRANSPARENT;
    }
    color.gamma_multiply(factor.clamp(0.0, 1.0))
}

fn ease_in_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c1 = 1.701_58;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;

    fn sample_status() -> SplashStatus<'static> {
        SplashStatus {
            friends_ready: false,
            friends_enabled: true,
            skin_server_ready: true,
            reduce_motion: false,
            show_opening_animation: true,
            version: "0.1.14",
        }
    }

    #[test]
    fn reduce_motion_finishes_splash_immediately() {
        let mut status = sample_status();
        status.reduce_motion = true;
        let state = (SplashScreen::new(true), status);

        let mut harness = Harness::new_ui_state(
            |ui, (splash, status)| {
                splash.show(ui.ctx(), *status);
            },
            state,
        );
        harness.step();
        assert!(harness.state().0.is_finished());
        assert!(harness.state().0.should_render_underlay());
    }

    #[test]
    fn disabled_opening_animation_finishes_immediately() {
        let splash = SplashScreen::new(false);
        assert!(splash.is_finished());
        assert!(splash.should_render_underlay());

        let mut harness = Harness::new_ui_state(
            |ui, (splash, status)| {
                splash.show(ui.ctx(), *status);
            },
            (splash, sample_status()),
        );
        harness.step();
        assert!(harness.state().0.is_finished());
    }

    #[test]
    fn splash_renders_choreography_and_transitions_cleanly() {
        let mut splash = SplashScreen::new(true);
        splash.test_elapsed_secs = Some(0.05);
        assert!(!splash.should_render_underlay());

        let mut harness =
            Harness::new_ui_state(
                |ui,
                 (splash, status, fonts_ready): &mut (
                    SplashScreen,
                    SplashStatus<'static>,
                    bool,
                )| {
                    if !*fonts_ready {
                        theme::install_fonts(ui.ctx());
                        theme::apply_visuals(
                            ui.ctx(),
                            theme::ThemePreset::Obsidian,
                            theme::AccentPreset::ThemeDefault,
                            false,
                        );
                        *fonts_ready = true;
                        ui.ctx().request_repaint();
                        return;
                    }
                    splash.show(ui.ctx(), *status);
                },
                (splash, sample_status(), false),
            );
        harness.step(); // installs fonts for next frame

        // Sweep across all animation stages: convergence, ignition, rings, wordmark, shimmer, ready.
        for t in [0.05, 0.20, 0.38, 0.65, 1.05, 1.45, 1.78] {
            harness.state_mut().0.test_elapsed_secs = Some(t);
            harness.step();
            assert!(!harness.state().0.is_finished());
        }

        // Advance into the portal dissolve phase.
        harness.state_mut().0.test_elapsed_secs = Some(FADE_START_SECS + 0.12);
        assert!(harness.state().0.should_render_underlay());
        harness.step();
        assert!(!harness.state().0.is_finished());

        // Advance past total duration.
        harness.state_mut().0.test_elapsed_secs = Some(TOTAL_DURATION_SECS + 0.05);
        harness.step();
        assert!(harness.state().0.is_finished());
    }

    #[test]
    fn skip_jumps_to_fade_then_finishes_on_second_skip() {
        let mut splash = SplashScreen::new(true);
        splash.test_elapsed_secs = Some(0.30);
        splash.trigger_skip(0.30);
        assert!(!splash.is_finished());
        assert!(splash.should_render_underlay());

        let elapsed = splash.current_elapsed();
        splash.trigger_skip(elapsed);
        assert!(splash.is_finished());
    }
}
