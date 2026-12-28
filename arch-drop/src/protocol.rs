use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_PORT: u16 = 53317;
pub const MULTICAST_ADDR: &str = "224.0.0.167";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub alias: String,
    pub version: String,
    #[serde(default)]
    pub device_model: Option<String>,
    #[serde(default)]
    pub device_type: Option<String>,
    pub fingerprint: String,
    pub port: u16,
    #[serde(default = "default_proto")]
    pub protocol: String,
    #[serde(default)]
    pub download: bool,
    #[serde(default)]
    pub announcement: Option<bool>,
}

fn default_proto() -> String {
    "http".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMeta {
    pub id: String,
    pub file_name: String,
    pub size: u64,
    #[serde(default)]
    pub file_type: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub preview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadRequest {
    pub info: DeviceInfo,
    pub files: HashMap<String, FileMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadResponse {
    pub session_id: String,
    pub files: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct Peer {
    pub info: DeviceInfo,
    pub ip: String,
    pub last_seen_secs: u64,
}

#[derive(Debug, Clone)]
pub struct PendingOffer {
    pub _session_id: String,
    pub sender_alias: String,
    pub sender_model: String,
    pub sender_ip: String,
    pub files: Vec<FileMeta>,
    pub total_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct HistoryItem {
    pub name: String,
    pub path: PathBuf,
    pub sender: String,
    pub size: u64,
    pub outbound: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SharedItemDto {
    pub id: String,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct SharedFile {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DropConfig {
    pub alias: String,
    pub port: u16,
    pub save_dir: PathBuf,
    pub auto_accept: bool,
    pub notify_desktop: bool,
    pub fingerprint: String,
}

impl Default for DropConfig {
    fn default() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let fp = format!(
            "arch-drop-{}-{}",
            std::process::id(),
            unix_secs() % 1_000_000
        );
        Self {
            alias: "Arch Linux".to_string(),
            port: DEFAULT_PORT,
            save_dir: home.join("Downloads").join("Arch-Drop"),
            auto_accept: false,
            notify_desktop: true,
            fingerprint: fp,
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
        if let Ok(text) = fs::read_to_string(p) {
            if let Ok(cfg) = toml::from_str::<Self>(&text) {
                return cfg;
            }
        }
        let cfg = Self::default();
        cfg.save();
        cfg
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(body) = toml::to_string_pretty(self) {
            let _ = fs::write(p, body);
        }
    }

    pub fn self_info(&self) -> DeviceInfo {
        DeviceInfo {
            alias: self.alias.clone(),
            version: "2.1".to_string(),
            device_model: Some("Dell G15 5530".to_string()),
            device_type: Some("desktop".to_string()),
            fingerprint: self.fingerprint.clone(),
            port: self.port,
            protocol: "http".to_string(),
            download: true,
            announcement: None,
        }
    }
}

pub fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Detect the laptop's active LAN IPv4 address (falls back to 127.0.0.1 if offline).
pub fn detect_lan_ip() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("192.168.1.1:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.starts_with("127.") {
                    return ip;
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

pub fn sanitize_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("drop.bin");
    let cleaned: String = base
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | '\0' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    if cleaned.trim().is_empty() {
        "drop.bin".to_string()
    } else {
        cleaned.trim().to_string()
    }
}

pub fn unique_save_path(dir: &Path, filename: &str) -> PathBuf {
    let safe = sanitize_filename(filename);
    let candidate = dir.join(&safe);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(&safe);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("drop");
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    for i in 1..10_000 {
        let name = if ext.is_empty() {
            format!("{stem}_{i}")
        } else {
            format!("{stem}_{i}.{ext}")
        };
        let next = dir.join(name);
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem}_{}", unix_secs()))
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

pub fn percent_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
