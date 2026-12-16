//! Complete Photoshop 2026 / Photato Build 1089 Menu Bar (`Russet`, `File`, `Edit`,
//! `Image`, `Layer`, `Type`, `Select`, `Filter`, `View`, `Plugins`, `Window`, `Help`).

use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use russet_ai::{
    remove_background, segment_sky, segment_subject, super_resolve, CloudImageProvider,
};
use russet_core::{AdjustmentSpec, ColorMode, LayerContent, Pixel, PixelDepth, SelectionMask};
use russet_gpu::ComputeBackend;
use russet_imaging::{
    blur_3x3, composite_document, desaturate, equalize, find_edges, sharpen_3x3, sharpen_more_3x3,
    solarize, BlackWhiteWeights, PolarMode, ResamplingMethod, RippleSize, SphereMode, ZigZagStyle,
};

use crate::gui::RussetApp;
use crate::state::{
    ActiveDialog, ActiveTool, BotDockTab, FillChoice, MidDockTab, SecondaryDrawer,
    SelectionModifyKind, StudioTheme, TopDockTab,
};

pub fn show_photoshop_menu_bar(app: &mut RussetApp, ctx: &egui::Context) {
    let frame = egui::Frame::NONE
        .fill(StudioTheme::CHROME)
        .inner_margin(egui::Margin::symmetric(6, 3));
    egui::TopBottomPanel::top("russet_menu_bar")
        .frame(frame)
        .show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                // 1. Russet (App Menu — matches Photato menu)
                ui.menu_button("Russet", |ui| {
                    if ui.button("About Russet…").clicked() {
                        app.dialog = Some(ActiveDialog::About);
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Settings…", |ui| {
                        if ui.button("OpenRouter / OpenUncensored AI…").clicked() {
                            app.open_ai_studio_dialog(CloudImageProvider::OpenRouter);
                            ui.close_menu();
                        }
                        if ui.button("Local Automation API & Web Studios…").clicked() {
                            app.dialog = Some(ActiveDialog::LocalApiServer);
                            ui.close_menu();
                        }
                        if ui.button("Color Settings / Convert Profile…").clicked() {
                            app.dialog = Some(ActiveDialog::ConvertProfile {
                                source: 0,
                                target: 1,
                                intent: 1,
                            });
                            ui.close_menu();
                        }
                        if ui.button("GPU & System Info…").clicked() {
                            app.dialog = Some(ActiveDialog::SystemInfo);
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui.button("Quit Russet  (⌘Q)").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        ui.close_menu();
                    }
                });

                // 2. File
                ui.menu_button("File", |ui| {
                    if ui.button("New…  (⌘N)").clicked() {
                        app.open_new_document_dialog();
                        ui.close_menu();
                    }
                    if ui.button("New from Clipboard").clicked() {
                        app.new_from_clipboard();
                        ui.close_menu();
                    }
                    if ui.button("Open…  (⌘O)").clicked() {
                        app.open_file_dialog();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Close  (⌘W)").clicked() {
                        app.close_active_tab();
                        ui.close_menu();
                    }
                    if ui.button("Close Others").clicked() {
                        app.close_other_tabs();
                        ui.close_menu();
                    }
                    if ui.button("Save  (⌘S)").clicked() {
                        app.save_file_dialog(false);
                        ui.close_menu();
                    }
                    if ui.button("Save As…  (⇧⌘S)").clicked() {
                        app.save_file_dialog(true);
                        ui.close_menu();
                    }
                    if ui.button("Save a Copy…  (⌥⌘S)").clicked() {
                        app.save_file_dialog(true);
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Export", |ui| {
                        if ui.button("Quick Export as PNG").clicked() {
                            app.quick_export_png();
                            ui.close_menu();
                        }
                        if ui.button("Export As…  (⌥⇧⌘W)").clicked() {
                            app.open_export_as_dialog();
                            ui.close_menu();
                        }
                        if ui.button("Export Layers to PSD…").clicked() {
                            app.save_file_dialog(true);
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui.button("Place Embedded…").clicked() {
                        app.place_embedded_dialog();
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Scripts", |ui| {
                        if ui.button("Image Processor… (Batch Folder)").clicked() {
                            app.dialog = Some(ActiveDialog::ImageProcessor {
                                input_dir: String::new(),
                                output_dir: String::new(),
                                format_idx: 0,
                                resize_enabled: false,
                                max_w: 1920,
                                max_h: 1080,
                                action_idx: 0,
                                status: String::new(),
                            });
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Delete All Empty Layers").clicked() {
                            app.delete_hidden_or_empty_layers(false);
                            ui.close_menu();
                        }
                        if ui.button("Flatten All Masks").clicked() {
                            app.flatten_all_masks();
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui.button("File Info…").clicked() {
                        app.dialog = Some(ActiveDialog::SystemInfo);
                        ui.close_menu();
                    }
                });

                // 3. Edit
                ui.menu_button("Edit", |ui| {
                    if ui.button("Undo  (⌘Z)").clicked() {
                        app.undo();
                        ui.close_menu();
                    }
                    if ui.button("Redo  (⇧⌘Z)").clicked() {
                        app.redo();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Cut  (⌘X)").clicked() {
                        app.copy_to_clipboard();
                        app.clear_selection_or_layer();
                        ui.close_menu();
                    }
                    if ui.button("Copy  (⌘C)").clicked() {
                        app.copy_to_clipboard();
                        ui.close_menu();
                    }
                    if ui.button("Copy Merged  (⇧⌘C)").clicked() {
                        app.copy_to_clipboard();
                        ui.close_menu();
                    }
                    if ui.button("Paste  (⌘V)").clicked() {
                        app.paste_from_clipboard();
                        ui.close_menu();
                    }
                    if ui.button("Clear").clicked() {
                        app.clear_selection_or_layer();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Fill…  (⇧F5)").clicked() {
                        app.dialog = Some(ActiveDialog::Fill {
                            contents: FillChoice::Foreground,
                            opacity_pct: 100.0,
                        });
                        ui.close_menu();
                    }
                    if ui.button("Content-Aware Fill…").clicked() {
                        app.dialog = Some(ActiveDialog::ContentAwareFill {
                            iterations: 48,
                            feather_px: 2.0,
                        });
                        ui.close_menu();
                    }
                    if ui.button("Stroke…").clicked() {
                        app.open_layer_style_dialog(true);
                        ui.close_menu();
                    }
                    if ui
                        .button("Generative Fill… (OpenRouter / OpenUncensored)")
                        .clicked()
                    {
                        app.open_ai_studio_dialog(CloudImageProvider::OpenRouter);
                        ui.close_menu();
                    }
                    if ui.button("Generate Image…").clicked() {
                        app.open_ai_studio_dialog(CloudImageProvider::OpenRouter);
                        ui.close_menu();
                    }
                    if ui.button("Prompt to Edit…").clicked() {
                        app.open_ai_studio_dialog(CloudImageProvider::OpenUncensored);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Free Transform  (⌘T)").clicked() {
                        app.start_free_transform();
                        ui.close_menu();
                    }
                    ui.menu_button("Transform", |ui| {
                        if ui.button("Rotate 180°").clicked() {
                            app.rotate_canvas(180);
                            ui.close_menu();
                        }
                        if ui.button("Rotate 90° Clockwise").clicked() {
                            app.rotate_canvas(90);
                            ui.close_menu();
                        }
                        if ui.button("Rotate 90° Counter Clockwise").clicked() {
                            app.rotate_canvas(-90);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Flip Horizontal").clicked() {
                            app.flip_document(true);
                            ui.close_menu();
                        }
                        if ui.button("Flip Vertical").clicked() {
                            app.flip_document(false);
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui.button("Convert to Profile…").clicked() {
                        app.dialog = Some(ActiveDialog::ConvertProfile {
                            source: 0,
                            target: 1,
                            intent: 1,
                        });
                        ui.close_menu();
                    }
                });

                // 4. Image
                ui.menu_button("Image", |ui| {
                    ui.menu_button("Mode", |ui| {
                        if ui.button("RGB Color").clicked() {
                            app.set_document_mode(ColorMode::Rgb);
                            ui.close_menu();
                        }
                        if ui.button("Grayscale").clicked() {
                            app.set_document_mode(ColorMode::Grayscale);
                            ui.close_menu();
                        }
                        if ui.button("CMYK Color").clicked() {
                            app.set_document_mode(ColorMode::Cmyk);
                            ui.close_menu();
                        }
                        if ui.button("Lab Color").clicked() {
                            app.set_document_mode(ColorMode::Lab);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("8 Bits/Channel").clicked() {
                            app.set_document_depth(PixelDepth::U8);
                            ui.close_menu();
                        }
                        if ui.button("16 Bits/Channel").clicked() {
                            app.set_document_depth(PixelDepth::U16);
                            ui.close_menu();
                        }
                        if ui.button("32 Bits/Channel (HDR)").clicked() {
                            app.set_document_depth(PixelDepth::F32);
                            ui.close_menu();
                        }
                    });

                    ui.menu_button("Adjustments", |ui| {
                        if ui.button("Brightness/Contrast…").clicked() {
                            app.dialog = Some(ActiveDialog::BrightnessContrast {
                                brightness: 0,
                                contrast: 0,
                                legacy: false,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Levels…  (⌘L)").clicked() {
                            app.dialog = Some(ActiveDialog::Levels {
                                input_black: 0,
                                input_white: 255,
                                gamma: 1.0,
                                output_black: 0,
                                output_white: 255,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Curves…  (⌘M)").clicked() {
                            app.dialog = Some(ActiveDialog::Curves {
                                shadow_out: 64,
                                mid_out: 128,
                                highlight_out: 192,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Exposure…").clicked() {
                            app.dialog = Some(ActiveDialog::Exposure {
                                exposure: 0.0,
                                offset: 0.0,
                                gamma: 1.0,
                            });
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Vibrance…").clicked() {
                            app.dialog = Some(ActiveDialog::Vibrance {
                                vibrance: 35.0,
                                saturation: 10.0,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Hue/Saturation…  (⌘U)").clicked() {
                            app.dialog = Some(ActiveDialog::HueSaturation {
                                hue: 0,
                                saturation: 0,
                                lightness: 0,
                                colorize: false,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Color Balance…  (⌘B)").clicked() {
                            app.dialog = Some(ActiveDialog::ColorBalance {
                                cyan_red: 0,
                                magenta_green: 0,
                                yellow_blue: 0,
                                preserve_luminosity: true,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Black & White…  (⌥⇧⌘B)").clicked() {
                            let d = BlackWhiteWeights::default();
                            app.dialog = Some(ActiveDialog::BlackWhite {
                                red: d.red,
                                yellow: d.yellow,
                                green: d.green,
                                cyan: d.cyan,
                                blue: d.blue,
                                magenta: d.magenta,
                                tint: false,
                                tint_rgb: [225, 211, 179],
                            });
                            ui.close_menu();
                        }
                        if ui.button("Photo Filter…").clicked() {
                            app.dialog = Some(ActiveDialog::PhotoFilter {
                                rgb: [236, 138, 0],
                                density: 25.0,
                                preserve_luminosity: true,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Channel Mixer…").clicked() {
                            app.dialog = Some(ActiveDialog::ChannelMixer {
                                rr: 100.0,
                                rg: 0.0,
                                rb: 0.0,
                                gr: 0.0,
                                gg: 100.0,
                                gb: 0.0,
                                br: 0.0,
                                bg: 0.0,
                                bb: 100.0,
                                monochrome: false,
                            });
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Invert  (⌘I)").clicked() {
                            app.apply_active_layer_op("Invert", |eng, s| eng.invert(s));
                            ui.close_menu();
                        }
                        if ui.button("Posterize…").clicked() {
                            app.dialog = Some(ActiveDialog::Posterize { levels: 4 });
                            ui.close_menu();
                        }
                        if ui.button("Threshold…").clicked() {
                            app.dialog = Some(ActiveDialog::Threshold { level: 128 });
                            ui.close_menu();
                        }
                        if ui.button("Gradient Map…").clicked() {
                            app.dialog = Some(ActiveDialog::GradientMap {
                                shadow_rgb: [18, 28, 72],
                                highlight_rgb: [250, 215, 135],
                                reverse: false,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Selective Color…").clicked() {
                            app.dialog = Some(ActiveDialog::SelectiveColor {
                                range: 0,
                                cyan: 0,
                                magenta: 0,
                                yellow: 0,
                                black: 0,
                                relative: true,
                            });
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Desaturate  (⇧⌘U)").clicked() {
                            app.apply_active_layer_op("Desaturate", |_, s| *s = desaturate(s));
                            ui.close_menu();
                        }
                        if ui.button("Equalize").clicked() {
                            app.apply_active_layer_op("Equalize", |_, s| *s = equalize(s));
                            ui.close_menu();
                        }
                    });

                    ui.separator();
                    if ui.button("Auto Tone  (⇧⌘L)").clicked() {
                        app.apply_active_layer_op("Auto Tone", |_, s| *s = equalize(s));
                        ui.close_menu();
                    }
                    if ui.button("Auto Contrast  (⌥⇧⌘L)").clicked() {
                        app.apply_auto_contrast();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Image Size…  (⌥⌘I)").clicked() {
                        if let Some(tab) = app.tabs.get(app.active_tab) {
                            let (w, h) = (tab.doc.width, tab.doc.height);
                            app.dialog = Some(ActiveDialog::ImageSize {
                                width: w,
                                height: h,
                                constrain: true,
                                aspect: (w as f64) / (h.max(1) as f64),
                                method: ResamplingMethod::Bicubic,
                            });
                        }
                        ui.close_menu();
                    }
                    if ui
                        .button("Generative Upscale (2× Super-Res)  (⌥⇧⌘U)")
                        .clicked()
                    {
                        let t0 = Instant::now();
                        if let Some(tab) = app.active_tab_mut() {
                            if let Ok(flat) = composite_document(&tab.doc) {
                                if let Ok(up) = super_resolve(&flat, 2) {
                                    tab.doc.width = up.width();
                                    tab.doc.height = up.height();
                                    tab.doc.layers.clear();
                                    tab.doc.add_background_layer(up);
                                    tab.commit_state("Generative Upscale 2×");
                                    app.status_message = format!(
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
                    if ui.button("Canvas Size…  (⌥⌘C)").clicked() {
                        if let Some(tab) = app.tabs.get(app.active_tab) {
                            app.dialog = Some(ActiveDialog::CanvasSize {
                                width: tab.doc.width,
                                height: tab.doc.height,
                                anchor_x: 1,
                                anchor_y: 1,
                            });
                        }
                        ui.close_menu();
                    }
                    ui.menu_button("Image Rotation", |ui| {
                        if ui.button("180°").clicked() {
                            app.rotate_canvas(180);
                            ui.close_menu();
                        }
                        if ui.button("90° Clockwise").clicked() {
                            app.rotate_canvas(90);
                            ui.close_menu();
                        }
                        if ui.button("90° Counter Clockwise").clicked() {
                            app.rotate_canvas(-90);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Flip Canvas Horizontal").clicked() {
                            app.flip_document(true);
                            ui.close_menu();
                        }
                        if ui.button("Flip Canvas Vertical").clicked() {
                            app.flip_document(false);
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui.button("Crop").clicked() {
                        app.crop_to_selection_or_rect();
                        ui.close_menu();
                    }
                    if ui.button("Duplicate…").clicked() {
                        app.duplicate_active_document();
                        ui.close_menu();
                    }
                    if ui.button("Apply Image…").clicked() {
                        app.dialog = Some(ActiveDialog::ApplyImage {
                            source_layer_idx: 0,
                            channel: 0,
                            blend_mode: russet_core::BlendMode::Multiply,
                            opacity_pct: 100.0,
                            invert: false,
                        });
                        ui.close_menu();
                    }
                });

                // 5. Layer
                ui.menu_button("Layer", |ui| {
                    ui.menu_button("New", |ui| {
                        if ui.button("Layer…  (⇧⌘N)").clicked() {
                            app.add_new_raster_layer();
                            ui.close_menu();
                        }
                        if ui.button("Group…").clicked() {
                            if let Some(tab) = app.active_tab_mut() {
                                let idx = tab.doc.layers.len() + 1;
                                tab.doc.add_group(format!("Group {idx}"), true, None);
                                tab.commit_state("New Group");
                            }
                            ui.close_menu();
                        }
                        if ui.button("Layer Via Copy  (⌘J)").clicked() {
                            app.duplicate_active_layer();
                            ui.close_menu();
                        }
                    });
                    if ui.button("Duplicate Layer…").clicked() {
                        app.duplicate_active_layer();
                        ui.close_menu();
                    }
                    ui.menu_button("Delete", |ui| {
                        if ui.button("Layer").clicked() {
                            app.delete_active_layer();
                            ui.close_menu();
                        }
                        if ui.button("Hidden Layers").clicked() {
                            app.delete_hidden_or_empty_layers(true);
                            ui.close_menu();
                        }
                    });
                    if ui.button("Rename Layer…").clicked() {
                        if let Some(tab) = app.tabs.get(app.active_tab) {
                            let cur = tab
                                .doc
                                .active_layer_id
                                .and_then(|id| tab.doc.layer(id))
                                .map(|l| l.name.clone())
                                .unwrap_or_default();
                            app.dialog = Some(ActiveDialog::RenameLayer { name: cur });
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Layer Style", |ui| {
                        if ui
                            .button("Blending Options / Blend If / Knockout…")
                            .clicked()
                        {
                            app.open_layer_style_dialog(false);
                            ui.close_menu();
                        }
                        if ui.button("Drop Shadow…").clicked() {
                            app.open_layer_style_dialog(false);
                            ui.close_menu();
                        }
                        if ui.button("Inner Shadow…").clicked() {
                            app.open_layer_style_dialog(false);
                            ui.close_menu();
                        }
                        if ui.button("Outer Glow…").clicked() {
                            app.open_layer_style_dialog(false);
                            ui.close_menu();
                        }
                        if ui.button("Color Overlay…").clicked() {
                            app.open_layer_style_dialog(false);
                            ui.close_menu();
                        }
                        if ui.button("Stroke…").clicked() {
                            app.open_layer_style_dialog(true);
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("New Fill Layer", |ui| {
                        if ui.button("Solid Color…").clicked() {
                            let col = app.fg_color;
                            if let Some(tab) = app.active_tab_mut() {
                                let id = tab.doc.alloc_layer_id();
                                let layer = russet_core::Layer::with_id(
                                    id,
                                    "Color Fill",
                                    LayerContent::SolidFill(Pixel::new(
                                        col[0] as f32 / 255.0,
                                        col[1] as f32 / 255.0,
                                        col[2] as f32 / 255.0,
                                        1.0,
                                    )),
                                );
                                tab.doc.layers.push(layer);
                                tab.doc.active_layer_id = Some(id);
                                tab.commit_state("Solid Color Fill Layer");
                            }
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("New Adjustment Layer", |ui| {
                        if ui.button("Invert").clicked() {
                            if let Some(tab) = app.active_tab_mut() {
                                tab.doc.add_adjustment_layer(
                                    "Invert 1",
                                    AdjustmentSpec::Invert,
                                    None,
                                );
                                tab.commit_state("Invert Adjustment Layer");
                            }
                            ui.close_menu();
                        }
                        if ui.button("Black & White").clicked() {
                            let d = BlackWhiteWeights::default();
                            if let Some(tab) = app.active_tab_mut() {
                                tab.doc.add_adjustment_layer(
                                    "Black & White 1",
                                    AdjustmentSpec::BlackWhite {
                                        red: d.red,
                                        yellow: d.yellow,
                                        green: d.green,
                                        cyan: d.cyan,
                                        blue: d.blue,
                                        magenta: d.magenta,
                                    },
                                    None,
                                );
                                tab.commit_state("B&W Adjustment Layer");
                            }
                            ui.close_menu();
                        }
                        if ui.button("Vibrance").clicked() {
                            if let Some(tab) = app.active_tab_mut() {
                                tab.doc.add_adjustment_layer(
                                    "Vibrance 1",
                                    AdjustmentSpec::Vibrance {
                                        vibrance: 30.0,
                                        saturation: 0.0,
                                    },
                                    None,
                                );
                                tab.commit_state("Vibrance Adjustment Layer");
                            }
                            ui.close_menu();
                        }
                        if ui.button("Photo Filter (Warming 85)").clicked() {
                            if let Some(tab) = app.active_tab_mut() {
                                tab.doc.add_adjustment_layer(
                                    "Photo Filter 1",
                                    AdjustmentSpec::PhotoFilter {
                                        rgb: [236.0 / 255.0, 138.0 / 255.0, 0.0],
                                        density: 25.0,
                                        preserve_luminosity: true,
                                    },
                                    None,
                                );
                                tab.commit_state("Photo Filter Adjustment Layer");
                            }
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    ui.menu_button("Layer Mask", |ui| {
                        if ui.button("Reveal All").clicked() {
                            app.add_layer_mask(false, false);
                            ui.close_menu();
                        }
                        if ui.button("Hide All").clicked() {
                            app.add_layer_mask(true, false);
                            ui.close_menu();
                        }
                        if ui.button("Reveal Selection").clicked() {
                            app.add_layer_mask(false, true);
                            ui.close_menu();
                        }
                        if ui.button("Delete").clicked() {
                            if let Some(tab) = app.active_tab_mut() {
                                if let Some(aid) = tab.doc.active_layer_id {
                                    if let Some(l) = tab.doc.layer_mut(aid) {
                                        l.mask = None;
                                    }
                                    tab.commit_state("Delete Layer Mask");
                                }
                            }
                            ui.close_menu();
                        }
                    });
                    if ui.button("Create/Release Clipping Mask  (⌥⌘G)").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            if let Some(aid) = tab.doc.active_layer_id {
                                if let Some(l) = tab.doc.layer_mut(aid) {
                                    l.clipped = !l.clipped;
                                }
                                tab.commit_state("Toggle Clipping Mask");
                            }
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Arrange", |ui| {
                        if ui.button("Bring to Front  (⇧⌘])").clicked() {
                            app.arrange_active_layer(2);
                            ui.close_menu();
                        }
                        if ui.button("Bring Forward  (⌘])").clicked() {
                            app.arrange_active_layer(1);
                            ui.close_menu();
                        }
                        if ui.button("Send Backward  (⌘[)").clicked() {
                            app.arrange_active_layer(-1);
                            ui.close_menu();
                        }
                        if ui.button("Send to Back  (⇧⌘[)").clicked() {
                            app.arrange_active_layer(-2);
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui.button("Merge Visible  (⇧⌘E)").clicked() {
                        app.flatten_active_document();
                        ui.close_menu();
                    }
                    if ui.button("Flatten Image").clicked() {
                        app.flatten_active_document();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Remove Background (On-Device AI)").clicked() {
                        let t0 = Instant::now();
                        if let Some(tab) = app.active_tab_mut() {
                            if let Ok(flat) = composite_document(&tab.doc) {
                                let cut = remove_background(&flat, 28.0, 1.0);
                                tab.doc.add_raster_layer("Subject Cutout", cut, None);
                                tab.commit_state("Remove Background");
                                app.status_message = format!(
                                    "Remove Background: {:.1} ms",
                                    t0.elapsed().as_secs_f64() * 1000.0
                                );
                            }
                        }
                        ui.close_menu();
                    }
                });

                // 6. Type
                ui.menu_button("Type", |ui| {
                    if ui.button("Horizontal Type Tool  (T)").clicked() {
                        app.select_tool(ActiveTool::HorizontalType);
                        ui.close_menu();
                    }
                    if ui.button("Vertical Type Tool").clicked() {
                        app.select_tool(ActiveTool::VerticalType);
                        ui.close_menu();
                    }
                    if ui.button("Paste Lorem Ipsum").clicked() {
                        app.add_text_layer("Lorem ipsum dolor sit amet", 36.0);
                        ui.close_menu();
                    }
                });

                // 7. Select
                ui.menu_button("Select", |ui| {
                    if ui.button("All  (⌘A)").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            tab.doc.selection =
                                Some(Arc::new(SelectionMask::full(tab.doc.width, tab.doc.height)));
                        }
                        ui.close_menu();
                    }
                    if ui.button("Deselect  (⌘D)").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            if let Some(sel) = tab.doc.selection.take() {
                                tab.last_selection = Some((*sel).clone());
                            }
                        }
                        ui.close_menu();
                    }
                    if ui.button("Reselect  (⇧⌘D)").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            if let Some(prev) = tab.last_selection.clone() {
                                tab.doc.selection = Some(Arc::new(prev));
                            }
                        }
                        ui.close_menu();
                    }
                    if ui.button("Inverse  (⇧⌘I)").clicked() {
                        app.invert_selection();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Color Range…").clicked() {
                        app.dialog = Some(ActiveDialog::ColorRange {
                            mode: 0,
                            target_rgb: app.fg_color,
                            fuzziness: 48.0,
                            invert: false,
                        });
                        ui.close_menu();
                    }
                    if ui.button("Select and Mask…  (⌥⌘R)").clicked() {
                        app.dialog = Some(ActiveDialog::SelectAndMask {
                            smooth: 0.0,
                            feather: 0.0,
                            contrast: 0.0,
                            shift_edge: 0.0,
                            output_mode: 0,
                            orig_mask: None,
                        });
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Subject (On-Device AI)").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            if let Ok(flat) = composite_document(&tab.doc) {
                                let m = segment_subject(&flat, 28.0, 1.0);
                                let cov: Vec<u8> =
                                    m.bytes().chunks_exact(4).map(|p| p[0]).collect();
                                tab.doc.selection = Some(Arc::new(SelectionMask {
                                    width: m.width(),
                                    height: m.height(),
                                    coverage: cov,
                                }));
                                app.status_message = "Select Subject complete".into();
                            }
                        }
                        ui.close_menu();
                    }
                    if ui.button("Sky (On-Device AI)").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            if let Ok(flat) = composite_document(&tab.doc) {
                                let m = segment_sky(&flat);
                                let cov: Vec<u8> =
                                    m.bytes().chunks_exact(4).map(|p| p[0]).collect();
                                tab.doc.selection = Some(Arc::new(SelectionMask {
                                    width: m.width(),
                                    height: m.height(),
                                    coverage: cov,
                                }));
                                app.status_message = "Select Sky complete".into();
                            }
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.menu_button("Modify", |ui| {
                        for (label, kind) in [
                            ("Border…", SelectionModifyKind::Border),
                            ("Expand…", SelectionModifyKind::Expand),
                            ("Contract…", SelectionModifyKind::Contract),
                            ("Feather…  (⇧F6)", SelectionModifyKind::Feather),
                        ] {
                            if ui.button(label).clicked() {
                                app.dialog = Some(ActiveDialog::SelectionModify {
                                    kind,
                                    radius_px: 4.0,
                                });
                                ui.close_menu();
                            }
                        }
                    });
                    ui.separator();
                    if ui
                        .checkbox(&mut app.vis.quick_mask_mode, "Edit in Quick Mask Mode  (Q)")
                        .clicked()
                    {
                        ui.close_menu();
                    }
                });

                // 8. Filter
                ui.menu_button("Filter", |ui| {
                    let last_label = app
                        .last_filter
                        .as_ref()
                        .map(|(n, _)| format!("Last Filter: {n}  (⌃⌘F)"))
                        .unwrap_or_else(|| "Last Filter  (⌃⌘F)".into());
                    if ui
                        .add_enabled(app.last_filter.is_some(), egui::Button::new(last_label))
                        .clicked()
                    {
                        app.repeat_last_filter();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Camera Raw Filter…  (⇧⌘A)").clicked() {
                        app.open_camera_raw_dialog();
                        ui.close_menu();
                    }
                    if ui.button("Liquify / Warp…  (⇧⌘X)").clicked() {
                        app.dialog = Some(ActiveDialog::LiquifyWarp {
                            preset: 1,
                            strength: 35.0,
                            center_x: 0.5,
                            center_y: 0.5,
                            radius: 0.5,
                        });
                        ui.close_menu();
                    }
                    ui.menu_button("Blur Gallery", |ui| {
                        if ui.button("Tilt-Shift…").clicked() {
                            app.dialog = Some(ActiveDialog::BlurGallery {
                                is_iris: false,
                                blur_radius: 12.0,
                                center_x: 0.5,
                                center_y: 0.5,
                                focus_size: 0.30,
                                feather: 0.25,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Iris Blur…").clicked() {
                            app.dialog = Some(ActiveDialog::BlurGallery {
                                is_iris: true,
                                blur_radius: 12.0,
                                center_x: 0.5,
                                center_y: 0.5,
                                focus_size: 0.35,
                                feather: 0.25,
                            });
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    ui.menu_button("Blur", |ui| {
                        if ui.button("Blur").clicked() {
                            app.apply_active_layer_op("Blur", |_, s| *s = blur_3x3(s));
                            ui.close_menu();
                        }
                        if ui.button("Box Blur…").clicked() {
                            app.dialog = Some(ActiveDialog::BoxBlur { radius: 4 });
                            ui.close_menu();
                        }
                        if ui.button("Gaussian Blur…").clicked() {
                            app.dialog = Some(ActiveDialog::GaussianBlur { radius: 8.0 });
                            ui.close_menu();
                        }
                        if ui.button("Motion Blur…").clicked() {
                            app.dialog = Some(ActiveDialog::MotionBlur {
                                angle: 30.0,
                                distance: 25.0,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Radial Blur (Zoom)…").clicked() {
                            app.dialog = Some(ActiveDialog::RadialBlur { amount: 20.0 });
                            ui.close_menu();
                        }
                        if ui.button("Surface Blur…").clicked() {
                            app.dialog = Some(ActiveDialog::SurfaceBlur {
                                radius: 6,
                                threshold: 25,
                            });
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Distort", |ui| {
                        if ui.button("Pinch…").clicked() {
                            app.dialog = Some(ActiveDialog::Pinch { amount: 50.0 });
                            ui.close_menu();
                        }
                        if ui.button("Polar Coordinates…").clicked() {
                            app.dialog = Some(ActiveDialog::PolarCoordinates {
                                mode: PolarMode::RectangularToPolar,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Ripple…").clicked() {
                            app.dialog = Some(ActiveDialog::Ripple {
                                amount: 100.0,
                                size: RippleSize::Medium,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Spherize…").clicked() {
                            app.dialog = Some(ActiveDialog::Spherize {
                                amount: 75.0,
                                mode: SphereMode::Normal,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Twirl…").clicked() {
                            app.dialog = Some(ActiveDialog::Twirl { angle: 90.0 });
                            ui.close_menu();
                        }
                        if ui.button("ZigZag…").clicked() {
                            app.dialog = Some(ActiveDialog::ZigZag {
                                amount: 30.0,
                                ridges: 5.0,
                                style: ZigZagStyle::PondRipples,
                            });
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Noise", |ui| {
                        if ui.button("Dust & Scratches…").clicked() {
                            app.dialog = Some(ActiveDialog::DustAndScratches {
                                radius: 2,
                                threshold: 10,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Median…").clicked() {
                            app.dialog = Some(ActiveDialog::Median { radius: 2 });
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Pixelate", |ui| {
                        if ui.button("Mosaic…").clicked() {
                            app.dialog = Some(ActiveDialog::Mosaic { cell_size: 16 });
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Sharpen", |ui| {
                        if ui.button("Sharpen").clicked() {
                            app.apply_active_layer_op("Sharpen", |_, s| *s = sharpen_3x3(s));
                            ui.close_menu();
                        }
                        if ui.button("Sharpen More").clicked() {
                            app.apply_active_layer_op("Sharpen More", |_, s| {
                                *s = sharpen_more_3x3(s)
                            });
                            ui.close_menu();
                        }
                        if ui.button("Unsharp Mask…").clicked() {
                            app.dialog = Some(ActiveDialog::UnsharpMask {
                                amount: 150.0,
                                radius: 2.0,
                                threshold: 0,
                            });
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Stylize", |ui| {
                        if ui.button("Emboss…").clicked() {
                            app.dialog = Some(ActiveDialog::Emboss {
                                angle: 135.0,
                                height: 3,
                                amount: 100,
                            });
                            ui.close_menu();
                        }
                        if ui.button("Find Edges").clicked() {
                            app.apply_active_layer_op("Find Edges", |_, s| *s = find_edges(s));
                            ui.close_menu();
                        }
                        if ui.button("Solarize").clicked() {
                            app.apply_active_layer_op("Solarize", |_, s| *s = solarize(s));
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Other", |ui| {
                        if ui.button("High Pass…").clicked() {
                            app.dialog = Some(ActiveDialog::HighPass { radius: 8.0 });
                            ui.close_menu();
                        }
                    });
                });

                // 9. View
                ui.menu_button("View", |ui| {
                    if ui.button("Zoom In  (⌘+)").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            tab.zoom = (tab.zoom * 1.25).min(32.0);
                        }
                        ui.close_menu();
                    }
                    if ui.button("Zoom Out  (⌘-)").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            tab.zoom = (tab.zoom / 1.25).max(0.05);
                        }
                        ui.close_menu();
                    }
                    if ui.button("Fit on Screen  (⌘0)").clicked() {
                        app.fit_active_canvas();
                        ui.close_menu();
                    }
                    if ui.button("100%  (⌘1)").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            tab.zoom = 1.0;
                            tab.pan = egui::Vec2::ZERO;
                        }
                        ui.close_menu();
                    }
                    if ui.button("200%").clicked() {
                        if let Some(tab) = app.active_tab_mut() {
                            tab.zoom = 2.0;
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.checkbox(&mut app.vis.view_flip_horizontal, "Flip Horizontal");
                    ui.separator();
                    ui.menu_button("Show", |ui| {
                        ui.checkbox(&mut app.vis.show_selection_edges, "Selection Edges");
                        ui.checkbox(&mut app.vis.show_grid, "Grid  (⌘')");
                        ui.checkbox(&mut app.vis.show_guides, "Guides  (⌘;)");
                    });
                    ui.checkbox(&mut app.vis.show_rulers, "Rulers  (⌘R)");
                    ui.separator();
                    ui.menu_button("Guides", |ui| {
                        if ui.button("New Guide…").clicked() {
                            app.dialog = Some(ActiveDialog::NewGuide {
                                horizontal: true,
                                position: 200.0,
                            });
                            ui.close_menu();
                        }
                        ui.checkbox(&mut app.vis.lock_guides, "Lock Guides");
                        if ui.button("Clear Guides").clicked() {
                            if let Some(tab) = app.active_tab_mut() {
                                tab.doc.guides.clear();
                                tab.commit_state("Clear Guides");
                            }
                            ui.close_menu();
                        }
                    });
                });

                // 10. Plugins
                ui.menu_button("Plugins", |ui| {
                    if ui
                        .button("BYOK Cloud AI (OpenRouter / OpenUncensored)…")
                        .clicked()
                    {
                        app.open_ai_studio_dialog(CloudImageProvider::OpenRouter);
                        ui.close_menu();
                    }
                    if ui
                        .button("Local Automation API (/v1 & Adobe /v2)…")
                        .clicked()
                    {
                        app.dialog = Some(ActiveDialog::LocalApiServer);
                        ui.close_menu();
                    }
                });

                // 11. Window
                ui.menu_button("Window", |ui| {
                    ui.menu_button("Workspace", |ui| {
                        if ui.button("Reset Essentials").clicked() {
                            app.vis = Default::default();
                            ui.close_menu();
                        }
                    });
                    ui.separator();
                    if ui.button("Color").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.top_tab = TopDockTab::Color;
                        ui.close_menu();
                    }
                    if ui.button("Swatches").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.top_tab = TopDockTab::Swatches;
                        ui.close_menu();
                    }
                    if ui.button("Gradients").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.top_tab = TopDockTab::Gradients;
                        ui.close_menu();
                    }
                    if ui.button("Patterns").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.top_tab = TopDockTab::Patterns;
                        ui.close_menu();
                    }
                    if ui.button("Histogram").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.top_tab = TopDockTab::Histogram;
                        ui.close_menu();
                    }
                    if ui.button("Navigator").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.top_tab = TopDockTab::Navigator;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Properties").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.mid_tab = MidDockTab::Properties;
                        ui.close_menu();
                    }
                    if ui.button("Adjustments").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.mid_tab = MidDockTab::Adjustments;
                        ui.close_menu();
                    }
                    if ui.button("Libraries").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.mid_tab = MidDockTab::Libraries;
                        ui.close_menu();
                    }
                    if ui.button("Workflow Guide / Intelligent Helper").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.mid_tab = MidDockTab::Helper;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Layers  (F7)").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.bot_tab = BotDockTab::Layers;
                        ui.close_menu();
                    }
                    if ui.button("Channels").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.bot_tab = BotDockTab::Channels;
                        ui.close_menu();
                    }
                    if ui.button("Paths").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.bot_tab = BotDockTab::Paths;
                        ui.close_menu();
                    }
                    if ui.button("History").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.bot_tab = BotDockTab::History;
                        ui.close_menu();
                    }
                    if ui.button("Actions").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.bot_tab = BotDockTab::Actions;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Brush Settings  (F5)").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.secondary_drawer = Some(SecondaryDrawer::BrushSettings);
                        ui.close_menu();
                    }
                    if ui.button("Info  (F8)").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.secondary_drawer = Some(SecondaryDrawer::Info);
                        ui.close_menu();
                    }
                    if ui.button("Character").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.secondary_drawer = Some(SecondaryDrawer::Character);
                        ui.close_menu();
                    }
                    if ui.button("Layer Comps").clicked() {
                        app.vis.show_right_dock = true;
                        app.vis.secondary_drawer = Some(SecondaryDrawer::LayerComps);
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.checkbox(&mut app.vis.show_options_bar, "Options");
                    ui.checkbox(&mut app.vis.show_tools_rail, "Tools");
                    ui.checkbox(&mut app.vis.show_contextual_bar, "Contextual Task Bar");
                    ui.separator();
                    if ui.button("Local HTTP API & Web Studios…").clicked() {
                        app.dialog = Some(ActiveDialog::LocalApiServer);
                        ui.close_menu();
                    }
                });

                // 12. Help
                ui.menu_button("Help", |ui| {
                    if ui.button("About Russet…").clicked() {
                        app.dialog = Some(ActiveDialog::About);
                        ui.close_menu();
                    }
                    if ui.button("System Info & GPU Compatibility…").clicked() {
                        app.dialog = Some(ActiveDialog::SystemInfo);
                        ui.close_menu();
                    }
                    if ui.button("Russet Automation API & Web Studios…").clicked() {
                        app.dialog = Some(ActiveDialog::LocalApiServer);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Show Splash Screen").clicked() {
                        app.splash.shown_at = Instant::now();
                        app.splash.visible = true;
                        ui.close_menu();
                    }
                });
            });
        });
}
