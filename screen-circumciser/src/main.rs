mod capture;
mod clipboard;
mod export;
mod theme;
mod types;

use clap::Parser;
use egui::{
    Align, Align2, Color32, ColorImage, CornerRadius, FontId, Key, Layout, Pos2, Rect, RichText,
    Sense, Shape, Stroke, TextureHandle, TextureOptions, Vec2,
};
use image::{imageops, RgbaImage};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use theme::alpha;
use types::{
    dist_point_to_segment, timestamp_filename, Annotation, AppConfig, CaptureMode, ShapeKind, Tool,
    WindowBox, APP_NAME,
};

#[derive(Parser, Debug)]
#[command(name = "screen-circumciser", about = "Screen Circumciser — Windows 11 Snipping Tool for Arch Linux")]
struct Args {
    /// Start directly in rectangular region snip overlay
    #[arg(long)]
    rect: bool,
    /// Start directly in freeform lasso snip overlay
    #[arg(long)]
    freeform: bool,
    /// Start directly in window snip overlay
    #[arg(long)]
    window: bool,
    /// Capture fullscreen immediately into editor
    #[arg(long)]
    full: bool,
    /// Open an existing image file for markup
    #[arg(long)]
    open: Option<PathBuf>,
    /// Launch with simulated desktop screenshot for preview/testing
    #[arg(long)]
    demo: bool,
}

struct Toast {
    text: String,
    is_error: bool,
    until: Instant,
}

struct PendingCapture {
    mode: CaptureMode,
    ready_at: Instant,
    hidden_at: Option<Instant>,
    hypr_handle: Option<capture::HiddenWindowHandle>,
}

struct OverlayState {
    mode: CaptureMode,
    full_image: RgbaImage,
    texture: TextureHandle,
    windows: Vec<WindowBox>,
    drag_start: Option<Pos2>,
    drag_curr: Option<Pos2>,
    lasso: Vec<Pos2>,
    hovered_window: Option<usize>,
}

struct Document {
    image: RgbaImage,
    texture: TextureHandle,
    annotations: Vec<Annotation>,
    redo_stack: Vec<Annotation>,
    saved_path: Option<PathBuf>,
    zoom: f32,
}

struct TextDraft {
    pos: Pos2,
    text: String,
}

struct RecentItem {
    path: PathBuf,
    name: String,
    size_label: String,
}

struct SnipApp {
    config: AppConfig,
    doc: Option<Document>,
    overlay: Option<OverlayState>,
    pending_capture: Option<PendingCapture>,
    demo_mode: bool,

    // Active tool & brush settings
    tool: Tool,
    pen_color: Color32,
    pen_width: f32,
    hl_color: Color32,
    hl_width: f32,
    shape_color: Color32,
    shape_width: f32,
    shape_filled: bool,
    shape_kind: ShapeKind,
    text_color: Color32,
    text_size: f32,
    redact_block: u32,

    // Interactive editing state
    active_stroke: Option<Vec<Pos2>>,
    active_shape: Option<(Pos2, Pos2)>,
    active_redact: Option<Rect>,
    crop_rect: Option<Rect>,
    crop_drag_start: Option<Pos2>,
    text_draft: Option<TextDraft>,
    hovered_pixel: Option<(u32, u32, Color32)>,

    // Modals & UI chrome
    show_settings: bool,
    save_dialog_path: Option<String>,
    open_dialog_path: Option<String>,
    toast: Option<Toast>,
    recents: Vec<RecentItem>,
    startup_action: Option<CaptureMode>,
}

impl SnipApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        args: &Args,
        pre_captured: Option<(CaptureMode, capture::FullCapture)>,
    ) -> Self {
        theme::apply_theme(&cc.egui_ctx);
        let config = AppConfig::load();
        let startup_action = if pre_captured.is_some() {
            None
        } else if args.rect {
            Some(CaptureMode::Rectangle)
        } else if args.freeform {
            Some(CaptureMode::Freeform)
        } else if args.window {
            Some(CaptureMode::Window)
        } else if args.full {
            Some(CaptureMode::Fullscreen)
        } else {
            None
        };

        let mut app = Self {
            config,
            doc: None,
            overlay: None,
            pending_capture: None,
            demo_mode: args.demo,
            tool: Tool::Pen,
            pen_color: theme::PEN_SWATCHES[0],
            pen_width: 3.5,
            hl_color: theme::HIGHLIGHTER_SWATCHES[0],
            hl_width: 18.0,
            shape_color: theme::PEN_SWATCHES[0],
            shape_width: 3.0,
            shape_filled: false,
            shape_kind: ShapeKind::Rectangle,
            text_color: theme::PEN_SWATCHES[0],
            text_size: 24.0,
            redact_block: 14,
            active_stroke: None,
            active_shape: None,
            active_redact: None,
            crop_rect: None,
            crop_drag_start: None,
            text_draft: None,
            hovered_pixel: None,
            show_settings: false,
            save_dialog_path: None,
            open_dialog_path: None,
            toast: None,
            recents: Vec::new(),
            startup_action,
        };

        app.refresh_recents();
        if let Some((mode, full)) = pre_captured {
            if mode == CaptureMode::Fullscreen {
                app.finalize_capture(&cc.egui_ctx, full.image);
            } else {
                let ci = Self::rgba_to_color_image(&full.image);
                let tex = cc.egui_ctx.load_texture("snip_overlay", ci, TextureOptions::LINEAR);
                app.overlay = Some(OverlayState {
                    mode,
                    full_image: full.image,
                    texture: tex,
                    windows: full.windows,
                    drag_start: None,
                    drag_curr: None,
                    lasso: Vec::new(),
                    hovered_window: None,
                });
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        } else if let Some(path) = &args.open {
            app.open_image_file(&cc.egui_ctx, path);
        } else if args.demo && startup_action.is_none() {
            let demo = capture::demo_screenshot();
            app.load_document(&cc.egui_ctx, demo.image, None);
        }
        app
    }

    fn toast(&mut self, text: impl Into<String>, is_error: bool) {
        self.toast = Some(Toast {
            text: text.into(),
            is_error,
            until: Instant::now() + Duration::from_secs(3),
        });
    }

    fn refresh_recents(&mut self) {
        self.recents.clear();
        let Ok(entries) = std::fs::read_dir(&self.config.save_dir) else {
            return;
        };
        let mut files: Vec<_> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let ext = p.extension()?.to_str()?.to_lowercase();
                if matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
                    let meta = e.metadata().ok()?;
                    let mtime = meta.modified().ok()?;
                    Some((p, meta.len(), mtime))
                } else {
                    None
                }
            })
            .collect();
        files.sort_by(|a, b| b.2.cmp(&a.2));
        for (p, len, _) in files.into_iter().take(8) {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let size_label = if len >= 1_048_576 {
                format!("{:.1} MB", len as f64 / 1_048_576.0)
            } else {
                format!("{} KB", (len / 1024).max(1))
            };
            self.recents.push(RecentItem {
                path: p,
                name,
                size_label,
            });
        }
    }

    fn rgba_to_color_image(img: &RgbaImage) -> ColorImage {
        let (w, h) = img.dimensions();
        ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw())
    }

    fn load_document(&mut self, ctx: &egui::Context, img: RgbaImage, saved_path: Option<PathBuf>) {
        let ci = Self::rgba_to_color_image(&img);
        let texture = ctx.load_texture("snip_doc", ci, TextureOptions::LINEAR);
        self.doc = Some(Document {
            image: img,
            texture,
            annotations: Vec::new(),
            redo_stack: Vec::new(),
            saved_path,
            zoom: 1.0,
        });
        self.crop_rect = None;
        self.crop_drag_start = None;
        self.text_draft = None;
        self.active_stroke = None;
        self.active_shape = None;
        self.active_redact = None;
    }

    fn start_capture(&mut self, ctx: &egui::Context, mode: CaptureMode) {
        self.show_settings = false;
        self.save_dialog_path = None;
        self.open_dialog_path = None;
        let delay = self.config.delay_secs;
        let now = Instant::now();
        self.pending_capture = Some(PendingCapture {
            mode,
            ready_at: now + Duration::from_secs(delay as u64),
            hidden_at: None,
            hypr_handle: None,
        });
        ctx.request_repaint();
    }

    fn execute_capture(
        &mut self,
        ctx: &egui::Context,
        mode: CaptureMode,
        hypr_handle: Option<capture::HiddenWindowHandle>,
    ) {
        let cap = if self.demo_mode {
            Ok(capture::demo_screenshot())
        } else {
            capture::capture_screen_for_overlay(self.config.include_cursor)
        };

        // Restore window from hidden workspace back to active workspace as a centered floating window
        if let Some(handle) = hypr_handle {
            capture::hypr_restore_self(handle);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));

        match cap {
            Ok(full) => {
                if mode == CaptureMode::Fullscreen {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    if !self.demo_mode {
                        capture::hypr_ensure_floating_centered(None);
                    }
                    self.finalize_capture(ctx, full.image);
                } else {
                    let ci = Self::rgba_to_color_image(&full.image);
                    let tex = ctx.load_texture("snip_overlay", ci, TextureOptions::LINEAR);
                    self.overlay = Some(OverlayState {
                        mode,
                        full_image: full.image,
                        texture: tex,
                        windows: full.windows,
                        drag_start: None,
                        drag_curr: None,
                        lasso: Vec::new(),
                        hovered_window: None,
                    });
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
            Err(err) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                if !self.demo_mode {
                    capture::hypr_ensure_floating_centered(None);
                }
                self.toast(format!("Capture failed: {err}"), true);
            }
        }
    }

    fn finalize_capture(&mut self, ctx: &egui::Context, img: RgbaImage) {
        self.overlay = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        if !self.demo_mode {
            capture::hypr_ensure_floating_centered(None);
        }
        self.load_document(ctx, img, None);

        if self.config.auto_copy {
            self.copy_current();
        }
        if self.config.auto_save {
            let ext = if self.config.default_format == "jpg" {
                "jpg"
            } else {
                "png"
            };
            let path = self.config.save_dir.join(timestamp_filename(ext));
            self.save_to_path(&path);
        }
    }

    fn cancel_overlay(&mut self, ctx: &egui::Context) {
        self.overlay = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        if !self.demo_mode {
            capture::hypr_ensure_floating_centered(None);
        }
        self.toast("Capture cancelled", false);
    }

    fn copy_current(&mut self) {
        let Some(doc) = &self.doc else { return };
        let flat = export::render_flattened(&doc.image, &doc.annotations, self.config.show_outline);
        match clipboard::copy_image(&flat) {
            Ok(msg) => self.toast(msg, false),
            Err(err) => self.toast(format!("Copy failed: {err}"), true),
        }
    }

    fn save_to_path(&mut self, path: &Path) {
        let Some(doc) = &mut self.doc else { return };
        let flat = export::render_flattened(&doc.image, &doc.annotations, self.config.show_outline);
        match export::save_image(&flat, path) {
            Ok(()) => {
                doc.saved_path = Some(path.to_path_buf());
                self.toast(format!("Saved to {}", path.display()), false);
                self.refresh_recents();
            }
            Err(err) => self.toast(format!("Save failed: {err}"), true),
        }
    }

    fn open_image_file(&mut self, ctx: &egui::Context, path: &Path) {
        match image::open(path) {
            Ok(dyn_img) => {
                self.load_document(ctx, dyn_img.to_rgba8(), Some(path.to_path_buf()));
                self.toast(format!("Opened {}", path.display()), false);
            }
            Err(err) => self.toast(format!("Open failed: {err}"), true),
        }
    }

    fn commit_text_draft(&mut self) {
        if let (Some(draft), Some(doc)) = (self.text_draft.take(), self.doc.as_mut()) {
            if !draft.text.trim().is_empty() {
                doc.annotations.push(Annotation::Text {
                    pos: draft.pos,
                    text: draft.text,
                    color: self.text_color,
                    size: self.text_size,
                });
                doc.redo_stack.clear();
            }
        }
    }

    fn rotate_doc(&mut self, ctx: &egui::Context, cw: bool) {
        let Some(doc) = &self.doc else { return };
        // Flatten before rotating so annotations stay locked to pixels
        let flat = export::render_flattened(&doc.image, &doc.annotations, false);
        let prev_path = doc.saved_path.clone();
        let rotated = if cw {
            imageops::rotate90(&flat)
        } else {
            imageops::rotate270(&flat)
        };
        self.load_document(ctx, rotated, prev_path);
    }

    fn flip_doc(&mut self, ctx: &egui::Context, horizontal: bool) {
        let Some(doc) = &self.doc else { return };
        let flat = export::render_flattened(&doc.image, &doc.annotations, false);
        let prev_path = doc.saved_path.clone();
        let flipped = if horizontal {
            imageops::flip_horizontal(&flat)
        } else {
            imageops::flip_vertical(&flat)
        };
        self.load_document(ctx, flipped, prev_path);
    }

    fn apply_crop(&mut self, ctx: &egui::Context) {
        let (Some(crop), Some(doc)) = (self.crop_rect.take(), self.doc.as_ref()) else {
            return;
        };
        if crop.width() < 8.0 || crop.height() < 8.0 {
            return;
        }
        let flat = export::render_flattened(&doc.image, &doc.annotations, false);
        let cropped = export::crop_rect(&flat, crop);
        let prev_path = doc.saved_path.clone();
        self.load_document(ctx, cropped, prev_path);
        self.tool = Tool::Pen;
        self.toast("Cropped image", false);
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.text_draft.is_some() || self.save_dialog_path.is_some() || self.open_dialog_path.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.text_draft = None;
                self.save_dialog_path = None;
                self.open_dialog_path = None;
            }
            return;
        }

        let (ctrl, n, s, c, z, y, o, esc) = ctx.input(|i| {
            (
                i.modifiers.ctrl || i.modifiers.command,
                i.key_pressed(Key::N),
                i.key_pressed(Key::S),
                i.key_pressed(Key::C),
                i.key_pressed(Key::Z),
                i.key_pressed(Key::Y),
                i.key_pressed(Key::O),
                i.key_pressed(Key::Escape),
            )
        });

        if self.overlay.is_some() {
            if esc {
                self.cancel_overlay(ctx);
            }
            return;
        }

        if ctrl && n {
            self.start_capture(ctx, self.config.capture_mode);
        } else if ctrl && s && self.doc.is_some() {
            let ext = if self.config.default_format == "jpg" { "jpg" } else { "png" };
            let default_path = self.config.save_dir.join(timestamp_filename(ext));
            self.save_dialog_path = Some(default_path.display().to_string());
        } else if ctrl && c && self.doc.is_some() {
            self.copy_current();
        } else if ctrl && z {
            if let Some(doc) = &mut self.doc {
                if let Some(a) = doc.annotations.pop() {
                    doc.redo_stack.push(a);
                }
            }
        } else if ctrl && y {
            if let Some(doc) = &mut self.doc {
                if let Some(a) = doc.redo_stack.pop() {
                    doc.annotations.push(a);
                }
            }
        } else if ctrl && o {
            let hint = self.config.save_dir.display().to_string();
            self.open_dialog_path = Some(hint);
        } else if esc && self.crop_rect.is_some() {
            self.crop_rect = None;
            self.tool = Tool::Pen;
        }
    }

    // ------------------------------------------------------------------
    // Fullscreen Interactive Capture Overlay (Rectangle / Freeform / Window)
    // ------------------------------------------------------------------
    fn draw_overlay(&mut self, ctx: &egui::Context) {
        let Some(ov) = self.overlay.as_mut() else {
            return;
        };

        let mut finish_img: Option<RgbaImage> = None;
        let mut cancel = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::BLACK))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let response = ui.allocate_rect(rect, Sense::click_and_drag());
                let painter = ui.painter_at(rect);

                let (iw, ih) = ov.full_image.dimensions();
                let img_size = egui::vec2(iw as f32, ih as f32);
                let scale_x = rect.width() / img_size.x.max(1.0);
                let scale_y = rect.height() / img_size.y.max(1.0);
                let scale = scale_x.min(scale_y);
                let draw_size = img_size * scale;
                let img_rect = Rect::from_center_size(rect.center(), draw_size);

                let to_img = |p: Pos2| -> Pos2 {
                    Pos2::new(
                        ((p.x - img_rect.min.x) / scale).clamp(0.0, img_size.x),
                        ((p.y - img_rect.min.y) / scale).clamp(0.0, img_size.y),
                    )
                };
                let to_scr = |p: Pos2| -> Pos2 {
                    Pos2::new(img_rect.min.x + p.x * scale, img_rect.min.y + p.y * scale)
                };

                // Draw frozen screenshot
                painter.image(
                    ov.texture.id(),
                    img_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );

                // Dark scrim
                let scrim = Color32::from_rgba_unmultiplied(0, 0, 0, 120);

                match ov.mode {
                    CaptureMode::Rectangle => {
                        if response.drag_started() {
                            ov.drag_start = response.interact_pointer_pos().map(to_img);
                            ov.drag_curr = ov.drag_start;
                        }
                        if response.dragged() {
                            ov.drag_curr = response.interact_pointer_pos().map(to_img);
                        }
                        if response.drag_stopped() {
                            if let (Some(a), Some(b)) = (ov.drag_start.take(), ov.drag_curr.take()) {
                                let sel = Rect::from_two_pos(a, b);
                                if sel.width() >= 6.0 && sel.height() >= 6.0 {
                                    finish_img = Some(export::crop_rect(&ov.full_image, sel));
                                }
                            }
                        }

                        if let (Some(a), Some(b)) = (ov.drag_start, ov.drag_curr) {
                            let sel_img = Rect::from_two_pos(a, b);
                            let sel_scr = Rect::from_min_max(to_scr(sel_img.min), to_scr(sel_img.max));

                            // Dim outside selection using 4 rects
                            painter.rect_filled(Rect::from_min_max(img_rect.min, Pos2::new(img_rect.max.x, sel_scr.min.y)), CornerRadius::ZERO, scrim);
                            painter.rect_filled(Rect::from_min_max(Pos2::new(img_rect.min.x, sel_scr.max.y), img_rect.max), CornerRadius::ZERO, scrim);
                            painter.rect_filled(Rect::from_min_max(Pos2::new(img_rect.min.x, sel_scr.min.y), Pos2::new(sel_scr.min.x, sel_scr.max.y)), CornerRadius::ZERO, scrim);
                            painter.rect_filled(Rect::from_min_max(Pos2::new(sel_scr.max.x, sel_scr.min.y), Pos2::new(img_rect.max.x, sel_scr.max.y)), CornerRadius::ZERO, scrim);

                            painter.rect_stroke(sel_scr, CornerRadius::ZERO, Stroke::new(2.0_f32, theme::ACCENT_BLUE), egui::StrokeKind::Outside);
                            let dim_label = format!("{} × {}", sel_img.width().round() as u32, sel_img.height().round() as u32);
                            let badge = Rect::from_min_size(sel_scr.left_top() + egui::vec2(0.0, -28.0), egui::vec2(96.0, 22.0));
                            painter.rect_filled(badge, CornerRadius::same(4), theme::BG_CHROME);
                            painter.text(badge.center(), Align2::CENTER_CENTER, dim_label, FontId::monospace(11.5), theme::TEXT_PRIMARY);
                        } else {
                            painter.rect_filled(img_rect, CornerRadius::ZERO, scrim);
                            if let Some(hp) = response.hover_pos() {
                                painter.line_segment([Pos2::new(hp.x, img_rect.top()), Pos2::new(hp.x, img_rect.bottom())], Stroke::new(1.0_f32, alpha(theme::ACCENT_BLUE, 140)));
                                painter.line_segment([Pos2::new(img_rect.left(), hp.y), Pos2::new(img_rect.right(), hp.y)], Stroke::new(1.0_f32, alpha(theme::ACCENT_BLUE, 140)));
                            }
                        }
                    }
                    CaptureMode::Freeform => {
                        painter.rect_filled(img_rect, CornerRadius::ZERO, scrim);
                        if response.drag_started() {
                            ov.lasso.clear();
                            if let Some(p) = response.interact_pointer_pos() {
                                ov.lasso.push(to_img(p));
                            }
                        }
                        if response.dragged() {
                            if let Some(p) = response.interact_pointer_pos() {
                                let ip = to_img(p);
                                if ov.lasso.last().map(|l| l.distance(ip) > 2.5).unwrap_or(true) {
                                    ov.lasso.push(ip);
                                }
                            }
                        }
                        if response.drag_stopped() && ov.lasso.len() >= 3 {
                            finish_img = Some(export::crop_freeform(&ov.full_image, &ov.lasso));
                            ov.lasso.clear();
                        }
                        if ov.lasso.len() >= 2 {
                            let mut pts: Vec<Pos2> = ov.lasso.iter().map(|p| to_scr(*p)).collect();
                            pts.push(pts[0]);
                            painter.add(Shape::line(pts, Stroke::new(2.2_f32, theme::ACCENT_BLUE)));
                        }
                    }
                    CaptureMode::Window => {
                        painter.rect_filled(img_rect, CornerRadius::ZERO, scrim);
                        if let Some(hp) = response.hover_pos() {
                            let ip = to_img(hp);
                            ov.hovered_window = ov
                                .windows
                                .iter()
                                .enumerate()
                                .rev()
                                .find(|(_, w)| w.rect.contains(ip))
                                .map(|(i, _)| i);
                        }
                        if let Some(idx) = ov.hovered_window {
                            if let Some(win) = ov.windows.get(idx) {
                                let sr = Rect::from_min_max(to_scr(win.rect.min), to_scr(win.rect.max))
                                    .intersect(img_rect);
                                // Reveal crisp un-dimmed window region
                                let uv = Rect::from_min_max(
                                    Pos2::new(
                                        (win.rect.min.x / img_size.x).clamp(0.0, 1.0),
                                        (win.rect.min.y / img_size.y).clamp(0.0, 1.0),
                                    ),
                                    Pos2::new(
                                        (win.rect.max.x / img_size.x).clamp(0.0, 1.0),
                                        (win.rect.max.y / img_size.y).clamp(0.0, 1.0),
                                    ),
                                );
                                painter.image(ov.texture.id(), sr, uv, Color32::WHITE);
                                painter.rect_stroke(sr, CornerRadius::same(4), Stroke::new(2.5_f32, theme::ACCENT_BLUE), egui::StrokeKind::Inside);

                                let label = if win.title.is_empty() {
                                    win.class.clone()
                                } else {
                                    win.title.clone()
                                };
                                let badge = Rect::from_min_size(sr.left_top() + egui::vec2(8.0, 8.0), egui::vec2((label.len() as f32 * 7.2 + 20.0).min(360.0), 24.0));
                                painter.rect_filled(badge, CornerRadius::same(6), alpha(theme::BG_CHROME, 230));
                                painter.text(badge.center(), Align2::CENTER_CENTER, label, FontId::proportional(12.0), theme::TEXT_PRIMARY);

                                if response.clicked() {
                                    finish_img = Some(export::crop_rect(&ov.full_image, win.rect));
                                }
                            }
                        }
                    }
                    CaptureMode::Fullscreen => {}
                }

                // Floating Windows 11-style top capture pill bar
                let bar_w = 340.0;
                let bar_rect = Rect::from_center_size(Pos2::new(rect.center().x, rect.top() + 34.0), egui::vec2(bar_w, 42.0));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(bar_rect), |ui| {
                    egui::Frame::new()
                        .fill(alpha(theme::BG_TOOLBAR, 240))
                        .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
                        .corner_radius(CornerRadius::same(21))
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                for m in [CaptureMode::Rectangle, CaptureMode::Freeform, CaptureMode::Window] {
                                    let active = ov.mode == m;
                                    let btn = egui::Button::new(
                                        RichText::new(m.label())
                                            .size(12.0)
                                            .color(if active { theme::ACCENT_BLUE } else { theme::TEXT_PRIMARY }),
                                    )
                                    .fill(if active { alpha(theme::ACCENT_BLUE, 38) } else { Color32::TRANSPARENT })
                                    .corner_radius(CornerRadius::same(14));
                                    if ui.add(btn).clicked() {
                                        ov.mode = m;
                                        ov.drag_start = None;
                                        ov.drag_curr = None;
                                        ov.lasso.clear();
                                    }
                                }
                                if ui.button(RichText::new("✕").color(theme::ACCENT_DANGER)).on_hover_text("Cancel (Esc)").clicked() {
                                    cancel = true;
                                }
                            });
                        });
                });
            });

        if let Some(img) = finish_img {
            self.finalize_capture(ctx, img);
        } else if cancel {
            self.cancel_overlay(ctx);
        }
    }

    // ------------------------------------------------------------------
    // Top Command Bar (Windows 11 Snipping Tool replica)
    // ------------------------------------------------------------------
    fn draw_command_bar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(theme::BG_CHROME)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Primary "+ New" Fluent button
                    let new_btn = egui::Button::new(
                        RichText::new("+  New")
                            .strong()
                            .size(13.0)
                            .color(Color32::WHITE),
                    )
                    .fill(theme::ACCENT_BLUE_DARK)
                    .stroke(Stroke::new(1.0_f32, theme::ACCENT_BLUE))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(egui::vec2(82.0, 32.0));
                    if ui
                        .add(new_btn)
                        .on_hover_text("New snip (Ctrl+N)")
                        .clicked()
                    {
                        self.start_capture(ctx, self.config.capture_mode);
                    }

                    ui.separator();

                    // Mode dropdown
                    egui::ComboBox::from_id_salt("capture_mode")
                        .selected_text(format!(
                            "{}  {}",
                            self.config.capture_mode.icon(),
                            self.config.capture_mode.label()
                        ))
                        .width(128.0)
                        .show_ui(ui, |ui| {
                            for m in [
                                CaptureMode::Rectangle,
                                CaptureMode::Freeform,
                                CaptureMode::Window,
                                CaptureMode::Fullscreen,
                            ] {
                                if ui
                                    .selectable_value(
                                        &mut self.config.capture_mode,
                                        m,
                                        format!("{}  {}", m.icon(), m.label()),
                                    )
                                    .changed()
                                {
                                    self.config.save();
                                }
                            }
                        });

                    // Delay timer dropdown
                    let delay_lbl = if self.config.delay_secs == 0 {
                        "No delay".to_string()
                    } else {
                        format!("{} sec", self.config.delay_secs)
                    };
                    egui::ComboBox::from_id_salt("capture_delay")
                        .selected_text(delay_lbl)
                        .width(92.0)
                        .show_ui(ui, |ui| {
                            for secs in [0u32, 3, 5, 10] {
                                let lbl = if secs == 0 {
                                    "No delay".to_string()
                                } else {
                                    format!("{secs} sec")
                                };
                                if ui
                                    .selectable_value(&mut self.config.delay_secs, secs, lbl)
                                    .changed()
                                {
                                    self.config.save();
                                }
                            }
                        });

                    // Undo / Redo
                    if let Some(doc) = &mut self.doc {
                        ui.separator();
                        let can_undo = !doc.annotations.is_empty();
                        let can_redo = !doc.redo_stack.is_empty();
                        if ui
                            .add_enabled(can_undo, egui::Button::new("↶"))
                            .on_hover_text("Undo (Ctrl+Z)")
                            .clicked()
                        {
                            if let Some(a) = doc.annotations.pop() {
                                doc.redo_stack.push(a);
                            }
                        }
                        if ui
                            .add_enabled(can_redo, egui::Button::new("↷"))
                            .on_hover_text("Redo (Ctrl+Y)")
                            .clicked()
                        {
                            if let Some(a) = doc.redo_stack.pop() {
                                doc.annotations.push(a);
                            }
                        }
                    }

                    // Right-side actions: Save, Copy, Open, Settings
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let gear = ui
                            .button("⚙")
                            .on_hover_text("Settings");
                        if gear.clicked() {
                            self.show_settings = !self.show_settings;
                        }

                        if ui
                            .button("Open")
                            .on_hover_text("Open image (Ctrl+O)")
                            .clicked()
                        {
                            self.open_dialog_path =
                                Some(self.config.save_dir.display().to_string());
                        }

                        let has_doc = self.doc.is_some();
                        if ui
                            .add_enabled(has_doc, egui::Button::new("Copy"))
                            .on_hover_text("Copy to clipboard (Ctrl+C)")
                            .clicked()
                        {
                            self.copy_current();
                        }

                        if ui
                            .add_enabled(has_doc, egui::Button::new("Save"))
                            .on_hover_text("Save image (Ctrl+S)")
                            .clicked()
                        {
                            let ext = if self.config.default_format == "jpg" {
                                "jpg"
                            } else {
                                "png"
                            };
                            let p = self.config.save_dir.join(timestamp_filename(ext));
                            self.save_dialog_path = Some(p.display().to_string());
                        }
                    });
                });
            });
    }

    // ------------------------------------------------------------------
    // Markup Toolbar (Windows 11 Snipping Tool editing strip)
    // ------------------------------------------------------------------
    fn draw_markup_toolbar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(theme::BG_TOOLBAR)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let tools = [
                        (Tool::Pen, "Pen", "Ballpoint pen"),
                        (Tool::Highlighter, "Highlighter", "Translucent marker"),
                        (Tool::Eraser, "Eraser", "Click/drag strokes to erase"),
                        (Tool::Shape(self.shape_kind), "Shapes", "Rectangle, Ellipse, Line, Arrow"),
                        (Tool::Text, "Text", "Add text annotation"),
                        (Tool::RedactPixelate, "Pixelate", "Pixelate sensitive areas"),
                        (Tool::RedactBlack, "Blackout", "Blackout sensitive areas"),
                        (Tool::Crop, "Crop", "Drag to crop image"),
                        (Tool::Eyedropper, "Picker", "Copy pixel hex color"),
                    ];

                    for (t, label, tip) in tools {
                        let active = match (self.tool, t) {
                            (Tool::Shape(_), Tool::Shape(_)) => true,
                            (a, b) => a == b,
                        };
                        let btn = egui::Button::new(
                            RichText::new(label)
                                .size(12.0)
                                .color(if active {
                                    theme::ACCENT_BLUE
                                } else {
                                    theme::TEXT_PRIMARY
                                }),
                        )
                        .fill(if active {
                            alpha(theme::ACCENT_BLUE, 38)
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if active {
                                theme::ACCENT_BLUE
                            } else {
                                Color32::TRANSPARENT
                            },
                        ))
                        .corner_radius(CornerRadius::same(6));
                        if ui.add(btn).on_hover_text(tip).clicked() {
                            self.commit_text_draft();
                            self.tool = t;
                            if t != Tool::Crop {
                                self.crop_rect = None;
                            }
                        }
                    }

                    ui.separator();

                    // Rotate & Flip quick actions
                    if ui.button("↻").on_hover_text("Rotate 90° clockwise").clicked() {
                        self.rotate_doc(ctx, true);
                    }
                    if ui.button("↺").on_hover_text("Rotate 90° counter-clockwise").clicked() {
                        self.rotate_doc(ctx, false);
                    }
                    if ui.button("⇄").on_hover_text("Flip horizontal").clicked() {
                        self.flip_doc(ctx, true);
                    }
                    if ui.button("Clear").on_hover_text("Clear all annotations").clicked() {
                        if let Some(doc) = &mut self.doc {
                            doc.annotations.clear();
                            doc.redo_stack.clear();
                        }
                    }
                });

                // Contextual sub-bar for the active tool's color / thickness / shape options
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| match self.tool {
                    Tool::Pen => {
                        draw_swatches(ui, &theme::PEN_SWATCHES, &mut self.pen_color);
                        ui.separator();
                        ui.label(RichText::new("Size").size(11.5).color(theme::TEXT_MUTED));
                        ui.add(egui::Slider::new(&mut self.pen_width, 1.0..=24.0).suffix("px"));
                    }
                    Tool::Highlighter => {
                        draw_swatches(ui, &theme::HIGHLIGHTER_SWATCHES, &mut self.hl_color);
                        ui.separator();
                        ui.label(RichText::new("Size").size(11.5).color(theme::TEXT_MUTED));
                        ui.add(egui::Slider::new(&mut self.hl_width, 8.0..=48.0).suffix("px"));
                    }
                    Tool::Shape(_) => {
                        for k in [
                            ShapeKind::Rectangle,
                            ShapeKind::Ellipse,
                            ShapeKind::Line,
                            ShapeKind::Arrow,
                        ] {
                            if ui
                                .selectable_label(self.shape_kind == k, k.label())
                                .clicked()
                            {
                                self.shape_kind = k;
                                self.tool = Tool::Shape(k);
                            }
                        }
                        ui.separator();
                        draw_swatches(ui, &theme::PEN_SWATCHES, &mut self.shape_color);
                        ui.add(egui::Slider::new(&mut self.shape_width, 1.0..=16.0).suffix("px"));
                        ui.checkbox(&mut self.shape_filled, "Fill");
                    }
                    Tool::Text => {
                        draw_swatches(ui, &theme::PEN_SWATCHES, &mut self.text_color);
                        ui.separator();
                        ui.label(RichText::new("Font size").size(11.5).color(theme::TEXT_MUTED));
                        ui.add(egui::Slider::new(&mut self.text_size, 12.0..=72.0).suffix("px"));
                        ui.label(
                            RichText::new("Click canvas to place text")
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    }
                    Tool::RedactPixelate => {
                        ui.label(RichText::new("Block size").size(11.5).color(theme::TEXT_MUTED));
                        ui.add(egui::Slider::new(&mut self.redact_block, 6..=36).suffix("px"));
                        ui.label(
                            RichText::new("Drag a rectangle to pixelate")
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    }
                    Tool::RedactBlack => {
                        ui.label(
                            RichText::new("Drag a rectangle to blackout sensitive info")
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    }
                    Tool::Eraser => {
                        ui.label(
                            RichText::new("Click or drag over any ink/shape/text annotation to remove it")
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    }
                    Tool::Crop => {
                        let has_crop = self.crop_rect.is_some();
                        if ui
                            .add_enabled(
                                has_crop,
                                egui::Button::new(RichText::new("Apply Crop").color(Color32::WHITE))
                                    .fill(theme::ACCENT_BLUE_DARK),
                            )
                            .clicked()
                        {
                            self.apply_crop(ctx);
                        }
                        if ui.button("Cancel Crop").clicked() {
                            self.crop_rect = None;
                            self.tool = Tool::Pen;
                        }
                        ui.label(
                            RichText::new("Drag a rectangle over the image to crop")
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    }
                    Tool::Eyedropper => {
                        if let Some((x, y, col)) = self.hovered_pixel {
                            let hex = format!("#{:02X}{:02X}{:02X}", col.r(), col.g(), col.b());
                            ui.label(RichText::new(format!("({x}, {y})  {hex}")).monospace().color(col));
                        }
                        ui.label(
                            RichText::new("Click any pixel to copy its hex color")
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    }
                });
            });
    }

    // ------------------------------------------------------------------
    // Home / Welcome Screen (No image loaded yet)
    // ------------------------------------------------------------------
    fn draw_home(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(36.0);
                egui::Frame::new()
                    .fill(theme::BG_CARD)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(32))
                    .show(ui, |ui| {
                        ui.set_max_width(540.0);
                        ui.label(
                            RichText::new(APP_NAME)
                                .size(26.0)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Press New (or Ctrl+N) to take a snip, annotate it, copy, or save.")
                                .size(13.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.add_space(20.0);

                        ui.horizontal(|ui| {
                            for m in [
                                CaptureMode::Rectangle,
                                CaptureMode::Freeform,
                                CaptureMode::Window,
                                CaptureMode::Fullscreen,
                            ] {
                                let btn = egui::Button::new(
                                    RichText::new(format!("{}\n{}", m.icon(), m.label()))
                                        .size(12.5)
                                        .color(theme::TEXT_PRIMARY),
                                )
                                .fill(theme::BG_TOOLBAR)
                                .stroke(Stroke::new(1.0_f32, theme::BORDER_STRONG))
                                .corner_radius(CornerRadius::same(8))
                                .min_size(egui::vec2(114.0, 58.0));
                                if ui.add(btn).clicked() {
                                    self.config.capture_mode = m;
                                    self.config.save();
                                    self.start_capture(ctx, m);
                                }
                            }
                        });

                        ui.add_space(16.0);
                        ui.label(
                            RichText::new("Shortcuts: Ctrl+N New · Ctrl+C Copy · Ctrl+S Save · Ctrl+Z/Y Undo/Redo · Ctrl+O Open")
                                .size(11.0)
                                .color(theme::TEXT_MUTED),
                        );

                        if !self.recents.is_empty() {
                            ui.add_space(18.0);
                            ui.separator();
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("RECENT SNIPS")
                                    .size(11.0)
                                    .strong()
                                    .color(theme::TEXT_MUTED),
                            );
                            let mut open_req: Option<PathBuf> = None;
                            for r in &self.recents {
                                ui.horizontal(|ui| {
                                    if ui.link(&r.name).clicked() {
                                        open_req = Some(r.path.clone());
                                    }
                                    ui.label(
                                        RichText::new(&r.size_label)
                                            .monospace()
                                            .size(11.0)
                                            .color(theme::TEXT_MUTED),
                                    );
                                });
                            }
                            if let Some(p) = open_req {
                                self.open_image_file(ctx, &p);
                            }
                        }
                    });
            });
        });
    }

    // ------------------------------------------------------------------
    // Image Canvas & Live Annotation Interaction
    // ------------------------------------------------------------------
    fn draw_canvas(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let Some(doc) = self.doc.as_mut() else {
            return;
        };

        let (iw, ih) = doc.image.dimensions();
        let img_size = Vec2::new(iw as f32, ih as f32);
        let mut toast_msg: Option<(String, bool)> = None;
        let mut copied_hex: Option<String> = None;
        let mut pending_text_pos: Option<Pos2> = None;
        let mut commit_text_now = false;

        let avail = ui.available_size();
        let fit_scale = ((avail.x - 32.0) / img_size.x.max(1.0))
            .min((avail.y - 32.0) / img_size.y.max(1.0))
            .clamp(0.1, 4.0);
        let display_scale = (fit_scale * doc.zoom).clamp(0.1, 8.0);
        let draw_size = img_size * display_scale;

        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let outer_size = egui::vec2(avail.x.max(draw_size.x + 32.0), avail.y.max(draw_size.y + 32.0));
                let (outer_rect, _) = ui.allocate_exact_size(outer_size, Sense::hover());
                let img_rect = Rect::from_center_size(outer_rect.center(), draw_size);
                let resp = ui.interact(img_rect, ui.id().with("snip_canvas"), Sense::click_and_drag());
                let painter = ui.painter_at(img_rect);

                // Subtle checkerboard for transparent freeform snips
                painter.rect_filled(img_rect, CornerRadius::ZERO, Color32::from_rgb(36, 36, 36));
                let cell = 12.0;
                let cols = (img_rect.width() / cell).ceil() as i32;
                let rows = (img_rect.height() / cell).ceil() as i32;
                for r in 0..rows {
                    for c in 0..cols {
                        if (r + c) % 2 == 0 {
                            let cr = Rect::from_min_size(
                                Pos2::new(img_rect.min.x + c as f32 * cell, img_rect.min.y + r as f32 * cell),
                                egui::vec2(cell, cell),
                            )
                            .intersect(img_rect);
                            painter.rect_filled(cr, CornerRadius::ZERO, Color32::from_rgb(52, 52, 52));
                        }
                    }
                }

                // Draw base image
                painter.image(
                    doc.texture.id(),
                    img_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );

                let to_img = |p: Pos2| -> Pos2 {
                    Pos2::new(
                        ((p.x - img_rect.min.x) / display_scale).clamp(0.0, img_size.x),
                        ((p.y - img_rect.min.y) / display_scale).clamp(0.0, img_size.y),
                    )
                };
                let to_scr = |p: Pos2| -> Pos2 {
                    Pos2::new(img_rect.min.x + p.x * display_scale, img_rect.min.y + p.y * display_scale)
                };

                // Track hovered pixel
                if let Some(hp) = resp.hover_pos() {
                    let ip = to_img(hp);
                    let px = (ip.x as u32).min(iw.saturating_sub(1));
                    let py = (ip.y as u32).min(ih.saturating_sub(1));
                    let p = doc.image.get_pixel(px, py);
                    self.hovered_pixel = Some((px, py, Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])));
                }

                // Draw committed annotations
                for ann in &doc.annotations {
                    paint_annotation(&painter, ann, display_scale, to_scr, &doc.image);
                }

                // Handle tool interactions
                match self.tool {
                    Tool::Pen | Tool::Highlighter => {
                        let is_hl = matches!(self.tool, Tool::Highlighter);
                        let color = if is_hl { self.hl_color } else { self.pen_color };
                        let width = if is_hl { self.hl_width } else { self.pen_width };

                        if resp.drag_started() {
                            if let Some(p) = resp.interact_pointer_pos() {
                                self.active_stroke = Some(vec![to_img(p)]);
                            }
                        }
                        if resp.dragged() {
                            if let (Some(pts), Some(p)) = (&mut self.active_stroke, resp.interact_pointer_pos()) {
                                let ip = to_img(p);
                                if pts.last().map(|l| l.distance(ip) > 0.75).unwrap_or(true) {
                                    pts.push(ip);
                                }
                            }
                        }
                        if let Some(pts) = &self.active_stroke {
                            let preview = Annotation::Stroke {
                                points: pts.clone(),
                                color,
                                width,
                                highlighter: is_hl,
                            };
                            paint_annotation(&painter, &preview, display_scale, to_scr, &doc.image);
                        }
                        if resp.drag_stopped() {
                            if let Some(pts) = self.active_stroke.take() {
                                if !pts.is_empty() {
                                    doc.annotations.push(Annotation::Stroke {
                                        points: pts,
                                        color,
                                        width,
                                        highlighter: is_hl,
                                    });
                                    doc.redo_stack.clear();
                                }
                            }
                        }
                    }
                    Tool::Eraser => {
                        if resp.clicked() || resp.dragged() {
                            if let Some(p) = resp.interact_pointer_pos() {
                                let ip = to_img(p);
                                let threshold = 12.0 / display_scale.max(0.25);
                                let before = doc.annotations.len();
                                doc.annotations.retain(|ann| !annotation_hit(ann, ip, threshold));
                                if doc.annotations.len() != before {
                                    doc.redo_stack.clear();
                                }
                            }
                        }
                    }
                    Tool::Shape(kind) => {
                        if resp.drag_started() {
                            if let Some(p) = resp.interact_pointer_pos() {
                                let ip = to_img(p);
                                self.active_shape = Some((ip, ip));
                            }
                        }
                        if resp.dragged() {
                            if let (Some((_, end)), Some(p)) = (&mut self.active_shape, resp.interact_pointer_pos()) {
                                *end = to_img(p);
                            }
                        }
                        if let Some((start, end)) = self.active_shape {
                            let preview = Annotation::Shape {
                                kind,
                                start,
                                end,
                                color: self.shape_color,
                                width: self.shape_width,
                                filled: self.shape_filled,
                            };
                            paint_annotation(&painter, &preview, display_scale, to_scr, &doc.image);
                        }
                        if resp.drag_stopped() {
                            if let Some((start, end)) = self.active_shape.take() {
                                if start.distance(end) >= 3.0 {
                                    doc.annotations.push(Annotation::Shape {
                                        kind,
                                        start,
                                        end,
                                        color: self.shape_color,
                                        width: self.shape_width,
                                        filled: self.shape_filled,
                                    });
                                    doc.redo_stack.clear();
                                }
                            }
                        }
                    }
                    Tool::RedactPixelate | Tool::RedactBlack => {
                        let pixelate = matches!(self.tool, Tool::RedactPixelate);
                        if resp.drag_started() {
                            if let Some(p) = resp.interact_pointer_pos() {
                                let ip = to_img(p);
                                self.active_redact = Some(Rect::from_two_pos(ip, ip));
                            }
                        }
                        if resp.dragged() {
                            if let (Some(r), Some(p)) = (&mut self.active_redact, resp.interact_pointer_pos()) {
                                *r = Rect::from_two_pos(r.min, to_img(p));
                            }
                        }
                        if let Some(r) = self.active_redact {
                            let sr = Rect::from_min_max(to_scr(r.min), to_scr(r.max));
                            painter.rect_filled(sr, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(20, 20, 24, 180));
                            painter.rect_stroke(sr, CornerRadius::ZERO, Stroke::new(1.5_f32, theme::ACCENT_BLUE), egui::StrokeKind::Outside);
                        }
                        if resp.drag_stopped() {
                            if let Some(r) = self.active_redact.take() {
                                let norm = Rect::from_two_pos(r.min, r.max);
                                if norm.width() >= 4.0 && norm.height() >= 4.0 {
                                    doc.annotations.push(Annotation::Redact {
                                        rect: norm,
                                        pixelate,
                                        block_size: self.redact_block,
                                    });
                                    doc.redo_stack.clear();
                                }
                            }
                        }
                    }
                    Tool::Crop => {
                        if resp.drag_started() {
                            self.crop_drag_start = resp.interact_pointer_pos().map(to_img);
                            if let Some(s) = self.crop_drag_start {
                                self.crop_rect = Some(Rect::from_two_pos(s, s));
                            }
                        }
                        if resp.dragged() {
                            if let (Some(s), Some(p)) = (self.crop_drag_start, resp.interact_pointer_pos()) {
                                self.crop_rect = Some(Rect::from_two_pos(s, to_img(p)));
                            }
                        }
                        if resp.drag_stopped() {
                            self.crop_drag_start = None;
                        }
                        if let Some(crop) = self.crop_rect {
                            let sr = Rect::from_min_max(to_scr(crop.min), to_scr(crop.max));
                            let dim = Color32::from_rgba_unmultiplied(0, 0, 0, 140);
                            painter.rect_filled(Rect::from_min_max(img_rect.min, Pos2::new(img_rect.max.x, sr.min.y)), CornerRadius::ZERO, dim);
                            painter.rect_filled(Rect::from_min_max(Pos2::new(img_rect.min.x, sr.max.y), img_rect.max), CornerRadius::ZERO, dim);
                            painter.rect_filled(Rect::from_min_max(Pos2::new(img_rect.min.x, sr.min.y), Pos2::new(sr.min.x, sr.max.y)), CornerRadius::ZERO, dim);
                            painter.rect_filled(Rect::from_min_max(Pos2::new(sr.max.x, sr.min.y), Pos2::new(img_rect.max.x, sr.max.y)), CornerRadius::ZERO, dim);
                            painter.rect_stroke(sr, CornerRadius::ZERO, Stroke::new(2.0_f32, theme::ACCENT_BLUE), egui::StrokeKind::Outside);
                        }
                    }
                    Tool::Text => {
                        if resp.clicked() && self.text_draft.is_none() {
                            if let Some(p) = resp.interact_pointer_pos() {
                                pending_text_pos = Some(to_img(p));
                            }
                        }
                    }
                    Tool::Eyedropper => {
                        if resp.clicked() {
                            if let Some((_, _, col)) = self.hovered_pixel {
                                copied_hex = Some(format!("#{:02X}{:02X}{:02X}", col.r(), col.g(), col.b()));
                            }
                        }
                    }
                }

                // Crisp outline preview when enabled
                if self.config.show_outline {
                    painter.rect_stroke(
                        img_rect,
                        CornerRadius::ZERO,
                        Stroke::new(2.0_f32, theme::ACCENT_BLUE),
                        egui::StrokeKind::Inside,
                    );
                }

                // Draw active text input popup
                if let Some(draft) = &mut self.text_draft {
                    let screen_pos = to_scr(draft.pos);
                    let popup = Rect::from_min_size(screen_pos, egui::vec2(260.0, 74.0));
                    let mut commit = false;
                    let mut cancel_text = false;
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(popup), |ui| {
                        egui::Frame::new()
                            .fill(theme::BG_TOOLBAR)
                            .stroke(Stroke::new(1.0_f32, theme::ACCENT_BLUE))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                let edit = ui.add(
                                    egui::TextEdit::singleline(&mut draft.text)
                                        .hint_text("Type text & press Enter")
                                        .desired_width(240.0),
                                );
                                edit.request_focus();
                                ui.horizontal(|ui| {
                                    if ui.button("Add").clicked()
                                        || ui.input(|i| i.key_pressed(Key::Enter))
                                    {
                                        commit = true;
                                    }
                                    if ui.button("Cancel").clicked() {
                                        cancel_text = true;
                                    }
                                });
                            });
                    });
                    if commit {
                        commit_text_now = true;
                    } else if cancel_text {
                        self.text_draft = None;
                    }
                }

                if let Some(pos) = pending_text_pos {
                    self.text_draft = Some(TextDraft {
                        pos,
                        text: String::new(),
                    });
                }
            });

        if commit_text_now {
            self.commit_text_draft();
        }

        if let Some(hex) = copied_hex {
            match clipboard::copy_text(&hex) {
                Ok(()) => toast_msg = Some((format!("Copied color {hex}"), false)),
                Err(err) => toast_msg = Some((format!("Clipboard failed: {err}"), true)),
            }
        }
        if let Some((m, e)) = toast_msg {
            self.toast(m, e);
        }
        let _ = ctx;
    }

    // ------------------------------------------------------------------
    // Status Bar
    // ------------------------------------------------------------------
    fn draw_status_bar(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(theme::BG_CHROME)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .inner_margin(egui::Margin::symmetric(12, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(doc) = &mut self.doc {
                        let (w, h) = doc.image.dimensions();
                        ui.label(
                            RichText::new(format!("{w} × {h} px"))
                                .monospace()
                                .size(11.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                        ui.separator();
                        if ui.small_button("−").clicked() {
                            doc.zoom = (doc.zoom - 0.15).max(0.25);
                        }
                        ui.label(
                            RichText::new(format!("{:.0}%", doc.zoom * 100.0))
                                .monospace()
                                .size(11.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                        if ui.small_button("+").clicked() {
                            doc.zoom = (doc.zoom + 0.15).min(5.0);
                        }
                        if ui.small_button("Fit").clicked() {
                            doc.zoom = 1.0;
                        }
                    } else {
                        ui.label(
                            RichText::new("Ready")
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    }

                    if let Some((_, _, col)) = self.hovered_pixel {
                        ui.separator();
                        let hex = format!("#{:02X}{:02X}{:02X}", col.r(), col.g(), col.b());
                        ui.label(RichText::new("■").color(col));
                        ui.label(RichText::new(hex).monospace().size(11.0).color(theme::TEXT_MUTED));
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(toast) = &self.toast {
                            if Instant::now() < toast.until {
                                let col = if toast.is_error {
                                    theme::ACCENT_DANGER
                                } else {
                                    theme::ACCENT_OK
                                };
                                ui.label(RichText::new(&toast.text).size(11.5).color(col));
                            }
                        }
                    });
                });
            });
    }

    fn draw_modals(&mut self, ctx: &egui::Context) {
        if self.show_settings {
            let mut open = self.show_settings;
            egui::Window::new("Settings — Screen Circumciser")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    let mut changed = false;
                    changed |= ui
                        .checkbox(&mut self.config.auto_copy, "Automatically copy snips to clipboard")
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.config.auto_save, "Automatically save screenshots")
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.config.show_outline, "Add subtle blue outline border on export")
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.config.include_cursor, "Include mouse cursor in screenshots")
                        .changed();
                    ui.horizontal(|ui| {
                        ui.label("Default format:");
                        changed |= ui
                            .selectable_value(&mut self.config.default_format, "png".into(), "PNG")
                            .changed();
                        changed |= ui
                            .selectable_value(&mut self.config.default_format, "jpg".into(), "JPEG")
                            .changed();
                    });
                    let mut dir_str = self.config.save_dir.display().to_string();
                    ui.horizontal(|ui| {
                        ui.label("Save folder:");
                        if ui.text_edit_singleline(&mut dir_str).changed() {
                            self.config.save_dir = PathBuf::from(dir_str);
                            changed = true;
                        }
                    });
                    if changed {
                        self.config.save();
                    }
                    ui.separator();
                    ui.label(
                        RichText::new("Tip: Install wl-clipboard for persistent clipboard copy after closing the window.")
                            .size(11.0)
                            .color(theme::TEXT_MUTED),
                    );
                });
            self.show_settings = open;
        }

        if let Some(mut path_str) = self.save_dialog_path.take() {
            let mut keep_open = true;
            let mut do_save = false;
            egui::Window::new("Save Snip As")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_min_width(440.0);
                    ui.label("Destination path (.png or .jpg):");
                    let edit = ui.add(egui::TextEdit::singleline(&mut path_str).desired_width(420.0));
                    edit.request_focus();
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            do_save = true;
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                });
            if do_save {
                self.save_to_path(&PathBuf::from(path_str));
            } else if keep_open {
                self.save_dialog_path = Some(path_str);
            }
        }

        if let Some(mut path_str) = self.open_dialog_path.take() {
            let mut keep_open = true;
            let mut do_open = false;
            egui::Window::new("Open Image")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.set_min_width(440.0);
                    ui.label("Path to PNG/JPG image:");
                    let edit = ui.add(egui::TextEdit::singleline(&mut path_str).desired_width(420.0));
                    edit.request_focus();
                    ui.horizontal(|ui| {
                        if ui.button("Open").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            do_open = true;
                            keep_open = false;
                        }
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                    });
                });
            if do_open {
                self.open_image_file(ctx, &PathBuf::from(path_str));
            } else if keep_open {
                self.open_dialog_path = Some(path_str);
            }
        }
    }
}

impl eframe::App for SnipApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(mode) = self.startup_action.take() {
            self.start_capture(ctx, mode);
        }

        self.handle_shortcuts(ctx);

        // Handle delayed / window-hide capture pipeline cleanly so app NEVER appears in its own screenshot
        if let Some(pending) = self.pending_capture.as_mut() {
            let now = Instant::now();
            if now >= pending.ready_at {
                if pending.hidden_at.is_none() {
                    if !self.demo_mode {
                        pending.hypr_handle = capture::hypr_hide_self();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    }
                    pending.hidden_at = Some(now);
                    ctx.request_repaint_after(Duration::from_millis(if self.demo_mode { 10 } else { 360 }));
                    return;
                } else if now - pending.hidden_at.unwrap()
                    >= Duration::from_millis(if self.demo_mode { 10 } else { 350 })
                {
                    let mode = pending.mode;
                    let handle = pending.hypr_handle.take();
                    self.pending_capture = None;
                    self.execute_capture(ctx, mode, handle);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(30));
                    return;
                }
            } else {
                let left = (pending.ready_at - now).as_secs_f32().ceil() as u32;
                ctx.request_repaint_after(Duration::from_millis(100));
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(theme::BG_CHROME))
                    .show(ctx, |ui| {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                RichText::new(format!("Snipping in {left}..."))
                                    .size(34.0)
                                    .strong()
                                    .color(theme::ACCENT_BLUE),
                            );
                        });
                    });
                return;
            }
        }

        if self.overlay.is_some() {
            self.draw_overlay(ctx);
            return;
        }

        egui::TopBottomPanel::top("command_bar")
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                self.draw_command_bar(ctx, ui);
                if self.doc.is_some() {
                    self.draw_markup_toolbar(ctx, ui);
                }
            });

        egui::TopBottomPanel::bottom("status_bar")
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                self.draw_status_bar(ui);
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(theme::BG_CANVAS))
            .show(ctx, |ui| {
                if self.doc.is_some() {
                    self.draw_canvas(ctx, ui);
                } else {
                    self.draw_home(ctx, ui);
                }
            });

        self.draw_modals(ctx);
    }
}

fn draw_swatches(ui: &mut egui::Ui, palette: &[Color32], selected: &mut Color32) {
    for &c in palette {
        let is_sel = *selected == c;
        let (r, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::click());
        let p = ui.painter();
        p.circle_filled(r.center(), if is_sel { 8.5 } else { 7.0 }, c);
        if is_sel {
            p.circle_stroke(r.center(), 9.8, Stroke::new(1.6_f32, Color32::WHITE));
        }
        if resp.clicked() {
            *selected = c;
        }
    }
    ui.color_edit_button_srgba(selected);
}

fn paint_annotation(
    painter: &egui::Painter,
    ann: &Annotation,
    scale: f32,
    to_scr: impl Fn(Pos2) -> Pos2,
    base: &RgbaImage,
) {
    match ann {
        Annotation::Stroke {
            points,
            color,
            width,
            highlighter,
        } => {
            let col = if *highlighter {
                alpha(*color, 105)
            } else {
                *color
            };
            let w = (*width * scale).max(1.0);
            if points.len() == 1 {
                painter.circle_filled(to_scr(points[0]), w * 0.5, col);
            } else {
                let pts: Vec<Pos2> = points.iter().map(|p| to_scr(*p)).collect();
                painter.add(Shape::line(pts, Stroke::new(w, col)));
            }
        }
        Annotation::Shape {
            kind,
            start,
            end,
            color,
            width,
            filled,
        } => {
            let a = to_scr(*start);
            let b = to_scr(*end);
            let w = (*width * scale).max(1.0);
            let fill = if *filled {
                alpha(*color, 80)
            } else {
                Color32::TRANSPARENT
            };
            match kind {
                ShapeKind::Rectangle => {
                    let r = Rect::from_two_pos(a, b);
                    if *filled {
                        painter.rect_filled(r, CornerRadius::ZERO, fill);
                    }
                    painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(w, *color), egui::StrokeKind::Middle);
                }
                ShapeKind::Ellipse => {
                    let r = Rect::from_two_pos(a, b);
                    painter.add(egui::epaint::EllipseShape {
                        center: r.center(),
                        radius: r.size() * 0.5,
                        fill,
                        stroke: Stroke::new(w, *color),
                    });
                }
                ShapeKind::Line => {
                    painter.line_segment([a, b], Stroke::new(w, *color));
                }
                ShapeKind::Arrow => {
                    painter.line_segment([a, b], Stroke::new(w, *color));
                    let dir = (b - a).normalized();
                    if dir.length_sq() > 0.001 {
                        let head = (w * 4.2).max(12.0);
                        let rot = |v: Vec2, ang: f32| {
                            egui::vec2(v.x * ang.cos() - v.y * ang.sin(), v.x * ang.sin() + v.y * ang.cos())
                        };
                        painter.line_segment([b, b - rot(dir, 0.52) * head], Stroke::new(w, *color));
                        painter.line_segment([b, b - rot(dir, -0.52) * head], Stroke::new(w, *color));
                    }
                }
            }
        }
        Annotation::Text {
            pos,
            text,
            color,
            size,
        } => {
            painter.text(
                to_scr(*pos),
                Align2::LEFT_TOP,
                text,
                FontId::proportional((*size * scale).max(8.0)),
                *color,
            );
        }
        Annotation::Redact {
            rect,
            pixelate,
            block_size,
        } => {
            let sr = Rect::from_min_max(to_scr(rect.min), to_scr(rect.max));
            if !*pixelate {
                painter.rect_filled(sr, CornerRadius::ZERO, Color32::from_rgb(12, 12, 14));
            } else {
                let (bw, bh) = base.dimensions();
                let step = (*block_size).max(4);
                let mut y = (rect.min.y.floor() as u32).min(bh);
                let y1 = (rect.max.y.ceil() as u32).min(bh);
                let x0 = (rect.min.x.floor() as u32).min(bw);
                let x1 = (rect.max.x.ceil() as u32).min(bw);
                while y < y1 {
                    let mut x = x0;
                    while x < x1 {
                        let sx = (x + step / 2).min(bw.saturating_sub(1));
                        let sy = (y + step / 2).min(bh.saturating_sub(1));
                        let p = base.get_pixel(sx, sy);
                        let c = Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]);
                        let cell = Rect::from_min_max(
                            to_scr(Pos2::new(x as f32, y as f32)),
                            to_scr(Pos2::new((x + step).min(x1) as f32, (y + step).min(y1) as f32)),
                        );
                        painter.rect_filled(cell, CornerRadius::ZERO, c);
                        x += step;
                    }
                    y += step;
                }
            }
        }
    }
}

fn annotation_hit(ann: &Annotation, p: Pos2, threshold: f32) -> bool {
    match ann {
        Annotation::Stroke { points, width, .. } => {
            let tol = threshold + *width * 0.5;
            if points.len() == 1 {
                return p.distance(points[0]) <= tol;
            }
            points
                .windows(2)
                .any(|seg| dist_point_to_segment(p, seg[0], seg[1]) <= tol)
        }
        Annotation::Shape { start, end, width, .. } => {
            let r = Rect::from_two_pos(*start, *end).expand(threshold + *width);
            r.contains(p)
        }
        Annotation::Text { pos, text, size, .. } => {
            let w = text.lines().map(|l| l.len()).max().unwrap_or(1) as f32 * (*size * 0.6);
            let h = text.lines().count().max(1) as f32 * (*size * 1.25);
            Rect::from_min_size(*pos, egui::vec2(w, h)).expand(threshold).contains(p)
        }
        Annotation::Redact { rect, .. } => rect.expand(threshold).contains(p),
    }
}

fn main() -> eframe::Result<()> {
    let args = Args::parse();
    let cfg = AppConfig::load();

    // If launched directly with a capture CLI flag (--rect/--freeform/--window/--full),
    // capture EVERYTHING on screen BEFORE creating any window — zero flash, zero self-capture!
    let cli_mode = if args.rect {
        Some(CaptureMode::Rectangle)
    } else if args.freeform {
        Some(CaptureMode::Freeform)
    } else if args.window {
        Some(CaptureMode::Window)
    } else if args.full {
        Some(CaptureMode::Fullscreen)
    } else {
        None
    };

    let pre_captured = if let (Some(mode), false) = (cli_mode, args.demo) {
        capture::capture_screen_for_overlay(cfg.include_cursor)
            .ok()
            .map(|full| (mode, full))
    } else {
        None
    };

    let start_fullscreen = pre_captured
        .as_ref()
        .map(|(m, _)| *m != CaptureMode::Fullscreen)
        .unwrap_or(false);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_app_id("screen-circumciser")
            .with_inner_size([1080.0, 720.0])
            .with_min_inner_size([760.0, 520.0])
            .with_fullscreen(start_fullscreen),
        ..Default::default()
    };

    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| Ok(Box::new(SnipApp::new(cc, &args, pre_captured)))),
    )
}
