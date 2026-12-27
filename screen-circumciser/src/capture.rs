use crate::types::WindowBox;
use anyhow::{anyhow, Context, Result};
use egui::{Pos2, Rect};
use image::{Rgba, RgbaImage};
use serde::Deserialize;
use std::process::Command;

#[derive(Debug, Deserialize)]
struct HyprMonitor {
    x: i32,
    y: i32,
    scale: f32,
}

#[derive(Debug, Deserialize)]
struct HyprClient {
    #[serde(default)]
    address: String,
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
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct HyprActiveWorkspace {
    id: i32,
}

pub struct FullCapture {
    pub image: RgbaImage,
    pub windows: Vec<WindowBox>,
}

/// Saved window state so we can hide our own window completely on Hyprland during capture
/// and restore it as a centered floating window immediately afterward.
pub struct HiddenWindowHandle {
    address: String,
    workspace: String,
}

/// Hide the Screen Circumciser window from Hyprland so it can NEVER appear in screenshots.
pub fn hypr_hide_self() -> Option<HiddenWindowHandle> {
    let out = Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let clients: Vec<HyprClient> = serde_json::from_slice(&out.stdout).ok()?;
    let me = clients.into_iter().find(|c| {
        c.class.eq_ignore_ascii_case("screen-circumciser")
            || c.title.eq_ignore_ascii_case("screen circumciser")
    })?;

    let ws_name = if !me.workspace.name.is_empty() {
        me.workspace.name
    } else {
        me.workspace.id.to_string()
    };

    let _ = Command::new("hyprctl")
        .args([
            "dispatch",
            "movetoworkspacesilent",
            &format!("special:sc_hidden,address:{}", me.address),
        ])
        .output();

    Some(HiddenWindowHandle {
        address: me.address,
        workspace: ws_name,
    })
}

/// Restore the Screen Circumciser window back to its original workspace as a centered floating window.
pub fn hypr_restore_self(handle: HiddenWindowHandle) {
    let addr = &handle.address;
    let _ = Command::new("hyprctl")
        .args([
            "dispatch",
            "movetoworkspace",
            &format!("{},address:{addr}", handle.workspace),
        ])
        .output();
    hypr_ensure_floating_centered(Some(addr));
}

/// Ensure the Screen Circumciser window is floating and centered on screen.
pub fn hypr_ensure_floating_centered(known_addr: Option<&str>) {
    let owned_addr;
    let addr = match known_addr {
        Some(a) => a,
        None => {
            let Some(found) = find_self_address() else {
                return;
            };
            owned_addr = found;
            &owned_addr
        }
    };

    // Only toggle floating if currently tiled
    if let Some(is_floating) = is_window_floating(addr) {
        if !is_floating {
            let _ = Command::new("hyprctl")
                .args(["dispatch", "togglefloating", &format!("address:{addr}")])
                .output();
        }
    }
    let _ = Command::new("hyprctl")
        .args(["dispatch", "focuswindow", &format!("address:{addr}")])
        .output();
    let _ = Command::new("hyprctl")
        .args(["dispatch", "centerwindow"])
        .output();
}

fn find_self_address() -> Option<String> {
    let out = Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let clients: Vec<HyprClient> = serde_json::from_slice(&out.stdout).ok()?;
    clients
        .into_iter()
        .find(|c| {
            c.class.eq_ignore_ascii_case("screen-circumciser")
                || c.title.eq_ignore_ascii_case("screen circumciser")
        })
        .map(|c| c.address)
}

fn is_window_floating(addr: &str) -> Option<bool> {
    #[derive(Deserialize)]
    struct FloatClient {
        address: String,
        floating: bool,
    }
    let out = Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let clients: Vec<FloatClient> = serde_json::from_slice(&out.stdout).ok()?;
    clients
        .into_iter()
        .find(|c| c.address == addr)
        .map(|c| c.floating)
}

/// Capture EVERYTHING across the entire screen/desktop (all layers, bars, popups, overlays,
/// and all monitors) via `grim` with zero exclusions.
pub fn capture_screen_for_overlay(include_cursor: bool) -> Result<FullCapture> {
    let tmp_path = std::env::temp_dir().join(format!(
        "screen_circumciser_{}.png",
        std::process::id()
    ));

    let mut cmd = Command::new("grim");
    if include_cursor {
        cmd.arg("-c");
    }
    cmd.arg(&tmp_path);

    let out = cmd
        .output()
        .context("failed to run grim (is grim installed?)")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow!("grim failed: {}", stderr.trim()));
    }

    let dyn_img = image::open(&tmp_path)
        .with_context(|| format!("failed to load capture {}", tmp_path.display()))?;
    let _ = std::fs::remove_file(&tmp_path);
    let rgba = dyn_img.to_rgba8();

    let windows = detect_windows();
    Ok(FullCapture {
        image: rgba,
        windows,
    })
}

fn virtual_origin_and_scale() -> (f32, f32, f32) {
    let Ok(out) = Command::new("hyprctl").args(["monitors", "-j"]).output() else {
        return (0.0, 0.0, 1.0);
    };
    if !out.status.success() {
        return (0.0, 0.0, 1.0);
    }
    let Ok(monitors) = serde_json::from_slice::<Vec<HyprMonitor>>(&out.stdout) else {
        return (0.0, 0.0, 1.0);
    };
    if monitors.is_empty() {
        return (0.0, 0.0, 1.0);
    }
    let min_x = monitors.iter().map(|m| m.x).min().unwrap_or(0) as f32;
    let min_y = monitors.iter().map(|m| m.y).min().unwrap_or(0) as f32;
    let scale = monitors.first().map(|m| m.scale.max(0.5)).unwrap_or(1.0);
    (min_x, min_y, scale)
}

fn detect_windows() -> Vec<WindowBox> {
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

    let (ox, oy, scale) = virtual_origin_and_scale();

    clients
        .into_iter()
        .filter(|c| c.mapped && !c.hidden)
        .filter(|c| !c.class.eq_ignore_ascii_case("screen-circumciser"))
        .filter(|c| active_ws.map(|ws| c.workspace.id == ws).unwrap_or(true))
        .filter(|c| c.size[0] > 20 && c.size[1] > 20)
        .map(|c| {
            let x = (c.at[0] as f32 - ox) * scale;
            let y = (c.at[1] as f32 - oy) * scale;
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
