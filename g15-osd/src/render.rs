use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

pub const SURFACE_W: u32 = 256;
pub const SURFACE_H: u32 = 256;
const CARD_SIZE: f32 = 208.0;
const CARD_RADIUS: f32 = 24.0;

// Cyberpunk 2077 × macOS frosted-glass palette
const CYAN: (f32, f32, f32) = (0.00, 0.94, 1.00); // #00F0FF
const MAGENTA: (f32, f32, f32) = (1.00, 0.00, 0.67); // #FF00AA
const CYBER_RED: (f32, f32, f32) = (1.00, 0.16, 0.43); // #FF2A6D
const CYBER_YELLOW: (f32, f32, f32) = (0.99, 0.93, 0.04); // #FCEE0A
const CYBER_ORANGE: (f32, f32, f32) = (1.00, 0.42, 0.05); // #FF6B0D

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
            "/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        ];
        let font = candidates.iter().find_map(|p| {
            let bytes = std::fs::read(p).ok()?;
            FontArc::try_from_vec(bytes).ok()
        });
        Self { font }
    }

    /// Render a single macOS-squircle × Cyberpunk frame into premultiplied ARGB8888.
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

        // Pick theme accent gradient based on OSD type
        let (accent_a, accent_b) = match event.kind {
            OsdKind::Volume if event.muted => (CYBER_RED, MAGENTA),
            OsdKind::Volume => (CYAN, MAGENTA),
            OsdKind::Brightness => (CYBER_YELLOW, CYBER_ORANGE),
            OsdKind::MediaPlayPause => (MAGENTA, CYAN),
        };

        buf.fill(0);

        // 1. Soft neon ambient halo + frosted dark obsidian cyber-glass + dual-tone rim
        for y in 0..height {
            let ly = (y as f32 + 0.5 - cy) * inv_scale;
            let scanline = if (y % 3) == 0 { 0.88 } else { 1.0 };
            for x in 0..width {
                let lx = (x as f32 + 0.5 - cx) * inv_scale;
                let diag = (((lx + half) / CARD_SIZE) * 0.55 + ((ly + half) / CARD_SIZE) * 0.45)
                    .clamp(0.0, 1.0);
                let rim_col = lerp_rgb(accent_a, accent_b, diag);

                let d_card = sd_rounded_box(lx, ly, half, half, CARD_RADIUS);
                let d_shadow = sd_rounded_box(lx, ly - 3.0, half, half, CARD_RADIUS);

                let mut pr = 0.0_f32;
                let mut pg = 0.0_f32;
                let mut pb = 0.0_f32;
                let mut pa = 0.0_f32;

                // Soft neon outer aura + depth shadow
                if d_shadow < 20.0 && d_card > -1.0 {
                    let s = ((20.0 - d_shadow) / 20.0).clamp(0.0, 1.0);
                    let glow_a = s * s * 0.24 * alpha;
                    pr = rim_col.0 * glow_a * 0.7;
                    pg = rim_col.1 * glow_a * 0.7;
                    pb = rim_col.2 * glow_a * 0.7;
                    pa = (s * s * 0.34 * alpha).max(glow_a);
                }

                // Translucent obsidian cyber-glass body (lets Hyprland blur shine right through!)
                if d_card < 1.3 {
                    let cov = (0.75 - d_card).clamp(0.0, 1.0);
                    let grad_t = ((ly + half) / CARD_SIZE).clamp(0.0, 1.0);

                    let base_r = (14.0 + grad_t * 10.0) * scanline / 255.0;
                    let base_g = (14.0 + (1.0 - grad_t) * 8.0) * scanline / 255.0;
                    let base_b = (28.0 + (1.0 - grad_t) * 14.0) * scanline / 255.0;
                    let card_a = 0.76 * cov * alpha;

                    pr = base_r * card_a + pr * (1.0 - card_a);
                    pg = base_g * card_a + pg * (1.0 - card_a);
                    pb = base_b * card_a + pb * (1.0 - card_a);
                    pa = card_a + pa * (1.0 - card_a);

                    // Top subtle inner neon wash
                    if grad_t < 0.35 {
                        let wash = (1.0 - grad_t / 0.35) * 0.08 * cov * alpha;
                        pr = accent_a.0 * wash + pr * (1.0 - wash);
                        pg = accent_a.1 * wash + pg * (1.0 - wash);
                        pb = accent_a.2 * wash + pb * (1.0 - wash);
                        pa = wash + pa * (1.0 - wash);
                    }

                    // Razor-sharp dual-tone glowing neon rim
                    let rim = (1.0 - (d_card + 0.7).abs() / 1.35).clamp(0.0, 1.0);
                    if rim > 0.0 {
                        let ra = (0.82 * rim * cov * alpha).clamp(0.0, 1.0);
                        pr = rim_col.0 * ra + pr * (1.0 - ra);
                        pg = rim_col.1 * ra + pg * (1.0 - ra);
                        pb = rim_col.2 * ra + pb * (1.0 - ra);
                        pa = ra + pa * (1.0 - ra);
                    }
                }

                if pa > 0.001 {
                    let idx = ((y * width + x) * 4) as usize;
                    buf[idx] = (pb.clamp(0.0, 1.0) * 255.0) as u8;
                    buf[idx + 1] = (pg.clamp(0.0, 1.0) * 255.0) as u8;
                    buf[idx + 2] = (pr.clamp(0.0, 1.0) * 255.0) as u8;
                    buf[idx + 3] = (pa.clamp(0.0, 1.0) * 255.0) as u8;
                }
            }
        }

        // Foreground blend helper in local card space
        let mut blend_local = |lx: f32, ly: f32, c: (f32, f32, f32), a: f32| {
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

            buf[idx] = ((c.2 * sa + db * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
            buf[idx + 1] = ((c.1 * sa + dg * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
            buf[idx + 2] = ((c.0 * sa + dr * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
            buf[idx + 3] = ((sa + da * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
        };

        let norm = (display_value / 100.0).clamp(0.0, 1.0);
        let step = 0.5 / scale.max(0.5);

        // 2. Micro corner cyber HUD bracket accents inside the squircle
        let b_off = half - 18.0;
        let b_len = 10.0;
        let corners = [
            (-b_off, -b_off, 1.0, 1.0, accent_a),
            (b_off, -b_off, -1.0, 1.0, accent_b),
            (-b_off, b_off, 1.0, -1.0, accent_a),
            (b_off, b_off, -1.0, -1.0, accent_b),
        ];
        for (kx, ky, dx, dy, col) in corners {
            let mut t = 0.0_f32;
            while t <= b_len {
                blend_local(kx + t * dx, ky, col, 0.72);
                blend_local(kx, ky + t * dy, col, 0.72);
                t += step;
            }
        }

        // 3. Crisp angular Cyberpunk icons with subtle neon glow bloom
        let icon_cy = -24.0;
        let mut ly = icon_cy - 54.0;
        while ly <= icon_cy + 54.0 {
            let mut lx = -54.0;
            while lx <= 54.0 {
                let dy = ly - icon_cy;
                match event.kind {
                    OsdKind::Volume => {
                        let (dist, is_slash, is_wave) = cyber_volume_sdf(lx, dy, event.muted, norm);
                        if dist < 5.5 {
                            let base_col = if is_slash {
                                CYBER_RED
                            } else if is_wave {
                                MAGENTA
                            } else {
                                CYAN
                            };
                            if dist < 0.8 {
                                let cov = (0.8 - dist).clamp(0.0, 1.0);
                                let hot = lerp_rgb(base_col, (1.0, 1.0, 1.0), 0.25);
                                blend_local(lx, ly, hot, cov * 0.96);
                            } else {
                                let g = ((5.5 - dist) / 5.5).clamp(0.0, 1.0);
                                blend_local(lx, ly, base_col, g * g * 0.24);
                            }
                        }
                    }
                    OsdKind::Brightness => {
                        let (dist, is_ray) = cyber_sun_sdf(lx, dy, norm);
                        if dist < 6.0 {
                            let base_col = if is_ray { CYBER_ORANGE } else { CYBER_YELLOW };
                            if dist < 0.8 {
                                let cov = (0.8 - dist).clamp(0.0, 1.0);
                                let hot = lerp_rgb(base_col, (1.0, 1.0, 1.0), if is_ray { 0.12 } else { 0.22 });
                                blend_local(lx, ly, hot, cov * 0.96);
                            } else {
                                let g = ((6.0 - dist) / 6.0).clamp(0.0, 1.0);
                                blend_local(lx, ly, base_col, g * g * 0.26);
                            }
                        }
                    }
                    OsdKind::MediaPlayPause => {
                        let dist = cyber_media_sdf(lx, dy, event.playing.unwrap_or(true));
                        if dist < 6.0 {
                            let mix = ((lx + 24.0) / 48.0).clamp(0.0, 1.0);
                            let base_col = lerp_rgb(accent_a, accent_b, mix);
                            if dist < 0.8 {
                                let cov = (0.8 - dist).clamp(0.0, 1.0);
                                blend_local(lx, ly, lerp_rgb(base_col, (1.0, 1.0, 1.0), 0.22), cov * 0.96);
                            } else {
                                let g = ((6.0 - dist) / 6.0).clamp(0.0, 1.0);
                                blend_local(lx, ly, base_col, g * g * 0.26);
                            }
                        }
                    }
                }
                lx += step;
            }
            ly += step;
        }

        // 4. 16 classic macOS pill segments rendered as glowing neon Cyberpunk LED cells
        if matches!(event.kind, OsdKind::Volume | OsdKind::Brightness) {
            let segments = 16;
            let bar_w = 156.0;
            let gap = 2.8;
            let seg_w = (bar_w - gap * (segments - 1) as f32) / segments as f32;
            let seg_h = 9.0_f32;
            let bar_y = 60.0_f32;
            let start_x = -bar_w * 0.5;
            let active_float = if event.muted { 0.0 } else { norm * segments as f32 };

            for i in 0..segments {
                let frac = i as f32 / (segments - 1) as f32;
                let seg_col = lerp_rgb(accent_a, accent_b, frac);
                let fill = (active_float - i as f32).clamp(0.0, 1.0);
                let scx = start_x + i as f32 * (seg_w + gap) + seg_w * 0.5;
                let y0 = (bar_y - seg_h * 0.5 - 3.5).floor();
                let y1 = (bar_y + seg_h * 0.5 + 3.5).ceil();
                let x0 = (scx - seg_w * 0.5 - 3.0).floor();
                let x1 = (scx + seg_w * 0.5 + 3.0).ceil();

                let mut py = y0;
                while py <= y1 {
                    let mut px = x0;
                    while px <= x1 {
                        let d = sd_rounded_box(px - scx, py - bar_y, seg_w * 0.5, seg_h * 0.5, 1.6);
                        if fill > 0.01 && d >= 0.0 && d < 3.5 {
                            let glow = ((3.5 - d) / 3.5).clamp(0.0, 1.0);
                            blend_local(px, py, seg_col, glow * glow * 0.28 * fill);
                        } else if d < 0.7 {
                            let cov = (0.7 - d).clamp(0.0, 1.0);
                            if fill > 0.005 {
                                let core = lerp_rgb(seg_col, (1.0, 1.0, 1.0), 0.18);
                                blend_local(px, py, core, fill * 0.96 * cov);
                            } else {
                                // Unlit dark cyber track cell
                                blend_local(px, py, (0.04, 0.05, 0.09), 0.70 * cov);
                                blend_local(px, py, seg_col, 0.14 * cov);
                            }
                        }
                        px += step;
                    }
                    py += step;
                }
            }

            let label = if event.muted {
                "VOL // MUTED".to_string()
            } else if event.kind == OsdKind::Volume {
                format!("VOL // {:.0}%", display_value.round())
            } else {
                format!("LUM // {:.0}%", display_value.round())
            };
            self.draw_centered_text(
                buf,
                width,
                height,
                cx,
                cy + 39.0 * scale,
                &label,
                12.5 * scale,
                accent_a,
                alpha,
            );
        } else {
            let label = match event.playing {
                Some(true) => "SYS // PLAYING",
                Some(false) => "SYS // PAUSED",
                None => "SYS // TOGGLE",
            };
            self.draw_centered_text(
                buf,
                width,
                height,
                cx,
                cy + 56.0 * scale,
                label,
                13.0 * scale,
                accent_a,
                alpha,
            );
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
        color: (f32, f32, f32),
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
        let bright = lerp_rgb(color, (1.0, 1.0, 1.0), 0.35);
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
                        let sa = (cov * 0.94 * alpha).clamp(0.0, 1.0);
                        let idx = ((py as u32 * width + px as u32) * 4) as usize;
                        let db = buf[idx] as f32 / 255.0;
                        let dg = buf[idx + 1] as f32 / 255.0;
                        let dr = buf[idx + 2] as f32 / 255.0;
                        let da = buf[idx + 3] as f32 / 255.0;
                        buf[idx] = ((bright.2 * sa + db * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
                        buf[idx + 1] = ((bright.1 * sa + dg * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
                        buf[idx + 2] = ((bright.0 * sa + dr * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
                        buf[idx + 3] = ((sa + da * (1.0 - sa)).clamp(0.0, 1.0) * 255.0) as u8;
                    }
                });
            }
            x += scaled.h_advance(gid);
            prev = Some(gid);
        }
    }
}

fn lerp_rgb(a: (f32, f32, f32), b: (f32, f32, f32), t: f32) -> (f32, f32, f32) {
    let t = t.clamp(0.0, 1.0);
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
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

fn sd_hexagon(px: f32, py: f32, r: f32) -> f32 {
    // Inigo Quilez exact regular hexagon SDF
    let kx = -0.866_025_4_f32;
    let ky = 0.5_f32;
    let kz = 0.577_350_3_f32;
    let mut x = px.abs();
    let mut y = py.abs();
    let d = 2.0 * (kx * x + ky * y).min(0.0);
    x -= d * kx;
    y -= d * ky;
    x -= x.clamp(-kz * r, kz * r);
    y -= r;
    let len = (x * x + y * y).sqrt();
    len * y.signum()
}

/// Angular cyberpunk speaker + sharp chevron sound waves + jagged neon slash on mute.
/// Returns `(sdf_dist, is_slash, is_wave)`.
fn cyber_volume_sdf(x: f32, y: f32, muted: bool, norm: f32) -> (f32, bool, bool) {
    // Chamfered cyber speaker housing
    let d_box = sd_rounded_box(x + 22.0, y, 8.5, 11.0, 1.5);
    let cone_t = ((x + 15.0) / 14.0).clamp(0.0, 1.0);
    let cone_half_h = 10.5 + cone_t * 16.0;
    let d_cone = ((-15.0 - x).max(x - -1.0)).max(y.abs() - cone_half_h);
    let d_speaker = d_box.min(d_cone);

    // Sharp angular chevron sound waves (matches cyberpunk aesthetic!)
    let mut d_waves = 999.0_f32;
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
        for w in 0..wave_count {
            let ox = 10.0 + w as f32 * 9.5;
            let h = 11.0 + w as f32 * 6.5;
            let tip_x = ox + 7.0;
            let seg_top = sd_segment(x, y, ox, -h, tip_x, 0.0) - 2.3;
            let seg_bot = sd_segment(x, y, tip_x, 0.0, ox, h) - 2.3;
            d_waves = d_waves.min(seg_top.min(seg_bot));
        }
    }

    if muted {
        let d_slash = sd_segment(x, y, -30.0, -30.0, 30.0, 30.0) - 3.0;
        let d_x2 = sd_segment(x, y, 12.0, -14.0, 30.0, 4.0) - 2.2;
        let d_x3 = sd_segment(x, y, 30.0, -14.0, 12.0, 4.0) - 2.2;
        let d_alert = d_slash.min(d_x2.min(d_x3));
        if d_alert < d_speaker {
            return (d_alert, true, false);
        }
    }

    if d_waves < d_speaker {
        (d_waves, false, true)
    } else {
        (d_speaker, false, false)
    }
}

/// Cyber hexagon core sun + 8 sharp diamond-blade rays rotating with brightness.
/// Returns `(sdf_dist, is_ray)`.
fn cyber_sun_sdf(x: f32, y: f32, norm: f32) -> (f32, bool) {
    let r_hex = 12.0 + norm * 2.5;
    let rot = norm * (PI / 4.0);
    let rc = rot.cos();
    let rs = rot.sin();
    let rx = x * rc - y * rs;
    let ry = x * rs + y * rc;
    let d_core = sd_hexagon(rx, ry, r_hex);

    let mut d_rays = 999.0_f32;
    let inner = r_hex + 6.5;
    let outer = r_hex + 14.0 + norm * 5.5;
    for i in 0..8 {
        let a = rot + (i as f32 / 8.0) * TAU;
        let ax = a.cos() * inner;
        let ay = a.sin() * inner;
        let bx = a.cos() * outer;
        let by = a.sin() * outer;
        let dr = sd_segment(x, y, ax, ay, bx, by) - 2.2;
        d_rays = d_rays.min(dr);
    }

    if d_rays < d_core {
        (d_rays, true)
    } else {
        (d_core, false)
    }
}

/// Sharp chamfered Cyberpunk media play / pause icon.
fn cyber_media_sdf(x: f32, y: f32, playing: bool) -> f32 {
    if playing {
        let left = sd_rounded_box(x + 11.5, y, 6.2, 23.0, 1.5);
        let right = sd_rounded_box(x - 11.5, y, 6.2, 23.0, 1.5);
        left.min(right)
    } else {
        let t = ((x + 16.0) / 38.0).clamp(0.0, 1.0);
        let half_h = (1.0 - t) * 24.0;
        let dx = (-16.0 - x).max(x - 22.0);
        let dy = y.abs() - half_h;
        dx.max(dy)
    }
}
