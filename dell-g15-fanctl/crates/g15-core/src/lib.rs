pub mod config;
pub mod curve;
pub mod hw;
pub mod protocol;

pub use config::{ControlMode, DaemonConfig, Preset};
pub use curve::{CurvePoint, CurveState, FanCurve, TempSource};
pub use hw::{
    DiagnosticsInfo, FanReading, HardwareController, HardwareSnapshot, MockHardware,
    NvidiaInfo, SensorCategory, SensorReading, SysfsHardware,
};
pub use protocol::{
    DaemonStatus, FanStatus, Request, Response, DEFAULT_SOCKET_PATH,
};

pub const APP_NAME: &str = "G15 Thermal Studio";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_CONFIG_PATH: &str = "/etc/g15-fand/config.toml";
