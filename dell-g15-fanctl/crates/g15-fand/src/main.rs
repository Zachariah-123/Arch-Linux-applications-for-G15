use anyhow::{Context, Result};
use clap::Parser;
use g15_core::{
    ControlMode, CurveState, DaemonConfig, DaemonStatus, FanStatus, HardwareController,
    HardwareSnapshot, MockHardware, Request, Response, SysfsHardware, DEFAULT_CONFIG_PATH,
    DEFAULT_SOCKET_PATH, VERSION,
};
use nix::unistd::{chown, Gid, Group};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};

#[derive(Parser, Debug)]
#[command(name = "g15-fand", about = "Dell G15 thermal & fan control daemon")]
struct Args {
    #[arg(long, default_value = DEFAULT_SOCKET_PATH)]
    socket: PathBuf,

    #[arg(long, default_value = DEFAULT_CONFIG_PATH)]
    config: PathBuf,

    /// Unix group granted read/write access to the control socket (e.g. wheel).
    #[arg(long, default_value = "wheel")]
    group: String,

    /// Run with simulated hardware for testing without root.
    #[arg(long)]
    mock: bool,
}

struct DaemonEngine {
    hw: Box<dyn HardwareController>,
    config: DaemonConfig,
    config_path: PathBuf,
    persist_config: bool,
    cpu_curve_state: CurveState,
    gpu_curve_state: CurveState,
    started_at: Instant,
    last_apply_at: Instant,
    last_applied_boosts: [u8; 2],
    last_targets: [f32; 2],
    last_snapshot: Option<HardwareSnapshot>,
    safety_active: bool,
    safety_reason: Option<String>,
    last_error: Option<String>,
    pre_gmode_state: Option<(ControlMode, String, u8, u8)>,
}

impl DaemonEngine {
    fn new(
        hw: Box<dyn HardwareController>,
        config: DaemonConfig,
        config_path: PathBuf,
        persist_config: bool,
    ) -> Self {
        Self {
            hw,
            config,
            config_path,
            persist_config,
            cpu_curve_state: CurveState::default(),
            gpu_curve_state: CurveState::default(),
            started_at: Instant::now(),
            last_apply_at: Instant::now() - Duration::from_secs(600),
            last_applied_boosts: [0, 0],
            last_targets: [0.0, 0.0],
            last_snapshot: None,
            safety_active: false,
            safety_reason: None,
            last_error: None,
            pre_gmode_state: None,
        }
    }

    fn pct_to_raw(&self, pct: f32) -> u8 {
        let clamped = pct.clamp(0.0, 100.0);
        if clamped <= 0.0 {
            return 0;
        }
        ((clamped / 100.0) * (self.config.boost_max as f32))
            .round()
            .clamp(0.0, self.config.boost_max as f32) as u8
    }

    fn save_config(&mut self) {
        if !self.persist_config {
            return;
        }
        if let Err(err) = self.config.save_to(&self.config_path) {
            warn!("failed to persist config: {err:#}");
            self.last_error = Some(format!("Config save failed: {err}"));
        }
    }

    fn tick(&mut self, force_apply: bool) {
        let poll_nv = self.config.enable_nvidia_smi;
        let snapshot = match self.hw.read_snapshot(poll_nv) {
            Ok(s) => s,
            Err(err) => {
                self.last_error = Some(format!("Sensor read error: {err}"));
                warn!("sensor read failed: {err:#}");
                return;
            }
        };

        // Safety thermal override check
        if self.config.safety_override_enabled {
            let cpu_hot = snapshot.cpu_temp_c >= self.config.cpu_emergency_temp_c;
            let gpu_hot = snapshot.gpu_temp_c >= self.config.gpu_emergency_temp_c;
            if cpu_hot || gpu_hot {
                if !self.safety_active {
                    warn!(
                        "THERMAL SAFETY OVERRIDE ENGAGED (CPU {:.1}°C, GPU {:.1}°C)",
                        snapshot.cpu_temp_c, snapshot.gpu_temp_c
                    );
                }
                self.safety_active = true;
                self.safety_reason = Some(if cpu_hot && gpu_hot {
                    format!(
                        "CPU {:.0}°C & GPU {:.0}°C exceeded safety limits",
                        snapshot.cpu_temp_c, snapshot.gpu_temp_c
                    )
                } else if cpu_hot {
                    format!(
                        "CPU {:.0}°C >= {:.0}°C safety limit",
                        snapshot.cpu_temp_c, self.config.cpu_emergency_temp_c
                    )
                } else {
                    format!(
                        "GPU {:.0}°C >= {:.0}°C safety limit",
                        snapshot.gpu_temp_c, self.config.gpu_emergency_temp_c
                    )
                });
            } else if self.safety_active {
                let m = self.config.safety_release_margin_c;
                if snapshot.cpu_temp_c <= self.config.cpu_emergency_temp_c - m
                    && snapshot.gpu_temp_c <= self.config.gpu_emergency_temp_c - m
                {
                    info!("thermal safety override released");
                    self.safety_active = false;
                    self.safety_reason = None;
                }
            }
        } else {
            self.safety_active = false;
            self.safety_reason = None;
        }

        let (target_cpu_pct, target_gpu_pct) = if self.safety_active {
            (100.0, 100.0)
        } else {
            match self.config.mode {
                ControlMode::Auto => (0.0, 0.0),
                ControlMode::Manual => {
                    let c = self.config.manual_cpu_pct as f32;
                    let g = if self.config.link_fans {
                        c
                    } else {
                        self.config.manual_gpu_pct as f32
                    };
                    (c, g)
                }
                ControlMode::Curve => {
                    let cpu_src = self
                        .config
                        .cpu_curve
                        .source
                        .select(snapshot.cpu_temp_c, snapshot.gpu_temp_c);
                    let gpu_src = self
                        .config
                        .gpu_curve
                        .source
                        .select(snapshot.cpu_temp_c, snapshot.gpu_temp_c);
                    let c = self.cpu_curve_state.step(&self.config.cpu_curve, cpu_src);
                    let g = if self.config.link_fans {
                        c
                    } else {
                        self.gpu_curve_state.step(&self.config.gpu_curve, gpu_src)
                    };
                    (c, g)
                }
            }
        };

        self.last_targets = [target_cpu_pct, target_gpu_pct];
        let want_cpu = self.pct_to_raw(target_cpu_pct);
        let want_gpu = self.pct_to_raw(target_gpu_pct);

        let keepalive_due = self.config.reapply_interval_secs > 0
            && self.last_apply_at.elapsed() >= Duration::from_secs(self.config.reapply_interval_secs);

        let changed = want_cpu != self.last_applied_boosts[0] || want_gpu != self.last_applied_boosts[1];

        if force_apply || changed || keepalive_due {
            let mut apply_err = None;
            if let Err(err) = self.hw.set_fan_boost(1, want_cpu) {
                apply_err = Some(format!("fan1_boost write failed: {err}"));
            }
            if let Err(err) = self.hw.set_fan_boost(2, want_gpu) {
                apply_err = Some(format!("fan2_boost write failed: {err}"));
            }
            if let Some(msg) = apply_err {
                self.last_error = Some(msg);
            } else {
                self.last_applied_boosts = [want_cpu, want_gpu];
                self.last_apply_at = Instant::now();
                self.last_error = None;
                // Re-read fresh snapshot so immediate IPC responses reflect newly applied boosts/RPMs
                if force_apply {
                    if let Ok(fresh) = self.hw.read_snapshot(false) {
                        self.last_snapshot = Some(fresh);
                        return;
                    }
                }
            }
        }

        self.last_snapshot = Some(snapshot);
    }

    fn apply_profile_if_supported(&mut self, profile: &str) {
        if let Err(err) = self.hw.set_platform_profile(profile) {
            self.last_error = Some(format!("Profile '{profile}' failed: {err}"));
            warn!("failed to set platform profile '{profile}': {err:#}");
        } else {
            self.config.active_profile = profile.to_string();
            self.last_error = None;
        }
    }

    fn build_status(&mut self) -> DaemonStatus {
        if self.last_snapshot.is_none() {
            self.tick(false);
        }
        let snap = self.last_snapshot.clone().unwrap_or_else(|| HardwareSnapshot {
            fans: Vec::new(),
            cpu_temp_c: 0.0,
            gpu_temp_c: 0.0,
            active_profile: self.config.active_profile.clone(),
            available_profiles: Vec::new(),
            secondary_profile: None,
            secondary_choices: Vec::new(),
            sensors: Vec::new(),
            nvidia: None,
        });

        let fans = snap
            .fans
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let target_pct = self.last_targets.get(i).copied().unwrap_or(0.0);
                let applied_boost = self.last_applied_boosts.get(i).copied().unwrap_or(0);
                let temp_c = if i == 0 {
                    snap.cpu_temp_c
                } else {
                    snap.gpu_temp_c
                };
                FanStatus {
                    index: f.index,
                    label: f.label,
                    rpm: f.rpm,
                    min_rpm: f.min_rpm,
                    max_rpm: f.max_rpm,
                    target_pct,
                    raw_boost: f.raw_boost,
                    applied_boost,
                    temp_c,
                }
            })
            .collect();

        DaemonStatus {
            version: VERSION.to_string(),
            backend_name: self.hw.backend_name().to_string(),
            uptime_secs: self.started_at.elapsed().as_secs(),
            mode: self.config.mode,
            safety_active: self.safety_active,
            safety_reason: self.safety_reason.clone(),
            active_profile: snap.active_profile,
            available_profiles: snap.available_profiles,
            secondary_profile: snap.secondary_profile,
            secondary_choices: snap.secondary_choices,
            active_preset: self.config.active_preset.clone(),
            link_fans: self.config.link_fans,
            manual_cpu_pct: self.config.manual_cpu_pct,
            manual_gpu_pct: self.config.manual_gpu_pct,
            boost_max: self.config.boost_max,
            fans,
            cpu_temp_c: snap.cpu_temp_c,
            gpu_temp_c: snap.gpu_temp_c,
            sensors: snap.sensors,
            nvidia: snap.nvidia,
            config: self.config.clone(),
            diagnostics: self.hw.diagnostics(),
            last_error: self.last_error.clone(),
            mock_mode: self.hw.is_mock(),
        }
    }

    fn handle_request(&mut self, req: Request) -> Response {
        match req {
            Request::GetStatus => Response::Status(Box::new(self.build_status())),
            Request::SetMode(mode) => {
                self.config.mode = mode;
                self.cpu_curve_state.reset();
                self.gpu_curve_state.reset();
                if mode != ControlMode::Auto && self.config.use_custom_profile_for_override {
                    if let Some(snap) = &self.last_snapshot {
                        if snap.available_profiles.iter().any(|p| p == "custom") {
                            self.apply_profile_if_supported("custom");
                        }
                    }
                }
                self.tick(true);
                self.save_config();
                Response::Status(Box::new(self.build_status()))
            }
            Request::SetProfile(profile) => {
                self.apply_profile_if_supported(&profile);
                self.tick(true);
                self.save_config();
                Response::Status(Box::new(self.build_status()))
            }
            Request::SetManualBoost { cpu_pct, gpu_pct } => {
                self.config.mode = ControlMode::Manual;
                self.config.manual_cpu_pct = cpu_pct.min(100);
                self.config.manual_gpu_pct = if self.config.link_fans {
                    cpu_pct.min(100)
                } else {
                    gpu_pct.min(100)
                };
                self.config.active_preset = None;
                self.tick(true);
                self.save_config();
                Response::Status(Box::new(self.build_status()))
            }
            Request::SetLinked(linked) => {
                self.config.link_fans = linked;
                if linked {
                    self.config.manual_gpu_pct = self.config.manual_cpu_pct;
                }
                self.tick(true);
                self.save_config();
                Response::Status(Box::new(self.build_status()))
            }
            Request::SetCurves { mut cpu, mut gpu } => {
                cpu.normalize();
                gpu.normalize();
                self.config.cpu_curve = cpu;
                self.config.gpu_curve = gpu;
                self.config.mode = ControlMode::Curve;
                self.config.active_preset = None;
                self.cpu_curve_state.reset();
                self.gpu_curve_state.reset();
                self.tick(true);
                self.save_config();
                Response::Status(Box::new(self.build_status()))
            }
            Request::ApplyPreset(name) => {
                let found = self
                    .config
                    .presets
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(&name))
                    .cloned();
                match found {
                    Some(preset) => {
                        self.config.cpu_curve = preset.cpu_curve;
                        self.config.gpu_curve = preset.gpu_curve;
                        self.config.active_preset = Some(preset.name);
                        self.config.mode = ControlMode::Curve;
                        if let Some(prof) = preset.profile {
                            self.apply_profile_if_supported(&prof);
                        }
                        self.cpu_curve_state.reset();
                        self.gpu_curve_state.reset();
                        self.tick(true);
                        self.save_config();
                        Response::Status(Box::new(self.build_status()))
                    }
                    None => Response::Error(format!("Preset '{name}' not found")),
                }
            }
            Request::SavePreset(mut preset) => {
                preset.name = preset.name.trim().to_string();
                if preset.name.is_empty() {
                    return Response::Error("Preset name cannot be empty".into());
                }
                preset.builtin = false;
                preset.cpu_curve.normalize();
                preset.gpu_curve.normalize();
                if let Some(existing) = self
                    .config
                    .presets
                    .iter_mut()
                    .find(|p| p.name.eq_ignore_ascii_case(&preset.name))
                {
                    if existing.builtin {
                        return Response::Error("Cannot overwrite a built-in preset".into());
                    }
                    *existing = preset.clone();
                } else {
                    self.config.presets.push(preset.clone());
                }
                self.config.active_preset = Some(preset.name);
                self.save_config();
                Response::Status(Box::new(self.build_status()))
            }
            Request::DeletePreset(name) => {
                if let Some(pos) = self
                    .config
                    .presets
                    .iter()
                    .position(|p| p.name.eq_ignore_ascii_case(&name))
                {
                    if self.config.presets[pos].builtin {
                        return Response::Error("Cannot delete a built-in preset".into());
                    }
                    self.config.presets.remove(pos);
                    if self
                        .config
                        .active_preset
                        .as_deref()
                        .map(|n| n.eq_ignore_ascii_case(&name))
                        .unwrap_or(false)
                    {
                        self.config.active_preset = None;
                    }
                    self.save_config();
                    Response::Status(Box::new(self.build_status()))
                } else {
                    Response::Error(format!("Preset '{name}' not found"))
                }
            }
            Request::UpdateSettings(mut cfg) => {
                cfg.sanitize();
                self.config = cfg;
                self.tick(true);
                self.save_config();
                Response::Status(Box::new(self.build_status()))
            }
            Request::ToggleGMode => {
                if let Some((prev_mode, prev_prof, prev_cpu, prev_gpu)) = self.pre_gmode_state.take()
                {
                    self.config.mode = prev_mode;
                    self.config.manual_cpu_pct = prev_cpu;
                    self.config.manual_gpu_pct = prev_gpu;
                    self.apply_profile_if_supported(&prev_prof);
                } else {
                    self.pre_gmode_state = Some((
                        self.config.mode,
                        self.config.active_profile.clone(),
                        self.config.manual_cpu_pct,
                        self.config.manual_gpu_pct,
                    ));
                    self.config.mode = ControlMode::Manual;
                    self.config.manual_cpu_pct = 100;
                    self.config.manual_gpu_pct = 100;
                    self.apply_profile_if_supported("performance");
                }
                self.tick(true);
                self.save_config();
                Response::Status(Box::new(self.build_status()))
            }
            Request::ResetToBios => {
                self.pre_gmode_state = None;
                self.config.mode = ControlMode::Auto;
                self.config.active_preset = None;
                self.cpu_curve_state.reset();
                self.gpu_curve_state.reset();
                let restore = self.config.shutdown_profile.clone();
                self.apply_profile_if_supported(&restore);
                self.tick(true);
                self.save_config();
                Response::Status(Box::new(self.build_status()))
            }
        }
    }

    fn restore_safe_bios_mode(&mut self) {
        info!("restoring BIOS automatic fan control before exit");
        let _ = self.hw.set_fan_boost(1, 0);
        let _ = self.hw.set_fan_boost(2, 0);
        let _ = self.hw.set_platform_profile(&self.config.shutdown_profile);
    }
}

fn setup_socket(path: &Path, group_name: &str) -> Result<UnixListener> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create socket dir {}", parent.display()))?;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o755));
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    let listener = UnixListener::bind(path)
        .with_context(|| format!("failed to bind socket {}", path.display()))?;

    // Set group ownership so non-root desktop user in `wheel` (or configured group) can talk to daemon
    if let Ok(Some(grp)) = Group::from_name(group_name) {
        if let Err(err) = chown(path, None, Some(Gid::from_raw(grp.gid.as_raw()))) {
            warn!("could not chgrp socket to '{group_name}': {err}");
        }
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o660))
        .with_context(|| format!("failed to chmod socket {}", path.display()))?;
    Ok(listener)
}

fn handle_client(stream: UnixStream, engine: Arc<Mutex<DaemonEngine>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Request>(&line) {
            Ok(req) => match engine.lock() {
                Ok(mut guard) => guard.handle_request(req),
                Err(_) => Response::Error("Daemon state lock poisoned".into()),
            },
            Err(err) => Response::Error(format!("Invalid request JSON: {err}")),
        };
        if let Ok(mut encoded) = serde_json::to_vec(&response) {
            encoded.push(b'\n');
            if writer.write_all(&encoded).is_err() {
                break;
            }
            let _ = writer.flush();
        }
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let args = Args::parse();

    let hw: Box<dyn HardwareController> = if args.mock {
        info!("starting g15-fand in MOCK simulation mode");
        Box::new(MockHardware::default())
    } else {
        let real = SysfsHardware::discover();
        info!(
            "starting g15-fand v{VERSION} on {} (backend: {})",
            real.diagnostics().product_name,
            real.backend_name()
        );
        if !real.diagnostics().writable_boost {
            warn!("alienware_wmi fan1_boost is NOT writable — run g15-fand as root or via systemd");
        }
        Box::new(real)
    };

    let config = if args.mock {
        DaemonConfig::default()
    } else {
        let loaded = DaemonConfig::load_or_default(&args.config);
        if !args.config.exists() {
            if let Err(err) = loaded.save_to(&args.config) {
                warn!("could not create initial config at {}: {err}", args.config.display());
            }
        }
        loaded
    };

    let engine = Arc::new(Mutex::new(DaemonEngine::new(
        hw,
        config,
        args.config.clone(),
        !args.mock,
    )));
    {
        let mut guard = engine.lock().expect("lock");
        guard.tick(true);
    }

    let listener = setup_socket(&args.socket, &args.group)?;
    listener.set_nonblocking(true)?;
    info!("listening on {}", args.socket.display());

    let running = Arc::new(AtomicBool::new(true));
    let running_sig = running.clone();
    ctrlc::set_handler(move || {
        running_sig.store(false, Ordering::SeqCst);
    })
    .context("failed to register signal handler")?;

    let mut next_tick = Instant::now();
    while running.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let eng = engine.clone();
                thread::spawn(move || handle_client(stream, eng));
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(err) => {
                error!("socket accept error: {err}");
            }
        }

        if Instant::now() >= next_tick {
            let interval_ms = if let Ok(mut guard) = engine.lock() {
                guard.tick(false);
                guard.config.poll_interval_ms
            } else {
                1000
            };
            next_tick = Instant::now() + Duration::from_millis(interval_ms.clamp(250, 10_000));
        }

        thread::sleep(Duration::from_millis(50));
    }

    if let Ok(mut guard) = engine.lock() {
        guard.restore_safe_bios_mode();
    }
    let _ = fs::remove_file(&args.socket);
    info!("g15-fand shut down cleanly");
    Ok(())
}
