use egui::{Color32, CornerRadius, Margin, Stroke, Style, Visuals};

pub const BG_BASE: Color32 = Color32::from_rgb(10, 13, 20);
pub const BG_PANEL: Color32 = Color32::from_rgb(16, 21, 31);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(22, 29, 43);
pub const BG_HOVER: Color32 = Color32::from_rgb(30, 40, 58);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(32, 42, 60);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(52, 68, 96);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 242, 250);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 168, 192);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(102, 117, 143);

pub const ACCENT_CPU: Color32 = Color32::from_rgb(34, 211, 238); // Electric cyan
pub const ACCENT_GPU: Color32 = Color32::from_rgb(167, 139, 250); // Neon violet
pub const ACCENT_OK: Color32 = Color32::from_rgb(52, 211, 153); // Emerald
pub const ACCENT_WARN: Color32 = Color32::from_rgb(251, 191, 36); // Amber
pub const ACCENT_HOT: Color32 = Color32::from_rgb(244, 63, 94); // Crimson
pub const ACCENT_GMODE: Color32 = Color32::from_rgb(249, 115, 22); // Orange flame

pub fn apply_theme(ctx: &egui::Context) {
    let mut style: Style = (*ctx.style()).clone();
    let mut visuals = Visuals::dark();

    visuals.window_fill = BG_BASE;
    visuals.panel_fill = BG_BASE;
    visuals.faint_bg_color = BG_PANEL;
    visuals.extreme_bg_color = Color32::from_rgb(7, 9, 14);
    visuals.code_bg_color = BG_ELEVATED;

    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);

    visuals.widgets.noninteractive.bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = Color32::from_rgba_unmultiplied(34, 211, 238, 45);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgba_unmultiplied(34, 211, 238, 45);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_CPU);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(34, 211, 238, 55);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_CPU);

    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.slider_trailing_fill = true;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(12.0, 7.0);
    style.spacing.window_margin = Margin::same(16);
    style.spacing.slider_width = 200.0;

    ctx.set_style(style);
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_PANEL)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(16))
}

pub fn subcard_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
}

pub fn temp_color(temp_c: f32) -> Color32 {
    if temp_c < 45.0 {
        Color32::from_rgb(56, 189, 248) // Cool sky
    } else if temp_c < 62.0 {
        ACCENT_OK // Healthy emerald
    } else if temp_c < 76.0 {
        ACCENT_WARN // Warm amber
    } else if temp_c < 88.0 {
        Color32::from_rgb(249, 115, 22) // Hot orange
    } else {
        ACCENT_HOT // Critical crimson
    }
}

pub fn alpha(color: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

pub fn profile_description(profile: &str) -> &'static str {
    match profile {
        "low-power" => "Minimum power draw & quietest thermals",
        "quiet" => "Low acoustic profile for light tasks",
        "balanced" => "Default Dell adaptive thermal curve",
        "balanced-performance" => "Higher sustained clocks with moderate fans",
        "performance" => "G-Mode / maximum power & cooling",
        "custom" => "Firmware custom thermal profile",
        "cool" => "Lower skin temperature limit",
        _ => "Platform thermal profile",
    }
}
