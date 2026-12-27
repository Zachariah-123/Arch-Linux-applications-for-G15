use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

pub const SURFACE_W: u32 = 248;
pub const SURFACE_H: u32 = 248;
const CARD_SIZE: f32 = 204.0;
const CARD_RADIUS: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsdKind {
    Volume,
    Brightness,
    MediaPlayPause,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsdEvent {
    pub kind: OsdKind,
    /// 0.0..=100.0
    pub value: f32,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub playing: Option<bool>,
}

pub struct Renderer {
    font: Option<FontArc>,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    pub fn new() -> Self {
        let candidates = [
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        ];
        let font = candidates.iter().find_map(|p| {
            let bytes = std::fs::read(p).ok()?;
            FontArc::try_from_vec(bytes).ok()
        });
        Self { font }
    }

    /// Render a single frame into premultiplied ARGB8888 Wayland shm buffer.
    pub fn render(
        &self,
        buf: &mut [u8],
        width: u32,
        height: u32,
        event: &OsdEvent,
        display_value: f32,
        alpha: f32,
        scale: f32,
    ) {
        let alpha = alpha.clamp(0.0, 1.0);
        if alpha <= 0.002 {
            buf.fill(0);
            return;
        }

        let cx = width as f32 * 0.5;
        let cy = height as f32 * 0.5;
        let inv_scale = 1.0 / scale.max(0.5);
        let half = CARD_SIZE * 0.5;

        // Clear buffer
        buf.fill(0);

        // 1. Soft drop shadow + macOS frosted dark glass card + subtle specular rim
        for y in 0..height {
            let ly = (y as f32 + 0.5 - cy) * inv_scale;
            for x in 0..width {
                let lx = (x as f32 + 0.5 - cx) * inv_scale;

                let d_card = sd_rounded_box(lx, ly, half, half, CARD_RADIUS);
                let d_shadow = sd_rounded_box(lx, ly - 5.0, half, half, CARD_RADIUS);

                // Premultiplied rgba accumulator
                let mut pr = 0.0_f32;
                let mut pg = 0.0_f32;
                let mut pb = 0.0_f32;
                let mut pa = 0.0_f32;

                // Soft outer shadow
                if d_shadow < 18.0 && d_card > -1.0 {
                    let s = ((18.0 - d_shadow) / 18.0).clamp(0.0, 1.0);
                    let sa = s * s * 0.34 * alpha;
                    pa = sa;
                }

                // Glass card body (translucent dark graphite so Hyprland blur shines through!)
                if d_card < 1.2 {
                    let cov = (0.7 - d_card).clamp(0.0, 1.0);
                    let grad_t = ((ly + half) / CARD_SIZE).clamp(0.0, 1.0);

                    // Top slightly lighter than bottom for authentic Apple vibrancy sheen
                    let base_r = 28.0 - grad_t * 10.0;
                    let base_g = 30.0 - grad_t * 10.0;
                    let base_b = 36.0 - grad_t * 10.0;
                    let card_a = 0.72 * cov * alpha;

                    // Source-over onto shadow
                    pr = (base_r / 255.0) * card_a + pr * (1.0 - card_a);
                    pg = (base_g / 255.0) * card_a + pg * (1.0 - card_a);
                    pb = (base_b / 255.0) * card_a + pb * (1.0 - card_a);
                    pa = card_a + pa * (1.0 - card_a);

                    // Crisp 1px specular border rim
                    let rim = (1.0 - (d_card + 0.6).abs() / 1.1).clamp(0.0, 1.0);
                    if rim > 0.0 {
                        let top_boost = 1.0 + (1.0 - grad_t) * 0.85;
                        let ra = (0.14 * top_boost * rim * cov * alpha).clamp(0.0, 1.0);
                        pr = 1.0 * ra + pr * (1.0 - ra);
                        pg = 1.0 * ra + pg * (1.0 - ra);
                        pb = 1.0 * ra + pb * (1.0 - ra);
                        pa = ra + pa * (1.0 - ra);
                    }
                }

                if pa > 0.001 {
                    let idx = ((y * width + x) * 4) as usize;
                    // ARGB8888 little-endian bytes: [B, G, R, A]
                    buf[idx] = (pb.clamp(0.0, 1.0) * 255.0) as u8;
                    buf[idx + 1] = (pg.clamp(0.0, 1.0) * 255.0) as u8;
                    buf[idx + 2] = (pr.clamp(0.0, 1.0) * 255.0) as u8;
                    buf[idx + 3] = (pa.clamp(0.0, 1.0) * 255.0) as u8;
                }
            }
        }

        // Helper to composite a foreground pixel in local card coordinates (-half..+half)
        let mut blend_local = |lx: f32, ly: f32, r: f32, g: f32, b: f32, a: f32| {
            let sx = (cx + lx * scale).floor() as i32;
            let sy = (cy + ly * scale).floor() as i32;
            if sx < 0 || sy < 0 || sx >= width as i32 || sy >= height as i32 {
                return;
            }
            let sa = (a * alpha).clamp(0.0, 1.0);
            if sa <= 0.002 {
                return;
            }
            let idx = ((sy as u32 * width + sx as u32) * 4) as usize;
            let db = buf[idx] as f32 / 255.0;
            let dg = buf[idx + 1] as f32 / 255.0;
            let dr = buf[idx + 2] as f32 / 255.0;
            let da = buf[idx + 3] as f32 / 255.0;

            buf[idx] = ((b * sa + db * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
            buf[idx + 1] = ((g * sa + dg * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
            buf[idx + 2] = ((r * sa + dr * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
            buf[idx + 3] = ((sa + da * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
        };

        let norm = (display_value / 100.0).clamp(0.0, 1.0);

        // 2. Render main macOS center icon (centered slightly above middle)
        let icon_cy = -22.0;
        let step = 0.5 / scale.max(0.5);
        let mut ly = icon_cy - 54.0;
        while ly <= icon_cy + 54.0 {
            let mut lx = -54.0;
            while lx <= 54.0 {
                let d_y = ly - icon_cy;
                match event.kind {
                    OsdKind::Volume => {
                        let (cov, is_slash) = volume_icon_alpha(lx, d_y, event.muted, norm);
                        if cov > 0.0 {
                            if is_slash {
                                blend_local(lx, ly, 1.0, 0.36, 0.38, cov * 0.96);
                            } else {
                                blend_local(lx, ly, 0.96, 0.97, 0.99, cov * 0.94);
                            }
                        }
                    }
                    OsdKind::Brightness => {
                        let cov = brightness_icon_alpha(lx, d_y, norm);
                        if cov > 0.0 {
                            blend_local(lx, ly, 0.98, 0.98, 0.99, cov * 0.95);
                        }
                    }
                    OsdKind::MediaPlayPause => {
                        let cov = media_icon_alpha(lx, d_y, event.playing.unwrap_or(true));
                        if cov > 0.0 {
                            blend_local(lx, ly, 0.96, 0.97, 0.99, cov * 0.94);
                        }
                    }
                }
                lx += step;
            }
            ly += step;
        }

        // 3. Draw 16 classic macOS pill segments for Volume / Brightness
        if matches!(event.kind, OsdKind::Volume | OsdKind::Brightness) {
            let segments = 16;
            let bar_w = 152.0;
            let gap = 2.6;
            let seg_w = (bar_w - gap * (segments - 1) as f32) / segments as f32;
            let seg_h = 8.5_f32;
            let bar_y = 58.0_f32;
            let start_x = -bar_w * 0.5;
            let active_float = if event.muted { 0.0 } else { norm * segments as f32 };

            for i in 0..segments {
                let fill = (active_float - i as f32).clamp(0.0, 1.0);
                let scx = start_x + i as f32 * (seg_w + gap) + seg_w * 0.5;
                let y0 = (bar_y - seg_h * 0.5 - 2.0).floor();
                let y1 = (bar_y + seg_h * 0.5 + 2.0).ceil();
                let x0 = (scx - seg_w * 0.5 - 2.0).floor();
                let x1 = (scx + seg_w * 0.5 + 2.0).ceil();

                let mut py = y0;
                while py <= y1 {
                    let mut px = x0;
                    while px <= x1 {
                        let d = sd_rounded_box(px - scx, py - bar_y, seg_w * 0.5, seg_h * 0.5, 2.2);
                        let cov = (0.7 - d).clamp(0.0, 1.0);
                        if cov > 0.0 {
                            // Subtle dark pill track
                            let track_a = 0.22 * cov;
                            let lit_a = fill * 0.96 * cov;
                            if lit_a > 0.005 {
                                blend_local(px, py, 0.98, 0.98, 1.0, lit_a);
                            } else {
                                blend_local(px, py, 0.05, 0.06, 0.08, track_a * 2.2);
                                blend_local(px, py, 1.0, 1.0, 1.0, 0.14 * cov);
                            }
                        }
                        px += step;
                    }
                    py += step;
                }
            }

            // Crisp small numeric label directly above the segment bar
            let label = if event.muted {
                "Muted".to_string()
            } else {
                format!("{:.0}%", display_value.round())
            };
            self.draw_centered_text(buf, width, height, cx, cy + 36.0 * scale, &label, 14.0 * scale, alpha);
        } else {
            let label = match event.playing {
                Some(true) => "Playing",
                Some(false) => "Paused",
                None => "Play / Pause",
            };
            self.draw_centered_text(buf, width, height, cx, cy + 54.0 * scale, label, 15.0 * scale, alpha);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_centered_text(
        &self,
        buf: &mut [u8],
        width: u32,
        height: u32,
        cx: f32,
        baseline_y: f32,
        text: &str,
        px_size: f32,
        alpha: f32,
    ) {
        let Some(font) = &self.font else { return };
        let scale = PxScale::from(px_size.max(8.0));
        let scaled = font.as_scaled(scale);

        let mut total_w = 0.0_f32;
        let mut prev = None;
        for ch in text.chars() {
            let gid = scaled.glyph_id(ch);
            if let Some(p) = prev {
                total_w += scaled.kern(p, gid);
            }
            total_w += scaled.h_advance(gid);
            prev = Some(gid);
        }

        let mut x = cx - total_w * 0.5;
        let mut prev = None;
        for ch in text.chars() {
            let gid = scaled.glyph_id(ch);
            if let Some(p) = prev {
                x += scaled.kern(p, gid);
            }
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(x, baseline_y));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if px >= 0 && py >= 0 && px < width as i32 && py < height as i32 {
                        let sa = (cov * 0.86 * alpha).clamp(0.0, 1.0);
                        let idx = ((py as u32 * width + px as u32) * 4) as usize;
                        let db = buf[idx] as f32 / 255.0;
                        let dg = buf[idx + 1] as f32 / 255.0;
                        let dr = buf[idx + 2] as f32 / 255.0;
                        let da = buf[idx + 3] as f32 / 255.0;
                        buf[idx] = ((0.95 * sa + db * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
                        buf[idx + 1] = ((0.95 * sa + dg * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
                        buf[idx + 2] = ((0.97 * sa + dr * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
                        buf[idx + 3] = ((sa + da * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
                    }
                });
            }
            x += scaled.h_advance(gid);
            prev = Some(gid);
        }
    }
}

fn sd_rounded_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    let outside = ((qx.max(0.0)).powi(2) + (qy.max(0.0)).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(0.0001)).clamp(0.0, 1.0);
    ((pax - bax * h).powi(2) + (pay - bay * h).powi(2)).sqrt()
}

fn volume_icon_alpha(x: f32, y: f32, muted: bool, norm: f32) -> (f32, bool) {
    // Speaker body (left rectangle + flaring cone)
    let d_box = sd_rounded_box(x + 21.0, y, 8.5, 11.0, 2.5);
    // Cone polygon approximated smoothly between x=-14 and x=-1
    let cone_t = ((x + 14.0) / 14.0).clamp(0.0, 1.0);
    let cone_half_h = 10.0 + cone_t * 15.0;
    let d_cone_x = (-14.0 - x).max(x - 0.0);
    let d_cone_y = y.abs() - cone_half_h;
    let d_cone = d_cone_x.max(d_cone_y);
    let mut d = d_box.min(d_cone);

    // Sound wave arcs (only when not muted)
    if !muted {
        let wave_count = if norm > 0.66 {
            3
        } else if norm > 0.33 {
            2
        } else if norm > 0.01 {
            1
        } else {
            0
        };
        let ang = y.atan2(x - 2.0).abs();
        let dist = ((x - 2.0).powi(2) + y.powi(2)).sqrt();
        for w in 0..wave_count {
            let r = 13.0 + w as f32 * 9.5;
            if ang < 0.78 {
                let dw = (dist - r).abs() - 2.2;
                d = d.min(dw);
            } else {
                // Rounded arc endcaps
                for sign in [-1.0_f32, 1.0_f32] {
                    let cap_x = 2.0 + r * 0.78_f32.cos();
                    let cap_y = sign * r * 0.78_f32.sin();
                    let dc = ((x - cap_x).powi(2) + (y - cap_y).powi(2)).sqrt() - 2.2;
                    d = d.min(dc);
                }
            }
        }
    }

    let cov = (0.8 - d).clamp(0.0, 1.0);
    if muted {
        let d_slash = sd_segment(x, y, -28.0, -28.0, 28.0, 28.0) - 2.9;
        let slash_cov = (0.8 - d_slash).clamp(0.0, 1.0);
        if slash_cov > 0.1 {
            return (slash_cov, true);
        }
    }
    (cov, false)
}

fn brightness_icon_alpha(x: f32, y: f32, norm: f32) -> f32 {
    // Center glowing sun disc
    let r_disc = 11.5 + norm * 2.5;
    let mut d = (x * x + y * y).sqrt() - r_disc;

    // Subtle rotation tied to brightness gives a tactile Apple Watch/Mac feel
    let rot = norm * (PI / 4.0);
    let ray_inner = r_disc + 6.0;
    let ray_outer = r_disc + 12.0 + norm * 5.0;

    for i in 0..8 {
        let a = rot + (i as f32 / 8.0) * TAU;
        let ax = a.cos() * ray_inner;
        let ay = a.sin() * ray_inner;
        let bx = a.cos() * ray_outer;
        let by = a.sin() * ray_outer;
        let dr = sd_segment(x, y, ax, ay, bx, by) - 2.8;
        d = d.min(dr);
    }

    (0.8 - d).clamp(0.0, 1.0)
}

fn media_icon_alpha(x: f32, y: f32, playing: bool) -> f32 {
    let d = if playing {
        // Two rounded pause bars when actively playing (indicates pause)
        let left = sd_rounded_box(x + 11.0, y, 6.5, 22.0, 3.0);
        let right = sd_rounded_box(x - 11.0, y, 6.5, 22.0, 3.0);
        left.min(right)
    } else {
        // Play triangle
        let t = ((x + 16.0) / 38.0).clamp(0.0, 1.0);
        let half_h = (1.0 - t) * 24.0;
        let dx = (-16.0 - x).max(x - 22.0);
        let dy = y.abs() - half_h;
        dx.max(dy)
    };
    (0.8 - d).clamp(0.0, 1.0)
}
