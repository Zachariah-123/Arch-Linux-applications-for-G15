mod config;
mod keyboard_view;
mod protocol;

use anyhow::Result;
use clap::{Parser, Subcommand};
use config::{RgbConfig, RgbPreset};
use egui::{Align, Color32, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Style, Visuals};
use protocol::{
    discover_device, read_dell_kbd_brightness, AwElcController, DeviceInfo, EffectMode, Rgb,
    ZoneScheme,
};
use std::time::{Duration, Instant};

const APP_NAME: &str = "G15 Aura Studio";

const BG_BASE: Color32 = Color32::from_rgb(10, 13, 20);
const BG_PANEL: Color32 = Color32::from_rgb(16, 21, 31);
const BG_ELEVATED: Color32 = Color32::from_rgb(22, 29, 43);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(32, 42, 60);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 242, 250);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 168, 192);
const TEXT_MUTED: Color32 = Color32::from_rgb(102, 117, 143);
const ACCENT: Color32 = Color32::from_rgb(34, 211, 238);
const ACCENT_OK: Color32 = Color32::from_rgb(52, 211, 153);
const ACCENT_WARN: Color32 = Color32::from_rgb(251, 191, 36);
const ACCENT_ERR: Color32 = Color32::from_rgb(244, 63, 94);

const QUICK_SWATCHES: [Rgb; 10] = [
    Rgb::new(0, 229, 255),   // Cyan
    Rgb::new(10, 132, 255),  // Blue
    Rgb::new(140, 82, 255),  // Violet
    Rgb::new(255, 0, 170),   // Magenta
    Rgb::new(255, 24, 38),   // Red
    Rgb::new(255, 115, 0),   // Orange
    Rgb::new(255, 214, 10),  // Gold
    Rgb::new(52, 211, 153),  // Emerald
    Rgb::new(220, 232, 255), // White
    Rgb::new(0, 0, 0),       // Off
];

#[derive(Parser, Debug)]
#[command(name = "g15-rgb", about = "Dell G15 4-zone RGB keyboard controller (AW-ELC)")]
struct Args {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Show detected AW-ELC device and saved RGB config.
    Status,
    /// Set static color(s): 1 hex color for all zones, or 4 hex colors.
    Set { colors: Vec<String> },
    /// Set lighting effect mode: static|breathing|pulse|spectrum|rainbow|morph|off
    Mode { name: String },
    /// Set hardware keyboard brightness (0..100).
    Brightness { pct: u8 },
    /// Cycle keyboard brightness (0% -> 25% -> 50% -> 75% -> 100% -> 0%).
    Cycle,
    /// Apply a built-in or saved preset by name.
    Preset { name: String },
    /// Re-apply the last saved RGB configuration (ideal for Hyprland autostart).
    Restore,
    /// Turn keyboard backlight off.
    Off,
}

struct Toast {
    text: String,
    is_error: bool,
    until: Instant,
}

struct AuraApp {
    config: RgbConfig,
    device: Option<DeviceInfo>,
    dell_kbd: Option<(u8, u8)>,
    selected_zone: usize,
    started_at: Instant,
    toast: Option<Toast>,
    new_preset_name: String,
    show_diag: bool,
}

impl AuraApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let config = RgbConfig::load();
        let device = discover_device();
        let dell_kbd = read_dell_kbd_brightness();
        Self {
            config,
            device,
            dell_kbd,
            selected_zone: 0,
            started_at: Instant::now(),
            toast: None,
            new_preset_name: String::new(),
            show_diag: false,
        }
    }

    fn toast(&mut self, text: impl Into<String>, is_error: bool) {
        self.toast = Some(Toast {
            text: text.into(),
            is_error,
            until: Instant::now() + Duration::from_secs(3),
        });
    }

    fn apply_now(&mut self) {
        self.config.save();
        let Some(dev) = self.device.clone() else {
            self.toast("No AW-ELC device found (preview only)", true);
            return;
        };
        if !dev.writable {
            self.toast("Device not writable — install udev rule (see banner)", true);
            return;
        }
        match AwElcController::open(dev, self.config.use_ioctl) {
            Ok(mut ctrl) => match ctrl.apply(
                self.config.mode,
                self.config.zones,
                self.config.secondary,
                self.config.brightness,
                self.config.speed,
                self.config.scheme,
            ) {
                Ok(()) => self.toast("Applied to keyboard RGB", false),
                Err(err) => self.toast(format!("Apply failed: {err}"), true),
            },
            Err(err) => self.toast(format!("{err}"), true),
        }
    }

    fn apply_brightness_only(&mut self) {
        self.config.save();
        let Some(dev) = self.device.clone() else { return };
        if !dev.writable {
            return;
        }
        if let Ok(mut ctrl) = AwElcController::open(dev, self.config.use_ioctl) {
            let ids = self.config.scheme.ids();
            if let Err(err) = ctrl.set_brightness(self.config.brightness, &ids) {
                self.toast(format!("Brightness failed: {err}"), true);
            }
        }
    }

    fn flash_zone(&mut self, zone_idx: usize) {
        let Some(dev) = self.device.clone() else {
            self.toast("No AW-ELC device found", true);
            return;
        };
        let ids = self.config.scheme.ids();
        let id = ids[zone_idx.min(3)];
        match AwElcController::open(dev, self.config.use_ioctl) {
            Ok(mut ctrl) => match ctrl.probe_zone(id, Rgb::new(0, 229, 255)) {
                Ok(()) => self.toast(format!("Flashed Zone {} (id 0x{id:02X})", zone_idx + 1), false),
                Err(err) => self.toast(format!("Flash failed: {err}"), true),
            },
            Err(err) => self.toast(format!("{err}"), true),
        }
    }
}

impl eframe::App for AuraApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let elapsed = self.started_at.elapsed().as_secs_f32();
        if !matches!(self.config.mode, EffectMode::Static | EffectMode::Off) {
            ctx.request_repaint_after(Duration::from_millis(33));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_BASE).inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                // Header bar
                card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(APP_NAME)
                                    .size(19.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            let sub = match &self.device {
                                Some(d) => format!(
                                    "{} · {:04x}:{:04x} · {}",
                                    d.name,
                                    d.vid,
                                    d.pid,
                                    d.path.display()
                                ),
                                None => "AW-ELC device not detected (preview mode)".into(),
                            };
                            ui.label(RichText::new(sub).monospace().size(11.0).color(TEXT_MUTED));
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let apply_btn = egui::Button::new(
                                RichText::new("Apply to Keyboard")
                                    .strong()
                                    .size(12.5)
                                    .color(BG_BASE),
                            )
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(8));
                            if ui.add(apply_btn).clicked() {
                                self.apply_now();
                            }

                            if ui.button("Diagnostics").clicked() {
                                self.show_diag = !self.show_diag;
                            }

                            let (pill, col) = match &self.device {
                                Some(d) if d.writable => ("READY", ACCENT_OK),
                                Some(_) => ("NEED UDEV", ACCENT_WARN),
                                None => ("PREVIEW", ACCENT_WARN),
                            };
                            egui::Frame::new()
                                .fill(alpha(col, 28))
                                .stroke(Stroke::new(1.0_f32, alpha(col, 130)))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::symmetric(10, 4))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(pill).monospace().size(10.5).strong().color(col));
                                });
                        });
                    });
                });

                // Permission onboarding banner
                if let Some(d) = &self.device {
                    if !d.writable {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(alpha(ACCENT_WARN, 22))
                            .stroke(Stroke::new(1.0_f32, alpha(ACCENT_WARN, 120)))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new("Grant non-root access once:")
                                            .strong()
                                            .color(ACCENT_WARN),
                                    );
                                    ui.code("cd ~/Arch-Linux-applications-for-G15/g15-rgb && ./packaging/install.sh");
                                });
                            });
                    }
                }

                ui.add_space(8.0);

                // Interactive glowing 4-zone Dell G15 keyboard preview
                let live_colors = keyboard_view::preview_zone_colors(
                    self.config.mode,
                    self.config.zones,
                    self.config.secondary,
                    self.config.brightness,
                    self.config.speed,
                    elapsed,
                );
                if let Some(clicked) = keyboard_view::draw_keyboard(
                    ui,
                    live_colors,
                    self.selected_zone,
                    self.config.link_zones,
                    self.config.scheme.ids(),
                ) {
                    self.selected_zone = clicked;
                }

                ui.add_space(8.0);

                // Controls grid: Mode/Color on left, Brightness/Presets on right
                ui.columns(2, |cols| {
                    card_frame().show(&mut cols[0], |ui| {
                        ui.label(RichText::new("EFFECT MODE").size(11.0).strong().color(TEXT_MUTED));
                        ui.horizontal_wrapped(|ui| {
                            for m in EffectMode::all() {
                                let active = self.config.mode == m;
                                let btn = egui::Button::new(
                                    RichText::new(m.label()).size(12.0).color(if active {
                                        ACCENT
                                    } else {
                                        TEXT_PRIMARY
                                    }),
                                )
                                .fill(if active { alpha(ACCENT, 34) } else { BG_ELEVATED })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if active { ACCENT } else { BORDER_SUBTLE },
                                ));
                                if ui.add(btn).clicked() {
                                    self.config.mode = m;
                                    self.config.active_preset = None;
                                    self.apply_now();
                                }
                            }
                        });

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("ZONE COLOR").size(11.0).strong().color(TEXT_MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.checkbox(&mut self.config.link_zones, "Link all 4 zones").changed() {
                                    if self.config.link_zones {
                                        let c = self.config.zones[self.selected_zone];
                                        self.config.zones = [c; 4];
                                    }
                                    self.config.save();
                                }
                            });
                        });

                        // Quick zone tabs
                        ui.horizontal(|ui| {
                            for i in 0..4 {
                                let sel = self.config.link_zones || self.selected_zone == i;
                                let col = self.config.zones[i].to_color32();
                                let btn = egui::Button::new(
                                    RichText::new(format!("Z{}", i + 1))
                                        .monospace()
                                        .size(11.5)
                                        .color(if sel { col } else { TEXT_SECONDARY }),
                                )
                                .fill(if sel { alpha(col, 32) } else { BG_ELEVATED })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if sel { col } else { BORDER_SUBTLE },
                                ));
                                if ui.add(btn).clicked() {
                                    self.selected_zone = i;
                                }
                            }
                        });

                        // Color picker + quick swatches
                        let cur = self.config.zones[self.selected_zone];
                        let mut egui_col = cur.to_color32();
                        let mut col_changed = false;
                        ui.horizontal(|ui| {
                            if ui.color_edit_button_srgba(&mut egui_col).changed() {
                                col_changed = true;
                            }
                            ui.label(RichText::new(cur.to_hex()).monospace().color(TEXT_SECONDARY));
                        });

                        ui.horizontal_wrapped(|ui| {
                            for sw in QUICK_SWATCHES {
                                let (r, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::click());
                                let p = ui.painter();
                                let active = cur == sw;
                                p.circle_filled(r.center(), if active { 9.5 } else { 8.0 }, sw.to_color32());
                                p.circle_stroke(
                                    r.center(),
                                    if active { 10.5 } else { 8.5 },
                                    Stroke::new(1.4_f32, if active { Color32::WHITE } else { BORDER_SUBTLE }),
                                );
                                if resp.clicked() {
                                    egui_col = sw.to_color32();
                                    col_changed = true;
                                }
                            }
                        });

                        if col_changed {
                            let rgb = Rgb::new(egui_col.r(), egui_col.g(), egui_col.b());
                            if self.config.link_zones {
                                self.config.zones = [rgb; 4];
                            } else {
                                self.config.zones[self.selected_zone] = rgb;
                            }
                            self.config.active_preset = None;
                            if self.config.mode == EffectMode::Off {
                                self.config.mode = EffectMode::Static;
                            }
                            self.config.save();
                        }

                        if self.config.mode == EffectMode::Morph {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Secondary color:").size(12.0).color(TEXT_SECONDARY));
                                let mut s2 = self.config.secondary.to_color32();
                                if ui.color_edit_button_srgba(&mut s2).changed() {
                                    self.config.secondary = Rgb::new(s2.r(), s2.g(), s2.b());
                                    self.config.save();
                                }
                            });
                        }
                    });

                    card_frame().show(&mut cols[1], |ui| {
                        ui.label(RichText::new("BRIGHTNESS & SPEED").size(11.0).strong().color(TEXT_MUTED));
                        ui.horizontal(|ui| {
                            ui.label("Brightness");
                            if ui
                                .add(egui::Slider::new(&mut self.config.brightness, 0..=100).suffix("%"))
                                .drag_stopped()
                            {
                                self.apply_brightness_only();
                            }
                        });
                        ui.horizontal(|ui| {
                            for pct in [0u8, 25, 50, 75, 100] {
                                if ui.button(RichText::new(format!("{pct}%")).monospace().size(11.0)).clicked() {
                                    self.config.brightness = pct;
                                    self.apply_brightness_only();
                                }
                            }
                        });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Effect speed");
                            if ui
                                .add(egui::Slider::new(&mut self.config.speed, 1..=100).suffix("%"))
                                .changed()
                            {
                                self.config.save();
                            }
                        });

                        ui.add_space(8.0);
                        ui.label(RichText::new("PRESETS").size(11.0).strong().color(TEXT_MUTED));
                        let mut apply_preset: Option<RgbPreset> = None;
                        let mut delete_preset: Option<String> = None;
                        ui.horizontal_wrapped(|ui| {
                            for p in &self.config.presets {
                                let active = self.config.active_preset.as_deref() == Some(p.name.as_str());
                                let swatch = p.zones[0].to_color32();
                                let btn = egui::Button::new(
                                    RichText::new(&p.name).size(12.0).color(if active {
                                        swatch
                                    } else {
                                        TEXT_PRIMARY
                                    }),
                                )
                                .fill(if active { alpha(swatch, 30) } else { BG_ELEVATED })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if active { swatch } else { BORDER_SUBTLE },
                                ));
                                if ui.add(btn).clicked() {
                                    apply_preset = Some(p.clone());
                                }
                                if !p.builtin && ui.small_button("✕").clicked() {
                                    delete_preset = Some(p.name.clone());
                                }
                            }
                        });

                        if let Some(p) = apply_preset {
                            self.config.mode = p.mode;
                            self.config.zones = p.zones;
                            self.config.secondary = p.secondary;
                            self.config.brightness = p.brightness;
                            self.config.speed = p.speed;
                            self.config.active_preset = Some(p.name);
                            self.apply_now();
                        }
                        if let Some(name) = delete_preset {
                            self.config.presets.retain(|x| x.builtin || x.name != name);
                            if self.config.active_preset.as_deref() == Some(name.as_str()) {
                                self.config.active_preset = None;
                            }
                            self.config.save();
                        }

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.new_preset_name)
                                    .hint_text("Save current as preset...")
                                    .desired_width(180.0),
                            );
                            if ui
                                .add_enabled(
                                    !self.new_preset_name.trim().is_empty(),
                                    egui::Button::new("Save"),
                                )
                                .clicked()
                            {
                                let name = self.new_preset_name.trim().to_string();
                                let preset = RgbPreset {
                                    name: name.clone(),
                                    builtin: false,
                                    mode: self.config.mode,
                                    zones: self.config.zones,
                                    secondary: self.config.secondary,
                                    brightness: self.config.brightness,
                                    speed: self.config.speed,
                                };
                                self.config.presets.retain(|p| p.builtin || p.name != name);
                                self.config.presets.push(preset);
                                self.config.active_preset = Some(name);
                                self.new_preset_name.clear();
                                self.config.save();
                                self.toast("Saved preset", false);
                            }
                        });
                    });
                });

                // Toast status line
                if let Some(toast) = &self.toast {
                    if Instant::now() < toast.until {
                        ui.add_space(4.0);
                        let col = if toast.is_error { ACCENT_ERR } else { ACCENT_OK };
                        ui.label(RichText::new(&toast.text).size(12.0).color(col));
                    }
                }

                // Diagnostics & Zone Probe Drawer
                if self.show_diag {
                    let mut open = self.show_diag;
                    egui::Window::new("AW-ELC Diagnostics & Zone Probe")
                        .open(&mut open)
                        .collapsible(false)
                        .resizable(false)
                        .show(ctx, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Zone addressing:");
                                egui::ComboBox::from_id_salt("zone_scheme")
                                    .selected_text(self.config.scheme.label())
                                    .show_ui(ui, |ui| {
                                        for s in [ZoneScheme::Standard, ZoneScheme::Offset10] {
                                            if ui
                                                .selectable_value(&mut self.config.scheme, s, s.label())
                                                .changed()
                                            {
                                                self.config.save();
                                            }
                                        }
                                    });
                            });
                            ui.checkbox(
                                &mut self.config.use_ioctl,
                                "Use HIDIOCSOUTPUT control transfer (recommended for AW-ELC)",
                            );
                            if let Some((cur, max)) = self.dell_kbd {
                                ui.label(
                                    RichText::new(format!("dell::kbd_backlight ACPI level: {cur}/{max}"))
                                        .monospace()
                                        .size(11.5)
                                        .color(TEXT_SECONDARY),
                                );
                            }
                            ui.separator();
                            ui.label("Test which physical zone lights up:");
                            ui.horizontal(|ui| {
                                for z in 0..4 {
                                    if ui.button(format!("Flash Zone {}", z + 1)).clicked() {
                                        self.flash_zone(z);
                                    }
                                }
                            });
                            ui.label(
                                RichText::new("If zones don't respond, switch Zone addressing above and click Apply.")
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                        });
                    self.show_diag = open;
                }
            });
    }
}

fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_PANEL)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(14))
}

fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

fn apply_theme(ctx: &egui::Context) {
    let mut style: Style = (*ctx.style()).clone();
    let mut v = Visuals::dark();
    v.window_fill = BG_BASE;
    v.panel_fill = BG_BASE;
    v.faint_bg_color = BG_PANEL;
    v.extreme_bg_color = Color32::from_rgb(7, 9, 14);
    v.widgets.inactive.bg_fill = BG_ELEVATED;
    v.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    v.widgets.inactive.corner_radius = CornerRadius::same(8);
    v.widgets.hovered.bg_fill = Color32::from_rgb(30, 40, 58);
    v.widgets.hovered.corner_radius = CornerRadius::same(8);
    v.slider_trailing_fill = true;
    v.override_text_color = Some(TEXT_PRIMARY);
    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    ctx.set_style(style);
}

fn run_cli(cmd: Cmd) -> Result<()> {
    let mut cfg = RgbConfig::load();
    match cmd {
        Cmd::Status => {
            match discover_device() {
                Some(d) => println!(
                    "Device: {} ({:04x}:{:04x}) at {} [writable={}]",
                    d.description,
                    d.vid,
                    d.pid,
                    d.path.display(),
                    d.writable
                ),
                None => println!("Device: not found"),
            }
            println!(
                "Saved: mode={} | brightness={}% | speed={}% | scheme={}",
                cfg.mode.label(),
                cfg.brightness,
                cfg.speed,
                cfg.scheme.label()
            );
            println!(
                "Zones: {}  {}  {}  {}",
                cfg.zones[0].to_hex(),
                cfg.zones[1].to_hex(),
                cfg.zones[2].to_hex(),
                cfg.zones[3].to_hex()
            );
            return Ok(());
        }
        Cmd::Set { colors } => {
            if colors.len() == 1 {
                let c = Rgb::from_hex(&colors[0])?;
                cfg.zones = [c; 4];
            } else if colors.len() == 4 {
                for (i, s) in colors.iter().enumerate() {
                    cfg.zones[i] = Rgb::from_hex(s)?;
                }
            } else {
                anyhow::bail!("pass either 1 hex color or 4 hex colors");
            }
            cfg.mode = EffectMode::Static;
            cfg.active_preset = None;
        }
        Cmd::Mode { name } => {
            cfg.mode = match name.to_lowercase().as_str() {
                "static" => EffectMode::Static,
                "breathing" | "breath" => EffectMode::Breathing,
                "pulse" => EffectMode::Pulse,
                "spectrum" => EffectMode::Spectrum,
                "rainbow" => EffectMode::Rainbow,
                "morph" => EffectMode::Morph,
                "off" => EffectMode::Off,
                other => anyhow::bail!("unknown mode '{other}'"),
            };
            cfg.active_preset = None;
        }
        Cmd::Brightness { pct } => {
            cfg.brightness = pct.min(100);
        }
        Cmd::Cycle => {
            cfg.brightness = match cfg.brightness {
                0..=12 => 25,
                13..=37 => 50,
                38..=62 => 75,
                63..=87 => 100,
                _ => 0,
            };
            if cfg.brightness > 0 && cfg.mode == EffectMode::Off {
                cfg.mode = EffectMode::Static;
            }
        }
        Cmd::Preset { name } => {
            let found = cfg
                .presets
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(&name))
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("preset '{name}' not found"))?;
            cfg.mode = found.mode;
            cfg.zones = found.zones;
            cfg.secondary = found.secondary;
            cfg.brightness = found.brightness;
            cfg.speed = found.speed;
            cfg.active_preset = Some(found.name);
        }
        Cmd::Restore => {}
        Cmd::Off => {
            cfg.mode = EffectMode::Off;
        }
    }

    cfg.save();
    let dev = discover_device()
        .ok_or_else(|| anyhow::anyhow!("no AW-ELC (187c:0551 / 187c:0550) device found"))?;
    let mut ctrl = AwElcController::open(dev, cfg.use_ioctl)?;
    ctrl.apply(
        cfg.mode,
        cfg.zones,
        cfg.secondary,
        cfg.brightness,
        cfg.speed,
        cfg.scheme,
    )?;
    println!("Applied {} ({}% brightness)", cfg.mode.label(), cfg.brightness);
    Ok(())
}

fn main() -> eframe::Result<()> {
    let args = Args::parse();
    if let Some(cmd) = args.cmd {
        if let Err(err) = run_cli(cmd) {
            eprintln!("error: {err:#}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_app_id("g15-rgb")
            .with_inner_size([980.0, 640.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(AuraApp::new(cc)))),
    )
}
