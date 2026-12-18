//! Wave R1a & R2 Photoshop 2026 modal dialogs:
//! - Full 17-pane `Settings…` modal (General, Interface, Workspace, Tools, History, File Handling,
//!   Export, Performance & GPU, Scratch Disks, Cursors, Transparency & Gamut, Units & Rulers,
//!   Guides/Grid/Slices, Image Processing, Type, Plugins, Technology Previews)
//! - Fuzzy `Command Search` (`Edit > Search`, searching all 718+ menu commands)
//! - `Fade…`, `Find & Replace Text…`, `Trim…`, `Arbitrary Rotation…`, `Global Light…`,
//!   `Scale Effects…`, `New Guide Layout…`, `Save Selection…`, `Load Selection…`,
//!   `Warp Text…`, `Fit Image…`, `Calculations…`, and `Trap…`.

use std::sync::Arc;

use eframe::egui;
use russet_core::{BlendMode, Guide, LayerContent, Pixel, PixelDepth, SelectionMask, Surface};
use russet_gpu::{BackendPreference, ComputeBackend, ComputeEngine};
use russet_imaging::{
    composite_document, resize, warp_surface, ResamplingMethod, WarpParams, WarpStyle,
};

use crate::global_menu::execute_menu_command;
use crate::gui::RussetApp;
use crate::menu_catalog::{build_full_menu_tree, collect_all_item_ids};
use crate::state::{ActiveDialog, SettingsTab, TrimBasedOn};

/// Renders any of the 15 Wave R1a / R2 modal dialogs. Returns `true` if `dialog` was handled.
pub fn show_wave_r1a_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    dialog: &mut ActiveDialog,
    keep_open: &mut bool,
) -> bool {
    match dialog {
        ActiveDialog::Settings { tab } => {
            show_settings_dialog(app, ctx, tab, keep_open);
            true
        }
        ActiveDialog::CommandSearch { query } => {
            show_command_search_dialog(app, ctx, query, keep_open);
            true
        }
        ActiveDialog::Fade {
            opacity,
            blend_mode,
        } => {
            show_fade_dialog(app, ctx, opacity, blend_mode, keep_open);
            true
        }
        ActiveDialog::FindReplaceText {
            find,
            replace,
            case_sensitive,
            whole_word,
        } => {
            show_find_replace_text_dialog(
                app,
                ctx,
                find,
                replace,
                case_sensitive,
                whole_word,
                keep_open,
            );
            true
        }
        ActiveDialog::Trim {
            based_on,
            top,
            bottom,
            left,
            right,
        } => {
            show_trim_dialog(app, ctx, based_on, top, bottom, left, right, keep_open);
            true
        }
        ActiveDialog::ArbitraryRotation {
            angle_deg,
            clockwise,
        } => {
            show_arbitrary_rotation_dialog(app, ctx, angle_deg, clockwise, keep_open);
            true
        }
        ActiveDialog::GlobalLight { angle, altitude } => {
            show_global_light_dialog(app, ctx, angle, altitude, keep_open);
            true
        }
        ActiveDialog::ScaleEffects { scale_pct } => {
            show_scale_effects_dialog(app, ctx, scale_pct, keep_open);
            true
        }
        ActiveDialog::NewGuideLayout {
            columns,
            rows,
            gutter_px,
            margin_px,
            clear_existing,
        } => {
            show_new_guide_layout_dialog(
                app,
                ctx,
                columns,
                rows,
                gutter_px,
                margin_px,
                clear_existing,
                keep_open,
            );
            true
        }
        ActiveDialog::SaveSelection { name } => {
            show_save_selection_dialog(app, ctx, name, keep_open);
            true
        }
        ActiveDialog::LoadSelection {
            selected_idx,
            invert,
        } => {
            show_load_selection_dialog(app, ctx, selected_idx, invert, keep_open);
            true
        }
        ActiveDialog::WarpText {
            style_idx,
            bend,
            h_distort,
            v_distort,
            vertical,
        } => {
            show_warp_text_dialog(
                app, ctx, style_idx, bend, h_distort, v_distort, vertical, keep_open,
            );
            true
        }
        ActiveDialog::FitImage {
            max_width,
            max_height,
            dont_enlarge,
        } => {
            show_fit_image_dialog(app, ctx, max_width, max_height, dont_enlarge, keep_open);
            true
        }
        ActiveDialog::Calculations {
            src1_layer,
            src1_channel,
            src2_layer,
            src2_channel,
            blend_mode,
            opacity,
        } => {
            show_calculations_dialog(
                app,
                ctx,
                src1_layer,
                src1_channel,
                src2_layer,
                src2_channel,
                blend_mode,
                opacity,
                keep_open,
            );
            true
        }
        ActiveDialog::Trap { width_px } => {
            show_trap_dialog(app, ctx, width_px, keep_open);
            true
        }
        _ => false,
    }
}

fn show_settings_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    active_tab: &mut SettingsTab,
    keep_open: &mut bool,
) {
    egui::Window::new("Settings — Russet Preferences")
        .collapsible(false)
        .resizable(true)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_size([720.0, 500.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                // Left sidebar: all 17 Photoshop Settings tabs
                egui::ScrollArea::vertical()
                    .id_salt("settings_tabs_scroll")
                    .max_height(410.0)
                    .show(ui, |ui| {
                        ui.set_width(185.0);
                        for tab in SettingsTab::ALL {
                            if ui
                                .selectable_label(*active_tab == *tab, tab.label())
                                .clicked()
                            {
                                *active_tab = *tab;
                            }
                        }
                    });
                ui.separator();
                // Right pane
                egui::ScrollArea::vertical()
                    .id_salt("settings_body_scroll")
                    .max_height(410.0)
                    .show(ui, |ui| {
                        ui.set_min_width(480.0);
                        ui.heading(active_tab.label());
                        ui.separator();
                        match *active_tab {
                            SettingsTab::General => {
                                ui.horizontal(|ui| {
                                    ui.label("Image Interpolation:");
                                    egui::ComboBox::from_id_salt("pref_resample")
                                        .selected_text(format!("{:?}", app.prefs.default_resample))
                                        .show_ui(ui, |ui| {
                                            for m in [
                                                ResamplingMethod::Nearest,
                                                ResamplingMethod::Bilinear,
                                                ResamplingMethod::Bicubic,
                                                ResamplingMethod::BicubicSmoother,
                                                ResamplingMethod::BicubicSharper,

                                            ] {
                                                ui.selectable_value(
                                                    &mut app.prefs.default_resample,
                                                    m,
                                                    format!("{m:?}"),
                                                );
                                            }
                                        });
                                });
                                ui.checkbox(
                                    &mut app.prefs.engine_calibrated_precision,
                                    "Photoshop 27.2.0 Calibrated Precision Engine (100% Oracle Parity)",
                                );
                                ui.checkbox(
                                    &mut app.prefs.animated_zoom,
                                    "Animated Zoom & Smooth Panning",
                                );
                                ui.checkbox(
                                    &mut app.prefs.zoom_with_scroll_wheel,
                                    "Zoom with Scroll Wheel",
                                );
                                ui.separator();
                                ui.strong("Menu Bar Configuration (Cross-Platform):");
                                let mut g = app.vis.show_global_menu;
                                let can_g = !g || app.vis.show_in_app_menu;
                                if ui
                                    .add_enabled(can_g, egui::Checkbox::new(&mut g, "Global Menu Bar"))
                                    .changed()
                                {
                                    app.set_global_menu_visible(g);
                                }
                                let mut ia = app.vis.show_in_app_menu;
                                let can_ia = !ia || app.vis.show_global_menu;
                                if ui
                                    .add_enabled(
                                        can_ia,
                                        egui::Checkbox::new(&mut ia, "In-App Menu Bar"),
                                    )
                                    .changed()
                                {
                                    app.set_in_app_menu_visible(ia);
                                }
                            }
                            SettingsTab::Interface => {
                                ui.label("Color Theme: Photoshop Pro Dark Studio (Standard)");
                                ui.checkbox(
                                    &mut app.vis.show_contextual_bar,
                                    "Show Contextual Task Bar",
                                );
                                ui.checkbox(
                                    &mut app.vis.show_options_bar,
                                    "Show Tool Options Bar",
                                );
                                ui.checkbox(&mut app.vis.show_tools_rail, "Show Tools Rail");
                                ui.checkbox(
                                    &mut app.vis.double_tool_columns,
                                    "Double-Column Tools Panel",
                                );
                                ui.checkbox(&mut app.overlays.quiet_mode, "Quiet Mode (Minimal Chrome)");
                            }
                            SettingsTab::Workspace => {
                                ui.label(format!(
                                    "Active Workspace: {}",
                                    app.active_workspace_name
                                ));
                                ui.checkbox(
                                    &mut app.overlays.workspace_locked,
                                    "Lock Workspace Panels",
                                );
                                ui.checkbox(&mut app.vis.show_right_dock, "Show Right Studio Dock");
                                ui.checkbox(
                                    &mut app.vis.show_timeline,
                                    "Show Frame Animation Timeline",
                                );
                                if ui.button("Reset Essentials Workspace").clicked() {
                                    execute_menu_command(app, ctx, "window.reset");
                                }
                            }
                            SettingsTab::Tools => {
                                ui.checkbox(&mut app.prefs.scrubby_zoom, "Enable Scrubby Zoom");
                                ui.checkbox(&mut app.prefs.animated_zoom, "Enable Animated Zoom");
                                ui.checkbox(
                                    &mut app.prefs.zoom_with_scroll_wheel,
                                    "Zoom with Scroll Wheel",
                                );
                                ui.checkbox(
                                    &mut app.move_opts.auto_select,
                                    "Move Tool: Auto-Select Layer",
                                );
                                ui.checkbox(
                                    &mut app.move_opts.show_transform_controls,
                                    "Move Tool: Show Transform Controls",
                                );
                                ui.checkbox(
                                    &mut app.crop_opts.delete_cropped_pixels,
                                    "Crop Tool: Delete Cropped Pixels by Default",
                                );
                            }
                            SettingsTab::HistoryLog => {
                                ui.add(
                                    egui::Slider::new(&mut app.prefs.history_states, 20..=1000)
                                        .text("History States"),
                                );
                                ui.label("Non-destructive history checkpoints are stored in memory per document tab.");
                            }
                            SettingsTab::FileHandling => {
                                ui.add(
                                    egui::Slider::new(&mut app.prefs.auto_save_minutes, 1..=60)
                                        .text("Auto-Save Recovery Interval (minutes)"),
                                );
                                ui.label("Supported Native Formats: PSD, PSB, Photato, PNG, JPEG, TIFF, WebP, OpenEXR, JPEG XL (.jxl), Camera RAW (.dng/.cr3/.nef/.arw)");
                            }
                            SettingsTab::Export => {
                                ui.horizontal(|ui| {
                                    ui.label("Quick Export Format:");
                                    egui::ComboBox::from_id_salt("pref_exp_fmt")
                                        .selected_text(&app.prefs.default_export_format)
                                        .show_ui(ui, |ui| {
                                            for fmt in ["PNG", "JPEG", "WebP", "TIFF", "PSD"] {
                                                ui.selectable_value(
                                                    &mut app.prefs.default_export_format,
                                                    fmt.to_string(),
                                                    fmt,
                                                );
                                            }
                                        });
                                });
                                ui.add(
                                    egui::Slider::new(&mut app.prefs.default_export_quality, 1..=100)
                                        .text("Default JPEG/WebP Quality"),
                                );
                            }
                            SettingsTab::Performance => {
                                ui.checkbox(
                                    &mut app.prefs.use_gpu,
                                    "Use Hardware Graphics Processor (Metal / Vulkan / DX12)",
                                );
                                ui.label(format!(
                                    "Active Compute Backend: {} — {}",
                                    app.engine.kind().label(),
                                    app.engine.device_name()
                                ));
                                ui.horizontal(|ui| {
                                    if ui.button("Auto GPU").clicked() {
                                        app.engine = Arc::new(ComputeEngine::with_preference(BackendPreference::AutoHardware));
                                    }
                                    if ui.button("Metal / Vulkan / DX12").clicked() {
                                        app.engine = Arc::new(ComputeEngine::with_preference(BackendPreference::PreferMetal));
                                    }
                                    if ui.button("CPU Multi-Core").clicked() {
                                        app.engine = Arc::new(ComputeEngine::with_preference(BackendPreference::CpuOnly));
                                    }
                                });
                                ui.add(
                                    egui::Slider::new(&mut app.prefs.ram_limit_pct, 25..=95)
                                        .text("Memory Usage Limit (%)"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut app.prefs.cache_levels, 1..=8)
                                        .text("Image Cache Levels"),
                                );
                            }
                            SettingsTab::ScratchDisks => {
                                ui.label("Primary Scratch Disk: System Temp Volume (Automatic)");
                                ui.label("Russet streams tile caches directly in native Rust virtual memory.");
                            }
                            SettingsTab::Cursors => {
                                ui.checkbox(
                                    &mut app.prefs.brush_full_size_tip,
                                    "Full Size Brush Tip Preview",
                                );
                                ui.checkbox(
                                    &mut app.prefs.brush_crosshair,
                                    "Show Crosshair in Brush Tip",
                                );
                            }
                            SettingsTab::TransparencyGamut => {
                                ui.add(
                                    egui::Slider::new(&mut app.prefs.checkerboard_size, 4..=32)
                                        .text("Transparency Grid Size (px)"),
                                );
                                ui.horizontal(|ui| {
                                    ui.label("Gamut Warning Overlay Color:");
                                    ui.color_edit_button_srgb(&mut app.prefs.gamut_warning_color);
                                });
                            }
                            SettingsTab::UnitsRulers => {
                                ui.horizontal(|ui| {
                                    ui.label("Ruler Units:");
                                    egui::ComboBox::from_id_salt("pref_ruler_u")
                                        .selected_text(&app.prefs.ruler_units)
                                        .show_ui(ui, |ui| {
                                            for u in [
                                                "Pixels",
                                                "Inches",
                                                "Centimeters",
                                                "Millimeters",
                                                "Points",
                                                "Picas",
                                                "Percent",
                                            ] {
                                                ui.selectable_value(
                                                    &mut app.prefs.ruler_units,
                                                    u.to_string(),
                                                    u,
                                                );
                                            }
                                        });
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Type Units:");
                                    egui::ComboBox::from_id_salt("pref_type_u")
                                        .selected_text(&app.prefs.type_units)
                                        .show_ui(ui, |ui| {
                                            for u in ["Points", "Pixels", "Millimeters"] {
                                                ui.selectable_value(
                                                    &mut app.prefs.type_units,
                                                    u.to_string(),
                                                    u,
                                                );
                                            }
                                        });
                                });
                            }
                            SettingsTab::GuidesGridSlices => {
                                ui.add(
                                    egui::Slider::new(&mut app.prefs.grid_spacing_px, 8.0..=256.0)
                                        .text("Gridline Every (px)"),
                                );
                                ui.add(
                                    egui::Slider::new(&mut app.prefs.grid_subdivisions, 1..=16)
                                        .text("Subdivisions"),
                                );
                                ui.horizontal(|ui| {
                                    ui.label("Guide Color:");
                                    ui.color_edit_button_srgb(&mut app.prefs.guide_color);
                                    ui.label("Grid Color:");
                                    ui.color_edit_button_srgb(&mut app.prefs.grid_color);
                                });
                            }
                            SettingsTab::ImageProcessing => {
                                ui.label("Select Subject / Remove Background Processing: On-Device Pure Rust");
                                ui.label("Working Color Profile:");
                                egui::ComboBox::from_id_salt("pref_work_rgb")
                                    .selected_text(&app.prefs.working_rgb_profile)
                                    .show_ui(ui, |ui| {
                                        for p in [
                                            "sRGB IEC61966-2.1",
                                            "Adobe RGB (1998)",
                                            "Display P3",
                                            "ProPhoto RGB",
                                        ] {
                                            ui.selectable_value(
                                                &mut app.prefs.working_rgb_profile,
                                                p.to_string(),
                                                p,
                                            );
                                        }
                                    });
                            }
                            SettingsTab::Type => {
                                ui.horizontal(|ui| {
                                    ui.label("Font Preview Size:");
                                    egui::ComboBox::from_id_salt("pref_font_prev")
                                        .selected_text(&app.prefs.font_preview_size)
                                        .show_ui(ui, |ui| {
                                            for s in ["None", "Small", "Medium", "Large", "Extra Large"] {
                                                ui.selectable_value(
                                                    &mut app.prefs.font_preview_size,
                                                    s.to_string(),
                                                    s,
                                                );
                                            }
                                        });
                                });
                                ui.label(format!("Active Anti-Alias Mode: {:?}", app.type_anti_alias));
                            }
                            SettingsTab::Plugins => {
                                ui.label("Russet Local Automation API (v1 + Adobe Firefly v2 compatible)");
                                ui.label("Web Studio Connectors: OpenRouter, OpenUncensored, Custom OpenAI-compatible");
                                if ui.button("Open Local API Server Settings…").clicked() {
                                    app.dialog = Some(ActiveDialog::LocalApiServer);
                                    *keep_open = false;
                                }
                            }
                            SettingsTab::TechnologyPreviews => {
                                ui.checkbox(
                                    &mut app.prefs.preserve_details_2,
                                    "Enable Preserve Details 2.0 Upscaling",
                                );
                                ui.checkbox(
                                    &mut app.prefs.hdr_display_preview,
                                    "Precise 16-bit & 32-bit HDR Display Preview",
                                );
                            }
                        }
                    });
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    app.status_message = format!("Saved Settings ({})", active_tab.label());
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

fn show_command_search_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    query: &mut String,
    keep_open: &mut bool,
) {
    let mut run_id: Option<&'static str> = None;
    egui::Window::new("Search Commands (All 718+ Photoshop & Russet Commands)")
        .collapsible(false)
        .resizable(true)
        .movable(true)
        .pivot(egui::Align2::CENTER_TOP)
        .default_pos(egui::pos2(ctx.screen_rect().center().x, 72.0))
        .default_size([560.0, 420.0])
        .show(ctx, |ui| {
            let te = ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text("Type any menu command, filter, adjustment, tool, or setting…")
                    .desired_width(f32::INFINITY),
            );
            te.request_focus();
            ui.separator();

            let tree = build_full_menu_tree();
            let mut all_items = Vec::new();
            collect_all_item_ids(&tree, &mut all_items, "");
            let q = query.trim().to_lowercase();
            let matches: Vec<(&'static str, String)> = all_items
                .into_iter()
                .filter(|(id, path)| {
                    if q.is_empty() {
                        true
                    } else {
                        let pl = path.to_lowercase();
                        q.split_whitespace()
                            .all(|tok| pl.contains(tok) || id.contains(tok))
                    }
                })
                .take(80)
                .collect();

            if te.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Some((first_id, _)) = matches.first() {
                    run_id = Some(*first_id);
                }
            }

            ui.label(
                egui::RichText::new(format!("{} matching commands", matches.len()))
                    .small()
                    .color(egui::Color32::from_gray(170)),
            );
            egui::ScrollArea::vertical()
                .max_height(310.0)
                .show(ui, |ui| {
                    for (id, path) in &matches {
                        if ui
                            .selectable_label(false, path)
                            .on_hover_text(*id)
                            .clicked()
                        {
                            run_id = Some(*id);
                        }
                    }
                });
            ui.separator();
            if ui.button("Close").clicked() {
                *keep_open = false;
            }
        });

    if let Some(cmd) = run_id {
        *keep_open = false;
        execute_menu_command(app, ctx, cmd);
    }
}

fn show_fade_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    opacity: &mut f32,
    blend_mode: &mut BlendMode,
    keep_open: &mut bool,
) {
    egui::Window::new("Fade Last Operation")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(360.0)
        .show(ctx, |ui| {
            ui.add(egui::Slider::new(opacity, 0.0..=100.0).text("Opacity (%)"));
            ui.horizontal(|ui| {
                ui.label("Mode:");
                egui::ComboBox::from_id_salt("fade_blend_mode")
                    .selected_text(format!("{blend_mode:?}"))
                    .show_ui(ui, |ui| {
                        for m in [
                            BlendMode::Normal,
                            BlendMode::Multiply,
                            BlendMode::Screen,
                            BlendMode::Overlay,
                            BlendMode::SoftLight,
                            BlendMode::HardLight,
                            BlendMode::ColorDodge,
                            BlendMode::ColorBurn,
                            BlendMode::Darken,
                            BlendMode::Lighten,
                            BlendMode::Difference,
                            BlendMode::Exclusion,
                            BlendMode::Hue,
                            BlendMode::Saturation,
                            BlendMode::Color,
                            BlendMode::Luminosity,
                        ] {
                            ui.selectable_value(blend_mode, m, format!("{m:?}"));
                        }
                    });
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    let op = (*opacity / 100.0).clamp(0.0, 1.0);
                    let mode = *blend_mode;
                    if let Some(tab) = app.active_tab_mut() {
                        let entries = tab.history.entries();
                        let cur_idx = tab.history.cursor();
                        if cur_idx > 0 {
                            if let Some(prev_doc) = entries.get(cur_idx - 1).map(|e| &e.document) {
                                if let Some(lid) = tab.doc.active_layer_id {
                                    let prev_surf = prev_doc.layer(lid).and_then(|l| {
                                        if let LayerContent::Raster(s) = &l.content {
                                            Some((**s).clone())
                                        } else {
                                            None
                                        }
                                    });
                                    if let Some(base) = prev_surf {
                                        if let Some(layer) = tab.doc.layer_mut(lid) {
                                            if let LayerContent::Raster(cur) = &mut layer.content {
                                                let cur_s = (**cur).clone();
                                                let blended = blend_two_surfaces_fade(
                                                    &base, &cur_s, mode, op,
                                                );
                                                *cur = Arc::new(blended);
                                            }
                                        }
                                        tab.commit_state("Fade");
                                        app.status_message = format!(
                                            "Faded last operation to {:.0}% ({:?})",
                                            op * 100.0,
                                            mode
                                        );
                                    }
                                }
                            }
                        } else {
                            app.status_message = "Fade: no previous history state to blend".into();
                        }
                    }
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

fn blend_two_surfaces_fade(
    base: &Surface,
    top: &Surface,
    mode: BlendMode,
    opacity: f32,
) -> Surface {
    let mut out = base.clone();
    let w = base.width().min(top.width());
    let h = base.height().min(top.height());
    for y in 0..h {
        for x in 0..w {
            let b = base.get_pixel_f32(x, y);
            let t = top.get_pixel_f32(x, y);
            let b_arr = [b.r, b.g, b.b, b.a];
            let t_arr = [t.r, t.g, t.b, t.a];
            let mut blended = [0.0f32; 4];
            for c in 0..3 {
                let bv = b_arr[c];
                let tv = t_arr[c];
                let m = match mode {
                    BlendMode::Multiply => bv * tv,
                    BlendMode::Screen => 1.0 - (1.0 - bv) * (1.0 - tv),
                    BlendMode::Overlay => {
                        if bv < 0.5 {
                            2.0 * bv * tv
                        } else {
                            1.0 - 2.0 * (1.0 - bv) * (1.0 - tv)
                        }
                    }
                    BlendMode::Darken => bv.min(tv),
                    BlendMode::Lighten => bv.max(tv),
                    BlendMode::Difference => (bv - tv).abs(),
                    BlendMode::Exclusion => bv + tv - 2.0 * bv * tv,
                    _ => tv,
                };
                blended[c] = (bv * (1.0 - opacity) + m * opacity).clamp(0.0, 1.0);
            }
            blended[3] = (b.a * (1.0 - opacity) + t.a * opacity).clamp(0.0, 1.0);
            out.set_pixel_f32(
                x,
                y,
                Pixel::new(blended[0], blended[1], blended[2], blended[3]),
            );
        }
    }
    out
}

fn show_find_replace_text_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    find: &mut String,
    replace: &mut String,
    case_sensitive: &mut bool,
    whole_word: &mut bool,
    keep_open: &mut bool,
) {
    egui::Window::new("Find and Replace Text")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(380.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Find What:");
                ui.text_edit_singleline(find);
            });
            ui.horizontal(|ui| {
                ui.label("Change To:");
                ui.text_edit_singleline(replace);
            });
            ui.checkbox(case_sensitive, "Case Sensitive");
            ui.checkbox(whole_word, "Whole Word Only");
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Change All").clicked() && !find.is_empty() {
                    let mut count = 0usize;
                    let mut rerender_ids = Vec::new();
                    if let Some(tab) = app.active_tab_mut() {
                        for (lid, meta) in tab.text_layers.iter_mut() {
                            let new_txt = if *case_sensitive {
                                if meta.text.contains(find.as_str()) {
                                    count += meta.text.matches(find.as_str()).count();
                                    meta.text.replace(find.as_str(), replace.as_str())
                                } else {
                                    continue;
                                }
                            } else {
                                let low = meta.text.to_lowercase();
                                let fl = find.to_lowercase();
                                if !low.contains(&fl) {
                                    continue;
                                }
                                let mut res = String::new();
                                let mut idx = 0;
                                while let Some(pos) = low[idx..].find(&fl) {
                                    res.push_str(&meta.text[idx..idx + pos]);
                                    res.push_str(replace);
                                    idx += pos + fl.len();
                                    count += 1;
                                }
                                res.push_str(&meta.text[idx..]);
                                res
                            };
                            meta.text = new_txt;
                            rerender_ids.push(*lid);
                        }
                    }
                    if let Some(tab) = app.active_tab_mut() {
                        let (w, h) = (tab.doc.width, tab.doc.height);
                        for lid in rerender_ids {
                            if let Some(meta) = tab.text_layers.get(&lid).cloned() {
                                let surf = crate::typography::rasterize_truetype_text(
                                    w,
                                    h,
                                    meta.x,
                                    meta.y,
                                    &meta.text,
                                    &meta.font_family,
                                    meta.size_pt,
                                    meta.align,
                                    meta.color,
                                );
                                if let Some(layer) = tab.doc.layer_mut(lid) {
                                    layer.content = LayerContent::Raster(Arc::new(surf));
                                }
                            }
                        }
                        tab.commit_state("Find and Replace Text");
                    }
                    app.status_message = format!("Replaced {count} text occurrence(s)");
                    *keep_open = false;
                }
                if ui.button("Close").clicked() {
                    *keep_open = false;
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn show_trim_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    based_on: &mut TrimBasedOn,
    top: &mut bool,
    bottom: &mut bool,
    left: &mut bool,
    right: &mut bool,
    keep_open: &mut bool,
) {
    egui::Window::new("Trim")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(320.0)
        .show(ctx, |ui| {
            ui.strong("Based On:");
            ui.radio_value(
                based_on,
                TrimBasedOn::TransparentPixels,
                "Transparent Pixels",
            );
            ui.radio_value(
                based_on,
                TrimBasedOn::TopLeftPixelColor,
                "Top Left Pixel Color",
            );
            ui.radio_value(
                based_on,
                TrimBasedOn::BottomRightPixelColor,
                "Bottom Right Pixel Color",
            );
            ui.separator();
            ui.strong("Trim Away:");
            ui.checkbox(top, "Top");
            ui.checkbox(bottom, "Bottom");
            ui.checkbox(left, "Left");
            ui.checkbox(right, "Right");
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    execute_trim(app, *based_on, *top, *bottom, *left, *right);
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

fn execute_trim(
    app: &mut RussetApp,
    based_on: TrimBasedOn,
    trim_top: bool,
    trim_bottom: bool,
    trim_left: bool,
    trim_right: bool,
) {
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    let Ok(flat) = composite_document(&tab.doc) else {
        return;
    };
    let (w, h) = (flat.width(), flat.height());
    if w == 0 || h == 0 {
        return;
    }
    let ref_px = match based_on {
        TrimBasedOn::TransparentPixels => [0, 0, 0, 0],
        TrimBasedOn::TopLeftPixelColor => flat.get_pixel(0, 0),
        TrimBasedOn::BottomRightPixelColor => flat.get_pixel(w - 1, h - 1),
    };
    let is_trim = |x: u32, y: u32| -> bool {
        let px = flat.get_pixel(x, y);
        match based_on {
            TrimBasedOn::TransparentPixels => px[3] == 0,
            _ => {
                px[0].abs_diff(ref_px[0]) <= 2
                    && px[1].abs_diff(ref_px[1]) <= 2
                    && px[2].abs_diff(ref_px[2]) <= 2
                    && px[3].abs_diff(ref_px[3]) <= 2
            }
        }
    };

    let mut min_x = 0u32;
    let mut max_x = w - 1;
    let mut min_y = 0u32;
    let mut max_y = h - 1;

    if trim_top {
        while min_y < max_y && (0..w).all(|x| is_trim(x, min_y)) {
            min_y += 1;
        }
    }
    if trim_bottom {
        while max_y > min_y && (0..w).all(|x| is_trim(x, max_y)) {
            max_y -= 1;
        }
    }
    if trim_left {
        while min_x < max_x && (min_y..=max_y).all(|y| is_trim(min_x, y)) {
            min_x += 1;
        }
    }
    if trim_right {
        while max_x > min_x && (min_y..=max_y).all(|y| is_trim(max_x, y)) {
            max_x -= 1;
        }
    }

    let nw = (max_x - min_x + 1).max(1);
    let nh = (max_y - min_y + 1).max(1);
    tab.doc.width = nw;
    tab.doc.height = nh;
    for l in &mut tab.doc.layers {
        l.offset_x -= min_x as i32;
        l.offset_y -= min_y as i32;
    }
    tab.commit_state("Trim");
    app.status_message = format!("Trimmed document to {nw}×{nh} px");
}

fn show_arbitrary_rotation_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    angle_deg: &mut f64,
    clockwise: &mut bool,
    keep_open: &mut bool,
) {
    egui::Window::new("Rotate Canvas — Arbitrary")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(320.0)
        .show(ctx, |ui| {
            ui.add(egui::Slider::new(angle_deg, 0.0..=360.0).text("Angle (°)"));
            ui.horizontal(|ui| {
                ui.radio_value(clockwise, true, "° CW (Clockwise)");
                ui.radio_value(clockwise, false, "° CCW (Counter-Clockwise)");
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    let deg = if *clockwise { *angle_deg } else { -*angle_deg };
                    let rad = deg.to_radians();
                    let (cos_a, sin_a) = (rad.cos(), rad.sin());
                    if let Some(tab) = app.active_tab_mut() {
                        let (ow, oh) = (tab.doc.width as f64, tab.doc.height as f64);
                        let nw = (ow * cos_a.abs() + oh * sin_a.abs()).ceil().max(1.0) as u32;
                        let nh = (ow * sin_a.abs() + oh * cos_a.abs()).ceil().max(1.0) as u32;
                        let (ocx, ocy) = (ow * 0.5, oh * 0.5);
                        let (ncx, ncy) = (nw as f64 * 0.5, nh as f64 * 0.5);
                        for l in &mut tab.doc.layers {
                            if let LayerContent::Raster(s) = &mut l.content {
                                let src = (**s).clone();
                                let mut dst = Surface::new_with_depth(
                                    nw,
                                    nh,
                                    src.depth(),
                                    src.color_encoding(),
                                );
                                for y in 0..nh {
                                    for x in 0..nw {
                                        let dx = x as f64 - ncx;
                                        let dy = y as f64 - ncy;
                                        let sx = dx * cos_a + dy * sin_a + ocx - l.offset_x as f64;
                                        let sy = -dx * sin_a + dy * cos_a + ocy - l.offset_y as f64;
                                        if sx >= 0.0
                                            && sy >= 0.0
                                            && sx < (src.width() as f64 - 1.0)
                                            && sy < (src.height() as f64 - 1.0)
                                        {
                                            let ix = sx.floor() as u32;
                                            let iy = sy.floor() as u32;
                                            let fx = (sx - ix as f64) as f32;
                                            let fy = (sy - iy as f64) as f32;
                                            let p00 = src.get_pixel_f32(ix, iy);
                                            let p10 = src.get_pixel_f32(ix + 1, iy);
                                            let p01 = src.get_pixel_f32(ix, iy + 1);
                                            let p11 = src.get_pixel_f32(ix + 1, iy + 1);
                                            let lerp4 = |a: f32, b: f32, c: f32, d: f32| {
                                                let top = a * (1.0 - fx) + b * fx;
                                                let bot = c * (1.0 - fx) + d * fx;
                                                top * (1.0 - fy) + bot * fy
                                            };
                                            dst.set_pixel_f32(
                                                x,
                                                y,
                                                Pixel::new(
                                                    lerp4(p00.r, p10.r, p01.r, p11.r),
                                                    lerp4(p00.g, p10.g, p01.g, p11.g),
                                                    lerp4(p00.b, p10.b, p01.b, p11.b),
                                                    lerp4(p00.a, p10.a, p01.a, p11.a),
                                                ),
                                            );
                                        }
                                    }
                                }
                                *s = Arc::new(dst);
                                l.offset_x = 0;
                                l.offset_y = 0;
                            }
                        }
                        tab.doc.width = nw;
                        tab.doc.height = nh;
                        tab.commit_state("Arbitrary Rotation");
                        app.status_message = format!("Rotated canvas {deg:.1}° ({nw}×{nh} px)");
                    }
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

fn show_global_light_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    angle: &mut f32,
    altitude: &mut f32,
    keep_open: &mut bool,
) {
    egui::Window::new("Global Light")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(320.0)
        .show(ctx, |ui| {
            ui.add(egui::Slider::new(angle, -180.0..=180.0).text("Angle (°)"));
            ui.add(egui::Slider::new(altitude, 0.0..=90.0).text("Altitude (°)"));
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    app.global_light_angle = *angle;
                    app.global_light_altitude = *altitude;
                    if let Some(tab) = app.active_tab_mut() {
                        for l in &mut tab.doc.layers {
                            if let Some(st) = &mut l.styles {
                                if let Some(ds) = &mut st.drop_shadow {
                                    ds.angle_degrees = *angle as f64;
                                }
                                if let Some(is) = &mut st.inner_shadow {
                                    is.angle_degrees = *angle as f64;
                                }
                                if let Some(be) = &mut st.bevel_emboss {
                                    be.angle_degrees = *angle as f64;
                                    be.altitude_degrees = *altitude as f64;
                                }
                            }
                        }
                        tab.commit_state("Global Light");
                    }
                    app.status_message = format!(
                        "Global Light set to {:.0}° / altitude {:.0}°",
                        *angle, *altitude
                    );
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

fn show_scale_effects_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    scale_pct: &mut f32,
    keep_open: &mut bool,
) {
    egui::Window::new("Scale Effects")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(300.0)
        .show(ctx, |ui| {
            ui.add(egui::Slider::new(scale_pct, 10.0..=1000.0).text("Scale (%)"));
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    let f = (*scale_pct / 100.0) as f64;
                    if let Some(tab) = app.active_tab_mut() {
                        if let Some(lid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(lid) {
                                if let Some(st) = &mut l.styles {
                                    if let Some(ds) = &mut st.drop_shadow {
                                        ds.distance *= f;
                                        ds.size *= f;
                                    }
                                    if let Some(is) = &mut st.inner_shadow {
                                        is.distance *= f;
                                        is.size *= f;
                                    }
                                    if let Some(og) = &mut st.outer_glow {
                                        og.size *= f;
                                    }
                                    if let Some(ig) = &mut st.inner_glow {
                                        ig.size *= f;
                                    }
                                    if let Some(be) = &mut st.bevel_emboss {
                                        be.size *= f;
                                    }
                                    if let Some(sk) = &mut st.stroke {
                                        sk.size = ((sk.size as f64) * f).round().max(1.0) as u32;
                                    }
                                }
                            }
                            tab.commit_state("Scale Effects");
                            app.status_message =
                                format!("Scaled layer effects by {:.0}%", *scale_pct);
                        }
                    }
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn show_new_guide_layout_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    columns: &mut u32,
    rows: &mut u32,
    gutter_px: &mut f32,
    margin_px: &mut f32,
    clear_existing: &mut bool,
    keep_open: &mut bool,
) {
    egui::Window::new("New Guide Layout")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(340.0)
        .show(ctx, |ui| {
            ui.add(egui::Slider::new(columns, 0..=24).text("Columns"));
            ui.add(egui::Slider::new(rows, 0..=24).text("Rows"));
            ui.add(egui::Slider::new(gutter_px, 0.0..=100.0).text("Gutter (px)"));
            ui.add(egui::Slider::new(margin_px, 0.0..=200.0).text("Margin (px)"));
            ui.checkbox(clear_existing, "Clear Existing Guides");
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        if *clear_existing {
                            tab.doc.guides.clear();
                        }
                        let w = tab.doc.width as f64;
                        let h = tab.doc.height as f64;
                        let m = *margin_px as f64;
                        let g = *gutter_px as f64;
                        if m > 0.0 {
                            tab.doc.guides.push(Guide::Vertical(m as f32));
                            tab.doc.guides.push(Guide::Vertical((w - m).max(m) as f32));
                            tab.doc.guides.push(Guide::Horizontal(m as f32));
                            tab.doc
                                .guides
                                .push(Guide::Horizontal((h - m).max(m) as f32));
                        }
                        if *columns > 0 {
                            let avail =
                                (w - 2.0 * m - (*columns as f64 - 1.0).max(0.0) * g).max(1.0);
                            let col_w = avail / (*columns as f64);
                            for c in 0..*columns {
                                let x0 = m + c as f64 * (col_w + g);
                                let x1 = x0 + col_w;
                                tab.doc.guides.push(Guide::Vertical(x0 as f32));
                                tab.doc.guides.push(Guide::Vertical(x1 as f32));
                            }
                        }
                        if *rows > 0 {
                            let avail = (h - 2.0 * m - (*rows as f64 - 1.0).max(0.0) * g).max(1.0);
                            let row_h = avail / (*rows as f64);
                            for r in 0..*rows {
                                let y0 = m + r as f64 * (row_h + g);
                                let y1 = y0 + row_h;
                                tab.doc.guides.push(Guide::Horizontal(y0 as f32));
                                tab.doc.guides.push(Guide::Horizontal(y1 as f32));
                            }
                        }
                        tab.commit_state("New Guide Layout");
                        let count = tab.doc.guides.len();
                        app.vis.show_guides = true;
                        app.status_message =
                            format!("Created {columns}×{rows} guide layout ({count} guides)");
                    }
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

fn show_save_selection_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    name: &mut String,
    keep_open: &mut bool,
) {
    egui::Window::new("Save Selection")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(320.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Channel Name:");
                ui.text_edit_singleline(name);
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    if let Some(tab) = app.tabs.get(app.active_tab) {
                        if let Some(sel) = tab.doc.selection.as_deref() {
                            let n = if name.trim().is_empty() {
                                format!("Alpha {}", app.saved_selections.len() + 1)
                            } else {
                                name.trim().to_string()
                            };
                            app.saved_selections.push((n.clone(), sel.clone()));
                            app.status_message = format!("Saved selection '{n}'");
                        } else {
                            app.status_message = "No active selection to save".into();
                        }
                    }
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

fn show_load_selection_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    selected_idx: &mut usize,
    invert: &mut bool,
    keep_open: &mut bool,
) {
    egui::Window::new("Load Selection")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(340.0)
        .show(ctx, |ui| {
            if app.saved_selections.is_empty() {
                ui.label("No saved selections yet. Use Select > Save Selection… first.");
            } else {
                let idx = (*selected_idx).min(app.saved_selections.len() - 1);
                *selected_idx = idx;
                egui::ComboBox::from_id_salt("load_sel_combo")
                    .selected_text(&app.saved_selections[idx].0)
                    .show_ui(ui, |ui| {
                        for (i, (n, _)) in app.saved_selections.iter().enumerate() {
                            ui.selectable_value(selected_idx, i, n);
                        }
                    });
                ui.checkbox(invert, "Invert Selection");
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!app.saved_selections.is_empty(), egui::Button::new("OK"))
                    .clicked()
                {
                    if let Some((n, mut mask)) = app.saved_selections.get(*selected_idx).cloned() {
                        if *invert {
                            for v in &mut mask.coverage {
                                *v = 255 - *v;
                            }
                        }
                        if let Some(tab) = app.active_tab_mut() {
                            tab.doc.selection = Some(Arc::new(mask));
                            tab.commit_state("Load Selection");
                            app.status_message = format!("Loaded selection '{n}'");
                        }
                    }
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn show_warp_text_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    style_idx: &mut usize,
    bend: &mut f32,
    h_distort: &mut f32,
    v_distort: &mut f32,
    vertical: &mut bool,
    keep_open: &mut bool,
) {
    const STYLES: [(&str, WarpStyle); 15] = [
        ("Arc", WarpStyle::Arc),
        ("Arc Lower", WarpStyle::ArcLower),
        ("Arc Upper", WarpStyle::ArcUpper),
        ("Arch", WarpStyle::Arch),
        ("Bulge", WarpStyle::Bulge),
        ("Shell Lower", WarpStyle::ShellLower),
        ("Shell Upper", WarpStyle::ShellUpper),
        ("Flag", WarpStyle::Flag),
        ("Wave", WarpStyle::Wave),
        ("Fish", WarpStyle::Fish),
        ("Rise", WarpStyle::Rise),
        ("Fisheye", WarpStyle::Fisheye),
        ("Inflate", WarpStyle::Inflate),
        ("Squeeze", WarpStyle::Squeeze),
        ("Twist", WarpStyle::Twist),
    ];
    egui::Window::new("Warp Text")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(340.0)
        .show(ctx, |ui| {
            let idx = (*style_idx).min(STYLES.len() - 1);
            *style_idx = idx;
            ui.horizontal(|ui| {
                ui.label("Style:");
                egui::ComboBox::from_id_salt("warp_text_style")
                    .selected_text(STYLES[idx].0)
                    .show_ui(ui, |ui| {
                        for (i, (label, _)) in STYLES.iter().enumerate() {
                            ui.selectable_value(style_idx, i, *label);
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.radio_value(vertical, false, "Horizontal");
                ui.radio_value(vertical, true, "Vertical");
            });
            ui.add(egui::Slider::new(bend, -100.0..=100.0).text("Bend (%)"));
            ui.add(egui::Slider::new(h_distort, -100.0..=100.0).text("Horizontal Distortion (%)"));
            ui.add(egui::Slider::new(v_distort, -100.0..=100.0).text("Vertical Distortion (%)"));
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    let st = STYLES[(*style_idx).min(STYLES.len() - 1)].1;
                    let params = WarpParams {
                        style: st,
                        bend: *bend as f64,
                        horizontal_distortion: *h_distort as f64,
                        vertical_distortion: *v_distort as f64,
                        vertical: *vertical,
                    };
                    app.apply_active_layer_op("Warp Text", move |_, s| {
                        *s = warp_surface(s, params);
                    });
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

fn show_fit_image_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    max_width: &mut u32,
    max_height: &mut u32,
    dont_enlarge: &mut bool,
    keep_open: &mut bool,
) {
    egui::Window::new("Fit Image")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(320.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Constrain Within Width:");
                ui.add(
                    egui::DragValue::new(max_width)
                        .range(1..=16384)
                        .suffix(" px"),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Constrain Within Height:");
                ui.add(
                    egui::DragValue::new(max_height)
                        .range(1..=16384)
                        .suffix(" px"),
                );
            });
            ui.checkbox(dont_enlarge, "Don't Enlarge");
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        let (ow, oh) = (tab.doc.width as f64, tab.doc.height as f64);
                        let mut scale =
                            (*max_width as f64 / ow.max(1.0)).min(*max_height as f64 / oh.max(1.0));
                        if *dont_enlarge {
                            scale = scale.min(1.0);
                        }
                        let nw = (ow * scale).round().max(1.0) as u32;
                        let nh = (oh * scale).round().max(1.0) as u32;
                        for l in &mut tab.doc.layers {
                            if let LayerContent::Raster(s) = &mut l.content {
                                let lw = (s.width() as f64 * scale).round().max(1.0) as u32;
                                let lh = (s.height() as f64 * scale).round().max(1.0) as u32;
                                if let Ok(rs) = resize(s, lw, lh, ResamplingMethod::Bicubic) {
                                    *s = Arc::new(rs);
                                }
                                l.offset_x = (l.offset_x as f64 * scale).round() as i32;
                                l.offset_y = (l.offset_y as f64 * scale).round() as i32;
                            }
                        }
                        tab.doc.width = nw;
                        tab.doc.height = nh;
                        tab.commit_state("Fit Image");
                        app.status_message = format!("Fit Image to {nw}×{nh} px");
                    }
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn show_calculations_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    src1_layer: &mut usize,
    src1_channel: &mut usize,
    src2_layer: &mut usize,
    src2_channel: &mut usize,
    blend_mode: &mut BlendMode,
    opacity: &mut f32,
    keep_open: &mut bool,
) {
    const CHANNELS: [&str; 4] = ["Gray (Luminance)", "Red", "Green", "Blue"];
    egui::Window::new("Calculations")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(380.0)
        .show(ctx, |ui| {
            let layer_names: Vec<String> = app
                .tabs
                .get(app.active_tab)
                .map(|t| t.doc.layers.iter().map(|l| l.name.clone()).collect())
                .unwrap_or_default();
            let max_l = layer_names.len().saturating_sub(1);
            *src1_layer = (*src1_layer).min(max_l);
            *src2_layer = (*src2_layer).min(max_l);
            ui.horizontal(|ui| {
                ui.label("Source 1 Channel:");
                egui::ComboBox::from_id_salt("calc_ch1")
                    .selected_text(CHANNELS[(*src1_channel).min(3)])
                    .show_ui(ui, |ui| {
                        for (i, c) in CHANNELS.iter().enumerate() {
                            ui.selectable_value(src1_channel, i, *c);
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Source 2 Channel:");
                egui::ComboBox::from_id_salt("calc_ch2")
                    .selected_text(CHANNELS[(*src2_channel).min(3)])
                    .show_ui(ui, |ui| {
                        for (i, c) in CHANNELS.iter().enumerate() {
                            ui.selectable_value(src2_channel, i, *c);
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Blending:");
                egui::ComboBox::from_id_salt("calc_blend")
                    .selected_text(format!("{blend_mode:?}"))
                    .show_ui(ui, |ui| {
                        for m in [
                            BlendMode::Multiply,
                            BlendMode::Screen,
                            BlendMode::Overlay,
                            BlendMode::Darken,
                            BlendMode::Lighten,
                            BlendMode::Difference,
                            BlendMode::LinearBurn,
                            BlendMode::LinearDodge,
                        ] {
                            ui.selectable_value(blend_mode, m, format!("{m:?}"));
                        }
                    });
            });
            ui.add(egui::Slider::new(opacity, 0.0..=100.0).text("Opacity (%)"));
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK (Load as Selection)").clicked() {
                    if let Some(tab) = app.active_tab_mut() {
                        if let Ok(flat) = composite_document(&tab.doc) {
                            let (w, h) = (flat.width(), flat.height());
                            let mut cov = vec![0u8; (w * h) as usize];
                            let op = (*opacity / 100.0).clamp(0.0, 1.0);
                            let sample_ch = |px: Pixel, ch: usize| -> f32 {
                                match ch {
                                    1 => px.r,
                                    2 => px.g,
                                    3 => px.b,
                                    _ => 0.299 * px.r + 0.587 * px.g + 0.114 * px.b,
                                }
                            };
                            for y in 0..h {
                                for x in 0..w {
                                    let px = flat.get_pixel_f32(x, y);
                                    let a = sample_ch(px, *src1_channel);
                                    let b = sample_ch(px, *src2_channel);
                                    let m = match *blend_mode {
                                        BlendMode::Multiply => a * b,
                                        BlendMode::Screen => 1.0 - (1.0 - a) * (1.0 - b),
                                        BlendMode::Overlay => {
                                            if a < 0.5 {
                                                2.0 * a * b
                                            } else {
                                                1.0 - 2.0 * (1.0 - a) * (1.0 - b)
                                            }
                                        }
                                        BlendMode::Darken => a.min(b),
                                        BlendMode::Lighten => a.max(b),
                                        BlendMode::Difference => (a - b).abs(),
                                        BlendMode::LinearBurn => (a + b - 1.0).max(0.0),
                                        BlendMode::LinearDodge => (a + b).min(1.0),
                                        _ => b,
                                    };
                                    let v = (a * (1.0 - op) + m * op).clamp(0.0, 1.0);
                                    cov[(y * w + x) as usize] = (v * 255.0).round() as u8;
                                }
                            }
                            tab.doc.selection = Some(Arc::new(SelectionMask {
                                width: w,
                                height: h,
                                coverage: cov,
                            }));
                            tab.commit_state("Calculations");
                            app.status_message =
                                "Calculations result loaded as Selection Mask".into();
                        }
                    }
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}

fn show_trap_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    width_px: &mut u32,
    keep_open: &mut bool,
) {
    egui::Window::new("Trap")
        .collapsible(false)
        .movable(true)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.screen_rect().center())
        .default_width(280.0)
        .show(ctx, |ui| {
            ui.add(egui::Slider::new(width_px, 1..=16).text("Width (px)"));
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    let rad = (*width_px).clamp(1, 16) as i32;
                    app.apply_active_layer_op("Trap", move |_, s| {
                        if s.depth() != PixelDepth::U8 {
                            return;
                        }
                        let orig = s.clone();
                        let (w, h) = (orig.width() as i32, orig.height() as i32);
                        for y in 0..h {
                            for x in 0..w {
                                let c = orig.get_pixel(x as u32, y as u32);
                                let mut out = c;
                                // Spread lighter neighboring color channels slightly into darker edges
                                for dy in -rad..=rad {
                                    let ny = (y + dy).clamp(0, h - 1) as u32;
                                    for dx in -rad..=rad {
                                        let nx = (x + dx).clamp(0, w - 1) as u32;
                                        let n = orig.get_pixel(nx, ny);
                                        let lum_c = c[0] as u32 + c[1] as u32 + c[2] as u32;
                                        let lum_n = n[0] as u32 + n[1] as u32 + n[2] as u32;
                                        if lum_n > lum_c + 48 {
                                            for ch in 0..3 {
                                                out[ch] = out[ch].max(n[ch]);
                                            }
                                        }
                                    }
                                }
                                s.set_pixel(x as u32, y as u32, out);
                            }
                        }
                    });
                    *keep_open = false;
                }
                if ui.button("Cancel").clicked() {
                    *keep_open = false;
                }
            });
        });
}
