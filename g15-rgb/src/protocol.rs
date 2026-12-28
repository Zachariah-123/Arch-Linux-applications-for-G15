use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

/// Known Alienware / Dell G-Series AW-ELC USB IDs.
pub const SUPPORTED_PIDS: &[(u16, u16, &str)] = &[
    (0x187c, 0x0551, "Alienware AW-ELC (Dell G15 5530 / APIv4)"),
    (0x187c, 0x0550, "Alienware AW-ELC (Dell G15 5515/5520/5525 / APIv4)"),
];

/// Linux x86_64 ioctl number: _IOC(_IOC_WRITE|_IOC_READ, 'H', 0x0B, 34)
const HIDIOCSOUTPUT_34: u64 = 0xC022_480B;
const PACKET_LEN: usize = 34; // 1 byte report ID (0x00) + 33 bytes payload

extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0 };

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn from_hex(s: &str) -> Result<Self> {
        let clean = s.trim().trim_start_matches('#');
        if clean.len() != 6 {
            return Err(anyhow!("expected 6-digit hex color like #22d3ee, got '{s}'"));
        }
        let r = u8::from_str_radix(&clean[0..2], 16)?;
        let g = u8::from_str_radix(&clean[2..4], 16)?;
        let b = u8::from_str_radix(&clean[4..6], 16)?;
        Ok(Self { r, g, b })
    }

    pub fn to_color32(self) -> egui::Color32 {
        egui::Color32::from_rgb(self.r, self.g, self.b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EffectMode {
    #[default]
    Static,
    Breathing,
    Pulse,
    Spectrum,
    Rainbow,
    Morph,
    Off,
}

impl EffectMode {
    pub fn label(self) -> &'static str {
        match self {
            EffectMode::Static => "Static",
            EffectMode::Breathing => "Breathing",
            EffectMode::Pulse => "Pulse",
            EffectMode::Spectrum => "Spectrum",
            EffectMode::Rainbow => "Rainbow",
            EffectMode::Morph => "Dual Morph",
            EffectMode::Off => "Off",
        }
    }

    pub fn all() -> [EffectMode; 7] {
        [
            EffectMode::Static,
            EffectMode::Breathing,
            EffectMode::Pulse,
            EffectMode::Spectrum,
            EffectMode::Rainbow,
            EffectMode::Morph,
            EffectMode::Off,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ZoneScheme {
    /// Standard APIv4 4-zone indices: 0, 1, 2, 3
    #[default]
    Standard,
    /// Offset firmware variant used on some Dell G15 5530 revisions: 0x10..=0x13
    Offset10,
}

impl ZoneScheme {
    pub fn ids(self) -> [u8; 4] {
        match self {
            ZoneScheme::Standard => [0, 1, 2, 3],
            ZoneScheme::Offset10 => [0x10, 0x11, 0x12, 0x13],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ZoneScheme::Standard => "Standard [0, 1, 2, 3]",
            ZoneScheme::Offset10 => "Offset [0x10..0x13]",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub path: PathBuf,
    pub vid: u16,
    pub pid: u16,
    pub name: String,
    pub description: String,
    pub writable: bool,
}

pub fn discover_device() -> Option<DeviceInfo> {
    let entries = fs::read_dir("/sys/class/hidraw").ok()?;
    let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();

    for dir in dirs {
        let uevent = fs::read_to_string(dir.join("device/uevent")).ok()?;
        let mut vid = None;
        let mut pid = None;
        let mut name = String::new();

        for line in uevent.lines() {
            if let Some(rest) = line.strip_prefix("HID_ID=") {
                // Format: 0003:0000187C:00000551
                let parts: Vec<&str> = rest.split(':').collect();
                if parts.len() == 3 {
                    vid = u16::from_str_radix(parts[1].trim_start_matches('0').max_len_1(), 16)
                        .or_else(|_| u16::from_str_radix(parts[1], 16))
                        .ok();
                    pid = u16::from_str_radix(parts[2].trim_start_matches('0').max_len_1(), 16)
                        .or_else(|_| u16::from_str_radix(parts[2], 16))
                        .ok();
                }
            } else if let Some(rest) = line.strip_prefix("HID_NAME=") {
                name = rest.trim().to_string();
            }
        }

        if let (Some(v), Some(p)) = (vid, pid) {
            if let Some((_, _, desc)) = SUPPORTED_PIDS.iter().find(|(sv, sp, _)| *sv == v && *sp == p)
            {
                let dev_name = dir.file_name()?.to_string_lossy().into_owned();
                let path = PathBuf::from("/dev").join(dev_name);
                let writable = OpenOptions::new().read(true).write(true).open(&path).is_ok();
                return Some(DeviceInfo {
                    path,
                    vid: v,
                    pid: p,
                    name,
                    description: (*desc).to_string(),
                    writable,
                });
            }
        }
    }
    None
}

trait StrExt {
    fn max_len_1(&self) -> &str;
}
impl StrExt for str {
    fn max_len_1(&self) -> &str {
        if self.is_empty() { "0" } else { self }
    }
}

pub struct AwElcController {
    file: File,
    pub info: DeviceInfo,
    pub use_ioctl: bool,
}

impl AwElcController {
    pub fn open(info: DeviceInfo, use_ioctl: bool) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&info.path)
            .with_context(|| {
                format!(
                    "cannot open {} (install udev rule or run with sudo)",
                    info.path.display()
                )
            })?;
        Ok(Self {
            file,
            info,
            use_ioctl,
        })
    }

    /// Send a 34-byte APIv4 report: buf[0]=0x00 (report ID), buf[1]=0x03 (preamble), buf[2..34]=payload.
    fn send_packet(&mut self, mut buf: [u8; PACKET_LEN]) -> Result<()> {
        buf[0] = 0x00;
        if self.use_ioctl {
            let ret = unsafe { ioctl(self.file.as_raw_fd(), HIDIOCSOUTPUT_34, buf.as_mut_ptr()) };
            if ret >= 0 {
                thread::sleep(Duration::from_millis(8));
                return Ok(());
            }
            // Fall back cleanly to standard hidraw write if ioctl is unsupported
        }
        self.file
            .write_all(&buf)
            .with_context(|| format!("failed writing report to {}", self.info.path.display()))?;
        thread::sleep(Duration::from_millis(8));
        Ok(())
    }

    /// COMMV4_control: action 1=start, 2=save, 3=play/apply, 4=remove.
    fn send_control(&mut self, action: u8) -> Result<()> {
        let mut buf = [0u8; PACKET_LEN];
        buf[1] = 0x03;
        buf[2] = 0x21;
        buf[3] = 0x00;
        buf[4] = action;
        buf[5] = 0xff;
        buf[6] = 0xff;
        self.send_packet(buf)
    }

    /// COMMV4_colorSel: select target zone IDs for the next colorSet actions.
    fn select_zones(&mut self, zones: &[u8]) -> Result<()> {
        let mut buf = [0u8; PACKET_LEN];
        buf[1] = 0x03;
        buf[2] = 0x23;
        buf[3] = 0x01; // loop
        buf[4] = 0x00;
        buf[5] = zones.len().min(26) as u8;
        for (i, z) in zones.iter().take(26).enumerate() {
            buf[6 + i] = *z;
        }
        self.send_packet(buf)
    }

    /// COMMV4_colorSet: attach up to 3 animation actions to the selected zones.
    /// Action tuple: (action_type, duration, opcode, tempo, rgb)
    fn set_actions(&mut self, actions: &[(u8, u8, u8, u8, Rgb)]) -> Result<()> {
        let mut buf = [0u8; PACKET_LEN];
        buf[1] = 0x03;
        buf[2] = 0x24;
        for (i, (atype, dur, op, tempo, c)) in actions.iter().take(3).enumerate() {
            let b = 3 + i * 8;
            buf[b] = *atype;
            buf[b + 1] = *dur;
            buf[b + 2] = *op;
            buf[b + 3] = 0x00;
            buf[b + 4] = *tempo;
            buf[b + 5] = c.r;
            buf[b + 6] = c.g;
            buf[b + 7] = c.b;
        }
        self.send_packet(buf)
    }

    /// COMMV4_turnOn / brightness. NOTE: AW-ELC firmware brightness is INVERTED (0=100% bright, 100=OFF).
    pub fn set_brightness(&mut self, pct: u8, zones: &[u8]) -> Result<()> {
        let dim = 100u8.saturating_sub(pct.min(100));
        let mut buf = [0u8; PACKET_LEN];
        buf[1] = 0x03;
        buf[2] = 0x26;
        buf[3] = dim;
        buf[4] = 0x00;
        buf[5] = zones.len().min(26) as u8;
        for (i, z) in zones.iter().take(26).enumerate() {
            buf[6 + i] = *z;
        }
        self.send_packet(buf)
    }

    /// Apply complete 4-zone effect + brightness atomically via APIv4 sequence.
    pub fn apply(
        &mut self,
        mode: EffectMode,
        zones_colors: [Rgb; 4],
        secondary: Rgb,
        brightness: u8,
        speed: u8, // 1 (slow) ..= 100 (fast)
        scheme: ZoneScheme,
    ) -> Result<()> {
        let zone_ids = scheme.ids();
        // Map UI speed (1..=100) to AW-ELC tempo (220=slow .. 20=fast)
        let tempo = (220u16.saturating_sub(speed.clamp(1, 100) as u16 * 2)).clamp(20, 220) as u8;

        // Start clean transaction
        self.send_control(4)?;
        self.send_control(1)?;

        match mode {
            EffectMode::Off => {
                for id in zone_ids {
                    self.select_zones(&[id])?;
                    self.set_actions(&[(0, 0x07, 0xd0, 0xfa, Rgb::BLACK)])?;
                }
                self.send_control(3)?;
                self.set_brightness(0, &zone_ids)?;
                return Ok(());
            }
            EffectMode::Static => {
                for (id, col) in zone_ids.iter().zip(zones_colors.iter()) {
                    self.select_zones(&[*id])?;
                    self.set_actions(&[(0, 0x07, 0xd0, 0xfa, *col)])?;
                }
            }
            EffectMode::Breathing => {
                for (id, col) in zone_ids.iter().zip(zones_colors.iter()) {
                    self.select_zones(&[*id])?;
                    self.set_actions(&[
                        (2, 0x07, 0xcf, tempo, *col),
                        (2, 0x07, 0xcf, tempo, Rgb::BLACK),
                    ])?;
                }
            }
            EffectMode::Pulse => {
                for (id, col) in zone_ids.iter().zip(zones_colors.iter()) {
                    self.select_zones(&[*id])?;
                    self.set_actions(&[(1, 0x07, 0xdc, tempo, *col)])?;
                }
            }
            EffectMode::Spectrum => {
                self.select_zones(&zone_ids)?;
                self.set_actions(&[(2, 0x07, 0x82, tempo, zones_colors[0])])?;
            }
            EffectMode::Rainbow => {
                let stops = [
                    Rgb::new(255, 0, 80),
                    Rgb::new(255, 180, 0),
                    Rgb::new(0, 230, 140),
                    Rgb::new(60, 110, 255),
                ];
                for (i, id) in zone_ids.iter().enumerate() {
                    let a = stops[i % 4];
                    let b = stops[(i + 1) % 4];
                    let c = stops[(i + 2) % 4];
                    self.select_zones(&[*id])?;
                    self.set_actions(&[
                        (2, 0x07, 0xac, tempo, a),
                        (2, 0x07, 0xac, tempo, b),
                        (2, 0x07, 0xac, tempo, c),
                    ])?;
                }
            }
            EffectMode::Morph => {
                for (id, col) in zone_ids.iter().zip(zones_colors.iter()) {
                    self.select_zones(&[*id])?;
                    self.set_actions(&[
                        (2, 0x07, 0xcf, tempo, *col),
                        (2, 0x07, 0xcf, tempo, secondary),
                    ])?;
                }
            }
        }

        // Finish & play
        self.send_control(3)?;
        // Set hardware brightness (0x26 inverted)
        self.set_brightness(brightness, &zone_ids)?;
        Ok(())
    }

    /// Briefly flash a single zone ID bright cyan so users can verify exact firmware mapping.
    pub fn probe_zone(&mut self, zone_id: u8, color: Rgb) -> Result<()> {
        self.send_control(4)?;
        self.send_control(1)?;
        self.select_zones(&[zone_id])?;
        self.set_actions(&[(0, 0x07, 0xd0, 0xfa, color)])?;
        self.send_control(3)?;
        self.set_brightness(100, &[zone_id])?;
        Ok(())
    }
}

/// Optional read-only check of Dell's ACPI keyboard backlight level (0..2).
pub fn read_dell_kbd_brightness() -> Option<(u8, u8)> {
    let base = Path::new("/sys/class/leds/dell::kbd_backlight");
    let cur = fs::read_to_string(base.join("brightness")).ok()?.trim().parse::<u8>().ok()?;
    let max = fs::read_to_string(base.join("max_brightness")).ok()?.trim().parse::<u8>().ok()?;
    Some((cur, max))
}
