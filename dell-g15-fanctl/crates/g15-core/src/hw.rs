use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensorCategory {
    Cpu,
    Gpu,
    Memory,
    Storage,
    System,
    Wireless,
    Battery,
}

impl SensorCategory {
    pub fn label(self) -> &'static str {
        match self {
            SensorCategory::Cpu => "CPU",
            SensorCategory::Gpu => "GPU",
            SensorCategory::Memory => "Memory",
            SensorCategory::Storage => "Storage",
            SensorCategory::System => "System / Chassis",
            SensorCategory::Wireless => "Wireless",
            SensorCategory::Battery => "Battery",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensorReading {
    pub id: String,
    pub chip: String,
    pub label: String,
    pub temp_c: f32,
    pub max_c: Option<f32>,
    pub crit_c: Option<f32>,
    pub category: SensorCategory,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FanReading {
    pub index: usize,
    pub label: String,
    pub rpm: u32,
    pub min_rpm: u32,
    pub max_rpm: u32,
    pub raw_boost: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NvidiaInfo {
    pub name: String,
    pub temp_c: f32,
    pub utilization_pct: Option<f32>,
    pub power_w: Option<f32>,
    pub power_sane: bool,
    pub clock_graphics_mhz: Option<u32>,
    pub clock_mem_mhz: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiagnosticsInfo {
    pub product_name: String,
    pub bios_version: String,
    pub kernel_version: String,
    pub alienware_hwmon_path: Option<String>,
    pub platform_profile_path: Option<String>,
    pub dell_pc_profile_path: Option<String>,
    pub dell_smm_hwmon_path: Option<String>,
    pub dell_smm_pwm_note: String,
    pub dell_ddv_hwmon_path: Option<String>,
    pub writable_boost: bool,
    pub writable_profile: bool,
}

#[derive(Debug, Clone)]
pub struct HardwareSnapshot {
    pub fans: Vec<FanReading>,
    pub cpu_temp_c: f32,
    pub gpu_temp_c: f32,
    pub active_profile: String,
    pub available_profiles: Vec<String>,
    pub secondary_profile: Option<String>,
    pub secondary_choices: Vec<String>,
    pub sensors: Vec<SensorReading>,
    pub nvidia: Option<NvidiaInfo>,
}

pub trait HardwareController: Send {
    fn backend_name(&self) -> &str;
    fn is_mock(&self) -> bool {
        false
    }
    fn diagnostics(&self) -> DiagnosticsInfo;
    fn read_snapshot(&mut self, poll_nvidia: bool) -> Result<HardwareSnapshot>;
    fn set_fan_boost(&mut self, fan_index: usize, raw_boost: u8) -> Result<()>;
    fn set_platform_profile(&mut self, profile: &str) -> Result<()>;
}

pub struct SysfsHardware {
    alienware_hwmon: Option<PathBuf>,
    platform_profile_dir: Option<PathBuf>,
    legacy_profile_path: Option<PathBuf>,
    dell_pc_profile_dir: Option<PathBuf>,
    dell_smm_hwmon: Option<PathBuf>,
    dell_ddv_hwmon: Option<PathBuf>,
    diagnostics: DiagnosticsInfo,
    cached_nvidia: Option<NvidiaInfo>,
    nvidia_tick: u32,
}

impl SysfsHardware {
    pub fn discover() -> Self {
        let alienware_hwmon = find_hwmon_by_name("alienware_wmi");
        let dell_smm_hwmon = find_hwmon_by_name("dell_smm");
        let dell_ddv_hwmon = find_hwmon_by_name("dell_ddv");

        let platform_profile_dir = find_platform_profile_by_name("alienware-wmi")
            .or_else(|| find_platform_profile_by_name("alienware_wmi"));
        let dell_pc_profile_dir = find_platform_profile_by_name("dell-pc");

        let legacy_profile_path = {
            let p = PathBuf::from("/sys/firmware/acpi/platform_profile");
            if p.exists() { Some(p) } else { None }
        };

        let writable_boost = alienware_hwmon
            .as_ref()
            .map(|p| is_writable(&p.join("fan1_boost")))
            .unwrap_or(false);
        let writable_profile = platform_profile_dir
            .as_ref()
            .map(|p| is_writable(&p.join("profile")))
            .or_else(|| legacy_profile_path.as_ref().map(|p| is_writable(p)))
            .unwrap_or(false);

        let product_name = read_trimmed("/sys/class/dmi/id/product_name")
            .unwrap_or_else(|| "Unknown Dell System".to_string());
        let bios_version =
            read_trimmed("/sys/class/dmi/id/bios_version").unwrap_or_else(|| "unknown".to_string());
        let kernel_version =
            read_trimmed("/proc/sys/kernel/osrelease").unwrap_or_else(|| "unknown".to_string());

        let diagnostics = DiagnosticsInfo {
            product_name,
            bios_version,
            kernel_version,
            alienware_hwmon_path: alienware_hwmon.as_ref().map(|p| p.display().to_string()),
            platform_profile_path: platform_profile_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .or_else(|| legacy_profile_path.as_ref().map(|p| p.display().to_string())),
            dell_pc_profile_path: dell_pc_profile_dir.as_ref().map(|p| p.display().to_string()),
            dell_smm_hwmon_path: dell_smm_hwmon.as_ref().map(|p| p.display().to_string()),
            dell_smm_pwm_note: if dell_smm_hwmon.is_some() {
                "Detected for telemetry only. On Dell G15 5530, EC typically ignores dell_smm pwm* writes; alienware_wmi fan*_boost is used for real control.".to_string()
            } else {
                "dell_smm_hwmon not loaded.".to_string()
            },
            dell_ddv_hwmon_path: dell_ddv_hwmon.as_ref().map(|p| p.display().to_string()),
            writable_boost,
            writable_profile,
        };

        Self {
            alienware_hwmon,
            platform_profile_dir,
            legacy_profile_path,
            dell_pc_profile_dir,
            dell_smm_hwmon,
            dell_ddv_hwmon,
            diagnostics,
            cached_nvidia: None,
            nvidia_tick: 0,
        }
    }

    pub fn has_alienware_backend(&self) -> bool {
        self.alienware_hwmon.is_some()
    }

    fn read_fans(&self) -> Vec<FanReading> {
        let mut fans = Vec::new();
        if let Some(hw) = &self.alienware_hwmon {
            for idx in 1..=4 {
                let input = hw.join(format!("fan{idx}_input"));
                if !input.exists() {
                    continue;
                }
                let rpm = read_u32(&input).unwrap_or(0);
                let min_rpm = read_u32(&hw.join(format!("fan{idx}_min"))).unwrap_or(0);
                let max_rpm = read_u32(&hw.join(format!("fan{idx}_max"))).unwrap_or(4800);
                let raw_boost = read_u32(&hw.join(format!("fan{idx}_boost")))
                    .unwrap_or(0)
                    .min(255) as u8;
                let label = read_trimmed(hw.join(format!("fan{idx}_label"))).unwrap_or_else(|| {
                    match idx {
                        1 => "CPU Fan".to_string(),
                        2 => "GPU Fan".to_string(),
                        _ => format!("Fan {idx}"),
                    }
                });
                fans.push(FanReading {
                    index: idx,
                    label,
                    rpm,
                    min_rpm,
                    max_rpm: max_rpm.max(1000),
                    raw_boost,
                });
            }
        } else if let Some(hw) = &self.dell_ddv_hwmon.as_ref().or(self.dell_smm_hwmon.as_ref()) {
            for idx in 1..=2 {
                let input = hw.join(format!("fan{idx}_input"));
                if !input.exists() {
                    continue;
                }
                let rpm = read_u32(&input).unwrap_or(0);
                let label = read_trimmed(hw.join(format!("fan{idx}_label"))).unwrap_or_else(|| {
                    if idx == 1 {
                        "CPU Fan".to_string()
                    } else {
                        "GPU Fan".to_string()
                    }
                });
                fans.push(FanReading {
                    index: idx,
                    label,
                    rpm,
                    min_rpm: 0,
                    max_rpm: 4800,
                    raw_boost: 0,
                });
            }
        }
        fans
    }

    fn read_profile(&self) -> (String, Vec<String>) {
        if let Some(dir) = &self.platform_profile_dir {
            let active = read_trimmed(dir.join("profile")).unwrap_or_else(|| "unknown".to_string());
            let choices = read_trimmed(dir.join("choices"))
                .map(|s| s.split_whitespace().map(|x| x.to_string()).collect())
                .unwrap_or_default();
            return (active, choices);
        }
        if let Some(p) = &self.legacy_profile_path {
            let active = read_trimmed(p).unwrap_or_else(|| "unknown".to_string());
            let choices = read_trimmed("/sys/firmware/acpi/platform_profile_choices")
                .map(|s| s.split_whitespace().map(|x| x.to_string()).collect())
                .unwrap_or_default();
            return (active, choices);
        }
        ("unavailable".to_string(), Vec::new())
    }

    fn read_secondary_profile(&self) -> (Option<String>, Vec<String>) {
        if let Some(dir) = &self.dell_pc_profile_dir {
            let active = read_trimmed(dir.join("profile"));
            let choices = read_trimmed(dir.join("choices"))
                .map(|s| s.split_whitespace().map(|x| x.to_string()).collect())
                .unwrap_or_default();
            return (active, choices);
        }
        (None, Vec::new())
    }

    fn read_all_sensors(&self) -> Vec<SensorReading> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir("/sys/class/hwmon") else {
            return out;
        };

        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();

        for dir in dirs {
            let Some(chip) = read_trimmed(dir.join("name")) else {
                continue;
            };
            // Avoid duplicating identical dell_smm unnamed temps if dell_ddv is present
            if chip == "dell_smm" && self.dell_ddv_hwmon.is_some() {
                continue;
            }

            let Ok(files) = fs::read_dir(&dir) else {
                continue;
            };
            let mut temp_indices: Vec<u32> = files
                .flatten()
                .filter_map(|f| {
                    let name = f.file_name().to_string_lossy().into_owned();
                    name.strip_prefix("temp")
                        .and_then(|rest| rest.strip_suffix("_input"))
                        .and_then(|n| n.parse::<u32>().ok())
                })
                .collect();
            temp_indices.sort();
            temp_indices.dedup();

            for idx in temp_indices {
                let input = dir.join(format!("temp{idx}_input"));
                let Some(raw) = read_i64(&input) else {
                    continue;
                };
                let temp_c = raw as f32 / 1000.0;
                if !(-10.0..=130.0).contains(&temp_c) {
                    continue;
                }
                let raw_label = read_trimmed(dir.join(format!("temp{idx}_label")))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Temp {idx}"));
                let label = format_sensor_label(&chip, &raw_label);
                let max_c = read_i64(&dir.join(format!("temp{idx}_max")))
                    .map(|v| v as f32 / 1000.0)
                    .filter(|v| *v > 0.0 && *v < 150.0);
                let crit_c = read_i64(&dir.join(format!("temp{idx}_crit")))
                    .map(|v| v as f32 / 1000.0)
                    .filter(|v| *v > 0.0 && *v < 150.0);
                let category = categorize_sensor(&chip, &raw_label);
                out.push(SensorReading {
                    id: format!("{chip}:temp{idx}"),
                    chip: chip.clone(),
                    label,
                    temp_c,
                    max_c,
                    crit_c,
                    category,
                });
            }
        }

        out
    }
}

impl HardwareController for SysfsHardware {
    fn backend_name(&self) -> &str {
        if self.alienware_hwmon.is_some() {
            "alienware_wmi (WMAX)"
        } else if self.dell_ddv_hwmon.is_some() {
            "dell_ddv (read-only)"
        } else {
            "unavailable"
        }
    }

    fn diagnostics(&self) -> DiagnosticsInfo {
        self.diagnostics.clone()
    }

    fn read_snapshot(&mut self, poll_nvidia: bool) -> Result<HardwareSnapshot> {
        let fans = self.read_fans();
        let (active_profile, available_profiles) = self.read_profile();
        let (secondary_profile, secondary_choices) = self.read_secondary_profile();
        let mut sensors = self.read_all_sensors();

        // Throttle nvidia-smi to every 3rd poll to stay ultra-lightweight
        if poll_nvidia {
            if self.nvidia_tick % 3 == 0 {
                self.cached_nvidia = query_nvidia_smi();
            }
            self.nvidia_tick = self.nvidia_tick.wrapping_add(1);
        } else {
            self.cached_nvidia = None;
        }

        if let Some(nv) = &self.cached_nvidia {
            sensors.push(SensorReading {
                id: "nvidia:gpu".to_string(),
                chip: "nvidia".to_string(),
                label: nv.name.clone(),
                temp_c: nv.temp_c,
                max_c: Some(87.0),
                crit_c: Some(93.0),
                category: SensorCategory::Gpu,
            });
        }

        // Determine authoritative CPU temp: prefer alienware_wmi temp1, then coretemp Package, then max CPU sensor
        let cpu_temp_c = self
            .alienware_hwmon
            .as_ref()
            .and_then(|hw| read_i64(&hw.join("temp1_input")))
            .map(|v| v as f32 / 1000.0)
            .filter(|t| *t > 0.0 && *t < 125.0)
            .or_else(|| {
                sensors
                    .iter()
                    .find(|s| s.chip == "coretemp" && s.label.to_lowercase().contains("package"))
                    .map(|s| s.temp_c)
            })
            .or_else(|| {
                sensors
                    .iter()
                    .filter(|s| s.category == SensorCategory::Cpu)
                    .map(|s| s.temp_c)
                    .reduce(f32::max)
            })
            .unwrap_or(0.0);

        // Determine authoritative GPU temp: prefer higher of nvidia-smi (if awake/valid) and alienware_wmi temp2
        let aw_gpu = self
            .alienware_hwmon
            .as_ref()
            .and_then(|hw| read_i64(&hw.join("temp2_input")))
            .map(|v| v as f32 / 1000.0)
            .filter(|t| *t > 0.0 && *t < 125.0);
        let nv_gpu = self.cached_nvidia.as_ref().map(|n| n.temp_c);
        let gpu_temp_c = match (aw_gpu, nv_gpu) {
            (Some(a), Some(b)) => a.max(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => sensors
                .iter()
                .filter(|s| s.category == SensorCategory::Gpu)
                .map(|s| s.temp_c)
                .reduce(f32::max)
                .unwrap_or(0.0),
        };

        Ok(HardwareSnapshot {
            fans,
            cpu_temp_c,
            gpu_temp_c,
            active_profile,
            available_profiles,
            secondary_profile,
            secondary_choices,
            sensors,
            nvidia: self.cached_nvidia.clone(),
        })
    }

    fn set_fan_boost(&mut self, fan_index: usize, raw_boost: u8) -> Result<()> {
        let hw = self
            .alienware_hwmon
            .as_ref()
            .ok_or_else(|| anyhow!("alienware_wmi hwmon device not found"))?;
        let path = hw.join(format!("fan{fan_index}_boost"));
        if !path.exists() {
            return Err(anyhow!("{} does not exist", path.display()));
        }
        fs::write(&path, format!("{raw_boost}\n"))
            .with_context(|| format!("failed to write {raw_boost} to {}", path.display()))?;
        Ok(())
    }

    fn set_platform_profile(&mut self, profile: &str) -> Result<()> {
        let target = if let Some(dir) = &self.platform_profile_dir {
            dir.join("profile")
        } else if let Some(p) = &self.legacy_profile_path {
            p.clone()
        } else {
            return Err(anyhow!("platform profile sysfs interface not found"));
        };
        fs::write(&target, format!("{profile}\n"))
            .with_context(|| format!("failed to write profile '{profile}' to {}", target.display()))?;
        Ok(())
    }
}

/// Simulated hardware backend for development, tests, and offline UI preview.
pub struct MockHardware {
    boosts: [u8; 2],
    profile: String,
    cpu_temp: f32,
    gpu_temp: f32,
    tick: f32,
}

impl Default for MockHardware {
    fn default() -> Self {
        Self {
            boosts: [0, 0],
            profile: "balanced".to_string(),
            cpu_temp: 56.0,
            gpu_temp: 47.0,
            tick: 0.0,
        }
    }
}

impl HardwareController for MockHardware {
    fn backend_name(&self) -> &str {
        "Simulated (Preview Mode)"
    }

    fn is_mock(&self) -> bool {
        true
    }

    fn diagnostics(&self) -> DiagnosticsInfo {
        DiagnosticsInfo {
            product_name: "Dell G15 5530 (Mock)".to_string(),
            bios_version: "1.36.0".to_string(),
            kernel_version: "simulated".to_string(),
            alienware_hwmon_path: Some("/sys/class/hwmon/mock_alienware_wmi".to_string()),
            platform_profile_path: Some("/sys/class/platform-profile/mock-0".to_string()),
            dell_pc_profile_path: None,
            dell_smm_hwmon_path: None,
            dell_smm_pwm_note: "Running in simulated preview mode.".to_string(),
            dell_ddv_hwmon_path: None,
            writable_boost: true,
            writable_profile: true,
        }
    }

    fn read_snapshot(&mut self, _poll_nvidia: bool) -> Result<HardwareSnapshot> {
        self.tick += 0.2;
        let cpu_load = (self.tick * 0.45).sin() * 8.0 + (self.tick * 0.13).cos() * 4.0;
        let gpu_load = (self.tick * 0.35 + 1.0).sin() * 6.0;
        let cooling_cpu = (self.boosts[0] as f32 / 255.0) * 18.0;
        let cooling_gpu = (self.boosts[1] as f32 / 255.0) * 14.0;
        self.cpu_temp = (60.0 + cpu_load - cooling_cpu * 0.45).clamp(38.0, 96.0);
        self.gpu_temp = (50.0 + gpu_load - cooling_gpu * 0.4).clamp(34.0, 88.0);

        let rpm_from_boost = |b: u8, temp: f32| -> u32 {
            let base = if self.profile == "performance" {
                4400.0
            } else if temp > 65.0 {
                2200.0 + (temp - 65.0) * 60.0
            } else {
                900.0
            };
            let manual = 800.0 + (b as f32 / 255.0) * 4000.0;
            (if b > 0 { manual } else { base }).clamp(0.0, 4800.0) as u32
        };

        let cpu_rpm = rpm_from_boost(self.boosts[0], self.cpu_temp);
        let gpu_rpm = rpm_from_boost(self.boosts[1], self.gpu_temp);

        let sensors = vec![
            SensorReading {
                id: "coretemp:temp1".into(),
                chip: "coretemp".into(),
                label: "CPU Package".into(),
                temp_c: self.cpu_temp,
                max_c: Some(100.0),
                crit_c: Some(100.0),
                category: SensorCategory::Cpu,
            },
            SensorReading {
                id: "coretemp:temp2".into(),
                chip: "coretemp".into(),
                label: "Core 0".into(),
                temp_c: self.cpu_temp - 2.0,
                max_c: Some(100.0),
                crit_c: Some(100.0),
                category: SensorCategory::Cpu,
            },
            SensorReading {
                id: "dell_ddv:temp5".into(),
                chip: "dell_ddv".into(),
                label: "SODIMM".into(),
                temp_c: 48.0,
                max_c: Some(85.0),
                crit_c: None,
                category: SensorCategory::Memory,
            },
            SensorReading {
                id: "dell_ddv:temp7".into(),
                chip: "dell_ddv".into(),
                label: "Charger".into(),
                temp_c: 49.0,
                max_c: Some(90.0),
                crit_c: None,
                category: SensorCategory::System,
            },
            SensorReading {
                id: "nvme:temp1".into(),
                chip: "nvme".into(),
                label: "NVMe Composite".into(),
                temp_c: 41.0,
                max_c: Some(80.0),
                crit_c: Some(85.0),
                category: SensorCategory::Storage,
            },
            SensorReading {
                id: "iwlwifi_1:temp1".into(),
                chip: "iwlwifi_1".into(),
                label: "Wi-Fi Radio".into(),
                temp_c: 44.0,
                max_c: None,
                crit_c: None,
                category: SensorCategory::Wireless,
            },
            SensorReading {
                id: "BAT0:temp1".into(),
                chip: "BAT0".into(),
                label: "Battery".into(),
                temp_c: 31.0,
                max_c: None,
                crit_c: None,
                category: SensorCategory::Battery,
            },
        ];

        Ok(HardwareSnapshot {
            fans: vec![
                FanReading {
                    index: 1,
                    label: "CPU Fan".into(),
                    rpm: cpu_rpm,
                    min_rpm: 0,
                    max_rpm: 4800,
                    raw_boost: self.boosts[0],
                },
                FanReading {
                    index: 2,
                    label: "GPU Fan".into(),
                    rpm: gpu_rpm,
                    min_rpm: 0,
                    max_rpm: 4800,
                    raw_boost: self.boosts[1],
                },
            ],
            cpu_temp_c: self.cpu_temp,
            gpu_temp_c: self.gpu_temp,
            active_profile: self.profile.clone(),
            available_profiles: vec![
                "low-power".into(),
                "quiet".into(),
                "balanced".into(),
                "balanced-performance".into(),
                "performance".into(),
                "custom".into(),
            ],
            secondary_profile: Some("balanced".into()),
            secondary_choices: vec![
                "cool".into(),
                "quiet".into(),
                "balanced".into(),
                "performance".into(),
            ],
            sensors,
            nvidia: Some(NvidiaInfo {
                name: "RTX 3050 6GB Laptop GPU".into(),
                temp_c: self.gpu_temp,
                utilization_pct: Some(18.0),
                power_w: Some(14.5),
                power_sane: true,
                clock_graphics_mhz: Some(1150),
                clock_mem_mhz: Some(5500),
            }),
        })
    }

    fn set_fan_boost(&mut self, fan_index: usize, raw_boost: u8) -> Result<()> {
        if let Some(slot) = fan_index.checked_sub(1).and_then(|i| self.boosts.get_mut(i)) {
            *slot = raw_boost;
        }
        Ok(())
    }

    fn set_platform_profile(&mut self, profile: &str) -> Result<()> {
        self.profile = profile.to_string();
        Ok(())
    }
}

fn find_hwmon_by_name(target: &str) -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/hwmon").ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(name) = read_trimmed(path.join("name")) {
            if name == target {
                return Some(path);
            }
        }
    }
    None
}

fn find_platform_profile_by_name(target: &str) -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/platform-profile").ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(name) = read_trimmed(path.join("name")) {
            if name == target {
                return Some(path);
            }
        }
    }
    None
}

fn read_trimmed<P: AsRef<Path>>(path: P) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn read_u32<P: AsRef<Path>>(path: P) -> Option<u32> {
    read_trimmed(path)?.parse::<u32>().ok()
}

fn read_i64<P: AsRef<Path>>(path: P) -> Option<i64> {
    read_trimmed(path)?.parse::<i64>().ok()
}

fn is_writable(path: &Path) -> bool {
    fs::OpenOptions::new().write(true).open(path).is_ok()
}

fn categorize_sensor(chip: &str, raw_label: &str) -> SensorCategory {
    let lower = raw_label.to_lowercase();
    match chip {
        "coretemp" => SensorCategory::Cpu,
        "nvme" => SensorCategory::Storage,
        "spd5118" => SensorCategory::Memory,
        "iwlwifi_1" => SensorCategory::Wireless,
        "BAT0" | "BAT1" => SensorCategory::Battery,
        "alienware_wmi" | "dell_ddv" => {
            if lower.contains("cpu") {
                SensorCategory::Cpu
            } else if lower.contains("gpu") || lower.contains("video") {
                SensorCategory::Gpu
            } else if lower.contains("sodimm") || lower.contains("dimm") {
                SensorCategory::Memory
            } else {
                SensorCategory::System
            }
        }
        _ => SensorCategory::System,
    }
}

fn format_sensor_label(chip: &str, raw_label: &str) -> String {
    match chip {
        "alienware_wmi" => format!("AWCC {raw_label}"),
        "dell_ddv" if raw_label == "Unknown" => "Chassis Aux".to_string(),
        "dell_ddv" => format!("Dell {raw_label}"),
        "spd5118" => "DDR5 SPD Sensor".to_string(),
        "iwlwifi_1" => "Wi-Fi Card".to_string(),
        "BAT0" => "Battery Pack".to_string(),
        "nvme" => format!("NVMe {raw_label}"),
        _ => raw_label.to_string(),
    }
}

fn query_nvidia_smi() -> Option<NvidiaInfo> {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,temperature.gpu,utilization.gpu,power.draw,clocks.gr,clocks.mem",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&output.stdout);
    let first = line.lines().next()?.trim();
    let cols: Vec<&str> = first.split(',').map(|c| c.trim()).collect();
    if cols.len() < 6 {
        return None;
    }
    let name = cols[0]
        .strip_prefix("NVIDIA GeForce ")
        .unwrap_or(cols[0])
        .to_string();
    let temp_c = cols[1].parse::<f32>().ok()?;
    let utilization_pct = cols[2].parse::<f32>().ok();
    let raw_power = cols[3].parse::<f32>().ok();
    // Filter absurd idle/suspended readings (observed ~749W glitch on RTX 3050 Linux driver)
    let power_sane = raw_power.map(|p| (0.0..=150.0).contains(&p)).unwrap_or(false);
    let power_w = if power_sane { raw_power } else { None };
    let clock_graphics_mhz = cols[4].parse::<u32>().ok();
    let clock_mem_mhz = cols[5].parse::<u32>().ok();

    Some(NvidiaInfo {
        name,
        temp_c,
        utilization_pct,
        power_w,
        power_sane,
        clock_graphics_mhz,
        clock_mem_mhz,
    })
}
