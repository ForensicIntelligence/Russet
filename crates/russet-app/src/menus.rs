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

use crate::global_menu::GlobalMenuController;
use crate::gui::RussetApp;
use crate::state::{
    ActiveDialog, ActiveTool, BotDockTab, FillChoice, MidDockTab, SecondaryDrawer,
    SelectionModifyKind, StudioTheme, TopDockTab,
};

/// Formats menu labels with native OS modifier symbols (`⌘`/`⌥`/`⇧` on macOS,
/// `Ctrl+`/`Alt+`/`Shift+` on Windows and Linux).
#[cfg(target_os = "macos")]
#[inline]
fn os_label(s: &str) -> std::borrow::Cow<'_, str> {
    std::borrow::Cow::Borrowed(s)
}

#[cfg(not(target_os = "macos"))]
fn os_label(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('⌘') && !s.contains('⌥') && !s.contains('⇧') {
        return std::borrow::Cow::Borrowed(s);
    }
    std::borrow::Cow::Owned(
        s.replace("⌥⇧⌘", "Alt+Shift+Ctrl+")
            .replace("⇧⌘", "Shift+Ctrl+")
            .replace("⌥⌘", "Alt+Ctrl+")
            .replace('⌘', "Ctrl+")
            .replace('⌥', "Alt+")
            .replace('⇧', "Shift+"),
    )
}

#[inline]
fn mbtn(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.button(os_label(label).as_ref())
}

fn show_menu_bar_toggles(app: &mut RussetApp, ui: &mut egui::Ui) {
    let mut g = app.vis.show_global_menu;
    let can_toggle_g = !g || app.vis.show_in_app_menu;
    let g_resp = ui.add_enabled(can_toggle_g, egui::Checkbox::new(&mut g, "Global Menu Bar"));
    if !can_toggle_g {
        g_resp.on_disabled_hover_text("At least one menu bar must remain active");
    } else if g_resp.changed() {
        app.set_global_menu_visible(g);
    }

    let mut ia = app.vis.show_in_app_menu;
    let can_toggle_ia = !ia || app.vis.show_global_menu;
    let ia_resp = ui.add_enabled(
        can_toggle_ia,
        egui::Checkbox::new(&mut ia, "In-App Menu Bar"),
    );
    if !can_toggle_ia {
        ia_resp.on_disabled_hover_text("At least one menu bar must remain active");
    } else if ia_resp.changed() {
        app.set_in_app_menu_visible(ia);
    }
}

pub fn show_photoshop_menu_bar(app: &mut RussetApp, ctx: &egui::Context) {
    // On Linux (X11/Wayland without a native OS menu bar), render a top system-styled Global Menu Bar when enabled.
    if !GlobalMenuController::has_native_os_menu() && app.vis.show_global_menu {
        let gframe = egui::Frame::NONE
            .fill(StudioTheme::TAB)
            .inner_margin(egui::Margin::symmetric(6, 3))
            .stroke(egui::Stroke::new(1.0_f32, StudioTheme::LINE));
        egui::TopBottomPanel::top("russet_global_menu_bar")
            .frame(gframe)
            .show(ctx, |ui| {
                show_12_menu_contents(app, ctx, ui);
            });
    }

    if !app.vis.show_in_app_menu {
        return;
    }

    let frame = egui::Frame::NONE
        .fill(StudioTheme::CHROME)
        .inner_margin(egui::Margin::symmetric(6, 3));
    egui::TopBottomPanel::top("russet_menu_bar")
        .frame(frame)
        .show(ctx, |ui| {
            show_12_menu_contents(app, ctx, ui);
        });
}

fn show_12_menu_contents(app: &mut RussetApp, ctx: &egui::Context, ui: &mut egui::Ui) {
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
            if mbtn(ui, "Quit Russet  (⌘Q)").clicked() {
                app.request_quit(ctx);
                ui.close_menu();
            }
        });

        // 2. File
        ui.menu_button("File", |ui| {
            if mbtn(ui, "New…  (⌘N)").clicked() {
                app.open_new_document_dialog();
                ui.close_menu();
            }
            if ui.button("New from Clipboard").clicked() {
                app.new_from_clipboard();
                ui.close_menu();
            }
            if mbtn(ui, "Open…  (⌘O)").clicked() {
                app.open_file_dialog();
                ui.close_menu();
            }
            ui.separator();
            if mbtn(ui, "Close  (⌘W)").clicked() {
                app.close_active_tab();
                ui.close_menu();
            }
            if ui.button("Close Others").clicked() {
                app.close_other_tabs();
                ui.close_menu();
            }
            if ui.button("Close All").clicked() {
                app.close_all_tabs();
                ui.close_menu();
            }
            if mbtn(ui, "Save  (⌘S)").clicked() {
                app.save_file_dialog(false);
                ui.close_menu();
            }
            if mbtn(ui, "Save As…  (⇧⌘S)").clicked() {
                app.save_file_dialog(true);
                ui.close_menu();
            }
            if mbtn(ui, "Save a Copy…  (⌥⌘S)").clicked() {
                app.save_file_dialog(true);
                ui.close_menu();
            }
            ui.separator();
            ui.menu_button("Export", |ui| {
                if ui.button("Quick Export as PNG").clicked() {
                    app.quick_export_png();
                    ui.close_menu();
                }
                if mbtn(ui, "Export As…  (⌥⇧⌘W)").clicked() {
                    app.open_export_as_dialog();
                    ui.close_menu();
                }
                if ui.button("Export Layers to PSD…").clicked() {
                    app.save_file_dialog(true);
                    ui.close_menu();
                }
                if ui.button("Export Timeline as Animated GIF…").clicked() {
                    app.export_timeline_gif();
                    ui.close_menu();
                }
            });
            ui.separator();
            if ui.button("Place Embedded…").clicked() {
                app.place_embedded_dialog();
                ui.close_menu();
            }
            if ui.button("Place Linked…").clicked() {
                app.place_linked_smart_object();
                ui.close_menu();
            }
            ui.separator();
            ui.menu_button("Automate", |ui| {
                if ui.button("Photomerge (Panorama from Layers)").clicked() {
                    app.run_photomerge_from_layers();
                    ui.close_menu();
                }
                if ui.button("Merge to HDR Pro (Exposure Fusion)").clicked() {
                    app.run_merge_to_hdr_pro();
                    ui.close_menu();
                }
                if ui
                    .button("Focus Stack Layers (Sharpness Pyramid)")
                    .clicked()
                {
                    app.run_focus_stack();
                    ui.close_menu();
                }
                if ui.button("Contact Sheet II…").clicked() {
                    app.run_contact_sheet_ii();
                    ui.close_menu();
                }
            });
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
            if mbtn(ui, "Undo  (⌘Z)").clicked() {
                app.undo();
                ui.close_menu();
            }
            if mbtn(ui, "Redo  (⇧⌘Z)").clicked() {
                app.redo();
                ui.close_menu();
            }
            ui.separator();
            if mbtn(ui, "Cut  (⌘X)").clicked() {
                app.copy_to_clipboard();
                app.clear_selection_or_layer();
                ui.close_menu();
            }
            if mbtn(ui, "Copy  (⌘C)").clicked() {
                app.copy_to_clipboard();
                ui.close_menu();
            }
            if mbtn(ui, "Copy Merged  (⇧⌘C)").clicked() {
                app.copy_to_clipboard();
                ui.close_menu();
            }
            if mbtn(ui, "Paste  (⌘V)").clicked() {
                app.paste_from_clipboard();
                ui.close_menu();
            }
            if ui.button("Clear").clicked() {
                app.clear_selection_or_layer();
                ui.close_menu();
            }
            ui.separator();
            if mbtn(ui, "Fill…  (⇧F5)").clicked() {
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
            if mbtn(ui, "Free Transform  (⌘T)").clicked() {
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
                ui.separator();
                ui.menu_button("Warp (16 Presets)", |ui| {
                    let presets: &[(&str, russet_imaging::WarpStyle)] = &[
                        ("Arc", russet_imaging::WarpStyle::Arc),
                        ("Arc Lower", russet_imaging::WarpStyle::ArcLower),
                        ("Arc Upper", russet_imaging::WarpStyle::ArcUpper),
                        ("Arch", russet_imaging::WarpStyle::Arch),
                        ("Bulge", russet_imaging::WarpStyle::Bulge),
                        ("Shell Lower", russet_imaging::WarpStyle::ShellLower),
                        ("Shell Upper", russet_imaging::WarpStyle::ShellUpper),
                        ("Flag", russet_imaging::WarpStyle::Flag),
                        ("Wave", russet_imaging::WarpStyle::Wave),
                        ("Fish", russet_imaging::WarpStyle::Fish),
                        ("Rise", russet_imaging::WarpStyle::Rise),
                        ("Fisheye", russet_imaging::WarpStyle::Fisheye),
                        ("Inflate", russet_imaging::WarpStyle::Inflate),
                        ("Squeeze", russet_imaging::WarpStyle::Squeeze),
                        ("Twist", russet_imaging::WarpStyle::Twist),
                        ("Cylinder", russet_imaging::WarpStyle::Cylinder),
                    ];
                    for &(label, style) in presets {
                        if ui.button(label).clicked() {
                            let name = format!("Warp: {label}");
                            app.apply_active_layer_op(&name, |_, s| {
                                *s = russet_imaging::warp_surface(
                                    s,
                                    russet_imaging::WarpParams {
                                        style,
                                        bend: 35.0,
                                        ..Default::default()
                                    },
                                );
                            });
                            ui.close_menu();
                        }
                    }
                });
                if ui.button("Perspective Tilt").clicked() {
                    app.apply_active_layer_op("Perspective Transform", |_, s| {
                        let w = s.width() as f64;
                        let h = s.height() as f64;
                        let dst = [(w * 0.08, 0.0), (w * 0.92, 0.0), (w, h), (0.0, h)];
                        *s = russet_imaging::perspective_transform(s, dst);
                    });
                    ui.close_menu();
                }
                if ui.button("Puppet Warp (Flex)").clicked() {
                    app.apply_active_layer_op("Puppet Warp", |_, s| {
                        let w = s.width() as f64;
                        let h = s.height() as f64;
                        let pins = [
                            russet_imaging::PuppetPin {
                                src_x: w * 0.2,
                                src_y: h * 0.5,
                                dst_x: w * 0.2,
                                dst_y: h * 0.5,
                                rotation_deg: 0.0,
                            },
                            russet_imaging::PuppetPin {
                                src_x: w * 0.5,
                                src_y: h * 0.5,
                                dst_x: w * 0.5,
                                dst_y: h * 0.44,
                                rotation_deg: 0.0,
                            },
                            russet_imaging::PuppetPin {
                                src_x: w * 0.8,
                                src_y: h * 0.5,
                                dst_x: w * 0.8,
                                dst_y: h * 0.5,
                                rotation_deg: 0.0,
                            },
                        ];
                        *s = russet_imaging::puppet_warp(s, &pins);
                    });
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
            if ui
                .button("Import Adobe Preset (.abr / .grd / .pat / .aco / .ase)…")
                .clicked()
            {
                app.import_adobe_preset_dialog();
                ui.close_menu();
            }
        });

        // 4. Image
        ui.menu_button("Image", |ui| {
            ui.menu_button("Mode", |ui| {
                if ui.button("Bitmap (1-bit Dither)").clicked() {
                    app.set_document_mode(ColorMode::Bitmap);
                    ui.close_menu();
                }
                if ui.button("Grayscale").clicked() {
                    app.set_document_mode(ColorMode::Grayscale);
                    ui.close_menu();
                }
                if ui.button("Duotone").clicked() {
                    app.set_document_mode(ColorMode::Duotone);
                    ui.close_menu();
                }
                if ui.button("Indexed Color…").clicked() {
                    app.set_document_mode(ColorMode::Indexed);
                    ui.close_menu();
                }
                if ui.button("RGB Color").clicked() {
                    app.set_document_mode(ColorMode::Rgb);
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
                if ui.button("Multichannel").clicked() {
                    app.set_document_mode(ColorMode::Multichannel);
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
                if mbtn(ui, "Levels…  (⌘L)").clicked() {
                    app.dialog = Some(ActiveDialog::Levels {
                        input_black: 0,
                        input_white: 255,
                        gamma: 1.0,
                        output_black: 0,
                        output_white: 255,
                    });
                    ui.close_menu();
                }
                if mbtn(ui, "Curves…  (⌘M)").clicked() {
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
                if mbtn(ui, "Hue/Saturation…  (⌘U)").clicked() {
                    app.dialog = Some(ActiveDialog::HueSaturation {
                        hue: 0,
                        saturation: 0,
                        lightness: 0,
                        colorize: false,
                    });
                    ui.close_menu();
                }
                if mbtn(ui, "Color Balance…  (⌘B)").clicked() {
                    app.dialog = Some(ActiveDialog::ColorBalance {
                        cyan_red: 0,
                        magenta_green: 0,
                        yellow_blue: 0,
                        preserve_luminosity: true,
                    });
                    ui.close_menu();
                }
                if mbtn(ui, "Black & White…  (⌥⇧⌘B)").clicked() {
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
                if mbtn(ui, "Invert  (⌘I)").clicked() {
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
                if ui.button("Color Lookup (.cube / .3dl)…").clicked() {
                    app.apply_lut_file_dialog();
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Shadows/Highlights…").clicked() {
                    app.apply_active_layer_op("Shadows/Highlights", |_, s| {
                        *s = russet_imaging::shadows_highlights(
                            s,
                            russet_imaging::ShadowsHighlightsParams::default(),
                        );
                    });
                    ui.close_menu();
                }
                if ui.button("HDR Toning…").clicked() {
                    app.apply_active_layer_op("HDR Toning", |_, s| {
                        *s = russet_imaging::hdr_toning(
                            s,
                            russet_imaging::HdrToningParams::default(),
                        );
                    });
                    ui.close_menu();
                }
                if ui.button("Replace Color…").clicked() {
                    let target = app.fg_color;
                    app.apply_active_layer_op("Replace Color", |_, s| {
                        *s = russet_imaging::replace_color(s, target, 40.0, 30.0, 15.0, 0.0);
                    });
                    ui.close_menu();
                }
                if ui.button("Match Color…").clicked() {
                    app.apply_active_layer_op("Match Color", |_, s| {
                        *s = russet_imaging::match_color(s, None, 100.0, 100.0, 0.0, true);
                    });
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Color & Vibrance (Modern)").clicked() {
                    app.apply_active_layer_op("Color & Vibrance", |_, s| {
                        *s = russet_imaging::modern_color_vibrance(s, 8.0, 0.0, 20.0, 0.0);
                    });
                    ui.close_menu();
                }
                if ui.button("Light (Modern)").clicked() {
                    app.apply_active_layer_op("Modern Light", |_, s| {
                        *s = russet_imaging::modern_light(s, 0.0, 12.0, 0.0, 15.0, 0.0, 0.0);
                    });
                    ui.close_menu();
                }
                if ui.button("Clarity & Dehaze (Modern)").clicked() {
                    app.apply_active_layer_op("Clarity & Dehaze", |_, s| {
                        *s = russet_imaging::modern_clarity_dehaze(s, 25.0, 15.0);
                    });
                    ui.close_menu();
                }
                if ui.button("Grain (Modern)").clicked() {
                    app.apply_active_layer_op("Modern Grain", |_, s| {
                        *s = russet_imaging::modern_grain(s, 25.0, 25.0, 50.0, 42);
                    });
                    ui.close_menu();
                }
                ui.separator();
                if mbtn(ui, "Desaturate  (⇧⌘U)").clicked() {
                    app.apply_active_layer_op("Desaturate", |_, s| *s = desaturate(s));
                    ui.close_menu();
                }
                if ui.button("Equalize").clicked() {
                    app.apply_active_layer_op("Equalize", |_, s| *s = equalize(s));
                    ui.close_menu();
                }
            });

            ui.separator();
            if mbtn(ui, "Auto Tone  (⇧⌘L)").clicked() {
                app.apply_active_layer_op("Auto Tone", |_, s| {
                    *s = russet_imaging::auto_tone_calibrated(s, 0.001);
                });
                ui.close_menu();
            }
            if mbtn(ui, "Auto Contrast  (⌥⇧⌘L)").clicked() {
                app.apply_auto_contrast();
                ui.close_menu();
            }
            if mbtn(ui, "Auto Color  (⇧⌘B)").clicked() {
                app.apply_active_layer_op("Auto Color", |_, s| {
                    *s = russet_imaging::auto_color_calibrated(s, 0.001);
                });
                ui.close_menu();
            }
            ui.separator();
            if mbtn(ui, "Image Size…  (⌥⌘I)").clicked() {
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
            if mbtn(ui, "Canvas Size…  (⌥⌘C)").clicked() {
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
                if mbtn(ui, "Layer…  (⇧⌘N)").clicked() {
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
                if mbtn(ui, "Layer Via Copy  (⌘J)").clicked() {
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
            ui.menu_button("Smart Objects", |ui| {
                if ui.button("Convert to Smart Object").clicked() {
                    app.convert_active_to_smart_object();
                    ui.close_menu();
                }
                if ui.button("Edit Contents…").clicked() {
                    app.edit_active_smart_object();
                    ui.close_menu();
                }
                if ui.button("Sync Smart Object to Parent").clicked() {
                    app.sync_smart_object_to_parent();
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("New Smart Object via Copy").clicked() {
                    app.new_smart_object_via_copy();
                    ui.close_menu();
                }
                if ui.button("Place Linked…").clicked() {
                    app.place_linked_smart_object();
                    ui.close_menu();
                }
                if ui.button("Relink to File…").clicked() {
                    app.relink_smart_object();
                    ui.close_menu();
                }
                if ui.button("Update Modified Content").clicked() {
                    app.update_modified_smart_objects();
                    ui.close_menu();
                }
                if ui.button("Export Contents…").clicked() {
                    app.export_smart_object_contents();
                    ui.close_menu();
                }
                ui.separator();
                ui.menu_button("Add Smart Filter", |ui| {
                    for (lbl, cmd, js) in [
                        ("Gaussian Blur (3px)", "gaussian_blur", r#"{"radius":3.0}"#),
                        (
                            "Unsharp Mask",
                            "unsharp_mask",
                            r#"{"amount":120.0,"radius":1.5,"threshold":0}"#,
                        ),
                        (
                            "Motion Blur",
                            "motion_blur",
                            r#"{"angle":0.0,"distance":12.0}"#,
                        ),
                        (
                            "Surface Blur",
                            "surface_blur",
                            r#"{"radius":5,"threshold":15}"#,
                        ),
                        (
                            "Oil Paint",
                            "oil_paint",
                            r#"{"stylization":4.0,"cleanliness":2.0}"#,
                        ),
                        ("High Pass", "high_pass", r#"{"radius":4.0}"#),
                    ] {
                        if ui.button(lbl).clicked() {
                            app.add_smart_filter_to_active(lbl, cmd, js);
                            ui.close_menu();
                        }
                    }
                });
            });
            ui.menu_button("Vector Mask", |ui| {
                if ui.button("Reveal Rounded Rectangle").clicked() {
                    app.add_vector_mask_to_active(false);
                    ui.close_menu();
                }
                if ui.button("Reveal Ellipse").clicked() {
                    app.add_vector_mask_to_active(true);
                    ui.close_menu();
                }
                if ui.button("Delete Vector Mask").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        if let Some(aid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(aid) {
                                l.vector_mask_data = None;
                            }
                            tab.commit_state("Delete Vector Mask");
                        }
                    }
                    ui.close_menu();
                }
            });
            ui.menu_button("Type", |ui| {
                if ui.button("Convert to Shape").clicked() {
                    app.convert_active_text_to_shape();
                    ui.close_menu();
                }
            });
            if mbtn(ui, "Group Layers  (⌘G)").clicked() {
                app.group_active_layer();
                ui.close_menu();
            }
            if mbtn(ui, "Ungroup Layers  (⇧⌘G)").clicked() {
                app.ungroup_active_layer();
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
                ui.separator();
                if ui.button("Bevel & Emboss (Live)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        if let Some(aid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(aid) {
                                let mut st = l.styles.clone().unwrap_or_default();
                                st.enabled = true;
                                st.bevel_emboss = Some(russet_imaging::BevelEmbossStyle {
                                    enabled: true,
                                    ..Default::default()
                                });
                                l.styles = Some(st);
                            }
                            tab.commit_state("Live Bevel & Emboss");
                        }
                    }
                    ui.close_menu();
                }
                if ui.button("Stroke…").clicked() {
                    app.open_layer_style_dialog(true);
                    ui.close_menu();
                }
                if ui.button("Inner Shadow…").clicked() {
                    app.open_layer_style_dialog(false);
                    ui.close_menu();
                }
                if ui.button("Inner Glow (Live)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        if let Some(aid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(aid) {
                                let mut st = l.styles.clone().unwrap_or_default();
                                st.enabled = true;
                                st.inner_glow = Some(russet_imaging::InnerGlowStyle {
                                    enabled: true,
                                    ..Default::default()
                                });
                                l.styles = Some(st);
                            }
                            tab.commit_state("Live Inner Glow");
                        }
                    }
                    ui.close_menu();
                }
                if ui.button("Satin (Live)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        if let Some(aid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(aid) {
                                let mut st = l.styles.clone().unwrap_or_default();
                                st.enabled = true;
                                st.satin = Some(russet_imaging::SatinStyle {
                                    enabled: true,
                                    ..Default::default()
                                });
                                l.styles = Some(st);
                            }
                            tab.commit_state("Live Satin");
                        }
                    }
                    ui.close_menu();
                }
                if ui.button("Color Overlay…").clicked() {
                    app.open_layer_style_dialog(false);
                    ui.close_menu();
                }
                if ui.button("Gradient Overlay (Live)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        if let Some(aid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(aid) {
                                let mut st = l.styles.clone().unwrap_or_default();
                                st.enabled = true;
                                st.gradient_overlay = Some(russet_imaging::GradientOverlayStyle {
                                    enabled: true,
                                    ..Default::default()
                                });
                                l.styles = Some(st);
                            }
                            tab.commit_state("Live Gradient Overlay");
                        }
                    }
                    ui.close_menu();
                }
                if ui.button("Pattern Overlay (Live)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        if let Some(aid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(aid) {
                                let mut st = l.styles.clone().unwrap_or_default();
                                st.enabled = true;
                                st.pattern_overlay = Some(russet_imaging::PatternOverlayStyle {
                                    enabled: true,
                                    ..Default::default()
                                });
                                l.styles = Some(st);
                            }
                            tab.commit_state("Live Pattern Overlay");
                        }
                    }
                    ui.close_menu();
                }
                if ui.button("Outer Glow…").clicked() {
                    app.open_layer_style_dialog(false);
                    ui.close_menu();
                }
                if ui.button("Drop Shadow…").clicked() {
                    app.open_layer_style_dialog(false);
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Clear Layer Style").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        if let Some(aid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(aid) {
                                l.styles = None;
                            }
                            tab.commit_state("Clear Layer Style");
                        }
                    }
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
                        tab.select_single_layer(id, false);
                        tab.commit_state("Solid Color Fill Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Gradient…").clicked() {
                    let (fg, bg) = (app.fg_color, app.bg_color);
                    if let Some(tab) = app.active_tab_mut() {
                        let id = tab.doc.alloc_layer_id();
                        let spec = russet_core::GradientFillSpec {
                            gradient: russet_core::GradientDefinition::two_color(
                                "Foreground to Background",
                                fg,
                                bg,
                            ),
                            ..Default::default()
                        };
                        let layer = russet_core::Layer::with_id(
                            id,
                            "Gradient Fill 1",
                            LayerContent::GradientFill(Box::new(spec)),
                        );
                        tab.doc.layers.push(layer);
                        tab.select_single_layer(id, false);
                        tab.commit_state("Gradient Fill Layer");
                    }
                    app.vis.show_right_dock = true;
                    app.vis.mid_tab = MidDockTab::Properties;
                    ui.close_menu();
                }
            });
            ui.menu_button("New Adjustment Layer", |ui| {
                if ui.button("Brightness/Contrast").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Brightness/Contrast 1",
                            AdjustmentSpec::BrightnessContrast {
                                brightness: 0.0,
                                contrast: 0.0,
                                legacy: false,
                            },
                            None,
                        );
                        tab.commit_state("Brightness/Contrast Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Exposure").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Exposure 1",
                            AdjustmentSpec::Exposure {
                                exposure: 0.0,
                                offset: 0.0,
                                gamma: 1.0,
                            },
                            None,
                        );
                        tab.commit_state("Exposure Adjustment Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Posterize").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Posterize 1",
                            AdjustmentSpec::Posterize { levels: 4 },
                            None,
                        );
                        tab.commit_state("Posterize Adjustment Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Threshold").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Threshold 1",
                            AdjustmentSpec::Threshold { level: 128 },
                            None,
                        );
                        tab.commit_state("Threshold Adjustment Layer");
                    }
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Invert").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc
                            .add_adjustment_layer("Invert 1", AdjustmentSpec::Invert, None);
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
                if ui.button("Levels").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Levels 1",
                            AdjustmentSpec::Levels {
                                in_black: 0.0,
                                in_white: 255.0,
                                gamma: 1.0,
                                out_black: 0.0,
                                out_white: 255.0,
                            },
                            None,
                        );
                        tab.commit_state("Levels Adjustment Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Curves").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Curves 1",
                            AdjustmentSpec::Curves {
                                points: vec![(0.0, 0.0), (128.0, 128.0), (255.0, 255.0)],
                            },
                            None,
                        );
                        tab.commit_state("Curves Adjustment Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Hue/Saturation").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Hue/Saturation 1",
                            AdjustmentSpec::HueSaturation {
                                hue: 0.0,
                                saturation: 0.0,
                                lightness: 0.0,
                                colorize: false,
                            },
                            None,
                        );
                        tab.commit_state("Hue/Sat Adjustment Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Color Balance").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Color Balance 1",
                            AdjustmentSpec::ColorBalance {
                                shadows: [0.0; 3],
                                midtones: [0.0; 3],
                                highlights: [0.0; 3],
                                preserve_luminosity: true,
                            },
                            None,
                        );
                        tab.commit_state("Color Balance Adjustment Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Channel Mixer").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Channel Mixer 1",
                            AdjustmentSpec::ChannelMixer {
                                red: [100.0, 0.0, 0.0, 0.0],
                                green: [0.0, 100.0, 0.0, 0.0],
                                blue: [0.0, 0.0, 100.0, 0.0],
                                monochrome: false,
                            },
                            None,
                        );
                        tab.commit_state("Channel Mixer Adjustment Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Gradient Map").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Gradient Map 1",
                            AdjustmentSpec::GradientMap {
                                stops: vec![(0.0, [0, 0, 0]), (1.0, [255, 255, 255])],
                                reverse: false,
                            },
                            None,
                        );
                        tab.commit_state("Gradient Map Adjustment Layer");
                    }
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Color & Vibrance (Modern)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Color & Vibrance 1",
                            AdjustmentSpec::ModernColorVibrance {
                                temperature: 0.0,
                                tint: 0.0,
                                vibrance: 20.0,
                                saturation: 0.0,
                            },
                            None,
                        );
                        tab.commit_state("Color & Vibrance Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Light (Modern)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Light 1",
                            AdjustmentSpec::ModernLight {
                                exposure: 0.0,
                                contrast: 10.0,
                                highlights: 0.0,
                                shadows: 0.0,
                                whites: 0.0,
                                blacks: 0.0,
                            },
                            None,
                        );
                        tab.commit_state("Light Adjustment Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Clarity & Dehaze (Modern)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Clarity & Dehaze 1",
                            AdjustmentSpec::ModernClarityDehaze {
                                clarity: 20.0,
                                dehaze: 0.0,
                            },
                            None,
                        );
                        tab.commit_state("Clarity & Dehaze Layer");
                    }
                    ui.close_menu();
                }
                if ui.button("Grain (Modern)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.doc.add_adjustment_layer(
                            "Grain 1",
                            AdjustmentSpec::ModernGrain {
                                amount: 25.0,
                                size: 25.0,
                                roughness: 50.0,
                                seed: 1,
                            },
                            None,
                        );
                        tab.commit_state("Grain Adjustment Layer");
                    }
                    ui.close_menu();
                }
            });
            ui.menu_button("Matting", |ui| {
                if ui.button("Defringe (1 px)").clicked() {
                    app.apply_active_layer_op("Defringe", |_, s| {
                        *s = russet_imaging::color_modes_matting::defringe(s, 1)
                    });
                    ui.close_menu();
                }
                if ui.button("Remove Black Matte").clicked() {
                    app.apply_active_layer_op("Remove Black Matte", |_, s| {
                        *s = russet_imaging::color_modes_matting::remove_black_matte(s)
                    });
                    ui.close_menu();
                }
                if ui.button("Remove White Matte").clicked() {
                    app.apply_active_layer_op("Remove White Matte", |_, s| {
                        *s = russet_imaging::color_modes_matting::remove_white_matte(s)
                    });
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
            if mbtn(ui, "Create/Release Clipping Mask  (⌥⌘G)").clicked() {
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
                if mbtn(ui, "Bring to Front  (⇧⌘])").clicked() {
                    app.arrange_active_layer(2);
                    ui.close_menu();
                }
                if mbtn(ui, "Bring Forward  (⌘])").clicked() {
                    app.arrange_active_layer(1);
                    ui.close_menu();
                }
                if mbtn(ui, "Send Backward  (⌘[)").clicked() {
                    app.arrange_active_layer(-1);
                    ui.close_menu();
                }
                if mbtn(ui, "Send to Back  (⇧⌘[)").clicked() {
                    app.arrange_active_layer(-2);
                    ui.close_menu();
                }
            });
            ui.separator();
            if mbtn(ui, "Merge Visible  (⇧⌘E)").clicked() {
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
            if mbtn(ui, "All  (⌘A)").clicked() {
                if let Some(tab) = app.active_tab_mut() {
                    tab.doc.selection =
                        Some(Arc::new(SelectionMask::full(tab.doc.width, tab.doc.height)));
                }
                ui.close_menu();
            }
            if mbtn(ui, "Deselect  (⌘D)").clicked() {
                if let Some(tab) = app.active_tab_mut() {
                    if let Some(sel) = tab.doc.selection.take() {
                        tab.last_selection = Some((*sel).clone());
                    }
                }
                ui.close_menu();
            }
            if mbtn(ui, "Reselect  (⇧⌘D)").clicked() {
                if let Some(tab) = app.active_tab_mut() {
                    if let Some(prev) = tab.last_selection.clone() {
                        tab.doc.selection = Some(Arc::new(prev));
                    }
                }
                ui.close_menu();
            }
            if mbtn(ui, "Inverse  (⇧⌘I)").clicked() {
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
            if mbtn(ui, "Select and Mask…  (⌥⌘R)").clicked() {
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
                        let cov: Vec<u8> = m.bytes().chunks_exact(4).map(|p| p[0]).collect();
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
                        let cov: Vec<u8> = m.bytes().chunks_exact(4).map(|p| p[0]).collect();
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
            if mbtn(ui, "Camera Raw Filter…  (⇧⌘A)").clicked() {
                app.open_camera_raw_dialog();
                ui.close_menu();
            }
            ui.menu_button("Filter Gallery (All 47)", |ui| {
                use russet_imaging::filter_gallery::{
                    apply_gallery_effect, GalleryEffect, GalleryFilterKind,
                };
                let groups: &[(&str, &[(&str, GalleryFilterKind)])] = &[
                    (
                        "Artistic (15)",
                        &[
                            ("Colored Pencil", GalleryFilterKind::ColoredPencil),
                            ("Cutout", GalleryFilterKind::Cutout),
                            ("Dry Brush", GalleryFilterKind::DryBrush),
                            ("Film Grain", GalleryFilterKind::FilmGrain),
                            ("Fresco", GalleryFilterKind::Fresco),
                            ("Neon Glow", GalleryFilterKind::NeonGlow),
                            ("Paint Daubs", GalleryFilterKind::PaintDaubs),
                            ("Palette Knife", GalleryFilterKind::PaletteKnife),
                            ("Plastic Wrap", GalleryFilterKind::PlasticWrap),
                            ("Poster Edges", GalleryFilterKind::PosterEdges),
                            ("Rough Pastels", GalleryFilterKind::RoughPastels),
                            ("Smudge Stick", GalleryFilterKind::SmudgeStick),
                            ("Sponge", GalleryFilterKind::Sponge),
                            ("Underpainting", GalleryFilterKind::Underpainting),
                            ("Watercolor", GalleryFilterKind::Watercolor),
                        ],
                    ),
                    (
                        "Brush Strokes (8)",
                        &[
                            ("Accented Edges", GalleryFilterKind::AccentedEdges),
                            ("Angled Strokes", GalleryFilterKind::AngledStrokes),
                            ("Crosshatch", GalleryFilterKind::Crosshatch),
                            ("Dark Strokes", GalleryFilterKind::DarkStrokes),
                            ("Ink Outlines", GalleryFilterKind::InkOutlines),
                            ("Spatter", GalleryFilterKind::Spatter),
                            ("Sprayed Strokes", GalleryFilterKind::SprayedStrokes),
                            ("Sumi-e", GalleryFilterKind::SumiE),
                        ],
                    ),
                    (
                        "Distort (3)",
                        &[
                            ("Diffuse Glow", GalleryFilterKind::DiffuseGlow),
                            ("Glass", GalleryFilterKind::Glass),
                            ("Ocean Ripple", GalleryFilterKind::OceanRipple),
                        ],
                    ),
                    (
                        "Sketch (14)",
                        &[
                            ("Bas Relief", GalleryFilterKind::BasRelief),
                            ("Chalk & Charcoal", GalleryFilterKind::ChalkCharcoal),
                            ("Charcoal", GalleryFilterKind::Charcoal),
                            ("Chrome", GalleryFilterKind::Chrome),
                            ("Conté Crayon", GalleryFilterKind::ConteCrayon),
                            ("Graphic Pen", GalleryFilterKind::GraphicPen),
                            ("Halftone Pattern", GalleryFilterKind::HalftonePattern),
                            ("Note Paper", GalleryFilterKind::NotePaper),
                            ("Photocopy", GalleryFilterKind::Photocopy),
                            ("Plaster", GalleryFilterKind::Plaster),
                            ("Reticulation", GalleryFilterKind::Reticulation),
                            ("Stamp", GalleryFilterKind::Stamp),
                            ("Torn Edges", GalleryFilterKind::TornEdges),
                            ("Water Paper", GalleryFilterKind::WaterPaper),
                        ],
                    ),
                    (
                        "Stylize (1)",
                        &[("Glowing Edges", GalleryFilterKind::GlowingEdges)],
                    ),
                    (
                        "Texture (6)",
                        &[
                            ("Craquelure", GalleryFilterKind::Craquelure),
                            ("Grain", GalleryFilterKind::Grain),
                            ("Mosaic Tiles", GalleryFilterKind::MosaicTiles),
                            ("Patchwork", GalleryFilterKind::Patchwork),
                            ("Stained Glass", GalleryFilterKind::StainedGlass),
                            ("Texturizer", GalleryFilterKind::Texturizer),
                        ],
                    ),
                ];
                for &(gname, items) in groups {
                    ui.menu_button(gname, |ui| {
                        for &(label, kind) in items {
                            if ui.button(label).clicked() {
                                let fg = app.fg_color;
                                let bg = app.bg_color;
                                app.apply_active_layer_op(label, move |_, s| {
                                    let mut eff = GalleryEffect::new(kind);
                                    eff.foreground = fg;
                                    eff.background = bg;
                                    *s = apply_gallery_effect(s, &eff);
                                });
                                ui.close_menu();
                            }
                        }
                    });
                }
            });
            if ui.button("Lens Correction (Auto)").clicked() {
                app.apply_active_layer_op("Lens Correction", |_, s| {
                    *s = russet_imaging::filters_distort_ext::lens_correction(
                        s,
                        russet_imaging::filters_distort_ext::LensCorrectionParams {
                            distortion: -10.0,
                            ..Default::default()
                        },
                    )
                });
                ui.close_menu();
            }
            if ui.button("Adaptive Wide Angle").clicked() {
                app.apply_active_layer_op("Adaptive Wide Angle", |_, s| {
                    *s = russet_imaging::filters_distort_ext::adaptive_wide_angle(
                        s,
                        russet_imaging::filters_distort_ext::WideAngleCorrection::Fisheye,
                        16.0,
                        1.0,
                        100.0,
                    )
                });
                ui.close_menu();
            }
            if mbtn(ui, "Liquify / Warp…  (⇧⌘X)").clicked() {
                app.dialog = Some(ActiveDialog::LiquifyWarp {
                    preset: 1,
                    strength: 35.0,
                    center_x: 0.5,
                    center_y: 0.5,
                    radius: 0.5,
                });
                ui.close_menu();
            }
            ui.menu_button("Neural Filters (Local AI)", |ui| {
                use russet_imaging::color_modes_matting::{apply_neural_filter, NeuralFilterKind};
                for (label, kind) in [
                    ("Skin Smoothing", NeuralFilterKind::SkinSmoothing),
                    ("Colorize", NeuralFilterKind::Colorize),
                    ("Super Zoom (2×)", NeuralFilterKind::SuperZoom),
                    ("Style Transfer", NeuralFilterKind::StyleTransfer),
                    ("Depth Blur", NeuralFilterKind::DepthBlur),
                    (
                        "JPEG Artifacts Removal",
                        NeuralFilterKind::JpegArtifactsRemoval,
                    ),
                ] {
                    if ui.button(label).clicked() {
                        app.apply_active_layer_op(label, move |_, s| {
                            *s = apply_neural_filter(s, kind, 0.7);
                        });
                        ui.close_menu();
                    }
                }
            });
            ui.menu_button("Blur Gallery", |ui| {
                if ui.button("Field Blur").clicked() {
                    app.apply_active_layer_op("Field Blur", |_, s| {
                        *s = russet_imaging::blur_gallery::blur_gallery(
                            s,
                            &russet_imaging::blur_gallery::BlurGalleryParams::field(12.0),
                        )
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
                if ui.button("Path Blur").clicked() {
                    app.apply_active_layer_op("Path Blur", |_, s| {
                        *s = russet_imaging::blur_gallery::blur_gallery(
                            s,
                            &russet_imaging::blur_gallery::BlurGalleryParams::path(25.0),
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Spin Blur").clicked() {
                    app.apply_active_layer_op("Spin Blur", |_, s| {
                        *s = russet_imaging::blur_gallery::blur_gallery(
                            s,
                            &russet_imaging::blur_gallery::BlurGalleryParams::spin(18.0),
                        )
                    });
                    ui.close_menu();
                }
            });
            ui.separator();
            ui.menu_button("Blur", |ui| {
                if ui.button("Average").clicked() {
                    app.apply_active_layer_op("Average", |_, s| {
                        let bytes = s.bytes();
                        let (mut sr, mut sg, mut sb, mut n) = (0u64, 0u64, 0u64, 0u64);
                        for px in bytes.chunks_exact(4) {
                            sr += px[0] as u64;
                            sg += px[1] as u64;
                            sb += px[2] as u64;
                            n += 1;
                        }
                        if let Some(d) = std::num::NonZeroU64::new(n) {
                            let (r, g, b) = ((sr / d) as u8, (sg / d) as u8, (sb / d) as u8);
                            for px in s.bytes_mut().chunks_exact_mut(4) {
                                px[0] = r;
                                px[1] = g;
                                px[2] = b;
                            }
                        }
                    });
                    ui.close_menu();
                }
                if ui.button("Blur").clicked() {
                    app.apply_active_layer_op("Blur", |_, s| *s = blur_3x3(s));
                    ui.close_menu();
                }
                if ui.button("Blur More").clicked() {
                    app.apply_active_layer_op("Blur More", |_, s| {
                        *s = russet_imaging::filters_detail::blur_more(s)
                    });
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
                if ui.button("Lens Blur").clicked() {
                    app.apply_active_layer_op("Lens Blur", |_, s| {
                        *s = russet_imaging::filters_detail::lens_blur(
                            s,
                            russet_imaging::filters_detail::LensBlurParams::default(),
                        )
                    });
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
                if ui.button("Radial Blur (Spin)").clicked() {
                    app.apply_active_layer_op("Radial Blur (Spin)", |_, s| {
                        *s = russet_imaging::filters_detail::radial_blur_spin(s, 15.0, 0.5, 0.5)
                    });
                    ui.close_menu();
                }
                if ui.button("Shape Blur (Hexagon)").clicked() {
                    app.apply_active_layer_op("Shape Blur", |_, s| {
                        *s = russet_imaging::filters_detail::shape_blur(
                            s,
                            8,
                            russet_imaging::filters_detail::BlurShape::Hexagon,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Smart Blur").clicked() {
                    app.apply_active_layer_op("Smart Blur", |_, s| {
                        *s = russet_imaging::filters_detail::smart_blur(
                            s,
                            3.0,
                            25.0,
                            russet_imaging::filters_detail::SmartBlurQuality::Low,
                            russet_imaging::filters_detail::SmartBlurMode::Normal,
                        )
                    });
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
                if ui.button("Displace").clicked() {
                    app.apply_active_layer_op("Displace", |_, s| {
                        let m = s.clone();
                        *s = russet_imaging::filters_distort_ext::displace(
                            s,
                            &m,
                            10.0,
                            10.0,
                            true,
                            russet_imaging::distort::DistortEdge::RepeatEdgePixels,
                        )
                    });
                    ui.close_menu();
                }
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
                if ui.button("Shear").clicked() {
                    app.apply_active_layer_op("Shear", |_, s| {
                        *s = russet_imaging::filters_distort_ext::shear(
                            s,
                            &[(0.0, 0.0), (0.5, 0.35), (1.0, 0.0)],
                            russet_imaging::distort::DistortEdge::RepeatEdgePixels,
                        )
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
                if ui.button("Wave").clicked() {
                    app.apply_active_layer_op("Wave", |_, s| {
                        *s = russet_imaging::filters_distort_ext::wave(
                            s,
                            russet_imaging::filters_distort_ext::WaveParams::default(),
                        )
                    });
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
                if ui.button("Add Noise").clicked() {
                    app.apply_active_layer_op("Add Noise", |_, s| {
                        *s = russet_imaging::modern_grain(s, 25.0, 15.0, 50.0, 42);
                    });
                    ui.close_menu();
                }
                if ui.button("Despeckle").clicked() {
                    app.apply_active_layer_op("Despeckle", |_, s| {
                        *s = russet_imaging::filters_detail::despeckle(s)
                    });
                    ui.close_menu();
                }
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
                if ui.button("Reduce Noise").clicked() {
                    app.apply_active_layer_op("Reduce Noise", |_, s| {
                        *s = russet_imaging::filters_detail::reduce_noise(
                            s,
                            russet_imaging::filters_detail::ReduceNoiseParams::default(),
                        )
                    });
                    ui.close_menu();
                }
            });
            ui.menu_button("Pixelate", |ui| {
                if ui.button("Color Halftone").clicked() {
                    app.apply_active_layer_op("Color Halftone", |_, s| {
                        *s = russet_imaging::filters_pixelate::color_halftone(
                            s,
                            8.0,
                            [108.0, 162.0, 90.0],
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Crystallize").clicked() {
                    app.apply_active_layer_op("Crystallize", |_, s| {
                        *s = russet_imaging::filters_pixelate::crystallize(s, 12.0, 1)
                    });
                    ui.close_menu();
                }
                if ui.button("Facet").clicked() {
                    app.apply_active_layer_op("Facet", |_, s| {
                        *s = russet_imaging::filters_pixelate::facet(s)
                    });
                    ui.close_menu();
                }
                if ui.button("Fragment").clicked() {
                    app.apply_active_layer_op("Fragment", |_, s| {
                        *s = russet_imaging::filters_pixelate::fragment(s)
                    });
                    ui.close_menu();
                }
                if ui.button("Mezzotint").clicked() {
                    app.apply_active_layer_op("Mezzotint", |_, s| {
                        *s = russet_imaging::filters_pixelate::mezzotint(
                            s,
                            russet_imaging::filters_pixelate::MezzotintPattern::FineDots,
                            1,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Mosaic…").clicked() {
                    app.dialog = Some(ActiveDialog::Mosaic { cell_size: 16 });
                    ui.close_menu();
                }
                if ui.button("Pointillize").clicked() {
                    let bg = app.bg_color;
                    app.apply_active_layer_op("Pointillize", move |_, s| {
                        *s = russet_imaging::filters_pixelate::pointillize(
                            s,
                            10.0,
                            [bg[0], bg[1], bg[2], 255],
                            1,
                        )
                    });
                    ui.close_menu();
                }
            });
            ui.menu_button("Render", |ui| {
                if ui.button("Clouds").clicked() {
                    let fg = app.fg_color;
                    let bg = app.bg_color;
                    app.apply_active_layer_op("Clouds", move |_, s| {
                        *s = russet_imaging::filters_render::clouds(s, fg, bg, 1, false)
                    });
                    ui.close_menu();
                }
                if ui.button("Difference Clouds").clicked() {
                    let fg = app.fg_color;
                    let bg = app.bg_color;
                    app.apply_active_layer_op("Difference Clouds", move |_, s| {
                        *s = russet_imaging::filters_render::clouds(s, fg, bg, 1, true)
                    });
                    ui.close_menu();
                }
                if ui.button("Fibers").clicked() {
                    let fg = app.fg_color;
                    let bg = app.bg_color;
                    app.apply_active_layer_op("Fibers", move |_, s| {
                        *s = russet_imaging::filters_render::fibers(s, 16.0, 4.0, fg, bg, 1)
                    });
                    ui.close_menu();
                }
                if ui.button("Lens Flare").clicked() {
                    app.apply_active_layer_op("Lens Flare", |_, s| {
                        *s = russet_imaging::filters_render::lens_flare(
                            s,
                            0.35,
                            0.3,
                            100.0,
                            russet_imaging::filters_render::LensFlareType::Zoom,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Lighting Effects").clicked() {
                    app.apply_active_layer_op("Lighting Effects", |_, s| {
                        *s = russet_imaging::filters_render::lighting_effects(
                            s,
                            &russet_imaging::filters_render::LightingParams::default(),
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Relight").clicked() {
                    app.apply_active_layer_op("Relight", |_, s| {
                        *s = russet_imaging::filters_render::relight(
                            s,
                            russet_imaging::filters_render::RelightParams::default(),
                        )
                    });
                    ui.close_menu();
                }
            });
            ui.menu_button("Sharpen", |ui| {
                if ui.button("Sharpen").clicked() {
                    app.apply_active_layer_op("Sharpen", |_, s| *s = sharpen_3x3(s));
                    ui.close_menu();
                }
                if ui.button("Sharpen Edges").clicked() {
                    app.apply_active_layer_op("Sharpen Edges", |_, s| {
                        *s = russet_imaging::filters_detail::sharpen_edges(s)
                    });
                    ui.close_menu();
                }
                if ui.button("Sharpen More").clicked() {
                    app.apply_active_layer_op("Sharpen More", |_, s| *s = sharpen_more_3x3(s));
                    ui.close_menu();
                }
                if ui.button("Smart Sharpen").clicked() {
                    app.apply_active_layer_op("Smart Sharpen", |_, s| {
                        *s = russet_imaging::filters_detail::smart_sharpen(
                            s,
                            russet_imaging::filters_detail::SmartSharpenParams::default(),
                        )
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
                if ui.button("Diffuse").clicked() {
                    app.apply_active_layer_op("Diffuse", |_, s| {
                        *s = russet_imaging::filters_stylize::diffuse(
                            s,
                            russet_imaging::filters_stylize::DiffuseMode::Normal,
                            1,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Emboss…").clicked() {
                    app.dialog = Some(ActiveDialog::Emboss {
                        angle: 135.0,
                        height: 3,
                        amount: 100,
                    });
                    ui.close_menu();
                }
                if ui.button("Extrude").clicked() {
                    app.apply_active_layer_op("Extrude", |_, s| {
                        *s = russet_imaging::filters_stylize::extrude(
                            s,
                            russet_imaging::filters_stylize::ExtrudeType::Blocks,
                            24,
                            30.0,
                            russet_imaging::filters_stylize::ExtrudeDepthMode::Random,
                            false,
                            false,
                            1,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Find Edges").clicked() {
                    app.apply_active_layer_op("Find Edges", |_, s| *s = find_edges(s));
                    ui.close_menu();
                }
                if ui.button("Oil Paint").clicked() {
                    app.apply_active_layer_op("Oil Paint", |_, s| {
                        *s = russet_imaging::filters_stylize::oil_paint(
                            s,
                            russet_imaging::filters_stylize::OilPaintParams::default(),
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Solarize").clicked() {
                    app.apply_active_layer_op("Solarize", |_, s| *s = solarize(s));
                    ui.close_menu();
                }
                if ui.button("Tiles").clicked() {
                    let fg = app.fg_color;
                    let bg = app.bg_color;
                    app.apply_active_layer_op("Tiles", move |_, s| {
                        *s = russet_imaging::filters_stylize::tiles(
                            s,
                            10,
                            10.0,
                            russet_imaging::filters_stylize::TilesFill::Background,
                            [fg[0], fg[1], fg[2], 255],
                            [bg[0], bg[1], bg[2], 255],
                            1,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Trace Contour").clicked() {
                    app.apply_active_layer_op("Trace Contour", |_, s| {
                        *s = russet_imaging::filters_stylize::trace_contour(
                            s,
                            128,
                            russet_imaging::filters_stylize::ContourEdge::Lower,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Wind").clicked() {
                    app.apply_active_layer_op("Wind", |_, s| {
                        *s = russet_imaging::filters_stylize::wind(
                            s,
                            russet_imaging::filters_stylize::WindMethod::Wind,
                            russet_imaging::filters_stylize::WindDirection::FromRight,
                            1,
                        )
                    });
                    ui.close_menu();
                }
            });
            ui.menu_button("Video", |ui| {
                if ui.button("De-Interlace").clicked() {
                    app.apply_active_layer_op("De-Interlace", |_, s| {
                        *s = russet_imaging::filters_other_video::de_interlace(
                            s,
                            russet_imaging::filters_other_video::DeInterlaceField::Odd,
                            russet_imaging::filters_other_video::DeInterlaceCreation::Interpolation,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("NTSC Colors").clicked() {
                    app.apply_active_layer_op("NTSC Colors", |_, s| {
                        *s = russet_imaging::filters_other_video::ntsc_colors(s)
                    });
                    ui.close_menu();
                }
            });
            ui.menu_button("Other", |ui| {
                if ui.button("Custom (Edge Enhance)").clicked() {
                    app.apply_active_layer_op("Custom Filter", |_, s| {
                        let mut k = [0i32; 25];
                        k[7] = -1;
                        k[11] = -1;
                        k[12] = 5;
                        k[13] = -1;
                        k[17] = -1;
                        *s = russet_imaging::filters_other_video::custom_filter(s, &k, 1, 0);
                    });
                    ui.close_menu();
                }
                if ui.button("High Pass…").clicked() {
                    app.dialog = Some(ActiveDialog::HighPass { radius: 8.0 });
                    ui.close_menu();
                }
                if ui.button("HSB/HSL").clicked() {
                    app.apply_active_layer_op("HSB/HSL", |_, s| {
                        *s = russet_imaging::filters_other_video::hsb_hsl(
                            s,
                            russet_imaging::filters_other_video::HsbHslModel::Rgb,
                            russet_imaging::filters_other_video::HsbHslModel::Hsl,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Maximum (2 px)").clicked() {
                    app.apply_active_layer_op("Maximum", |_, s| {
                        *s = russet_imaging::filters_other_video::maximum(
                            s,
                            2.0,
                            russet_imaging::filters_other_video::PreserveShape::Roundness,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Minimum (2 px)").clicked() {
                    app.apply_active_layer_op("Minimum", |_, s| {
                        *s = russet_imaging::filters_other_video::minimum(
                            s,
                            2.0,
                            russet_imaging::filters_other_video::PreserveShape::Roundness,
                        )
                    });
                    ui.close_menu();
                }
                if ui.button("Offset (Half Wrap)").clicked() {
                    app.apply_active_layer_op("Offset", |_, s| {
                        let hw = (s.width() / 2) as i32;
                        let hh = (s.height() / 2) as i32;
                        *s = russet_imaging::filters_other_video::offset(
                            s,
                            hw,
                            hh,
                            russet_imaging::filters_other_video::OffsetUndefined::WrapAround,
                        )
                    });
                    ui.close_menu();
                }
            });
        });

        // 9. View
        ui.menu_button("View", |ui| {
            if mbtn(ui, "Zoom In  (⌘+)").clicked() {
                if let Some(tab) = app.active_tab_mut() {
                    tab.zoom = (tab.zoom * 1.25).min(32.0);
                }
                ui.close_menu();
            }
            if mbtn(ui, "Zoom Out  (⌘-)").clicked() {
                if let Some(tab) = app.active_tab_mut() {
                    tab.zoom = (tab.zoom / 1.25).max(0.05);
                }
                ui.close_menu();
            }
            if mbtn(ui, "Fit on Screen  (⌘0)").clicked() {
                app.fit_active_canvas();
                ui.close_menu();
            }
            if mbtn(ui, "100%  (⌘1)").clicked() {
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
            ui.menu_button("Screen Mode", |ui| {
                use crate::state::ScreenMode;
                for (lbl, mode) in [
                    ("Standard Screen Mode", ScreenMode::Standard),
                    ("Full Screen Mode with Menu Bar", ScreenMode::FullWithMenus),
                    ("Full Screen Canvas Mode", ScreenMode::CanvasOnly),
                ] {
                    if ui.selectable_label(app.screen_mode == mode, lbl).clicked() {
                        app.screen_mode = mode;
                        app.status_message = mode.label().into();
                        ui.close_menu();
                    }
                }
            });
            ui.separator();
            ui.checkbox(&mut app.vis.view_flip_horizontal, "Flip Horizontal");
            if ui.button("Reset View Rotation (0°)").clicked() {
                app.reset_view_rotation();
                ui.close_menu();
            }
            ui.separator();
            ui.menu_button("Show", |ui| {
                ui.checkbox(&mut app.vis.show_selection_edges, "Selection Edges");
                ui.checkbox(&mut app.vis.show_grid, os_label("Grid  (⌘')").as_ref());
                ui.checkbox(&mut app.vis.show_guides, os_label("Guides  (⌘;)").as_ref());
            });
            ui.checkbox(&mut app.vis.show_rulers, os_label("Rulers  (⌘R)").as_ref());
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
            ui.separator();
            ui.menu_button("Menu Bars", |ui| {
                show_menu_bar_toggles(app, ui);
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
            ui.menu_button("Arrange", |ui| {
                let has_tab = !app.tabs.is_empty();
                if ui
                    .add_enabled(has_tab, egui::Button::new("Float in Window"))
                    .clicked()
                {
                    app.float_active_tab();
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_tab, egui::Button::new("Float All in Windows"))
                    .clicked()
                {
                    app.float_all_tabs();
                    ui.close_menu();
                }
                if ui
                    .add_enabled(has_tab, egui::Button::new("Consolidate All to Tabs"))
                    .clicked()
                {
                    app.consolidate_all_tabs();
                    ui.close_menu();
                }
            });
            ui.menu_button("Workspace", |ui| {
                if ui.button("Reset Essentials").clicked() {
                    let (gm, im) = (app.vis.show_global_menu, app.vis.show_in_app_menu);
                    app.vis = Default::default();
                    app.vis.show_global_menu = gm;
                    app.vis.show_in_app_menu = im;
                    app.vis.enforce_menu_invariant();
                    app.sync_menu_bars();
                    ui.close_menu();
                }
            });
            ui.menu_button("Menu Bars", |ui| {
                show_menu_bar_toggles(app, ui);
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
            ui.checkbox(&mut app.vis.show_timeline, "Timeline (Frame Animation)");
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
}
