use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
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
pub struct SendProgress {
    pub label: String,
    pub stage: String,
    pub sent: u64,
    pub total: u64,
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
    SendProgress(SendProgress),
    SendResult {
        ok: bool,
        message: String,
        peer_name: String,
        file_label: String,
    },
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

pub fn detect_json_support(owly_bin: &Path) -> bool {
    Command::new(owly_bin)
        .args(["radio", "up", "--help"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("--json"))
        .unwrap_or(false)
}

pub fn check_owlyd_active() -> bool {
    Command::new("systemctl")
        .args(["is-active", "--quiet", "owlyd"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn human_size(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// Parse a line from `owly 0.5.0 browse`:
/// `{:<14} {:?} ({})` -> e.g. `0123456789ab   "Sarosh's iPhone" ([fe80::1%4]:8770)`
fn parse_browse_line(line: &str) -> Option<AirDropPeer> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    let first_space = t.find(char::is_whitespace)?;
    let id = t[..first_space].trim().to_string();
    let rest = t[first_space..].trim();
    // Extract quoted name if present
    let (name, after_name) = if let Some(inner) = rest.strip_prefix('"') {
        let end_q = inner.rfind('"')?;
        (unescape_debug(&inner[..end_q]), inner[end_q + 1..].trim())
    } else {
        (rest.to_string(), "")
    };
    let address = after_name
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(after_name)
        .to_string();
    if id.is_empty() {
        return None;
    }
    Some(AirDropPeer { id, name, address })
}

fn unescape_debug(s: &str) -> String {
    s.replace("\\\"", "\"").replace("\\\\", "\\")
}

/// Parse `\r<sent> / <total> bytes` progress chunk from `owly 0.5.0 send` stderr.
fn parse_progress_line(line: &str) -> Option<(u64, u64)> {
    let t = line.trim().strip_suffix("bytes")?.trim();
    let (left, right) = t.split_once('/')?;
    let sent = left.trim().parse::<u64>().ok()?;
    let total = right.trim().parse::<u64>().ok()?;
    Some((sent, total))
}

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
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
            let tx_poll = tx.clone();
            thread::spawn(move || {
                for _ in 0..80 {
                    if ready_rx.try_recv().is_ok() {
                        return;
                    }
                    if Path::new("/sys/class/net/awdl0").exists() {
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

        let tx = self.tx.clone();
        if let Some(out) = stdout {
            thread::spawn(move || {
                if use_json {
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
                } else {
                    // owly 0.5.0 stdout prints each committed file path (or quoted URL)
                    let _ = tx.send(OwlyEvent::ReceiverReady);
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        let t = line.trim();
                        if t.is_empty() {
                            continue;
                        }
                        let _ = tx.send(OwlyEvent::Log(format!("recv: {t}")));
                        let p = PathBuf::from(t);
                        if p.exists() {
                            let _ = tx.send(OwlyEvent::Received { paths: vec![p] });
                        } else if t.starts_with('"') && t.ends_with('"') {
                            let u = unescape_debug(&t[1..t.len() - 1]);
                            let _ = tx.send(OwlyEvent::Urls { urls: vec![u] });
                        }
                    }
                }
                let _ = tx.send(OwlyEvent::ReceiverStopped("Receiver stopped".into()));
            });
        }

        // owly 0.5.0 prints incoming approval prompts to STDERR (`"iPhone" (...) wants to send:`, `accept? [y/N] `)
        let tx_err = self.tx.clone();
        if let Some(err) = stderr {
            thread::spawn(move || {
                let mut reader = BufReader::new(err);
                let mut byte_buf = Vec::new();
                let mut tmp = [0u8; 256];
                let mut pending_sender: Option<String> = None;
                let mut pending_items: Vec<String> = Vec::new();
                let mut req_seq = 1u64;

                loop {
                    let Ok(n) = reader.read(&mut tmp) else { break };
                    if n == 0 {
                        break;
                    }
                    byte_buf.extend_from_slice(&tmp[..n]);

                    // Flush complete lines or trailing `accept? [y/N] ` prompt
                    loop {
                        let text = String::from_utf8_lossy(&byte_buf).into_owned();
                        if let Some(nl) = text.find('\n') {
                            let line = text[..nl].trim().to_string();
                            byte_buf.drain(..=nl);
                            if line.is_empty() {
                                continue;
                            }
                            let _ = tx_err.send(OwlyEvent::Log(format!("recv: {line}")));
                            if use_json {
                                continue;
                            }
                            if let Some(idx) = line.find("wants to send:") {
                                let header = line[..idx].trim();
                                let sender = header
                                    .strip_prefix('"')
                                    .and_then(|s| s.split_once('"').map(|(a, _)| unescape_debug(a)))
                                    .unwrap_or_else(|| header.to_string());
                                pending_sender = Some(sender);
                                pending_items.clear();
                            } else if pending_sender.is_some()
                                && !line.starts_with("accept?")
                                && !line.starts_with("timed out")
                            {
                                pending_items.push(line.trim().to_string());
                            } else if line.contains("withdrawn") || line.contains("timed out") {
                                pending_sender = None;
                                pending_items.clear();
                                let _ = tx_err.send(OwlyEvent::Withdrawn(req_seq));
                            } else if let Some(reason) = line.strip_prefix("transfer failed:") {
                                let _ = tx_err.send(OwlyEvent::TransferFailed {
                                    reason: reason.trim().to_string(),
                                });
                            }
                        } else if !use_json && text.contains("accept? [y/N]") {
                            let _ = tx_err.send(OwlyEvent::Log("recv: accept? [y/N]".into()));
                            byte_buf.clear();
                            req_seq += 1;
                            let sender = pending_sender
                                .take()
                                .unwrap_or_else(|| "Apple Device".into());
                            let items = if pending_items.is_empty() {
                                vec!["AirDrop item".into()]
                            } else {
                                std::mem::take(&mut pending_items)
                            };
                            let _ = tx_err.send(OwlyEvent::Request(IncomingRequest {
                                id: req_seq,
                                sender,
                                items,
                                timeout_secs: 15,
                                received_at: Instant::now(),
                            }));
                        } else {
                            break;
                        }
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
                    } else if let Some(peer) = parse_browse_line(t) {
                        let _ = tx.send(OwlyEvent::Log(format!(
                            "found: {} ({})",
                            peer.name, peer.address
                        )));
                        let _ = tx.send(OwlyEvent::PeerFound(peer));
                    } else {
                        let _ = tx.send(OwlyEvent::Log(format!("browse: {t}")));
                    }
                }
            }
            let _ = child.wait();
            let _ = tx.send(OwlyEvent::BrowseFinished);
        });
    }

    /// Send files (or a URL) to a specific peer or the first nearby receiver (`peer_id = None`).
    /// Streams real-time byte progress from `owly send` stderr (`\r<sent> / <total> bytes`).
    pub fn send_payload(
        &self,
        peer_id: Option<String>,
        peer_name: String,
        files: Vec<PathBuf>,
        url: Option<String>,
    ) {
        let bin = self.owly_bin.clone();
        let tx = self.tx.clone();
        let file_label = if let Some(ref u) = url {
            u.clone()
        } else if files.len() == 1 {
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
            cmd.arg("send");
            if let Some(ref id) = peer_id {
                cmd.args(["--to", id]);
            }
            if let Some(ref u) = url {
                cmd.args(["--url", u]);
            } else {
                cmd.arg("--");
                for f in &files {
                    cmd.arg(f);
                }
            }
            cmd.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let _ = tx.send(OwlyEvent::SendProgress(SendProgress {
                label: file_label.clone(),
                stage: format!("Looking for {peer_name}..."),
                sent: 0,
                total: 0,
            }));

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(OwlyEvent::SendResult {
                        ok: false,
                        message: format!("Failed to launch owly send: {e}"),
                        peer_name,
                        file_label,
                    });
                    return;
                }
            };

            let stderr = child.stderr.take();
            let tx_err = tx.clone();
            let lbl_err = file_label.clone();
            let err_handle = stderr.map(|err| {
                thread::spawn(move || {
                    let mut reader = BufReader::new(err);
                    let mut acc = String::new();
                    let mut chunk = [0u8; 256];
                    let mut last_err_line = String::new();

                    loop {
                        let Ok(n) = reader.read(&mut chunk) else { break };
                        if n == 0 {
                            break;
                        }
                        acc.push_str(&String::from_utf8_lossy(&chunk[..n]));
                        while let Some(pos) = acc.find(['\n', '\r']) {
                            let line = acc[..pos].trim().to_string();
                            acc.drain(..=pos);
                            if line.is_empty() {
                                continue;
                            }
                            if let Some((sent, total)) = parse_progress_line(&line) {
                                let _ = tx_err.send(OwlyEvent::SendProgress(SendProgress {
                                    label: lbl_err.clone(),
                                    stage: "Transferring...".into(),
                                    sent,
                                    total,
                                }));
                            } else {
                                let _ = tx_err.send(OwlyEvent::Log(format!("send: {line}")));
                                if line.starts_with("sending to") {
                                    let _ = tx_err.send(OwlyEvent::SendProgress(SendProgress {
                                        label: lbl_err.clone(),
                                        stage: "Waiting for iPhone to accept...".into(),
                                        sent: 0,
                                        total: 0,
                                    }));
                                } else if line == "accepted" {
                                    let _ = tx_err.send(OwlyEvent::SendProgress(SendProgress {
                                        label: lbl_err.clone(),
                                        stage: "Accepted! Sending...".into(),
                                        sent: 0,
                                        total: 0,
                                    }));
                                } else {
                                    last_err_line = line;
                                }
                            }
                        }
                    }
                    last_err_line
                })
            });

            let mut stdout_str = String::new();
            if let Some(mut out) = child.stdout.take() {
                let _ = out.read_to_string(&mut stdout_str);
            }
            let status = child.wait();
            let last_err = err_handle
                .and_then(|h| h.join().ok())
                .unwrap_or_default();

            let out_trim = stdout_str.trim();
            match status {
                Ok(s) if s.success() || out_trim == "delivered" => {
                    let _ = tx.send(OwlyEvent::SendResult {
                        ok: true,
                        message: format!("Delivered {file_label} to {peer_name}"),
                        peer_name,
                        file_label,
                    });
                }
                Ok(_) if out_trim == "declined" => {
                    let _ = tx.send(OwlyEvent::SendResult {
                        ok: false,
                        message: format!("{peer_name} declined {file_label}"),
                        peer_name,
                        file_label,
                    });
                }
                Ok(_) => {
                    let reason = if let Some(r) = out_trim.strip_prefix("failed:") {
                        r.trim().to_string()
                    } else if !last_err.is_empty() {
                        last_err
                    } else if !out_trim.is_empty() {
                        out_trim.to_string()
                    } else {
                        "Send failed (check LOGS)".into()
                    };
                    let _ = tx.send(OwlyEvent::SendResult {
                        ok: false,
                        message: reason,
                        peer_name,
                        file_label,
                    });
                }
                Err(e) => {
                    let _ = tx.send(OwlyEvent::SendResult {
                        ok: false,
                        message: format!("Wait error: {e}"),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_owly_050_browse_line() {
        let p = parse_browse_line(r#"0123456789ab   "Sarosh's iPhone" ([fe80::1%4]:8770)"#).unwrap();
        assert_eq!(p.id, "0123456789ab");
        assert_eq!(p.name, "Sarosh's iPhone");
        assert_eq!(p.address, "[fe80::1%4]:8770");
    }

    #[test]
    fn parses_owly_050_send_progress() {
        assert_eq!(parse_progress_line("1024 / 4096 bytes"), Some((1024, 4096)));
    }
}
