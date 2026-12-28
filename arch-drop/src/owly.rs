use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DropConfig {
    pub save_dir: PathBuf,
    pub auto_accept: bool,
    pub notify_desktop: bool,
    pub browse_seconds: u32,
}

impl Default for DropConfig {
    fn default() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            save_dir: home.join("Downloads").join("Arch-Drop"),
            auto_accept: false,
            notify_desktop: true,
            browse_seconds: 15,
        }
    }
}

impl DropConfig {
    pub fn path() -> PathBuf {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        home.join(".config").join("arch-drop").join("config.toml")
    }

    pub fn load() -> Self {
        let p = Self::path();
        if let Ok(text) = std::fs::read_to_string(p) {
            if let Ok(cfg) = toml::from_str::<Self>(&text) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(body) = toml::to_string_pretty(self) {
            let _ = std::fs::write(p, body);
        }
    }
}

#[derive(Debug, Clone)]
pub struct AirDropPeer {
    pub id: String,
    pub name: String,
    pub address: String,
}

#[derive(Debug, Clone)]
pub struct IncomingRequest {
    pub id: u64,
    pub sender: String,
    pub items: Vec<String>,
    pub timeout_secs: u64,
    pub received_at: Instant,
}

#[derive(Debug, Clone)]
pub struct TransferRecord {
    pub label: String,
    pub path: Option<PathBuf>,
    pub detail: String,
    pub outbound: bool,
    pub failed: bool,
}

#[derive(Debug, Clone)]
pub enum OwlyEvent {
    RadioReady,
    RadioStopped(String),
    ReceiverReady,
    ReceiverStopped(String),
    Request(IncomingRequest),
    Withdrawn(u64),
    Received { paths: Vec<PathBuf> },
    Urls { urls: Vec<String> },
    TransferFailed { reason: String },
    PeerFound(AirDropPeer),
    BrowseFinished,
    SendResult { ok: bool, message: String, peer_name: String, file_label: String },
    Log(String),
}

#[derive(Debug, Deserialize)]
struct RawEvent {
    event: String,
    #[serde(default)]
    id: Option<serde_json::Value>,
    #[serde(default)]
    sender: Option<String>,
    #[serde(default)]
    items: Vec<String>,
    #[serde(default)]
    timeout: Option<u64>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    urls: Vec<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    address: Option<String>,
}

/// Detect whether `owly` CLI is installed on PATH.
pub fn find_owly_bin() -> Option<PathBuf> {
    let out = Command::new("which").arg("owly").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

/// Check if the installed `owly` version supports `--json` (added after 0.5.0).
pub fn detect_json_support(owly_bin: &Path) -> bool {
    Command::new(owly_bin)
        .args(["radio", "up", "--help"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("--json"))
        .unwrap_or(false)
}

/// Detect whether `owlyd` daemon is active.
pub fn check_owlyd_active() -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", "owlyd"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Manages the lifecycle of `owly radio up` and `owly receive` cleanly.
/// Automatically supports BOTH `owly 0.5.0` (standard CLI + awdl0 polling + y/n stdin)
/// AND newer `owly` builds with `--json` Lines output!
pub struct OwlySession {
    owly_bin: PathBuf,
    use_json: bool,
    radio_child: Option<Child>,
    recv_child: Option<Child>,
    recv_stdin: Option<ChildStdin>,
    tx: Sender<OwlyEvent>,
}

impl OwlySession {
    pub fn new(owly_bin: PathBuf, tx: Sender<OwlyEvent>) -> Self {
        let use_json = detect_json_support(&owly_bin);
        let _ = tx.send(OwlyEvent::Log(format!(
            "detected {} ({})",
            owly_bin.display(),
            if use_json { "json mode" } else { "owly 0.5.x cli mode" }
        )));
        Self {
            owly_bin,
            use_json,
            radio_child: None,
            recv_child: None,
            recv_stdin: None,
            tx,
        }
    }

    pub fn is_radio_running(&self) -> bool {
        self.radio_child.is_some()
    }

    pub fn start_radio(&mut self) -> Result<(), String> {
        if self.radio_child.is_some() {
            return Ok(());
        }
        let mut cmd = Command::new(&self.owly_bin);
        cmd.args(["radio", "up"]);
        if self.use_json {
            cmd.arg("--json");
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to launch owly radio up: {e}"))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let use_json = self.use_json;
        let tx = self.tx.clone();

        if use_json {
            if let Some(out) = stdout {
                thread::spawn(move || {
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        if let Ok(ev) = serde_json::from_str::<RawEvent>(&line) {
                            if ev.event == "ready" {
                                let _ = tx.send(OwlyEvent::RadioReady);
                            }
                        } else if !line.trim().is_empty() {
                            let _ = tx.send(OwlyEvent::Log(format!("radio: {}", line.trim())));
                        }
                    }
                    let _ = tx.send(OwlyEvent::RadioStopped("Radio exited".into()));
                });
            }
        } else {
            // owly 0.5.0: monitor stdout AND poll /sys/class/net/awdl0 for readiness
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
            let tx_poll = tx.clone();
            thread::spawn(move || {
                let mut sent_ready = false;
                for _ in 0..80 {
                    if ready_rx.try_recv().is_ok() {
                        return;
                    }
                    if Path::new("/sys/class/net/awdl0").exists() && !sent_ready {
                        sent_ready = true;
                        let _ = tx_poll.send(OwlyEvent::RadioReady);
                        return;
                    }
                    thread::sleep(Duration::from_millis(250));
                }
            });

            if let Some(out) = stdout {
                thread::spawn(move || {
                    let mut signaled = false;
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        let t = line.trim();
                        if t.is_empty() {
                            continue;
                        }
                        let _ = tx.send(OwlyEvent::Log(format!("radio: {t}")));
                        let low = t.to_lowercase();
                        if !signaled
                            && (low.contains("awdl0")
                                || low.contains("ready")
                                || low.contains("holding")
                                || low.contains("is up"))
                        {
                            signaled = true;
                            let _ = ready_tx.send(());
                            let _ = tx.send(OwlyEvent::RadioReady);
                        }
                    }
                    let _ = ready_tx.send(());
                    let _ = tx.send(OwlyEvent::RadioStopped("Radio exited".into()));
                });
            }
        }

        let tx_err = self.tx.clone();
        if let Some(err) = stderr {
            thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    let t = line.trim();
                    if !t.is_empty() {
                        let _ = tx_err.send(OwlyEvent::Log(format!("radio: {t}")));
                    }
                }
            });
        }

        self.radio_child = Some(child);
        Ok(())
    }

    pub fn start_receiver(&mut self, save_dir: &Path, auto_accept: bool) -> Result<(), String> {
        self.stop_receiver();
        let _ = std::fs::create_dir_all(save_dir);

        let mut cmd = Command::new(&self.owly_bin);
        cmd.arg("receive");
        if self.use_json {
            cmd.arg("--json");
        }
        cmd.arg("--dir")
            .arg(save_dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if auto_accept {
            cmd.arg("--accept");
            cmd.stdin(Stdio::null());
        } else {
            cmd.stdin(Stdio::piped());
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to launch owly receive: {e}"))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let use_json = self.use_json;
        let save_dir_owned = save_dir.to_path_buf();

        let tx = self.tx.clone();
        if let Some(out) = stdout {
            thread::spawn(move || {
                if use_json {
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        let Ok(ev) = serde_json::from_str::<RawEvent>(&line) else {
                            if !line.trim().is_empty() {
                                let _ = tx.send(OwlyEvent::Log(format!("recv: {}", line.trim())));
                            }
                            continue;
                        };
                        match ev.event.as_str() {
                            "ready" => {
                                let _ = tx.send(OwlyEvent::ReceiverReady);
                            }
                            "request" => {
                                let id = ev.id.and_then(|v| v.as_u64()).unwrap_or(0);
                                let sender = ev.sender.unwrap_or_else(|| "iPhone".into());
                                let timeout_secs = ev.timeout.unwrap_or(15);
                                let _ = tx.send(OwlyEvent::Request(IncomingRequest {
                                    id,
                                    sender,
                                    items: ev.items,
                                    timeout_secs,
                                    received_at: Instant::now(),
                                }));
                            }
                            "withdrawn" => {
                                if let Some(id) = ev.id.and_then(|v| v.as_u64()) {
                                    let _ = tx.send(OwlyEvent::Withdrawn(id));
                                }
                            }
                            "received" => {
                                let paths = ev.paths.into_iter().map(PathBuf::from).collect();
                                let _ = tx.send(OwlyEvent::Received { paths });
                            }
                            "urls" => {
                                let _ = tx.send(OwlyEvent::Urls { urls: ev.urls });
                            }
                            "failed" => {
                                let reason = ev.reason.unwrap_or_else(|| "unknown error".into());
                                let _ = tx.send(OwlyEvent::TransferFailed { reason });
                            }
                            _ => {}
                        }
                    }
                } else {
                    // owly 0.5.0 plain CLI parser
                    let _ = tx.send(OwlyEvent::ReceiverReady);
                    let mut req_seq = 1u64;
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        let t = line.trim();
                        if t.is_empty() {
                            continue;
                        }
                        let _ = tx.send(OwlyEvent::Log(format!("recv: {t}")));
                        let low = t.to_lowercase();
                        if low.contains("accept") || low.contains("[y/n]") || low.contains("wants to send") {
                            req_seq += 1;
                            let _ = tx.send(OwlyEvent::Request(IncomingRequest {
                                id: req_seq,
                                sender: "iPhone / Apple Device".into(),
                                items: vec![t.to_string()],
                                timeout_secs: 15,
                                received_at: Instant::now(),
                            }));
                        } else if low.contains("saved") || low.contains("received") {
                            // Try extracting filename from output line
                            let name = t.split_whitespace().last().unwrap_or("file");
                            let candidate = save_dir_owned.join(name);
                            let paths = if candidate.exists() {
                                vec![candidate]
                            } else {
                                vec![]
                            };
                            if !paths.is_empty() {
                                let _ = tx.send(OwlyEvent::Received { paths });
                            }
                        } else if low.contains("failed") || low.contains("error") {
                            let _ = tx.send(OwlyEvent::TransferFailed {
                                reason: t.to_string(),
                            });
                        }
                    }
                }
                let _ = tx.send(OwlyEvent::ReceiverStopped("Receiver stopped".into()));
            });
        }

        let tx_err = self.tx.clone();
        if let Some(err) = stderr {
            thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    let t = line.trim();
                    if !t.is_empty() {
                        let _ = tx_err.send(OwlyEvent::Log(format!("recv: {t}")));
                    }
                }
            });
        }

        self.recv_stdin = stdin;
        self.recv_child = Some(child);
        Ok(())
    }

    pub fn respond_request(&mut self, id: u64, accept: bool) {
        if let Some(stdin) = &mut self.recv_stdin {
            let line = if self.use_json {
                format!("{{\"id\":{id},\"accept\":{accept}}}\n")
            } else if accept {
                "y\n".to_string()
            } else {
                "n\n".to_string()
            };
            let _ = stdin.write_all(line.as_bytes());
            let _ = stdin.flush();
        }
    }

    pub fn browse(&self, seconds: u32) {
        let bin = self.owly_bin.clone();
        let use_json = self.use_json;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let mut cmd = Command::new(bin);
            cmd.arg("browse");
            if use_json {
                cmd.arg("--json");
            }
            cmd.args(["--seconds", &seconds.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let Ok(mut child) = cmd.spawn() else {
                let _ = tx.send(OwlyEvent::BrowseFinished);
                return;
            };

            if let Some(out) = child.stdout.take() {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    let t = line.trim();
                    if t.is_empty() {
                        continue;
                    }
                    if use_json {
                        if let Ok(ev) = serde_json::from_str::<RawEvent>(t) {
                            if ev.event == "receiver" {
                                let id = ev
                                    .id
                                    .and_then(|v| v.as_str().map(|s| s.to_string()))
                                    .unwrap_or_default();
                                let name = ev.name.unwrap_or_else(|| "Apple Device".into());
                                let address = ev.address.unwrap_or_default();
                                if !id.is_empty() {
                                    let _ = tx.send(OwlyEvent::PeerFound(AirDropPeer {
                                        id,
                                        name,
                                        address,
                                    }));
                                }
                            }
                        }
                    } else {
                        let _ = tx.send(OwlyEvent::Log(format!("browse: {t}")));
                        // Plain owly 0.5.0 output typically lists receiver name + id/address
                        let parts: Vec<&str> = t.split_whitespace().collect();
                        if parts.len() >= 2 && !t.starts_with("Browsing") && !t.starts_with("No ") {
                            let id = parts[0].to_string();
                            let name = parts[1..].join(" ");
                            let _ = tx.send(OwlyEvent::PeerFound(AirDropPeer {
                                id: id.clone(),
                                name,
                                address: id,
                            }));
                        }
                    }
                }
            }
            let _ = child.wait();
            let _ = tx.send(OwlyEvent::BrowseFinished);
        });
    }

    pub fn send_files(&self, peer_id: String, peer_name: String, files: Vec<PathBuf>) {
        let bin = self.owly_bin.clone();
        let tx = self.tx.clone();
        let file_label = if files.len() == 1 {
            files[0]
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string()
        } else {
            format!("{} files", files.len())
        };

        thread::spawn(move || {
            let mut cmd = Command::new(bin);
            cmd.args(["send", "--to", &peer_id, "--"]);
            for f in &files {
                cmd.arg(f);
            }
            match cmd.output() {
                Ok(out) if out.status.success() => {
                    let _ = tx.send(OwlyEvent::SendResult {
                        ok: true,
                        message: format!("AirDropped {file_label} to {peer_name}"),
                        peer_name,
                        file_label,
                    });
                }
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let _ = tx.send(OwlyEvent::SendResult {
                        ok: false,
                        message: if err.is_empty() {
                            format!("Send failed (exit {:?})", out.status.code())
                        } else {
                            err
                        },
                        peer_name,
                        file_label,
                    });
                }
                Err(e) => {
                    let _ = tx.send(OwlyEvent::SendResult {
                        ok: false,
                        message: format!("Failed to invoke owly send: {e}"),
                        peer_name,
                        file_label,
                    });
                }
            }
        });
    }

    pub fn stop_receiver(&mut self) {
        self.recv_stdin.take();
        if let Some(mut child) = self.recv_child.take() {
            terminate_gracefully(&mut child);
        }
    }

    pub fn stop_all(&mut self) {
        self.stop_receiver();
        if let Some(mut child) = self.radio_child.take() {
            terminate_gracefully(&mut child);
        }
    }
}

impl Drop for OwlySession {
    fn drop(&mut self) {
        self.stop_all();
    }
}

fn terminate_gracefully(child: &mut Child) {
    let pid = child.id();
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn notify(enabled: bool, title: &str, body: &str) {
    if !enabled {
        return;
    }
    let _ = Command::new("notify-send").args([title, body]).spawn();
}
