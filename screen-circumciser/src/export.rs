use crate::types::{Annotation, ShapeKind};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use anyhow::{Context, Result};
use egui::{Color32, Pos2, Rect};
use image::{imageops, ImageFormat, Rgba, RgbaImage};
use std::path::Path;

/// Crop an image using a polygon (freeform lasso snip), setting outside pixels to transparent.
pub fn crop_freeform(src: &RgbaImage, polygon: &[Pos2]) -> RgbaImage {
    if polygon.len() < 3 {
        return src.clone();
    }
    let (sw, sh) = src.dimensions();
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for p in polygon {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }

    let x0 = (min_x.floor() as i32).clamp(0, sw as i32 - 1) as u32;
    let y0 = (min_y.floor() as i32).clamp(0, sh as i32 - 1) as u32;
    let x1 = (max_x.ceil() as i32).clamp(x0 as i32 + 1, sw as i32) as u32;
    let y1 = (max_y.ceil() as i32).clamp(y0 as i32 + 1, sh as i32) as u32;
    let cw = (x1 - x0).max(1);
    let ch = (y1 - y0).max(1);

    let mut out = RgbaImage::from_pixel(cw, ch, Rgba([0, 0, 0, 0]));
    for y in 0..ch {
        let py = (y0 + y) as f32 + 0.5;
        for x in 0..cw {
            let px = (x0 + x) as f32 + 0.5;
            if point_in_polygon(px, py, polygon) {
                out.put_pixel(x, y, *src.get_pixel(x0 + x, y0 + y));
            }
        }
    }
    out
}

pub fn crop_rect(src: &RgbaImage, rect: Rect) -> RgbaImage {
    let (sw, sh) = src.dimensions();
    let x0 = (rect.min.x.round() as i32).clamp(0, sw.saturating_sub(1) as i32) as u32;
    let y0 = (rect.min.y.round() as i32).clamp(0, sh.saturating_sub(1) as i32) as u32;
    let x1 = (rect.max.x.round() as i32).clamp(x0 as i32 + 1, sw as i32) as u32;
    let y1 = (rect.max.y.round() as i32).clamp(y0 as i32 + 1, sh as i32) as u32;
    imageops::crop_imm(src, x0, y0, x1 - x0, y1 - y0).to_image()
}

/// Flatten base image + all annotations into a crisp full-resolution `RgbaImage`.
pub fn render_flattened(base: &RgbaImage, annotations: &[Annotation], add_outline: bool) -> RgbaImage {
    let mut canvas = base.clone();
    let font = load_system_font();

    for ann in annotations {
        match ann {
            Annotation::Redact {
                rect,
                pixelate,
                block_size,
            } => {
                apply_redact(&mut canvas, *rect, *pixelate, (*block_size).max(4));
            }
            Annotation::Stroke {
                points,
                color,
                width,
                highlighter,
            } => {
                let col = if *highlighter {
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 105)
                } else {
                    *color
                };
                if points.len() == 1 {
                    draw_filled_circle(&mut canvas, points[0].x, points[0].y, width * 0.5, col);
                } else {
                    for seg in points.windows(2) {
                        draw_thick_line(&mut canvas, seg[0], seg[1], *width, col);
                    }
                }
            }
            Annotation::Shape {
                kind,
                start,
                end,
                color,
                width,
                filled,
            } => match kind {
                ShapeKind::Rectangle => {
                    let r = Rect::from_two_pos(*start, *end);
                    draw_rect_shape(&mut canvas, r, *width, *color, *filled);
                }
                ShapeKind::Ellipse => {
                    let r = Rect::from_two_pos(*start, *end);
                    draw_ellipse_shape(&mut canvas, r, *width, *color, *filled);
                }
                ShapeKind::Line => {
                    draw_thick_line(&mut canvas, *start, *end, *width, *color);
                }
                ShapeKind::Arrow => {
                    draw_arrow(&mut canvas, *start, *end, *width, *color);
                }
            },
            Annotation::Text {
                pos,
                text,
                color,
                size,
            } => {
                if let Some(ref f) = font {
                    draw_text(&mut canvas, f, *pos, text, *size, *color);
                }
            }
        }
    }

    if add_outline {
        let (w, h) = canvas.dimensions();
        let border = Color32::from_rgb(96, 205, 255);
        draw_rect_shape(
            &mut canvas,
            Rect::from_min_max(Pos2::new(1.0, 1.0), Pos2::new(w as f32 - 2.0, h as f32 - 2.0)),
            2.0,
            border,
            false,
        );
    }

    canvas
}

pub fn save_image(img: &RgbaImage, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create dir {}", parent.display()))?;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_else(|| "png".into());
    match ext.as_str() {
        "jpg" | "jpeg" => {
            let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
            rgb.save_with_format(path, ImageFormat::Jpeg)
                .with_context(|| format!("failed to save JPEG {}", path.display()))?;
        }
        _ => {
            img.save_with_format(path, ImageFormat::Png)
                .with_context(|| format!("failed to save PNG {}", path.display()))?;
        }
    }
    Ok(())
}

fn load_system_font() -> Option<FontArc> {
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    ];
    for p in CANDIDATES {
        if let Ok(bytes) = std::fs::read(p) {
            if let Ok(font) = FontArc::try_from_vec(bytes) {
                return Some(font);
            }
        }
    }
    None
}

fn point_in_polygon(px: f32, py: f32, poly: &[Pos2]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let xi = poly[i].x;
        let yi = poly[i].y;
        let xj = poly[j].x;
        let yj = poly[j].y;
        let intersect = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi).abs().max(0.0001) * (yj - yi).signum()) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn blend_pixel(img: &mut RgbaImage, x: i32, y: i32, color: Color32, coverage: f32) {
    let (w, h) = img.dimensions();
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let src_a = (color.a() as f32 / 255.0) * coverage.clamp(0.0, 1.0);
    if src_a <= 0.001 {
        return;
    }
    let dst = img.get_pixel_mut(x as u32, y as u32);
    let dst_a = dst[3] as f32 / 255.0;
    let out_a = src_a + dst_a * (1.0 - src_a);
    if out_a <= 0.001 {
        return;
    }
    let blend = |sc: u8, dc: u8| -> u8 {
        ((sc as f32 * src_a + dc as f32 * dst_a * (1.0 - src_a)) / out_a)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    dst[0] = blend(color.r(), dst[0]);
    dst[1] = blend(color.g(), dst[1]);
    dst[2] = blend(color.b(), dst[2]);
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn draw_filled_circle(img: &mut RgbaImage, cx: f32, cy: f32, radius: f32, color: Color32) {
    let r = radius.max(0.5);
    let x0 = (cx - r - 1.0).floor() as i32;
    let x1 = (cx + r + 1.0).ceil() as i32;
    let y0 = (cy - r - 1.0).floor() as i32;
    let y1 = (cy + r + 1.0).ceil() as i32;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= r + 0.8 {
                let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
                blend_pixel(img, x, y, color, cov);
            }
        }
    }
}

fn draw_thick_line(img: &mut RgbaImage, a: Pos2, b: Pos2, width: f32, color: Color32) {
    let r = (width * 0.5).max(0.5);
    let ab = b - a;
    let len_sq = ab.length_sq();
    let x0 = (a.x.min(b.x) - r - 1.0).floor() as i32;
    let x1 = (a.x.max(b.x) + r + 1.0).ceil() as i32;
    let y0 = (a.y.min(b.y) - r - 1.0).floor() as i32;
    let y1 = (a.y.max(b.y) + r + 1.0).ceil() as i32;

    for y in y0..=y1 {
        for x in x0..=x1 {
            let p = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
            let t = if len_sq < 0.0001 {
                0.0
            } else {
                ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0)
            };
            let proj = a + ab * t;
            let dist = p.distance(proj);
            if dist <= r + 0.8 {
                let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
                blend_pixel(img, x, y, color, cov);
            }
        }
    }
}

fn draw_rect_shape(img: &mut RgbaImage, rect: Rect, width: f32, color: Color32, filled: bool) {
    if filled {
        let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 80);
        let x0 = rect.min.x.floor() as i32;
        let x1 = rect.max.x.ceil() as i32;
        let y0 = rect.min.y.floor() as i32;
        let y1 = rect.max.y.ceil() as i32;
        for y in y0..=y1 {
            for x in x0..=x1 {
                blend_pixel(img, x, y, fill, 1.0);
            }
        }
    }
    let tl = rect.left_top();
    let tr = rect.right_top();
    let br = rect.right_bottom();
    let bl = rect.left_bottom();
    draw_thick_line(img, tl, tr, width, color);
    draw_thick_line(img, tr, br, width, color);
    draw_thick_line(img, br, bl, width, color);
    draw_thick_line(img, bl, tl, width, color);
}

fn draw_ellipse_shape(img: &mut RgbaImage, rect: Rect, width: f32, color: Color32, filled: bool) {
    let cx = rect.center().x;
    let cy = rect.center().y;
    let rx = (rect.width() * 0.5).max(1.0);
    let ry = (rect.height() * 0.5).max(1.0);

    if filled {
        let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 80);
        let x0 = (rect.min.x - 1.0).floor() as i32;
        let x1 = (rect.max.x + 1.0).ceil() as i32;
        let y0 = (rect.min.y - 1.0).floor() as i32;
        let y1 = (rect.max.y + 1.0).ceil() as i32;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let nx = (x as f32 + 0.5 - cx) / rx;
                let ny = (y as f32 + 0.5 - cy) / ry;
                if nx * nx + ny * ny <= 1.0 {
                    blend_pixel(img, x, y, fill, 1.0);
                }
            }
        }
    }

    let steps = 72;
    let mut prev = Pos2::new(cx + rx, cy);
    for i in 1..=steps {
        let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
        let curr = Pos2::new(cx + a.cos() * rx, cy + a.sin() * ry);
        draw_thick_line(img, prev, curr, width, color);
        prev = curr;
    }
}

fn draw_arrow(img: &mut RgbaImage, start: Pos2, end: Pos2, width: f32, color: Color32) {
    draw_thick_line(img, start, end, width, color);
    let dir = (end - start).normalized();
    if dir.length_sq() < 0.001 {
        return;
    }
    let head_len = (width * 4.2).max(14.0);
    let angle = 0.52_f32;
    let rot = |v: egui::Vec2, a: f32| -> egui::Vec2 {
        egui::vec2(v.x * a.cos() - v.y * a.sin(), v.x * a.sin() + v.y * a.cos())
    };
    let left = end - rot(dir, angle) * head_len;
    let right = end - rot(dir, -angle) * head_len;
    draw_thick_line(img, end, left, width, color);
    draw_thick_line(img, end, right, width, color);
}

fn apply_redact(img: &mut RgbaImage, rect: Rect, pixelate: bool, block: u32) {
    let (w, h) = img.dimensions();
    let x0 = (rect.min.x.floor() as i32).clamp(0, w as i32) as u32;
    let y0 = (rect.min.y.floor() as i32).clamp(0, h as i32) as u32;
    let x1 = (rect.max.x.ceil() as i32).clamp(0, w as i32) as u32;
    let y1 = (rect.max.y.ceil() as i32).clamp(0, h as i32) as u32;

    if !pixelate {
        for y in y0..y1 {
            for x in x0..x1 {
                img.put_pixel(x, y, Rgba([12, 12, 14, 255]));
            }
        }
        return;
    }

    let mut by = y0;
    while by < y1 {
        let mut bx = x0;
        let bh = block.min(y1 - by);
        while bx < x1 {
            let bw = block.min(x1 - bx);
            let mut sum = [0u64; 4];
            let mut count = 0u64;
            for y in by..(by + bh) {
                for x in bx..(bx + bw) {
                    let p = img.get_pixel(x, y);
                    sum[0] += p[0] as u64;
                    sum[1] += p[1] as u64;
                    sum[2] += p[2] as u64;
                    sum[3] += p[3] as u64;
                    count += 1;
                }
            }
            if count > 0 {
                let avg = Rgba([
                    (sum[0] / count) as u8,
                    (sum[1] / count) as u8,
                    (sum[2] / count) as u8,
                    (sum[3] / count) as u8,
                ]);
                for y in by..(by + bh) {
                    for x in bx..(bx + bw) {
                        img.put_pixel(x, y, avg);
                    }
                }
            }
            bx += block;
        }
        by += block;
    }
}

fn draw_text(img: &mut RgbaImage, font: &FontArc, pos: Pos2, text: &str, size: f32, color: Color32) {
    let scale = PxScale::from(size.max(8.0));
    let scaled = font.as_scaled(scale);
    let mut cursor_y = pos.y + scaled.ascent();

    for line in text.lines() {
        let mut cursor_x = pos.x;
        let mut prev_glyph = None;
        for ch in line.chars() {
            let gid = scaled.glyph_id(ch);
            if let Some(prev) = prev_glyph {
                cursor_x += scaled.kern(prev, gid);
            }
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(cursor_x, cursor_y));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    blend_pixel(img, px, py, color, cov);
                });
            }
            cursor_x += scaled.h_advance(gid);
            prev_glyph = Some(gid);
        }
        cursor_y += scaled.height() + scaled.line_gap();
    }
}
