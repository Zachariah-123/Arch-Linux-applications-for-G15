use crate::config::{ControlMode, DaemonConfig, Preset};
use crate::curve::FanCurve;
use crate::hw::{DiagnosticsInfo, NvidiaInfo, SensorReading};
use serde::{Deserialize, Serialize};

pub const DEFAULT_SOCKET_PATH: &str = "/run/g15-fand/control.sock";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FanStatus {
    pub index: usize,
    pub label: String,
    pub rpm: u32,
    pub min_rpm: u32,
    pub max_rpm: u32,
    pub target_pct: f32,
    pub raw_boost: u8,
    pub applied_boost: u8,
    pub temp_c: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub version: String,
    pub backend_name: String,
    pub uptime_secs: u64,
    pub mode: ControlMode,
    pub safety_active: bool,
    pub safety_reason: Option<String>,
    pub active_profile: String,
    pub available_profiles: Vec<String>,
    pub secondary_profile: Option<String>,
    pub secondary_choices: Vec<String>,
    pub active_preset: Option<String>,
    pub link_fans: bool,
    pub manual_cpu_pct: u8,
    pub manual_gpu_pct: u8,
    pub boost_max: u8,
    pub fans: Vec<FanStatus>,
    pub cpu_temp_c: f32,
    pub gpu_temp_c: f32,
    pub sensors: Vec<SensorReading>,
    pub nvidia: Option<NvidiaInfo>,
    pub config: DaemonConfig,
    pub diagnostics: DiagnosticsInfo,
    pub last_error: Option<String>,
    pub mock_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum Request {
    GetStatus,
    SetMode(ControlMode),
    SetProfile(String),
    SetManualBoost { cpu_pct: u8, gpu_pct: u8 },
    SetLinked(bool),
    SetCurves { cpu: FanCurve, gpu: FanCurve },
    ApplyPreset(String),
    SavePreset(Preset),
    DeletePreset(String),
    UpdateSettings(DaemonConfig),
    ToggleGMode,
    ResetToBios,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum Response {
    Status(Box<DaemonStatus>),
    Ok(String),
    Error(String),
}
