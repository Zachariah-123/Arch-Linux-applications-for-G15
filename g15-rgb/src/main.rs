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

const APP_NAME: &str = "G15 // AURA DECK";

// Cyberpunk 2077 Night City palette (matches g15-osd!)
const BG_BASE: Color32 = Color32::from_rgb(7, 8, 15);        // #07080F
const BG_PANEL: Color32 = Color32::from_rgb(13, 16, 29);     // #0D101D
const BG_ELEVATED: Color32 = Color32::from_rgb(19, 24, 42);  // #13182A
const BORDER_SUBTLE: Color32 = Color32::from_rgb(35, 48, 78);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 244, 255);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(152, 169, 200);
const TEXT_MUTED: Color32 = Color32::from_rgb(96, 112, 146);

const CYAN: Color32 = Color32::from_rgb(0, 240, 255);        // #00F0FF
const MAGENTA: Color32 = Color32::from_rgb(255, 0, 170);     // #FF00AA
const YELLOW: Color32 = Color32::from_rgb(252, 238, 10);     // #FCEE0A
const CYBER_RED: Color32 = Color32::from_rgb(255, 42, 109);  // #FF2A6D
const MINT: Color32 = Color32::from_rgb(0, 255, 163);        // #00FFA3

const QUICK_SWATCHES: [Rgb; 10] = [
    Rgb::new(0, 240, 255),   // Cyber Cyan
    Rgb::new(255, 0, 170),   // Samurai Magenta
    Rgb::new(252, 238, 10),  // Arasaka Yellow
    Rgb::new(255, 42, 109),  // Netrunner Red
    Rgb::new(157, 78, 221),  // Synth Purple
    Rgb::new(0, 136, 255),   // Holo Blue
    Rgb::new(0, 255, 163),   // Matrix Mint
    Rgb::new(255, 107, 13),  // Cyber Amber
    Rgb::new(225, 238, 255), // Cold White
    Rgb::new(0, 0, 0),       // Blackout
];

#[derive(Parser, Debug)]
#[command(name = "g15-rgb", about = "G15 Aura Deck — Cyberpunk 4-zone RGB controller (AW-ELC)")]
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
            self.toast("NO AW-ELC LINK // PREVIEW ONLY", true);
            return;
        };
        if !dev.writable {
            self.toast("PERMISSION DENIED // INSTALL UDEV RULE", true);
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
                Ok(()) => self.toast("SYNC OK // HARDWARE UPDATED", false),
                Err(err) => self.toast(format!("TX FAIL // {err}"), true),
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
                self.toast(format!("GAIN FAIL // {err}"), true);
            }
        }
    }

    fn flash_zone(&mut self, zone_idx: usize) {
        let Some(dev) = self.device.clone() else {
            self.toast("NO AW-ELC DEVICE DETECTED", true);
            return;
        };
        let ids = self.config.scheme.ids();
        let id = ids[zone_idx.min(3)];
        match AwElcController::open(dev, self.config.use_ioctl) {
            Ok(mut ctrl) => match ctrl.probe_zone(id, Rgb::new(0, 240, 255)) {
                Ok(()) => self.toast(format!("PROBE OK // Z{} (0x{id:02X})", zone_idx + 1), false),
                Err(err) => self.toast(format!("PROBE FAIL // {err}"), true),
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
                // Header Deck
                cyber_card(CYAN, MAGENTA).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("G15")
                                        .monospace()
                                        .size(21.0)
                                        .strong()
                                        .color(YELLOW),
                                );
                                ui.label(
                                    RichText::new("//")
                                        .monospace()
                                        .size(21.0)
                                        .strong()
                                        .color(MAGENTA),
                                );
                                ui.label(
                                    RichText::new("AURA DECK")
                                        .monospace()
                                        .size(21.0)
                                        .strong()
                                        .color(CYAN),
                                );
                            });
                            let sub = match &self.device {
                                Some(d) => format!(
                                    "LINK: {} [{:04x}:{:04x}] @ {}",
                                    d.name,
                                    d.vid,
                                    d.pid,
                                    d.path.display()
                                ),
                                None => "LINK: OFFLINE // SIMULATION MODE".into(),
                            };
                            ui.label(RichText::new(sub).monospace().size(10.5).color(TEXT_MUTED));
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let apply_btn = egui::Button::new(
                                RichText::new("EXECUTE // APPLY")
                                    .monospace()
                                    .strong()
                                    .size(12.0)
                                    .color(BG_BASE),
                            )
                            .fill(CYAN)
                            .stroke(Stroke::new(1.0_f32, Color32::WHITE))
                            .corner_radius(CornerRadius::same(4))
                            .min_size(egui::vec2(142.0, 30.0));
                            if ui.add(apply_btn).clicked() {
                                self.apply_now();
                            }

                            let diag_btn = egui::Button::new(
                                RichText::new("DIAG // PROBE")
                                    .monospace()
                                    .size(11.5)
                                    .color(YELLOW),
                            )
                            .fill(alpha(YELLOW, 22))
                            .stroke(Stroke::new(1.0_f32, alpha(YELLOW, 150)))
                            .corner_radius(CornerRadius::same(4));
                            if ui.add(diag_btn).clicked() {
                                self.show_diag = !self.show_diag;
                            }

                            let (pill, col) = match &self.device {
                                Some(d) if d.writable => ("[ONLINE]", MINT),
                                Some(_) => ("[LOCKED]", YELLOW),
                                None => ("[SIM]", MAGENTA),
                            };
                            egui::Frame::new()
                                .fill(alpha(col, 24))
                                .stroke(Stroke::new(1.0_f32, alpha(col, 160)))
                                .corner_radius(CornerRadius::same(4))
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(pill).monospace().size(10.5).strong().color(col));
                                });
                        });
                    });
                });

                // Udev onboarding notice if device locked
                if let Some(d) = &self.device {
                    if !d.writable {
                        ui.add_space(6.0);
                        egui::Frame::new()
                            .fill(alpha(YELLOW, 18))
                            .stroke(Stroke::new(1.0_f32, alpha(YELLOW, 140)))
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::symmetric(12, 7))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new("UNLOCK HIDRAW //")
                                            .monospace()
                                            .strong()
                                            .color(YELLOW),
                                    );
                                    ui.code("cd ~/Arch-Linux-applications-for-G15/g15-rgb && ./packaging/install.sh");
                                });
                            });
                    }
                }

                ui.add_space(8.0);

                // Interactive glowing 4-zone Dell G15 keyboard deck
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

                // Dual control panels
                ui.columns(2, |cols| {
                    cyber_card(CYAN, BORDER_SUBTLE).show(&mut cols[0], |ui| {
                        section_header(ui, "MODE // SELECT", CYAN);
                        ui.horizontal_wrapped(|ui| {
                            for m in EffectMode::all() {
                                let active = self.config.mode == m;
                                let accent = match m {
                                    EffectMode::Off => CYBER_RED,
                                    EffectMode::Rainbow | EffectMode::Spectrum => MAGENTA,
                                    _ => CYAN,
                                };
                                let btn = egui::Button::new(
                                    RichText::new(m.label().to_uppercase())
                                        .monospace()
                                        .size(11.0)
                                        .color(if active { accent } else { TEXT_PRIMARY }),
                                )
                                .fill(if active { alpha(accent, 34) } else { BG_ELEVATED })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if active { accent } else { BORDER_SUBTLE },
                                ))
                                .corner_radius(CornerRadius::same(4));
                                if ui.add(btn).clicked() {
                                    self.config.mode = m;
                                    self.config.active_preset = None;
                                    self.apply_now();
                                }
                            }
                        });

                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            section_header(ui, "ZONE // MATRIX", MAGENTA);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .checkbox(&mut self.config.link_zones, "LINK ALL 4")
                                    .changed()
                                {
                                    if self.config.link_zones {
                                        let c = self.config.zones[self.selected_zone];
                                        self.config.zones = [c; 4];
                                    }
                                    self.config.save();
                                }
                            });
                        });

                        ui.horizontal(|ui| {
                            for i in 0..4 {
                                let sel = self.config.link_zones || self.selected_zone == i;
                                let col = self.config.zones[i].to_color32();
                                let btn = egui::Button::new(
                                    RichText::new(format!("Z{}", i + 1))
                                        .monospace()
                                        .strong()
                                        .size(11.5)
                                        .color(if sel { col } else { TEXT_SECONDARY }),
                                )
                                .fill(if sel { alpha(col, 32) } else { BG_ELEVATED })
                                .stroke(Stroke::new(
                                    1.2_f32,
                                    if sel { col } else { BORDER_SUBTLE },
                                ))
                                .corner_radius(CornerRadius::same(4));
                                if ui.add(btn).clicked() {
                                    self.selected_zone = i;
                                }
                            }
                        });

                        let cur = self.config.zones[self.selected_zone];
                        let mut egui_col = cur.to_color32();
                        let mut col_changed = false;
                        ui.horizontal(|ui| {
                            if ui.color_edit_button_srgba(&mut egui_col).changed() {
                                col_changed = true;
                            }
                            ui.label(
                                RichText::new(format!("HEX // {}", cur.to_hex()))
                                    .monospace()
                                    .color(CYAN),
                            );
                        });

                        ui.horizontal_wrapped(|ui| {
                            for sw in QUICK_SWATCHES {
                                let (r, resp) =
                                    ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::click());
                                let p = ui.painter();
                                let active = cur == sw;
                                p.rect_filled(
                                    r.shrink(if active { 1.0 } else { 2.5 }),
                                    CornerRadius::same(3),
                                    sw.to_color32(),
                                );
                                p.rect_stroke(
                                    r.shrink(1.0),
                                    CornerRadius::same(3),
                                    Stroke::new(
                                        1.4_f32,
                                        if active { Color32::WHITE } else { BORDER_SUBTLE },
                                    ),
                                    egui::StrokeKind::Inside,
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
                                ui.label(
                                    RichText::new("MORPH TARGET:")
                                        .monospace()
                                        .size(11.0)
                                        .color(TEXT_SECONDARY),
                                );
                                let mut s2 = self.config.secondary.to_color32();
                                if ui.color_edit_button_srgba(&mut s2).changed() {
                                    self.config.secondary = Rgb::new(s2.r(), s2.g(), s2.b());
                                    self.config.save();
                                }
                            });
                        }
                    });

                    cyber_card(MAGENTA, BORDER_SUBTLE).show(&mut cols[1], |ui| {
                        section_header(ui, "OUTPUT // GAIN", YELLOW);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("LUM").monospace().size(11.5).color(YELLOW));
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.config.brightness, 0..=100)
                                        .suffix("%"),
                                )
                                .drag_stopped()
                            {
                                self.apply_brightness_only();
                            }
                        });
                        ui.horizontal(|ui| {
                            for pct in [0u8, 25, 50, 75, 100] {
                                let btn = egui::Button::new(
                                    RichText::new(format!("{pct}%")).monospace().size(11.0),
                                )
                                .corner_radius(CornerRadius::same(4));
                                if ui.add(btn).clicked() {
                                    self.config.brightness = pct;
                                    self.apply_brightness_only();
                                }
                            }
                        });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("SPD").monospace().size(11.5).color(CYAN));
                            if ui
                                .add(egui::Slider::new(&mut self.config.speed, 1..=100).suffix("%"))
                                .changed()
                            {
                                self.config.save();
                            }
                        });

                        ui.add_space(10.0);
                        section_header(ui, "PRESET // BANK", MINT);
                        let mut apply_preset: Option<RgbPreset> = None;
                        let mut delete_preset: Option<String> = None;
                        ui.horizontal_wrapped(|ui| {
                            for p in &self.config.presets {
                                let active =
                                    self.config.active_preset.as_deref() == Some(p.name.as_str());
                                let swatch = p.zones[0].to_color32();
                                let btn = egui::Button::new(
                                    RichText::new(p.name.to_uppercase())
                                        .monospace()
                                        .size(11.0)
                                        .color(if active { swatch } else { TEXT_PRIMARY }),
                                )
                                .fill(if active { alpha(swatch, 32) } else { BG_ELEVATED })
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if active { swatch } else { BORDER_SUBTLE },
                                ))
                                .corner_radius(CornerRadius::same(4));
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
                                    .hint_text("NEW PRESET NAME...")
                                    .desired_width(185.0),
                            );
                            let save_btn = egui::Button::new(
                                RichText::new("SAVE").monospace().size(11.0).color(MINT),
                            )
                            .corner_radius(CornerRadius::same(4));
                            if ui
                                .add_enabled(!self.new_preset_name.trim().is_empty(), save_btn)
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
                                self.toast("PRESET SAVED // BANK UPDATED", false);
                            }
                        });
                    });
                });

                // Status bar / toast
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "MODE: {}  |  GAIN: {}%  |  SPD: {}%  |  SCHEME: {}",
                            self.config.mode.label().to_uppercase(),
                            self.config.brightness,
                            self.config.speed,
                            self.config.scheme.label()
                        ))
                        .monospace()
                        .size(10.5)
                        .color(TEXT_MUTED),
                    );
                    if let Some(toast) = &self.toast {
                        if Instant::now() < toast.until {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let col = if toast.is_error { CYBER_RED } else { MINT };
                                ui.label(
                                    RichText::new(&toast.text)
                                        .monospace()
                                        .strong()
                                        .size(11.0)
                                        .color(col),
                                );
                            });
                        }
                    }
                });

                // Diagnostics & Zone Probe Drawer
                if self.show_diag {
                    let mut open = self.show_diag;
                    egui::Window::new("AW-ELC // DIAGNOSTICS & PROBE")
                        .open(&mut open)
                        .collapsible(false)
                        .resizable(false)
                        .show(ctx, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("ZONE ADDRESSING:").monospace().size(11.5));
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
                                    RichText::new(format!("dell::kbd_backlight ACPI: {cur}/{max}"))
                                        .monospace()
                                        .size(11.0)
                                        .color(CYAN),
                                );
                            }
                            ui.separator();
                            ui.label(RichText::new("FLASH PHYSICAL ZONE:").monospace().size(11.0).color(YELLOW));
                            ui.horizontal(|ui| {
                                for z in 0..4 {
                                    if ui
                                        .button(RichText::new(format!("Z{}", z + 1)).monospace())
                                        .clicked()
                                    {
                                        self.flash_zone(z);
                                    }
                                }
                            });
                        });
                    self.show_diag = open;
                }
            });
    }
}

fn section_header(ui: &mut egui::Ui, label: &str, color: Color32) {
    ui.label(
        RichText::new(label)
            .monospace()
            .size(11.0)
            .strong()
            .color(color),
    );
}

fn cyber_card(border_a: Color32, _border_b: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(BG_PANEL)
        .stroke(Stroke::new(1.0_f32, alpha(border_a, 105)))
        .corner_radius(CornerRadius::same(8))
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
    v.extreme_bg_color = Color32::from_rgb(5, 6, 12);
    v.window_stroke = Stroke::new(1.0_f32, alpha(CYAN, 130));
    v.window_corner_radius = CornerRadius::same(6);
    v.widgets.inactive.bg_fill = BG_ELEVATED;
    v.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    v.widgets.inactive.corner_radius = CornerRadius::same(4);
    v.widgets.hovered.bg_fill = Color32::from_rgb(26, 36, 62);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, CYAN);
    v.widgets.hovered.corner_radius = CornerRadius::same(4);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, MAGENTA);
    v.selection.bg_fill = alpha(CYAN, 55);
    v.selection.stroke = Stroke::new(1.0_f32, CYAN);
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
            .with_inner_size([980.0, 660.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(AuraApp::new(cc)))),
    )
}
