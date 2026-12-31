use eframe::egui::{self, Color32, CornerRadius, Pos2, Stroke, Vec2};
use std::f32::consts::{PI, TAU};

pub const BRAND_BG: Color32 = Color32::from_rgb(0x14, 0x1a, 0x22);
pub const BRAND_SURFACE: Color32 = Color32::from_rgb(0x23, 0x2d, 0x3a);
pub const BRAND_GREEN: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x97);

/// Paints the Stash logo vector icon cleanly at any square size.
pub fn paint_logo(ui: &mut egui::Ui, size: f32) {
    paint_logo_with_bg(ui, size, BRAND_SURFACE);
}

pub fn paint_logo_with_bg(ui: &mut egui::Ui, size: f32, bg: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let painter = ui.painter();
    let s = size / 512.0;

    // Rounded background rect (rx = 120)
    painter.rect_filled(rect, CornerRadius::same((120.0 * s).round() as u8), bg);

    let center = rect.center();
    let radius = 142.0 * s;
    let ring_stroke = Stroke::new(68.0 * s, BRAND_GREEN);

    // Two symmetric arcs matching stroke-dasharray="412 34.1" rotated -60 deg
    let arc_span = 412.0_f32 / 142.0_f32;
    let start_1 = -60.0_f32.to_radians();
    let start_2 = 120.0_f32.to_radians();
    paint_arc(painter, center, radius, start_1, start_1 + arc_span, ring_stroke);
    paint_arc(painter, center, radius, start_2, start_2 + arc_span, ring_stroke);

    // White downward arrow: M256 190 V300 and M212 260 L256 304 L300 260
    let p = |x: f32, y: f32| Pos2::new(rect.min.x + x * s, rect.min.y + y * s);
    let arrow_width = 38.0 * s;
    let arrow_stroke = Stroke::new(arrow_width, Color32::WHITE);
    let cap_r = arrow_width * 0.5;

    let top = p(256.0, 190.0);
    let stem_bot = p(256.0, 300.0);
    let left = p(212.0, 260.0);
    let tip = p(256.0, 304.0);
    let right = p(300.0, 260.0);

    painter.line_segment([top, stem_bot], arrow_stroke);
    painter.line_segment([left, tip], arrow_stroke);
    painter.line_segment([tip, right], arrow_stroke);

    // Round caps & join
    for pt in [top, left, tip, right] {
        painter.circle_filled(pt, cap_r, Color32::WHITE);
    }
}

fn paint_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    stroke: Stroke,
) {
    let steps = 40;
    let mut points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_angle + (end_angle - start_angle) * t;
        points.push(Pos2::new(center.x + radius * a.cos(), center.y + radius * a.sin()));
    }
    painter.add(egui::Shape::line(points, stroke));
}

/// Rasterizes the Stash SVG icon into an anti-aliased RGBA `egui::IconData` for the window/taskbar.
pub fn window_icon() -> egui::IconData {
    let size: u32 = 128;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let samples = 4;
    let inv_samples = 1.0 / (samples * samples) as f32;

    for py in 0..size {
        for px in 0..size {
            let mut r_acc = 0.0f32;
            let mut g_acc = 0.0f32;
            let mut b_acc = 0.0f32;
            let mut a_acc = 0.0f32;

            for sy in 0..samples {
                for sx in 0..samples {
                    let u = ((px as f32 + (sx as f32 + 0.5) / samples as f32) / size as f32) * 512.0;
                    let v = ((py as f32 + (sy as f32 + 0.5) / samples as f32) / size as f32) * 512.0;
                    let [r, g, b, a] = sample_svg(u, v);
                    r_acc += r * a;
                    g_acc += g * a;
                    b_acc += b * a;
                    a_acc += a;
                }
            }

            let a = a_acc * inv_samples;
            let idx = ((py * size + px) * 4) as usize;
            if a > 0.0 {
                rgba[idx] = ((r_acc * inv_samples / a).clamp(0.0, 1.0) * 255.0) as u8;
                rgba[idx + 1] = ((g_acc * inv_samples / a).clamp(0.0, 1.0) * 255.0) as u8;
                rgba[idx + 2] = ((b_acc * inv_samples / a).clamp(0.0, 1.0) * 255.0) as u8;
                rgba[idx + 3] = (a.clamp(0.0, 1.0) * 255.0) as u8;
            }
        }
    }

    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

fn sample_svg(x: f32, y: f32) -> [f32; 4] {
    // 1. Rounded rect background (0..512, rx=120)
    if sdf_round_rect(x - 256.0, y - 256.0, 256.0, 256.0, 120.0) > 0.0 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    let mut color = [0x14 as f32 / 255.0, 0x1a as f32 / 255.0, 0x22 as f32 / 255.0, 1.0];

    // 2. Dashed ring: r=142, stroke-width=68 => inner=108, outer=176
    let dx = x - 256.0;
    let dy = y - 256.0;
    let dist = (dx * dx + dy * dy).sqrt();
    if (dist - 142.0).abs() <= 34.0 {
        // Angle rotated by +60 deg to undo transform="rotate(-60 256 256)"
        let mut angle = dy.atan2(dx) + 60.0_f32.to_radians();
        angle = angle.rem_euclid(TAU);
        let half = angle.rem_euclid(PI);
        let arc_span = 412.0_f32 / 142.0_f32;
        if half <= arc_span {
            color = [0x3d as f32 / 255.0, 0xdc as f32 / 255.0, 0x97 as f32 / 255.0, 1.0];
        }
    }

    // 3. White arrow (stroke-width 38 => radius 19)
    let d1 = dist_to_segment(x, y, 256.0, 190.0, 256.0, 300.0);
    let d2 = dist_to_segment(x, y, 212.0, 260.0, 256.0, 304.0);
    let d3 = dist_to_segment(x, y, 256.0, 304.0, 300.0, 260.0);
    if d1.min(d2).min(d3) <= 19.0 {
        color = [1.0, 1.0, 1.0, 1.0];
    }

    color
}

fn sdf_round_rect(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - (bx - r);
    let qy = py.abs() - (by - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

fn dist_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 0.0 {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cx = ax + t * vx;
    let cy = ay + t * vy;
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

