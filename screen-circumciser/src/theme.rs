use egui::{Color32, CornerRadius, Margin, Stroke, Style, Visuals};

// Authentic Windows 11 Snipping Tool dark Fluent palette
pub const BG_CHROME: Color32 = Color32::from_rgb(32, 32, 32); // #202020
pub const BG_TOOLBAR: Color32 = Color32::from_rgb(43, 43, 43); // #2B2B2B
pub const BG_CANVAS: Color32 = Color32::from_rgb(20, 20, 20); // #141414
pub const BG_CARD: Color32 = Color32::from_rgb(40, 40, 40); // #282828
pub const BG_HOVER: Color32 = Color32::from_rgb(56, 56, 56); // #383838
pub const BG_ACTIVE: Color32 = Color32::from_rgb(66, 66, 66); // #424242

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(58, 58, 58);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(86, 86, 86);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(245, 245, 245);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(190, 190, 190);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(138, 138, 138);

pub const ACCENT_BLUE: Color32 = Color32::from_rgb(96, 205, 255); // Win11 Fluent Sky
pub const ACCENT_BLUE_DARK: Color32 = Color32::from_rgb(0, 103, 192);
pub const ACCENT_OK: Color32 = Color32::from_rgb(108, 203, 95);
pub const ACCENT_DANGER: Color32 = Color32::from_rgb(255, 153, 164);

pub const PEN_SWATCHES: [Color32; 8] = [
    Color32::from_rgb(255, 59, 48),   // Red
    Color32::from_rgb(255, 149, 0),   // Orange
    Color32::from_rgb(255, 214, 10),  // Yellow
    Color32::from_rgb(52, 199, 89),   // Green
    Color32::from_rgb(0, 199, 190),   // Teal
    Color32::from_rgb(10, 132, 255),  // Blue
    Color32::from_rgb(191, 90, 242),  // Purple
    Color32::from_rgb(255, 255, 255), // White
];

pub const HIGHLIGHTER_SWATCHES: [Color32; 6] = [
    Color32::from_rgb(255, 235, 59),  // Yellow
    Color32::from_rgb(118, 255, 3),   // Lime
    Color32::from_rgb(24, 255, 255),  // Cyan
    Color32::from_rgb(255, 64, 129),  // Pink
    Color32::from_rgb(255, 171, 64),  // Amber
    Color32::from_rgb(224, 64, 251),  // Magenta
];

pub fn apply_theme(ctx: &egui::Context) {
    let mut style: Style = (*ctx.style()).clone();
    let mut visuals = Visuals::dark();

    visuals.window_fill = BG_CHROME;
    visuals.panel_fill = BG_CHROME;
    visuals.faint_bg_color = BG_TOOLBAR;
    visuals.extreme_bg_color = BG_CANVAS;
    visuals.code_bg_color = BG_CARD;

    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);

    visuals.widgets.noninteractive.bg_fill = BG_TOOLBAR;
    visuals.widgets.noninteractive.weak_bg_fill = BG_TOOLBAR;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = BG_CARD;
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::TRANSPARENT);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = BG_ACTIVE;
    visuals.widgets.active.weak_bg_fill = BG_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_BLUE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    visuals.selection.bg_fill = alpha(ACCENT_BLUE, 60);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_BLUE);
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.slider_trailing_fill = true;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(6.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    style.spacing.window_margin = Margin::same(12);

    ctx.set_style(style);
}

pub fn alpha(color: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}
