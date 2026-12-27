mod render;

use clap::{Parser, Subcommand};
use render::{OsdEvent, OsdKind, Renderer, SURFACE_H, SURFACE_W};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
    Connection, QueueHandle,
};

#[derive(Parser, Debug)]
#[command(name = "g15-osd", about = "macOS-style volume & brightness OSD for Hyprland")]
struct Args {
    #[command(subcommand)]
    cmd: Option<Cmd>,

    /// Internal flag: run the Wayland layer-shell overlay until fade-out finishes.
    #[arg(long, hide = true)]
    serve: bool,

    /// Internal initial JSON event for --serve.
    #[arg(long, hide = true)]
    event: Option<String>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    Volume {
        /// up | down | mute
        action: String,
    },
    Brightness {
        /// up | down
        action: String,
    },
    Media {
        /// play-pause
        action: String,
    },
    Test {
        /// volume | brightness | media
        kind: String,
        #[arg(default_value_t = 65)]
        value: u32,
    },
}

fn socket_path() -> PathBuf {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(runtime).join("g15-osd.sock")
}

fn run_volume_action(action: &str) -> OsdEvent {
    let args: &[&str] = match action {
        "up" => &["set-volume", "-l", "1", "@DEFAULT_AUDIO_SINK@", "5%+"],
        "down" => &["set-volume", "@DEFAULT_AUDIO_SINK@", "5%-"],
        "mute" => &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"],
        _ => &["get-volume", "@DEFAULT_AUDIO_SINK@"],
    };
    let _ = Command::new("wpctl").args(args).output();

    let out = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output();
    let (mut pct, mut muted) = (0.0_f32, false);
    if let Ok(o) = out {
        let s = String::from_utf8_lossy(&o.stdout);
        // Format: "Volume: 0.65" or "Volume: 0.65 [MUTED]"
        muted = s.contains("MUTED");
        if let Some(num) = s.split_whitespace().nth(1).and_then(|v| v.parse::<f32>().ok()) {
            pct = (num * 100.0).clamp(0.0, 100.0);
        }
    }
    OsdEvent {
        kind: OsdKind::Volume,
        value: pct,
        muted,
        playing: None,
    }
}

fn run_brightness_action(action: &str) -> OsdEvent {
    let step = match action {
        "up" => Some("5%+"),
        "down" => Some("5%-"),
        _ => None,
    };
    if let Some(s) = step {
        let _ = Command::new("brightnessctl")
            .args(["-e4", "-n2", "set", s])
            .output();
    }
    let cur = Command::new("brightnessctl")
        .args(["g"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f32>().ok())
        .unwrap_or(0.0);
    let max = Command::new("brightnessctl")
        .args(["m"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f32>().ok())
        .unwrap_or(100.0)
        .max(1.0);

    OsdEvent {
        kind: OsdKind::Brightness,
        value: ((cur / max) * 100.0).clamp(0.0, 100.0),
        muted: false,
        playing: None,
    }
}

fn run_media_action(_action: &str) -> OsdEvent {
    let _ = Command::new("playerctl").arg("play-pause").output();
    // Give player a moment to flip state
    thread::sleep(Duration::from_millis(60));
    let playing = Command::new("playerctl")
        .arg("status")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().eq_ignore_ascii_case("playing"));
    OsdEvent {
        kind: OsdKind::MediaPlayPause,
        value: 0.0,
        muted: false,
        playing,
    }
}

fn send_or_spawn(event: &OsdEvent) {
    let sock = socket_path();
    let payload = match serde_json::to_string(event) {
        Ok(s) => s,
        Err(_) => return,
    };

    // Fast path: update already-running overlay instance for buttery smooth rapid-press animation
    if let Ok(mut stream) = UnixStream::connect(&sock) {
        let _ = writeln!(stream, "{payload}");
        let _ = stream.flush();
        return;
    }

    // Spawn detached overlay process
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("g15-osd"));
    let _ = Command::new(exe)
        .args(["--serve", "--event", &payload])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

struct OsdApp {
    registry_state: RegistryState,
    output_state: OutputState,
    shm: Shm,
    layer: LayerSurface,
    pool: SlotPool,
    renderer: Renderer,
    rx: Receiver<OsdEvent>,

    width: u32,
    height: u32,
    first_configure: bool,
    exit: bool,

    // Animation state (macOS pop-in, spring fill, hold, fade-out)
    event: OsdEvent,
    display_value: f32,
    value_vel: f32,
    started_at: Instant,
    last_event_at: Instant,
    last_frame_at: Instant,
    fading_out_from: Option<Instant>,
}

const HOLD_DURATION: Duration = Duration::from_millis(1350);
const FADE_IN_SECS: f32 = 0.13;
const FADE_OUT_SECS: f32 = 0.30;

impl OsdApp {
    fn poll_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            let same_kind = self.event.kind == ev.kind;
            self.event = ev;
            if !same_kind {
                self.display_value = self.event.value;
                self.value_vel = 0.0;
            }
            self.last_event_at = Instant::now();
            self.fading_out_from = None;
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        self.poll_events();

        let now = Instant::now();
        let dt = (now - self.last_frame_at).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame_at = now;

        // Spring-damped bar fill (MacBook buttery feel!)
        let stiffness = 220.0;
        let damping = 22.0;
        let target = if self.event.muted { 0.0 } else { self.event.value };
        let force = (target - self.display_value) * stiffness - self.value_vel * damping;
        self.value_vel += force * dt;
        self.display_value = (self.display_value + self.value_vel * dt).clamp(0.0, 100.0);

        // Compute fade-in / hold / fade-out alpha & scale
        let age_in = (now - self.started_at).as_secs_f32();
        let in_t = (age_in / FADE_IN_SECS).clamp(0.0, 1.0);
        let ease_out = 1.0 - (1.0 - in_t).powi(3);

        if self.fading_out_from.is_none() && now - self.last_event_at >= HOLD_DURATION {
            self.fading_out_from = Some(now);
        }

        let (alpha, scale) = if let Some(fade_start) = self.fading_out_from {
            let ft = ((now - fade_start).as_secs_f32() / FADE_OUT_SECS).clamp(0.0, 1.0);
            if ft >= 1.0 {
                self.exit = true;
                return;
            }
            let ease_in = ft * ft;
            (1.0 - ease_in, 1.0 - 0.05 * ease_in)
        } else {
            (ease_out, 0.90 + 0.10 * ease_out)
        };

        let stride = self.width as i32 * 4;
        let Ok((buffer, canvas)) = self.pool.create_buffer(
            self.width as i32,
            self.height as i32,
            stride,
            wl_shm::Format::Argb8888,
        ) else {
            return;
        };

        self.renderer.render(
            canvas,
            self.width,
            self.height,
            &self.event,
            self.display_value,
            alpha,
            scale,
        );

        let surface = self.layer.wl_surface();
        surface.damage_buffer(0, 0, self.width as i32, self.height as i32);
        surface.frame(qh, surface.clone());
        let _ = buffer.attach_to(surface);
        self.layer.commit();
    }
}

impl CompositorHandler for OsdApp {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        self.draw(qh);
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for OsdApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for OsdApp {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        self.width = if configure.new_size.0 == 0 {
            SURFACE_W
        } else {
            configure.new_size.0
        };
        self.height = if configure.new_size.1 == 0 {
            SURFACE_H
        } else {
            configure.new_size.1
        };

        if self.first_configure {
            self.first_configure = false;
            self.draw(qh);
        }
    }
}

impl ShmHandler for OsdApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_compositor!(OsdApp);
delegate_output!(OsdApp);
delegate_shm!(OsdApp);
delegate_layer!(OsdApp);
delegate_registry!(OsdApp);

impl ProvidesRegistryState for OsdApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

fn serve_overlay(initial: OsdEvent) {
    let sock = socket_path();
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).ok();

    let (tx, rx) = mpsc::channel::<OsdEvent>();
    if let Some(listener) = listener {
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let reader = BufReader::new(stream);
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(ev) = serde_json::from_str::<OsdEvent>(&line) {
                        if tx.send(ev).is_err() {
                            return;
                        }
                    }
                }
            }
        });
    }

    let conn = Connection::connect_to_env().expect("failed to connect to Wayland");
    let (globals, mut event_queue) = registry_queue_init(&conn).expect("registry init failed");
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor missing");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("wlr-layer-shell missing");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm missing");

    let surface = compositor.create_surface(&qh);
    // Make overlay 100% click-through!
    if let Ok(empty_region) = Region::new(&compositor) {
        surface.set_input_region(Some(empty_region.wl_region()));
    }

    let layer =
        layer_shell.create_layer_surface(&qh, surface, Layer::Overlay, Some("g15-osd"), None);
    layer.set_anchor(Anchor::BOTTOM);
    layer.set_margin(0, 0, 96, 0);
    layer.set_size(SURFACE_W, SURFACE_H);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    layer.set_exclusive_zone(-1);
    layer.commit();

    let pool = SlotPool::new((SURFACE_W * SURFACE_H * 4 * 2) as usize, &shm)
        .expect("failed to allocate shm pool");

    let now = Instant::now();
    let mut app = OsdApp {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        shm,
        layer,
        pool,
        renderer: Renderer::new(),
        rx,
        width: SURFACE_W,
        height: SURFACE_H,
        first_configure: true,
        exit: false,
        display_value: initial.value,
        value_vel: 0.0,
        event: initial,
        started_at: now,
        last_event_at: now,
        last_frame_at: now,
        fading_out_from: None,
    };

    while !app.exit {
        if event_queue.blocking_dispatch(&mut app).is_err() {
            break;
        }
    }

    let _ = std::fs::remove_file(&sock);
}

fn main() {
    let args = Args::parse();

    if args.serve {
        let initial = args
            .event
            .as_deref()
            .and_then(|s| serde_json::from_str::<OsdEvent>(s).ok())
            .unwrap_or(OsdEvent {
                kind: OsdKind::Volume,
                value: 50.0,
                muted: false,
                playing: None,
            });
        serve_overlay(initial);
        return;
    }

    let Some(cmd) = args.cmd else {
        eprintln!("Usage: g15-osd <volume|brightness|media|test> ...");
        std::process::exit(1);
    };

    let event = match cmd {
        Cmd::Volume { action } => run_volume_action(&action),
        Cmd::Brightness { action } => run_brightness_action(&action),
        Cmd::Media { action } => run_media_action(&action),
        Cmd::Test { kind, value } => {
            let k = match kind.as_str() {
                "brightness" => OsdKind::Brightness,
                "media" => OsdKind::MediaPlayPause,
                _ => OsdKind::Volume,
            };
            OsdEvent {
                kind: k,
                value: value.min(100) as f32,
                muted: value == 0 && k == OsdKind::Volume,
                playing: Some(true),
            }
        }
    };

    send_or_spawn(&event);
}
