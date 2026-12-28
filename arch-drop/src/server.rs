use crate::protocol::{
    human_size, percent_decode, unique_save_path, unix_secs, DeviceInfo, DropConfig, FileMeta,
    HistoryItem, Peer, PendingOffer, PrepareUploadRequest, PrepareUploadResponse, SharedFile,
    SharedItemDto, MULTICAST_ADDR,
};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const WEB_HTML: &str = include_str!("web.html");

struct UploadSession {
    sender_alias: String,
    files: HashMap<String, (FileMeta, String)>, // file_id -> (meta, token)
}

pub struct ServerState {
    pub config: DropConfig,
    pub peers: HashMap<String, Peer>, // fingerprint -> Peer
    pub pending_offer: Option<PendingOffer>,
    pub decision_tx: Option<Sender<bool>>,
    pub history: Vec<HistoryItem>,
    pub shared: Vec<SharedFile>,
    pub active_progress: Option<(String, u64, u64)>, // (filename, done, total)
    pub status_line: String,
    sessions: HashMap<String, UploadSession>,
    seq: u64,
}

impl ServerState {
    pub fn new(config: DropConfig) -> Self {
        let _ = fs::create_dir_all(&config.save_dir);
        Self {
            config,
            peers: HashMap::new(),
            pending_offer: None,
            decision_tx: None,
            history: Vec::new(),
            shared: Vec::new(),
            active_progress: None,
            status_line: "Listening on Wi-Fi".to_string(),
            sessions: HashMap::new(),
            seq: 1,
        }
    }

    pub fn next_id(&mut self, prefix: &str) -> String {
        self.seq = self.seq.wrapping_add(1);
        format!("{prefix}-{}-{}", unix_secs() % 100_000, self.seq)
    }

    pub fn add_shared_file(&mut self, path: &Path) -> Result<(), String> {
        let meta = fs::metadata(path).map_err(|e| format!("{e}"))?;
        if !meta.is_file() {
            return Err("Not a regular file".into());
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let id = self.next_id("s");
        self.shared.push(SharedFile {
            id,
            name: name.clone(),
            path: path.to_path_buf(),
            size: meta.len(),
        });
        self.status_line = format!("Sharing '{name}' on web portal");
        Ok(())
    }
}

pub fn start_services(state: Arc<Mutex<ServerState>>, port: u16) -> Result<(), String> {
    let listener = TcpListener::bind(("0.0.0.0", port))
        .map_err(|e| format!("failed to bind TCP port {port}: {e}"))?;

    // HTTP/1.1 server thread
    let http_state = state.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let st = http_state.clone();
            thread::spawn(move || {
                let _ = handle_http(stream, st);
            });
        }
    });

    // LocalSend v2 UDP multicast listener & periodic beacon
    let udp_state = state.clone();
    thread::spawn(move || run_multicast_loop(udp_state, port));

    Ok(())
}

pub fn send_announcement(state: &Arc<Mutex<ServerState>>, port: u16) {
    let mut info = {
        let Ok(guard) = state.lock() else { return };
        guard.config.self_info()
    };
    info.announcement = Some(true);
    let Ok(json) = serde_json::to_vec(&info) else {
        return;
    };
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        let _ = sock.set_multicast_ttl_v4(4);
        let _ = sock.send_to(&json, format!("{MULTICAST_ADDR}:{port}"));
    }
}

fn run_multicast_loop(state: Arc<Mutex<ServerState>>, port: u16) {
    let sock = match UdpSocket::bind(("0.0.0.0", port)) {
        Ok(s) => s,
        Err(_) => return,
    };
    let group: Ipv4Addr = MULTICAST_ADDR.parse().unwrap();
    let _ = sock.join_multicast_v4(&group, &Ipv4Addr::UNSPECIFIED);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));

    // Initial announcement
    send_announcement(&state, port);
    let mut last_beacon = unix_secs();

    let mut buf = [0u8; 4096];
    loop {
        if let Ok((len, src)) = sock.recv_from(&mut buf) {
            if let Ok(peer_info) = serde_json::from_slice::<DeviceInfo>(&buf[..len]) {
                let my_fp = {
                    let Ok(guard) = state.lock() else { continue };
                    guard.config.fingerprint.clone()
                };
                if peer_info.fingerprint != my_fp {
                    let ip = src.ip().to_string();
                    let is_ann = peer_info.announcement.unwrap_or(false);
                    let peer_port = peer_info.port;
                    if let Ok(mut guard) = state.lock() {
                        guard.peers.insert(
                            peer_info.fingerprint.clone(),
                            Peer {
                                info: peer_info,
                                ip: ip.clone(),
                                last_seen_secs: unix_secs(),
                            },
                        );
                    }
                    // Respond to announcement so iOS/macOS LocalSend immediately sees our Dell G15
                    if is_ann {
                        let st = state.clone();
                        thread::spawn(move || reply_register(&st, &ip, peer_port));
                    }
                }
            }
        }

        let now = unix_secs();
        if now.saturating_sub(last_beacon) >= 12 {
            send_announcement(&state, port);
            last_beacon = now;
            if let Ok(mut guard) = state.lock() {
                guard.peers.retain(|_, p| now.saturating_sub(p.last_seen_secs) < 90);
            }
        }
    }
}

fn reply_register(state: &Arc<Mutex<ServerState>>, ip: &str, port: u16) {
    let info = {
        let Ok(guard) = state.lock() else { return };
        guard.config.self_info()
    };
    let Ok(body) = serde_json::to_vec(&info) else {
        return;
    };
    let addr: SocketAddr = match format!("{ip}:{port}").parse() {
        Ok(a) => a,
        Err(_) => return,
    };
    if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(800)) {
        let req = format!(
            "POST /api/localsend/v2/register HTTP/1.1\r\nHost: {ip}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(req.as_bytes());
        let _ = stream.write_all(&body);
    }
}

/// Push a local file directly to a discovered LocalSend v2 peer (iPhone/iPad/Mac).
pub fn send_file_to_peer(
    state: Arc<Mutex<ServerState>>,
    peer: Peer,
    file_path: PathBuf,
) -> Result<String, String> {
    let meta = fs::metadata(&file_path).map_err(|e| format!("{e}"))?;
    let size = meta.len();
    let name = file_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file.bin")
        .to_string();
    let file_id = format!("f1-{}", unix_secs());

    let self_info = {
        let g = state.lock().map_err(|_| "lock poisoned")?;
        g.config.self_info()
    };

    let mut files = HashMap::new();
    files.insert(
        file_id.clone(),
        FileMeta {
            id: file_id.clone(),
            file_name: name.clone(),
            size,
            file_type: guess_mime(&name).to_string(),
            sha256: None,
            preview: None,
        },
    );

    let prep_body = serde_json::to_vec(&PrepareUploadRequest {
        info: self_info,
        files,
    })
    .map_err(|e| e.to_string())?;

    let addr: SocketAddr = format!("{}:{}", peer.ip, peer.info.port)
        .parse()
        .map_err(|e| format!("bad peer addr: {e}"))?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("connect failed: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));

    let req = format!(
        "POST /api/localsend/v2/prepare-upload HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        peer.ip, peer.info.port, prep_body.len()
    );
    stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    stream.write_all(&prep_body).map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    let (status, resp_body) = read_simple_http_response(&mut stream)?;
    if status != 200 {
        return Err(format!("Peer declined or returned HTTP {status}"));
    }
    let prep: PrepareUploadResponse =
        serde_json::from_slice(&resp_body).map_err(|e| format!("bad prepare response: {e}"))?;
    let token = prep
        .files
        .get(&file_id)
        .ok_or_else(|| "missing upload token".to_string())?;

    // Stream file bytes
    let mut up = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("upload connect failed: {e}"))?;
    let hdr = format!(
        "POST /api/localsend/v2/upload?sessionId={}&fileId={}&token={} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        prep.session_id, file_id, token, peer.ip, peer.info.port, size
    );
    up.write_all(hdr.as_bytes()).map_err(|e| e.to_string())?;

    let mut f = File::open(&file_path).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64 * 1024];
    let mut sent = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        up.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        sent += n as u64;
        if let Ok(mut g) = state.lock() {
            g.active_progress = Some((name.clone(), sent, size));
        }
    }
    let _ = up.flush();

    if let Ok(mut g) = state.lock() {
        g.active_progress = None;
        g.history.insert(
            0,
            HistoryItem {
                name: name.clone(),
                path: file_path,
                sender: format!("-> {}", peer.info.alias),
                size,
                outbound: true,
            },
        );
        g.status_line = format!("Sent '{name}' to {}", peer.info.alias);
    }

    Ok(format!("Sent {name} ({}) to {}", human_size(size), peer.info.alias))
}

fn read_simple_http_response(stream: &mut TcpStream) -> Result<(u16, Vec<u8>), String> {
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response".to_string())?;
    let hdr = String::from_utf8_lossy(&raw[..split]);
    let status = hdr
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(500);
    Ok((status, raw[split + 4..].to_vec()))
}

fn handle_http(stream: TcpStream, state: Arc<Mutex<ServerState>>) -> std::io::Result<()> {
    let peer_ip = stream
        .peer_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "unknown".into());
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));

    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let target = parts[1];
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query_map = parse_query(query);

    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }

    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => {
            write_response(reader.get_mut(), 200, "text/html; charset=utf-8", WEB_HTML.as_bytes())
        }
        ("GET", "/api/localsend/v2/info") => {
            let info = state.lock().unwrap().config.self_info();
            let body = serde_json::to_vec(&info).unwrap_or_default();
            write_response(reader.get_mut(), 200, "application/json", &body)
        }
        ("POST", "/api/localsend/v2/register") => {
            let body = read_body(&mut reader, content_length.min(64 * 1024))?;
            if let Ok(peer_info) = serde_json::from_slice::<DeviceInfo>(&body) {
                let mut g = state.lock().unwrap();
                if peer_info.fingerprint != g.config.fingerprint {
                    g.peers.insert(
                        peer_info.fingerprint.clone(),
                        Peer {
                            info: peer_info,
                            ip: peer_ip,
                            last_seen_secs: unix_secs(),
                        },
                    );
                }
            }
            let info = state.lock().unwrap().config.self_info();
            let resp = serde_json::to_vec(&info).unwrap_or_default();
            write_response(reader.get_mut(), 200, "application/json", &resp)
        }
        ("POST", "/api/localsend/v2/prepare-upload") => {
            let body = read_body(&mut reader, content_length.min(2 * 1024 * 1024))?;
            let Ok(req) = serde_json::from_slice::<PrepareUploadRequest>(&body) else {
                return write_response(reader.get_mut(), 400, "application/json", br#"{"error":"bad json"}"#);
            };
            let files_vec: Vec<FileMeta> = req.files.values().cloned().collect();
            let total_bytes: u64 = files_vec.iter().map(|f| f.size).sum();
            let sender_alias = req.info.alias.clone();
            let sender_model = req
                .info
                .device_model
                .clone()
                .unwrap_or_else(|| "Apple / LAN Device".into());

            let (session_id, auto_accept, rx) = {
                let mut g = state.lock().unwrap();
                let sid = g.next_id("sess");
                let auto = g.config.auto_accept;
                if auto {
                    (sid, true, None)
                } else {
                    let (tx, rx) = std::sync::mpsc::channel::<bool>();
                    g.pending_offer = Some(PendingOffer {
                        _session_id: sid.clone(),
                        sender_alias: sender_alias.clone(),
                        sender_model,
                        sender_ip: peer_ip.clone(),
                        files: files_vec,
                        total_bytes,
                    });
                    g.decision_tx = Some(tx);
                    notify(
                        g.config.notify_desktop,
                        "Incoming arch-drop",
                        &format!("{sender_alias} wants to send {}", human_size(total_bytes)),
                    );
                    (sid, false, Some(rx))
                }
            };

            let accepted = if auto_accept {
                true
            } else {
                rx.unwrap()
                    .recv_timeout(Duration::from_secs(60))
                    .unwrap_or(false)
            };

            let mut g = state.lock().unwrap();
            g.pending_offer = None;
            g.decision_tx = None;

            if !accepted {
                return write_response(reader.get_mut(), 403, "application/json", br#"{"error":"rejected"}"#);
            }

            let mut tokens = HashMap::new();
            let mut session_files = HashMap::new();
            for (fid, meta) in req.files {
                let tok = g.next_id("tok");
                tokens.insert(fid.clone(), tok.clone());
                session_files.insert(fid, (meta, tok));
            }
            g.sessions.insert(
                session_id.clone(),
                UploadSession {
                    sender_alias,
                    files: session_files,
                },
            );
            let resp = serde_json::to_vec(&PrepareUploadResponse {
                session_id,
                files: tokens,
            })
            .unwrap_or_default();
            drop(g);
            write_response(reader.get_mut(), 200, "application/json", &resp)
        }
        ("POST", "/api/localsend/v2/upload") => {
            let sid = query_map.get("sessionId").cloned().unwrap_or_default();
            let fid = query_map.get("fileId").cloned().unwrap_or_default();
            let tok = query_map.get("token").cloned().unwrap_or_default();

            let (save_dir, notify_on, sender_alias, filename) = {
                let g = state.lock().unwrap();
                let Some(sess) = g.sessions.get(&sid) else {
                    return write_response(reader.get_mut(), 403, "text/plain", b"invalid session");
                };
                let Some((meta, expected_tok)) = sess.files.get(&fid) else {
                    return write_response(reader.get_mut(), 403, "text/plain", b"invalid fileId");
                };
                if *expected_tok != tok {
                    return write_response(reader.get_mut(), 403, "text/plain", b"invalid token");
                }
                (
                    g.config.save_dir.clone(),
                    g.config.notify_desktop,
                    sess.sender_alias.clone(),
                    meta.file_name.clone(),
                )
            };

            let save_path = unique_save_path(&save_dir, &filename);
            let written = stream_to_file(&mut reader, content_length, &save_path, &filename, &state)?;
            {
                let mut g = state.lock().unwrap();
                g.active_progress = None;
                g.history.insert(
                    0,
                    HistoryItem {
                        name: save_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&filename)
                            .to_string(),
                        path: save_path.clone(),
                        sender: sender_alias.clone(),
                        size: written,
                        outbound: false,
                    },
                );
                g.status_line = format!("Received '{filename}' from {sender_alias}");
            }
            notify(
                notify_on,
                "arch-drop Received",
                &format!("{filename} ({}) from {sender_alias}", human_size(written)),
            );
            write_response(reader.get_mut(), 200, "application/json", br#"{"ok":true}"#)
        }
        ("POST", "/api/localsend/v2/cancel") => {
            if let Some(sid) = query_map.get("sessionId") {
                let mut g = state.lock().unwrap();
                g.sessions.remove(sid);
                g.pending_offer = None;
                g.decision_tx = None;
            }
            write_response(reader.get_mut(), 200, "application/json", br#"{"ok":true}"#)
        }
        // Zero-install Safari Web Portal & iOS Share Sheet Shortcut endpoint!
        ("POST", "/api/quick-drop") | ("POST", "/drop") => {
            let raw_name = query_map
                .get("name")
                .map(|s| percent_decode(s))
                .unwrap_or_else(|| format!("airdrop_{}.bin", unix_secs()));
            let (save_dir, notify_on) = {
                let g = state.lock().unwrap();
                (g.config.save_dir.clone(), g.config.notify_desktop)
            };
            let _ = fs::create_dir_all(&save_dir);
            let save_path = unique_save_path(&save_dir, &raw_name);
            let written = stream_to_file(&mut reader, content_length, &save_path, &raw_name, &state)?;
            let display_name = save_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&raw_name)
                .to_string();
            {
                let mut g = state.lock().unwrap();
                g.active_progress = None;
                g.history.insert(
                    0,
                    HistoryItem {
                        name: display_name.clone(),
                        path: save_path,
                        sender: format!("Safari ({peer_ip})"),
                        size: written,
                        outbound: false,
                    },
                );
                g.status_line = format!("Dropped '{display_name}' via Web Portal");
            }
            notify(
                notify_on,
                "arch-drop Received",
                &format!("{display_name} ({}) via Web Drop", human_size(written)),
            );
            write_response(reader.get_mut(), 200, "application/json", br#"{"ok":true}"#)
        }
        ("GET", "/api/shared") => {
            let dtos: Vec<SharedItemDto> = {
                let g = state.lock().unwrap();
                g.shared
                    .iter()
                    .map(|s| SharedItemDto {
                        id: s.id.clone(),
                        name: s.name.clone(),
                        size: s.size,
                    })
                    .collect()
            };
            let body = serde_json::to_vec(&dtos).unwrap_or_default();
            write_response(reader.get_mut(), 200, "application/json", &body)
        }
        ("GET", p) if p.starts_with("/download/") => {
            let id = p.trim_start_matches("/download/");
            let found = state
                .lock()
                .unwrap()
                .shared
                .iter()
                .find(|s| s.id == id)
                .cloned();
            let Some(sf) = found else {
                return write_response(reader.get_mut(), 404, "text/plain", b"not found");
            };
            let Ok(mut f) = File::open(&sf.path) else {
                return write_response(reader.get_mut(), 404, "text/plain", b"file missing");
            };
            let stream = reader.get_mut();
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                sf.name.replace('"', "_"),
                sf.size
            );
            stream.write_all(hdr.as_bytes())?;
            let _ = std::io::copy(&mut f, stream);
            stream.flush()
        }
        _ => write_response(reader.get_mut(), 404, "text/plain", b"Not Found"),
    }
}

fn stream_to_file(
    reader: &mut BufReader<TcpStream>,
    len: usize,
    path: &Path,
    label: &str,
    state: &Arc<Mutex<ServerState>>,
) -> std::io::Result<u64> {
    let mut out = File::create(path)?;
    let mut rem = len;
    let mut done = 0u64;
    let mut buf = [0u8; 64 * 1024];
    while rem > 0 {
        let want = rem.min(buf.len());
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        rem -= n;
        done += n as u64;
        if let Ok(mut g) = state.lock() {
            g.active_progress = Some((label.to_string(), done, len as u64));
        }
    }
    out.flush()?;
    Ok(done)
}

fn read_body(reader: &mut BufReader<TcpStream>, len: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(buf)
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let hdr = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(hdr.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_string(), v.to_string());
        }
    }
    map
}

fn guess_mime(name: &str) -> &'static str {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp4" | "mov" => "video/mp4",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain",
        _ => "application/octet-stream",
    }
}

fn notify(enabled: bool, title: &str, body: &str) {
    if !enabled {
        return;
    }
    let _ = Command::new("notify-send").args([title, body]).spawn();
}
