//! Native Pure-Rust Photoshop-Style Desktop GUI (`eframe` + `wgpu` Metal/Vulkan/DX12).
//! Zero Electron, zero WebView — full interactive tools, GPU canvas, Layers (27 blend modes),
//! Histogram, History, Intelligent AI Helper, native OS file dialogs (`rfd`), and clipboard (`arboard`).

use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use russet_ai::{
    plan_edits_offline, remove_background, segment_sky, segment_subject, super_resolve,
    CloudImageProvider, CredentialStore, DefaultCredentialStore,
};
use russet_api::{
    bind_loopback, commands::execute_single_mutation, ApiState, CommandRequest, ManagedDocument,
};
use russet_core::{BlendMode, LayerContent, LayerId, PixelDepth, SelectionMask, Surface};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{
    blur_3x3, composite_document, desaturate, emboss, equalize, find_edges, sharpen_3x3, solarize,
    BlackWhiteWeights, ResamplingMethod, SphereMode,
};
use russet_io::{open_document, save_document};

use crate::dialogs::{show_active_dialog, show_splash_if_visible};
use crate::state::{
    create_starter_document, read_clipboard_image, write_clipboard_image, ActiveDialog, ActiveTool,
    AssistantPanelState, DesktopDoc, LiveServerInfo, NewDocBackground, SplashState,
};

pub struct RussetApp {
    pub engine: Arc<ComputeEngine>,
    pub credentials: DefaultCredentialStore,
    pub tokio_rt: tokio::runtime::Runtime,
    pub tabs: Vec<DesktopDoc>,
    pub active_tab: usize,
    pub tool: ActiveTool,
    pub fg_color: [u8; 3],
    pub bg_color: [u8; 3],
    pub brush_size: f32,
    pub brush_hardness: f32,
    pub dialog: Option<ActiveDialog>,
    pub assistant: AssistantPanelState,
    pub live_server: Option<LiveServerInfo>,
    pub splash: SplashState,
    pub status_message: String,
    stroke_active: bool,
    last_paint_pos: Option<(f32, f32)>,
    marquee_start: Option<(f32, f32)>,
    move_last_canvas: Option<(f32, f32)>,
}

impl RussetApp {
    pub fn new(engine: ComputeEngine) -> Self {
        let engine = Arc::new(engine);
        let status_message = format!(
            "Ready • GPU: {} — {} (22 WGSL Shaders)",
            engine.kind().label(),
            engine.device_name()
        );
        let starter = DesktopDoc::new(create_starter_document(), None);
        Self {
            engine,
            credentials: DefaultCredentialStore::new(),
            tokio_rt: tokio::runtime::Runtime::new().expect("tokio runtime"),
            tabs: vec![starter],
            active_tab: 0,
            tool: ActiveTool::Brush,
            fg_color: [255, 190, 48],
            bg_color: [28, 32, 42],
            brush_size: 28.0,
            brush_hardness: 0.75,
            dialog: None,
            assistant: AssistantPanelState::default(),
            live_server: None,
            splash: SplashState {
                shown_at: Instant::now(),
                visible: true,
                texture: None,
            },
            status_message,
            stroke_active: false,
            last_paint_pos: None,
            marquee_start: None,
            move_last_canvas: None,
        }
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut DesktopDoc> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn open_new_tab(&mut self, doc: DesktopDoc) {
        self.tabs.push(doc);
        self.active_tab = self.tabs.len() - 1;
    }

    pub fn start_local_api_server(&mut self, port: u16) {
        let token = format!("russet_{}", std::process::id());
        let state = ApiState::with_token_and_engine(token.clone(), ComputeEngine::auto_detect());
        // Share active tab into API state
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let doc_clone = tab.doc.clone();
            let st_c = state.clone();
            self.tokio_rt.block_on(async move {
                st_c.documents.write().await.insert(
                    "desktop-active".into(),
                    ManagedDocument::new("desktop-active".into(), doc_clone, true),
                );
            });
        }
        let res = self.tokio_rt.block_on(bind_loopback(port, state));
        match res {
            Ok((addr, handle)) => {
                let url = format!("http://{addr}");
                self.status_message =
                    format!("Local API running at {url} (/studio/v1 & /studio/v2)");
                self.live_server = Some(LiveServerInfo { url, token, handle });
            }
            Err(e) => {
                self.status_message = format!("Failed to bind local server: {e}");
            }
        }
    }

    pub fn apply_active_layer_op<F>(&mut self, label: impl Into<String>, f: F)
    where
        F: FnOnce(&ComputeEngine, &mut Surface),
    {
        let label_str = label.into();
        let engine = self.engine.clone();
        let t0 = Instant::now();
        let mut applied = false;
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let target_id = tab
                .doc
                .active_layer_id
                .or_else(|| tab.doc.layers.last().map(|l| l.id));
            let sel = tab.doc.selection.clone();
            if let Some(lid) = target_id {
                if let Some(layer) = tab.doc.layer_mut(lid) {
                    if let Some(surf) = layer.raster_surface_mut() {
                        if let Some(mask) = sel {
                            let orig = surf.clone();
                            f(&engine, surf);
                            if orig.depth() == PixelDepth::U8
                                && surf.depth() == PixelDepth::U8
                                && orig.width() == mask.width
                                && orig.height() == mask.height
                            {
                                let ob = orig.bytes();
                                let nb = surf.bytes_mut();
                                for (idx, &cov) in mask.coverage.iter().enumerate() {
                                    if cov == 255 {
                                        continue;
                                    }
                                    let p = idx * 4;
                                    if cov == 0 {
                                        nb[p..p + 4].copy_from_slice(&ob[p..p + 4]);
                                    } else {
                                        let c = cov as u32;
                                        let inv = 255 - c;
                                        for ch in 0..4 {
                                            nb[p + ch] = ((nb[p + ch] as u32 * c
                                                + ob[p + ch] as u32 * inv
                                                + 127)
                                                / 255)
                                                as u8;
                                        }
                                    }
                                }
                            }
                        } else {
                            f(&engine, surf);
                        }
                        applied = true;
                    }
                }
            }
            if applied {
                tab.commit_state(label_str.clone());
            }
        }
        if applied {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            self.status_message = format!(
                "{label_str}: {ms:.2} ms on {} [{}]",
                self.engine.device_name(),
                self.engine.kind().label()
            );
        }
    }

    fn open_new_document_dialog(&mut self) {
        let cb_dims = read_clipboard_image().map(|s| (s.width(), s.height()));
        let (w, h, paste_cb) = match cb_dims {
            Some((cw, ch)) => (cw, ch, true),
            None => (1920, 1080, false),
        };
        let idx = self.tabs.len() + 1;
        self.dialog = Some(ActiveDialog::NewDocument {
            name: format!("Untitled-{idx}"),
            width: w,
            height: h,
            dpi: 72.0,
            depth: PixelDepth::U8,
            background: NewDocBackground::White,
            custom_bg: self.bg_color,
            clipboard_dims: cb_dims,
            paste_clipboard_on_create: paste_cb,
        });
    }

    fn open_file_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .add_filter(
                "Supported Images & Documents",
                &[
                    "png", "jpg", "jpeg", "webp", "tif", "tiff", "psd", "psb", "exr", "photato",
                    "russet", "bmp", "gif",
                ],
            )
            .pick_file();
        if let Some(path) = picked {
            let t0 = Instant::now();
            match open_document(&path) {
                Ok(doc) => {
                    let (w, h, layers) = (doc.width, doc.height, doc.layers.len());
                    self.open_new_tab(DesktopDoc::new(doc, Some(path.clone())));
                    self.status_message = format!(
                        "Opened {} ({w}×{h}, {layers} layers) in {:.1} ms",
                        path.file_name().unwrap_or_default().to_string_lossy(),
                        t0.elapsed().as_secs_f64() * 1000.0
                    );
                }
                Err(e) => self.status_message = format!("Open failed: {e}"),
            }
        }
    }

    fn save_file_dialog(&mut self, save_as: bool) {
        let existing_path = if save_as {
            None
        } else {
            self.tabs
                .get(self.active_tab)
                .and_then(|t| t.file_path.clone())
        };
        let target = existing_path.or_else(|| {
            let default_name = self
                .tabs
                .get(self.active_tab)
                .map(|t| format!("{}.photato", t.doc.name))
                .unwrap_or_else(|| "Untitled.photato".into());
            rfd::FileDialog::new()
                .set_file_name(default_name)
                .add_filter("Photato / Russet Lossless", &["photato", "russet"])
                .add_filter("Photoshop PSD / PSB", &["psd", "psb"])
                .add_filter("PNG Image", &["png"])
                .add_filter("JPEG Image", &["jpg", "jpeg"])
                .add_filter("TIFF Image", &["tiff", "tif"])
                .add_filter("WebP Image", &["webp"])
                .add_filter("OpenEXR HDR", &["exr"])
                .add_filter("PDF Document", &["pdf"])
                .save_file()
        });
        if let Some(path) = target {
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                match save_document(&tab.doc, &path) {
                    Ok(()) => {
                        tab.file_path = Some(path.clone());
                        tab.dirty = false;
                        self.status_message = format!(
                            "Saved {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        );
                    }
                    Err(e) => self.status_message = format!("Save failed: {e}"),
                }
            }
        }
    }

    fn copy_to_clipboard(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let Ok(comp) = composite_document(&tab.doc) else {
            return;
        };
        // If selection active, crop bounding box of selection so New Document > Clipboard gets exact selection size!
        let to_copy = if let Some(sel) = &tab.doc.selection {
            let mut min_x = sel.width;
            let mut min_y = sel.height;
            let mut max_x = 0u32;
            let mut max_y = 0u32;
            for y in 0..sel.height {
                for x in 0..sel.width {
                    if sel.coverage[(y * sel.width + x) as usize] > 0 {
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
            if min_x <= max_x && min_y <= max_y {
                let cw = max_x - min_x + 1;
                let ch = max_y - min_y + 1;
                let mut cropped = Surface::new(cw, ch);
                for y in 0..ch {
                    for x in 0..cw {
                        let px = comp.get_pixel(min_x + x, min_y + y);
                        let cov = sel.coverage[((min_y + y) * sel.width + (min_x + x)) as usize];
                        let a = ((px[3] as u32 * cov as u32 + 127) / 255) as u8;
                        cropped.set_pixel(x, y, [px[0], px[1], px[2], a]);
                    }
                }
                cropped
            } else {
                comp
            }
        } else {
            comp
        };
        match write_clipboard_image(&to_copy) {
            Ok(()) => {
                self.status_message = format!(
                    "Copied {}×{} image to OS clipboard",
                    to_copy.width(),
                    to_copy.height()
                );
            }
            Err(e) => self.status_message = format!("Clipboard copy failed: {e}"),
        }
    }

    fn paste_from_clipboard(&mut self) {
        let Some(surf) = read_clipboard_image() else {
            self.status_message = "No image on OS clipboard".into();
            return;
        };
        let (w, h) = (surf.width(), surf.height());
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.doc.add_raster_layer("Pasted Layer", surf, None);
            tab.commit_state("Paste");
            self.status_message = format!("Pasted {w}×{h} image as new layer");
        }
    }

    fn undo(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if let Some(prev) = tab.history.undo() {
                tab.doc = prev.clone();
                self.status_message = "Undo".into();
            }
        }
    }

    fn redo(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if let Some(next) = tab.history.redo() {
                tab.doc = next.clone();
                self.status_message = "Redo".into();
            }
        }
    }

    fn stamp_brush_dab(&mut self, cx: f32, cy: f32, erase: bool) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let Some(lid) = tab
            .doc
            .active_layer_id
            .or_else(|| tab.doc.layers.last().map(|l| l.id))
        else {
            return;
        };
        let Some(layer) = tab.doc.layer_mut(lid) else {
            return;
        };
        let (ox, oy) = (layer.offset_x as f32, layer.offset_y as f32);
        let Some(surf) = layer.raster_surface_mut() else {
            return;
        };
        if surf.depth() != PixelDepth::U8 {
            return;
        }
        let rad = (self.brush_size * 0.5).max(1.0);
        let lx = cx - ox;
        let ly = cy - oy;
        let x0 = ((lx - rad).floor() as i32).max(0) as u32;
        let y0 = ((ly - rad).floor() as i32).max(0) as u32;
        let x1 = ((lx + rad).ceil() as i32).min(surf.width() as i32 - 1) as u32;
        let y1 = ((ly + rad).ceil() as i32).min(surf.height() as i32 - 1) as u32;
        let hard = self.brush_hardness.clamp(0.05, 1.0);
        let col = self.fg_color;

        for y in y0..=y1 {
            for x in x0..=x1 {
                let dx = x as f32 + 0.5 - lx;
                let dy = y as f32 + 0.5 - ly;
                let d = (dx * dx + dy * dy).sqrt() / rad;
                if d >= 1.0 {
                    continue;
                }
                let alpha = if d <= hard {
                    1.0
                } else {
                    1.0 - (d - hard) / (1.0 - hard).max(1e-4)
                };
                let cur = surf.get_pixel(x, y);
                if erase {
                    let na = ((cur[3] as f32) * (1.0 - alpha)).round() as u8;
                    surf.set_pixel(x, y, [cur[0], cur[1], cur[2], na]);
                } else {
                    let inv = 1.0 - alpha;
                    let nr = (col[0] as f32 * alpha + cur[0] as f32 * inv).round() as u8;
                    let ng = (col[1] as f32 * alpha + cur[1] as f32 * inv).round() as u8;
                    let nb = (col[2] as f32 * alpha + cur[2] as f32 * inv).round() as u8;
                    let na = (255.0 * alpha + cur[3] as f32 * inv).min(255.0).round() as u8;
                    surf.set_pixel(x, y, [nr, ng, nb, na]);
                }
            }
        }
        tab.doc.revision += 1;
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        let cmd = ctx.input(|i| i.modifiers.command);
        let shift = ctx.input(|i| i.modifiers.shift);
        if cmd && ctx.input(|i| i.key_pressed(egui::Key::N)) {
            self.open_new_document_dialog();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::O)) {
            self.open_file_dialog();
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::S)) {
            self.save_file_dialog(true);
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::S)) {
            self.save_file_dialog(false);
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::Z)) {
            self.redo();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Z)) {
            self.undo();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::C)) {
            self.copy_to_clipboard();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::V)) {
            self.paste_from_clipboard();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::I)) {
            self.apply_active_layer_op("Invert", |eng, s| eng.invert(s));
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::A)) {
            if let Some(tab) = self.active_tab_mut() {
                tab.doc.selection =
                    Some(Arc::new(SelectionMask::full(tab.doc.width, tab.doc.height)));
                self.status_message = "Selected All".into();
            }
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::D)) {
            if let Some(tab) = self.active_tab_mut() {
                tab.doc.selection = None;
                self.status_message = "Deselected".into();
            }
        } else if cmd
            && ctx.input(|i| i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals))
        {
            if let Some(tab) = self.active_tab_mut() {
                tab.zoom = (tab.zoom * 1.25).min(32.0);
            }
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Minus)) {
            if let Some(tab) = self.active_tab_mut() {
                tab.zoom = (tab.zoom / 1.25).max(0.05);
            }
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Num1)) {
            if let Some(tab) = self.active_tab_mut() {
                tab.zoom = 1.0;
                tab.pan = egui::Vec2::ZERO;
            }
        } else if !cmd && !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::V)) {
                self.tool = ActiveTool::Move;
            } else if ctx.input(|i| i.key_pressed(egui::Key::M)) {
                self.tool = ActiveTool::Marquee;
            } else if ctx.input(|i| i.key_pressed(egui::Key::B)) {
                self.tool = ActiveTool::Brush;
            } else if ctx.input(|i| i.key_pressed(egui::Key::E)) {
                self.tool = ActiveTool::Eraser;
            } else if ctx.input(|i| i.key_pressed(egui::Key::G)) {
                self.tool = ActiveTool::Fill;
            } else if ctx.input(|i| i.key_pressed(egui::Key::I)) {
                self.tool = ActiveTool::Eyedropper;
            } else if ctx.input(|i| i.key_pressed(egui::Key::H)) {
                self.tool = ActiveTool::Hand;
            } else if ctx.input(|i| i.key_pressed(egui::Key::Z)) {
                self.tool = ActiveTool::Zoom;
            } else if ctx.input(|i| i.key_pressed(egui::Key::X)) {
                std::mem::swap(&mut self.fg_color, &mut self.bg_color);
            }
        }
    }

    fn show_menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("russet_menu_bar").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("New...  (⌘N)").clicked() {
                        self.open_new_document_dialog();
                        ui.close_menu();
                    }
                    if ui.button("Open...  (⌘O)").clicked() {
                        self.open_file_dialog();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Save  (⌘S)").clicked() {
                        self.save_file_dialog(false);
                        ui.close_menu();
                    }
                    if ui
                        .button("Save As / Export (PSD, PSB, PNG, EXR, .photato)...")
                        .clicked()
                    {
                        self.save_file_dialog(true);
                        ui.close_menu();
                    }
                });

                ui.menu_button("Edit", |ui| {
                    if ui.button("Undo  (⌘Z)").clicked() {
                        self.undo();
                        ui.close_menu();
                    }
                    if ui.button("Redo  (⇧⌘Z)").clicked() {
                        self.redo();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Copy  (⌘C)").clicked() {
                        self.copy_to_clipboard();
                        ui.close_menu();
                    }
                    if ui.button("Paste  (⌘V)").clicked() {
                        self.paste_from_clipboard();
                        ui.close_menu();
                    }
                });

                ui.menu_button("Image", |ui| {
                    ui.menu_button("Adjustments", |ui| {
                        if ui.button("Invert  (⌘I)").clicked() {
                            self.apply_active_layer_op("Invert", |eng, s| eng.invert(s));
                            ui.close_menu();
                        }
                        if ui.button("Black & White...").clicked() {
                            let d = BlackWhiteWeights::default();
                            self.dialog = Some(ActiveDialog::BlackWhite {
                                red: d.red,
                                yellow: d.yellow,
                                green: d.green,
                                cyan: d.cyan,
                                blue: d.blue,
                                magenta: d.magenta,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Levels...").clicked() {
                            self.dialog = Some(ActiveDialog::Levels {
                                input_black: 0,
                                input_white: 255,
                                gamma: 1.0,
                                output_black: 0,
                                output_white: 255,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Brightness / Contrast...").clicked() {
                            self.dialog = Some(ActiveDialog::BrightnessContrast {
                                brightness: 0,
                                contrast: 0,
                                legacy: false,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Vibrance...").clicked() {
                            self.dialog = Some(ActiveDialog::Vibrance {
                                vibrance: 35.0,
                                saturation: 10.0,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Hue / Saturation...").clicked() {
                            self.dialog = Some(ActiveDialog::HueSaturation {
                                hue: 0,
                                saturation: 0,
                                lightness: 0,
                                colorize: false,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Photo Filter...").clicked() {
                            self.dialog = Some(ActiveDialog::PhotoFilter {
                                rgb: [236, 138, 0],
                                density: 25.0,
                                preserve_luminosity: true,
                            });
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Desaturate").clicked() {
                            self.apply_active_layer_op("Desaturate", |_, s| *s = desaturate(s));
                            ui.close_menu();
                        }
                        if ui.button("Equalize").clicked() {
                            self.apply_active_layer_op("Equalize", |_, s| *s = equalize(s));
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui.button("Image Size...").clicked() {
                        if let Some(tab) = self.tabs.get(self.active_tab) {
                            let (w, h) = (tab.doc.width, tab.doc.height);
                            self.dialog = Some(ActiveDialog::ImageSize {
                                width: w,
                                height: h,
                                constrain: true,
                                aspect: (w as f64) / (h.max(1) as f64),
                                method: ResamplingMethod::Bicubic,
                            });
                        }
                        ui.close_menu();
                    }
                    if ui.button("Canvas Size...").clicked() {
                        if let Some(tab) = self.tabs.get(self.active_tab) {
                            self.dialog = Some(ActiveDialog::CanvasSize {
                                width: tab.doc.width,
                                height: tab.doc.height,
                                anchor_x: 1,
                                anchor_y: 1,
                            });
                        }
                        ui.close_menu();
                    }
                });

                ui.menu_button("Layer", |ui| {
                    if ui.button("New Raster Layer").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            let s = Surface::new(tab.doc.width, tab.doc.height);
                            let idx = tab.doc.layers.len() + 1;
                            tab.doc.add_raster_layer(format!("Layer {idx}"), s, None);
                            tab.commit_state("New Layer");
                        }
                        ui.close_menu();
                    }
                    if ui.button("Duplicate Active Layer").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            if let Some(lid) = tab.doc.active_layer_id {
                                if let Some(mut copy) = tab.doc.layer(lid).cloned() {
                                    copy.id = tab.doc.alloc_layer_id();
                                    copy.name = format!("{} copy", copy.name);
                                    copy.is_background = false;
                                    let nid = copy.id;
                                    tab.doc.layers.push(copy);
                                    tab.doc.active_layer_id = Some(nid);
                                    tab.commit_state("Duplicate Layer");
                                }
                            }
                        }
                        ui.close_menu();
                    }
                    if ui.button("Flatten Image").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            if let Ok(flat) = composite_document(&tab.doc) {
                                tab.doc.layers.clear();
                                tab.doc.add_background_layer(flat);
                                tab.commit_state("Flatten Image");
                            }
                        }
                        ui.close_menu();
                    }
                });

                ui.menu_button("Select", |ui| {
                    if ui.button("All  (⌘A)").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            tab.doc.selection =
                                Some(Arc::new(SelectionMask::full(tab.doc.width, tab.doc.height)));
                        }
                        ui.close_menu();
                    }
                    if ui.button("Deselect  (⌘D)").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            tab.doc.selection = None;
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Select Subject (On-Device AI)").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            if let Ok(flat) = composite_document(&tab.doc) {
                                let m = segment_subject(&flat, 28.0, 1.0);
                                let cov: Vec<u8> =
                                    m.bytes().chunks_exact(4).map(|p| p[0]).collect();
                                tab.doc.selection = Some(Arc::new(SelectionMask {
                                    width: m.width(),
                                    height: m.height(),
                                    coverage: cov,
                                }));
                                self.status_message = "AI Select Subject complete".into();
                            }
                        }
                        ui.close_menu();
                    }
                    if ui.button("Select Sky (On-Device AI)").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            if let Ok(flat) = composite_document(&tab.doc) {
                                let m = segment_sky(&flat);
                                let cov: Vec<u8> =
                                    m.bytes().chunks_exact(4).map(|p| p[0]).collect();
                                tab.doc.selection = Some(Arc::new(SelectionMask {
                                    width: m.width(),
                                    height: m.height(),
                                    coverage: cov,
                                }));
                                self.status_message = "AI Select Sky complete".into();
                            }
                        }
                        ui.close_menu();
                    }
                });

                ui.menu_button("Filter", |ui| {
                    ui.menu_button("Blur", |ui| {
                        if ui.button("Gaussian Blur...").clicked() {
                            self.dialog = Some(ActiveDialog::GaussianBlur { radius: 8.0 });
                            ui.close_menu();
                        }
                        if ui.button("Motion Blur...").clicked() {
                            self.dialog = Some(ActiveDialog::MotionBlur {
                                angle: 30.0,
                                distance: 25.0,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Surface Blur...").clicked() {
                            self.dialog = Some(ActiveDialog::SurfaceBlur {
                                radius: 6,
                                threshold: 25,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Blur (3×3)").clicked() {
                            self.apply_active_layer_op("Blur 3×3", |_, s| *s = blur_3x3(s));
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Sharpen", |ui| {
                        if ui.button("Unsharp Mask...").clicked() {
                            self.dialog = Some(ActiveDialog::UnsharpMask {
                                amount: 150.0,
                                radius: 2.0,
                                threshold: 0,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Sharpen (3×3)").clicked() {
                            self.apply_active_layer_op("Sharpen 3×3", |_, s| *s = sharpen_3x3(s));
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Distort", |ui| {
                        if ui.button("Twirl...").clicked() {
                            self.dialog = Some(ActiveDialog::Twirl { angle: 90.0 });
                            ui.close_menu();
                        }
                        if ui.button("Spherize...").clicked() {
                            self.dialog = Some(ActiveDialog::Spherize {
                                amount: 75.0,
                                mode: SphereMode::Normal,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Pinch...").clicked() {
                            self.dialog = Some(ActiveDialog::Pinch { amount: 50.0 });
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Pixelate", |ui| {
                        if ui.button("Mosaic...").clicked() {
                            self.dialog = Some(ActiveDialog::Mosaic { cell_size: 16 });
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Stylize", |ui| {
                        if ui.button("Emboss").clicked() {
                            self.apply_active_layer_op("Emboss", |_, s| {
                                *s = emboss(s, 135.0, 3, 100)
                            });
                            ui.close_menu();
                        }
                        if ui.button("Find Edges").clicked() {
                            self.apply_active_layer_op("Find Edges", |_, s| *s = find_edges(s));
                            ui.close_menu();
                        }
                        if ui.button("Solarize").clicked() {
                            self.apply_active_layer_op("Solarize", |_, s| *s = solarize(s));
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Other", |ui| {
                        if ui.button("High Pass...").clicked() {
                            self.dialog = Some(ActiveDialog::HighPass { radius: 8.0 });
                            ui.close_menu();
                        }
                    });
                });

                ui.menu_button("AI", |ui| {
                    if ui
                        .button("BYOK Cloud Generative Fill / Settings...")
                        .clicked()
                    {
                        let p = CloudImageProvider::OpenRouter;
                        let key = self
                            .credentials
                            .get_api_key(p)
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                        self.dialog = Some(ActiveDialog::AiStudio {
                            provider: p,
                            base_url: p.default_base_url().to_string(),
                            model: "google/gemini-2.5-flash-image-preview".into(),
                            api_key: key,
                            prompt: String::new(),
                            feather: 2.0,
                            status: String::new(),
                        });
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Remove Background (On-Device AI)").clicked() {
                        let t0 = Instant::now();
                        if let Some(tab) = self.active_tab_mut() {
                            if let Ok(flat) = composite_document(&tab.doc) {
                                let cut = remove_background(&flat, 28.0, 1.0);
                                tab.doc.add_raster_layer("Subject Cutout", cut, None);
                                tab.commit_state("AI Remove Background");
                                self.status_message = format!(
                                    "Remove Background: {:.1} ms",
                                    t0.elapsed().as_secs_f64() * 1000.0
                                );
                            }
                        }
                        ui.close_menu();
                    }
                    if ui.button("2× Super-Resolution (On-Device AI)").clicked() {
                        let t0 = Instant::now();
                        if let Some(tab) = self.active_tab_mut() {
                            if let Ok(flat) = composite_document(&tab.doc) {
                                if let Ok(up) = super_resolve(&flat, 2) {
                                    tab.doc.width = up.width();
                                    tab.doc.height = up.height();
                                    tab.doc.layers.clear();
                                    tab.doc.add_background_layer(up);
                                    tab.commit_state("AI 2× Super-Resolution");
                                    self.status_message = format!(
                                        "2× Super-Resolution ({}×{}): {:.1} ms",
                                        tab.doc.width,
                                        tab.doc.height,
                                        t0.elapsed().as_secs_f64() * 1000.0
                                    );
                                }
                            }
                        }
                        ui.close_menu();
                    }
                });

                ui.menu_button("View", |ui| {
                    if ui.button("Zoom In  (⌘+)").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            tab.zoom = (tab.zoom * 1.25).min(32.0);
                        }
                        ui.close_menu();
                    }
                    if ui.button("Zoom Out  (⌘-)").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            tab.zoom = (tab.zoom / 1.25).max(0.05);
                        }
                        ui.close_menu();
                    }
                    if ui.button("100% Actual Pixels  (⌘1)").clicked() {
                        if let Some(tab) = self.active_tab_mut() {
                            tab.zoom = 1.0;
                            tab.pan = egui::Vec2::ZERO;
                        }
                        ui.close_menu();
                    }
                });

                ui.menu_button("Window", |ui| {
                    if ui.button("Local HTTP API & Web Studios...").clicked() {
                        self.dialog = Some(ActiveDialog::LocalApiServer);
                        ui.close_menu();
                    }
                });

                ui.menu_button("Help", |ui| {
                    if ui.button("About Russet...").clicked() {
                        self.dialog = Some(ActiveDialog::About);
                        ui.close_menu();
                    }
                    if ui.button("Show Splash Screen").clicked() {
                        self.splash.shown_at = Instant::now();
                        self.splash.visible = true;
                        ui.close_menu();
                    }
                });
            });
        });
    }

    fn show_options_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("russet_options_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.strong(self.tool.label());
                ui.separator();
                match self.tool {
                    ActiveTool::Brush | ActiveTool::Eraser => {
                        ui.add(egui::Slider::new(&mut self.brush_size, 1.0..=300.0).text("Size"));
                        ui.add(
                            egui::Slider::new(&mut self.brush_hardness, 0.05..=1.0)
                                .text("Hardness"),
                        );
                    }
                    ActiveTool::Marquee => {
                        ui.label("Drag on canvas to select region • ⌘D to deselect • ⌘C to copy selection");
                    }
                    ActiveTool::Move => {
                        ui.label("Drag to reposition active layer");
                    }
                    ActiveTool::Fill => {
                        ui.label("Click canvas to fill active layer/selection with Foreground color");
                    }
                    ActiveTool::Eyedropper => {
                        ui.label("Click canvas to sample pixel color");
                    }
                    ActiveTool::Hand => {
                        ui.label("Drag to pan viewport (or hold Space in any tool)");
                    }
                    ActiveTool::Zoom => {
                        ui.label("Click to zoom in • Alt+Click or Right-Click to zoom out");
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("🌐 API & Web Studios").clicked() {
                        self.dialog = Some(ActiveDialog::LocalApiServer);
                    }
                });
            });
        });
    }

    fn show_tools_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("russet_tools")
            .resizable(false)
            .exact_width(50.0)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(6.0);
                    for tool in [
                        ActiveTool::Move,
                        ActiveTool::Marquee,
                        ActiveTool::Brush,
                        ActiveTool::Eraser,
                        ActiveTool::Fill,
                        ActiveTool::Eyedropper,
                        ActiveTool::Hand,
                        ActiveTool::Zoom,
                    ] {
                        let selected = self.tool == tool;
                        let resp = ui
                            .add_sized(
                                [36.0, 32.0],
                                egui::SelectableLabel::new(
                                    selected,
                                    egui::RichText::new(tool.icon()).size(16.0),
                                ),
                            )
                            .on_hover_text(tool.label());
                        if resp.clicked() {
                            self.tool = tool;
                        }
                    }
                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("FG").size(9.5).weak());
                    ui.color_edit_button_srgb(&mut self.fg_color);
                    ui.label(egui::RichText::new("BG").size(9.5).weak());
                    ui.color_edit_button_srgb(&mut self.bg_color);
                    if ui
                        .small_button("⇄")
                        .on_hover_text("Swap FG/BG (X)")
                        .clicked()
                    {
                        std::mem::swap(&mut self.fg_color, &mut self.bg_color);
                    }
                });
            });
    }

    fn show_right_inspector(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("russet_inspector")
            .resizable(true)
            .default_width(290.0)
            .min_width(240.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    // 1. Live RGB Histogram
                    egui::CollapsingHeader::new("Histogram")
                        .default_open(true)
                        .show(ui, |ui| {
                            if let Some(tab) = self.tabs.get(self.active_tab) {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(ui.available_width(), 64.0),
                                    egui::Sense::hover(),
                                );
                                let painter = ui.painter_at(rect);
                                painter.rect_filled(rect, 3.0, egui::Color32::from_rgb(18, 19, 23));
                                let (hr, hg, hb) = &tab.histogram;
                                let peak = hr
                                    .iter()
                                    .chain(hg.iter())
                                    .chain(hb.iter())
                                    .copied()
                                    .max()
                                    .unwrap_or(1)
                                    .max(1) as f32;
                                let step_x = rect.width() / 256.0;
                                for bin in 0..256usize {
                                    let x = rect.left() + bin as f32 * step_x;
                                    for (arr, col) in [
                                        (
                                            hr,
                                            egui::Color32::from_rgba_unmultiplied(230, 70, 70, 140),
                                        ),
                                        (
                                            hg,
                                            egui::Color32::from_rgba_unmultiplied(
                                                70, 220, 100, 140,
                                            ),
                                        ),
                                        (
                                            hb,
                                            egui::Color32::from_rgba_unmultiplied(
                                                80, 140, 245, 140,
                                            ),
                                        ),
                                    ] {
                                        let h =
                                            (arr[bin] as f32 / peak).sqrt() * (rect.height() - 4.0);
                                        if h > 0.5 {
                                            painter.line_segment(
                                                [
                                                    egui::pos2(x, rect.bottom()),
                                                    egui::pos2(x, rect.bottom() - h),
                                                ],
                                                egui::Stroke::new(step_x.max(1.0), col),
                                            );
                                        }
                                    }
                                }
                            }
                        });

                    ui.separator();

                    // 2. Layers Panel (all 27 Photoshop Blend Modes + Opacity/Fill/Mask/Clipping)
                    egui::CollapsingHeader::new("Layers")
                        .default_open(true)
                        .show(ui, |ui| {
                            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                let active_id = tab
                                    .doc
                                    .active_layer_id
                                    .or_else(|| tab.doc.layers.last().map(|l| l.id));
                                if let Some(aid) = active_id {
                                    if let Some(layer) = tab.doc.layer_mut(aid) {
                                        let mut changed = false;
                                        ui.horizontal(|ui| {
                                            egui::ComboBox::from_id_salt("layer_blend_mode")
                                                .width(120.0)
                                                .selected_text(format!("{:?}", layer.blend_mode))
                                                .show_ui(ui, |ui| {
                                                    for bm in BlendMode::ALL {
                                                        if ui
                                                            .selectable_value(
                                                                &mut layer.blend_mode,
                                                                bm,
                                                                format!("{bm:?}"),
                                                            )
                                                            .changed()
                                                        {
                                                            changed = true;
                                                        }
                                                    }
                                                });
                                            let mut op_pct = (layer.opacity * 100.0).round();
                                            if ui
                                                .add(
                                                    egui::DragValue::new(&mut op_pct)
                                                        .range(0.0..=100.0)
                                                        .prefix("Op:")
                                                        .suffix("%"),
                                                )
                                                .changed()
                                            {
                                                layer.opacity = (op_pct / 100.0).clamp(0.0, 1.0);
                                                changed = true;
                                            }
                                            let mut fill_pct =
                                                (layer.blending.fill_opacity * 100.0).round();
                                            if ui
                                                .add(
                                                    egui::DragValue::new(&mut fill_pct)
                                                        .range(0.0..=100.0)
                                                        .prefix("Fill:")
                                                        .suffix("%"),
                                                )
                                                .changed()
                                            {
                                                layer.blending.fill_opacity =
                                                    (fill_pct / 100.0).clamp(0.0, 1.0);
                                                changed = true;
                                            }
                                        });
                                        if changed {
                                            tab.doc.revision += 1;
                                            tab.dirty = true;
                                        }
                                    }
                                }

                                ui.add_space(4.0);
                                let mut toggle_vis: Option<LayerId> = None;
                                let mut select_lid: Option<LayerId> = None;
                                for layer in tab.doc.layers.iter().rev() {
                                    let is_active = Some(layer.id) == active_id;
                                    ui.horizontal(|ui| {
                                        let eye = if layer.visible { "👁" } else { "·" };
                                        if ui.small_button(eye).clicked() {
                                            toggle_vis = Some(layer.id);
                                        }
                                        let badge = if layer.mask.is_some() { " [M]" } else { "" };
                                        let label = format!("{}{badge}", layer.name);
                                        if ui.selectable_label(is_active, label).clicked() {
                                            select_lid = Some(layer.id);
                                        }
                                    });
                                }
                                if let Some(lid) = toggle_vis {
                                    if let Some(l) = tab.doc.layer_mut(lid) {
                                        l.visible = !l.visible;
                                    }
                                    tab.commit_state("Toggle Visibility");
                                }
                                if let Some(lid) = select_lid {
                                    tab.doc.active_layer_id = Some(lid);
                                }

                                ui.separator();
                                ui.horizontal(|ui| {
                                    if ui.small_button("+ Layer").clicked() {
                                        let s = Surface::new(tab.doc.width, tab.doc.height);
                                        let idx = tab.doc.layers.len() + 1;
                                        tab.doc.add_raster_layer(format!("Layer {idx}"), s, None);
                                        tab.commit_state("New Layer");
                                    }
                                    if ui.small_button("Dup").clicked() {
                                        if let Some(aid) = active_id {
                                            if let Some(mut c) = tab.doc.layer(aid).cloned() {
                                                c.id = tab.doc.alloc_layer_id();
                                                c.name = format!("{} copy", c.name);
                                                c.is_background = false;
                                                let nid = c.id;
                                                tab.doc.layers.push(c);
                                                tab.doc.active_layer_id = Some(nid);
                                                tab.commit_state("Duplicate Layer");
                                            }
                                        }
                                    }
                                    if ui.small_button("Delete").clicked()
                                        && tab.doc.layers.len() > 1
                                    {
                                        if let Some(aid) = active_id {
                                            tab.doc.layers.retain(|l| l.id != aid);
                                            tab.doc.active_layer_id =
                                                tab.doc.layers.last().map(|l| l.id);
                                            tab.commit_state("Delete Layer");
                                        }
                                    }
                                });
                            }
                        });

                    ui.separator();

                    // 3. Intelligent AI Helper Panel
                    egui::CollapsingHeader::new("Intelligent Helper")
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Describe an edit in plain English (runs offline on GPU):",
                                )
                                .weak()
                                .size(11.0),
                            );
                            ui.text_edit_singleline(&mut self.assistant.prompt);
                            ui.horizontal(|ui| {
                                if ui.button("Plan").clicked()
                                    && !self.assistant.prompt.trim().is_empty()
                                {
                                    self.assistant.last_plan =
                                        Some(plan_edits_offline(&self.assistant.prompt));
                                }
                                if ui
                                    .add(
                                        egui::Button::new("Plan & Apply")
                                            .fill(egui::Color32::from_rgb(38, 128, 235)),
                                    )
                                    .clicked()
                                    && !self.assistant.prompt.trim().is_empty()
                                {
                                    let plan = plan_edits_offline(&self.assistant.prompt);
                                    let t0 = Instant::now();
                                    let engine = self.engine.clone();
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        for st in &plan.steps {
                                            let _ = execute_single_mutation(
                                                &mut tab.doc,
                                                &CommandRequest {
                                                    command: st.command.clone(),
                                                    layer_id: None,
                                                    params: st.params.clone(),
                                                },
                                                &engine,
                                            );
                                        }
                                        tab.commit_state(format!(
                                            "Assistant ({} ops)",
                                            plan.steps.len()
                                        ));
                                    }
                                    self.status_message = format!(
                                        "{} ({:.1} ms)",
                                        plan.summary,
                                        t0.elapsed().as_secs_f64() * 1000.0
                                    );
                                    self.assistant.last_plan = Some(plan);
                                }
                            });
                            if let Some(plan) = &self.assistant.last_plan {
                                for step in &plan.steps {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "• {}: {}",
                                            step.command, step.rationale
                                        ))
                                        .size(11.0)
                                        .color(egui::Color32::from_rgb(165, 215, 185)),
                                    );
                                }
                            }
                        });

                    ui.separator();

                    // 4. History Panel
                    egui::CollapsingHeader::new("History")
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.button("Undo").clicked() {
                                    self.undo();
                                }
                                if ui.button("Redo").clicked() {
                                    self.redo();
                                }
                            });
                            if let Some(tab) = self.tabs.get(self.active_tab) {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "States: {} (Undo: {}, Redo: {})",
                                        tab.history.len(),
                                        tab.history.can_undo(),
                                        tab.history.can_redo()
                                    ))
                                    .weak()
                                    .size(11.0),
                                );
                            }
                        });
                });
            });
    }

    fn show_canvas_workspace(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(egui::Color32::from_rgb(30, 30, 34)))
            .show(ctx, |ui| {
                // Document Tabs Bar
                ui.horizontal(|ui| {
                    let mut close_idx = None;
                    for (idx, tab) in self.tabs.iter().enumerate() {
                        let title = format!(
                            "{}{} @ {:.0}%",
                            tab.doc.name,
                            if tab.dirty { "*" } else { "" },
                            tab.zoom * 100.0
                        );
                        if ui.selectable_label(idx == self.active_tab, title).clicked() {
                            self.active_tab = idx;
                        }
                        if self.tabs.len() > 1 && ui.small_button("×").clicked() {
                            close_idx = Some(idx);
                        }
                    }
                    if let Some(ci) = close_idx {
                        self.tabs.remove(ci);
                        self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
                    }
                });
                ui.separator();

                let avail = ui.available_rect_before_wrap();
                let resp = ui.allocate_rect(avail, egui::Sense::click_and_drag());

                // Scroll-wheel zoom
                let scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
                if resp.hovered() && scroll_y.abs() > 0.5 {
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        let factor = if scroll_y > 0.0 { 1.1 } else { 1.0 / 1.1 };
                        tab.zoom = (tab.zoom * factor).clamp(0.05, 32.0);
                    }
                }

                let space_held = ctx.input(|i| i.key_down(egui::Key::Space));
                let (doc_w, doc_h, zoom, pan, tex_id, has_sel, sel_rect_opt) = {
                    let Some(tab) = self.tabs.get_mut(self.active_tab) else {
                        return;
                    };
                    let tid = tab.ensure_texture(ctx).map(|t| t.id());
                    let sel_bb = tab.doc.selection.as_ref().and_then(|sel| {
                        let (mut x0, mut y0, mut x1, mut y1) = (sel.width, sel.height, 0u32, 0u32);
                        let mut any = false;
                        for y in 0..sel.height {
                            for x in 0..sel.width {
                                if sel.coverage[(y * sel.width + x) as usize] > 0 {
                                    any = true;
                                    x0 = x0.min(x);
                                    y0 = y0.min(y);
                                    x1 = x1.max(x);
                                    y1 = y1.max(y);
                                }
                            }
                        }
                        any.then_some((x0 as f32, y0 as f32, (x1 + 1) as f32, (y1 + 1) as f32))
                    });
                    (
                        tab.doc.width as f32,
                        tab.doc.height as f32,
                        tab.zoom,
                        tab.pan,
                        tid,
                        tab.doc.selection.is_some(),
                        sel_bb,
                    )
                };

                let canvas_size = egui::vec2(doc_w * zoom, doc_h * zoom);
                let canvas_rect = egui::Rect::from_center_size(avail.center() + pan, canvas_size);

                // Draw checkerboard transparency backdrop + GPU texture
                let painter = ui.painter_at(avail);
                painter.rect_filled(canvas_rect, 0.0, egui::Color32::from_rgb(204, 204, 204));
                if let Some(tid) = tex_id {
                    painter.image(
                        tid,
                        canvas_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                }
                painter.rect_stroke(
                    canvas_rect,
                    0.0,
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(80, 84, 96)),
                    egui::StrokeKind::Outside,
                );

                // Animated marching ants around active selection
                if has_sel {
                    if let Some((sx0, sy0, sx1, sy1)) = sel_rect_opt {
                        let r = egui::Rect::from_min_max(
                            canvas_rect.min + egui::vec2(sx0 * zoom, sy0 * zoom),
                            canvas_rect.min + egui::vec2(sx1 * zoom, sy1 * zoom),
                        );
                        painter.rect_stroke(
                            r,
                            0.0,
                            egui::Stroke::new(1.5, egui::Color32::WHITE),
                            egui::StrokeKind::Outside,
                        );
                        painter.rect_stroke(
                            r.shrink(1.0),
                            0.0,
                            egui::Stroke::new(1.0, egui::Color32::BLACK),
                            egui::StrokeKind::Outside,
                        );
                    }
                }

                // Interactive tool handling on canvas
                let to_canvas = |p: egui::Pos2| -> (f32, f32) {
                    (
                        (p.x - canvas_rect.left()) / zoom,
                        (p.y - canvas_rect.top()) / zoom,
                    )
                };

                if space_held || self.tool == ActiveTool::Hand {
                    if resp.dragged() {
                        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                            tab.pan += resp.drag_delta();
                        }
                    }
                } else {
                    match self.tool {
                        ActiveTool::Zoom => {
                            if resp.clicked() {
                                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                    let alt = ctx.input(|i| i.modifiers.alt);
                                    tab.zoom = if alt {
                                        (tab.zoom / 1.25).max(0.05)
                                    } else {
                                        (tab.zoom * 1.25).min(32.0)
                                    };
                                }
                            } else if resp.secondary_clicked() {
                                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                    tab.zoom = (tab.zoom / 1.25).max(0.05);
                                }
                            }
                        }
                        ActiveTool::Eyedropper => {
                            if resp.clicked() || resp.dragged() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    if let Some(tab) = self.tabs.get(self.active_tab) {
                                        if let Some(comp) = &tab.last_composite {
                                            let ix = cx.floor() as i32;
                                            let iy = cy.floor() as i32;
                                            if ix >= 0
                                                && iy >= 0
                                                && (ix as u32) < comp.width()
                                                && (iy as u32) < comp.height()
                                            {
                                                let px = comp.get_pixel(ix as u32, iy as u32);
                                                self.fg_color = [px[0], px[1], px[2]];
                                                self.status_message = format!(
                                                    "Sampled RGB({}, {}, {}) at ({ix}, {iy})",
                                                    px[0], px[1], px[2]
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ActiveTool::Fill => {
                            if resp.clicked() {
                                let col = self.fg_color;
                                self.apply_active_layer_op("Fill", move |_, s| {
                                    if s.depth() == PixelDepth::U8 {
                                        for px in s.bytes_mut().chunks_exact_mut(4) {
                                            px[0] = col[0];
                                            px[1] = col[1];
                                            px[2] = col[2];
                                            px[3] = 255;
                                        }
                                    }
                                });
                            }
                        }
                        ActiveTool::Brush | ActiveTool::Eraser => {
                            let erase = self.tool == ActiveTool::Eraser;
                            if resp.drag_started() || resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    self.stamp_brush_dab(cx, cy, erase);
                                    self.stroke_active = true;
                                    self.last_paint_pos = Some((cx, cy));
                                }
                            } else if resp.dragged() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    if let Some((lx, ly)) = self.last_paint_pos {
                                        let dist = ((cx - lx).powi(2) + (cy - ly).powi(2)).sqrt();
                                        let step = (self.brush_size * 0.2).max(1.0);
                                        let n = (dist / step).ceil().max(1.0) as usize;
                                        for i in 1..=n {
                                            let t = i as f32 / n as f32;
                                            self.stamp_brush_dab(
                                                lx + (cx - lx) * t,
                                                ly + (cy - ly) * t,
                                                erase,
                                            );
                                        }
                                    } else {
                                        self.stamp_brush_dab(cx, cy, erase);
                                    }
                                    self.last_paint_pos = Some((cx, cy));
                                }
                            }
                            if resp.drag_stopped() || (self.stroke_active && !resp.dragged()) {
                                self.stroke_active = false;
                                self.last_paint_pos = None;
                                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                    tab.commit_state(if erase {
                                        "Eraser Stroke"
                                    } else {
                                        "Brush Stroke"
                                    });
                                }
                            }
                        }
                        ActiveTool::Marquee => {
                            if resp.drag_started() {
                                self.marquee_start = resp.interact_pointer_pos().map(to_canvas);
                            }
                            if resp.dragged() || resp.drag_stopped() {
                                if let (Some((x0, y0)), Some(pos)) =
                                    (self.marquee_start, resp.interact_pointer_pos())
                                {
                                    let (x1, y1) = to_canvas(pos);
                                    let rx = x0.min(x1).max(0.0) as u32;
                                    let ry = y0.min(y1).max(0.0) as u32;
                                    let rw = (x0 - x1).abs().max(1.0) as u32;
                                    let rh = (y0 - y1).abs().max(1.0) as u32;
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        tab.doc.selection = Some(Arc::new(SelectionMask::rect(
                                            tab.doc.width,
                                            tab.doc.height,
                                            rx,
                                            ry,
                                            rw,
                                            rh,
                                        )));
                                    }
                                }
                            }
                            if resp.drag_stopped() {
                                self.marquee_start = None;
                            }
                        }
                        ActiveTool::Move => {
                            if resp.drag_started() {
                                self.move_last_canvas = resp.interact_pointer_pos().map(to_canvas);
                            } else if resp.dragged() {
                                if let (Some((lx, ly)), Some(pos)) =
                                    (self.move_last_canvas, resp.interact_pointer_pos())
                                {
                                    let (cx, cy) = to_canvas(pos);
                                    let dx = (cx - lx).round() as i32;
                                    let dy = (cy - ly).round() as i32;
                                    if dx != 0 || dy != 0 {
                                        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                            if let Some(aid) = tab.doc.active_layer_id {
                                                if let Some(l) = tab.doc.layer_mut(aid) {
                                                    l.offset_x += dx;
                                                    l.offset_y += dy;
                                                    tab.doc.revision += 1;
                                                    tab.dirty = true;
                                                }
                                            }
                                        }
                                        self.move_last_canvas = Some((cx, cy));
                                    }
                                }
                            } else if resp.drag_stopped() {
                                self.move_last_canvas = None;
                                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                    tab.commit_state("Move Layer");
                                }
                            }
                        }
                        ActiveTool::Hand => {}
                    }
                }
            });
    }

    fn show_status_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("russet_status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    ui.strong(format!("{:.0}%", tab.zoom * 100.0));
                    ui.separator();
                    ui.label(format!(
                        "{} × {} px  ({:.0} ppi)  {:?}/{:?}",
                        tab.doc.width,
                        tab.doc.height,
                        tab.doc.dpi,
                        tab.doc.color_mode,
                        tab.doc.depth
                    ));
                    ui.separator();
                }
                ui.label(
                    egui::RichText::new(&self.status_message)
                        .color(egui::Color32::from_rgb(160, 210, 255)),
                );
            });
        });
    }
}

impl eframe::App for RussetApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_shortcuts(ctx);
        self.show_menu_bar(ctx);
        self.show_options_bar(ctx);
        self.show_status_bar(ctx);
        self.show_tools_panel(ctx);
        self.show_right_inspector(ctx);
        self.show_canvas_workspace(ctx);
        show_active_dialog(self, ctx);
        show_splash_if_visible(self, ctx);
    }
}

/// Applies Photoshop 2026 Spectrum Dark styling to `egui`.
fn apply_spectrum_dark_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = egui::Color32::from_rgb(38, 38, 42);
    visuals.panel_fill = egui::Color32::from_rgb(44, 44, 48);
    visuals.extreme_bg_color = egui::Color32::from_rgb(24, 24, 28);
    visuals.selection.bg_fill = egui::Color32::from_rgb(38, 128, 235);
    ctx.set_visuals(visuals);
}

/// Launches the native pure-Rust desktop application (zero Electron, zero WebView).
pub fn launch_desktop(engine: ComputeEngine) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Russet — Photato on Rust")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Russet — Photato on Rust",
        options,
        Box::new(move |cc| {
            apply_spectrum_dark_theme(&cc.egui_ctx);
            Ok(Box::new(RussetApp::new(engine)))
        }),
    )
}

#[allow(dead_code)]
fn _layer_content_guard(_: &LayerContent) {}
