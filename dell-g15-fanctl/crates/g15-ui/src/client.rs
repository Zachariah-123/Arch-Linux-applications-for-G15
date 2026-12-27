use g15_core::{
    ControlMode, DaemonConfig, DaemonStatus, FanStatus, HardwareController, MockHardware, Request,
    Response, SysfsHardware, VERSION,
};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum BackendUpdate {
    Connected(Box<DaemonStatus>),
    ReadOnlyLocal(Box<DaemonStatus>, String),
    Toast { message: String, is_error: bool },
}

pub struct BackendClient {
    cmd_tx: Sender<Request>,
    upd_rx: Receiver<BackendUpdate>,
}

impl BackendClient {
    pub fn spawn(socket_path: PathBuf, mock: bool, ctx: egui::Context) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<Request>();
        let (upd_tx, upd_rx) = mpsc::channel::<BackendUpdate>();

        thread::spawn(move || {
            if mock {
                run_mock_loop(cmd_rx, upd_tx, ctx);
            } else {
                run_daemon_loop(socket_path, cmd_rx, upd_tx, ctx);
            }
        });

        Self { cmd_tx, upd_rx }
    }

    pub fn send(&self, req: Request) {
        let _ = self.cmd_tx.send(req);
    }

    pub fn try_recv(&self) -> Option<BackendUpdate> {
        self.upd_rx.try_recv().ok()
    }
}

fn send_unix(socket: &PathBuf, req: &Request) -> Result<Response, String> {
    let mut stream = UnixStream::connect(socket).map_err(|e| format!("{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1200)));

    let mut payload = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    payload.push(b'\n');
    stream.write_all(&payload).map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    serde_json::from_str::<Response>(&line).map_err(|e| e.to_string())
}

fn run_daemon_loop(
    socket_path: PathBuf,
    cmd_rx: Receiver<Request>,
    upd_tx: Sender<BackendUpdate>,
    ctx: egui::Context,
) {
    let mut local_hw = SysfsHardware::discover();
    let local_cfg = DaemonConfig::default();
    let mut next_poll = Instant::now();

    loop {
        // Process any queued user commands immediately
        while let Ok(req) = cmd_rx.try_recv() {
            match send_unix(&socket_path, &req) {
                Ok(Response::Status(st)) => {
                    let _ = upd_tx.send(BackendUpdate::Connected(st));
                    if !matches!(req, Request::GetStatus) {
                        let _ = upd_tx.send(BackendUpdate::Toast {
                            message: "Applied to g15-fand".into(),
                            is_error: false,
                        });
                    }
                    ctx.request_repaint();
                }
                Ok(Response::Ok(msg)) => {
                    let _ = upd_tx.send(BackendUpdate::Toast {
                        message: msg,
                        is_error: false,
                    });
                    ctx.request_repaint();
                }
                Ok(Response::Error(err)) => {
                    let _ = upd_tx.send(BackendUpdate::Toast {
                        message: err,
                        is_error: true,
                    });
                    ctx.request_repaint();
                }
                Err(err) => {
                    if !matches!(req, Request::GetStatus) {
                        let _ = upd_tx.send(BackendUpdate::Toast {
                            message: format!("Daemon unavailable ({err})"),
                            is_error: true,
                        });
                        ctx.request_repaint();
                    }
                }
            }
        }

        if Instant::now() >= next_poll {
            match send_unix(&socket_path, &Request::GetStatus) {
                Ok(Response::Status(st)) => {
                    let _ = upd_tx.send(BackendUpdate::Connected(st));
                }
                Ok(Response::Error(err)) => {
                    let _ = upd_tx.send(BackendUpdate::Toast {
                        message: err,
                        is_error: true,
                    });
                }
                Ok(Response::Ok(_)) => {}
                Err(err) => {
                    if let Ok(snap) = local_hw.read_snapshot(true) {
                        let fans = snap
                            .fans
                            .into_iter()
                            .enumerate()
                            .map(|(i, f)| FanStatus {
                                index: f.index,
                                label: f.label,
                                rpm: f.rpm,
                                min_rpm: f.min_rpm,
                                max_rpm: f.max_rpm,
                                target_pct: (f.raw_boost as f32 / 255.0) * 100.0,
                                raw_boost: f.raw_boost,
                                applied_boost: f.raw_boost,
                                temp_c: if i == 0 {
                                    snap.cpu_temp_c
                                } else {
                                    snap.gpu_temp_c
                                },
                            })
                            .collect();
                        let st = DaemonStatus {
                            version: VERSION.into(),
                            backend_name: local_hw.backend_name().into(),
                            uptime_secs: 0,
                            mode: ControlMode::Auto,
                            safety_active: false,
                            safety_reason: None,
                            active_profile: snap.active_profile,
                            available_profiles: snap.available_profiles,
                            secondary_profile: snap.secondary_profile,
                            secondary_choices: snap.secondary_choices,
                            active_preset: None,
                            link_fans: false,
                            manual_cpu_pct: 0,
                            manual_gpu_pct: 0,
                            boost_max: 255,
                            fans,
                            cpu_temp_c: snap.cpu_temp_c,
                            gpu_temp_c: snap.gpu_temp_c,
                            sensors: snap.sensors,
                            nvidia: snap.nvidia,
                            config: local_cfg.clone(),
                            diagnostics: local_hw.diagnostics(),
                            last_error: None,
                            mock_mode: false,
                        };
                        let _ = upd_tx.send(BackendUpdate::ReadOnlyLocal(Box::new(st), err));
                    }
                }
            }
            ctx.request_repaint();
            next_poll = Instant::now() + Duration::from_millis(850);
        }

        thread::sleep(Duration::from_millis(50));
    }
}

fn run_mock_loop(
    cmd_rx: Receiver<Request>,
    upd_tx: Sender<BackendUpdate>,
    ctx: egui::Context,
) {
    let mut hw = MockHardware::default();
    let mut cfg = DaemonConfig::default();
    let started = Instant::now();
    let mut next_poll = Instant::now();

    loop {
        while let Ok(req) = cmd_rx.try_recv() {
            let is_get = matches!(req, Request::GetStatus);
            match req {
                Request::GetStatus => {}
                Request::SetMode(m) => cfg.mode = m,
                Request::SetProfile(p) => {
                    let _ = hw.set_platform_profile(&p);
                    cfg.active_profile = p;
                }
                Request::SetManualBoost { cpu_pct, gpu_pct } => {
                    cfg.mode = ControlMode::Manual;
                    cfg.manual_cpu_pct = cpu_pct.min(100);
                    cfg.manual_gpu_pct = if cfg.link_fans {
                        cpu_pct.min(100)
                    } else {
                        gpu_pct.min(100)
                    };
                    cfg.active_preset = None;
                }
                Request::SetLinked(l) => {
                    cfg.link_fans = l;
                    if l {
                        cfg.manual_gpu_pct = cfg.manual_cpu_pct;
                    }
                }
                Request::SetCurves { mut cpu, mut gpu } => {
                    cpu.normalize();
                    gpu.normalize();
                    cfg.cpu_curve = cpu;
                    cfg.gpu_curve = gpu;
                    cfg.mode = ControlMode::Curve;
                    cfg.active_preset = None;
                }
                Request::ApplyPreset(name) => {
                    if let Some(p) = cfg.presets.iter().find(|p| p.name == name).cloned() {
                        cfg.cpu_curve = p.cpu_curve;
                        cfg.gpu_curve = p.gpu_curve;
                        cfg.active_preset = Some(p.name);
                        cfg.mode = ControlMode::Curve;
                        if let Some(prof) = p.profile {
                            let _ = hw.set_platform_profile(&prof);
                            cfg.active_profile = prof;
                        }
                    }
                }
                Request::SavePreset(mut p) => {
                    p.builtin = false;
                    p.cpu_curve.normalize();
                    p.gpu_curve.normalize();
                    if let Some(e) = cfg.presets.iter_mut().find(|x| x.name == p.name) {
                        if !e.builtin {
                            *e = p.clone();
                        }
                    } else {
                        cfg.presets.push(p.clone());
                    }
                    cfg.active_preset = Some(p.name);
                }
                Request::DeletePreset(name) => {
                    cfg.presets.retain(|p| p.builtin || p.name != name);
                }
                Request::UpdateSettings(mut c) => {
                    c.sanitize();
                    cfg = c;
                }
                Request::ToggleGMode => {
                    if cfg.active_profile == "performance" && cfg.manual_cpu_pct == 100 {
                        cfg.mode = ControlMode::Auto;
                        let _ = hw.set_platform_profile("balanced");
                        cfg.active_profile = "balanced".into();
                    } else {
                        cfg.mode = ControlMode::Manual;
                        cfg.manual_cpu_pct = 100;
                        cfg.manual_gpu_pct = 100;
                        let _ = hw.set_platform_profile("performance");
                        cfg.active_profile = "performance".into();
                    }
                }
                Request::ResetToBios => {
                    cfg.mode = ControlMode::Auto;
                    cfg.active_preset = None;
                    let _ = hw.set_platform_profile("balanced");
                    cfg.active_profile = "balanced".into();
                }
            }
            if !is_get {
                let _ = upd_tx.send(BackendUpdate::Toast {
                    message: "Updated (preview mode)".into(),
                    is_error: false,
                });
            }
            next_poll = Instant::now();
        }

        if Instant::now() >= next_poll {
            if let Ok(snap) = hw.read_snapshot(true) {
                let targets = match cfg.mode {
                    ControlMode::Auto => [0.0, 0.0],
                    ControlMode::Manual => [
                        cfg.manual_cpu_pct as f32,
                        if cfg.link_fans {
                            cfg.manual_cpu_pct as f32
                        } else {
                            cfg.manual_gpu_pct as f32
                        },
                    ],
                    ControlMode::Curve => [
                        cfg.cpu_curve
                            .evaluate(cfg.cpu_curve.source.select(snap.cpu_temp_c, snap.gpu_temp_c)),
                        cfg.gpu_curve
                            .evaluate(cfg.gpu_curve.source.select(snap.cpu_temp_c, snap.gpu_temp_c)),
                    ],
                };
                let boosts = [
                    ((targets[0] / 100.0) * cfg.boost_max as f32).round() as u8,
                    ((targets[1] / 100.0) * cfg.boost_max as f32).round() as u8,
                ];
                let _ = hw.set_fan_boost(1, boosts[0]);
                let _ = hw.set_fan_boost(2, boosts[1]);

                let fans = snap
                    .fans
                    .into_iter()
                    .enumerate()
                    .map(|(i, f)| FanStatus {
                        index: f.index,
                        label: f.label,
                        rpm: f.rpm,
                        min_rpm: f.min_rpm,
                        max_rpm: f.max_rpm,
                        target_pct: targets[i],
                        raw_boost: boosts[i],
                        applied_boost: boosts[i],
                        temp_c: if i == 0 {
                            snap.cpu_temp_c
                        } else {
                            snap.gpu_temp_c
                        },
                    })
                    .collect();

                let st = DaemonStatus {
                    version: VERSION.into(),
                    backend_name: hw.backend_name().into(),
                    uptime_secs: started.elapsed().as_secs(),
                    mode: cfg.mode,
                    safety_active: false,
                    safety_reason: None,
                    active_profile: snap.active_profile,
                    available_profiles: snap.available_profiles,
                    secondary_profile: snap.secondary_profile,
                    secondary_choices: snap.secondary_choices,
                    active_preset: cfg.active_preset.clone(),
                    link_fans: cfg.link_fans,
                    manual_cpu_pct: cfg.manual_cpu_pct,
                    manual_gpu_pct: cfg.manual_gpu_pct,
                    boost_max: cfg.boost_max,
                    fans,
                    cpu_temp_c: snap.cpu_temp_c,
                    gpu_temp_c: snap.gpu_temp_c,
                    sensors: snap.sensors,
                    nvidia: snap.nvidia,
                    config: cfg.clone(),
                    diagnostics: hw.diagnostics(),
                    last_error: None,
                    mock_mode: true,
                };
                let _ = upd_tx.send(BackendUpdate::Connected(Box::new(st)));
                ctx.request_repaint();
            }
            next_poll = Instant::now() + Duration::from_millis(850);
        }

        thread::sleep(Duration::from_millis(50));
    }
}
