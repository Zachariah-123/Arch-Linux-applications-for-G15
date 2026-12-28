mod owly;

use clap::{Parser, Subcommand};
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke, Style,
    Visuals,
};
use owly::{
    check_owlyd_active, find_owly_bin, human_size, notify, AirDropPeer, DropConfig,
    IncomingRequest, OwlyEvent, OwlySession, SendProgress, TransferRecord,
};
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const APP_NAME: &str = "arch-drop";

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
#[command(name = "arch-drop", about = "Native Apple AirDrop (AWDL) desktop frontend powered by owly")]
struct Args {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Check owly / owlyd native AWDL AirDrop backend status.
    Status,
    /// Open arch-drop with files pre-queued to AirDrop to your iPhone/Mac.
    Send { files: Vec<PathBuf> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RadioState {
    Off,
    Starting,
    Active,
}

struct FilePickerState {
    open: bool,
    dir: PathBuf,
    filter: String,
}

struct ArchDropApp {
    config: DropConfig,
    owly_bin: Option<PathBuf>,
    owlyd_active: bool,
    session: Option<OwlySession>,
    rx: Receiver<OwlyEvent>,

    radio_state: RadioState,
    receiver_ready: bool,
    browsing: bool,
    sending: bool,
    send_progress: Option<SendProgress>,
    peers: Vec<AirDropPeer>,
    pending_requests: Vec<IncomingRequest>,
    queued_files: Vec<PathBuf>,
    file_input: String,
    url_input: String,
    picker: FilePickerState,
    history: Vec<TransferRecord>,
    logs: VecDeque<String>,
    toast: Option<(String, bool, Instant)>,
    started_at: Instant,
    show_logs: bool,
}

impl ArchDropApp {
    fn new(cc: &eframe::CreationContext<'_>, queued_files: Vec<PathBuf>) -> Self {
        apply_theme(&cc.egui_ctx);
        let config = DropConfig::load();
        let owly_bin = find_owly_bin();
        let owlyd_active = check_owlyd_active();
        let (tx, rx) = mpsc::channel();
        let session = owly_bin.clone().map(|bin| OwlySession::new(bin, tx));
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));

        Self {
            config,
            owly_bin,
            owlyd_active,
            session,
            rx,
            radio_state: RadioState::Off,
            receiver_ready: false,
            browsing: false,
            sending: false,
            send_progress: None,
            peers: Vec::new(),
            pending_requests: Vec::new(),
            queued_files,
            file_input: String::new(),
            url_input: String::new(),
            picker: FilePickerState {
                open: false,
                dir: home.join("Downloads"),
                filter: String::new(),
            },
            history: Vec::new(),
            logs: VecDeque::with_capacity(80),
            toast: None,
            started_at: Instant::now(),
            show_logs: false,
        }
    }

    fn toast(&mut self, msg: impl Into<String>, is_err: bool) {
        self.toast = Some((msg.into(), is_err, Instant::now() + Duration::from_secs(4)));
    }

    fn push_log(&mut self, line: String) {
        self.logs.push_back(line);
        while self.logs.len() > 80 {
            self.logs.pop_front();
        }
    }

    fn toggle_radio(&mut self) {
        let Some(sess) = self.session.as_mut() else {
            self.toast("Install owly first (`yay -S owly`)", true);
            return;
        };
        if sess.is_radio_running() {
            sess.stop_all();
            self.radio_state = RadioState::Off;
            self.receiver_ready = false;
            self.browsing = false;
            self.sending = false;
            self.send_progress = None;
            self.pending_requests.clear();
            self.peers.clear();
            self.toast("AirDrop radio OFF — regular Wi-Fi restored", false);
        } else {
            match sess.start_radio() {
                Ok(()) => {
                    self.radio_state = RadioState::Starting;
                    self.toast("Starting AWDL radio (Wi-Fi pauses during session)...", false);
                }
                Err(e) => {
                    self.toast(e, true);
                }
            }
        }
    }

    fn start_scan(&mut self) {
        if let Some(sess) = &self.session {
            self.browsing = true;
            sess.browse(self.config.browse_seconds);
        }
    }

    fn queue_file(&mut self, path: PathBuf) {
        if path.is_file() && !self.queued_files.contains(&path) {
            self.queued_files.push(path);
        }
    }

    fn trigger_send_files(&mut self, peer_id: Option<String>, peer_name: String) {
        if self.queued_files.is_empty() {
            self.toast("Add or drag a file first!", true);
            return;
        }
        if let Some(sess) = &self.session {
            self.sending = true;
            sess.send_payload(peer_id, peer_name, self.queued_files.clone(), None);
        }
    }

    fn trigger_send_url(&mut self, peer_id: Option<String>, peer_name: String) {
        let u = self.url_input.trim().to_string();
        if u.is_empty() {
            self.toast("Enter a URL first!", true);
            return;
        }
        if let Some(sess) = &self.session {
            self.sending = true;
            sess.send_payload(peer_id, peer_name, Vec::new(), Some(u));
            self.url_input.clear();
        }
    }

    fn ingest_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                OwlyEvent::RadioReady => {
                    self.radio_state = RadioState::Active;
                    self.toast("AirDrop radio LIVE — ready to send & receive!", false);
                    let save_dir = self.config.save_dir.clone();
                    let auto_accept = self.config.auto_accept;
                    let mut recv_err = None;
                    if let Some(sess) = &mut self.session {
                        if let Err(e) = sess.start_receiver(&save_dir, auto_accept) {
                            recv_err = Some(e);
                        }
                        self.browsing = true;
                        sess.browse(self.config.browse_seconds);
                    }
                    if let Some(e) = recv_err {
                        self.push_log(e.clone());
                        self.toast(e, true);
                    }
                }
                OwlyEvent::RadioStopped(reason) => {
                    self.radio_state = RadioState::Off;
                    self.receiver_ready = false;
                    self.browsing = false;
                    self.sending = false;
                    self.send_progress = None;
                    self.pending_requests.clear();
                    self.push_log(reason);
                }
                OwlyEvent::ReceiverReady => {
                    self.receiver_ready = true;
                    self.push_log("receiver: ready (visible in iPhone AirDrop!)".into());
                }
                OwlyEvent::ReceiverStopped(r) => {
                    self.receiver_ready = false;
                    self.push_log(r);
                }
                OwlyEvent::Request(req) => {
                    notify(
                        self.config.notify_desktop,
                        "Incoming AirDrop",
                        &format!("{} wants to send {}", req.sender, req.items.join(", ")),
                    );
                    if !self.config.auto_accept {
                        self.pending_requests.push(req);
                    } else {
                        self.toast(format!("Auto-accepting from {}", req.sender), false);
                    }
                }
                OwlyEvent::Withdrawn(id) => {
                    self.pending_requests.retain(|r| r.id != id);
                }
                OwlyEvent::Received { paths } => {
                    for p in paths {
                        let label = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("file")
                            .to_string();
                        notify(self.config.notify_desktop, "AirDrop Received", &label);
                        self.history.insert(
                            0,
                            TransferRecord {
                                label,
                                detail: "Received via AirDrop".into(),
                                path: Some(p),
                                outbound: false,
                                failed: false,
                            },
                        );
                    }
                    self.toast("AirDrop transfer complete!", false);
                }
                OwlyEvent::Urls { urls } => {
                    for u in urls {
                        self.history.insert(
                            0,
                            TransferRecord {
                                label: u,
                                detail: "AirDropped link".into(),
                                path: None,
                                outbound: false,
                                failed: false,
                            },
                        );
                    }
                }
                OwlyEvent::TransferFailed { reason } => {
                    self.history.insert(
                        0,
                        TransferRecord {
                            label: "Transfer failed".into(),
                            detail: reason.clone(),
                            path: None,
                            outbound: false,
                            failed: true,
                        },
                    );
                    self.toast(format!("Transfer failed: {reason}"), true);
                }
                OwlyEvent::PeerFound(peer) => {
                    if let Some(existing) = self.peers.iter_mut().find(|p| p.id == peer.id) {
                        *existing = peer;
                    } else {
                        self.peers.push(peer);
                    }
                }
                OwlyEvent::BrowseFinished => {
                    self.browsing = false;
                }
                OwlyEvent::SendProgress(prog) => {
                    self.send_progress = Some(prog);
                }
                OwlyEvent::SendResult {
                    ok,
                    message,
                    peer_name,
                    file_label,
                } => {
                    self.sending = false;
                    self.send_progress = None;
                    if ok {
                        notify(self.config.notify_desktop, "AirDrop Sent", &message);
                    }
                    self.history.insert(
                        0,
                        TransferRecord {
                            label: file_label,
                            detail: if ok {
                                format!("Delivered to {peer_name}")
                            } else {
                                message.clone()
                            },
                            path: None,
                            outbound: true,
                            failed: !ok,
                        },
                    );
                    self.toast(message, !ok);
                }
                OwlyEvent::Log(line) => {
                    self.push_log(line);
                }
            }
        }
    }

    fn draw_file_picker(&mut self, ctx: &egui::Context) {
        if !self.picker.open {
            return;
        }
        let mut open = self.picker.open;
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));

        egui::Window::new("PICK FILES TO AIRDROP")
            .open(&mut open)
            .collapsible(false)
            .default_size([560.0, 420.0])
            .show(ctx, |ui| {
                // Quick jump bar
                ui.horizontal_wrapped(|ui| {
                    let shortcuts = [
                        ("Home", home.clone()),
                        ("Downloads", home.join("Downloads")),
                        ("Pictures", home.join("Pictures")),
                        ("Desktop", home.join("Desktop")),
                        ("Snips", home.join("Pictures").join("Screen Circumciser")),
                    ];
                    for (lbl, path) in shortcuts {
                        if path.exists() && ui.button(RichText::new(lbl).monospace().size(11.0)).clicked() {
                            self.picker.dir = path;
                        }
                    }
                    if let Some(parent) = self.picker.dir.parent().map(|p| p.to_path_buf()) {
                        if ui.button(RichText::new("↑ Up").monospace().size(11.0).color(YELLOW)).clicked() {
                            self.picker.dir = parent;
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(self.picker.dir.display().to_string())
                            .monospace()
                            .size(10.5)
                            .color(CYAN),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.picker.filter)
                                .hint_text("Filter...")
                                .desired_width(140.0),
                        );
                    });
                });

                ui.separator();

                let mut entries: Vec<(String, PathBuf, bool, u64)> = Vec::new();
                if let Ok(rd) = std::fs::read_dir(&self.picker.dir) {
                    let flt = self.picker.filter.to_lowercase();
                    for e in rd.flatten() {
                        let p = e.path();
                        let name = p
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_string();
                        if name.starts_with('.') {
                            continue;
                        }
                        if !flt.is_empty() && !name.to_lowercase().contains(&flt) {
                            continue;
                        }
                        let meta = e.metadata().ok();
                        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                        let sz = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                        entries.push((name, p, is_dir, sz));
                    }
                }
                entries.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));

                let mut next_dir: Option<PathBuf> = None;
                let mut add_file: Option<PathBuf> = None;

                egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                    for (name, path, is_dir, sz) in entries {
                        let already = self.queued_files.contains(&path);
                        ui.horizontal(|ui| {
                            if is_dir {
                                if ui
                                    .button(RichText::new(format!("[DIR] {name}")).monospace().size(11.5).color(YELLOW))
                                    .clicked()
                                {
                                    next_dir = Some(path);
                                }
                            } else {
                                let label = if already {
                                    format!("✓ {name}")
                                } else {
                                    format!("  {name}")
                                };
                                let col = if already { MINT } else { TEXT_PRIMARY };
                                if ui
                                    .selectable_label(already, RichText::new(label).size(12.0).color(col))
                                    .clicked()
                                {
                                    add_file = Some(path);
                                }
                                ui.label(
                                    RichText::new(human_size(sz))
                                        .monospace()
                                        .size(10.5)
                                        .color(TEXT_MUTED),
                                );
                            }
                        });
                    }
                });

                if let Some(d) = next_dir {
                    self.picker.dir = d;
                }
                if let Some(f) = add_file {
                    if let Some(pos) = self.queued_files.iter().position(|x| x == &f) {
                        self.queued_files.remove(pos);
                    } else {
                        self.queued_files.push(f);
                    }
                }
            });
        self.picker.open = open;
    }
}

impl eframe::App for ArchDropApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ingest_events();

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            for p in dropped {
                self.queue_file(p);
            }
            self.toast("Queued file(s) — click AIRDROP to send!", false);
        }

        if self.radio_state != RadioState::Off
            || self.browsing
            || self.sending
            || !self.pending_requests.is_empty()
        {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        let elapsed = self.started_at.elapsed().as_secs_f32();

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_BASE).inner_margin(Margin::same(16)))
            .show(ctx, |ui| {
                // Header Deck
                cyber_card(CYAN).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("ARCH").monospace().size(21.0).strong().color(YELLOW));
                                ui.label(RichText::new("//").monospace().size(21.0).strong().color(MAGENTA));
                                ui.label(RichText::new("DROP").monospace().size(21.0).strong().color(CYAN));
                            });
                            ui.label(
                                RichText::new("NATIVE APPLE AIRDROP (AWDL)  ·  SEND & RECEIVE  ·  NO 3RD-PARTY APPS")
                                    .monospace()
                                    .size(10.0)
                                    .color(TEXT_MUTED),
                            );
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (btn_text, btn_col, fg) = match self.radio_state {
                                RadioState::Off => ("RADIO // ON", CYAN, BG_BASE),
                                RadioState::Starting => ("STARTING...", YELLOW, BG_BASE),
                                RadioState::Active => ("RADIO // OFF", CYBER_RED, TEXT_PRIMARY),
                            };
                            let radio_btn = egui::Button::new(
                                RichText::new(btn_text).monospace().strong().size(12.0).color(fg),
                            )
                            .fill(btn_col)
                            .corner_radius(CornerRadius::same(4))
                            .min_size(egui::vec2(126.0, 32.0));
                            if ui.add_enabled(self.owly_bin.is_some(), radio_btn).clicked() {
                                self.toggle_radio();
                            }

                            if ui.button(RichText::new("LOGS").monospace().size(11.0).color(YELLOW)).clicked() {
                                self.show_logs = !self.show_logs;
                            }

                            if ui.button(RichText::new("FOLDER").monospace().size(11.0).color(CYAN)).clicked() {
                                let _ = std::fs::create_dir_all(&self.config.save_dir);
                                let _ = Command::new("xdg-open").arg(&self.config.save_dir).spawn();
                            }
                        });
                    });
                });

                if self.owly_bin.is_none() {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(alpha(YELLOW, 20))
                        .stroke(Stroke::new(1.0_f32, YELLOW))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("INSTALL OWLY //").monospace().strong().color(YELLOW));
                                ui.code("yay -S owly && sudo systemctl enable --now owlyd");
                            });
                        });
                } else if !self.owlyd_active {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(alpha(CYAN, 18))
                        .stroke(Stroke::new(1.0_f32, alpha(CYAN, 130)))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(12, 7))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("START OWLYD //").monospace().color(CYAN));
                                ui.code("sudo systemctl enable --now owlyd");
                            });
                        });
                }

                ui.add_space(8.0);

                ui.columns(2, |cols| {
                    // Left: AirDrop Radar + Nearby Apple Devices + Live Send Progress
                    cyber_card(CYAN).show(&mut cols[0], |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("AIRDROP RADAR // NEARBY APPLE DEVICES")
                                    .monospace()
                                    .size(11.0)
                                    .strong()
                                    .color(CYAN),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let can_scan = self.radio_state == RadioState::Active && !self.browsing;
                                if ui
                                    .add_enabled(
                                        can_scan,
                                        egui::Button::new(
                                            RichText::new(if self.browsing { "SCANNING..." } else { "SCAN" })
                                                .monospace()
                                                .size(10.5)
                                                .color(CYAN),
                                        ),
                                    )
                                    .clicked()
                                {
                                    self.start_scan();
                                }
                            });
                        });
                        ui.add_space(4.0);
                        draw_radar(ui, &self.peers, self.radio_state, self.receiver_ready, elapsed);
                        ui.add_space(6.0);

                        // Live outbound transfer progress bar!
                        if let Some(prog) = &self.send_progress {
                            let frac = if prog.total > 0 {
                                (prog.sent as f32 / prog.total as f32).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            let detail = if prog.total > 0 {
                                format!(
                                    "{} — {} / {} ({:.0}%)",
                                    prog.stage,
                                    human_size(prog.sent),
                                    human_size(prog.total),
                                    frac * 100.0
                                )
                            } else {
                                prog.stage.clone()
                            };
                            ui.label(RichText::new(format!("TX // {}", prog.label)).monospace().size(11.0).color(MINT));
                            ui.add(
                                egui::ProgressBar::new(if prog.total > 0 { frac } else { 0.5 })
                                    .animate(prog.total == 0)
                                    .fill(MINT)
                                    .desired_height(8.0),
                            );
                            ui.label(RichText::new(detail).monospace().size(10.0).color(TEXT_SECONDARY));
                            ui.add_space(6.0);
                        }

                        if self.peers.is_empty() {
                            ui.label(
                                RichText::new(match self.radio_state {
                                    RadioState::Off => "Turn RADIO // ON to discover nearby iPhones & Macs.",
                                    RadioState::Starting => "Acquiring Intel iwlwifi exclusive AWDL lease on channel 6...",
                                    RadioState::Active => "Set iPhone AirDrop to 'Everyone for 10 Minutes', then click SCAN or AIRDROP FIRST NEARBY.",
                                })
                                .size(11.5)
                                .color(TEXT_MUTED),
                            );
                        } else {
                            let peer_snapshot = self.peers.clone();
                            for p in peer_snapshot {
                                egui::Frame::new()
                                    .fill(BG_ELEVATED)
                                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new(&p.name).strong().color(TEXT_PRIMARY));
                                                ui.label(
                                                    RichText::new(format!("{} · {}", p.id, p.address))
                                                        .monospace()
                                                        .size(10.0)
                                                        .color(TEXT_MUTED),
                                                );
                                            });
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                let can_send = !self.queued_files.is_empty()
                                                    && !self.sending
                                                    && self.radio_state == RadioState::Active;
                                                if ui
                                                    .add_enabled(
                                                        can_send,
                                                        egui::Button::new(
                                                            RichText::new(if self.sending { "SENDING..." } else { "AIRDROP" })
                                                                .monospace()
                                                                .strong()
                                                                .size(11.0)
                                                                .color(BG_BASE),
                                                        )
                                                        .fill(MINT),
                                                    )
                                                    .clicked()
                                                {
                                                    self.trigger_send_files(Some(p.id.clone()), p.name.clone());
                                                }
                                            });
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        }

                        // Quick one-click send to first discovered Apple device (auto BLE wake!)
                        let can_quick = !self.queued_files.is_empty()
                            && !self.sending
                            && self.radio_state == RadioState::Active;
                        ui.add_space(4.0);
                        if ui
                            .add_enabled(
                                can_quick,
                                egui::Button::new(
                                    RichText::new("AIRDROP TO FIRST NEARBY IPHONE")
                                        .monospace()
                                        .strong()
                                        .size(11.0)
                                        .color(if can_quick { BG_BASE } else { TEXT_MUTED }),
                                )
                                .fill(if can_quick { CYAN } else { BG_ELEVATED })
                                .min_size(egui::vec2(ui.available_width(), 30.0)),
                            )
                            .clicked()
                        {
                            self.trigger_send_files(None, "First nearby device".into());
                        }
                    });

                    // Right: Send Queue + File Picker + URL Send + Settings + History
                    cyber_card(MAGENTA).show(&mut cols[1], |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("SEND QUEUE // PC → IPHONE")
                                    .monospace()
                                    .size(11.0)
                                    .strong()
                                    .color(MAGENTA),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("PICK FILES")
                                                .monospace()
                                                .strong()
                                                .size(10.5)
                                                .color(BG_BASE),
                                        )
                                        .fill(YELLOW),
                                    )
                                    .clicked()
                                {
                                    self.picker.open = true;
                                }
                                if !self.queued_files.is_empty()
                                    && ui.small_button("CLEAR").clicked()
                                {
                                    self.queued_files.clear();
                                }
                            });
                        });

                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.file_input)
                                    .hint_text("Or paste file path...")
                                    .desired_width(250.0),
                            );
                            if ui.button(RichText::new("ADD").monospace().size(11.0).color(CYAN)).clicked() {
                                let p = PathBuf::from(self.file_input.trim());
                                if p.is_file() {
                                    self.queue_file(p);
                                    self.file_input.clear();
                                } else {
                                    self.toast("File does not exist", true);
                                }
                            }
                        });

                        if self.queued_files.is_empty() {
                            ui.label(
                                RichText::new("Click PICK FILES or drag files onto this window.")
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                        } else {
                            let mut rm = None;
                            egui::ScrollArea::vertical().max_height(88.0).show(ui, |ui| {
                                for (i, f) in self.queued_files.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("file");
                                        let sz = std::fs::metadata(f).map(|m| human_size(m.len())).unwrap_or_default();
                                        ui.label(RichText::new(format!("• {name}")).size(12.0).color(TEXT_PRIMARY));
                                        ui.label(RichText::new(sz).monospace().size(10.0).color(TEXT_MUTED));
                                        if ui.small_button("✕").clicked() {
                                            rm = Some(i);
                                        }
                                    });
                                }
                            });
                            if let Some(i) = rm {
                                self.queued_files.remove(i);
                            }
                        }

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.url_input)
                                    .hint_text("https://... (AirDrop URL to iPhone)")
                                    .desired_width(250.0),
                            );
                            let can_url = !self.url_input.trim().is_empty()
                                && !self.sending
                                && self.radio_state == RadioState::Active;
                            if ui
                                .add_enabled(
                                    can_url,
                                    egui::Button::new(RichText::new("SEND URL").monospace().size(10.5).color(CYAN)),
                                )
                                .clicked()
                            {
                                let target = self.peers.first().map(|p| (p.id.clone(), p.name.clone()));
                                match target {
                                    Some((id, name)) => self.trigger_send_url(Some(id), name),
                                    None => self.trigger_send_url(None, "First nearby device".into()),
                                }
                            }
                        });

                        ui.add_space(8.0);
                        ui.separator();
                        ui.label(RichText::new("SETTINGS").monospace().size(11.0).strong().color(YELLOW));
                        if ui
                            .checkbox(&mut self.config.auto_accept, "Auto-accept incoming AirDrops")
                            .changed()
                        {
                            self.config.save();
                        }
                        if ui
                            .checkbox(&mut self.config.notify_desktop, "Desktop notifications")
                            .changed()
                        {
                            self.config.save();
                        }

                        ui.add_space(6.0);
                        ui.separator();
                        ui.label(RichText::new("RECENT TRANSFERS").monospace().size(11.0).strong().color(MINT));
                        egui::ScrollArea::vertical().max_height(155.0).show(ui, |ui| {
                            if self.history.is_empty() {
                                ui.label(RichText::new("No transfers yet.").size(11.0).color(TEXT_MUTED));
                            }
                            for rec in self.history.iter().take(15) {
                                ui.horizontal(|ui| {
                                    let (tag, col) = if rec.failed {
                                        ("ERR", CYBER_RED)
                                    } else if rec.outbound {
                                        ("OUT", YELLOW)
                                    } else {
                                        ("IN ", MINT)
                                    };
                                    ui.label(RichText::new(tag).monospace().size(10.0).color(col));
                                    if let Some(p) = &rec.path {
                                        if ui.link(&rec.label).clicked() {
                                            let _ = Command::new("xdg-open").arg(p).spawn();
                                        }
                                    } else {
                                        ui.label(&rec.label);
                                    }
                                    ui.label(
                                        RichText::new(&rec.detail)
                                            .monospace()
                                            .size(10.0)
                                            .color(TEXT_MUTED),
                                    );
                                });
                            }
                        });
                    });
                });

                // Status / Toast row
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let st = match (self.radio_state, self.receiver_ready) {
                        (RadioState::Off, _) => "IDLE // Wi-Fi normal",
                        (RadioState::Starting, _) => "AWDL // Switching Intel radio to Exclusive Mode...",
                        (RadioState::Active, false) => "AWDL // Radio up, starting AirDrop receiver...",
                        (RadioState::Active, true) => "AWDL // READY TO SEND & RECEIVE WITH IPHONE",
                    };
                    ui.label(
                        RichText::new(st)
                            .monospace()
                            .size(10.5)
                            .color(if self.receiver_ready { MINT } else { TEXT_MUTED }),
                    );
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

                // Incoming AirDrop approval popup
                if let Some(req) = self.pending_requests.first().cloned() {
                    let elapsed_req = req.received_at.elapsed().as_secs_f32();
                    let rem = (req.timeout_secs as f32 - elapsed_req).max(0.0);
                    let frac = (rem / req.timeout_secs.max(1) as f32).clamp(0.0, 1.0);
                    let mut decision: Option<bool> = None;

                    egui::Window::new("AIRDROP // INCOMING REQUEST")
                        .collapsible(false)
                        .resizable(false)
                        .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                        .show(ctx, |ui| {
                            ui.set_min_width(360.0);
                            ui.label(RichText::new(&req.sender).strong().size(17.0).color(CYAN));
                            ui.label(RichText::new("wants to AirDrop:").size(12.0).color(TEXT_SECONDARY));
                            ui.add_space(4.0);
                            for item in req.items.iter().take(6) {
                                ui.label(RichText::new(format!("• {item}")).size(12.5).color(TEXT_PRIMARY));
                            }
                            ui.add_space(8.0);
                            ui.add(egui::ProgressBar::new(frac).fill(CYAN).desired_height(6.0));
                            ui.label(RichText::new(format!("{rem:.0}s remaining")).monospace().size(10.0).color(TEXT_MUTED));
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("ACCEPT").monospace().strong().color(BG_BASE))
                                            .fill(MINT)
                                            .min_size(egui::vec2(130.0, 32.0)),
                                    )
                                    .clicked()
                                {
                                    decision = Some(true);
                                }
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("DECLINE").monospace().strong().color(CYBER_RED))
                                            .min_size(egui::vec2(130.0, 32.0)),
                                    )
                                    .clicked()
                                {
                                    decision = Some(false);
                                }
                            });
                        });

                    if let Some(accept) = decision {
                        if let Some(sess) = &mut self.session {
                            sess.respond_request(req.id, accept);
                        }
                        self.pending_requests.retain(|r| r.id != req.id);
                    }
                }

                // Built-in Cyberpunk file picker
                self.draw_file_picker(ctx);

                // Logs Drawer
                if self.show_logs {
                    let mut open = self.show_logs;
                    egui::Window::new("OWLY // LIVE LOGS")
                        .open(&mut open)
                        .default_size([560.0, 260.0])
                        .show(ctx, |ui| {
                            egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                                for l in &self.logs {
                                    ui.label(RichText::new(l).monospace().size(10.5).color(TEXT_SECONDARY));
                                }
                            });
                        });
                    self.show_logs = open;
                }
            });
    }
}

fn draw_radar(
    ui: &mut egui::Ui,
    peers: &[AirDropPeer],
    radio_state: RadioState,
    receiver_ready: bool,
    elapsed: f32,
) {
    let desired = egui::vec2(ui.available_width().max(260.0), 210.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let p = ui.painter_at(rect);

    p.rect_filled(rect, CornerRadius::same(8), Color32::from_rgb(9, 12, 22));
    let center = rect.center();
    let max_r = (rect.width().min(rect.height()) * 0.43).max(40.0);

    let ring_col = if receiver_ready {
        CYAN
    } else if radio_state == RadioState::Starting {
        YELLOW
    } else {
        TEXT_MUTED
    };

    for f in [0.33_f32, 0.66, 1.0] {
        p.circle_stroke(
            center,
            max_r * f,
            Stroke::new(1.0_f32, alpha(ring_col, (95.0 * (1.2 - f * 0.5)) as u8)),
        );
    }

    if radio_state != RadioState::Off {
        let pulse = (elapsed * 0.58).fract();
        p.circle_stroke(
            center,
            max_r * pulse,
            Stroke::new(2.2_f32, alpha(ring_col, ((1.0 - pulse) * 195.0) as u8)),
        );
    }

    p.circle_filled(center, 18.0, alpha(if receiver_ready { MINT } else { MAGENTA }, 55));
    p.circle_filled(center, 10.0, ring_col);
    p.text(
        center + egui::vec2(0.0, 22.0),
        Align2::CENTER_CENTER,
        "ARCH",
        FontId::monospace(10.0),
        TEXT_PRIMARY,
    );

    for (i, peer) in peers.iter().enumerate() {
        let ang = (i as f32 / peers.len().max(1) as f32) * TAU - 1.2;
        let pos = center + egui::Vec2::angled(ang) * (max_r * 0.72);
        p.circle_filled(pos, 12.0, alpha(MINT, 60));
        p.circle_filled(pos, 5.5, MINT);
        p.text(
            pos + egui::vec2(0.0, -14.0),
            Align2::CENTER_CENTER,
            &peer.name,
            FontId::monospace(10.0),
            MINT,
        );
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
    let mut queued = Vec::new();
    if let Some(cmd) = args.cmd {
        match cmd {
            Cmd::Status => {
                println!(
                    "owly binary: {}",
                    find_owly_bin()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "NOT INSTALLED (run: yay -S owly)".into())
                );
                println!(
                    "owlyd service: {}",
                    if check_owlyd_active() { "active" } else { "inactive" }
                );
                return Ok(());
            }
            Cmd::Send { files } => {
                queued = files;
            }
        }
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_app_id("arch-drop")
            .with_inner_size([1060.0, 710.0])
            .with_min_inner_size([820.0, 580.0]),
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| Ok(Box::new(ArchDropApp::new(cc, queued)))),
    )
}
