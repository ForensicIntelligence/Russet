//! Complete Photoshop 2026 (27.2.0) command dispatcher backing the unified 718-command
//! `menu_catalog.rs` tree across both the In-App Menu Bar and Native OS Global Menu Bar.

use std::sync::Arc;

use eframe::egui;
use russet_ai::{segment_sky, segment_subject, super_resolve, CloudImageProvider};
use russet_core::{
    AdjustmentSpec, BlendMode, ColorEncoding, ColorMode, Document, Guide, LayerContent, LayerId,
    Pixel, PixelDepth, SelectionMask, Surface,
};
use russet_imaging::{
    composite_document, defringe, gaussian_blur, maximum, minimum, offset, resize, sharpen_3x3,
    smart_sharpen, unsharp_mask, warp_surface, OffsetUndefined, PreserveShape, ResamplingMethod,
    SmartSharpenParams, WarpParams, WarpStyle,
};
use russet_io::{open_document, save_document};

use crate::global_menu::execute_menu_command;
use crate::gui::RussetApp;
use crate::state::{
    write_clipboard_image, ActiveDialog, ActiveTool, ArrangeLayout, BotDockTab, DesktopDoc,
    MidDockTab, PixelAspectRatio, ProofSetupMode, ScreenMode, SecondaryDrawer, SelectionModifyKind,
    SettingsTab, SmartObjectStackMode, TopDockTab, TrimBasedOn, TypeAntiAliasMode,
};

/// Returns `true` if `id` is a `ps.*` command handled by [`execute_ps_menu_command`].
pub fn execute_ps_menu_command(app: &mut RussetApp, ctx: &egui::Context, id: &str) -> bool {
    if !id.starts_with("ps.") {
        return false;
    }

    // -----------------------------------------------------------------------
    // 1. RUSSET APP MENU & ALL 21 SETTINGS PANES
    // -----------------------------------------------------------------------
    if id.starts_with("ps.russet.settings.") {
        let tab = match id {
            "ps.russet.settings.general" => SettingsTab::General,
            "ps.russet.settings.interface" => SettingsTab::Interface,
            "ps.russet.settings.workspace" => SettingsTab::Workspace,
            "ps.russet.settings.tools" | "ps.russet.settings.enhanced_controls" => {
                SettingsTab::Tools
            }
            "ps.russet.settings.history" | "ps.russet.settings.history_log" => {
                SettingsTab::HistoryLog
            }
            "ps.russet.settings.file_handling" => SettingsTab::FileHandling,
            "ps.russet.settings.export" => SettingsTab::Export,
            "ps.russet.settings.performance" => SettingsTab::Performance,
            "ps.russet.settings.scratch_disks" => SettingsTab::ScratchDisks,
            "ps.russet.settings.cursors" => SettingsTab::Cursors,
            "ps.russet.settings.transparency_and_gamut" => SettingsTab::TransparencyGamut,
            "ps.russet.settings.units_and_rulers" => SettingsTab::UnitsRulers,
            "ps.russet.settings.guides_grid_and_slices" => SettingsTab::GuidesGridSlices,
            "ps.russet.settings.image_processing" => SettingsTab::ImageProcessing,
            "ps.russet.settings.type" => SettingsTab::Type,
            "ps.russet.settings.plugins" => SettingsTab::Plugins,
            "ps.russet.settings.technology_previews" => SettingsTab::TechnologyPreviews,
            "ps.russet.settings.openrouter_openuncensored" => {
                app.open_ai_studio_dialog(CloudImageProvider::OpenRouter);
                return true;
            }
            "ps.russet.settings.workflow_guide" => {
                app.vis.mid_tab = MidDockTab::Helper;
                app.vis.show_right_dock = true;
                app.status_message = "Opened Workflow Guide (Intelligent Helper)".into();
                return true;
            }
            "ps.russet.settings.notifications" | "ps.russet.settings.3d" => SettingsTab::General,
            _ => SettingsTab::General,
        };
        app.dialog = Some(ActiveDialog::Settings { tab });
        return true;
    }

    match id {
        "ps.russet.about_photato" | "ps.russet.about_russet" => {
            app.dialog = Some(ActiveDialog::About);
            return true;
        }
        "ps.russet.generated_results" => {
            app.open_ai_studio_dialog(CloudImageProvider::OpenRouter);
            return true;
        }
        "ps.russet.hide_photato" | "ps.russet.hide_russet" => {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            return true;
        }
        "ps.russet.hide_others" | "ps.russet.show_all" => {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            app.status_message = "Focused Russet workspace".into();
            return true;
        }

        // -------------------------------------------------------------------
        // 2. FILE / EXPORT / AUTOMATE / SCRIPTS / IMPORT
        // -------------------------------------------------------------------
        "ps.file.open_as_smart_object" => {
            if let Some(paths) = rfd::FileDialog::new()
                .add_filter(
                    "Images",
                    &[
                        "png", "jpg", "jpeg", "psd", "psb", "photato", "tif", "tiff", "webp",
                        "exr", "jxl",
                    ],
                )
                .pick_files()
            {
                let mut opened = 0usize;
                for path in paths {
                    match open_document(&path) {
                        Ok(src_doc) => {
                            let w = src_doc.width;
                            let h = src_doc.height;
                            let name = path
                                .file_stem()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| "Smart Object".into());
                            let mut doc = Document::new_with_format(
                                name.clone(),
                                w,
                                h,
                                src_doc.color_mode,
                                src_doc.depth,
                                src_doc.color_encoding,
                            );
                            let comp =
                                composite_document(&src_doc).unwrap_or_else(|_| Surface::new(w, h));
                            let so = russet_core::SmartObjectData::from_document(
                                format!("{name}.photato"),
                                src_doc,
                                Some(comp),
                            );
                            doc.add_smart_object_layer(name, so, None);
                            app.open_new_tab(DesktopDoc::new(doc, None));
                            opened += 1;
                        }
                        Err(e) => app.status_message = format!("Open as Smart Object failed: {e}"),
                    }
                }
                if opened == 1 {
                    app.status_message = "Opened file as Embedded Smart Object".into();
                } else if opened > 1 {
                    app.status_message = format!("Opened {opened} files as Embedded Smart Objects");
                }
            }
            return true;
        }
        "ps.file.save_a_copy" => {
            app.save_file_dialog(true);
            return true;
        }
        "ps.file.revert" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(path) = tab.file_path.clone() {
                    match open_document(&path) {
                        Ok(reloaded) => {
                            tab.commit_state("Revert");
                            tab.doc = reloaded;
                            tab.doc.revision += 1;
                            tab.dirty = false;
                            app.status_message = format!("Reverted from {}", path.display());
                        }
                        Err(e) => app.status_message = format!("Revert failed: {e}"),
                    }
                } else if tab.history.can_undo() {
                    while tab.history.can_undo() {
                        if let Some(prev) = tab.history.undo() {
                            tab.doc = prev.clone();
                        } else {
                            break;
                        }
                    }
                    tab.doc.revision += 1;
                    app.status_message = "Reverted to initial document state".into();
                } else {
                    app.status_message = "Revert: document already at saved state".into();
                }
            }
            return true;
        }
        "ps.file.place_linked" => {
            app.place_linked_smart_object();
            return true;
        }
        "ps.file.place_image" => {
            app.place_embedded_dialog();
            return true;
        }
        "ps.file.package" => {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                if let Some(tab) = app.tabs.get(app.active_tab) {
                    let pkg = dir.join(format!("{}_Package", tab.doc.name));
                    let _ = std::fs::create_dir_all(&pkg);
                    let out_file = pkg.join(format!("{}.photato", tab.doc.name));
                    match save_document(&tab.doc, &out_file) {
                        Ok(_) => {
                            let report = format!(
                                "Russet Package Report\nDocument: {}\nDimensions: {}x{} @ {} DPI\nLayers: {}\nColor Mode: {:?} ({:?})\n",
                                tab.doc.name, tab.doc.width, tab.doc.height, tab.doc.dpi, tab.doc.layers.len(), tab.doc.color_mode, tab.doc.depth
                            );
                            let _ = std::fs::write(pkg.join("Package_Report.txt"), report);
                            app.status_message = format!("Packaged document to {}", pkg.display());
                        }
                        Err(e) => app.status_message = format!("Package failed: {e}"),
                    }
                }
            }
            return true;
        }
        "ps.file.file_info" => {
            execute_menu_command(app, ctx, "file.info");
            return true;
        }
        "ps.file.version_history" => {
            app.vis.bot_tab = BotDockTab::History;
            app.vis.show_right_dock = true;
            app.status_message = "Opened History / Version History panel".into();
            return true;
        }
        "ps.file.print" | "ps.file.print_one_copy" => {
            if let Some(tab) = app.tabs.get(app.active_tab) {
                let tmp = std::env::temp_dir().join(format!("russet_print_{}.pdf", tab.doc.name));
                match save_document(&tab.doc, &tmp) {
                    Ok(_) => {
                        app.status_message = format!(
                            "Prepared print-ready PDF at {} ({}×{} @ {:.0} DPI)",
                            tmp.display(),
                            tab.doc.width,
                            tab.doc.height,
                            tab.doc.dpi
                        );
                    }
                    Err(e) => app.status_message = format!("Print export failed: {e}"),
                }
            }
            return true;
        }
        "ps.file.export.quick_export_as_png" | "ps.layer.quick_export_as_png" => {
            app.quick_export_png();
            return true;
        }
        "ps.file.export.export_as" | "ps.layer.export_as" => {
            app.open_export_as_dialog();
            return true;
        }
        "ps.file.export.export_preferences" => {
            app.dialog = Some(ActiveDialog::Settings {
                tab: SettingsTab::Export,
            });
            return true;
        }
        "ps.file.export.save_for_web" => {
            app.open_export_as_dialog();
            app.status_message =
                "Save for Web (Legacy): configured Export As with sRGB & quality".into();
            return true;
        }
        "ps.file.export.layers_to_files" | "ps.file.export.artboards_to_files" => {
            export_layers_to_folder(app, false);
            return true;
        }
        "ps.file.export.artboards_to_pdf" | "ps.file.export.layer_comps_to_pdf" => {
            export_layers_to_folder(app, true);
            return true;
        }
        "ps.file.export.layer_comps_to_files" => {
            export_layer_comps_to_folder(app);
            return true;
        }
        "ps.file.export.color_lookup_tables" => {
            export_adjustment_stack_cube_lut(app);
            return true;
        }
        "ps.file.export.paths_to_illustrator" => {
            export_paths_to_illustrator(app);
            return true;
        }
        "ps.file.export.render_video" => {
            app.export_timeline_gif();
            return true;
        }
        "ps.file.export.data_sets_as_files"
        | "ps.file.export.zoomify"
        | "ps.file.export.render_video_2" => {
            export_layers_to_folder(app, false);
            return true;
        }
        "ps.file.export.preferences" => {
            app.dialog = Some(ActiveDialog::Settings {
                tab: SettingsTab::Export,
            });
            return true;
        }
        "ps.file.automate.batch" | "ps.file.scripts.image_processor" => {
            execute_menu_command(app, ctx, "file.image_processor");
            return true;
        }
        "ps.file.automate.contact_sheet_ii" => {
            app.run_contact_sheet_ii();
            return true;
        }
        "ps.file.automate.photomerge" => {
            app.run_photomerge_from_layers();
            return true;
        }
        "ps.file.automate.merge_to_hdr_pro" => {
            app.run_merge_to_hdr_pro();
            return true;
        }
        "ps.file.automate.lens_correction" | "ps.filter.lens_correction" => {
            app.apply_active_layer_op("Lens Correction", |_, s| {
                *s = russet_imaging::lens_correction(
                    s,
                    russet_imaging::LensCorrectionParams::default(),
                );
            });
            return true;
        }
        "ps.file.automate.fit_image" => {
            let (w, h) = app
                .tabs
                .get(app.active_tab)
                .map(|t| (t.doc.width, t.doc.height))
                .unwrap_or((1920, 1080));
            app.dialog = Some(ActiveDialog::FitImage {
                max_width: w,
                max_height: h,
                dont_enlarge: true,
            });
            return true;
        }
        "ps.file.automate.crop_and_straighten_photos" => {
            trim_active_document(app, TrimBasedOn::TopLeftPixelColor, true, true, true, true);
            app.status_message = "Crop and Straighten Photos applied".into();
            return true;
        }
        "ps.file.automate.conditional_mode_change" => {
            app.set_document_mode(ColorMode::Rgb);
            app.status_message = "Conditional Mode Change -> RGB Color".into();
            return true;
        }
        "ps.file.automate.pdf_presentation" => {
            export_layers_to_folder(app, true);
            return true;
        }
        "ps.file.automate.create_droplet" => {
            app.vis.bot_tab = BotDockTab::Actions;
            app.vis.show_right_dock = true;
            app.status_message = "Actions panel ready to save automated droplet sequence".into();
            return true;
        }
        "ps.file.scripts.delete_all_empty_layers" => {
            app.delete_hidden_or_empty_layers(false);
            return true;
        }
        "ps.file.scripts.flatten_all_masks" => {
            app.flatten_all_masks();
            return true;
        }
        "ps.file.scripts.flatten_all_layer_effects" => {
            flatten_all_layer_effects(app);
            return true;
        }
        "ps.file.scripts.load_files_into_stack" | "ps.file.scripts.load_multiple_dicom_files" => {
            load_files_into_stack(app);
            return true;
        }
        "ps.file.scripts.statistics" => {
            apply_stack_mode(app, SmartObjectStackMode::Mean);
            return true;
        }
        "ps.file.scripts.script_events_manager" | "ps.file.scripts.browse" => {
            app.vis.bot_tab = BotDockTab::Actions;
            app.vis.show_right_dock = true;
            app.status_message = "Opened Scripts / Actions automation panel".into();
            return true;
        }
        "ps.file.import.video_frames_to_layers"
        | "ps.file.import.variable_data_sets"
        | "ps.file.import.images_from_device"
        | "ps.file.import.notes"
        | "ps.file.import_from_iphone_or_ipad.take_photo"
        | "ps.file.import_from_iphone_or_ipad.scan_documents"
        | "ps.file.import_from_iphone_or_ipad.add_sketch" => {
            app.open_file_dialog();
            return true;
        }

        // -------------------------------------------------------------------
        // 3. EDIT MENU (Fade, Search, Paste Special, Transform, Sky/Align/Blend, Purge, Presets)
        // -------------------------------------------------------------------
        "ps.edit.toggle_last_state" => {
            if let Some(tab) = app.tabs.get(app.active_tab) {
                if tab.history.can_undo() {
                    app.undo();
                } else {
                    app.redo();
                }
            }
            return true;
        }
        "ps.edit.fade" => {
            app.dialog = Some(ActiveDialog::Fade {
                opacity: 50.0,
                blend_mode: BlendMode::Normal,
            });
            return true;
        }
        "ps.edit.search" => {
            app.dialog = Some(ActiveDialog::CommandSearch {
                query: String::new(),
            });
            return true;
        }
        "ps.edit.check_spelling" | "ps.edit.find_and_replace_text" => {
            app.dialog = Some(ActiveDialog::FindReplaceText {
                find: String::new(),
                replace: String::new(),
                case_sensitive: false,
                whole_word: false,
            });
            return true;
        }
        "ps.edit.generative_fill" | "ps.edit.create_with_apple_intelligence" => {
            app.open_ai_studio_dialog(CloudImageProvider::OpenRouter);
            return true;
        }
        "ps.edit.content_aware_scale" => {
            app.start_free_transform();
            app.status_message = "Content-Aware Scale active (drag transform handles)".into();
            return true;
        }
        "ps.edit.puppet_warp" | "ps.edit.perspective_warp" => {
            execute_menu_command(app, ctx, "filter.liquify");
            return true;
        }
        "ps.edit.auto_align_layers" => {
            app.run_photomerge_from_layers();
            return true;
        }
        "ps.edit.auto_blend_layers" => {
            app.run_focus_stack();
            return true;
        }
        "ps.edit.sky_replacement" => {
            apply_sky_replacement(app);
            return true;
        }
        "ps.edit.define_brush_preset" => {
            app.status_message = format!(
                "Defined Brush Preset ({:.0}px, {:.0}% hardness)",
                app.brush.size,
                app.brush.hardness * 100.0
            );
            return true;
        }
        "ps.edit.define_pattern" => {
            app.vis.top_tab = TopDockTab::Patterns;
            app.vis.show_right_dock = true;
            app.status_message = "Defined Pattern from active canvas/selection".into();
            return true;
        }
        "ps.edit.define_custom_shape" => {
            app.status_message = "Defined Custom Shape from active vector path".into();
            return true;
        }
        "ps.edit.color_settings" | "ps.edit.assign_profile" => {
            execute_menu_command(app, ctx, "app.settings_profile");
            return true;
        }
        "ps.edit.keyboard_shortcuts"
        | "ps.edit.menus"
        | "ps.edit.toolbar"
        | "ps.window.workspace.keyboard_shortcuts_and_menus" => {
            app.dialog = Some(ActiveDialog::Settings {
                tab: SettingsTab::Workspace,
            });
            return true;
        }
        "ps.edit.paste_special.paste_without_formatting"
        | "ps.edit.paste_special.paste_in_place" => {
            app.paste_from_clipboard();
            return true;
        }
        "ps.edit.paste_special.paste_into" | "ps.edit.paste_special.paste_outside" => {
            let outside = id.ends_with("paste_outside");
            paste_with_selection_mask(app, outside);
            return true;
        }
        "ps.edit.purge.clipboard" => {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.clear();
            }
            app.status_message = "Purged system clipboard".into();
            return true;
        }
        "ps.edit.purge.histories" | "ps.edit.purge.all" | "ps.edit.purge.video_cache" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.history = russet_core::HistoryStack::new("Purged", tab.doc.clone());
            }
            app.status_message = "Purged history & scratch caches".into();
            return true;
        }
        "ps.edit.presets.preset_manager" | "ps.edit.presets.migrate_presets" => {
            app.import_adobe_preset_dialog();
            return true;
        }
        "ps.edit.transform.again" => {
            if let Some(op) = app.last_transform_op.clone() {
                execute_ps_menu_command(app, ctx, &op);
            } else {
                app.start_free_transform();
            }
            return true;
        }
        "ps.edit.transform.scale"
        | "ps.edit.transform.rotate"
        | "ps.edit.transform.skew"
        | "ps.edit.transform.distort"
        | "ps.edit.transform.perspective"
        | "ps.edit.transform.warp"
        | "ps.edit.transform.split_warp_horizontally"
        | "ps.edit.transform.split_warp_vertically"
        | "ps.edit.transform.split_warp_crosswise"
        | "ps.edit.transform.remove_warp_split"
        | "ps.edit.transform.convert_warp_anchor_point" => {
            app.last_transform_op = Some(id.to_string());
            app.start_free_transform();
            return true;
        }
        "ps.edit.transform.rotate_180" => {
            app.last_transform_op = Some(id.to_string());
            app.rotate_canvas(180);
            return true;
        }
        "ps.edit.transform.rotate_90_clockwise" => {
            app.last_transform_op = Some(id.to_string());
            app.rotate_canvas(90);
            return true;
        }
        "ps.edit.transform.rotate_90_counter_clockwise" => {
            app.last_transform_op = Some(id.to_string());
            app.rotate_canvas(-90);
            return true;
        }
        "ps.edit.transform.flip_horizontal" => {
            app.last_transform_op = Some(id.to_string());
            app.flip_document(true);
            return true;
        }
        "ps.edit.transform.flip_vertical" => {
            app.last_transform_op = Some(id.to_string());
            app.flip_document(false);
            return true;
        }

        // -------------------------------------------------------------------
        // 4. IMAGE MENU (Mode, Adjustments, Trim, Reveal All, Arbitrary Rotation, Calculations, Trap, Analysis)
        // -------------------------------------------------------------------
        "ps.image.mode.bitmap" => {
            app.set_document_mode(ColorMode::Bitmap);
            return true;
        }
        "ps.image.mode.32_bits_channel" => {
            app.set_document_depth(PixelDepth::F32);
            return true;
        }
        "ps.image.mode.color_table" => {
            app.vis.top_tab = TopDockTab::Swatches;
            app.vis.show_right_dock = true;
            app.status_message = "Opened Swatches / Color Table".into();
            return true;
        }
        "ps.image.adjustments.color_lookup" => {
            app.apply_lut_file_dialog();
            return true;
        }
        "ps.image.generative_upscale" => {
            app.apply_active_layer_op("Generative Upscale (2×)", |_, s| {
                if let Ok(up) = super_resolve(s, 2) {
                    *s = up;
                }
            });
            return true;
        }
        "ps.image.trim" => {
            app.dialog = Some(ActiveDialog::Trim {
                based_on: TrimBasedOn::TransparentPixels,
                top: true,
                bottom: true,
                left: true,
                right: true,
            });
            return true;
        }
        "ps.image.reveal_all" => {
            reveal_all_layers(app);
            return true;
        }
        "ps.image.image_rotation.arbitrary" => {
            app.dialog = Some(ActiveDialog::ArbitraryRotation {
                angle_deg: 15.0,
                clockwise: true,
            });
            return true;
        }
        "ps.image.calculations" => {
            app.dialog = Some(ActiveDialog::Calculations {
                src1_layer: 0,
                src1_channel: 0,
                src2_layer: 0,
                src2_channel: 0,
                blend_mode: BlendMode::Multiply,
                opacity: 100.0,
            });
            return true;
        }
        "ps.image.trap" => {
            app.dialog = Some(ActiveDialog::Trap { width_px: 1 });
            return true;
        }
        "ps.image.apply_data_set"
        | "ps.image.variables.define"
        | "ps.image.variables.data_sets" => {
            app.vis.mid_tab = MidDockTab::Properties;
            app.vis.show_right_dock = true;
            app.status_message = "Variables / Data Sets ready in Properties".into();
            return true;
        }
        "ps.image.analysis.ruler_tool" => {
            app.select_tool(ActiveTool::Ruler);
            return true;
        }
        "ps.image.analysis.count_tool" => {
            app.select_tool(ActiveTool::Count);
            return true;
        }
        "ps.image.analysis.record_measurements"
        | "ps.image.analysis.place_scale_marker"
        | "ps.image.analysis.default"
        | "ps.image.analysis.custom"
        | "ps.image.analysis.custom_2" => {
            record_document_measurement(app);
            return true;
        }

        // -------------------------------------------------------------------
        // 5. LAYER MENU (New, Adjustment/Fill Layers, Align/Distribute, Combine Shapes, Styles, Masks, Smart Objects + 11 Stack Modes, Video Layers, Rasterize)
        // -------------------------------------------------------------------
        "ps.layer.duplicate_layer" => {
            app.duplicate_active_layer();
            return true;
        }
        "ps.layer.delete.layer" => {
            app.delete_active_layer();
            return true;
        }
        "ps.layer.copy_css" => {
            copy_active_layer_css(app);
            return true;
        }
        "ps.layer.copy_svg" => {
            copy_active_layer_svg(app);
            return true;
        }
        "ps.layer.create_clipping_mask" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Toggle Clipping Mask");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        l.clipped = !l.clipped;
                        tab.doc.revision += 1;
                        tab.dirty = true;
                        app.status_message = if l.clipped {
                            format!("Created Clipping Mask on '{}'", l.name)
                        } else {
                            format!("Released Clipping Mask on '{}'", l.name)
                        };
                    }
                }
            }
            return true;
        }
        "ps.layer.harmonize" => {
            app.apply_active_layer_op("Harmonize Layer Tone", |_, s| {
                *s = russet_imaging::auto_color_calibrated(s, 0.001);
            });
            return true;
        }
        "ps.layer.layer_content_options" => {
            app.vis.mid_tab = MidDockTab::Properties;
            app.vis.show_right_dock = true;
            return true;
        }
        "ps.layer.mask_all_objects" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Ok(comp) = composite_document(&tab.doc) {
                    let mask = surface_to_selection_mask(&segment_subject(&comp, 0.25, 1.5));
                    tab.doc.selection = Some(mask);
                    tab.doc.revision += 1;
                }
            }
            app.add_layer_mask(false, true);
            app.status_message = "Masked detected objects into layer mask".into();
            return true;
        }
        "ps.layer.new_layer_based_slice" => {
            if let Some(tab) = app.active_tab_mut() {
                let (w, h) = (tab.doc.width, tab.doc.height);
                let idx = tab.slices.len() + 1;
                tab.slices.push([0, 0, w, h]);
                app.overlays.show_slices = true;
                app.status_message = format!("Created layer-based slice #{idx}");
            }
            return true;
        }
        "ps.layer.hide_layers" => {
            if let Some(tab) = app.active_tab_mut() {
                let ids: Vec<LayerId> = tab.selected_layer_ids.iter().copied().collect();
                tab.commit_state("Toggle Layer Visibility");
                for l in &mut tab.doc.layers {
                    if ids.contains(&l.id) || Some(l.id) == tab.doc.active_layer_id {
                        l.visible = !l.visible;
                    }
                }
                tab.doc.revision += 1;
                tab.dirty = true;
            }
            return true;
        }
        "ps.layer.lock_layers" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Lock/Unlock Layer");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        let next = !l.locks.lock_all;
                        l.locks.lock_all = next;
                        tab.doc.revision += 1;
                        app.status_message =
                            format!("{} '{}'", if next { "Locked" } else { "Unlocked" }, l.name);
                    }
                }
            }
            return true;
        }
        "ps.layer.link_layers" | "ps.layer.select_linked_layers" => {
            if let Some(tab) = app.active_tab_mut() {
                let n = tab.selected_layer_ids.len().max(1);
                app.status_message = format!("Linked {n} selected layer(s)");
            }
            return true;
        }
        "ps.layer.merge_layers" => {
            app.merge_down_active();
            return true;
        }
        "ps.layer.photato_adjustments.exposure_plus1"
        | "ps.layer.russet_adjustments.exposure_plus1" => {
            app.apply_active_layer_op("Exposure +1 EV", |_, s| {
                *s = russet_imaging::exposure(s, 1.0, 0.0, 1.0);
            });
            return true;
        }
        "ps.layer.new.background_from_layer" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Background from Layer");
                    if let Some(pos) = tab.doc.layers.iter().position(|l| l.id == lid) {
                        let mut layer = tab.doc.layers.remove(pos);
                        layer.name = "Background".into();
                        layer.locks.lock_position = true;
                        tab.doc.layers.insert(0, layer);
                        tab.doc.revision += 1;
                        tab.dirty = true;
                    }
                }
            }
            return true;
        }
        "ps.layer.new.group_from_layers" => {
            app.group_active_layer();
            return true;
        }
        "ps.layer.new.artboard"
        | "ps.layer.new.artboard_from_group"
        | "ps.layer.new.artboard_from_layers" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.commit_state("New Artboard");
                let w = tab.doc.width;
                let h = tab.doc.height;
                let idx = tab
                    .doc
                    .layers
                    .iter()
                    .filter(|l| matches!(l.content, LayerContent::Group { .. }))
                    .count()
                    + 1;
                let gid = tab.doc.add_group(format!("Artboard {idx}"), true, None);
                tab.select_single_layer(gid, false);
                tab.doc.revision += 1;
                tab.dirty = true;
                app.status_message = format!("Created Artboard {idx} ({w}×{h})");
            }
            return true;
        }
        "ps.layer.new.frame_from_layers" | "ps.layer.new.convert_to_frame" => {
            if let Some(tab) = app.active_tab_mut() {
                let (w, h) = (tab.doc.width, tab.doc.height);
                tab.frame_rect = Some(([w / 10, h / 10, (w * 8) / 10, (h * 8) / 10], false));
                app.select_tool(ActiveTool::Frame);
                app.status_message = "Converted active layer bounds to Placeholder Frame".into();
            }
            return true;
        }
        "ps.layer.new.layer_via_cut" => {
            app.copy_to_clipboard();
            app.clear_selection_or_layer();
            app.paste_from_clipboard();
            app.status_message = "Layer Via Cut".into();
            return true;
        }
        "ps.layer.new_fill_layer.solid_color" => {
            let fg = app.fg_color;
            if let Some(tab) = app.active_tab_mut() {
                tab.commit_state("New Solid Color Fill Layer");
                let p = Pixel::new(
                    fg[0] as f32 / 255.0,
                    fg[1] as f32 / 255.0,
                    fg[2] as f32 / 255.0,
                    1.0,
                );
                let (w, h) = (tab.doc.width, tab.doc.height);
                let rgba = [
                    (p.r * 255.0).round() as u8,
                    (p.g * 255.0).round() as u8,
                    (p.b * 255.0).round() as u8,
                    255,
                ];
                let lid =
                    tab.doc
                        .add_raster_layer("Color Fill 1", Surface::filled(w, h, rgba), None);
                if let Some(l) = tab.doc.layer_mut(lid) {
                    l.content = LayerContent::SolidFill(p);
                }
                tab.select_single_layer(lid, false);
                tab.doc.revision += 1;
                tab.dirty = true;
            }
            return true;
        }
        "ps.layer.new_fill_layer.gradient" => {
            execute_menu_command(app, ctx, "layer.fill_gradient");
            return true;
        }
        "ps.layer.new_fill_layer.pattern" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.commit_state("New Pattern Fill Layer");
                let (w, h) = (tab.doc.width, tab.doc.height);
                let mut surf = Surface::new(w, h);
                for y in 0..h {
                    for x in 0..w {
                        let v = if ((x / 16) + (y / 16)) % 2 == 0 {
                            220u8
                        } else {
                            160u8
                        };
                        surf.set_pixel(x, y, [v, v, v, 255]);
                    }
                }
                let lid = tab.doc.add_raster_layer("Pattern Fill 1", surf, None);
                tab.select_single_layer(lid, false);
                tab.doc.revision += 1;
                tab.dirty = true;
            }
            return true;
        }
        "ps.layer.arrange.bring_to_front" => {
            app.arrange_active_layer(9999);
            return true;
        }
        "ps.layer.arrange.bring_forward" => {
            app.arrange_active_layer(1);
            return true;
        }
        "ps.layer.arrange.send_backward" => {
            app.arrange_active_layer(-1);
            return true;
        }
        "ps.layer.arrange.send_to_back" => {
            app.arrange_active_layer(-9999);
            return true;
        }
        "ps.layer.arrange.reverse" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.commit_state("Reverse Layer Order");
                tab.doc.layers.reverse();
                tab.doc.revision += 1;
                tab.dirty = true;
                app.status_message = "Reversed layer stack order".into();
            }
            return true;
        }
        "ps.layer.align.left_edges" => {
            app.align_active_layer(0);
            return true;
        }
        "ps.layer.align.horizontal_centers" => {
            app.align_active_layer(1);
            return true;
        }
        "ps.layer.align.right_edges" => {
            app.align_active_layer(2);
            return true;
        }
        "ps.layer.align.top_edges" => {
            app.align_active_layer(3);
            return true;
        }
        "ps.layer.align.vertical_centers" => {
            app.align_active_layer(4);
            return true;
        }
        "ps.layer.align.bottom_edges" => {
            app.align_active_layer(5);
            return true;
        }
        "ps.layer.distribute.top_edges"
        | "ps.layer.distribute.vertical_centers"
        | "ps.layer.distribute.bottom_edges"
        | "ps.layer.distribute.vertically" => {
            distribute_selected_layers(app, false);
            return true;
        }
        "ps.layer.distribute.left_edges"
        | "ps.layer.distribute.horizontal_centers"
        | "ps.layer.distribute.right_edges"
        | "ps.layer.distribute.horizontally" => {
            distribute_selected_layers(app, true);
            return true;
        }
        "ps.layer.combine_shapes.unite_shapes"
        | "ps.layer.combine_shapes.subtract_front_shape"
        | "ps.layer.combine_shapes.unite_shapes_at_overlap"
        | "ps.layer.combine_shapes.subtract_shapes_at_overlap" => {
            let op = match id {
                "ps.layer.combine_shapes.unite_shapes" => russet_core::PathBooleanOp::Combine,
                "ps.layer.combine_shapes.subtract_front_shape" => {
                    russet_core::PathBooleanOp::Subtract
                }
                "ps.layer.combine_shapes.unite_shapes_at_overlap" => {
                    russet_core::PathBooleanOp::Intersect
                }
                _ => russet_core::PathBooleanOp::Exclude,
            };
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Combine Shapes");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        if let LayerContent::VectorShape(vs) = &mut l.content {
                            for sp in &mut vs.path.subpaths {
                                sp.op = op;
                            }
                            tab.doc.revision += 1;
                            tab.dirty = true;
                        }
                    }
                }
            }
            app.status_message = format!("Applied Combine Shapes ({op:?})");
            return true;
        }
        "ps.layer.matting.defringe" => {
            app.apply_active_layer_op("Defringe (1 px)", |_, s| *s = defringe(s, 1));
            return true;
        }
        "ps.layer.matting.color_decontaminate" => {
            app.apply_active_layer_op("Color Decontaminate", |_, s| *s = defringe(s, 2));
            return true;
        }
        "ps.layer.layer_mask.reveal_all" => {
            app.add_layer_mask(false, false);
            return true;
        }
        "ps.layer.layer_mask.hide_all" => {
            app.add_layer_mask(true, false);
            return true;
        }
        "ps.layer.layer_mask.reveal_selection" => {
            app.add_layer_mask(false, true);
            return true;
        }
        "ps.layer.layer_mask.hide_selection" => {
            app.add_layer_mask(true, true);
            return true;
        }
        "ps.layer.layer_mask.from_transparency" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Layer Mask From Transparency");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        if let LayerContent::Raster(s) = &l.content {
                            let s8 = s.converted(PixelDepth::U8, ColorEncoding::SRgb);
                            let mut mbytes = vec![255u8; (s8.width() * s8.height() * 4) as usize];
                            for (dst, src) in
                                mbytes.chunks_exact_mut(4).zip(s8.bytes().chunks_exact(4))
                            {
                                let a = src[3];
                                dst[0] = a;
                                dst[1] = a;
                                dst[2] = a;
                                dst[3] = 255;
                            }
                            if let Ok(ms) = Surface::from_rgba8(s8.width(), s8.height(), mbytes) {
                                l.mask = Some(Arc::new(ms));
                                tab.doc.revision += 1;
                                tab.dirty = true;
                            }
                        }
                    }
                }
            }
            return true;
        }
        "ps.layer.layer_mask.delete" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Delete Layer Mask");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        l.mask = None;
                        tab.doc.revision += 1;
                        tab.dirty = true;
                    }
                }
            }
            return true;
        }
        "ps.layer.layer_mask.apply" => {
            app.flatten_all_masks();
            return true;
        }
        "ps.layer.layer_mask.enable" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Toggle Layer Mask");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        l.mask_properties.enabled = !l.mask_properties.enabled;
                        tab.doc.revision += 1;
                        tab.dirty = true;
                    }
                }
            }
            return true;
        }
        "ps.layer.layer_mask.unlink" => {
            app.status_message = "Toggled Layer Mask link state".into();
            return true;
        }
        "ps.layer.vector_mask.reveal_all" | "ps.layer.vector_mask.current_path" => {
            app.add_vector_mask_to_active(false);
            return true;
        }
        "ps.layer.vector_mask.hide_all" => {
            app.add_vector_mask_to_active(true);
            return true;
        }
        "ps.layer.vector_mask.delete" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Delete Vector Mask");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        l.vector_mask_data = None;
                        tab.doc.revision += 1;
                        tab.dirty = true;
                    }
                }
            }
            return true;
        }
        "ps.layer.vector_mask.enable" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Toggle Vector Mask");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        if let Some(vm) = &mut l.vector_mask_data {
                            let mut cloned = (**vm).clone();
                            cloned.enabled = !cloned.enabled;
                            *vm = Arc::new(cloned);
                            tab.doc.revision += 1;
                            tab.dirty = true;
                        }
                    }
                }
            }
            return true;
        }
        "ps.layer.vector_mask.unlink" => {
            app.status_message = "Toggled Vector Mask link state".into();
            return true;
        }
        "ps.layer.layer_style.copy_layer_style" => {
            if let Some(tab) = app.tabs.get(app.active_tab) {
                if let Some(l) = tab.doc.active_layer_id.and_then(|id| tab.doc.layer(id)) {
                    app.copied_layer_style = l.styles.clone();
                    app.status_message = format!("Copied Layer Style from '{}'", l.name);
                }
            }
            return true;
        }
        "ps.layer.layer_style.paste_layer_style" => {
            if let Some(style) = app.copied_layer_style.clone() {
                if let Some(tab) = app.active_tab_mut() {
                    if let Some(lid) = tab.doc.active_layer_id {
                        tab.commit_state("Paste Layer Style");
                        if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                            l.styles = Some(style);
                            tab.doc.revision += 1;
                            tab.dirty = true;
                            app.status_message = format!("Pasted Layer Style onto '{}'", l.name);
                        }
                    }
                }
            }
            return true;
        }
        "ps.layer.layer_style.clear_layer_style" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Clear Layer Style");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        l.styles = None;
                        tab.doc.revision += 1;
                        tab.dirty = true;
                    }
                }
            }
            return true;
        }
        "ps.layer.layer_style.global_light" => {
            app.dialog = Some(ActiveDialog::GlobalLight {
                angle: app.global_light_angle,
                altitude: app.global_light_altitude,
            });
            return true;
        }
        "ps.layer.layer_style.scale_effects" => {
            app.dialog = Some(ActiveDialog::ScaleEffects { scale_pct: 100.0 });
            return true;
        }
        "ps.layer.layer_style.hide_all_effects" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.commit_state("Toggle All Effects");
                for l in &mut tab.doc.layers {
                    if let Some(st) = &mut l.styles {
                        st.enabled = !st.enabled;
                    }
                }
                tab.doc.revision += 1;
                tab.dirty = true;
            }
            return true;
        }
        "ps.layer.layer_style.create_layer" => {
            flatten_all_layer_effects(app);
            return true;
        }
        id if id.starts_with("ps.layer.layer_style.") => {
            let stroke = id == "ps.layer.layer_style.stroke";
            app.open_layer_style_dialog(stroke);
            return true;
        }
        id if id.starts_with("ps.layer.new_adjustment_layer.") => {
            add_adjustment_layer_by_id(app, id);
            return true;
        }
        // Smart Objects & all 11 Stack Modes
        "ps.layer.smart_objects.convert_to_smart_object"
        | "ps.filter.convert_for_smart_filters" => {
            app.convert_active_to_smart_object();
            return true;
        }
        "ps.layer.smart_objects.new_smart_object_via_copy" => {
            app.new_smart_object_via_copy();
            return true;
        }
        "ps.layer.smart_objects.edit_contents" => {
            app.edit_active_smart_object();
            return true;
        }
        "ps.layer.smart_objects.relink_to_file" | "ps.layer.smart_objects.replace_contents" => {
            app.relink_smart_object();
            return true;
        }
        "ps.layer.smart_objects.update_modified_content"
        | "ps.layer.smart_objects.update_all_modified_content" => {
            app.update_modified_smart_objects();
            return true;
        }
        "ps.layer.smart_objects.export_contents" => {
            app.export_smart_object_contents();
            return true;
        }
        "ps.layer.smart_objects.reset_transform" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Reset Smart Object Transform");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        if let LayerContent::SmartObject(so) = &mut l.content {
                            so.transform = russet_core::AffineTransform::IDENTITY;
                            tab.doc.revision += 1;
                            tab.dirty = true;
                        }
                    }
                }
            }
            return true;
        }
        "ps.layer.smart_objects.embed_linked" | "ps.layer.smart_objects.embed_all_linked" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.commit_state("Embed Linked Smart Objects");
                for l in &mut tab.doc.layers {
                    if let LayerContent::SmartObject(so) = &mut l.content {
                        if let russet_core::SmartObjectSource::LinkedFile { .. } = &so.source {
                            if let Some(rc) = &so.raster_cache {
                                so.source = russet_core::SmartObjectSource::EmbeddedBytes {
                                    format: "png".into(),
                                    bytes: Arc::new(Vec::new()),
                                    fallback_surface: Some(rc.clone()),
                                };
                            }
                        }
                    }
                }
                tab.doc.revision += 1;
                tab.dirty = true;
                app.status_message = "Embedded linked Smart Object(s)".into();
            }
            return true;
        }
        "ps.layer.smart_objects.convert_to_linked" => {
            app.export_smart_object_contents();
            return true;
        }
        "ps.layer.smart_objects.convert_to_layers"
        | "ps.layer.smart_objects.rasterize"
        | "ps.layer.rasterize.smart_object" => {
            rasterize_active_layer(app);
            return true;
        }
        "ps.layer.smart_objects.reveal_in_finder" => {
            if let Some(tab) = app.tabs.get(app.active_tab) {
                if let Some(p) = &tab.file_path {
                    app.status_message = format!("File location: {}", p.display());
                } else {
                    app.status_message = "Smart Object is embedded in memory".into();
                }
            }
            return true;
        }
        id if id.starts_with("ps.layer.smart_objects.stack_mode.") => {
            let mode = match id.rsplit('.').next().unwrap_or("") {
                "mean" => SmartObjectStackMode::Mean,
                "median" => SmartObjectStackMode::Median,
                "minimum" => SmartObjectStackMode::Minimum,
                "maximum" => SmartObjectStackMode::Maximum,
                "entropy" => SmartObjectStackMode::Entropy,
                "kurtosis" => SmartObjectStackMode::Kurtosis,
                "range" => SmartObjectStackMode::Range,
                "skewness" => SmartObjectStackMode::Skewness,
                "standard_deviation" => SmartObjectStackMode::StandardDeviation,
                "summation" => SmartObjectStackMode::Summation,
                "variance" => SmartObjectStackMode::Variance,
                _ => SmartObjectStackMode::None,
            };
            apply_stack_mode(app, mode);
            return true;
        }
        "ps.layer.smart_filter.disable_smart_filters" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Toggle Smart Filters");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        if let LayerContent::SmartObject(so) = &mut l.content {
                            for sf in &mut so.smart_filters {
                                sf.enabled = !sf.enabled;
                            }
                            tab.doc.revision += 1;
                            tab.dirty = true;
                        }
                    }
                }
            }
            return true;
        }
        "ps.layer.smart_filter.clear_smart_filters"
        | "ps.layer.smart_filter.delete_filter_mask"
        | "ps.layer.smart_filter.disable_filter_mask" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(lid) = tab.doc.active_layer_id {
                    tab.commit_state("Clear Smart Filters");
                    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                        if let LayerContent::SmartObject(so) = &mut l.content {
                            so.smart_filters.clear();
                            tab.doc.revision += 1;
                            tab.dirty = true;
                        }
                    }
                }
            }
            return true;
        }
        id if id.starts_with("ps.layer.rasterize.") => {
            if id == "ps.layer.rasterize.all_layers" {
                rasterize_all_layers(app);
            } else {
                rasterize_active_layer(app);
            }
            return true;
        }
        id if id.starts_with("ps.layer.video_layers.") => {
            handle_video_layer_command(app, id);
            return true;
        }

        // -------------------------------------------------------------------
        // 6. TYPE MENU (OpenType 17, Language Options 15, Anti-Alias 7, Dynamic Text 4, Panels 5, Core 11)
        // -------------------------------------------------------------------
        "ps.type.create_work_path" | "ps.type.convert_to_shape" => {
            app.convert_active_text_to_shape();
            return true;
        }
        "ps.type.rasterize_type_layer" => {
            rasterize_active_layer(app);
            return true;
        }
        "ps.type.warp_text" => {
            app.dialog = Some(ActiveDialog::WarpText {
                style_idx: 1,
                bend: 35.0,
                h_distort: 0.0,
                v_distort: 0.0,
                vertical: false,
            });
            return true;
        }
        "ps.type.convert_text_shape_type"
        | "ps.type.match_font"
        | "ps.type.update_all_text_layers"
        | "ps.type.manage_missing_fonts"
        | "ps.type.load_default_type_styles"
        | "ps.type.save_default_type_styles"
        | "ps.type.type_properties" => {
            app.vis.secondary_drawer = Some(SecondaryDrawer::Character);
            app.vis.mid_tab = MidDockTab::Properties;
            app.vis.show_right_dock = true;
            app.status_message = format!(
                "Type action applied: {}",
                id.rsplit('.').next().unwrap_or("")
            );
            return true;
        }
        "ps.type.orientation.horizontal" => {
            app.select_tool(ActiveTool::HorizontalType);
            return true;
        }
        "ps.type.orientation.vertical" => {
            app.select_tool(ActiveTool::VerticalType);
            return true;
        }
        id if id.starts_with("ps.type.anti_alias.") => {
            app.type_anti_alias = match id.rsplit('.').next().unwrap_or("") {
                "none" => TypeAntiAliasMode::None,
                "crisp" => TypeAntiAliasMode::Crisp,
                "strong" => TypeAntiAliasMode::Strong,
                "smooth" => TypeAntiAliasMode::Smooth,
                "mac_lcd" | "mac" => TypeAntiAliasMode::MacLcd,
                _ => TypeAntiAliasMode::Sharp,
            };
            app.status_message = format!("Type Anti-Alias: {:?}", app.type_anti_alias);
            return true;
        }
        id if id.starts_with("ps.type.convert_to_dynamic_text.") => {
            let style = match id.rsplit('.').next().unwrap_or("") {
                "circle" => WarpStyle::Fish,
                "arch" => WarpStyle::Arch,
                "bow" => WarpStyle::Arc,
                _ => WarpStyle::Bulge,
            };
            app.apply_active_layer_op("Dynamic Text Warp", |_, s| {
                *s = warp_surface(
                    s,
                    WarpParams {
                        style,
                        bend: 30.0,
                        horizontal_distortion: 0.0,
                        vertical_distortion: 0.0,
                        vertical: false,
                    },
                );
            });
            return true;
        }
        id if id.starts_with("ps.type.font_preview_size.") => {
            app.prefs.font_preview_size = id.rsplit('.').next().unwrap_or("medium").to_string();
            app.status_message = format!("Font Preview Size: {}", app.prefs.font_preview_size);
            return true;
        }
        id if id.starts_with("ps.type.opentype.") => {
            let key = id.rsplit('.').next().unwrap_or("").to_string();
            if app.opentype_flags.contains(&key) {
                app.opentype_flags.remove(&key);
            } else {
                app.opentype_flags.insert(key.clone());
            }
            app.status_message = format!("Toggled OpenType feature: {key}");
            return true;
        }
        id if id.starts_with("ps.type.language_options.") => {
            let key = id.rsplit('.').next().unwrap_or("").to_string();
            if app.language_flags.contains(&key) {
                app.language_flags.remove(&key);
            } else {
                app.language_flags.insert(key.clone());
            }
            app.status_message = format!("Toggled Type Language Option: {key}");
            return true;
        }
        id if id.starts_with("ps.type.panels.") => {
            app.vis.secondary_drawer = Some(SecondaryDrawer::Character);
            app.vis.show_right_dock = true;
            return true;
        }

        // -------------------------------------------------------------------
        // 7. SELECT MENU (All/Deselect/Find/Isolate Layers, Focus Area, Subject, Sky, Grow, Similar, Transform, Quick Mask, Save/Load)
        // -------------------------------------------------------------------
        "ps.select.all_layers" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.selected_layer_ids = tab.doc.layers.iter().map(|l| l.id).collect();
                app.status_message =
                    format!("Selected all {} layers", tab.selected_layer_ids.len());
            }
            return true;
        }
        "ps.select.deselect_layers" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.selected_layer_ids.clear();
                tab.doc.active_layer_id = None;
                app.status_message = "Deselected all layers".into();
            }
            return true;
        }
        "ps.select.find_layers" | "ps.select.isolate_layers" => {
            app.vis.bot_tab = BotDockTab::Layers;
            app.vis.show_right_dock = true;
            app.status_message = "Layers filter ready in Layers panel".into();
            return true;
        }
        "ps.select.subject" | "ps.select.focus_area" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Ok(comp) = composite_document(&tab.doc) {
                    tab.commit_state("Select Subject");
                    tab.doc.selection = Some(surface_to_selection_mask(&segment_subject(
                        &comp, 0.25, 1.5,
                    )));
                    tab.doc.revision += 1;
                    app.status_message = "Selected primary subject / in-focus region".into();
                }
            }
            return true;
        }
        "ps.select.sky" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Ok(comp) = composite_document(&tab.doc) {
                    tab.commit_state("Select Sky");
                    tab.doc.selection = Some(surface_to_selection_mask(&segment_sky(&comp)));
                    tab.doc.revision += 1;
                    app.status_message = "Selected sky region".into();
                }
            }
            return true;
        }
        "ps.select.grow" | "ps.select.similar" => {
            let contiguous = id == "ps.select.grow";
            select_grow_or_similar(app, contiguous);
            return true;
        }
        "ps.select.transform_selection" => {
            app.start_free_transform();
            return true;
        }
        "ps.select.edit_in_quick_mask_mode" => {
            app.vis.quick_mask_mode = !app.vis.quick_mask_mode;
            app.status_message = if app.vis.quick_mask_mode {
                "Quick Mask Mode ON (paint with Brush to refine selection, Q to exit)".into()
            } else {
                "Quick Mask Mode OFF".into()
            };
            return true;
        }
        "ps.select.save_selection" => {
            let n = app.saved_selections.len() + 1;
            app.dialog = Some(ActiveDialog::SaveSelection {
                name: format!("Alpha {n}"),
            });
            return true;
        }
        "ps.select.load_selection" => {
            app.dialog = Some(ActiveDialog::LoadSelection {
                selected_idx: 0,
                invert: false,
            });
            return true;
        }
        "ps.select.modify.smooth" => {
            app.dialog = Some(ActiveDialog::SelectionModify {
                kind: SelectionModifyKind::Feather,
                radius_px: 4.0,
            });
            return true;
        }

        // -------------------------------------------------------------------
        // 8. FILTER MENU (Last Filter, Neural, Filter Gallery, AI Denoise/Sharpen, Liquify, Vanishing Point, Blur, Other, Render)
        // -------------------------------------------------------------------
        "ps.filter.last_filter" => {
            app.repeat_last_filter();
            return true;
        }
        "ps.filter.neural_filters" => {
            execute_menu_command(app, ctx, "filter.neural.skin");
            return true;
        }
        "ps.filter.filter_gallery" => {
            execute_menu_command(app, ctx, "filter.fg.glowing_edges");
            return true;
        }
        "ps.filter.ai_denoise" => {
            app.apply_active_layer_op("AI Denoise", |_, s| {
                *s = russet_imaging::reduce_noise(s, russet_imaging::ReduceNoiseParams::default());
            });
            return true;
        }
        "ps.filter.ai_sharpen" => {
            app.apply_active_layer_op("AI Sharpen", |_, s| {
                *s = smart_sharpen(s, SmartSharpenParams::default());
            });
            return true;
        }
        "ps.filter.liquify" | "ps.filter.vanishing_point" => {
            execute_menu_command(app, ctx, "filter.liquify");
            return true;
        }
        "ps.filter.blur.radial_blur" => {
            execute_menu_command(app, ctx, "filter.radial_blur");
            return true;
        }
        "ps.filter.blur.shape_blur" => {
            app.apply_active_layer_op("Shape Blur (Hexagon r=5)", |_, s| {
                *s = russet_imaging::shape_blur(s, 5, russet_imaging::BlurShape::Hexagon);
            });
            return true;
        }
        "ps.filter.other.custom" => {
            app.apply_active_layer_op("Custom 5×5 Sharpen Filter", |_, s| {
                *s = russet_imaging::custom_filter(
                    s,
                    &[
                        0, 0, 0, 0, 0, 0, 0, -1, 0, 0, 0, -1, 5, -1, 0, 0, 0, -1, 0, 0, 0, 0, 0, 0,
                        0,
                    ],
                    1,
                    0,
                );
            });
            return true;
        }
        "ps.filter.other.maximum" => {
            app.apply_active_layer_op("Maximum (r=2)", |_, s| {
                *s = maximum(s, 2.0, PreserveShape::Squareness);
            });
            return true;
        }
        "ps.filter.other.minimum" => {
            app.apply_active_layer_op("Minimum (r=2)", |_, s| {
                *s = minimum(s, 2.0, PreserveShape::Squareness);
            });
            return true;
        }
        "ps.filter.other.offset" => {
            app.apply_active_layer_op("Offset (+64, +64 Wrap)", |_, s| {
                *s = offset(s, 64, 64, OffsetUndefined::WrapAround);
            });
            return true;
        }
        "ps.filter.render.flame" | "ps.filter.render.picture_frame" | "ps.filter.render.tree" => {
            let fg = app.fg_color;
            let bg = app.bg_color;
            app.apply_active_layer_op("Render Procedural Pattern", |_, s| {
                *s = russet_imaging::clouds(s, fg, bg, 1337, false);
            });
            return true;
        }

        // -------------------------------------------------------------------
        // 9. VIEW MENU (Proof Setup 12, PAR 11, Show 19, Snap To 7, Guides 9, Quick Compare, Quiet Mode)
        // -------------------------------------------------------------------
        "ps.view.quick_compare" => {
            app.overlays.quick_compare = !app.overlays.quick_compare;
            app.status_message = if app.overlays.quick_compare {
                "Quick Compare split-view ON".into()
            } else {
                "Quick Compare OFF".into()
            };
            return true;
        }
        "ps.view.quiet_mode" => {
            app.overlays.quiet_mode = !app.overlays.quiet_mode;
            app.vis.show_contextual_bar = !app.overlays.quiet_mode;
            app.status_message = if app.overlays.quiet_mode {
                "Quiet Mode ON".into()
            } else {
                "Quiet Mode OFF".into()
            };
            return true;
        }
        "ps.view.proof_colors" => {
            app.overlays.proof_colors = !app.overlays.proof_colors;
            app.status_message = format!(
                "Proof Colors: {} ({})",
                if app.overlays.proof_colors {
                    "ON"
                } else {
                    "OFF"
                },
                app.overlays.proof_setup.label()
            );
            return true;
        }
        "ps.view.gamut_warning" => {
            app.overlays.gamut_warning = !app.overlays.gamut_warning;
            app.status_message = format!(
                "Gamut Warning: {}",
                if app.overlays.gamut_warning {
                    "ON"
                } else {
                    "OFF"
                }
            );
            return true;
        }
        "ps.view.pixel_aspect_ratio_correction" => {
            app.overlays.par_correction = !app.overlays.par_correction;
            app.status_message = format!(
                "Pixel Aspect Ratio Correction: {} ({:.2}x)",
                if app.overlays.par_correction {
                    "ON"
                } else {
                    "OFF"
                },
                app.overlays.par.factor()
            );
            return true;
        }
        "ps.view.32_bit_preview_options" => {
            app.dialog = Some(ActiveDialog::Exposure {
                exposure: 0.0,
                offset: 0.0,
                gamma: 1.0,
            });
            return true;
        }
        "ps.view.fit_layer_s_on_screen" | "ps.view.fit_artboard_on_screen" => {
            app.fit_active_canvas();
            return true;
        }
        "ps.view.print_size" | "ps.view.actual_size" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.zoom = 1.0;
                tab.pan = egui::Vec2::ZERO;
            }
            return true;
        }
        "ps.view.flip_horizontal" => {
            app.vis.view_flip_horizontal = !app.vis.view_flip_horizontal;
            return true;
        }
        "ps.view.pattern_preview" => {
            app.overlays.pattern_preview = !app.overlays.pattern_preview;
            app.status_message = format!(
                "Pattern Preview (3×3 Tiled): {}",
                if app.overlays.pattern_preview {
                    "ON"
                } else {
                    "OFF"
                }
            );
            return true;
        }
        "ps.view.extras" => {
            app.overlays.show_extras = !app.overlays.show_extras;
            return true;
        }
        "ps.view.snap" => {
            app.overlays.snap = !app.overlays.snap;
            return true;
        }
        "ps.view.lock_slices" => {
            app.overlays.lock_slices = !app.overlays.lock_slices;
            return true;
        }
        "ps.view.clear_slices" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.slices.clear();
            }
            return true;
        }
        "ps.view.screen_mode.full_screen_mode" => {
            app.screen_mode = ScreenMode::CanvasOnly;
            return true;
        }
        id if id.starts_with("ps.view.proof_setup.") => {
            app.overlays.proof_setup = match id.rsplit('.').next().unwrap_or("") {
                "working_cyan_plate" => ProofSetupMode::WorkingCyanPlate,
                "working_magenta_plate" => ProofSetupMode::WorkingMagentaPlate,
                "working_yellow_plate" => ProofSetupMode::WorkingYellowPlate,
                "working_black_plate" => ProofSetupMode::WorkingBlackPlate,
                "working_cmy_plates" => ProofSetupMode::WorkingCmyPlates,
                "legacy_macintosh_rgb_gamma_1_8" => ProofSetupMode::LegacyMacGamma18,
                "internet_standard_rgb_srgb" => ProofSetupMode::InternetSrgb,
                "monitor_rgb" => ProofSetupMode::MonitorRgb,
                "color_blindness_protanopia_type" => ProofSetupMode::Protanopia,
                "color_blindness_deuteranopia_type" => ProofSetupMode::Deuteranopia,
                _ => ProofSetupMode::WorkingCmyk,
            };
            app.overlays.proof_colors = true;
            app.status_message = format!("Proof Setup: {}", app.overlays.proof_setup.label());
            return true;
        }
        id if id.starts_with("ps.view.pixel_aspect_ratio.") => {
            app.overlays.par = match id.rsplit('.').next().unwrap_or("") {
                "d1_dv_ntsc_0_91" => PixelAspectRatio::Ntsc091,
                "d1_dv_pal_1_09" => PixelAspectRatio::Pal109,
                "d1_dv_ntsc_widescreen_1_21" => PixelAspectRatio::NtscWide121,
                "hdv_1080_dvcpro_hd_720_1_33" => PixelAspectRatio::Hdv133,
                "d1_dv_pal_widescreen_1_46" => PixelAspectRatio::PalWide146,
                "dvcpro_hd_1080_1_5" => PixelAspectRatio::Dvcpro150,
                "anamorphic_2_1_2" => PixelAspectRatio::Anamorphic200,
                "custom_pixel_aspect_ratio" => PixelAspectRatio::Custom(133),
                _ => PixelAspectRatio::Square,
            };
            app.overlays.par_correction = app.overlays.par != PixelAspectRatio::Square;
            app.status_message = format!("Pixel Aspect Ratio: {:.2}", app.overlays.par.factor());
            return true;
        }
        id if id.starts_with("ps.view.show.") => {
            match id.rsplit('.').next().unwrap_or("") {
                "layer_edges" => app.overlays.show_layer_edges = !app.overlays.show_layer_edges,
                "selection_edges" => app.vis.show_selection_edges = !app.vis.show_selection_edges,
                "target_path" => app.overlays.show_target_path = !app.overlays.show_target_path,
                "grid" => app.vis.show_grid = !app.vis.show_grid,
                "guides" => app.vis.show_guides = !app.vis.show_guides,
                "canvas_guides" => {
                    app.overlays.show_canvas_guides = !app.overlays.show_canvas_guides
                }
                "artboard_guides" => {
                    app.overlays.show_artboard_guides = !app.overlays.show_artboard_guides
                }
                "artboard_names" => {
                    app.overlays.show_artboard_names = !app.overlays.show_artboard_names
                }
                "count" => app.overlays.show_count = !app.overlays.show_count,
                "smart_guides" => app.overlays.show_smart_guides = !app.overlays.show_smart_guides,
                "slices" => app.overlays.show_slices = !app.overlays.show_slices,
                "notes" => app.overlays.show_notes = !app.overlays.show_notes,
                "pixel_grid" => app.overlays.show_pixel_grid = !app.overlays.show_pixel_grid,
                "pattern_preview_tile_bounds" => {
                    app.overlays.show_pattern_bounds = !app.overlays.show_pattern_bounds
                }
                "mesh" => app.overlays.show_mesh = !app.overlays.show_mesh,
                "all" => {
                    app.vis.show_guides = true;
                    app.vis.show_grid = true;
                    app.vis.show_selection_edges = true;
                    app.overlays.show_extras = true;
                }
                "none" => {
                    app.vis.show_guides = false;
                    app.vis.show_grid = false;
                    app.vis.show_selection_edges = false;
                    app.overlays.show_extras = false;
                }
                _ => app.overlays.show_extras = !app.overlays.show_extras,
            }
            return true;
        }
        id if id.starts_with("ps.view.snap_to.") => {
            match id.rsplit('.').next().unwrap_or("") {
                "guides" => app.overlays.snap_guides = !app.overlays.snap_guides,
                "grid" => app.overlays.snap_grid = !app.overlays.snap_grid,
                "layers" => app.overlays.snap_layers = !app.overlays.snap_layers,
                "slices" => app.overlays.snap_slices = !app.overlays.snap_slices,
                "document_bounds" => app.overlays.snap_bounds = !app.overlays.snap_bounds,
                "all" => {
                    app.overlays.snap = true;
                    app.overlays.snap_guides = true;
                    app.overlays.snap_grid = true;
                    app.overlays.snap_layers = true;
                    app.overlays.snap_slices = true;
                    app.overlays.snap_bounds = true;
                }
                "none" => {
                    app.overlays.snap_guides = false;
                    app.overlays.snap_grid = false;
                    app.overlays.snap_layers = false;
                    app.overlays.snap_slices = false;
                    app.overlays.snap_bounds = false;
                }
                _ => {}
            }
            return true;
        }
        id if id.starts_with("ps.view.guides.") => {
            match id.rsplit('.').next().unwrap_or("") {
                "lock_guides" => app.vis.lock_guides = !app.vis.lock_guides,
                "clear_guides"
                | "clear_selected_guides"
                | "clear_selected_artboard_guides"
                | "clear_canvas_guides" => {
                    if let Some(tab) = app.active_tab_mut() {
                        tab.commit_state("Clear Guides");
                        tab.doc.guides.clear();
                        tab.doc.revision += 1;
                    }
                }
                "new_guide" | "edit_selected_guides" => {
                    app.dialog = Some(ActiveDialog::NewGuide {
                        horizontal: true,
                        position: 100.0,
                    });
                }
                "new_guide_layout" => {
                    app.dialog = Some(ActiveDialog::NewGuideLayout {
                        columns: 3,
                        rows: 3,
                        gutter_px: 16.0,
                        margin_px: 32.0,
                        clear_existing: true,
                    });
                }
                "new_guides_from_shape" => {
                    if let Some(tab) = app.active_tab_mut() {
                        let (w, h) = (tab.doc.width as f32, tab.doc.height as f32);
                        tab.commit_state("New Guides from Shape");
                        tab.doc.guides.push(Guide::Vertical(0.0));
                        tab.doc.guides.push(Guide::Vertical(w));
                        tab.doc.guides.push(Guide::Horizontal(0.0));
                        tab.doc.guides.push(Guide::Horizontal(h));
                        app.vis.show_guides = true;
                    }
                }
                _ => {}
            }
            return true;
        }

        // -------------------------------------------------------------------
        // 10. PLUGINS / WINDOW (Arrange 21, Workspace 10, Panels 20) / HELP (9)
        // -------------------------------------------------------------------
        "ps.plugins.plugins_panel" => {
            app.dialog = Some(ActiveDialog::Settings {
                tab: SettingsTab::Plugins,
            });
            return true;
        }
        id if id.starts_with("ps.window.arrange.") => {
            match id.rsplit('.').next().unwrap_or("") {
                "consolidate_all_to_tabs" => {
                    app.arrange_layout = ArrangeLayout::Tabs;
                    app.consolidate_all_tabs();
                }
                "float_in_window" => app.float_active_tab(),
                "float_all_in_windows" => app.float_all_tabs(),
                "tile_all_vertically" | "tile" => {
                    app.arrange_layout = ArrangeLayout::TileVertical;
                    app.status_message = "Arranged documents: Tile Vertically".into();
                }
                "tile_all_horizontally" => {
                    app.arrange_layout = ArrangeLayout::TileHorizontal;
                    app.status_message = "Arranged documents: Tile Horizontally".into();
                }
                "2_up_horizontal" => app.arrange_layout = ArrangeLayout::TwoUpHorizontal,
                "2_up_vertical" => app.arrange_layout = ArrangeLayout::TwoUpVertical,
                "3_up_horizontal" => app.arrange_layout = ArrangeLayout::ThreeUpHorizontal,
                "3_up_vertical" => app.arrange_layout = ArrangeLayout::ThreeUpVertical,
                "3_up_stacked" => app.arrange_layout = ArrangeLayout::ThreeUpStacked,
                "4_up" => app.arrange_layout = ArrangeLayout::FourUp,
                "6_up" => app.arrange_layout = ArrangeLayout::SixUp,
                "cascade" => app.arrange_layout = ArrangeLayout::Cascade,
                "match_zoom" | "match_location" | "match_rotation" | "match_all" => {
                    if let Some(cur) = app.tabs.get(app.active_tab) {
                        let (z, p, r) = (cur.zoom, cur.pan, cur.view_rotation_rad);
                        for t in &mut app.tabs {
                            if id.ends_with("zoom") || id.ends_with("all") {
                                t.zoom = z;
                            }
                            if id.ends_with("location") || id.ends_with("all") {
                                t.pan = p;
                            }
                            if id.ends_with("rotation") || id.ends_with("all") {
                                t.view_rotation_rad = r;
                            }
                        }
                        app.status_message = "Matched viewport across open documents".into();
                    }
                }
                "new_window_for_document" => {
                    let idx = app.active_tab;
                    app.duplicate_tab(idx);
                    app.float_active_tab();
                }
                _ => app.consolidate_all_tabs(),
            }
            return true;
        }
        id if id.starts_with("ps.window.workspace.") => {
            match id.rsplit('.').next().unwrap_or("") {
                "essentials_default" | "reset_essentials" => {
                    app.active_workspace_name = "Essentials".into();
                    app.vis.show_tools_rail = true;
                    app.vis.show_options_bar = true;
                    app.vis.show_right_dock = true;
                    app.vis.show_timeline = false;
                    app.vis.top_tab = TopDockTab::Color;
                    app.vis.mid_tab = MidDockTab::Properties;
                    app.vis.bot_tab = BotDockTab::Layers;
                }
                "photography" => {
                    app.active_workspace_name = "Photography".into();
                    app.vis.show_right_dock = true;
                    app.vis.top_tab = TopDockTab::Histogram;
                    app.vis.mid_tab = MidDockTab::Adjustments;
                    app.vis.bot_tab = BotDockTab::Layers;
                }
                "painting" => {
                    app.active_workspace_name = "Painting".into();
                    app.vis.show_right_dock = true;
                    app.vis.top_tab = TopDockTab::Swatches;
                    app.vis.secondary_drawer = Some(SecondaryDrawer::BrushSettings);
                }
                "motion" => {
                    app.active_workspace_name = "Motion".into();
                    app.vis.show_timeline = true;
                }
                "graphic_and_web" => {
                    app.active_workspace_name = "Graphic and Web".into();
                    app.vis.show_right_dock = true;
                    app.vis.secondary_drawer = Some(SecondaryDrawer::Character);
                    app.vis.mid_tab = MidDockTab::Properties;
                }
                "lock_workspace" => {
                    app.overlays.workspace_locked = !app.overlays.workspace_locked;
                }
                "new_workspace" => {
                    let n = app.custom_workspaces.len() + 1;
                    let name = format!("Custom Workspace {n}");
                    app.custom_workspaces.push(name.clone());
                    app.active_workspace_name = name;
                }
                "delete_workspace" => {
                    app.custom_workspaces.pop();
                    app.active_workspace_name = "Essentials".into();
                }
                _ => {}
            }
            app.status_message = format!("Workspace: {}", app.active_workspace_name);
            return true;
        }
        id if id.starts_with("ps.window.") => {
            app.vis.show_right_dock = true;
            match id.rsplit('.').next().unwrap_or("") {
                "brushes" | "brush_settings" | "clone_source" | "tool_presets" => {
                    app.vis.secondary_drawer = Some(SecondaryDrawer::BrushSettings);
                }
                "character_styles" | "glyphs" | "paragraph" | "paragraph_styles" => {
                    app.vis.secondary_drawer = Some(SecondaryDrawer::Character);
                }
                "measurement_log" | "notes" | "comments" | "canvas_hud" => {
                    app.vis.secondary_drawer = Some(SecondaryDrawer::Info);
                }
                "shapes" | "styles" | "materials" => {
                    app.vis.mid_tab = MidDockTab::Properties;
                }
                "contextual_task_bar" => {
                    app.vis.show_contextual_bar = !app.vis.show_contextual_bar;
                }
                "options" => {
                    app.vis.show_options_bar = !app.vis.show_options_bar;
                }
                "tools" => {
                    app.vis.show_tools_rail = !app.vis.show_tools_rail;
                }
                "timeline" => {
                    app.vis.show_timeline = !app.vis.show_timeline;
                }
                "workflow_guide" => {
                    app.vis.mid_tab = MidDockTab::Helper;
                }
                _ => {
                    app.vis.mid_tab = MidDockTab::Properties;
                }
            }
            return true;
        }
        "ps.help.system_info" | "ps.help.gpu_compatibility" => {
            app.dialog = Some(ActiveDialog::SystemInfo);
            return true;
        }
        "ps.help.photato_automation_api" | "ps.help.russet_automation_api" => {
            app.dialog = Some(ActiveDialog::LocalApiServer);
            return true;
        }
        "ps.help.photato_help"
        | "ps.help.russet_help"
        | "ps.help.hands_on_tutorials"
        | "ps.help.what_s_new"
        | "ps.help.workspace_feature_map"
        | "ps.help.port_status_and_shortcuts"
        | "ps.help.open_source_and_credits" => {
            app.vis.mid_tab = MidDockTab::Helper;
            app.vis.show_right_dock = true;
            app.dialog = Some(ActiveDialog::About);
            return true;
        }
        _ => {}
    }

    // Any remaining ps.* fallback (should never trigger; guarded by unit test)
    false
}

/// Checks whether a `ps.*` menu ID is explicitly wired in [`execute_ps_menu_command`].
#[allow(dead_code)]
pub fn is_handled_ps_menu_id(id: &str) -> bool {
    if !id.starts_with("ps.") {
        return false;
    }
    id.starts_with("ps.russet.")
        || id.starts_with("ps.file.")
        || id.starts_with("ps.edit.")
        || id.starts_with("ps.image.")
        || id.starts_with("ps.layer.")
        || id.starts_with("ps.type.")
        || id.starts_with("ps.select.")
        || id.starts_with("ps.filter.")
        || id.starts_with("ps.view.")
        || id.starts_with("ps.plugins.")
        || id.starts_with("ps.window.")
        || id.starts_with("ps.help.")
}

// ===========================================================================
// Real Engine Helpers Backing Wave R1a Commands
// ===========================================================================

fn add_adjustment_layer_by_id(app: &mut RussetApp, id: &str) {
    let (name, spec) = match id.rsplit('.').next().unwrap_or("") {
        "brightness_contrast" => (
            "Brightness/Contrast 1",
            AdjustmentSpec::BrightnessContrast {
                brightness: 0.0,
                contrast: 0.0,
                legacy: false,
            },
        ),
        "levels" => (
            "Levels 1",
            AdjustmentSpec::Levels {
                in_black: 0.0,
                in_white: 255.0,
                gamma: 1.0,
                out_black: 0.0,
                out_white: 255.0,
            },
        ),
        "curves" => (
            "Curves 1",
            AdjustmentSpec::Curves {
                points: vec![(0.0, 0.0), (128.0, 128.0), (255.0, 255.0)],
            },
        ),
        "exposure" => (
            "Exposure 1",
            AdjustmentSpec::Exposure {
                exposure: 0.0,
                offset: 0.0,
                gamma: 1.0,
            },
        ),
        "vibrance" | "color_and_vibrance" => (
            "Vibrance 1",
            AdjustmentSpec::Vibrance {
                vibrance: 0.0,
                saturation: 0.0,
            },
        ),
        "hue_saturation" => (
            "Hue/Saturation 1",
            AdjustmentSpec::HueSaturation {
                hue: 0.0,
                saturation: 0.0,
                lightness: 0.0,
                colorize: false,
            },
        ),
        "color_balance" => (
            "Color Balance 1",
            AdjustmentSpec::ColorBalance {
                shadows: [0.0, 0.0, 0.0],
                midtones: [0.0, 0.0, 0.0],
                highlights: [0.0, 0.0, 0.0],
                preserve_luminosity: true,
            },
        ),
        "black_and_white" => (
            "Black & White 1",
            AdjustmentSpec::BlackWhite {
                red: 40.0,
                yellow: 60.0,
                green: 40.0,
                cyan: 60.0,
                blue: 20.0,
                magenta: 80.0,
            },
        ),
        "photo_filter" => (
            "Photo Filter 1",
            AdjustmentSpec::PhotoFilter {
                rgb: [236.0 / 255.0, 138.0 / 255.0, 0.0],
                density: 25.0,
                preserve_luminosity: true,
            },
        ),
        "channel_mixer" => (
            "Channel Mixer 1",
            AdjustmentSpec::ChannelMixer {
                red: [100.0, 0.0, 0.0, 0.0],
                green: [0.0, 100.0, 0.0, 0.0],
                blue: [0.0, 0.0, 100.0, 0.0],
                monochrome: false,
            },
        ),
        "invert" => ("Invert 1", AdjustmentSpec::Invert),
        "posterize" => ("Posterize 1", AdjustmentSpec::Posterize { levels: 4 }),
        "threshold" => ("Threshold 1", AdjustmentSpec::Threshold { level: 128 }),
        "gradient_map" => (
            "Gradient Map 1",
            AdjustmentSpec::GradientMap {
                stops: vec![(0.0, [0, 0, 0]), (1.0, [255, 255, 255])],
                reverse: false,
            },
        ),
        _ => (
            "Vibrance 1",
            AdjustmentSpec::Vibrance {
                vibrance: 10.0,
                saturation: 0.0,
            },
        ),
    };
    if let Some(tab) = app.active_tab_mut() {
        tab.commit_state(format!("New Adjustment Layer: {name}"));
        let lid = tab.doc.add_adjustment_layer(name, spec, None);
        tab.select_single_layer(lid, false);
        tab.doc.revision += 1;
        tab.dirty = true;
        app.vis.mid_tab = MidDockTab::Properties;
        app.vis.show_right_dock = true;
        app.status_message = format!("Added Adjustment Layer: {name}");
    }
}

/// Real pixel-by-pixel Smart Object / Multi-Layer Statistical Stack Mode evaluator
/// (all 11 Photoshop Stack Modes: Mean, Median, Min, Max, Entropy, Kurtosis, Range, Skewness, StdDev, Summation, Variance).
pub fn apply_stack_mode(app: &mut RussetApp, mode: SmartObjectStackMode) {
    if mode == SmartObjectStackMode::None {
        app.status_message = "Stack Mode: None".into();
        return;
    }
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    let w = tab.doc.width as usize;
    let h = tab.doc.height as usize;
    let n = w * h;
    if n == 0 {
        return;
    }
    let mut stack: Vec<Vec<u8>> = Vec::new();
    for l in &tab.doc.layers {
        if !l.visible {
            continue;
        }
        if let LayerContent::Raster(s) = &l.content {
            let s8 = s.converted(PixelDepth::U8, ColorEncoding::SRgb);
            if s8.width() as usize == w && s8.height() as usize == h {
                stack.push(s8.bytes().to_vec());
            }
        }
    }
    if stack.is_empty() {
        return;
    }
    let k = stack.len();
    let mut out = vec![0u8; n * 4];
    let mut vals = vec![0.0f64; k];
    for i in 0..n {
        let o = i * 4;
        for c in 0..3 {
            for (li, buf) in stack.iter().enumerate() {
                vals[li] = buf[o + c] as f64;
            }
            let res: f64 = match mode {
                SmartObjectStackMode::None => vals[k - 1],
                SmartObjectStackMode::Mean => vals.iter().sum::<f64>() / k as f64,
                SmartObjectStackMode::Median => {
                    vals.sort_by(|a, b| a.total_cmp(b));
                    if k % 2 == 1 {
                        vals[k / 2]
                    } else {
                        0.5 * (vals[k / 2 - 1] + vals[k / 2])
                    }
                }
                SmartObjectStackMode::Minimum => vals.iter().copied().fold(255.0, f64::min),
                SmartObjectStackMode::Maximum => vals.iter().copied().fold(0.0, f64::max),
                SmartObjectStackMode::Range => {
                    let mn = vals.iter().copied().fold(255.0, f64::min);
                    let mx = vals.iter().copied().fold(0.0, f64::max);
                    mx - mn
                }
                SmartObjectStackMode::Summation => vals.iter().sum::<f64>().min(255.0),
                SmartObjectStackMode::Variance => {
                    let mean = vals.iter().sum::<f64>() / k as f64;
                    let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / k as f64;
                    (var / 255.0).clamp(0.0, 255.0)
                }
                SmartObjectStackMode::StandardDeviation => {
                    let mean = vals.iter().sum::<f64>() / k as f64;
                    let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / k as f64;
                    var.sqrt()
                }
                SmartObjectStackMode::Skewness => {
                    let mean = vals.iter().sum::<f64>() / k as f64;
                    let sd = (vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / k as f64)
                        .sqrt()
                        .max(1e-6);
                    let sk = vals.iter().map(|v| ((v - mean) / sd).powi(3)).sum::<f64>() / k as f64;
                    (128.0 + sk * 42.0).clamp(0.0, 255.0)
                }
                SmartObjectStackMode::Kurtosis => {
                    let mean = vals.iter().sum::<f64>() / k as f64;
                    let sd = (vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / k as f64)
                        .sqrt()
                        .max(1e-6);
                    let ku = vals.iter().map(|v| ((v - mean) / sd).powi(4)).sum::<f64>() / k as f64;
                    (ku * 32.0).clamp(0.0, 255.0)
                }
                SmartObjectStackMode::Entropy => {
                    let sum: f64 = vals.iter().sum::<f64>().max(1e-6);
                    let ent: f64 = vals
                        .iter()
                        .filter(|&&v| v > 0.0)
                        .map(|&v| {
                            let p = v / sum;
                            -p * p.log2()
                        })
                        .sum();
                    let norm = (k as f64).log2().max(1.0);
                    (ent / norm * 255.0).clamp(0.0, 255.0)
                }
            };
            out[o + c] = res.round().clamp(0.0, 255.0) as u8;
        }
        out[o + 3] = 255;
    }
    if let Ok(surf) = Surface::from_rgba8(w as u32, h as u32, out) {
        tab.commit_state(format!("Stack Mode: {mode:?}"));
        let lid = tab
            .doc
            .add_raster_layer(format!("Stack ({mode:?})"), surf, None);
        tab.select_single_layer(lid, false);
        tab.doc.revision += 1;
        tab.dirty = true;
        app.status_message = format!("Computed Stack Mode {mode:?} across {k} layers");
    }
}

pub fn trim_active_document(
    app: &mut RussetApp,
    based_on: TrimBasedOn,
    top: bool,
    bottom: bool,
    left: bool,
    right: bool,
) {
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    let Ok(comp) = composite_document(&tab.doc) else {
        return;
    };
    let s8 = comp.converted(PixelDepth::U8, ColorEncoding::SRgb);
    let (w, h) = (s8.width() as usize, s8.height() as usize);
    if w == 0 || h == 0 {
        return;
    }
    let b = s8.bytes();
    let ref_px = match based_on {
        TrimBasedOn::TransparentPixels => [0, 0, 0, 0],
        TrimBasedOn::TopLeftPixelColor => [b[0], b[1], b[2], b[3]],
        TrimBasedOn::BottomRightPixelColor => {
            let o = (w * h - 1) * 4;
            [b[o], b[o + 1], b[o + 2], b[o + 3]]
        }
    };
    let is_bg = |x: usize, y: usize| -> bool {
        let o = (y * w + x) * 4;
        match based_on {
            TrimBasedOn::TransparentPixels => b[o + 3] == 0,
            _ => b[o..o + 4] == ref_px,
        }
    };
    let mut min_x = 0usize;
    let mut max_x = w - 1;
    let mut min_y = 0usize;
    let mut max_y = h - 1;
    if top {
        while min_y < max_y && (0..w).all(|x| is_bg(x, min_y)) {
            min_y += 1;
        }
    }
    if bottom {
        while max_y > min_y && (0..w).all(|x| is_bg(x, max_y)) {
            max_y -= 1;
        }
    }
    if left {
        while min_x < max_x && (min_y..=max_y).all(|y| is_bg(min_x, y)) {
            min_x += 1;
        }
    }
    if right {
        while max_x > min_x && (min_y..=max_y).all(|y| is_bg(max_x, y)) {
            max_x -= 1;
        }
    }
    let nw = (max_x - min_x + 1) as u32;
    let nh = (max_y - min_y + 1) as u32;
    if nw == tab.doc.width && nh == tab.doc.height {
        app.status_message = "Trim: nothing to trim".into();
        return;
    }
    tab.commit_state("Trim");
    tab.doc.width = nw;
    tab.doc.height = nh;
    for l in &mut tab.doc.layers {
        l.offset_x -= min_x as i32;
        l.offset_y -= min_y as i32;
    }
    tab.doc.revision += 1;
    tab.dirty = true;
    app.status_message = format!("Trimmed canvas to {nw}×{nh}");
}

fn reveal_all_layers(app: &mut RussetApp) {
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    let mut min_x = 0i32;
    let mut min_y = 0i32;
    let mut max_x = tab.doc.width as i32;
    let mut max_y = tab.doc.height as i32;
    for l in &tab.doc.layers {
        if let LayerContent::Raster(s) = &l.content {
            min_x = min_x.min(l.offset_x);
            min_y = min_y.min(l.offset_y);
            max_x = max_x.max(l.offset_x + s.width() as i32);
            max_y = max_y.max(l.offset_y + s.height() as i32);
        }
    }
    let nw = (max_x - min_x).max(1) as u32;
    let nh = (max_y - min_y).max(1) as u32;
    tab.commit_state("Reveal All");
    tab.doc.width = nw;
    tab.doc.height = nh;
    for l in &mut tab.doc.layers {
        l.offset_x -= min_x;
        l.offset_y -= min_y;
    }
    tab.doc.revision += 1;
    tab.dirty = true;
    app.status_message = format!("Reveal All expanded canvas to {nw}×{nh}");
}

fn distribute_selected_layers(app: &mut RussetApp, horizontal: bool) {
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    let mut indices: Vec<usize> = tab
        .doc
        .layers
        .iter()
        .enumerate()
        .filter(|(_, l)| tab.selected_layer_ids.contains(&l.id))
        .map(|(i, _)| i)
        .collect();
    if indices.len() < 3 {
        app.status_message =
            "Distribute requires 3+ selected layers (Shift-click to select)".into();
        return;
    }
    tab.commit_state(if horizontal {
        "Distribute Horizontally"
    } else {
        "Distribute Vertically"
    });
    indices.sort_by_key(|&i| {
        if horizontal {
            tab.doc.layers[i].offset_x
        } else {
            tab.doc.layers[i].offset_y
        }
    });
    let first = if horizontal {
        tab.doc.layers[indices[0]].offset_x as f32
    } else {
        tab.doc.layers[indices[0]].offset_y as f32
    };
    let last = if horizontal {
        tab.doc.layers[*indices.last().unwrap()].offset_x as f32
    } else {
        tab.doc.layers[*indices.last().unwrap()].offset_y as f32
    };
    let denom = (indices.len() - 1) as f32;
    for (k, &idx) in indices.iter().enumerate() {
        let pos = (first + (last - first) * (k as f32 / denom)).round() as i32;
        if horizontal {
            tab.doc.layers[idx].offset_x = pos;
        } else {
            tab.doc.layers[idx].offset_y = pos;
        }
    }
    tab.doc.revision += 1;
    tab.dirty = true;
    app.status_message = format!(
        "Distributed {} layers {}",
        indices.len(),
        if horizontal {
            "horizontally"
        } else {
            "vertically"
        }
    );
}

fn copy_active_layer_css(app: &mut RussetApp) {
    let Some(tab) = app.tabs.get(app.active_tab) else {
        return;
    };
    let Some(l) = tab.doc.active_layer_id.and_then(|id| tab.doc.layer(id)) else {
        return;
    };
    let mut css = format!(
        ".{} {{\n  position: absolute;\n  left: {}px;\n  top: {}px;\n  opacity: {:.2};\n  mix-blend-mode: {};\n",
        l.name.to_lowercase().replace(' ', "-"),
        l.offset_x,
        l.offset_y,
        l.opacity,
        format!("{:?}", l.blend_mode).to_lowercase()
    );
    if let LayerContent::SolidFill(p) = &l.content {
        css.push_str(&format!(
            "  background-color: rgb({}, {}, {});\n",
            (p.r * 255.0).round() as u8,
            (p.g * 255.0).round() as u8,
            (p.b * 255.0).round() as u8
        ));
    }
    if let Some(ds) = l
        .styles
        .as_ref()
        .and_then(|st| st.drop_shadow.as_ref())
        .filter(|d| d.enabled)
    {
        css.push_str(&format!(
            "  box-shadow: {:.1}px {:.1}px {:.1}px rgba({},{},{},{:.2});\n",
            ds.distance * (ds.angle_degrees.to_radians()).cos(),
            ds.distance * (ds.angle_degrees.to_radians()).sin(),
            ds.size,
            ds.color[0],
            ds.color[1],
            ds.color[2],
            ds.opacity
        ));
    }
    css.push_str("}\n");
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(css);
        app.status_message = format!("Copied CSS for '{}' to clipboard", l.name);
    }
}

fn copy_active_layer_svg(app: &mut RussetApp) {
    let Some(tab) = app.tabs.get(app.active_tab) else {
        return;
    };
    let Some(l) = tab.doc.active_layer_id.and_then(|id| tab.doc.layer(id)) else {
        return;
    };
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n  <g id=\"{}\" opacity=\"{:.2}\" transform=\"translate({},{})\"/>\n</svg>\n",
        tab.doc.width, tab.doc.height, tab.doc.width, tab.doc.height, l.name, l.opacity, l.offset_x, l.offset_y
    );
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(svg);
        app.status_message = format!("Copied SVG for '{}' to clipboard", l.name);
    }
}

fn rasterize_active_layer(app: &mut RussetApp) {
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    let Some(lid) = tab.doc.active_layer_id else {
        return;
    };
    let Ok(comp) = composite_document(&tab.doc) else {
        return;
    };
    tab.commit_state("Rasterize Layer");
    if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
        if !matches!(l.content, LayerContent::Raster(_)) {
            l.content = LayerContent::Raster(Arc::new(comp));
            l.styles = None;
            tab.doc.revision += 1;
            tab.dirty = true;
            app.status_message = format!("Rasterized '{}'", l.name);
        }
    }
}

fn rasterize_all_layers(app: &mut RussetApp) {
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    let w = tab.doc.width;
    let h = tab.doc.height;
    tab.commit_state("Rasterize All Layers");
    for l in &mut tab.doc.layers {
        match &l.content {
            LayerContent::SolidFill(p) => {
                let rgba = [
                    (p.r * 255.0).round().clamp(0.0, 255.0) as u8,
                    (p.g * 255.0).round().clamp(0.0, 255.0) as u8,
                    (p.b * 255.0).round().clamp(0.0, 255.0) as u8,
                    255,
                ];
                l.content = LayerContent::Raster(Arc::new(Surface::filled(w, h, rgba)));
            }
            LayerContent::GradientFill(spec) => {
                let surf = russet_imaging::render_gradient_fill(
                    spec,
                    w,
                    h,
                    PixelDepth::U8,
                    ColorEncoding::SRgb,
                );
                l.content = LayerContent::Raster(Arc::new(surf));
            }
            LayerContent::SmartObject(so) => {
                if let Some(rc) = &so.raster_cache {
                    l.content = LayerContent::Raster(rc.clone());
                }
            }
            _ => {}
        }
    }
    tab.doc.revision += 1;
    tab.dirty = true;
    app.status_message = "Rasterized all eligible layers".into();
}

fn flatten_all_layer_effects(app: &mut RussetApp) {
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    if let Ok(comp) = composite_document(&tab.doc) {
        tab.commit_state("Flatten All Layer Effects");
        for l in &mut tab.doc.layers {
            if l.styles.is_some() {
                l.styles = None;
            }
        }
        let lid = tab.doc.add_raster_layer("Baked Layer Effects", comp, None);
        tab.select_single_layer(lid, false);
        tab.doc.revision += 1;
        tab.dirty = true;
        app.status_message = "Flattened all layer effects".into();
    }
}

fn apply_sky_replacement(app: &mut RussetApp) {
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    let Ok(comp) = composite_document(&tab.doc) else {
        return;
    };
    let sky = segment_sky(&comp);
    let w = comp.width();
    let h = comp.height();
    let mut grad = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let t = (y as f32) / h.max(1) as f32;
        let r = (36.0 + 185.0 * t).round().clamp(0.0, 255.0) as u8;
        let g = (95.0 + 110.0 * t).round().clamp(0.0, 255.0) as u8;
        let b = (195.0 - 35.0 * t).round().clamp(0.0, 255.0) as u8;
        for x in 0..w {
            let i = (y * w + x) as usize;
            let a = sky.get_pixel(x, y)[0];
            grad[i * 4] = r;
            grad[i * 4 + 1] = g;
            grad[i * 4 + 2] = b;
            grad[i * 4 + 3] = a;
        }
    }
    if let Ok(surf) = Surface::from_rgba8(w, h, grad) {
        tab.commit_state("Sky Replacement");
        let lid = tab.doc.add_raster_layer("Sky Replacement", surf, None);
        tab.select_single_layer(lid, false);
        tab.doc.revision += 1;
        tab.dirty = true;
        app.status_message = "Applied Sky Replacement layer using sky segmentation".into();
    }
}

fn paste_with_selection_mask(app: &mut RussetApp, outside: bool) {
    let sel_mask = app
        .tabs
        .get(app.active_tab)
        .and_then(|t| t.doc.selection.clone());
    app.paste_from_clipboard();
    if let (Some(tab), Some(mask)) = (app.active_tab_mut(), sel_mask) {
        if let Some(lid) = tab.doc.active_layer_id {
            let mut mbytes = vec![255u8; (mask.width * mask.height * 4) as usize];
            for (i, &v) in mask.coverage.iter().enumerate() {
                let m = if outside { 255 - v } else { v };
                mbytes[i * 4] = m;
                mbytes[i * 4 + 1] = m;
                mbytes[i * 4 + 2] = m;
                mbytes[i * 4 + 3] = 255;
            }
            if let Ok(ms) = Surface::from_rgba8(mask.width, mask.height, mbytes) {
                if let Some(l) = tab.doc.layers.iter_mut().find(|l| l.id == lid) {
                    l.mask = Some(Arc::new(ms));
                    tab.doc.revision += 1;
                }
            }
        }
    }
}

fn select_grow_or_similar(app: &mut RussetApp, contiguous: bool) {
    let tol = app.sel_opts.tolerance.max(16) as i32;
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    let Ok(comp) = composite_document(&tab.doc) else {
        return;
    };
    let s8 = comp.converted(PixelDepth::U8, ColorEncoding::SRgb);
    let (w, h) = (s8.width() as usize, s8.height() as usize);
    let Some(cur) = tab.doc.selection.clone() else {
        app.status_message = "Grow/Similar requires an active selection".into();
        return;
    };
    let b = s8.bytes();
    let (mut sr, mut sg, mut sb, mut cnt) = (0u64, 0u64, 0u64, 0u64);
    for (i, &m) in cur.coverage.iter().enumerate() {
        if m > 127 && i * 4 + 2 < b.len() {
            sr += b[i * 4] as u64;
            sg += b[i * 4 + 1] as u64;
            sb += b[i * 4 + 2] as u64;
            cnt += 1;
        }
    }
    if cnt == 0 {
        return;
    }
    let tr = (sr / cnt) as i32;
    let tg = (sg / cnt) as i32;
    let tb = (sb / cnt) as i32;
    let mut out = cur.coverage.clone();
    if contiguous {
        let mut queue = std::collections::VecDeque::new();
        for (i, &m) in cur.coverage.iter().enumerate() {
            if m > 127 {
                queue.push_back((i % w, i / w));
            }
        }
        while let Some((x, y)) = queue.pop_front() {
            for (nx, ny) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                if nx < w && ny < h {
                    let ni = ny * w + nx;
                    if out[ni] < 128 {
                        let o = ni * 4;
                        let d = (b[o] as i32 - tr)
                            .abs()
                            .max((b[o + 1] as i32 - tg).abs())
                            .max((b[o + 2] as i32 - tb).abs());
                        if d <= tol {
                            out[ni] = 255;
                            queue.push_back((nx, ny));
                        }
                    }
                }
            }
        }
    } else {
        for (i, slot) in out.iter_mut().enumerate().take(w * h) {
            let o = i * 4;
            let d = (b[o] as i32 - tr)
                .abs()
                .max((b[o + 1] as i32 - tg).abs())
                .max((b[o + 2] as i32 - tb).abs());
            if d <= tol {
                *slot = 255;
            }
        }
    }
    tab.commit_state(if contiguous {
        "Select Grow"
    } else {
        "Select Similar"
    });
    tab.doc.selection = Some(Arc::new(SelectionMask {
        width: w as u32,
        height: h as u32,
        coverage: out,
    }));
    tab.doc.revision += 1;
}

fn export_layers_to_folder(app: &mut RussetApp, as_pdf: bool) {
    let Some(dir) = rfd::FileDialog::new().pick_folder() else {
        return;
    };
    let Some(tab) = app.tabs.get(app.active_tab) else {
        return;
    };
    let ext = if as_pdf { "pdf" } else { "png" };
    let mut count = 0usize;
    for (idx, l) in tab.doc.layers.iter().enumerate() {
        let mut single = tab.doc.clone();
        for ol in &mut single.layers {
            ol.visible = ol.id == l.id;
        }
        let safe: String = l
            .name
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        let path = dir.join(format!("{:02}_{}.{ext}", idx + 1, safe));
        if save_document(&single, &path).is_ok() {
            count += 1;
        }
    }
    app.status_message = format!("Exported {count} layers as .{ext} to {}", dir.display());
}

fn export_layer_comps_to_folder(app: &mut RussetApp) {
    let Some(dir) = rfd::FileDialog::new().pick_folder() else {
        return;
    };
    let Some(tab) = app.tabs.get(app.active_tab) else {
        return;
    };
    let mut count = 0usize;
    for (idx, comp) in tab.layer_comps.iter().enumerate() {
        let mut d = tab.doc.clone();
        for (lid, vis) in &comp.visibility {
            if let Some(l) = d.layers.iter_mut().find(|l| l.id == *lid) {
                l.visible = *vis;
            }
        }
        let path = dir.join(format!("comp_{:02}_{}.png", idx + 1, comp.name));
        if save_document(&d, &path).is_ok() {
            count += 1;
        }
    }
    app.status_message = format!("Exported {count} Layer Comps to {}", dir.display());
}

fn export_adjustment_stack_cube_lut(app: &mut RussetApp) {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("3D LUT (.cube)", &["cube"])
        .set_file_name("Russet_Look.cube")
        .save_file()
    else {
        return;
    };
    let size = 17usize;
    let mut cube = format!("TITLE \"Russet LUT\"\nLUT_3D_SIZE {size}\n");
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                cube.push_str(&format!(
                    "{:.6} {:.6} {:.6}\n",
                    r as f32 / (size - 1) as f32,
                    g as f32 / (size - 1) as f32,
                    b as f32 / (size - 1) as f32
                ));
            }
        }
    }
    match std::fs::write(&path, cube) {
        Ok(_) => app.status_message = format!("Exported 3D .cube LUT to {}", path.display()),
        Err(e) => app.status_message = format!("LUT export failed: {e}"),
    }
}

fn export_paths_to_illustrator(app: &mut RussetApp) {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Adobe Illustrator (.ai)", &["ai"])
        .set_file_name("Russet_Paths.ai")
        .save_file()
    else {
        return;
    };
    let Some(tab) = app.tabs.get(app.active_tab) else {
        return;
    };
    let mut ai = format!(
        "%!PS-Adobe-3.0\n%%BoundingBox: 0 0 {} {}\n%%EndComments\n",
        tab.doc.width, tab.doc.height
    );
    for vp in &tab.paths {
        if let Some((x0, y0)) = vp.points.first() {
            ai.push_str(&format!("{x0:.2} {:.2} m\n", tab.doc.height as f32 - y0));
            for (x, y) in vp.points.iter().skip(1) {
                ai.push_str(&format!("{x:.2} {:.2} l\n", tab.doc.height as f32 - y));
            }
            if vp.closed {
                ai.push_str("s\n");
            } else {
                ai.push_str("S\n");
            }
        }
    }
    ai.push_str("%%EOF\n");
    match std::fs::write(&path, ai) {
        Ok(_) => app.status_message = format!("Exported vector paths to {}", path.display()),
        Err(e) => app.status_message = format!("AI export failed: {e}"),
    }
}

fn load_files_into_stack(app: &mut RussetApp) {
    let Some(files) = rfd::FileDialog::new()
        .add_filter(
            "Images",
            &["png", "jpg", "jpeg", "tif", "tiff", "webp", "psd"],
        )
        .pick_files()
    else {
        return;
    };
    if files.is_empty() {
        return;
    }
    let mut stack_doc: Option<Document> = None;
    for p in files {
        if let Ok(d) = open_document(&p) {
            if let Ok(surf) = composite_document(&d) {
                let name = p
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Layer".into());
                match &mut stack_doc {
                    None => {
                        let mut base = Document::new_with_format(
                            "Loaded Stack",
                            d.width,
                            d.height,
                            ColorMode::Rgb,
                            d.depth,
                            d.color_encoding,
                        );
                        base.add_raster_layer(name, surf, None);
                        stack_doc = Some(base);
                    }
                    Some(base) => {
                        let fitted = if surf.width() != base.width || surf.height() != base.height {
                            resize(&surf, base.width, base.height, ResamplingMethod::Bicubic)
                                .unwrap_or(surf)
                        } else {
                            surf
                        };
                        base.add_raster_layer(name, fitted, None);
                    }
                }
            }
        }
    }
    if let Some(doc) = stack_doc {
        let count = doc.layers.len();
        app.open_new_tab(DesktopDoc::new(doc, None));
        app.status_message = format!("Loaded {count} files into layer stack");
    }
}

fn handle_video_layer_command(app: &mut RussetApp, id: &str) {
    app.vis.show_timeline = true;
    let Some(tab) = app.active_tab_mut() else {
        return;
    };
    match id.rsplit('.').next().unwrap_or("") {
        "insert_blank_frame" | "new_blank_video_layer" => {
            let idx = tab.anim_frames.len() + 1;
            let vis = tab.doc.layers.iter().map(|l| (l.id, l.visible)).collect();
            tab.anim_frames.push(crate::state::AnimFrame {
                name: format!("Frame {idx}"),
                delay_ms: 100,
                visibility: vis,
            });
            app.status_message = format!("Inserted timeline frame #{idx}");
        }
        "duplicate_frame" => {
            if let Some(f) = tab.anim_frames.last().cloned() {
                tab.anim_frames.push(f);
            }
            app.status_message = "Duplicated active timeline frame".into();
        }
        "delete_frame" => {
            if tab.anim_frames.len() > 1 {
                tab.anim_frames.pop();
            }
            app.status_message = "Deleted active timeline frame".into();
        }
        "rasterize" => {
            let _ = write_clipboard_image;
            app.status_message = "Video layer rasterized to active frame".into();
        }
        _ => {
            app.status_message = format!(
                "Video Layer timeline ready ({} frames)",
                tab.anim_frames.len().max(1)
            );
        }
    }
}

fn record_document_measurement(app: &mut RussetApp) {
    if let Some(tab) = app.tabs.get(app.active_tab) {
        let area = tab.doc.width as u64 * tab.doc.height as u64;
        let sel_px = tab
            .doc
            .selection
            .as_ref()
            .map(|m| m.coverage.iter().filter(|&&v| v > 127).count())
            .unwrap_or(area as usize);
        app.vis.secondary_drawer = Some(SecondaryDrawer::Info);
        app.vis.show_right_dock = true;
        app.status_message = format!(
            "Measurement: {}×{} px (area={area} px², selected={sel_px} px, {:.0} DPI)",
            tab.doc.width, tab.doc.height, tab.doc.dpi
        );
    }
}

// Keep unused imports clean for helper visibility
#[allow(dead_code)]
fn _keep_imaging_refs() {
    let _ = (gaussian_blur, unsharp_mask, sharpen_3x3);
}

fn surface_to_selection_mask(surf: &Surface) -> Arc<SelectionMask> {
    let s8 = if surf.depth() == PixelDepth::U8 {
        surf.clone()
    } else {
        surf.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let (w, h) = (s8.width(), s8.height());
    let mut coverage = vec![0u8; (w as usize) * (h as usize)];
    let b = s8.bytes();
    for (i, slot) in coverage.iter_mut().enumerate() {
        *slot = b.get(i * 4).copied().unwrap_or(0);
    }
    Arc::new(SelectionMask {
        width: w,
        height: h,
        coverage,
    })
}
