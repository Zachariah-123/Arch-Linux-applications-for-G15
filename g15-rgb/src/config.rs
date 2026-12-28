use crate::protocol::{EffectMode, Rgb, ZoneScheme};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbPreset {
    pub name: String,
    pub builtin: bool,
    pub mode: EffectMode,
    pub zones: [Rgb; 4],
    pub secondary: Rgb,
    pub brightness: u8,
    pub speed: u8,
}

impl RgbPreset {
    pub fn builtins() -> Vec<Self> {
        vec![
            Self {
                name: "Cyberpunk".into(),
                builtin: true,
                mode: EffectMode::Static,
                zones: [
                    Rgb::new(0, 229, 255),
                    Rgb::new(140, 82, 255),
                    Rgb::new(255, 0, 170),
                    Rgb::new(0, 210, 255),
                ],
                secondary: Rgb::new(255, 0, 170),
                brightness: 100,
                speed: 55,
            },
            Self {
                name: "G-Mode Red".into(),
                builtin: true,
                mode: EffectMode::Pulse,
                zones: [Rgb::new(255, 24, 38); 4],
                secondary: Rgb::new(120, 0, 12),
                brightness: 100,
                speed: 60,
            },
            Self {
                name: "Ocean".into(),
                builtin: true,
                mode: EffectMode::Static,
                zones: [
                    Rgb::new(0, 119, 255),
                    Rgb::new(0, 180, 255),
                    Rgb::new(0, 220, 210),
                    Rgb::new(20, 255, 200),
                ],
                secondary: Rgb::new(0, 220, 210),
                brightness: 90,
                speed: 40,
            },
            Self {
                name: "Emerald".into(),
                builtin: true,
                mode: EffectMode::Breathing,
                zones: [
                    Rgb::new(16, 185, 129),
                    Rgb::new(52, 211, 153),
                    Rgb::new(16, 185, 129),
                    Rgb::new(5, 150, 105),
                ],
                secondary: Rgb::new(0, 80, 40),
                brightness: 85,
                speed: 35,
            },
            Self {
                name: "Sunset".into(),
                builtin: true,
                mode: EffectMode::Static,
                zones: [
                    Rgb::new(255, 200, 0),
                    Rgb::new(255, 115, 0),
                    Rgb::new(255, 45, 95),
                    Rgb::new(145, 50, 255),
                ],
                secondary: Rgb::new(255, 45, 95),
                brightness: 95,
                speed: 45,
            },
            Self {
                name: "Stealth White".into(),
                builtin: true,
                mode: EffectMode::Static,
                zones: [Rgb::new(220, 232, 255); 4],
                secondary: Rgb::new(220, 232, 255),
                brightness: 65,
                speed: 50,
            },
            Self {
                name: "Rainbow".into(),
                builtin: true,
                mode: EffectMode::Rainbow,
                zones: [
                    Rgb::new(255, 0, 80),
                    Rgb::new(255, 185, 0),
                    Rgb::new(0, 230, 140),
                    Rgb::new(60, 110, 255),
                ],
                secondary: Rgb::new(60, 110, 255),
                brightness: 100,
                speed: 55,
            },
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RgbConfig {
    pub mode: EffectMode,
    pub zones: [Rgb; 4],
    pub secondary: Rgb,
    pub link_zones: bool,
    pub brightness: u8,
    pub speed: u8,
    pub scheme: ZoneScheme,
    pub use_ioctl: bool,
    pub active_preset: Option<String>,
    pub presets: Vec<RgbPreset>,
}

impl Default for RgbConfig {
    fn default() -> Self {
        let first = &RgbPreset::builtins()[0];
        Self {
            mode: first.mode,
            zones: first.zones,
            secondary: first.secondary,
            link_zones: false,
            brightness: first.brightness,
            speed: first.speed,
            scheme: ZoneScheme::Standard,
            use_ioctl: true,
            active_preset: Some(first.name.clone()),
            presets: RgbPreset::builtins(),
        }
    }
}

impl RgbConfig {
    pub fn path() -> PathBuf {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        home.join(".config").join("g15-rgb").join("config.toml")
    }

    pub fn load() -> Self {
        let p = Self::path();
        if let Ok(text) = fs::read_to_string(p) {
            if let Ok(mut cfg) = toml::from_str::<Self>(&text) {
                cfg.brightness = cfg.brightness.min(100);
                cfg.speed = cfg.speed.clamp(1, 100);
                if cfg.presets.is_empty() {
                    cfg.presets = RgbPreset::builtins();
                }
                return cfg;
            }
        }
        Self::default()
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
}
