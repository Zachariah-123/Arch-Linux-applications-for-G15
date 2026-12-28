use crate::protocol::{EffectMode, Rgb};
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};

/// Compute the live animated preview color of each zone for the glowing keyboard mockup.
pub fn preview_zone_colors(
    mode: EffectMode,
    zones: [Rgb; 4],
    secondary: Rgb,
    brightness: u8,
    speed: u8,
    time_secs: f32,
) -> [Color32; 4] {
    let br = (brightness.min(100) as f32) / 100.0;
    let freq = 0.4 + (speed.clamp(1, 100) as f32 / 100.0) * 2.4;
    let scale = |c: Rgb, mult: f32| -> Color32 {
        let m = (mult * br).clamp(0.0, 1.0);
        Color32::from_rgb(
            (c.r as f32 * m).round() as u8,
            (c.g as f32 * m).round() as u8,
            (c.b as f32 * m).round() as u8,
        )
    };
    let lerp = |a: Rgb, b: Rgb, t: f32| -> Color32 {
        let t = t.clamp(0.0, 1.0);
        Color32::from_rgb(
            ((a.r as f32 + (b.r as f32 - a.r as f32) * t) * br).round() as u8,
            ((a.g as f32 + (b.g as f32 - a.g as f32) * t) * br).round() as u8,
            ((a.b as f32 + (b.b as f32 - a.b as f32) * t) * br).round() as u8,
        )
    };

    match mode {
        EffectMode::Off => [Color32::from_rgb(24, 28, 36); 4],
        EffectMode::Static => zones.map(|c| scale(c, 1.0)),
        EffectMode::Breathing => {
            let s = (time_secs * freq * 1.4).sin() * 0.5 + 0.5;
            zones.map(|c| scale(c, 0.12 + 0.88 * s))
        }
        EffectMode::Pulse => {
            let p = ((time_secs * freq).sin() * 0.5 + 0.5).powf(2.2);
            zones.map(|c| scale(c, 0.15 + 0.85 * p))
        }
        EffectMode::Spectrum => {
            let hue = (time_secs * freq * 0.28).fract();
            let c = hsv_to_rgb(hue, 0.92, 1.0);
            [scale(c, 1.0); 4]
        }
        EffectMode::Rainbow => std::array::from_fn(|i| {
            let hue = (time_secs * freq * 0.35 + i as f32 * 0.22).fract();
            scale(hsv_to_rgb(hue, 0.92, 1.0), 1.0)
        }),
        EffectMode::Morph => {
            let t = (time_secs * freq * 1.1).sin() * 0.5 + 0.5;
            zones.map(|c| lerp(c, secondary, t))
        }
    }
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Rgb {
    let i = (h * 6.0).floor() as i32;
    let f = h * 6.0 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Rgb::new(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}

/// Interactive 4-zone Dell G15 keyboard visualizer. Returns `Some(zone_idx)` when a zone is clicked.
pub fn draw_keyboard(
    ui: &mut Ui,
    colors: [Color32; 4],
    selected_zone: usize,
    link_zones: bool,
    zone_ids: [u8; 4],
) -> Option<usize> {
    let desired = Vec2::new(ui.available_width().max(520.0), 210.0);
    let (outer, resp) = ui.allocate_exact_size(desired, Sense::click());
    let painter = ui.painter_at(outer);

    // Sleek dark chassis deck
    painter.rect_filled(outer, CornerRadius::same(16), Color32::from_rgb(12, 15, 22));
    painter.rect_stroke(
        outer,
        CornerRadius::same(16),
        Stroke::new(1.0_f32, Color32::from_rgb(36, 46, 66)),
        egui::StrokeKind::Inside,
    );

    let inner = outer.shrink2(egui::vec2(20.0, 22.0));
    let total_cols = 19.0_f32;
    let rows = 6.0_f32;
    let key_w = inner.width() / total_cols;
    let key_h = (inner.height() - 18.0) / rows;
    let gap = 3.0_f32;

    // Zone column spans on the Dell G15 5530 keyboard (including numpad)
    let zone_cols: [(f32, f32); 4] = [
        (0.0, 5.0),   // Zone 1: Esc..4 / Q..R / A..F / Z..V
        (5.0, 10.0),  // Zone 2: 5..9 / T..O / G..K / B..,
        (10.0, 15.0), // Zone 3: 0..Bksp / P..] / L..' / ..Shift
        (15.0, 19.0), // Zone 4: Numpad
    ];

    let mut clicked_zone = None;

    for (zi, (c0, c1)) in zone_cols.iter().enumerate() {
        let zx0 = inner.min.x + c0 * key_w;
        let zx1 = inner.min.x + c1 * key_w;
        let zrect = Rect::from_min_max(
            Pos2::new(zx0, inner.min.y),
            Pos2::new(zx1, inner.min.y + rows * key_h),
        );
        let col = colors[zi];
        let is_sel = link_zones || selected_zone == zi;

        // Ambient backlight glow bleeding between keycaps
        painter.rect_filled(
            zrect.shrink(1.0),
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 44),
        );

        // Draw keycap grid inside zone
        let cols_in_zone = (c1 - c0) as usize;
        for r in 0..6usize {
            for c in 0..cols_in_zone {
                let kx = zx0 + c as f32 * key_w + gap * 0.5;
                let ky = inner.min.y + r as f32 * key_h + gap * 0.5;
                let kw = key_w - gap;
                let kh = (if r == 0 { key_h * 0.72 } else { key_h }) - gap;
                let ky_adj = if r == 0 { ky + key_h * 0.2 } else { ky };
                let krect = Rect::from_min_size(Pos2::new(kx, ky_adj), egui::vec2(kw, kh));

                painter.rect_filled(krect, CornerRadius::same(4), Color32::from_rgb(20, 24, 33));
                painter.rect_stroke(
                    krect,
                    CornerRadius::same(4),
                    Stroke::new(
                        1.4_f32,
                        Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 215),
                    ),
                    egui::StrokeKind::Inside,
                );
                // Tiny glowing legend dot
                painter.circle_filled(
                    krect.center(),
                    if r == 0 { 1.8 } else { 2.4 },
                    Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 230),
                );
            }
        }

        // Selection ring + zone label below keyboard
        if is_sel {
            painter.rect_stroke(
                zrect.expand(1.5),
                CornerRadius::same(9),
                Stroke::new(1.8_f32, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 220)),
                egui::StrokeKind::Outside,
            );
        }

        painter.text(
            Pos2::new(zrect.center().x, outer.bottom() - 12.0),
            Align2::CENTER_CENTER,
            format!("Zone {} (id {})", zi + 1, zone_ids[zi]),
            FontId::monospace(10.5),
            if is_sel {
                Color32::from_rgb(235, 242, 250)
            } else {
                Color32::from_rgb(112, 126, 152)
            },
        );

        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if zrect.contains(pos) {
                    clicked_zone = Some(zi);
                }
            }
        }
    }

    clicked_zone
}
