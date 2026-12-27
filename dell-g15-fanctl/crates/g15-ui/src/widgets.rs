use crate::theme::{self, alpha};
use egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2,
};
use g15_core::{CurvePoint, FanCurve};
use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};

#[derive(Debug, Clone, Copy)]
pub struct TelemetrySample {
    pub cpu_temp: f32,
    pub gpu_temp: f32,
    pub cpu_pct: f32,
    pub gpu_pct: f32,
}

/// Custom-painted radial RPM gauge with animated spinning turbine blades.
#[allow(clippy::too_many_arguments)]
pub fn fan_gauge(
    ui: &mut Ui,
    title: &str,
    rpm: u32,
    max_rpm: u32,
    temp_c: f32,
    target_pct: f32,
    raw_boost: u8,
    accent: Color32,
    spin_angle: f32,
    mode_tag: &str,
) {
    let desired = Vec2::new(ui.available_width().max(240.0), 218.0);
    let (rect, _resp) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    // Subtle radial card backing
    painter.rect_filled(rect, CornerRadius::same(14), theme::BG_PANEL);
    painter.rect_stroke(
        rect,
        CornerRadius::same(14),
        Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    // Top row: label + temp badge
    painter.text(
        rect.left_top() + egui::vec2(18.0, 16.0),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(15.0),
        theme::TEXT_PRIMARY,
    );

    let t_col = theme::temp_color(temp_c);
    let temp_badge_rect = Rect::from_min_size(
        rect.right_top() + egui::vec2(-84.0, 13.0),
        egui::vec2(68.0, 24.0),
    );
    painter.rect_filled(temp_badge_rect, CornerRadius::same(12), alpha(t_col, 32));
    painter.rect_stroke(
        temp_badge_rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, alpha(t_col, 140)),
        egui::StrokeKind::Inside,
    );
    painter.text(
        temp_badge_rect.center(),
        Align2::CENTER_CENTER,
        format!("{temp_c:.0}°C"),
        FontId::monospace(12.5),
        t_col,
    );

    // Gauge center & geometry
    let center = Pos2::new(rect.center().x, rect.top() + 118.0);
    let radius = 64.0;
    let start_angle = PI * 0.78;
    let sweep_total = PI * 1.44;
    let ratio = (rpm as f32 / max_rpm.max(1000) as f32).clamp(0.0, 1.0);

    // Track arc
    draw_arc(
        &painter,
        center,
        radius,
        start_angle,
        start_angle + sweep_total,
        10.0,
        theme::BG_ELEVATED,
    );

    // Progress glow + arc
    if ratio > 0.005 {
        let active_col = theme::lerp_color(accent, theme::ACCENT_HOT, (ratio - 0.85).max(0.0) / 0.15);
        draw_arc(
            &painter,
            center,
            radius,
            start_angle,
            start_angle + sweep_total * ratio,
            16.0,
            alpha(active_col, 38),
        );
        draw_arc(
            &painter,
            center,
            radius,
            start_angle,
            start_angle + sweep_total * ratio,
            9.5,
            active_col,
        );
    }

    // Tick marks along outer ring
    for i in 0..=10 {
        let f = i as f32 / 10.0;
        let a = start_angle + sweep_total * f;
        let p0 = center + Vec2::angled(a) * (radius + 10.0);
        let p1 = center + Vec2::angled(a) * (radius + if i % 5 == 0 { 16.0 } else { 13.0 });
        painter.line_segment(
            [p0, p1],
            Stroke::new(
                if i % 5 == 0 { 1.6_f32 } else { 1.0_f32 },
                alpha(theme::TEXT_MUTED, if i % 5 == 0 { 180 } else { 90 }),
            ),
        );
    }

    // Subtle spinning fan blades in center backdrop
    let blade_count = 7;
    for i in 0..blade_count {
        let a = spin_angle + (i as f32 / blade_count as f32) * TAU;
        let tip = center + Vec2::angled(a) * 34.0;
        let side = center + Vec2::angled(a + 0.35) * 18.0;
        let root = center + Vec2::angled(a) * 7.0;
        painter.add(Shape::convex_polygon(
            vec![root, side, tip],
            alpha(accent, 22),
            Stroke::new(0.8_f32, alpha(accent, 42)),
        ));
    }

    // Center RPM value
    painter.text(
        center + egui::vec2(0.0, -5.0),
        Align2::CENTER_CENTER,
        format!("{rpm}"),
        FontId::monospace(25.0),
        theme::TEXT_PRIMARY,
    );
    painter.text(
        center + egui::vec2(0.0, 17.0),
        Align2::CENTER_CENTER,
        "RPM",
        FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );

    // Bottom footer metrics
    let footer_y = rect.bottom() - 22.0;
    painter.text(
        Pos2::new(rect.left() + 18.0, footer_y),
        Align2::LEFT_CENTER,
        format!("Target: {target_pct:.0}%"),
        FontId::monospace(11.5),
        theme::TEXT_SECONDARY,
    );
    painter.text(
        Pos2::new(rect.center().x, footer_y),
        Align2::CENTER_CENTER,
        mode_tag,
        FontId::proportional(11.0),
        alpha(accent, 210),
    );
    painter.text(
        Pos2::new(rect.right() - 18.0, footer_y),
        Align2::RIGHT_CENTER,
        format!("Boost: {raw_boost}"),
        FontId::monospace(11.5),
        theme::TEXT_MUTED,
    );
}

fn draw_arc(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    start: f32,
    end: f32,
    width: f32,
    color: Color32,
) {
    let steps = 48;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let a = start + (end - start) * t;
            center + Vec2::angled(a) * radius
        })
        .collect();
    painter.add(Shape::line(pts, Stroke::new(width, color)));
}

/// Real-time multi-series telemetry chart with hover tooltip.
pub fn telemetry_chart(ui: &mut Ui, history: &VecDeque<TelemetrySample>) {
    let desired = Vec2::new(ui.available_width().max(300.0), 185.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(12), Color32::from_rgb(12, 16, 24));
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    let pad_l = 42.0;
    let pad_r = 16.0;
    let pad_t = 16.0;
    let pad_b = 22.0;
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + pad_l, rect.top() + pad_t),
        Pos2::new(rect.right() - pad_r, rect.bottom() - pad_b),
    );

    // Horizontal grid lines (20..100 mapped for both °C and %)
    for val in [20, 40, 60, 80, 100] {
        let t = (val as f32 - 20.0) / 80.0;
        let y = plot.bottom() - t * plot.height();
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0_f32, alpha(theme::BORDER_SUBTLE, 180)),
        );
        painter.text(
            Pos2::new(plot.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            format!("{val}"),
            FontId::monospace(10.0),
            theme::TEXT_MUTED,
        );
    }

    if history.len() < 2 {
        painter.text(
            plot.center(),
            Align2::CENTER_CENTER,
            "Collecting telemetry samples...",
            FontId::proportional(13.0),
            theme::TEXT_MUTED,
        );
        return;
    }

    let n = history.len();
    let to_pos = |i: usize, val: f32| -> Pos2 {
        let x = plot.left() + (i as f32 / (n - 1).max(1) as f32) * plot.width();
        let norm = ((val - 20.0) / 80.0).clamp(0.0, 1.0);
        let y = plot.bottom() - norm * plot.height();
        Pos2::new(x, y)
    };

    let cpu_temp_pts: Vec<Pos2> = history
        .iter()
        .enumerate()
        .map(|(i, s)| to_pos(i, s.cpu_temp))
        .collect();
    let gpu_temp_pts: Vec<Pos2> = history
        .iter()
        .enumerate()
        .map(|(i, s)| to_pos(i, s.gpu_temp))
        .collect();
    let cpu_fan_pts: Vec<Pos2> = history
        .iter()
        .enumerate()
        .map(|(i, s)| to_pos(i, s.cpu_pct))
        .collect();
    let gpu_fan_pts: Vec<Pos2> = history
        .iter()
        .enumerate()
        .map(|(i, s)| to_pos(i, s.gpu_pct))
        .collect();

    painter.add(Shape::line(
        cpu_fan_pts,
        Stroke::new(1.5_f32, alpha(theme::ACCENT_CPU, 110)),
    ));
    painter.add(Shape::line(
        gpu_fan_pts,
        Stroke::new(1.5_f32, alpha(theme::ACCENT_GPU, 110)),
    ));
    painter.add(Shape::line(cpu_temp_pts, Stroke::new(2.2_f32, theme::ACCENT_CPU)));
    painter.add(Shape::line(gpu_temp_pts, Stroke::new(2.2_f32, theme::ACCENT_GPU)));

    // Hover crosshair
    if let Some(pos) = response.hover_pos() {
        if plot.contains(pos) {
            let frac = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
            let idx = (frac * (n - 1) as f32).round() as usize;
            let sample = history[idx.min(n - 1)];
            let x = plot.left() + (idx as f32 / (n - 1).max(1) as f32) * plot.width();
            painter.line_segment(
                [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
                Stroke::new(1.0_f32, alpha(theme::TEXT_SECONDARY, 120)),
            );

            let tip = format!(
                "CPU {:4.1}°C  |  GPU {:4.1}°C\nFan1 {:3.0}%   |  Fan2 {:3.0}%",
                sample.cpu_temp, sample.gpu_temp, sample.cpu_pct, sample.gpu_pct
            );
            let tip_rect = Rect::from_min_size(
                Pos2::new(
                    (x + 10.0).min(plot.right() - 180.0).max(plot.left()),
                    plot.top() + 6.0,
                ),
                egui::vec2(174.0, 42.0),
            );
            painter.rect_filled(tip_rect, CornerRadius::same(8), alpha(theme::BG_ELEVATED, 235));
            painter.rect_stroke(
                tip_rect,
                CornerRadius::same(8),
                Stroke::new(1.0_f32, theme::BORDER_STRONG),
                egui::StrokeKind::Inside,
            );
            painter.text(
                tip_rect.left_top() + egui::vec2(10.0, 7.0),
                Align2::LEFT_TOP,
                tip,
                FontId::monospace(10.5),
                theme::TEXT_PRIMARY,
            );
        }
    }

    // Legend along bottom
    let ly = rect.bottom() - 11.0;
    let items = [
        ("CPU Temp °C", theme::ACCENT_CPU, 0.0),
        ("GPU Temp °C", theme::ACCENT_GPU, 108.0),
        ("CPU Fan %", alpha(theme::ACCENT_CPU, 130), 216.0),
        ("GPU Fan %", alpha(theme::ACCENT_GPU, 130), 308.0),
    ];
    for (lbl, col, dx) in items {
        let sx = plot.left() + dx;
        painter.line_segment(
            [Pos2::new(sx, ly), Pos2::new(sx + 14.0, ly)],
            Stroke::new(2.5_f32, col),
        );
        painter.text(
            Pos2::new(sx + 19.0, ly),
            Align2::LEFT_CENTER,
            lbl,
            FontId::proportional(10.5),
            theme::TEXT_SECONDARY,
        );
    }
}

/// Interactive draggable fan curve editor.
/// Returns `true` if the curve was modified this frame.
pub fn curve_editor(
    ui: &mut Ui,
    id_salt: &str,
    curve: &mut FanCurve,
    live_temp_c: f32,
    accent: Color32,
) -> bool {
    let min_t = 25.0_f32;
    let max_t = 100.0_f32;
    let desired = Vec2::new(ui.available_width().max(320.0), 255.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(12), Color32::from_rgb(12, 16, 24));
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 44.0, rect.top() + 18.0),
        Pos2::new(rect.right() - 18.0, rect.bottom() - 28.0),
    );

    let to_screen = |t: f32, pct: f32| -> Pos2 {
        let tx = ((t - min_t) / (max_t - min_t)).clamp(0.0, 1.0);
        let py = (pct / 100.0).clamp(0.0, 1.0);
        Pos2::new(
            plot.left() + tx * plot.width(),
            plot.bottom() - py * plot.height(),
        )
    };
    let to_data = |p: Pos2| -> (f32, f32) {
        let tx = ((p.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        let py = ((plot.bottom() - p.y) / plot.height()).clamp(0.0, 1.0);
        let t = (min_t + tx * (max_t - min_t)).round();
        let pct = (py * 100.0).round();
        (t, pct)
    };

    // Gridlines
    for pct in [0, 25, 50, 75, 100] {
        let y = to_screen(min_t, pct as f32).y;
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0_f32, alpha(theme::BORDER_SUBTLE, 175)),
        );
        painter.text(
            Pos2::new(plot.left() - 6.0, y),
            Align2::RIGHT_CENTER,
            format!("{pct}%"),
            FontId::monospace(10.0),
            theme::TEXT_MUTED,
        );
    }
    for temp in [30, 40, 50, 60, 70, 80, 90, 100] {
        let x = to_screen(temp as f32, 0.0).x;
        painter.line_segment(
            [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
            Stroke::new(1.0_f32, alpha(theme::BORDER_SUBTLE, 130)),
        );
        painter.text(
            Pos2::new(x, plot.bottom() + 12.0),
            Align2::CENTER_CENTER,
            format!("{temp}°"),
            FontId::monospace(10.0),
            theme::TEXT_MUTED,
        );
    }

    // Danger zone tint above 90°C
    let danger_x = to_screen(90.0, 0.0).x;
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(danger_x, plot.top()), plot.right_bottom()),
        CornerRadius::ZERO,
        alpha(theme::ACCENT_HOT, 18),
    );

    // Handle drag state stored in egui memory
    let drag_id = ui.make_persistent_id(format!("curve_drag_{id_salt}"));
    let mut dragging_idx: Option<usize> = ui.memory(|m| m.data.get_temp(drag_id)).flatten();
    let mut changed = false;

    if response.drag_started() {
        if let Some(pos) = response.interact_pointer_pos() {
            let mut best = None;
            let mut best_dist = 18.0_f32;
            for (i, pt) in curve.points.iter().enumerate() {
                let d = to_screen(pt.temp_c, pt.speed_pct).distance(pos);
                if d < best_dist {
                    best_dist = d;
                    best = Some(i);
                }
            }
            dragging_idx = best;
            ui.memory_mut(|m| m.data.insert_temp(drag_id, dragging_idx));
        }
    }

    if response.dragged() {
        if let (Some(idx), Some(pos)) = (dragging_idx, response.interact_pointer_pos()) {
            if let Some(pt) = curve.points.get_mut(idx) {
                let (t, pct) = to_data(pos);
                pt.temp_c = t;
                pt.speed_pct = pct;
                // Keep neighbor ordering clean while dragging
                let min_allowed = if idx > 0 {
                    curve.points[idx - 1].temp_c + 1.0
                } else {
                    min_t
                };
                let max_allowed = if idx + 1 < curve.points.len() {
                    curve.points[idx + 1].temp_c - 1.0
                } else {
                    max_t
                };
                curve.points[idx].temp_c = curve.points[idx].temp_c.clamp(min_allowed, max_allowed);
                changed = true;
            }
        }
    }

    if response.drag_stopped() {
        dragging_idx = None;
        ui.memory_mut(|m| m.data.insert_temp::<Option<usize>>(drag_id, None));
    }

    // Left-click empty area to add a point
    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            if plot.contains(pos) && curve.points.len() < 16 {
                let near_existing = curve
                    .points
                    .iter()
                    .any(|pt| to_screen(pt.temp_c, pt.speed_pct).distance(pos) < 16.0);
                if !near_existing {
                    let (t, pct) = to_data(pos);
                    curve.points.push(CurvePoint::new(t, pct));
                    curve.normalize();
                    changed = true;
                }
            }
        }
    }

    // Right-click a point to delete it (min 2 points)
    if response.secondary_clicked() && curve.points.len() > 2 {
        if let Some(pos) = response.interact_pointer_pos() {
            if let Some((idx, _)) = curve
                .points
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    to_screen(a.temp_c, a.speed_pct)
                        .distance(pos)
                        .partial_cmp(&to_screen(b.temp_c, b.speed_pct).distance(pos))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
            {
                if to_screen(curve.points[idx].temp_c, curve.points[idx].speed_pct).distance(pos)
                    < 18.0
                {
                    curve.points.remove(idx);
                    curve.normalize();
                    changed = true;
                }
            }
        }
    }

    // Build sampled polyline including horizontal lead-in/out
    let mut curve_pts = Vec::with_capacity(curve.points.len() + 2);
    if let Some(first) = curve.points.first() {
        curve_pts.push(to_screen(min_t, first.speed_pct));
    }
    for pt in &curve.points {
        curve_pts.push(to_screen(pt.temp_c, pt.speed_pct));
    }
    if let Some(last) = curve.points.last() {
        curve_pts.push(to_screen(max_t, last.speed_pct));
    }

    // Subtle shaded polygon segments under curve
    for seg in curve_pts.windows(2) {
        let poly = vec![
            seg[0],
            seg[1],
            Pos2::new(seg[1].x, plot.bottom()),
            Pos2::new(seg[0].x, plot.bottom()),
        ];
        painter.add(Shape::convex_polygon(poly, alpha(accent, 26), Stroke::NONE));
    }

    // Curve glow + crisp stroke
    painter.add(Shape::line(curve_pts.clone(), Stroke::new(5.0_f32, alpha(accent, 42))));
    painter.add(Shape::line(curve_pts, Stroke::new(2.4_f32, accent)));

    // Live operating point marker
    let live_pct = curve.evaluate(live_temp_c);
    let live_pos = to_screen(live_temp_c, live_pct);
    painter.line_segment(
        [Pos2::new(live_pos.x, plot.top()), Pos2::new(live_pos.x, plot.bottom())],
        Stroke::new(1.0_f32, alpha(theme::temp_color(live_temp_c), 120)),
    );
    painter.circle_filled(live_pos, 9.0, alpha(theme::temp_color(live_temp_c), 50));
    painter.circle_filled(live_pos, 4.5, theme::temp_color(live_temp_c));

    // Control point handles
    let hover = response.hover_pos();
    for (i, pt) in curve.points.iter().enumerate() {
        let sp = to_screen(pt.temp_c, pt.speed_pct);
        let is_active = dragging_idx == Some(i) || hover.map(|h| h.distance(sp) < 14.0).unwrap_or(false);
        let r = if is_active { 7.5 } else { 5.5 };
        painter.circle_filled(sp, r + 3.0, alpha(accent, if is_active { 85 } else { 32 }));
        painter.circle_filled(sp, r, theme::BG_BASE);
        painter.circle_stroke(sp, r, Stroke::new(2.2_f32, accent));

        if is_active {
            let label = format!("{:.0}°C → {:.0}%", pt.temp_c, pt.speed_pct);
            painter.text(
                sp + egui::vec2(0.0, -18.0),
                Align2::CENTER_CENTER,
                label,
                FontId::monospace(10.5),
                theme::TEXT_PRIMARY,
            );
        }
    }

    // Live tag top-left
    painter.text(
        plot.left_top() + egui::vec2(8.0, 6.0),
        Align2::LEFT_TOP,
        format!("Live: {live_temp_c:.1}°C → {live_pct:.0}%"),
        FontId::monospace(11.0),
        theme::temp_color(live_temp_c),
    );

    changed
}
