//! Photoshop-matched modal dialogs for Russet:
//! - Two-pane New Document (with automatic Clipboard size preset)
//! - Image Size (5 Photoshop resamplers + Constrain Proportions)
//! - Canvas Size (3x3 Anchor Grid — NEVER unilaterally zooms the canvas!)
//! - Live GPU Adjustments, Filters & Distortions
//! - AI Studio (OpenRouter / OpenUncensored / Custom + On-Device AI)
//! - Local API Server (/v1 + /v2 + Web Studios)
//! - Artistic Photato Man Splash Screen & Adobe-style About Russet dialog

use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use russet_ai::{CloudAiClient, CloudImageProvider, CloudProviderConfig, CredentialStore};
use russet_core::{ColorEncoding, ColorMode, Document, PixelDepth, Surface};
use russet_gpu::ComputeBackend;
use russet_imaging::{
    brightness_contrast, build_levels_lut8, hue_saturation, levels, resize, BlackWhiteWeights,
    HueSatValues, HueSaturationParams, LevelsChannel, LevelsParams, ResamplingMethod, SphereMode,
};

use crate::gui::RussetApp;
use crate::state::{read_clipboard_image, ActiveDialog, DesktopDoc, NewDocBackground};

const SPLASH_JPEG: &[u8] = include_bytes!("../assets/russet_splash.jpg");

pub fn ensure_splash_texture(app: &mut RussetApp, ctx: &egui::Context) -> Option<egui::TextureId> {
    if app.splash.texture.is_none() {
        if let Ok(dec) = russet_io::decode_standard(SPLASH_JPEG, russet_io::ImageFormat::Jpeg) {
            let s = dec.surface;
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [s.width() as usize, s.height() as usize],
                s.bytes(),
            );
            app.splash.texture =
                Some(ctx.load_texture("russet_splash_art", img, egui::TextureOptions::LINEAR));
        }
    }
    app.splash.texture.as_ref().map(|t| t.id())
}

pub fn show_splash_if_visible(app: &mut RussetApp, ctx: &egui::Context) {
    if !app.splash.visible {
        return;
    }
    let elapsed = app.splash.shown_at.elapsed().as_secs_f32();
    if elapsed > 2.4 {
        app.splash.visible = false;
        return;
    }
    ctx.request_repaint();

    let tex_id = ensure_splash_texture(app, ctx);
    let backend_label = format!(
        "{} — {}",
        app.engine.kind().label(),
        app.engine.device_name()
    );

    egui::Area::new(egui::Id::new("russet_splash_overlay"))
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let frame = egui::Frame::window(ui.style())
                .fill(egui::Color32::from_rgb(20, 21, 26))
                .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(72, 76, 92)))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::same(0));
            frame.show(ui, |ui| {
                ui.set_width(580.0);
                if let Some(tid) = tex_id {
                    let resp = ui.add(
                        egui::Image::new(egui::load::SizedTexture::new(tid, egui::vec2(580.0, 326.0)))
                            .sense(egui::Sense::click()),
                    );
                    if resp.clicked() {
                        app.splash.visible = false;
                    }
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("RUSSET — Photato on Rust")
                                .strong()
                                .size(18.0)
                                .color(egui::Color32::WHITE),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "v{}  •  Native Pure-Rust GPU Engine ({})  •  Zero Electron",
                                env!("CARGO_PKG_VERSION"),
                                backend_label
                            ))
                            .size(11.5)
                            .color(egui::Color32::from_rgb(170, 178, 196)),
                        );
                        ui.label(
                            egui::RichText::new(
                                "© 2026 Forensic Intelligence  •  Photoshop 2026 Calibrated Imaging Engine",
                            )
                            .size(10.5)
                            .color(egui::Color32::from_rgb(125, 132, 148)),
                        );
                    });
                });
                ui.add_space(12.0);
            });
        });

    if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Space)) {
        app.splash.visible = false;
    }
}

pub fn show_active_dialog(app: &mut RussetApp, ctx: &egui::Context) {
    let Some(mut dialog) = app.dialog.take() else {
        return;
    };
    let mut keep_open = true;

    match &mut dialog {
        ActiveDialog::NewDocument {
            name,
            width,
            height,
            dpi,
            depth,
            background,
            custom_bg,
            clipboard_dims,
            paste_clipboard_on_create,
        } => {
            egui::Window::new("New Document")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_width(640.0)
                .show(ctx, |ui| {
                    ui.columns(2, |cols| {
                        // Left pane: Photoshop-style Presets (Clipboard first!)
                        cols[0].heading("Presets");
                        cols[0].separator();
                        if let Some((cw, ch)) = *clipboard_dims {
                            let btn = egui::Button::new(
                                egui::RichText::new(format!("📋 Clipboard  ({cw} × {ch} px)"))
                                    .strong(),
                            )
                            .fill(egui::Color32::from_rgb(38, 102, 190));
                            if cols[0].add_sized([280.0, 34.0], btn).clicked() {
                                *width = cw;
                                *height = ch;
                                *dpi = 72.0;
                                *paste_clipboard_on_create = true;
                            }
                            cols[0].add_space(4.0);
                        } else {
                            cols[0].label(
                                egui::RichText::new("📋 Clipboard: no image detected")
                                    .weak()
                                    .size(11.5),
                            );
                        }
                        let presets: &[(&str, u32, u32, f32)] = &[
                            ("Default Russet Canvas (1280 × 800)", 1280, 800, 72.0),
                            ("HD 1080p (1920 × 1080)", 1920, 1080, 72.0),
                            ("4K UHD (3840 × 2160)", 3840, 2160, 72.0),
                            ("Benchmark Photo (2400 × 1600)", 2400, 1600, 300.0),
                            ("Photo 6×4 in @ 300 ppi (1800 × 1200)", 1800, 1200, 300.0),
                            ("Social Square (1080 × 1080)", 1080, 1080, 72.0),
                            ("US Letter @ 300 ppi (2550 × 3300)", 2550, 3300, 300.0),
                        ];
                        for &(label, pw, ph, pdpi) in presets {
                            if cols[0]
                                .add_sized([280.0, 26.0], egui::Button::new(label))
                                .clicked()
                            {
                                *width = pw;
                                *height = ph;
                                *dpi = pdpi;
                                *paste_clipboard_on_create = false;
                            }
                        }

                        // Right pane: Preset Details
                        cols[1].heading("Preset Details");
                        cols[1].separator();
                        cols[1].horizontal(|ui| {
                            ui.label("Name:");
                            ui.text_edit_singleline(name);
                        });
                        cols[1].horizontal(|ui| {
                            ui.label("Width (px):");
                            ui.add(egui::DragValue::new(width).range(1..=30_000));
                            ui.label("Height (px):");
                            ui.add(egui::DragValue::new(height).range(1..=30_000));
                        });
                        cols[1].horizontal(|ui| {
                            ui.label("Resolution (DPI):");
                            ui.add(egui::DragValue::new(dpi).range(1.0..=1200.0).speed(1.0));
                        });
                        cols[1].horizontal(|ui| {
                            ui.label("Bit Depth:");
                            egui::ComboBox::from_id_salt("new_doc_depth")
                                .selected_text(match depth {
                                    PixelDepth::U8 => "8 bit",
                                    PixelDepth::U16 => "16 bit",
                                    PixelDepth::F32 => "32 bit (HDR)",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(depth, PixelDepth::U8, "8 bit");
                                    ui.selectable_value(depth, PixelDepth::U16, "16 bit");
                                    ui.selectable_value(depth, PixelDepth::F32, "32 bit (HDR)");
                                });
                        });
                        cols[1].horizontal(|ui| {
                            ui.label("Background:");
                            egui::ComboBox::from_id_salt("new_doc_bg")
                                .selected_text(format!("{background:?}"))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        background,
                                        NewDocBackground::White,
                                        "White",
                                    );
                                    ui.selectable_value(
                                        background,
                                        NewDocBackground::Black,
                                        "Black",
                                    );
                                    ui.selectable_value(
                                        background,
                                        NewDocBackground::Transparent,
                                        "Transparent",
                                    );
                                    ui.selectable_value(
                                        background,
                                        NewDocBackground::Custom,
                                        "Custom",
                                    );
                                });
                            if *background == NewDocBackground::Custom {
                                ui.color_edit_button_srgb(custom_bg);
                            }
                        });
                        if clipboard_dims.is_some() {
                            cols[1].checkbox(
                                paste_clipboard_on_create,
                                "Paste clipboard image into new document",
                            );
                        }
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui
                            .add(
                                egui::Button::new("Create")
                                    .fill(egui::Color32::from_rgb(38, 128, 235)),
                            )
                            .clicked()
                        {
                            let enc = if *depth == PixelDepth::F32 {
                                ColorEncoding::LinearRgb
                            } else {
                                ColorEncoding::SRgb
                            };
                            let mut doc = Document::new_with_format(
                                name.clone(),
                                (*width).max(1),
                                (*height).max(1),
                                ColorMode::Rgb,
                                *depth,
                                enc,
                            );
                            doc.dpi = *dpi;
                            let bg_rgba = match background {
                                NewDocBackground::White => [255, 255, 255, 255],
                                NewDocBackground::Black => [0, 0, 0, 255],
                                NewDocBackground::Transparent => [0, 0, 0, 0],
                                NewDocBackground::Custom => {
                                    [custom_bg[0], custom_bg[1], custom_bg[2], 255]
                                }
                            };
                            let bg_s = Surface::filled(doc.width, doc.height, bg_rgba);
                            let bg_s = if *depth == PixelDepth::U8 {
                                bg_s
                            } else {
                                bg_s.converted(*depth, enc)
                            };
                            doc.add_background_layer(bg_s);
                            if *paste_clipboard_on_create {
                                if let Some(cb_surf) = read_clipboard_image() {
                                    let layer_surf = if *depth == PixelDepth::U8 {
                                        cb_surf
                                    } else {
                                        cb_surf.converted(*depth, enc)
                                    };
                                    doc.add_raster_layer("Clipboard", layer_surf, None);
                                }
                            }
                            app.open_new_tab(DesktopDoc::new(doc, None));
                            app.status_message = format!("Created {} ({}×{})", name, width, height);
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::ImageSize {
            width,
            height,
            constrain,
            aspect,
            method,
        } => {
            egui::Window::new("Image Size")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Width (px):");
                        if ui
                            .add(egui::DragValue::new(width).range(1..=30_000))
                            .changed()
                            && *constrain
                        {
                            *height = ((*width as f64 / *aspect).round() as u32).max(1);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Height (px):");
                        if ui
                            .add(egui::DragValue::new(height).range(1..=30_000))
                            .changed()
                            && *constrain
                        {
                            *width = ((*height as f64 * *aspect).round() as u32).max(1);
                        }
                    });
                    ui.checkbox(constrain, "Constrain Proportions");
                    ui.horizontal(|ui| {
                        ui.label("Resample:");
                        egui::ComboBox::from_id_salt("resample_method")
                            .selected_text(format!("{method:?}"))
                            .show_ui(ui, |ui| {
                                for m in [
                                    ResamplingMethod::Bicubic,
                                    ResamplingMethod::BicubicSharper,
                                    ResamplingMethod::BicubicSmoother,
                                    ResamplingMethod::Bilinear,
                                    ResamplingMethod::Nearest,
                                ] {
                                    ui.selectable_value(method, m, format!("{m:?}"));
                                }
                            });
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("OK").clicked() {
                            let (nw, nh, m) = (*width, *height, *method);
                            let t0 = Instant::now();
                            if let Some(tab) = app.active_tab_mut() {
                                for layer in &mut tab.doc.layers {
                                    if let russet_core::LayerContent::Raster(s) = &mut layer.content
                                    {
                                        if let Ok(r) = resize(s, nw, nh, m) {
                                            *s = Arc::new(r);
                                        }
                                    }
                                }
                                tab.doc.width = nw;
                                tab.doc.height = nh;
                                tab.doc.selection = None;
                                tab.commit_state(format!("Image Size ({nw}×{nh})"));
                            }
                            app.status_message = format!(
                                "Image Size ({nw}×{nh}, {m:?}): {:.1} ms",
                                t0.elapsed().as_secs_f64() * 1000.0
                            );
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::CanvasSize {
            width,
            height,
            anchor_x,
            anchor_y,
        } => {
            egui::Window::new("Canvas Size")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Width (px):");
                        ui.add(egui::DragValue::new(width).range(1..=30_000));
                        ui.label("Height (px):");
                        ui.add(egui::DragValue::new(height).range(1..=30_000));
                    });
                    ui.label("Anchor:");
                    egui::Grid::new("canvas_anchor_grid").show(ui, |ui| {
                        for row in 0..3usize {
                            for col in 0..3usize {
                                let selected = *anchor_x == col && *anchor_y == row;
                                let sym = if selected { "●" } else { "·" };
                                if ui
                                    .add_sized(
                                        [28.0, 28.0],
                                        egui::SelectableLabel::new(selected, sym),
                                    )
                                    .clicked()
                                {
                                    *anchor_x = col;
                                    *anchor_y = row;
                                }
                            }
                            ui.end_row();
                        }
                    });
                    ui.label(
                        egui::RichText::new(
                            "Note: Viewport zoom remains unchanged (Photoshop parity).",
                        )
                        .weak()
                        .size(11.0),
                    );
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("OK").clicked() {
                            let (nw, nh, ax, ay) = (*width, *height, *anchor_x, *anchor_y);
                            if let Some(tab) = app.active_tab_mut() {
                                let ow = tab.doc.width as i32;
                                let oh = tab.doc.height as i32;
                                let dx = match ax {
                                    0 => 0,
                                    1 => (nw as i32 - ow) / 2,
                                    _ => nw as i32 - ow,
                                };
                                let dy = match ay {
                                    0 => 0,
                                    1 => (nh as i32 - oh) / 2,
                                    _ => nh as i32 - oh,
                                };
                                // Preserve exact tab.zoom — NEVER unilaterally zoom!
                                for layer in &mut tab.doc.layers {
                                    if let russet_core::LayerContent::Raster(s) = &mut layer.content
                                    {
                                        let mut next = Surface::new_with_depth(
                                            nw,
                                            nh,
                                            s.depth(),
                                            s.color_encoding(),
                                        );
                                        for y in 0..s.height() {
                                            let ty = y as i32 + dy;
                                            if ty < 0 || ty >= nh as i32 {
                                                continue;
                                            }
                                            for x in 0..s.width() {
                                                let tx = x as i32 + dx;
                                                if tx < 0 || tx >= nw as i32 {
                                                    continue;
                                                }
                                                next.set_pixel_f32(
                                                    tx as u32,
                                                    ty as u32,
                                                    s.get_pixel_f32(x, y),
                                                );
                                            }
                                        }
                                        *s = Arc::new(next);
                                    }
                                }
                                tab.doc.width = nw;
                                tab.doc.height = nh;
                                tab.doc.selection = None;
                                tab.commit_state(format!("Canvas Size ({nw}×{nh})"));
                            }
                            app.status_message =
                                format!("Canvas Size set to {nw}×{nh} (zoom preserved)");
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::Levels {
            input_black,
            input_white,
            gamma,
            output_black,
            output_white,
        } => {
            egui::Window::new("Levels")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(input_black, 0..=253).text("Input Shadows"));
                    ui.add(egui::Slider::new(gamma, 0.1..=9.99).text("Midtones (Gamma)"));
                    ui.add(egui::Slider::new(input_white, 2..=255).text("Input Highlights"));
                    ui.separator();
                    ui.add(egui::Slider::new(output_black, 0..=255).text("Output Shadows"));
                    ui.add(egui::Slider::new(output_white, 0..=255).text("Output Highlights"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let ch = LevelsChannel {
                                input_black: *input_black,
                                input_white: (*input_white).max(input_black.saturating_add(1)),
                                gamma: *gamma,
                                output_black: *output_black,
                                output_white: *output_white,
                            };
                            app.apply_active_layer_op("Levels", move |eng, s| {
                                if s.depth() == PixelDepth::U8 {
                                    let lut = build_levels_lut8(ch);
                                    eng.apply_lut_rgb8(s, &lut, &lut, &lut);
                                } else {
                                    *s = levels(
                                        s,
                                        LevelsParams {
                                            rgb: ch,
                                            ..Default::default()
                                        },
                                    );
                                }
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::BrightnessContrast {
            brightness,
            contrast,
            legacy,
        } => {
            egui::Window::new("Brightness / Contrast")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(brightness, -150..=150).text("Brightness"));
                    ui.add(egui::Slider::new(contrast, -50..=100).text("Contrast"));
                    ui.checkbox(legacy, "Use Legacy");
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("OK").clicked() {
                            let (b, c, leg) = (*brightness, *contrast, *legacy);
                            app.apply_active_layer_op("Brightness/Contrast", move |_eng, s| {
                                *s = brightness_contrast(s, b, c, leg);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::Vibrance {
            vibrance,
            saturation,
        } => {
            egui::Window::new("Vibrance")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(vibrance, -100.0..=100.0).text("Vibrance"));
                    ui.add(egui::Slider::new(saturation, -100.0..=100.0).text("Saturation"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let (v, sat) = (*vibrance as f64, *saturation as f64);
                            app.apply_active_layer_op("Vibrance", move |eng, s| {
                                eng.vibrance(s, v, sat);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::PhotoFilter {
            rgb,
            density,
            preserve_luminosity,
        } => {
            egui::Window::new("Photo Filter")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Warming (85)").clicked() {
                            *rgb = [236, 138, 0];
                        }
                        if ui.button("Cooling (80)").clicked() {
                            *rgb = [0, 109, 255];
                        }
                        if ui.button("Sepia").clicked() {
                            *rgb = [172, 122, 51];
                        }
                        ui.color_edit_button_srgb(rgb);
                    });
                    ui.add(egui::Slider::new(density, 1.0..=100.0).text("Density %"));
                    ui.checkbox(preserve_luminosity, "Preserve Luminosity");
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let (c, d, pres) = (*rgb, *density as f64, *preserve_luminosity);
                            app.apply_active_layer_op("Photo Filter", move |eng, s| {
                                eng.photo_filter(s, c, d, pres);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::BlackWhite {
            red,
            yellow,
            green,
            cyan,
            blue,
            magenta,
        } => {
            egui::Window::new("Black & White (6-Channel)")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(red, -200.0..=300.0).text("Reds"));
                    ui.add(egui::Slider::new(yellow, -200.0..=300.0).text("Yellows"));
                    ui.add(egui::Slider::new(green, -200.0..=300.0).text("Greens"));
                    ui.add(egui::Slider::new(cyan, -200.0..=300.0).text("Cyans"));
                    ui.add(egui::Slider::new(blue, -200.0..=300.0).text("Blues"));
                    ui.add(egui::Slider::new(magenta, -200.0..=300.0).text("Magentas"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let w = BlackWhiteWeights {
                                red: *red,
                                yellow: *yellow,
                                green: *green,
                                cyan: *cyan,
                                blue: *blue,
                                magenta: *magenta,
                            };
                            app.apply_active_layer_op("Black & White", move |eng, s| {
                                eng.black_white(s, w);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::HueSaturation {
            hue,
            saturation,
            lightness,
            colorize,
        } => {
            egui::Window::new("Hue / Saturation")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(hue, -180..=180).text("Hue"));
                    ui.add(egui::Slider::new(saturation, -100..=100).text("Saturation"));
                    ui.add(egui::Slider::new(lightness, -100..=100).text("Lightness"));
                    ui.checkbox(colorize, "Colorize");
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("OK").clicked() {
                            let hs = HueSaturationParams {
                                master: HueSatValues {
                                    hue: *hue,
                                    saturation: *saturation,
                                    lightness: *lightness,
                                },
                                colorize: *colorize,
                                ..Default::default()
                            };
                            app.apply_active_layer_op("Hue/Saturation", move |_eng, s| {
                                *s = hue_saturation(s, &hs);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::GaussianBlur { radius } => {
            egui::Window::new("Gaussian Blur")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(radius, 0.1..=40.0).text("Radius (px)"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let r = *radius as f64;
                            app.apply_active_layer_op(
                                format!("Gaussian Blur ({r:.1}px)"),
                                move |eng, s| {
                                    eng.gaussian_blur(s, r);
                                },
                            );
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::UnsharpMask {
            amount,
            radius,
            threshold,
        } => {
            egui::Window::new("Unsharp Mask")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(amount, 1.0..=500.0).text("Amount %"));
                    ui.add(egui::Slider::new(radius, 0.1..=25.0).text("Radius (px)"));
                    ui.add(egui::Slider::new(threshold, 0..=255).text("Threshold"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let (a, r, t) = (*amount as f64, *radius as f64, *threshold);
                            app.apply_active_layer_op("Unsharp Mask", move |eng, s| {
                                eng.unsharp_mask(s, a, r, t);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::HighPass { radius } => {
            egui::Window::new("High Pass")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(radius, 0.1..=40.0).text("Radius (px)"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let r = *radius as f64;
                            app.apply_active_layer_op("High Pass", move |eng, s| {
                                eng.high_pass(s, r);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::MotionBlur { angle, distance } => {
            egui::Window::new("Motion Blur")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(angle, -90.0..=90.0).text("Angle (°)"));
                    ui.add(egui::Slider::new(distance, 1.0..=200.0).text("Distance (px)"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let (a, d) = (*angle as f64, *distance as f64);
                            app.apply_active_layer_op("Motion Blur", move |eng, s| {
                                eng.motion_blur(s, a, d);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::SurfaceBlur { radius, threshold } => {
            egui::Window::new("Surface Blur")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(radius, 1..=30).text("Radius (px)"));
                    ui.add(egui::Slider::new(threshold, 1..=255).text("Threshold"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let (r, t) = (*radius, *threshold);
                            app.apply_active_layer_op("Surface Blur", move |eng, s| {
                                eng.surface_blur(s, r, t);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::Mosaic { cell_size } => {
            egui::Window::new("Pixelate: Mosaic")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(cell_size, 2..=128).text("Cell Size (px)"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let c = *cell_size;
                            app.apply_active_layer_op("Mosaic", move |eng, s| {
                                eng.mosaic(s, c);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::Twirl { angle } => {
            egui::Window::new("Distort: Twirl")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(angle, -999.0..=999.0).text("Angle (°)"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let a = *angle as f64;
                            app.apply_active_layer_op("Twirl", move |eng, s| {
                                eng.twirl(s, a);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::Spherize { amount, mode } => {
            egui::Window::new("Distort: Spherize")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(amount, -100.0..=100.0).text("Amount %"));
                    ui.horizontal(|ui| {
                        ui.label("Mode:");
                        egui::ComboBox::from_id_salt("spherize_mode")
                            .selected_text(format!("{mode:?}"))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(mode, SphereMode::Normal, "Normal");
                                ui.selectable_value(
                                    mode,
                                    SphereMode::HorizontalOnly,
                                    "Horizontal Only",
                                );
                                ui.selectable_value(
                                    mode,
                                    SphereMode::VerticalOnly,
                                    "Vertical Only",
                                );
                            });
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let (a, m) = (*amount as f64, *mode);
                            app.apply_active_layer_op("Spherize", move |eng, s| {
                                eng.spherize(s, a, m);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::Pinch { amount } => {
            egui::Window::new("Distort: Pinch")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.add(egui::Slider::new(amount, -100.0..=100.0).text("Amount %"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        if ui.button("Apply (GPU)").clicked() {
                            let a = *amount as f64;
                            app.apply_active_layer_op("Pinch", move |eng, s| {
                                eng.pinch(s, a);
                            });
                            keep_open = false;
                        }
                    });
                });
        }

        ActiveDialog::AiStudio {
            provider,
            base_url,
            model,
            api_key,
            prompt,
            feather,
            status,
        } => {
            egui::Window::new("BYOK Generative AI Studio (OpenRouter / OpenUncensored / Custom)")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_width(500.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Provider:");
                        for p in CloudImageProvider::ALL {
                            if ui
                                .selectable_label(*provider == p, p.display_name())
                                .clicked()
                            {
                                *provider = p;
                                *base_url = p.default_base_url().to_string();
                                *api_key = app
                                    .credentials
                                    .get_api_key(p)
                                    .ok()
                                    .flatten()
                                    .unwrap_or_default();
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Base URL:");
                        ui.text_edit_singleline(base_url);
                    });
                    ui.horizontal(|ui| {
                        ui.label("API Key:");
                        ui.add(egui::TextEdit::singleline(api_key).password(true));
                        if ui.button("Save Key").clicked() {
                            let _ = app.credentials.set_api_key(*provider, api_key);
                            *status =
                                format!("Saved {} key for this session.", provider.display_name());
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Model ID:");
                        ui.text_edit_singleline(model);
                    });
                    ui.label("Prompt (Generate Image or Selection-Masked Generative Fill):");
                    ui.text_edit_multiline(prompt);
                    ui.add(
                        egui::Slider::new(feather, 0.0..=20.0).text("Selection Mask Feather (px)"),
                    );
                    if !status.is_empty() {
                        ui.label(
                            egui::RichText::new(status.as_str())
                                .color(egui::Color32::from_rgb(130, 210, 255)),
                        );
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Close").clicked() {
                            keep_open = false;
                        }
                        if ui
                            .button("Generative Fill / Edit Active Document")
                            .clicked()
                        {
                            let cfg = CloudProviderConfig {
                                provider: *provider,
                                base_url: if base_url.trim().is_empty() {
                                    None
                                } else {
                                    Some(base_url.clone())
                                },
                                model: model.clone(),
                                api_key: api_key.clone(),
                            };
                            let client = CloudAiClient::new();
                            let pr = prompt.clone();
                            let fpx = *feather as f64;
                            if let Some(tab) = app.tabs.get_mut(app.active_tab) {
                                let res = app.tokio_rt.block_on(
                                    client.apply_generative_fill_to_document(
                                        &mut tab.doc,
                                        &cfg,
                                        &pr,
                                        fpx,
                                    ),
                                );
                                match res {
                                    Ok(_) => {
                                        tab.commit_state(format!("AI Fill: {pr}"));
                                        *status = "Added non-destructive AI layer!".into();
                                        keep_open = false;
                                    }
                                    Err(e) => *status = format!("Error: {e}"),
                                }
                            }
                        }
                    });
                });
        }

        ActiveDialog::LocalApiServer => {
            egui::Window::new("Local HTTP API & Browser Web Studios")
                .collapsible(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_width(480.0)
                .show(ctx, |ui| {
                    if let Some(srv) = &app.live_server {
                        ui.label(
                            egui::RichText::new("● Running locally on 127.0.0.1 (Loopback Only)")
                                .color(egui::Color32::from_rgb(100, 225, 130))
                                .strong(),
                        );
                        ui.label(format!("Interactive /v1 Web Studio:  {}/studio/v1", srv.url));
                        ui.label(format!("Local Adobe /v2 Studio:      {}/studio/v2", srv.url));
                        ui.horizontal(|ui| {
                            ui.label("Session Bearer Token:");
                            let mut tok = srv.token.clone();
                            ui.text_edit_singleline(&mut tok);
                            if ui.button("Copy Token").clicked() {
                                ctx.copy_text(srv.token.clone());
                            }
                        });
                        if ui.button("Stop Local Server").clicked() {
                            if let Some(s) = app.live_server.take() {
                                s.handle.abort();
                            }
                        }
                    } else {
                        ui.label("Start Russet's authenticated loopback HTTP server to use the /v1 interactive API, drop-in local Adobe /v2 API, and bundled strict-CSP Web Studios.");
                        if ui
                            .add(
                                egui::Button::new("Start Server on 127.0.0.1:8765")
                                    .fill(egui::Color32::from_rgb(38, 128, 235)),
                            )
                            .clicked()
                        {
                            app.start_local_api_server(8765);
                        }
                    }
                    ui.separator();
                    if ui.button("Close").clicked() {
                        keep_open = false;
                    }
                });
        }

        ActiveDialog::About => {
            let tex_id = ensure_splash_texture(app, ctx);
            egui::Window::new("About Russet")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_width(580.0)
                .show(ctx, |ui| {
                    if let Some(tid) = tex_id {
                        ui.add(egui::Image::new(egui::load::SizedTexture::new(
                            tid,
                            egui::vec2(560.0, 315.0),
                        )));
                    }
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new("Russet — Photato on Rust")
                            .strong()
                            .size(18.0),
                    );
                    ui.label(format!(
                        "Version {}  •  Baseline: Photato Build 1089 (410/415 PS 27.2.0 Oracle Parity)",
                        env!("CARGO_PKG_VERSION")
                    ));
                    ui.label(format!(
                        "Active GPU Compute: {} — {} (22 Universal WGSL Shaders)",
                        app.engine.kind().label(),
                        app.engine.device_name()
                    ));
                    ui.label("100% Pure Rust • Zero Electron • Zero WebView • Cross-Platform Metal / Vulkan / DirectX 12");
                    ui.label("© 2026 Forensic Intelligence  •  https://www.forensicintelligence.ca/photato/");
                    ui.separator();
                    if ui.button("OK").clicked() {
                        keep_open = false;
                    }
                });
        }
    }

    if keep_open {
        app.dialog = Some(dialog);
    }
}
