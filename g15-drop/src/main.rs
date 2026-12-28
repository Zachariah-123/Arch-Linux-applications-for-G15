mod protocol;
mod qr;
mod server;

use clap::{Parser, Subcommand};
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Pos2, Rect, RichText, Sense,
    Shape, Stroke, Style, Visuals,
};
use protocol::{detect_lan_ip, human_size, DropConfig, Peer};
use qr::QrMatrix;
use server::{send_announcement, send_file_to_peer, start_services, ServerState};
use std::f32::consts::TAU;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const APP_NAME: &str = "G15 // DROP";

const BG_BASE: Color32 = Color32::from_rgb(7, 8, 15);
const BG_PANEL: Color32 = Color32::from_rgb(13, 16, 29);
const BG_ELEVATED: Color32 = Color32::from_rgb(19, 24, 42);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(35, 48, 78);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 244, 255);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(152, 169, 200);
const TEXT_MUTED: Color32 = Color32::from_rgb(96, 112, 146);

const CYAN: Color32 = Color32::from_rgb(0, 240, 255);
const MAGENTA: Color32 = Color32::from_rgb(255, 0, 170);
const YELLOW: Color32 = Color32::from_rgb(252, 238, 10);
const MINT: Color32 = Color32::from_rgb(0, 255, 163);
const CYBER_RED: Color32 = Color32::from_rgb(255, 42, 109);

#[derive(Parser, Debug)]
#[command(name = "g15-drop", about = "Apple-ecosystem AirDrop bridge for Arch Linux (LocalSend v2 + Safari Web Portal + QR)")]
struct Args {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run headless receiver daemon on port 53317.
    Daemon,
    /// Print the local AirDrop web portal URL.
    Url,
}

struct DropApp {
    state: Arc<Mutex<ServerState>>,
    lan_ip: String,
    url: String,
    qr: Option<QrMatrix>,
    started_at: Instant,
    share_path_input: String,
    server_error: Option<String>,
    toast: Option<(String, bool, Instant)>,
}

impl DropApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let cfg = DropConfig::load();
        let port = cfg.port;
        let state = Arc::new(Mutex::new(ServerState::new(cfg)));
        let server_error = start_services(state.clone(), port).err();
        let lan_ip = detect_lan_ip();
        let url = format!("http://{lan_ip}:{port}/");
        let qr = qr::encode(&url);

        Self {
            state,
            lan_ip,
            url,
            qr,
            started_at: Instant::now(),
            share_path_input: String::new(),
            server_error,
            toast: None,
        }
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_err: bool) {
        self.toast = Some((msg.into(), is_err, Instant::now() + Duration::from_secs(3)));
    }
}

impl eframe::App for DropApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(50));

        // Handle OS drag-and-drop straight onto the window!
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            let mut added = 0;
            if let Ok(mut g) = self.state.lock() {
                for p in &dropped {
                    if g.add_shared_file(p).is_ok() {
                        added += 1;
                    }
                }
            }
            if added > 0 {
                self.set_toast(format!("SHARED {added} FILE(S) TO WEB DROP"), false);
            }
        }

        // Snapshot live state cleanly
        let (alias, port, auto_accept, save_dir, peers, offer, progress, history, shared, status_line) = {
            let g = self.state.lock().unwrap();
            let mut peer_list: Vec<Peer> = g.peers.values().cloned().collect();
            peer_list.sort_by(|a, b| a.info.alias.cmp(&b.info.alias));
            (
                g.config.alias.clone(),
                g.config.port,
                g.config.auto_accept,
                g.config.save_dir.clone(),
                peer_list,
                g.pending_offer.clone(),
                g.active_progress.clone(),
                g.history.clone(),
                g.shared.clone(),
                g.status_line.clone(),
            )
        };

        let elapsed = self.started_at.elapsed().as_secs_f32();

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_BASE).inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                // Header
                cyber_card(CYAN).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("G15").monospace().size(21.0).strong().color(YELLOW));
                                ui.label(RichText::new("//").monospace().size(21.0).strong().color(MAGENTA));
                                ui.label(RichText::new("DROP").monospace().size(21.0).strong().color(CYAN));
                            });
                            ui.label(
                                RichText::new(format!(
                                    "ALIAS: {alias}  ·  {}:{}  ·  LocalSend v2 + Safari Web AirDrop",
                                    self.lan_ip, port
                                ))
                                .monospace()
                                .size(10.5)
                                .color(TEXT_MUTED),
                            );
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button(RichText::new("OPEN FOLDER").monospace().size(11.0).color(CYAN))
                                .clicked()
                            {
                                let _ = Command::new("xdg-open").arg(&save_dir).spawn();
                            }
                            if ui
                                .button(RichText::new("PING LAN").monospace().size(11.0).color(YELLOW))
                                .clicked()
                            {
                                send_announcement(&self.state, port);
                                self.set_toast("BROADCASTED DISCOVERY BEACON", false);
                            }
                            let mut aa = auto_accept;
                            if ui
                                .checkbox(&mut aa, RichText::new("AUTO-ACCEPT").monospace().size(10.5))
                                .changed()
                            {
                                if let Ok(mut g) = self.state.lock() {
                                    g.config.auto_accept = aa;
                                    g.config.save();
                                }
                            }
                        });
                    });
                });

                if let Some(err) = &self.server_error {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(alpha(CYBER_RED, 28))
                        .stroke(Stroke::new(1.0_f32, CYBER_RED))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.label(RichText::new(format!("SERVER ERROR // {err}")).monospace().color(CYBER_RED));
                        });
                }

                ui.add_space(8.0);

                ui.columns(2, |cols| {
                    // Left column: Animated AirDrop Radar + Peers + Active Progress
                    cyber_card(CYAN).show(&mut cols[0], |ui| {
                        ui.label(RichText::new("RADAR // NEARBY APPLE & LOCALSEND PEERS").monospace().size(11.0).strong().color(CYAN));
                        ui.add_space(4.0);
                        draw_radar(ui, &peers, elapsed);
                        ui.add_space(6.0);

                        if peers.is_empty() {
                            ui.label(
                                RichText::new("No LocalSend peers detected yet.\nInstall free 'LocalSend' from iOS/macOS App Store — OR scan the QR code with iPhone Camera for zero-install AirDrop!")
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );
                        } else {
                            for p in &peers {
                                egui::Frame::new()
                                    .fill(BG_ELEVATED)
                                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new(&p.info.alias).strong().color(TEXT_PRIMARY));
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{} · {}",
                                                        p.info.device_model.as_deref().unwrap_or("Device"),
                                                        p.ip
                                                    ))
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(TEXT_MUTED),
                                                );
                                            });
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                let can_send = !self.share_path_input.trim().is_empty();
                                                if ui
                                                    .add_enabled(
                                                        can_send,
                                                        egui::Button::new(RichText::new("SEND").monospace().size(11.0).color(CYAN)),
                                                    )
                                                    .clicked()
                                                {
                                                    let fp = PathBuf::from(self.share_path_input.trim());
                                                    let st = self.state.clone();
                                                    let peer = p.clone();
                                                    thread::spawn(move || {
                                                        if let Err(err) = send_file_to_peer(st.clone(), peer, fp) {
                                                            if let Ok(mut g) = st.lock() {
                                                                g.status_line = format!("Send failed: {err}");
                                                            }
                                                        }
                                                    });
                                                    self.set_toast(format!("SENDING TO {}...", p.info.alias), false);
                                                }
                                            });
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        }

                        if let Some((fname, done, total)) = &progress {
                            ui.add_space(6.0);
                            let frac = (*done as f32 / (*total).max(1) as f32).clamp(0.0, 1.0);
                            ui.label(
                                RichText::new(format!(
                                    "TX // {}  ({} / {})",
                                    fname,
                                    human_size(*done),
                                    human_size(*total)
                                ))
                                .monospace()
                                .size(11.0)
                                .color(MINT),
                            );
                            ui.add(egui::ProgressBar::new(frac).fill(CYAN).desired_height(8.0));
                        }
                    });

                    // Right column: QR Code Web AirDrop + Send / Share + Recent History
                    cyber_card(MAGENTA).show(&mut cols[1], |ui| {
                        ui.label(RichText::new("QR // ZERO-INSTALL IPHONE AIRDROP").monospace().size(11.0).strong().color(MAGENTA));
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            if let Some(matrix) = &self.qr {
                                draw_qr(ui, matrix, 138.0);
                            }
                            ui.vertical(|ui| {
                                ui.label(RichText::new("1. Point iPhone Camera").size(12.0).color(TEXT_PRIMARY));
                                ui.label(RichText::new("2. Tap link in Safari").size(12.0).color(TEXT_PRIMARY));
                                ui.label(RichText::new("3. Send photos, files & text").size(12.0).color(TEXT_PRIMARY));
                                ui.add_space(8.0);
                                ui.code(&self.url);
                                if ui.button(RichText::new("COPY URL").monospace().size(11.0).color(CYAN)).clicked() {
                                    ctx.copy_text(self.url.clone());
                                    self.set_toast("COPIED DROP URL", false);
                                }
                            });
                        });

                        ui.add_space(10.0);
                        ui.separator();
                        ui.label(RichText::new("SEND / SHARE FILE TO APPLE DEVICE").monospace().size(11.0).strong().color(YELLOW));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.share_path_input)
                                    .hint_text("Drag file onto window or enter path...")
                                    .desired_width(250.0),
                            );
                            if ui
                                .button(RichText::new("SHARE").monospace().size(11.0).color(YELLOW))
                                .clicked()
                            {
                                let p = PathBuf::from(self.share_path_input.trim());
                                let res = self.state.lock().unwrap().add_shared_file(&p);
                                match res {
                                    Ok(()) => self.set_toast("ADDED TO WEB PORTAL", false),
                                    Err(e) => self.set_toast(format!("ERROR // {e}"), true),
                                }
                            }
                        });
                        if !shared.is_empty() {
                            ui.label(
                                RichText::new(format!("{} file(s) ready for iPhone download", shared.len()))
                                    .monospace()
                                    .size(10.5)
                                    .color(MINT),
                            );
                        }

                        ui.add_space(8.0);
                        ui.separator();
                        ui.label(RichText::new("RECENT DROPS").monospace().size(11.0).strong().color(MINT));
                        egui::ScrollArea::vertical().max_height(155.0).show(ui, |ui| {
                            if history.is_empty() {
                                ui.label(RichText::new("Drops saved to ~/Downloads/G15-Drop/").size(11.0).color(TEXT_MUTED));
                            }
                            for item in history.iter().take(12) {
                                ui.horizontal(|ui| {
                                    let tag = if item.outbound { "OUT" } else { "IN " };
                                    let col = if item.outbound { YELLOW } else { MINT };
                                    ui.label(RichText::new(tag).monospace().size(10.0).color(col));
                                    if ui.link(&item.name).clicked() {
                                        let _ = Command::new("xdg-open").arg(&item.path).spawn();
                                    }
                                    ui.label(
                                        RichText::new(format!("{} · {}", human_size(item.size), item.sender))
                                            .monospace()
                                            .size(10.0)
                                            .color(TEXT_MUTED),
                                    );
                                });
                            }
                        });
                    });
                });

                // Bottom status line
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("SYS // {status_line}")).monospace().size(10.5).color(TEXT_MUTED));
                    if let Some((msg, is_err, until)) = &self.toast {
                        if Instant::now() < *until {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(msg)
                                        .monospace()
                                        .strong()
                                        .size(11.0)
                                        .color(if *is_err { CYBER_RED } else { MINT }),
                                );
                            });
                        }
                    }
                });
            });

        // Native AirDrop-style Accept / Decline popup!
        if let Some(off) = offer {
            egui::Window::new("AIRDROP // INCOMING TRANSFER")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_min_width(360.0);
                    ui.label(
                        RichText::new(format!("{} ({})", off.sender_alias, off.sender_model))
                            .strong()
                            .size(16.0)
                            .color(CYAN),
                    );
                    ui.label(
                        RichText::new(format!(
                            "From {} · {} file(s) · {}",
                            off.sender_ip,
                            off.files.len(),
                            human_size(off.total_bytes)
                        ))
                        .monospace()
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                    );
                    ui.add_space(6.0);
                    for f in off.files.iter().take(6) {
                        ui.label(RichText::new(format!("• {} ({})", f.file_name, human_size(f.size))).size(12.0));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let accept = egui::Button::new(
                            RichText::new("ACCEPT").monospace().strong().color(BG_BASE),
                        )
                        .fill(MINT)
                        .min_size(egui::vec2(130.0, 32.0));
                        let decline = egui::Button::new(
                            RichText::new("DECLINE").monospace().strong().color(CYBER_RED),
                        )
                        .min_size(egui::vec2(130.0, 32.0));
                        if ui.add(accept).clicked() {
                            if let Ok(mut g) = self.state.lock() {
                                if let Some(tx) = g.decision_tx.take() {
                                    let _ = tx.send(true);
                                }
                            }
                        }
                        if ui.add(decline).clicked() {
                            if let Ok(mut g) = self.state.lock() {
                                if let Some(tx) = g.decision_tx.take() {
                                    let _ = tx.send(false);
                                }
                            }
                        }
                    });
                });
        }
    }
}

fn draw_radar(ui: &mut egui::Ui, peers: &[Peer], elapsed: f32) {
    let desired = egui::vec2(ui.available_width().max(260.0), 210.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let p = ui.painter_at(rect);

    p.rect_filled(rect, CornerRadius::same(8), Color32::from_rgb(9, 12, 22));
    let center = rect.center();
    let max_r = (rect.width().min(rect.height()) * 0.44).max(40.0);

    // Concentric AirDrop radar rings
    for f in [0.33_f32, 0.66, 1.0] {
        p.circle_stroke(
            center,
            max_r * f,
            Stroke::new(1.0_f32, alpha(CYAN, (90.0 * (1.2 - f * 0.5)) as u8)),
        );
    }

    // Animated expanding sweep ring
    let pulse = (elapsed * 0.55).fract();
    p.circle_stroke(
        center,
        max_r * pulse,
        Stroke::new(2.0_f32, alpha(CYAN, ((1.0 - pulse) * 180.0) as u8)),
    );

    // Center self node
    p.circle_filled(center, 18.0, alpha(MAGENTA, 55));
    p.circle_filled(center, 10.0, CYAN);
    p.text(center + egui::vec2(0.0, 22.0), Align2::CENTER_CENTER, "G15", FontId::monospace(10.0), TEXT_PRIMARY);

    // Peer blips around ring
    for (i, peer) in peers.iter().enumerate() {
        let ang = (i as f32 / peers.len().max(1) as f32) * TAU - 1.2;
        let pos = center + egui::Vec2::angled(ang) * (max_r * 0.72);
        p.circle_filled(pos, 11.0, alpha(MINT, 60));
        p.circle_filled(pos, 5.5, MINT);
        p.text(
            pos + egui::vec2(0.0, -14.0),
            Align2::CENTER_CENTER,
            &peer.info.alias,
            FontId::monospace(10.0),
            MINT,
        );
    }
    let _ = Shape::Noop;
}

fn draw_qr(ui: &mut egui::Ui, matrix: &QrMatrix, size_px: f32) {
    let quiet = 2usize;
    let total = matrix.size + quiet * 2;
    let cell = size_px / total as f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size_px, size_px), Sense::hover());
    let p = ui.painter_at(rect);

    p.rect_filled(rect, CornerRadius::same(6), Color32::WHITE);
    for y in 0..matrix.size {
        for x in 0..matrix.size {
            if matrix.get(x, y) {
                let cr = Rect::from_min_size(
                    Pos2::new(
                        rect.min.x + (x + quiet) as f32 * cell,
                        rect.min.y + (y + quiet) as f32 * cell,
                    ),
                    egui::vec2(cell + 0.3, cell + 0.3),
                );
                p.rect_filled(cr, CornerRadius::ZERO, Color32::from_rgb(10, 12, 20));
            }
        }
    }
}

fn cyber_card(border: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(BG_PANEL)
        .stroke(Stroke::new(1.0_f32, alpha(border, 105)))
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
    v.window_stroke = Stroke::new(1.0_f32, alpha(CYAN, 140));
    v.window_corner_radius = CornerRadius::same(6);
    v.widgets.inactive.bg_fill = BG_ELEVATED;
    v.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    v.widgets.inactive.corner_radius = CornerRadius::same(4);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, CYAN);
    v.override_text_color = Some(TEXT_PRIMARY);
    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    ctx.set_style(style);
}

fn main() -> eframe::Result<()> {
    let args = Args::parse();
    let cfg = DropConfig::load();

    if let Some(cmd) = args.cmd {
        match cmd {
            Cmd::Url => {
                println!("http://{}:{}/", detect_lan_ip(), cfg.port);
            }
            Cmd::Daemon => {
                let port = cfg.port;
                let mut dcfg = cfg;
                dcfg.auto_accept = true;
                let state = Arc::new(Mutex::new(ServerState::new(dcfg)));
                if let Err(err) = start_services(state, port) {
                    eprintln!("error: {err}");
                    std::process::exit(1);
                }
                println!("G15 // DROP daemon listening on http://{}:{port}/", detect_lan_ip());
                loop {
                    thread::sleep(Duration::from_secs(3600));
                }
            }
        }
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_app_id("g15-drop")
            .with_inner_size([1020.0, 680.0])
            .with_min_inner_size([800.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(DropApp::new(cc)))),
    )
}
