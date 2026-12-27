use crate::curve::{FanCurve, TempSource};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    /// BIOS firmware controls fans automatically (fan*_boost = 0).
    #[default]
    Auto,
    /// Fixed user-specified manual boost percentage per fan.
    Manual,
    /// Daemon runs custom temperature-to-fan curves continuously.
    Curve,
}

impl ControlMode {
    pub fn label(self) -> &'static str {
        match self {
            ControlMode::Auto => "BIOS Auto",
            ControlMode::Manual => "Manual",
            ControlMode::Curve => "Custom Curve",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub description: String,
    pub builtin: bool,
    pub profile: Option<String>,
    pub cpu_curve: FanCurve,
    pub gpu_curve: FanCurve,
}

impl Preset {
    pub fn builtins() -> Vec<Preset> {
        vec![
            Preset {
                name: "Silent".to_string(),
                description: "Near-silent fans for browsing, coding, and battery use.".to_string(),
                builtin: true,
                profile: Some("quiet".to_string()),
                cpu_curve: FanCurve::silent(TempSource::Cpu),
                gpu_curve: FanCurve::silent(TempSource::Gpu),
            },
            Preset {
                name: "Balanced".to_string(),
                description: "Smooth everyday cooling before the chassis gets warm.".to_string(),
                builtin: true,
                profile: Some("balanced".to_string()),
                cpu_curve: FanCurve::balanced(TempSource::Cpu),
                gpu_curve: FanCurve::balanced(TempSource::Gpu),
            },
            Preset {
                name: "Gaming".to_string(),
                description: "Proactive aggressive curve to prevent thermal throttling.".to_string(),
                builtin: true,
                profile: Some("performance".to_string()),
                cpu_curve: FanCurve::gaming(TempSource::MaxCpuGpu),
                gpu_curve: FanCurve::gaming(TempSource::Gpu),
            },
            Preset {
                name: "Max Cool".to_string(),
                description: "Full 100% fan boost on both CPU & GPU fans.".to_string(),
                builtin: true,
                profile: Some("performance".to_string()),
                cpu_curve: FanCurve::max_cool(TempSource::MaxCpuGpu),
                gpu_curve: FanCurve::max_cool(TempSource::MaxCpuGpu),
            },
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonConfig {
    pub mode: ControlMode,
    pub active_profile: String,
    pub active_preset: Option<String>,
    pub manual_cpu_pct: u8,
    pub manual_gpu_pct: u8,
    pub link_fans: bool,
    pub cpu_curve: FanCurve,
    pub gpu_curve: FanCurve,
    pub presets: Vec<Preset>,

    /// Hardware boost scale ceiling for alienware_wmi fan*_boost (upstream kernel ABI is 255).
    pub boost_max: u8,
    /// Control loop poll interval in milliseconds.
    pub poll_interval_ms: u64,
    /// Re-apply boost periodically in case BIOS firmware resets it (seconds, 0 = disabled).
    pub reapply_interval_secs: u64,
    /// Switch to "custom" platform profile automatically when entering Manual/Curve mode if available.
    pub use_custom_profile_for_override: bool,
    /// Platform profile to restore on clean daemon shutdown.
    pub shutdown_profile: String,

    /// Emergency thermal override: force 100% fans if CPU >= threshold.
    pub safety_override_enabled: bool,
    pub cpu_emergency_temp_c: f32,
    pub gpu_emergency_temp_c: f32,
    pub safety_release_margin_c: f32,

    /// Poll nvidia-smi for RTX telemetry if installed.
    pub enable_nvidia_smi: bool,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            mode: ControlMode::Auto,
            active_profile: "balanced".to_string(),
            active_preset: Some("Balanced".to_string()),
            manual_cpu_pct: 50,
            manual_gpu_pct: 50,
            link_fans: false,
            cpu_curve: FanCurve::balanced(TempSource::Cpu),
            gpu_curve: FanCurve::balanced(TempSource::Gpu),
            presets: Preset::builtins(),
            boost_max: 255,
            poll_interval_ms: 1000,
            reapply_interval_secs: 15,
            use_custom_profile_for_override: false,
            shutdown_profile: "balanced".to_string(),
            safety_override_enabled: true,
            cpu_emergency_temp_c: 95.0,
            gpu_emergency_temp_c: 88.0,
            safety_release_margin_c: 5.0,
            enable_nvidia_smi: true,
        }
    }
}

impl DaemonConfig {
    pub fn sanitize(&mut self) {
        self.manual_cpu_pct = self.manual_cpu_pct.min(100);
        self.manual_gpu_pct = self.manual_gpu_pct.min(100);
        self.boost_max = if self.boost_max == 0 {
            255
        } else {
            self.boost_max
        };
        self.poll_interval_ms = self.poll_interval_ms.clamp(250, 10_000);
        self.reapply_interval_secs = self.reapply_interval_secs.min(300);
        self.cpu_emergency_temp_c = self.cpu_emergency_temp_c.clamp(70.0, 105.0);
        self.gpu_emergency_temp_c = self.gpu_emergency_temp_c.clamp(65.0, 100.0);
        self.safety_release_margin_c = self.safety_release_margin_c.clamp(2.0, 20.0);
        self.cpu_curve.normalize();
        self.gpu_curve.normalize();
        if self.presets.is_empty() {
            self.presets = Preset::builtins();
        }
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let content = fs::read_to_string(path)
            .with_context(|| format!("failed to read config {}", path.display()))?;
        let mut cfg: Self = toml::from_str(&content)
            .with_context(|| format!("failed to parse TOML config {}", path.display()))?;
        cfg.sanitize();
        Ok(cfg)
    }

    pub fn load_or_default(path: &Path) -> Self {
        match Self::load_from(path) {
            Ok(cfg) => cfg,
            Err(_) => {
                let mut cfg = Self::default();
                cfg.sanitize();
                cfg
            }
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create config dir {}", parent.display()))?;
        }
        let body = toml::to_string_pretty(self).context("failed to serialize config to TOML")?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, body)
            .with_context(|| format!("failed to write temp config {}", tmp.display()))?;
        fs::rename(&tmp, path)
            .with_context(|| format!("failed to atomically replace {}", path.display()))?;
        Ok(())
    }
}
