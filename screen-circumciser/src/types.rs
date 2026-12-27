use egui::{Color32, Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const APP_NAME: &str = "Screen Circumciser";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    #[default]
    Rectangle,
    Freeform,
    Window,
    Fullscreen,
}

impl CaptureMode {
    pub fn label(self) -> &'static str {
        match self {
            CaptureMode::Rectangle => "Rectangle",
            CaptureMode::Freeform => "Freeform",
            CaptureMode::Window => "Window",
            CaptureMode::Fullscreen => "Fullscreen",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            CaptureMode::Rectangle => "[ ]",
            CaptureMode::Freeform => "~",
            CaptureMode::Window => "[=]",
            CaptureMode::Fullscreen => "[]",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    Pen,
    Highlighter,
    Eraser,
    Shape(ShapeKind),
    Text,
    RedactPixelate,
    RedactBlack,
    Crop,
    Eyedropper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Rectangle,
    Ellipse,
    Line,
    Arrow,
}

impl ShapeKind {
    pub fn label(self) -> &'static str {
        match self {
            ShapeKind::Rectangle => "Rectangle",
            ShapeKind::Ellipse => "Ellipse",
            ShapeKind::Line => "Line",
            ShapeKind::Arrow => "Arrow",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Annotation {
    Stroke {
        points: Vec<Pos2>, // In image pixel coordinates
        color: Color32,
        width: f32,
        highlighter: bool,
    },
    Shape {
        kind: ShapeKind,
        start: Pos2,
        end: Pos2,
        color: Color32,
        width: f32,
        filled: bool,
    },
    Text {
        pos: Pos2,
        text: String,
        color: Color32,
        size: f32,
    },
    Redact {
        rect: Rect,
        pixelate: bool,
        block_size: u32,
    },
}

#[derive(Debug, Clone)]
pub struct WindowBox {
    pub title: String,
    pub class: String,
    /// Coordinates relative to the captured full-screen image
    pub rect: Rect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub capture_mode: CaptureMode,
    pub delay_secs: u32,
    pub auto_copy: bool,
    pub auto_save: bool,
    pub save_dir: PathBuf,
    pub default_format: String,
    pub show_outline: bool,
    pub confirm_discard: bool,
    pub include_cursor: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            capture_mode: CaptureMode::Rectangle,
            delay_secs: 0,
            auto_copy: true,
            auto_save: false,
            save_dir: home.join("Pictures").join("Screen Circumciser"),
            default_format: "png".to_string(),
            show_outline: false,
            confirm_discard: false,
            include_cursor: true,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        home.join(".config")
            .join("screen-circumciser")
            .join("config.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(cfg) = toml::from_str::<Self>(&text) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(body) = toml::to_string_pretty(self) {
            let _ = std::fs::write(path, body);
        }
    }
}

pub fn dist_point_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab: Vec2 = b - a;
    let len_sq = ab.length_sq();
    if len_sq < 0.0001 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let proj = a + ab * t;
    p.distance(proj)
}

pub fn timestamp_filename(ext: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Civil date conversion (Howard Hinnant's algorithm)
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };

    format!("Snip_{yr:04}{mo:02}{d:02}_{h:02}{m:02}{s:02}.{ext}")
}
