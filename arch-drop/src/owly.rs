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

/// Detect whether `owlyd` daemon socket is present/running.
pub fn check_owlyd_active() -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", "owlyd"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Manages the lifecycle of `owly radio up --json` and `owly receive --json` cleanly.
/// Always sends SIGTERM on stop/drop so Wi-Fi is faithfully restored on Intel `iwlwifi`!
pub struct OwlySession {
    owly_bin: PathBuf,
    radio_child: Option<Child>,
    recv_child: Option<Child>,
    recv_stdin: Option<ChildStdin>,
    tx: Sender<OwlyEvent>,
}

impl OwlySession {
    pub fn new(owly_bin: PathBuf, tx: Sender<OwlyEvent>) -> Self {
        Self {
            owly_bin,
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
        let mut child = Command::new(&self.owly_bin)
            .args(["radio", "up", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to launch owly radio up: {e}"))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let tx = self.tx.clone();
        if let Some(out) = stdout {
            thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Ok(ev) = serde_json::from_str::<RawEvent>(&line) {
                        if ev.event == "ready" {
                            let _ = tx.send(OwlyEvent::RadioReady);
                        }
                    }
                }
                let _ = tx.send(OwlyEvent::RadioStopped("Radio exited".into()));
            });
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
        cmd.args(["receive", "--json", "--dir"])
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

        let tx = self.tx.clone();
        if let Some(out) = stdout {
            thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    let Ok(ev) = serde_json::from_str::<RawEvent>(&line) else {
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
            let line = format!("{{\"id\":{id},\"accept\":{accept}}}\n");
            let _ = stdin.write_all(line.as_bytes());
            let _ = stdin.flush();
        }
    }

    pub fn browse(&self, seconds: u32) {
        let bin = self.owly_bin.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let Ok(mut child) = Command::new(bin)
                .args(["browse", "--json", "--seconds", &seconds.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
            else {
                let _ = tx.send(OwlyEvent::BrowseFinished);
                return;
            };

            if let Some(out) = child.stdout.take() {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    let Ok(ev) = serde_json::from_str::<RawEvent>(&line) else {
                        continue;
                    };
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
        // Closing stdin tells `owly receive --json` to cleanly decline pending requests & exit.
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
