use crate::types::WindowBox;
use anyhow::{anyhow, Context, Result};
use egui::{Pos2, Rect};
use image::{Rgba, RgbaImage};
use serde::Deserialize;
use std::process::Command;

#[derive(Debug, Deserialize)]
struct HyprMonitor {
    name: String,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f32,
    focused: bool,
}

#[derive(Debug, Deserialize)]
struct HyprClient {
    #[serde(default)]
    title: String,
    #[serde(default)]
    class: String,
    at: [i32; 2],
    size: [i32; 2],
    mapped: bool,
    hidden: bool,
    workspace: HyprWorkspace,
}

#[derive(Debug, Deserialize)]
struct HyprWorkspace {
    id: i32,
}

#[derive(Debug, Deserialize)]
struct HyprActiveWorkspace {
    id: i32,
}

pub struct FullCapture {
    pub image: RgbaImage,
    pub windows: Vec<WindowBox>,
}

/// Capture the active monitor (or full desktop) via `grim` and detect Hyprland windows.
pub fn capture_screen_for_overlay() -> Result<FullCapture> {
    let monitor = active_monitor();

    let tmp_path = std::env::temp_dir().join(format!(
        "screen_circumciser_{}.png",
        std::process::id()
    ));

    let mut cmd = Command::new("grim");
    if let Some(m) = &monitor {
        cmd.args(["-o", &m.name]);
    }
    cmd.arg(&tmp_path);

    let out = cmd.output().context("failed to run grim (is grim installed?)")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow!("grim failed: {}", stderr.trim()));
    }

    let dyn_img = image::open(&tmp_path)
        .with_context(|| format!("failed to load capture {}", tmp_path.display()))?;
    let _ = std::fs::remove_file(&tmp_path);
    let rgba = dyn_img.to_rgba8();

    let windows = detect_windows(monitor.as_ref());
    Ok(FullCapture {
        image: rgba,
        windows,
    })
}

fn active_monitor() -> Option<HyprMonitor> {
    let out = Command::new("hyprctl")
        .args(["monitors", "-j"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let monitors: Vec<HyprMonitor> = serde_json::from_slice(&out.stdout).ok()?;
    monitors
        .iter()
        .find(|m| m.focused)
        .map(|m| HyprMonitor {
            name: m.name.clone(),
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            scale: m.scale,
            focused: m.focused,
        })
        .or_else(|| monitors.into_iter().next())
}

fn detect_windows(monitor: Option<&HyprMonitor>) -> Vec<WindowBox> {
    let active_ws = Command::new("hyprctl")
        .args(["activeworkspace", "-j"])
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice::<HyprActiveWorkspace>(&o.stdout).ok())
        .map(|w| w.id);

    let Ok(out) = Command::new("hyprctl").args(["clients", "-j"]).output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let Ok(clients) = serde_json::from_slice::<Vec<HyprClient>>(&out.stdout) else {
        return Vec::new();
    };

    let (mx, my, scale) = monitor
        .map(|m| (m.x as f32, m.y as f32, m.scale.max(0.5)))
        .unwrap_or((0.0, 0.0, 1.0));

    clients
        .into_iter()
        .filter(|c| c.mapped && !c.hidden)
        .filter(|c| active_ws.map(|ws| c.workspace.id == ws).unwrap_or(true))
        .filter(|c| c.size[0] > 20 && c.size[1] > 20)
        .map(|c| {
            let x = (c.at[0] as f32 - mx) * scale;
            let y = (c.at[1] as f32 - my) * scale;
            let w = c.size[0] as f32 * scale;
            let h = c.size[1] as f32 * scale;
            WindowBox {
                title: c.title,
                class: c.class,
                rect: Rect::from_min_size(Pos2::new(x, y), egui::vec2(w, h)),
            }
        })
        .collect()
}

/// Generate a crisp synthetic desktop screenshot for `--demo` mode or headless testing.
pub fn demo_screenshot() -> FullCapture {
    let (w, h) = (1280u32, 720u32);
    let mut img = RgbaImage::new(w, h);

    for y in 0..h {
        let ty = y as f32 / h as f32;
        for x in 0..w {
            let tx = x as f32 / w as f32;
            let r = (20.0 + tx * 32.0 + (1.0 - ty) * 18.0) as u8;
            let g = (28.0 + ty * 48.0 + tx * 24.0) as u8;
            let b = (52.0 + (1.0 - tx) * 45.0 + ty * 30.0) as u8;
            img.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }

    // Draw two mock Hyprland app windows onto the demo image
    let draw_box = |img: &mut RgbaImage, rx: u32, ry: u32, rw: u32, rh: u32, bg: [u8; 3], hdr: [u8; 3]| {
        for y in ry..(ry + rh).min(h) {
            for x in rx..(rx + rw).min(w) {
                let border = x == rx || x + 1 == rx + rw || y == ry || y + 1 == ry + rh;
                let col = if border {
                    [96, 205, 255, 255]
                } else if y < ry + 34 {
                    [hdr[0], hdr[1], hdr[2], 255]
                } else {
                    [bg[0], bg[1], bg[2], 255]
                };
                img.put_pixel(x, y, Rgba(col));
            }
        }
    };

    draw_box(&mut img, 90, 90, 560, 420, [24, 28, 36], [34, 42, 56]);
    draw_box(&mut img, 690, 140, 490, 460, [26, 26, 32], [44, 38, 56]);

    // Decorative terminal bars inside left window
    for i in 0..8 {
        let ly = 150 + i * 28;
        let lw = 180 + ((i * 73) % 280);
        let col = if i % 3 == 0 {
            Rgba([96, 205, 255, 255])
        } else if i % 3 == 1 {
            Rgba([108, 203, 95, 255])
        } else {
            Rgba([180, 190, 205, 255])
        };
        for y in ly..(ly + 10) {
            for x in 120..(120 + lw) {
                img.put_pixel(x, y, col);
            }
        }
    }

    FullCapture {
        image: img,
        windows: vec![
            WindowBox {
                title: "kitty — Arch Linux".into(),
                class: "kitty".into(),
                rect: Rect::from_min_size(Pos2::new(90.0, 90.0), egui::vec2(560.0, 420.0)),
            },
            WindowBox {
                title: "G15 Thermal Studio".into(),
                class: "g15-ui".into(),
                rect: Rect::from_min_size(Pos2::new(690.0, 140.0), egui::vec2(490.0, 460.0)),
            },
        ],
    }
}
