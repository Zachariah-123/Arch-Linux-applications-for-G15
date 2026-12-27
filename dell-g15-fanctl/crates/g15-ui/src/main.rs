mod client;
mod theme;
mod widgets;

use clap::Parser;
use client::{BackendClient, BackendUpdate};
use egui::{Align, CornerRadius, Layout, RichText, Stroke};
use g15_core::{
    ControlMode, DaemonConfig, DaemonStatus, FanCurve, Preset, Request, SensorCategory,
    TempSource, APP_NAME, DEFAULT_SOCKET_PATH,
};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use theme::alpha;
use widgets::TelemetrySample;

#[derive(Parser, Debug)]
#[command(name = "g15-ui", about = "Dell G15 Thermal Studio native GUI")]
struct Args {
    #[arg(long, default_value = DEFAULT_SOCKET_PATH)]
    socket: PathBuf,

    /// Launch with simulated Dell G15 hardware preview.
    #[arg(long)]
    mock: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    Curves,
    Sensors,
    Settings,
}

struct Toast {
    message: String,
    is_error: bool,
    until: Instant,
}

struct ThermalApp {
    client: BackendClient,
    status: Option<DaemonStatus>,
    connected_daemon: bool,
    conn_error: Option<String>,
    tab: Tab,
    history: VecDeque<TelemetrySample>,
    spin_angles: [f32; 2],
    last_frame: Instant,
    toast: Option<Toast>,

    // Editable local draft state for smooth sliders & curve dragging
    draft_cpu_pct: u8,
    draft_gpu_pct: u8,
    draft_link: bool,
    draft_cpu_curve: FanCurve,
    draft_gpu_curve: FanCurve,
    curves_dirty: bool,
    draft_settings: DaemonConfig,
    settings_dirty: bool,
    new_preset_name: String,
    new_preset_desc: String,
    initialized_drafts: bool,
    last_manual_send: Instant,
}

impl ThermalApp {
    fn new(cc: &eframe::CreationContext<'_>, args: &Args) -> Self {
        theme::apply_theme(&cc.egui_ctx);
        let client = BackendClient::spawn(args.socket.clone(), args.mock, cc.egui_ctx.clone());
        Self {
            client,
            status: None,
            connected_daemon: false,
            conn_error: None,
            tab: Tab::Dashboard,
            history: VecDeque::with_capacity(90),
            spin_angles: [0.0, 0.0],
            last_frame: Instant::now(),
            toast: None,
            draft_cpu_pct: 50,
            draft_gpu_pct: 50,
            draft_link: false,
            draft_cpu_curve: FanCurve::balanced(TempSource::Cpu),
            draft_gpu_curve: FanCurve::balanced(TempSource::Gpu),
            curves_dirty: false,
            draft_settings: DaemonConfig::default(),
            settings_dirty: false,
            new_preset_name: String::new(),
            new_preset_desc: String::new(),
            initialized_drafts: false,
            last_manual_send: Instant::now() - Duration::from_secs(10),
        }
    }

    fn ingest_updates(&mut self) {
        while let Some(upd) = self.client.try_recv() {
            match upd {
                BackendUpdate::Connected(st) => {
                    self.connected_daemon = true;
                    self.conn_error = None;
                    self.apply_status(*st);
                }
                BackendUpdate::ReadOnlyLocal(st, err) => {
                    self.connected_daemon = false;
                    self.conn_error = Some(err);
                    self.apply_status(*st);
                }
                BackendUpdate::Toast { message, is_error } => {
                    self.toast = Some(Toast {
                        message,
                        is_error,
                        until: Instant::now() + Duration::from_secs(3),
                    });
                }
            }
        }
    }

    fn apply_status(&mut self, st: DaemonStatus) {
        let cpu_pct = st.fans.first().map(|f| f.target_pct).unwrap_or(0.0);
        let gpu_pct = st.fans.get(1).map(|f| f.target_pct).unwrap_or(0.0);
        self.history.push_back(TelemetrySample {
            cpu_temp: st.cpu_temp_c,
            gpu_temp: st.gpu_temp_c,
            cpu_pct,
            gpu_pct,
        });
        while self.history.len() > 90 {
            self.history.pop_front();
        }

        if !self.initialized_drafts {
            self.draft_cpu_pct = st.manual_cpu_pct;
            self.draft_gpu_pct = st.manual_gpu_pct;
            self.draft_link = st.link_fans;
            self.draft_cpu_curve = st.config.cpu_curve.clone();
            self.draft_gpu_curve = st.config.gpu_curve.clone();
            self.draft_settings = st.config.clone();
            self.initialized_drafts = true;
        } else {
            self.draft_link = st.link_fans;
            if !self.curves_dirty {
                self.draft_cpu_curve = st.config.cpu_curve.clone();
                self.draft_gpu_curve = st.config.gpu_curve.clone();
            }
            if !self.settings_dirty {
                self.draft_settings = st.config.clone();
            }
        }

        self.status = Some(st);
    }

    fn controls_enabled(&self) -> bool {
        self.connected_daemon
    }

    fn draw_header(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(theme::BG_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(egui::Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Branding
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(APP_NAME)
                                .size(19.0)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        let sub = self
                            .status
                            .as_ref()
                            .map(|s| {
                                format!(
                                    "{} · BIOS {} · {}",
                                    s.diagnostics.product_name,
                                    s.diagnostics.bios_version,
                                    s.backend_name
                                )
                            })
                            .unwrap_or_else(|| "Detecting Dell G15 sensors...".into());
                        ui.label(RichText::new(sub).size(11.5).color(theme::TEXT_MUTED));
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let enabled = self.controls_enabled();
                        let gmode_active = self
                            .status
                            .as_ref()
                            .map(|s| s.active_profile == "performance" && s.mode == ControlMode::Manual && s.manual_cpu_pct == 100)
                            .unwrap_or(false);

                        // G-Mode Quick Button
                        let g_btn = egui::Button::new(
                            RichText::new(if gmode_active { "G-MODE ON" } else { "G-MODE MAX" })
                                .strong()
                                .size(12.0)
                                .color(if gmode_active {
                                    theme::BG_BASE
                                } else {
                                    theme::ACCENT_GMODE
                                }),
                        )
                        .fill(if gmode_active {
                            theme::ACCENT_GMODE
                        } else {
                            alpha(theme::ACCENT_GMODE, 28)
                        })
                        .stroke(Stroke::new(1.0_f32, alpha(theme::ACCENT_GMODE, 160)))
                        .corner_radius(CornerRadius::same(8));

                        if ui.add_enabled(enabled, g_btn).clicked() {
                            self.client.send(Request::ToggleGMode);
                        }

                        // BIOS Auto Quick Button
                        let auto_btn = egui::Button::new(
                            RichText::new("BIOS Auto")
                                .size(12.0)
                                .color(theme::TEXT_PRIMARY),
                        )
                        .corner_radius(CornerRadius::same(8));
                        if ui.add_enabled(enabled, auto_btn).clicked() {
                            self.client.send(Request::ResetToBios);
                        }

                        // Connection status pill
                        let (pill_text, pill_col) = if self.status.as_ref().map(|s| s.mock_mode).unwrap_or(false) {
                            ("PREVIEW", theme::ACCENT_WARN)
                        } else if self.connected_daemon {
                            ("DAEMON LIVE", theme::ACCENT_OK)
                        } else {
                            ("READ-ONLY", theme::ACCENT_WARN)
                        };
                        egui::Frame::new()
                            .fill(alpha(pill_col, 28))
                            .stroke(Stroke::new(1.0_f32, alpha(pill_col, 130)))
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(egui::Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.label(RichText::new(pill_text).monospace().size(10.5).strong().color(pill_col));
                            });
                    });
                });
            });

        // Safety override alert banner
        if let Some(st) = &self.status {
            if st.safety_active {
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(alpha(theme::ACCENT_HOT, 38))
                    .stroke(Stroke::new(1.2_f32, theme::ACCENT_HOT))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!(
                                "THERMAL SAFETY OVERRIDE ACTIVE — Fans locked at 100% ({})",
                                st.safety_reason.as_deref().unwrap_or("critical temperature")
                            ))
                            .strong()
                            .color(theme::ACCENT_HOT),
                        );
                    });
            }
        }

        // Daemon not running banner (friendly onboarding)
        if !self.connected_daemon && self.status.is_some() {
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(alpha(theme::ACCENT_WARN, 22))
                .stroke(Stroke::new(1.0_f32, alpha(theme::ACCENT_WARN, 120)))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Showing live read-only sensors.")
                                .strong()
                                .color(theme::ACCENT_WARN),
                        );
                        ui.label(
                            RichText::new("Start g15-fand to unlock fan speed & profile writes:")
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.code("sudo systemctl enable --now g15-fand");
                    });
                });
        }
    }

    fn draw_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let tabs = [
                (Tab::Dashboard, "Dashboard"),
                (Tab::Curves, "Fan Curves"),
                (Tab::Sensors, "Sensors"),
                (Tab::Settings, "Settings"),
            ];
            for (tab, label) in tabs {
                let selected = self.tab == tab;
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(13.0)
                        .strong()
                        .color(if selected {
                            theme::ACCENT_CPU
                        } else {
                            theme::TEXT_SECONDARY
                        }),
                )
                .fill(if selected {
                    alpha(theme::ACCENT_CPU, 28)
                } else {
                    theme::BG_PANEL
                })
                .stroke(Stroke::new(
                     1.0_f32,
                    if selected {
                        theme::ACCENT_CPU
                    } else {
                        theme::BORDER_SUBTLE
                    },
                ))
                .corner_radius(CornerRadius::same(9))
                .min_size(egui::vec2(108.0, 32.0));

                if ui.add(btn).clicked() {
                    self.tab = tab;
                }
            }

            if let Some(toast) = &self.toast {
                if Instant::now() < toast.until {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let col = if toast.is_error {
                            theme::ACCENT_HOT
                        } else {
                            theme::ACCENT_OK
                        };
                        ui.label(RichText::new(&toast.message).size(12.0).color(col));
                    });
                }
            }
        });
    }

    fn draw_dashboard(&mut self, ui: &mut egui::Ui) {
        let Some(st) = self.status.clone() else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Reading hardware telemetry...").color(theme::TEXT_MUTED));
            });
            return;
        };

        let enabled = self.controls_enabled();
        let cpu_fan = st.fans.first();
        let gpu_fan = st.fans.get(1);

        // Two radial RPM gauges side by side
        ui.columns(2, |cols| {
            let (rpm, max_r, temp, tgt, raw) = cpu_fan
                .map(|f| (f.rpm, f.max_rpm, f.temp_c, f.target_pct, f.raw_boost))
                .unwrap_or((0, 4800, st.cpu_temp_c, 0.0, 0));
            widgets::fan_gauge(
                &mut cols[0],
                "CPU Fan",
                rpm,
                max_r,
                temp,
                tgt,
                raw,
                theme::ACCENT_CPU,
                self.spin_angles[0],
                st.mode.label(),
            );

            let (rpm2, max_r2, temp2, tgt2, raw2) = gpu_fan
                .map(|f| (f.rpm, f.max_rpm, f.temp_c, f.target_pct, f.raw_boost))
                .unwrap_or((0, 4800, st.gpu_temp_c, 0.0, 0));
            widgets::fan_gauge(
                &mut cols[1],
                "GPU Fan",
                rpm2,
                max_r2,
                temp2,
                tgt2,
                raw2,
                theme::ACCENT_GPU,
                self.spin_angles[1],
                st.mode.label(),
            );
        });

        ui.add_space(4.0);

        // Mode & Manual Sliders + Platform Profiles
        ui.columns(2, |cols| {
            theme::card_frame().show(&mut cols[0], |ui| {
                ui.label(RichText::new("FAN CONTROL MODE").size(11.0).strong().color(theme::TEXT_MUTED));
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    for mode in [ControlMode::Auto, ControlMode::Manual, ControlMode::Curve] {
                        let active = st.mode == mode;
                        let btn = egui::Button::new(
                            RichText::new(mode.label()).size(12.5).color(if active {
                                theme::ACCENT_CPU
                            } else {
                                theme::TEXT_SECONDARY
                            }),
                        )
                        .fill(if active {
                            alpha(theme::ACCENT_CPU, 32)
                        } else {
                            theme::BG_ELEVATED
                        })
                        .stroke(Stroke::new(
                             1.0_f32,
                            if active {
                                theme::ACCENT_CPU
                            } else {
                                theme::BORDER_SUBTLE
                            },
                        ))
                        .corner_radius(CornerRadius::same(8));
                        if ui.add_enabled(enabled, btn).clicked() {
                            self.client.send(Request::SetMode(mode));
                        }
                    }
                });

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Manual Fan Speed").strong().size(13.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut linked = self.draft_link;
                        if ui
                            .add_enabled(enabled, egui::Checkbox::new(&mut linked, "Link fans"))
                            .changed()
                        {
                            self.draft_link = linked;
                            self.client.send(Request::SetLinked(linked));
                        }
                    });
                });

                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("CPU").monospace().color(theme::ACCENT_CPU));
                    let resp = ui.add_enabled(
                        enabled,
                        egui::Slider::new(&mut self.draft_cpu_pct, 0..=100)
                            .suffix("%")
                            .clamping(egui::SliderClamping::Always),
                    );
                    if resp.changed() {
                        if self.draft_link {
                            self.draft_gpu_pct = self.draft_cpu_pct;
                        }
                        changed = true;
                    }
                });

                ui.horizontal(|ui| {
                    ui.label(RichText::new("GPU").monospace().color(theme::ACCENT_GPU));
                    let resp = ui.add_enabled(
                        enabled && !self.draft_link,
                        egui::Slider::new(&mut self.draft_gpu_pct, 0..=100)
                            .suffix("%")
                            .clamping(egui::SliderClamping::Always),
                    );
                    if resp.changed() {
                        changed = true;
                    }
                });

                // Quick snap buttons
                ui.horizontal(|ui| {
                    for pct in [0u8, 25, 50, 75, 100] {
                        let lbl = if pct == 0 { "BIOS" } else { "" };
                        let text = if lbl.is_empty() {
                            format!("{pct}%")
                        } else {
                            lbl.to_string()
                        };
                        if ui
                            .add_enabled(enabled, egui::Button::new(RichText::new(text).monospace().size(11.0)))
                            .clicked()
                        {
                            self.draft_cpu_pct = pct;
                            self.draft_gpu_pct = pct;
                            if pct == 0 {
                                self.client.send(Request::SetMode(ControlMode::Auto));
                            } else {
                                self.client.send(Request::SetManualBoost {
                                    cpu_pct: pct,
                                    gpu_pct: pct,
                                });
                            }
                        }
                    }
                });

                if changed && self.last_manual_send.elapsed() > Duration::from_millis(80) {
                    self.last_manual_send = Instant::now();
                    self.client.send(Request::SetManualBoost {
                        cpu_pct: self.draft_cpu_pct,
                        gpu_pct: self.draft_gpu_pct,
                    });
                }
            });

            theme::card_frame().show(&mut cols[1], |ui| {
                ui.label(RichText::new("THERMAL PLATFORM PROFILE").size(11.0).strong().color(theme::TEXT_MUTED));
                ui.add_space(4.0);

                ui.horizontal_wrapped(|ui| {
                    for prof in &st.available_profiles {
                        let active = st.active_profile == *prof;
                        let accent = if prof == "performance" {
                            theme::ACCENT_GMODE
                        } else if prof == "custom" {
                            theme::ACCENT_GPU
                        } else {
                            theme::ACCENT_CPU
                        };
                        let btn = egui::Button::new(
                            RichText::new(prof).monospace().size(12.0).color(if active {
                                accent
                            } else {
                                theme::TEXT_SECONDARY
                            }),
                        )
                        .fill(if active {
                            alpha(accent, 34)
                        } else {
                            theme::BG_ELEVATED
                        })
                        .stroke(Stroke::new(
                             1.0_f32,
                            if active { accent } else { theme::BORDER_SUBTLE },
                        ))
                        .corner_radius(CornerRadius::same(8));

                        if ui
                            .add_enabled(enabled, btn)
                            .on_hover_text(theme::profile_description(prof))
                            .clicked()
                        {
                            self.client.send(Request::SetProfile(prof.clone()));
                        }
                    }
                });

                ui.add_space(4.0);
                ui.label(
                    RichText::new(theme::profile_description(&st.active_profile))
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );

                ui.add_space(10.0);
                ui.label(RichText::new("CURVE PRESETS").size(11.0).strong().color(theme::TEXT_MUTED));
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    for preset in &st.config.presets {
                        let active = st.active_preset.as_deref() == Some(preset.name.as_str())
                            && st.mode == ControlMode::Curve;
                        let btn = egui::Button::new(
                            RichText::new(&preset.name).size(12.0).color(if active {
                                theme::ACCENT_OK
                            } else {
                                theme::TEXT_PRIMARY
                            }),
                        )
                        .fill(if active {
                            alpha(theme::ACCENT_OK, 28)
                        } else {
                            theme::BG_ELEVATED
                        })
                        .stroke(Stroke::new(
                             1.0_f32,
                            if active {
                                theme::ACCENT_OK
                            } else {
                                theme::BORDER_SUBTLE
                            },
                        ))
                        .corner_radius(CornerRadius::same(8));
                        if ui
                            .add_enabled(enabled, btn)
                            .on_hover_text(&preset.description)
                            .clicked()
                        {
                            self.client.send(Request::ApplyPreset(preset.name.clone()));
                        }
                    }
                });

                if let Some(nv) = &st.nvidia {
                    ui.add_space(8.0);
                    let util = nv.utilization_pct.map(|u| format!("{u:.0}%")).unwrap_or_else(|| "—".into());
                    let clk = nv.clock_graphics_mhz.map(|c| format!("{c} MHz")).unwrap_or_else(|| "—".into());
                    let pwr = nv
                        .power_w
                        .map(|w| format!("{w:.1} W"))
                        .unwrap_or_else(|| "idle".into());
                    ui.label(
                        RichText::new(format!("{} · Util {util} · {clk} · {pwr}", nv.name))
                            .monospace()
                            .size(11.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                }
            });
        });

        ui.add_space(4.0);
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("LIVE TELEMETRY HISTORY").size(11.0).strong().color(theme::TEXT_MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{} samples", self.history.len()))
                            .monospace()
                            .size(11.0)
                            .color(theme::TEXT_MUTED),
                    );
                });
            });
            ui.add_space(4.0);
            widgets::telemetry_chart(ui, &self.history);
        });
    }

    fn draw_curves(&mut self, ui: &mut egui::Ui) {
        let Some(st) = self.status.clone() else {
            return;
        };
        let enabled = self.controls_enabled();

        theme::card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("PRESETS:").size(11.0).strong().color(theme::TEXT_MUTED));
                for preset in &st.config.presets {
                    let active = st.active_preset.as_deref() == Some(preset.name.as_str());
                    let btn = egui::Button::new(RichText::new(&preset.name).size(12.0))
                        .fill(if active {
                            alpha(theme::ACCENT_CPU, 30)
                        } else {
                            theme::BG_ELEVATED
                        })
                        .stroke(Stroke::new(
                             1.0_f32,
                            if active {
                                theme::ACCENT_CPU
                            } else {
                                theme::BORDER_SUBTLE
                            },
                        ));
                    if ui
                        .add(btn)
                        .on_hover_text(&preset.description)
                        .clicked()
                    {
                        self.draft_cpu_curve = preset.cpu_curve.clone();
                        self.draft_gpu_curve = preset.gpu_curve.clone();
                        self.curves_dirty = true;
                        if enabled {
                            self.client.send(Request::ApplyPreset(preset.name.clone()));
                            self.curves_dirty = false;
                        }
                    }
                    if !preset.builtin && enabled {
                        if ui
                            .small_button("✕")
                            .on_hover_text("Delete custom preset")
                            .clicked()
                        {
                            self.client.send(Request::DeletePreset(preset.name.clone()));
                        }
                    }
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Tip: Drag points · Click empty graph to add · Right-click point to remove")
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let apply_btn = egui::Button::new(
                        RichText::new(if self.curves_dirty {
                            "Apply & Activate Curves *"
                        } else {
                            "Apply & Activate Curves"
                        })
                        .strong()
                        .color(theme::BG_BASE),
                    )
                    .fill(if enabled {
                        theme::ACCENT_CPU
                    } else {
                        theme::TEXT_MUTED
                    });
                    if ui.add_enabled(enabled, apply_btn).clicked() {
                        self.client.send(Request::SetCurves {
                            cpu: self.draft_cpu_curve.clone(),
                            gpu: self.draft_gpu_curve.clone(),
                        });
                        self.curves_dirty = false;
                    }
                    if ui
                        .add_enabled(self.curves_dirty, egui::Button::new("Revert"))
                        .clicked()
                    {
                        self.draft_cpu_curve = st.config.cpu_curve.clone();
                        self.draft_gpu_curve = st.config.gpu_curve.clone();
                        self.curves_dirty = false;
                    }
                });
            });
        });

        ui.add_space(4.0);

        ui.columns(2, |cols| {
            // CPU Fan Curve
            theme::card_frame().show(&mut cols[0], |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("CPU Fan Curve").strong().size(15.0).color(theme::ACCENT_CPU));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("cpu_src")
                            .selected_text(self.draft_cpu_curve.source.label())
                            .show_ui(ui, |ui| {
                                for src in [TempSource::Cpu, TempSource::Gpu, TempSource::MaxCpuGpu] {
                                    if ui
                                        .selectable_value(&mut self.draft_cpu_curve.source, src, src.label())
                                        .changed()
                                    {
                                        self.curves_dirty = true;
                                    }
                                }
                            });
                    });
                });

                let live_cpu = self
                    .draft_cpu_curve
                    .source
                    .select(st.cpu_temp_c, st.gpu_temp_c);
                if widgets::curve_editor(
                    ui,
                    "cpu",
                    &mut self.draft_cpu_curve,
                    live_cpu,
                    theme::ACCENT_CPU,
                ) {
                    self.curves_dirty = true;
                }

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Hysteresis").size(12.0).color(theme::TEXT_SECONDARY));
                    if ui
                        .add(egui::Slider::new(&mut self.draft_cpu_curve.hysteresis_c, 0.0..=12.0).suffix("°C"))
                        .changed()
                    {
                        self.curves_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Ramp step").size(12.0).color(theme::TEXT_SECONDARY));
                    if ui
                        .add(egui::Slider::new(&mut self.draft_cpu_curve.max_step_pct, 1.0..=100.0).suffix("%/tick"))
                        .changed()
                    {
                        self.curves_dirty = true;
                    }
                });
            });

            // GPU Fan Curve
            theme::card_frame().show(&mut cols[1], |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("GPU Fan Curve").strong().size(15.0).color(theme::ACCENT_GPU));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("gpu_src")
                            .selected_text(self.draft_gpu_curve.source.label())
                            .show_ui(ui, |ui| {
                                for src in [TempSource::Gpu, TempSource::Cpu, TempSource::MaxCpuGpu] {
                                    if ui
                                        .selectable_value(&mut self.draft_gpu_curve.source, src, src.label())
                                        .changed()
                                    {
                                        self.curves_dirty = true;
                                    }
                                }
                            });
                    });
                });

                let live_gpu = self
                    .draft_gpu_curve
                    .source
                    .select(st.cpu_temp_c, st.gpu_temp_c);
                if widgets::curve_editor(
                    ui,
                    "gpu",
                    &mut self.draft_gpu_curve,
                    live_gpu,
                    theme::ACCENT_GPU,
                ) {
                    self.curves_dirty = true;
                }

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Hysteresis").size(12.0).color(theme::TEXT_SECONDARY));
                    if ui
                        .add(egui::Slider::new(&mut self.draft_gpu_curve.hysteresis_c, 0.0..=12.0).suffix("°C"))
                        .changed()
                    {
                        self.curves_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Ramp step").size(12.0).color(theme::TEXT_SECONDARY));
                    if ui
                        .add(egui::Slider::new(&mut self.draft_gpu_curve.max_step_pct, 1.0..=100.0).suffix("%/tick"))
                        .changed()
                    {
                        self.curves_dirty = true;
                    }
                });
            });
        });

        ui.add_space(4.0);
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("SAVE AS CUSTOM PRESET").size(11.0).strong().color(theme::TEXT_MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_preset_name)
                        .hint_text("Preset name (e.g. Night Compile)")
                        .desired_width(210.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_preset_desc)
                        .hint_text("Short description")
                        .desired_width(260.0),
                );
                let can_save = enabled && !self.new_preset_name.trim().is_empty();
                if ui.add_enabled(can_save, egui::Button::new("Save Preset")).clicked() {
                    self.client.send(Request::SavePreset(Preset {
                        name: self.new_preset_name.trim().to_string(),
                        description: self.new_preset_desc.trim().to_string(),
                        builtin: false,
                        profile: Some(st.active_profile.clone()),
                        cpu_curve: self.draft_cpu_curve.clone(),
                        gpu_curve: self.draft_gpu_curve.clone(),
                    }));
                    self.new_preset_name.clear();
                    self.new_preset_desc.clear();
                }
            });
        });
    }

    fn draw_sensors(&mut self, ui: &mut egui::Ui) {
        let Some(st) = self.status.as_ref() else {
            return;
        };

        let categories = [
            SensorCategory::Cpu,
            SensorCategory::Gpu,
            SensorCategory::Memory,
            SensorCategory::System,
            SensorCategory::Storage,
            SensorCategory::Wireless,
            SensorCategory::Battery,
        ];

        egui::ScrollArea::vertical().show(ui, |ui| {
            for cat in categories {
                let list: Vec<_> = st.sensors.iter().filter(|s| s.category == cat).collect();
                if list.is_empty() {
                    continue;
                }
                theme::card_frame().show(ui, |ui| {
                    ui.label(
                        RichText::new(cat.label().to_uppercase())
                            .size(11.5)
                            .strong()
                            .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(4.0);
                    egui::Grid::new(format!("sensor_grid_{}", cat.label()))
                        .num_columns(4)
                        .spacing([18.0, 8.0])
                        .min_col_width(90.0)
                        .show(ui, |ui| {
                            for s in list {
                                let col = theme::temp_color(s.temp_c);
                                ui.label(RichText::new(&s.label).color(theme::TEXT_PRIMARY));
                                ui.label(RichText::new(&s.chip).monospace().size(11.0).color(theme::TEXT_MUTED));
                                let max_ref = s.max_c.unwrap_or(100.0).max(50.0);
                                let frac = (s.temp_c / max_ref).clamp(0.0, 1.0);
                                let bar = egui::ProgressBar::new(frac)
                                    .desired_width(180.0)
                                    .desired_height(8.0)
                                    .fill(col);
                                ui.add(bar);
                                ui.label(
                                    RichText::new(format!("{:5.1} °C", s.temp_c))
                                        .monospace()
                                        .strong()
                                        .color(col),
                                );
                                ui.end_row();
                            }
                        });
                });
                ui.add_space(4.0);
            }
        });
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui) {
        let Some(st) = self.status.clone() else {
            return;
        };
        let enabled = self.controls_enabled();

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.columns(2, |cols| {
                theme::card_frame().show(&mut cols[0], |ui| {
                    ui.label(RichText::new("DAEMON & SAFETY").size(11.5).strong().color(theme::TEXT_MUTED));
                    ui.add_space(6.0);

                    if ui
                        .add_enabled(
                            enabled,
                            egui::Checkbox::new(
                                &mut self.draft_settings.safety_override_enabled,
                                "Enable emergency 100% thermal override",
                            ),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label("CPU emergency limit");
                        if ui
                            .add_enabled(
                                enabled,
                                egui::Slider::new(&mut self.draft_settings.cpu_emergency_temp_c, 75.0..=105.0)
                                    .suffix("°C"),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("GPU emergency limit");
                        if ui
                            .add_enabled(
                                enabled,
                                egui::Slider::new(&mut self.draft_settings.gpu_emergency_temp_c, 70.0..=98.0)
                                    .suffix("°C"),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Poll interval");
                        if ui
                            .add_enabled(
                                enabled,
                                egui::Slider::new(&mut self.draft_settings.poll_interval_ms, 250..=5000)
                                    .suffix(" ms"),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Keep-alive re-apply");
                        if ui
                            .add_enabled(
                                enabled,
                                egui::Slider::new(&mut self.draft_settings.reapply_interval_secs, 0..=120)
                                    .suffix(" s"),
                            )
                            .changed()
                        {
                            self.settings_dirty = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Boost max scale");
                        egui::ComboBox::from_id_salt("boost_scale")
                            .selected_text(format!("0–{}", self.draft_settings.boost_max))
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_value(&mut self.draft_settings.boost_max, 255, "0–255 (kernel upstream)")
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                                if ui
                                    .selectable_value(&mut self.draft_settings.boost_max, 100, "0–100 (legacy %)")
                                    .changed()
                                {
                                    self.settings_dirty = true;
                                }
                            });
                    });
                    if ui
                        .add_enabled(
                            enabled,
                            egui::Checkbox::new(
                                &mut self.draft_settings.use_custom_profile_for_override,
                                "Switch profile to 'custom' when overriding fans",
                            ),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }
                    if ui
                        .add_enabled(
                            enabled,
                            egui::Checkbox::new(
                                &mut self.draft_settings.enable_nvidia_smi,
                                "Poll nvidia-smi for RTX GPU telemetry",
                            ),
                        )
                        .changed()
                    {
                        self.settings_dirty = true;
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let save_btn = egui::Button::new(
                            RichText::new("Save Settings").strong().color(theme::BG_BASE),
                        )
                        .fill(if enabled {
                            theme::ACCENT_CPU
                        } else {
                            theme::TEXT_MUTED
                        });
                        if ui.add_enabled(enabled, save_btn).clicked() {
                            self.client
                                .send(Request::UpdateSettings(self.draft_settings.clone()));
                            self.settings_dirty = false;
                        }
                        if ui
                            .add_enabled(self.settings_dirty, egui::Button::new("Revert"))
                            .clicked()
                        {
                            self.draft_settings = st.config.clone();
                            self.settings_dirty = false;
                        }
                    });
                });

                theme::card_frame().show(&mut cols[1], |ui| {
                    ui.label(RichText::new("HARDWARE DIAGNOSTICS").size(11.5).strong().color(theme::TEXT_MUTED));
                    ui.add_space(6.0);
                    let d = &st.diagnostics;
                    diag_row(ui, "Model", &d.product_name);
                    diag_row(ui, "BIOS", &d.bios_version);
                    diag_row(ui, "Kernel", &d.kernel_version);
                    diag_row(
                        ui,
                        "alienware_wmi",
                        d.alienware_hwmon_path.as_deref().unwrap_or("not found"),
                    );
                    diag_row(
                        ui,
                        "Platform profile",
                        d.platform_profile_path.as_deref().unwrap_or("not found"),
                    );
                    diag_row(
                        ui,
                        "dell_ddv",
                        d.dell_ddv_hwmon_path.as_deref().unwrap_or("not found"),
                    );
                    diag_row(
                        ui,
                        "dell_smm",
                        d.dell_smm_hwmon_path.as_deref().unwrap_or("not found"),
                    );
                    diag_row(
                        ui,
                        "Boost writable",
                        if d.writable_boost { "yes" } else { "no (daemon runs as root)" },
                    );
                    ui.add_space(6.0);
                    theme::subcard_frame().show(ui, |ui| {
                        ui.label(
                            RichText::new(&d.dell_smm_pwm_note)
                                .size(11.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                    });
                    if let Some(err) = &self.conn_error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(format!("Socket status: {err}")).monospace().size(11.0).color(theme::TEXT_MUTED));
                    }
                    if let Some(err) = &st.last_error {
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("Last daemon warning: {err}")).monospace().size(11.0).color(theme::ACCENT_WARN));
                    }
                });
            });
        });
    }
}

fn diag_row(ui: &mut egui::Ui, key: &str, val: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{key}:")).size(12.0).color(theme::TEXT_MUTED));
        ui.label(RichText::new(val).monospace().size(11.5).color(theme::TEXT_PRIMARY));
    });
}

impl eframe::App for ThermalApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ingest_updates();

        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;

        // Smooth spinning blade angles scaled by live RPM
        if let Some(st) = &self.status {
            for i in 0..2 {
                let rpm = st.fans.get(i).map(|f| f.rpm).unwrap_or(0) as f32;
                let speed = (rpm / 4800.0) * 14.0;
                self.spin_angles[i] = (self.spin_angles[i] + speed * dt) % std::f32::consts::TAU;
            }
            if st.fans.iter().any(|f| f.rpm > 0) {
                ctx.request_repaint_after(Duration::from_millis(33));
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG_BASE).inner_margin(egui::Margin::same(16)))
            .show(ctx, |ui| {
                self.draw_header(ui);
                ui.add_space(10.0);
                self.draw_tabs(ui);
                ui.add_space(10.0);

                match self.tab {
                    Tab::Dashboard => self.draw_dashboard(ui),
                    Tab::Curves => self.draw_curves(ui),
                    Tab::Sensors => self.draw_sensors(ui),
                    Tab::Settings => self.draw_settings(ui),
                }
            });
    }
}

fn main() -> eframe::Result<()> {
    let args = Args::parse();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_app_id("g15-ui")
            .with_inner_size([1120.0, 780.0])
            .with_min_inner_size([860.0, 620.0]),
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| Ok(Box::new(ThermalApp::new(cc, &args)))),
    )
}
