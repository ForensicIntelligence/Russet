//! Single unified Photoshop 2026 (27.2.0) + Russet menu catalog (718 live PS commands + Russet exclusives).
//!
//! BOTH the In-App Menu Bar (`menus.rs`) and the Native OS Global Menu Bar (`global_menu.rs`)
//! render directly from this tree, guaranteeing 100% parity and zero drift between menu bars.

#[derive(Debug, Clone)]
pub enum MenuNode {
    Submenu {
        label: &'static str,
        children: Vec<MenuNode>,
    },
    Item {
        id: &'static str,
        label: &'static str,
        shortcut: &'static str,
    },
    MenuBarToggle {
        is_global: bool,
    },
    Separator,
}

impl MenuNode {
    pub fn item(id: &'static str, label: &'static str, shortcut: &'static str) -> Self {
        Self::Item {
            id,
            label,
            shortcut,
        }
    }
    pub fn submenu(label: &'static str, children: Vec<MenuNode>) -> Self {
        Self::Submenu { label, children }
    }
}

pub fn collect_all_item_ids(
    nodes: &[MenuNode],
    out: &mut Vec<(&'static str, String)>,
    prefix: &str,
) {
    for n in nodes {
        match n {
            MenuNode::Submenu { label, children } => {
                let next = if prefix.is_empty() {
                    (*label).to_string()
                } else {
                    format!("{prefix} > {label}")
                };
                collect_all_item_ids(children, out, &next);
            }
            MenuNode::Item { id, label, .. } => {
                let path = if prefix.is_empty() {
                    (*label).to_string()
                } else {
                    format!("{prefix} > {label}")
                };
                out.push((*id, path));
            }
            MenuNode::MenuBarToggle { .. } | MenuNode::Separator => {}
        }
    }
}

/// Builds the complete 12-menu Photoshop 27.2.0 + Russet menu tree.
pub fn build_full_menu_tree() -> Vec<MenuNode> {
    vec![
        MenuNode::submenu(
            "Russet",
            vec![
                MenuNode::item("ps.russet.about_photato", "About Russet…", ""),
                MenuNode::item("ps.russet.check_for_updates", "Check for Updates…", ""),
                MenuNode::item("ps.russet.about_plugins", "About Plugins…", ""),
                MenuNode::Separator,
                MenuNode::item("ps.russet.generated_results", "Generated Results…", ""),
                MenuNode::submenu(
                    "Settings…",
                    vec![
                        MenuNode::item("ps.russet.settings.general", "General…", "K"),
                        MenuNode::item("ps.russet.settings.interface", "Interface…", ""),
                        MenuNode::item("ps.russet.settings.workspace", "Workspace…", ""),
                        MenuNode::item("ps.russet.settings.notifications", "Notifications…", ""),
                        MenuNode::item("ps.russet.settings.tools", "Tools…", ""),
                        MenuNode::item("ps.russet.settings.history", "History…", ""),
                        MenuNode::item("ps.russet.settings.file_handling", "File Handling…", ""),
                        MenuNode::item("ps.russet.settings.export", "Export…", ""),
                        MenuNode::item("ps.russet.settings.performance", "Performance…", ""),
                        MenuNode::item(
                            "ps.russet.settings.image_processing",
                            "Image Processing…",
                            "",
                        ),
                        MenuNode::item("ps.russet.settings.scratch_disks", "Scratch Disks…", ""),
                        MenuNode::item("ps.russet.settings.cursors", "Cursors…", ""),
                        MenuNode::item(
                            "ps.russet.settings.transparency_and_gamut",
                            "Transparency & Gamut…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.russet.settings.units_and_rulers",
                            "Units & Rulers…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.russet.settings.guides_grid_and_slices",
                            "Guides, Grid & Slices…",
                            "",
                        ),
                        MenuNode::item("ps.russet.settings.plugins", "Plugins…", ""),
                        MenuNode::item("ps.russet.settings.type", "Type…", ""),
                        MenuNode::item(
                            "ps.russet.settings.enhanced_controls",
                            "Enhanced Controls…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.russet.settings.technology_previews",
                            "Technology Previews…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.russet.settings.product_improvement",
                            "Product Improvement…",
                            "",
                        ),
                        MenuNode::item("ps.russet.settings.camera_raw", "Camera Raw…", ""),
                    ],
                ),
                MenuNode::Separator,
                MenuNode::item("app.settings_ai", "OpenRouter / OpenUncensored AI…", ""),
                MenuNode::item(
                    "app.settings_api",
                    "Local Automation API & Web Studios…",
                    "",
                ),
                MenuNode::item("app.settings_sysinfo", "GPU & System Info…", ""),
                MenuNode::submenu(
                    "Menu Bars",
                    vec![
                        MenuNode::MenuBarToggle { is_global: true },
                        MenuNode::MenuBarToggle { is_global: false },
                    ],
                ),
                MenuNode::Separator,
                MenuNode::item("ps.russet.hide_photato", "Hide Russet", "H"),
                MenuNode::item("ps.russet.hide_others", "Hide Others", "H"),
                MenuNode::item("ps.russet.show_all", "Show All", ""),
                MenuNode::Separator,
                MenuNode::item("app.quit", "Quit Russet", "Q"),
            ],
        ),
        MenuNode::submenu(
            "File",
            vec![
                MenuNode::item("file.new", "New…", "N"),
                MenuNode::item("file.new_clipboard", "New from Clipboard", ""),
                MenuNode::item("file.open", "Open…", "O"),
                MenuNode::item("ps.file.open_as_smart_object", "Open as Smart Object…", ""),
                MenuNode::submenu(
                    "Open Recent",
                    vec![MenuNode::item(
                        "file.clear_recent",
                        "Clear Recent File List",
                        "",
                    )],
                ),
                MenuNode::Separator,
                MenuNode::item("file.close", "Close", "W"),
                MenuNode::item("file.close_all", "Close All", "W"),
                MenuNode::item("file.close_others", "Close Others", "P"),
                MenuNode::Separator,
                MenuNode::item("file.save", "Save", "S"),
                MenuNode::item("file.save_as", "Save As…", "S"),
                MenuNode::item("ps.file.save_a_copy", "Save a Copy…", "S"),
                MenuNode::item("ps.file.revert", "Revert", ""),
                MenuNode::Separator,
                MenuNode::submenu(
                    "Export",
                    vec![
                        MenuNode::item(
                            "ps.file.export.quick_export_as_png",
                            "Quick Export as PNG",
                            "",
                        ),
                        MenuNode::item("ps.file.export.export_as", "Export As…", "W"),
                        MenuNode::item(
                            "ps.file.export.export_preferences",
                            "Export Preferences…",
                            "",
                        ),
                        MenuNode::item("ps.file.export.save_for_web", "Save for Web…", "S"),
                        MenuNode::item(
                            "ps.file.export.artboards_to_files",
                            "Artboards to Files…",
                            "",
                        ),
                        MenuNode::item("ps.file.export.artboards_to_pdf", "Artboards to PDF…", ""),
                        MenuNode::item(
                            "ps.file.export.layer_comps_to_files",
                            "Layer Comps to Files…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.export.layer_comps_to_pdf",
                            "Layer Comps to PDF…",
                            "",
                        ),
                        MenuNode::item("ps.file.export.layers_to_files", "Layers to Files…", ""),
                        MenuNode::item(
                            "ps.file.export.color_lookup_tables",
                            "Color Lookup Tables…",
                            "",
                        ),
                        MenuNode::Separator,
                        MenuNode::item(
                            "ps.file.export.workflow_jsx",
                            "Copy Workflow Script (.jsx)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.export.workflow_python",
                            "Copy Workflow Script (Python)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.export.workflow_curl",
                            "Copy Workflow Script (curl)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.export.photato_kit",
                            "Copy Cross-App Kit (.photato-kit)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.export.data_sets_as_files",
                            "Data Sets as Files…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.export.paths_to_illustrator",
                            "Paths to Illustrator…",
                            "",
                        ),
                        MenuNode::item("ps.file.export.render_video", "Render Video…", ""),
                        MenuNode::item(
                            "ps.file.export.export_layers_to_psd",
                            "Export Layers to PSD…",
                            "",
                        ),
                    ],
                ),
                MenuNode::item("file.place_embedded", "Place Embedded…", ""),
                MenuNode::item("ps.file.place_linked", "Place Linked…", ""),
                MenuNode::item("ps.file.place_image", "Place Image…", ""),
                MenuNode::item("ps.file.package", "Package…", ""),
                MenuNode::submenu(
                    "Automate",
                    vec![
                        MenuNode::item("ps.file.automate.batch", "Batch…", ""),
                        MenuNode::item(
                            "ps.file.automate.pdf_presentation",
                            "PDF Presentation…",
                            "",
                        ),
                        MenuNode::item("ps.file.automate.create_droplet", "Create Droplet…", ""),
                        MenuNode::item(
                            "ps.file.automate.crop_and_straighten_photos",
                            "Crop and Straighten Photos",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.automate.contact_sheet_ii",
                            "Contact Sheet II…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.automate.conditional_mode_change",
                            "Conditional Mode Change…",
                            "",
                        ),
                        MenuNode::item("ps.file.automate.fit_image", "Fit Image…", ""),
                        MenuNode::item("ps.file.automate.lens_correction", "Lens Correction…", ""),
                        MenuNode::item(
                            "ps.file.automate.merge_to_hdr_pro",
                            "Merge to HDR Pro…",
                            "",
                        ),
                        MenuNode::item("ps.file.automate.photomerge", "Photomerge…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Scripts",
                    vec![
                        MenuNode::item("ps.file.scripts.studio", "Script & Action Studio…", ""),
                        MenuNode::Separator,
                        MenuNode::item("ps.file.scripts.image_processor", "Image Processor…", ""),
                        MenuNode::item(
                            "ps.file.scripts.delete_all_empty_layers",
                            "Delete All Empty Layers",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.scripts.flatten_all_layer_effects",
                            "Flatten All Layer Effects",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.scripts.flatten_all_masks",
                            "Flatten All Masks",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.scripts.script_events_manager",
                            "Script Events Manager…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.scripts.load_files_into_stack",
                            "Load Files into Stack…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.scripts.load_multiple_dicom_files",
                            "Load Multiple DICOM Files…",
                            "",
                        ),
                        MenuNode::item("ps.file.scripts.statistics", "Statistics…", ""),
                        MenuNode::item("ps.file.scripts.browse", "Browse…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Import",
                    vec![
                        MenuNode::item(
                            "ps.file.import.variable_data_sets",
                            "Variable Data Sets…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.import.video_frames_to_layers",
                            "Video Frames to Layers…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.import.images_from_device",
                            "Images from Device…",
                            "",
                        ),
                        MenuNode::item("ps.file.import.notes", "Notes…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Import from iPhone or iPad",
                    vec![
                        MenuNode::item(
                            "ps.file.import_from_iphone_or_ipad.take_photo",
                            "Take Photo",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.import_from_iphone_or_ipad.scan_documents",
                            "Scan Documents",
                            "",
                        ),
                        MenuNode::item(
                            "ps.file.import_from_iphone_or_ipad.add_sketch",
                            "Add Sketch",
                            "",
                        ),
                    ],
                ),
                MenuNode::Separator,
                MenuNode::item("ps.file.file_info", "File Info…", "I"),
                MenuNode::item("ps.file.version_history", "Version History", ""),
                MenuNode::Separator,
                MenuNode::item("ps.file.print", "Print…", "P"),
                MenuNode::item("ps.file.print_one_copy", "Print One Copy", "P"),
                MenuNode::Separator,
                MenuNode::item("file.quick_png", "Quick Export as PNG", ""),
                MenuNode::item(
                    "file.image_processor",
                    "Image Processor… (Batch Folder)",
                    "",
                ),
            ],
        ),
        MenuNode::submenu(
            "Edit",
            vec![
                MenuNode::item("edit.undo", "Undo", "Z"),
                MenuNode::item("edit.redo", "Redo", "Z"),
                MenuNode::item("ps.edit.toggle_last_state", "Toggle Last State", "Z"),
                MenuNode::Separator,
                MenuNode::item("ps.edit.fade", "Fade…", "F"),
                MenuNode::Separator,
                MenuNode::item("edit.cut", "Cut", "X"),
                MenuNode::item("edit.copy", "Copy", "C"),
                MenuNode::item("edit.copy_merged", "Copy Merged", "C"),
                MenuNode::item("edit.paste", "Paste", "V"),
                MenuNode::submenu(
                    "Paste Special",
                    vec![
                        MenuNode::item(
                            "ps.edit.paste_special.paste_without_formatting",
                            "Paste without Formatting",
                            "",
                        ),
                        MenuNode::item(
                            "ps.edit.paste_special.paste_in_place",
                            "Paste in Place",
                            "V",
                        ),
                        MenuNode::item("ps.edit.paste_special.paste_into", "Paste Into", "V"),
                        MenuNode::item("ps.edit.paste_special.paste_outside", "Paste Outside", ""),
                    ],
                ),
                MenuNode::item("edit.clear", "Clear", ""),
                MenuNode::Separator,
                MenuNode::item("ps.edit.search", "Search", "F"),
                MenuNode::item("ps.edit.check_spelling", "Check Spelling…", ""),
                MenuNode::item(
                    "ps.edit.find_and_replace_text",
                    "Find and Replace Text…",
                    "",
                ),
                MenuNode::Separator,
                MenuNode::item("edit.fill", "Fill…", ""),
                MenuNode::item("edit.stroke", "Stroke…", ""),
                MenuNode::item("edit.content_aware_fill", "Content-Aware Fill…", ""),
                MenuNode::item("ps.edit.generative_fill", "Generative Fill…", ""),
                MenuNode::item("edit.gen_image", "Generate Image…", ""),
                MenuNode::item("edit.prompt_edit", "Prompt to Edit…", ""),
                MenuNode::item(
                    "ps.edit.create_with_apple_intelligence",
                    "Create with Apple Intelligence…",
                    "",
                ),
                MenuNode::Separator,
                MenuNode::item("ps.edit.content_aware_scale", "Content-Aware Scale", "C"),
                MenuNode::item("ps.edit.puppet_warp", "Puppet Warp", ""),
                MenuNode::item("ps.edit.perspective_warp", "Perspective Warp", ""),
                MenuNode::item("edit.free_transform", "Free Transform", "T"),
                MenuNode::submenu(
                    "Transform",
                    vec![
                        MenuNode::item("ps.edit.transform.again", "Again", "T"),
                        MenuNode::item("ps.edit.transform.scale", "Scale", ""),
                        MenuNode::item("ps.edit.transform.rotate", "Rotate", ""),
                        MenuNode::item("ps.edit.transform.skew", "Skew", ""),
                        MenuNode::item("ps.edit.transform.distort", "Distort", ""),
                        MenuNode::item("ps.edit.transform.perspective", "Perspective", ""),
                        MenuNode::item("ps.edit.transform.warp", "Warp", ""),
                        MenuNode::item(
                            "ps.edit.transform.split_warp_horizontally",
                            "Split Warp Horizontally",
                            "",
                        ),
                        MenuNode::item(
                            "ps.edit.transform.split_warp_vertically",
                            "Split Warp Vertically",
                            "",
                        ),
                        MenuNode::item(
                            "ps.edit.transform.split_warp_crosswise",
                            "Split Warp Crosswise",
                            "",
                        ),
                        MenuNode::item(
                            "ps.edit.transform.remove_warp_split",
                            "Remove Warp Split",
                            "",
                        ),
                        MenuNode::item(
                            "ps.edit.transform.convert_warp_anchor_point",
                            "Convert warp anchor point",
                            "",
                        ),
                        MenuNode::item("ps.edit.transform.toggle_guides", "Toggle Guides", ""),
                        MenuNode::item("ps.edit.transform.rotate_180", "Rotate 180°", ""),
                        MenuNode::item(
                            "ps.edit.transform.rotate_90_clockwise",
                            "Rotate 90° Clockwise",
                            "",
                        ),
                        MenuNode::item(
                            "ps.edit.transform.rotate_90_counter_clockwise",
                            "Rotate 90° Counter Clockwise",
                            "",
                        ),
                        MenuNode::item("ps.edit.transform.flip_horizontal", "Flip Horizontal", ""),
                        MenuNode::item("ps.edit.transform.flip_vertical", "Flip Vertical", ""),
                    ],
                ),
                MenuNode::item("ps.edit.auto_align_layers", "Auto-Align Layers…", ""),
                MenuNode::item("ps.edit.auto_blend_layers", "Auto-Blend Layers…", ""),
                MenuNode::item("ps.edit.sky_replacement", "Sky Replacement…", ""),
                MenuNode::item("ps.edit.define_brush_preset", "Define Brush Preset…", ""),
                MenuNode::item("ps.edit.define_pattern", "Define Pattern…", ""),
                MenuNode::item("ps.edit.define_custom_shape", "Define Custom Shape…", ""),
                MenuNode::submenu(
                    "Purge",
                    vec![
                        MenuNode::item("ps.edit.purge.clipboard", "Clipboard", ""),
                        MenuNode::item("ps.edit.purge.histories", "Histories", ""),
                        MenuNode::item("ps.edit.purge.all", "All", ""),
                        MenuNode::item("ps.edit.purge.video_cache", "Video Cache", ""),
                    ],
                ),
                MenuNode::item("ps.edit.adobe_pdf_presets", "Adobe PDF Presets…", ""),
                MenuNode::submenu(
                    "Presets",
                    vec![
                        MenuNode::item("ps.edit.presets.preset_manager", "Preset Manager…", ""),
                        MenuNode::item("ps.edit.presets.migrate_presets", "Migrate Presets", ""),
                    ],
                ),
                MenuNode::item("ps.edit.remote_connections", "Remote Connections…", ""),
                MenuNode::item("ps.edit.color_settings", "Color Settings…", "K"),
                MenuNode::item("ps.edit.opencolorio_settings", "OpenColorIO Settings…", ""),
                MenuNode::item("ps.edit.assign_profile", "Assign Profile…", ""),
                MenuNode::item("ps.edit.convert_to_profile", "Convert to Profile…", ""),
                MenuNode::item(
                    "ps.edit.customize_save_dialog_file_formats",
                    "Customize Save Dialog File Formats",
                    "",
                ),
                MenuNode::Separator,
                MenuNode::item("ps.edit.keyboard_shortcuts", "Keyboard Shortcuts…", "K"),
                MenuNode::item("ps.edit.menus", "Menus…", "M"),
                MenuNode::item("ps.edit.toolbar", "Toolbar…", ""),
            ],
        ),
        MenuNode::submenu(
            "Image",
            vec![
                MenuNode::submenu(
                    "Mode",
                    vec![
                        MenuNode::item("ps.image.mode.bitmap", "Bitmap", ""),
                        MenuNode::item("image.mode_gray", "Grayscale", ""),
                        MenuNode::item("image.mode_duotone", "Duotone", ""),
                        MenuNode::item("image.mode_indexed", "Indexed Color…", ""),
                        MenuNode::item("image.mode_rgb", "RGB Color", ""),
                        MenuNode::item("image.mode_cmyk", "CMYK Color", ""),
                        MenuNode::item("image.mode_lab", "Lab Color", ""),
                        MenuNode::item("image.mode_multichannel", "Multichannel", ""),
                        MenuNode::item("image.depth_8", "8 Bits/Channel", ""),
                        MenuNode::item("image.depth_16", "16 Bits/Channel", ""),
                        MenuNode::item("ps.image.mode.32_bits_channel", "32 Bits/Channel", ""),
                        MenuNode::item("ps.image.mode.color_table", "Color Table…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Adjustments",
                    vec![
                        MenuNode::item("adj.bc", "Brightness/Contrast…", ""),
                        MenuNode::item("adj.levels", "Levels…", "L"),
                        MenuNode::item("adj.curves", "Curves…", "M"),
                        MenuNode::item("adj.exposure", "Exposure…", ""),
                        MenuNode::item("adj.vibrance", "Vibrance…", ""),
                        MenuNode::item("adj.hue_sat", "Hue/Saturation…", "U"),
                        MenuNode::item("adj.color_bal", "Color Balance…", "B"),
                        MenuNode::item("adj.bw", "Black & White…", "B"),
                        MenuNode::item("adj.photo_filter", "Photo Filter…", ""),
                        MenuNode::item("adj.channel_mixer", "Channel Mixer…", ""),
                        MenuNode::item("ps.image.adjustments.color_lookup", "Color Lookup…", ""),
                        MenuNode::item("adj.invert", "Invert", "I"),
                        MenuNode::item("adj.posterize", "Posterize…", ""),
                        MenuNode::item("adj.threshold", "Threshold…", ""),
                        MenuNode::item("adj.gradient_map", "Gradient Map…", ""),
                        MenuNode::item("adj.selective_color", "Selective Color…", ""),
                        MenuNode::item("adj.shadows_highlights", "Shadows/Highlights…", ""),
                        MenuNode::item("adj.hdr_toning", "HDR Toning…", ""),
                        MenuNode::item("adj.desaturate", "Desaturate", "U"),
                        MenuNode::item("adj.match_color", "Match Color…", ""),
                        MenuNode::item("adj.replace_color", "Replace Color…", ""),
                        MenuNode::item("adj.equalize", "Equalize", ""),
                    ],
                ),
                MenuNode::Separator,
                MenuNode::item("image.auto_tone", "Auto Tone", "L"),
                MenuNode::item("image.auto_contrast", "Auto Contrast", "L"),
                MenuNode::item("image.auto_color", "Auto Color", "B"),
                MenuNode::Separator,
                MenuNode::item("image.size", "Image Size…", "I"),
                MenuNode::item("ps.image.generative_upscale", "Generative Upscale…", "U"),
                MenuNode::item("image.canvas_size", "Canvas Size…", "C"),
                MenuNode::submenu(
                    "Image Rotation",
                    vec![
                        MenuNode::item("image.rot180", "180°", ""),
                        MenuNode::item("image.rot90cw", "90° Clockwise", ""),
                        MenuNode::item("image.rot90ccw", "90° Counter Clockwise", ""),
                        MenuNode::item("ps.image.image_rotation.arbitrary", "Arbitrary…", ""),
                        MenuNode::Separator,
                        MenuNode::item("image.flip_h", "Flip Canvas Horizontal", ""),
                        MenuNode::item("image.flip_v", "Flip Canvas Vertical", ""),
                    ],
                ),
                MenuNode::item("image.crop", "Crop", ""),
                MenuNode::item("ps.image.trim", "Trim…", ""),
                MenuNode::item("ps.image.reveal_all", "Reveal All", ""),
                MenuNode::Separator,
                MenuNode::item("image.duplicate", "Duplicate…", ""),
                MenuNode::item("image.apply_image", "Apply Image…", ""),
                MenuNode::item("ps.image.calculations", "Calculations…", ""),
                MenuNode::Separator,
                MenuNode::submenu(
                    "Variables",
                    vec![
                        MenuNode::item("ps.image.variables.define", "Define…", ""),
                        MenuNode::item("ps.image.variables.data_sets", "Data Sets…", ""),
                    ],
                ),
                MenuNode::item("ps.image.apply_data_set", "Apply Data Set…", ""),
                MenuNode::item("ps.image.trap", "Trap…", ""),
                MenuNode::submenu(
                    "Analysis",
                    vec![
                        MenuNode::submenu(
                            "Set Measurement Scale",
                            vec![
                                MenuNode::item(
                                    "ps.image.analysis.set_measurement_scale.default",
                                    "Default",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.image.analysis.set_measurement_scale.custom",
                                    "Custom…",
                                    "",
                                ),
                            ],
                        ),
                        MenuNode::submenu(
                            "Select Data Points",
                            vec![MenuNode::item(
                                "ps.image.analysis.select_data_points.custom",
                                "Custom…",
                                "",
                            )],
                        ),
                        MenuNode::item(
                            "ps.image.analysis.record_measurements",
                            "Record Measurements",
                            "M",
                        ),
                        MenuNode::item("ps.image.analysis.ruler_tool", "Ruler Tool", ""),
                        MenuNode::item("ps.image.analysis.count_tool", "Count Tool", ""),
                        MenuNode::item(
                            "ps.image.analysis.place_scale_marker",
                            "Place Scale Marker…",
                            "",
                        ),
                    ],
                ),
            ],
        ),
        MenuNode::submenu(
            "Layer",
            vec![
                MenuNode::submenu(
                    "New",
                    vec![
                        MenuNode::item("layer.delete", "Layer…", "N"),
                        MenuNode::item(
                            "ps.layer.new.background_from_layer",
                            "Background from Layer",
                            "",
                        ),
                        MenuNode::item("layer.new_group", "Group…", ""),
                        MenuNode::item("ps.layer.new.group_from_layers", "Group from Layers…", ""),
                        MenuNode::item("ps.layer.new.artboard", "Artboard…", ""),
                        MenuNode::item(
                            "ps.layer.new.artboard_from_group",
                            "Artboard from Group",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.new.artboard_from_layers",
                            "Artboard from Layers…",
                            "",
                        ),
                        MenuNode::item("ps.layer.new.frame_from_layers", "Frame from Layers…", ""),
                        MenuNode::item("ps.layer.new.convert_to_frame", "Convert to Frame", ""),
                        MenuNode::item("layer.duplicate", "Layer Via Copy", "J"),
                        MenuNode::item("ps.layer.new.layer_via_cut", "Layer Via Cut", "J"),
                    ],
                ),
                MenuNode::item("ps.layer.copy_css", "Copy CSS", ""),
                MenuNode::item("ps.layer.copy_svg", "Copy SVG", ""),
                MenuNode::item("ps.layer.duplicate_layer", "Duplicate Layer…", ""),
                MenuNode::submenu(
                    "Delete",
                    vec![
                        MenuNode::item("ps.layer.delete.layer", "Layer", ""),
                        MenuNode::item("layer.delete_hidden", "Hidden Layers", ""),
                    ],
                ),
                MenuNode::item("ps.layer.quick_export_as_png", "Quick Export as PNG", "'"),
                MenuNode::item("ps.layer.export_as", "Export As…", "'"),
                MenuNode::item("layer.rename", "Rename Layer…", ""),
                MenuNode::submenu(
                    "Layer Style",
                    vec![
                        MenuNode::item(
                            "ps.layer.layer_style.blending_options",
                            "Blending Options…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.layer_style.bevel_and_emboss",
                            "Bevel & Emboss…",
                            "",
                        ),
                        MenuNode::item("ps.layer.layer_style.stroke", "Stroke…", ""),
                        MenuNode::item("ps.layer.layer_style.inner_shadow", "Inner Shadow…", ""),
                        MenuNode::item("ps.layer.layer_style.inner_glow", "Inner Glow…", ""),
                        MenuNode::item("ps.layer.layer_style.satin", "Satin…", ""),
                        MenuNode::item("ps.layer.layer_style.color_overlay", "Color Overlay…", ""),
                        MenuNode::item(
                            "ps.layer.layer_style.gradient_overlay",
                            "Gradient Overlay…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.layer_style.pattern_overlay",
                            "Pattern Overlay…",
                            "",
                        ),
                        MenuNode::item("ps.layer.layer_style.outer_glow", "Outer Glow…", ""),
                        MenuNode::item("ps.layer.layer_style.drop_shadow", "Drop Shadow…", ""),
                        MenuNode::item(
                            "ps.layer.layer_style.copy_layer_style",
                            "Copy Layer Style",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.layer_style.paste_layer_style",
                            "Paste Layer Style",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.layer_style.clear_layer_style",
                            "Clear Layer Style",
                            "",
                        ),
                        MenuNode::item("ps.layer.layer_style.global_light", "Global Light…", ""),
                        MenuNode::item("ps.layer.layer_style.create_layer", "Create Layer", ""),
                        MenuNode::item(
                            "ps.layer.layer_style.hide_all_effects",
                            "Hide All Effects",
                            "",
                        ),
                        MenuNode::item("ps.layer.layer_style.scale_effects", "Scale Effects…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Smart Filter",
                    vec![
                        MenuNode::item(
                            "ps.layer.smart_filter.disable_smart_filters",
                            "Disable Smart Filters",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_filter.delete_filter_mask",
                            "Delete Filter Mask",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_filter.disable_filter_mask",
                            "Disable Filter Mask",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_filter.clear_smart_filters",
                            "Clear Smart Filters",
                            "",
                        ),
                    ],
                ),
                MenuNode::submenu(
                    "New Fill Layer",
                    vec![
                        MenuNode::item("ps.layer.new_fill_layer.solid_color", "Solid Color…", ""),
                        MenuNode::item("ps.layer.new_fill_layer.gradient", "Gradient…", ""),
                        MenuNode::item("ps.layer.new_fill_layer.pattern", "Pattern…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "New Adjustment Layer",
                    vec![
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.color_and_vibrance",
                            "Color and vibrance…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.brightness_contrast",
                            "Brightness/Contrast…",
                            "",
                        ),
                        MenuNode::item("ps.layer.new_adjustment_layer.levels", "Levels…", ""),
                        MenuNode::item("ps.layer.new_adjustment_layer.curves", "Curves…", ""),
                        MenuNode::item("ps.layer.new_adjustment_layer.exposure", "Exposure…", ""),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.hue_saturation",
                            "Hue/Saturation…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.color_balance",
                            "Color Balance…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.black_and_white",
                            "Black & White…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.photo_filter",
                            "Photo Filter…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.channel_mixer",
                            "Channel Mixer…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.color_lookup",
                            "Color Lookup…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.selective_color",
                            "Selective Color…",
                            "",
                        ),
                        MenuNode::item("ps.layer.new_adjustment_layer.invert", "Invert…", ""),
                        MenuNode::item("ps.layer.new_adjustment_layer.posterize", "Posterize…", ""),
                        MenuNode::item("ps.layer.new_adjustment_layer.threshold", "Threshold…", ""),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.gradient_map",
                            "Gradient Map…",
                            "",
                        ),
                        MenuNode::item("ps.layer.new_adjustment_layer.light", "Light…", ""),
                        MenuNode::item(
                            "ps.layer.new_adjustment_layer.clarity_and_dehaze",
                            "Clarity and dehaze…",
                            "",
                        ),
                        MenuNode::item("ps.layer.new_adjustment_layer.grain", "Grain…", ""),
                    ],
                ),
                MenuNode::item("ps.layer.harmonize", "Harmonize", ""),
                MenuNode::item(
                    "ps.layer.layer_content_options",
                    "Layer Content Options…",
                    "",
                ),
                MenuNode::submenu(
                    "Layer Mask",
                    vec![
                        MenuNode::item("ps.layer.layer_mask.reveal_all", "Reveal All", ""),
                        MenuNode::item("ps.layer.layer_mask.hide_all", "Hide All", ""),
                        MenuNode::item(
                            "ps.layer.layer_mask.reveal_selection",
                            "Reveal Selection",
                            "",
                        ),
                        MenuNode::item("ps.layer.layer_mask.hide_selection", "Hide Selection", ""),
                        MenuNode::item(
                            "ps.layer.layer_mask.from_transparency",
                            "From Transparency",
                            "",
                        ),
                        MenuNode::item("ps.layer.layer_mask.delete", "Delete", ""),
                        MenuNode::item("ps.layer.layer_mask.apply", "Apply", ""),
                        MenuNode::item("ps.layer.layer_mask.enable", "Enable", ""),
                        MenuNode::item("ps.layer.layer_mask.unlink", "Unlink", ""),
                    ],
                ),
                MenuNode::item("ps.layer.remove_background", "Remove Background", ""),
                MenuNode::submenu(
                    "Vector Mask",
                    vec![
                        MenuNode::item("ps.layer.vector_mask.reveal_all", "Reveal All", ""),
                        MenuNode::item("ps.layer.vector_mask.hide_all", "Hide All", ""),
                        MenuNode::item("ps.layer.vector_mask.current_path", "Current Path", ""),
                        MenuNode::item("ps.layer.vector_mask.delete", "Delete", ""),
                        MenuNode::item("ps.layer.vector_mask.enable", "Enable", ""),
                        MenuNode::item("ps.layer.vector_mask.unlink", "Unlink", ""),
                    ],
                ),
                MenuNode::item("ps.layer.create_clipping_mask", "Create Clipping Mask", "G"),
                MenuNode::item("ps.layer.mask_all_objects", "Mask All Objects", ""),
                MenuNode::submenu(
                    "Smart Objects",
                    vec![
                        MenuNode::item(
                            "ps.layer.smart_objects.convert_to_smart_object",
                            "Convert to Smart Object",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_objects.new_smart_object_via_copy",
                            "New Smart Object via Copy",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_objects.reveal_in_finder",
                            "Reveal in Finder",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_objects.update_modified_content",
                            "Update Modified Content",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_objects.update_all_modified_content",
                            "Update All Modified Content",
                            "",
                        ),
                        MenuNode::item("ps.layer.smart_objects.edit_contents", "Edit Contents", ""),
                        MenuNode::item(
                            "ps.layer.smart_objects.reset_transform",
                            "Reset Transform",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_objects.relink_to_file",
                            "Relink to File…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_objects.replace_contents",
                            "Replace Contents…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_objects.export_contents",
                            "Export Contents…",
                            "",
                        ),
                        MenuNode::item("ps.layer.smart_objects.embed_linked", "Embed Linked", ""),
                        MenuNode::item(
                            "ps.layer.smart_objects.embed_all_linked",
                            "Embed All Linked",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_objects.convert_to_linked",
                            "Convert to Linked…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.smart_objects.convert_to_layers",
                            "Convert to Layers",
                            "",
                        ),
                        MenuNode::submenu(
                            "Stack Mode",
                            vec![
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.none",
                                    "None",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.entropy",
                                    "Entropy",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.kurtosis",
                                    "Kurtosis",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.maximum",
                                    "Maximum",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.mean",
                                    "Mean",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.median",
                                    "Median",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.minimum",
                                    "Minimum",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.range",
                                    "Range",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.skewness",
                                    "Skewness",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.standard_deviation",
                                    "Standard Deviation",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.summation",
                                    "Summation",
                                    "",
                                ),
                                MenuNode::item(
                                    "ps.layer.smart_objects.stack_mode.variance",
                                    "Variance",
                                    "",
                                ),
                            ],
                        ),
                        MenuNode::item("ps.layer.smart_objects.rasterize", "Rasterize", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Video Layers",
                    vec![
                        MenuNode::item(
                            "ps.layer.video_layers.new_video_layer_from_file",
                            "New Video Layer from File…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.video_layers.new_blank_video_layer",
                            "New Blank Video Layer",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.video_layers.insert_blank_frame",
                            "Insert Blank Frame",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.video_layers.duplicate_frame",
                            "Duplicate Frame",
                            "",
                        ),
                        MenuNode::item("ps.layer.video_layers.delete_frame", "Delete Frame", ""),
                        MenuNode::item(
                            "ps.layer.video_layers.replace_footage",
                            "Replace Footage…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.video_layers.interpret_footage",
                            "Interpret Footage…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.video_layers.show_altered_video",
                            "Show Altered Video",
                            "",
                        ),
                        MenuNode::item("ps.layer.video_layers.restore_frame", "Restore Frame", ""),
                        MenuNode::item(
                            "ps.layer.video_layers.restore_all_frames",
                            "Restore All Frames",
                            "",
                        ),
                        MenuNode::item("ps.layer.video_layers.reload_frame", "Reload Frame", ""),
                        MenuNode::item("ps.layer.video_layers.rasterize", "Rasterize", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Rasterize",
                    vec![
                        MenuNode::item("ps.layer.rasterize.type", "Type", ""),
                        MenuNode::item("ps.layer.rasterize.shape", "Shape", ""),
                        MenuNode::item("ps.layer.rasterize.fill_content", "Fill Content", ""),
                        MenuNode::item("ps.layer.rasterize.vector_mask", "Vector Mask", ""),
                        MenuNode::item("ps.layer.rasterize.smart_object", "Smart Object", ""),
                        MenuNode::item("ps.layer.rasterize.generative", "Generative", ""),
                        MenuNode::item("ps.layer.rasterize.video", "Video", ""),
                        MenuNode::item("ps.layer.rasterize.3d", "3D", ""),
                        MenuNode::item("ps.layer.rasterize.layer_style", "Layer Style", ""),
                        MenuNode::item("ps.layer.rasterize.layer", "Layer", ""),
                        MenuNode::item("ps.layer.rasterize.all_layers", "All Layers", ""),
                    ],
                ),
                MenuNode::item(
                    "ps.layer.new_layer_based_slice",
                    "New Layer Based Slice",
                    "",
                ),
                MenuNode::item("ps.layer.group_layers", "Group Layers", "G"),
                MenuNode::item("ps.layer.ungroup_layers", "Ungroup Layers", "G"),
                MenuNode::item("ps.layer.hide_layers", "Hide Layers", ","),
                MenuNode::submenu(
                    "Arrange",
                    vec![
                        MenuNode::item("ps.layer.arrange.bring_to_front", "Bring to Front", "]"),
                        MenuNode::item("ps.layer.arrange.bring_forward", "Bring Forward", "]"),
                        MenuNode::item("ps.layer.arrange.send_backward", "Send Backward", "["),
                        MenuNode::item("ps.layer.arrange.send_to_back", "Send to Back", "["),
                        MenuNode::item("ps.layer.arrange.reverse", "Reverse", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Combine Shapes",
                    vec![
                        MenuNode::item("ps.layer.combine_shapes.unite_shapes", "Unite Shapes", ""),
                        MenuNode::item(
                            "ps.layer.combine_shapes.subtract_front_shape",
                            "Subtract Front Shape",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.combine_shapes.unite_shapes_at_overlap",
                            "Unite Shapes at Overlap",
                            "",
                        ),
                        MenuNode::item(
                            "ps.layer.combine_shapes.subtract_shapes_at_overlap",
                            "Subtract Shapes at Overlap",
                            "",
                        ),
                    ],
                ),
                MenuNode::submenu(
                    "Align",
                    vec![
                        MenuNode::item("ps.layer.align.top_edges", "Top Edges", ""),
                        MenuNode::item("ps.layer.align.vertical_centers", "Vertical Centers", ""),
                        MenuNode::item("ps.layer.align.bottom_edges", "Bottom Edges", ""),
                        MenuNode::item("ps.layer.align.left_edges", "Left Edges", ""),
                        MenuNode::item(
                            "ps.layer.align.horizontal_centers",
                            "Horizontal Centers",
                            "",
                        ),
                        MenuNode::item("ps.layer.align.right_edges", "Right Edges", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Distribute",
                    vec![
                        MenuNode::item("ps.layer.distribute.top_edges", "Top Edges", ""),
                        MenuNode::item(
                            "ps.layer.distribute.vertical_centers",
                            "Vertical Centers",
                            "",
                        ),
                        MenuNode::item("ps.layer.distribute.bottom_edges", "Bottom Edges", ""),
                        MenuNode::item("ps.layer.distribute.left_edges", "Left Edges", ""),
                        MenuNode::item(
                            "ps.layer.distribute.horizontal_centers",
                            "Horizontal Centers",
                            "",
                        ),
                        MenuNode::item("ps.layer.distribute.right_edges", "Right Edges", ""),
                        MenuNode::item("ps.layer.distribute.horizontally", "Horizontally", ""),
                        MenuNode::item("ps.layer.distribute.vertically", "Vertically", ""),
                    ],
                ),
                MenuNode::Separator,
                MenuNode::item("ps.layer.lock_layers", "Lock Layers…", "/"),
                MenuNode::item("ps.layer.link_layers", "Link Layers", ""),
                MenuNode::item("ps.layer.select_linked_layers", "Select Linked Layers", ""),
                MenuNode::Separator,
                MenuNode::item("ps.layer.merge_layers", "Merge Layers", "E"),
                MenuNode::item("ps.layer.merge_visible", "Merge Visible", "E"),
                MenuNode::item("ps.layer.stamp_down", "Stamp Down", "E"),
                MenuNode::item("ps.layer.stamp_visible", "Stamp Visible", "E"),
                MenuNode::item("ps.layer.flatten_image", "Flatten Image", ""),
                MenuNode::Separator,
                MenuNode::submenu(
                    "Matting",
                    vec![
                        MenuNode::item(
                            "ps.layer.matting.color_decontaminate",
                            "Color Decontaminate…",
                            "",
                        ),
                        MenuNode::item("ps.layer.matting.defringe", "Defringe…", ""),
                        MenuNode::item("layer.remove_black_matte", "Remove Black Matte", ""),
                        MenuNode::item("layer.remove_white_matte", "Remove White Matte", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Russet Adjustments",
                    vec![
                        MenuNode::item("layer.adj_bw", "Black & White", ""),
                        MenuNode::item(
                            "ps.layer.photato_adjustments.exposure_plus1",
                            "Exposure +1",
                            "",
                        ),
                    ],
                ),
            ],
        ),
        MenuNode::submenu(
            "Type",
            vec![
                MenuNode::submenu(
                    "Panels",
                    vec![
                        MenuNode::item("ps.type.panels.character_panel", "Character Panel", ""),
                        MenuNode::item("ps.type.panels.paragraph_panel", "Paragraph Panel", ""),
                        MenuNode::item("ps.type.panels.glyphs_panel", "Glyphs Panel", ""),
                        MenuNode::item(
                            "ps.type.panels.character_styles_panel",
                            "Character Styles Panel",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.panels.paragraph_styles_panel",
                            "Paragraph Styles Panel",
                            "",
                        ),
                    ],
                ),
                MenuNode::submenu(
                    "Anti-Alias",
                    vec![
                        MenuNode::item("ps.type.anti_alias.none", "None", ""),
                        MenuNode::item("ps.type.anti_alias.sharp", "Sharp", ""),
                        MenuNode::item("ps.type.anti_alias.crisp", "Crisp", ""),
                        MenuNode::item("ps.type.anti_alias.strong", "Strong", ""),
                        MenuNode::item("ps.type.anti_alias.smooth", "Smooth", ""),
                        MenuNode::item("ps.type.anti_alias.mac_lcd", "Mac LCD", ""),
                        MenuNode::item("ps.type.anti_alias.mac", "Mac", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Orientation",
                    vec![
                        MenuNode::item("ps.type.orientation.horizontal", "Horizontal", ""),
                        MenuNode::item("ps.type.orientation.vertical", "Vertical", ""),
                    ],
                ),
                MenuNode::submenu(
                    "OpenType",
                    vec![
                        MenuNode::item(
                            "ps.type.opentype.standard_ligatures",
                            "Standard Ligatures",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.opentype.contextual_alternates",
                            "Contextual Alternates",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.opentype.discretionary_ligatures",
                            "Discretionary Ligatures",
                            "",
                        ),
                        MenuNode::item("ps.type.opentype.swash", "Swash", ""),
                        MenuNode::item("ps.type.opentype.oldstyle", "Oldstyle", ""),
                        MenuNode::item(
                            "ps.type.opentype.stylistic_alternates",
                            "Stylistic Alternates",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.opentype.titling_alternates",
                            "Titling Alternates",
                            "",
                        ),
                        MenuNode::item("ps.type.opentype.ornaments", "Ornaments", ""),
                        MenuNode::item("ps.type.opentype.ordinals", "Ordinals", ""),
                        MenuNode::item("ps.type.opentype.fractions", "Fractions", ""),
                        MenuNode::item(
                            "ps.type.opentype.justification_alternates",
                            "Justification Alternates",
                            "",
                        ),
                        MenuNode::item("ps.type.opentype.japanese_78", "Japanese 78", ""),
                        MenuNode::item("ps.type.opentype.japanese_expert", "Japanese Expert", ""),
                        MenuNode::item(
                            "ps.type.opentype.japanese_traditional",
                            "Japanese Traditional",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.opentype.proportional_metrics",
                            "Proportional Metrics",
                            "",
                        ),
                        MenuNode::item("ps.type.opentype.kana", "Kana", ""),
                        MenuNode::item("ps.type.opentype.roman_italics", "Roman Italics", ""),
                    ],
                ),
                MenuNode::item("ps.type.create_work_path", "Create Work Path", ""),
                MenuNode::item("ps.type.convert_to_shape", "Convert to Shape", ""),
                MenuNode::item("ps.type.rasterize_type_layer", "Rasterize Type Layer", ""),
                MenuNode::item(
                    "ps.type.convert_text_shape_type",
                    "Convert Text Shape Type",
                    "",
                ),
                MenuNode::submenu(
                    "Convert to Dynamic Text",
                    vec![
                        MenuNode::item("ps.type.convert_to_dynamic_text.block", "Block", ""),
                        MenuNode::item("ps.type.convert_to_dynamic_text.circle", "Circle", ""),
                        MenuNode::item("ps.type.convert_to_dynamic_text.arch", "Arch", ""),
                        MenuNode::item("ps.type.convert_to_dynamic_text.bow", "Bow", ""),
                    ],
                ),
                MenuNode::item("ps.type.warp_text", "Warp Text…", ""),
                MenuNode::item("ps.type.match_font", "Match Font…", ""),
                MenuNode::submenu(
                    "Font Preview Size",
                    vec![
                        MenuNode::item("ps.type.font_preview_size.none", "None", ""),
                        MenuNode::item("ps.type.font_preview_size.small", "Small", ""),
                        MenuNode::item("ps.type.font_preview_size.medium", "Medium", ""),
                        MenuNode::item("ps.type.font_preview_size.large", "Large", ""),
                        MenuNode::item("ps.type.font_preview_size.extra_large", "Extra Large", ""),
                        MenuNode::item("ps.type.font_preview_size.huge", "Huge", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Language Options",
                    vec![
                        MenuNode::item(
                            "ps.type.language_options.default_features",
                            "Default Features",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.east_asian_features",
                            "East Asian Features",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.middle_eastern_features",
                            "Middle Eastern Features",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.standard_vertical_roman_alignment",
                            "Standard Vertical Roman Alignment",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.tate_chu_yoko",
                            "Tate-chu-yoko",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.top_to_top_leading",
                            "Top-to-Top Leading",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.bottom_to_bottom_leading",
                            "Bottom-to-Bottom Leading",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.ltr_arabic_digits_123",
                            "LTR Arabic Digits - 123%",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.rtl_arabic_digits_123",
                            "RTL Arabic Digits - %123",
                            "",
                        ),
                        MenuNode::item("ps.type.language_options.hindi_digits", "Hindi Digits", ""),
                        MenuNode::item("ps.type.language_options.farsi_digits", "Farsi Digits", ""),
                        MenuNode::item("ps.type.language_options.kashidas", "Kashidas", ""),
                        MenuNode::item(
                            "ps.type.language_options.default_direction",
                            "Default Direction",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.left_to_right_character_direction",
                            "Left-to-Right Character Direction",
                            "",
                        ),
                        MenuNode::item(
                            "ps.type.language_options.right_to_left_character_direction",
                            "Right-to-Left Character Direction",
                            "",
                        ),
                    ],
                ),
                MenuNode::item(
                    "ps.type.update_all_text_layers",
                    "Update All Text Layers",
                    "",
                ),
                MenuNode::item("ps.type.manage_missing_fonts", "Manage Missing Fonts", ""),
                MenuNode::item("type.lorem", "Paste Lorem Ipsum", ""),
                MenuNode::item(
                    "ps.type.load_default_type_styles",
                    "Load Default Type Styles",
                    "",
                ),
                MenuNode::item(
                    "ps.type.save_default_type_styles",
                    "Save Default Type Styles",
                    "",
                ),
                MenuNode::item("ps.type.type_properties", "Type Properties", ""),
            ],
        ),
        MenuNode::submenu(
            "Select",
            vec![
                MenuNode::item("sel.all", "All", "A"),
                MenuNode::item("sel.deselect", "Deselect", "D"),
                MenuNode::item("sel.reselect", "Reselect", "D"),
                MenuNode::item("sel.inverse", "Inverse", "I"),
                MenuNode::Separator,
                MenuNode::item("ps.select.all_layers", "All Layers", "A"),
                MenuNode::item("ps.select.deselect_layers", "Deselect Layers", ""),
                MenuNode::item("ps.select.find_layers", "Find Layers", "F"),
                MenuNode::item("ps.select.isolate_layers", "Isolate Layers", ""),
                MenuNode::Separator,
                MenuNode::item("sel.color_range", "Color Range…", ""),
                MenuNode::item("ps.select.focus_area", "Focus Area…", ""),
                MenuNode::item("ps.select.subject", "Subject", ""),
                MenuNode::item("ps.layer.remove_background", "Remove Background", ""),
                MenuNode::item("ps.select.sky", "Sky", ""),
                MenuNode::item("sel.select_and_mask", "Select and Mask…", "R"),
                MenuNode::Separator,
                MenuNode::submenu(
                    "Modify",
                    vec![
                        MenuNode::item("sel.border", "Border…", ""),
                        MenuNode::item("ps.select.modify.smooth", "Smooth…", ""),
                        MenuNode::item("sel.expand", "Expand…", ""),
                        MenuNode::item("sel.contract", "Contract…", ""),
                        MenuNode::item("sel.feather", "Feather…", ""),
                    ],
                ),
                MenuNode::item("ps.select.grow", "Grow", ""),
                MenuNode::item("ps.select.similar", "Similar", ""),
                MenuNode::Separator,
                MenuNode::item("ps.select.transform_selection", "Transform Selection", ""),
                MenuNode::item(
                    "ps.select.edit_in_quick_mask_mode",
                    "Edit in Quick Mask Mode",
                    "",
                ),
                MenuNode::Separator,
                MenuNode::item("ps.select.load_selection", "Load Selection…", ""),
                MenuNode::item("ps.select.save_selection", "Save Selection…", ""),
            ],
        ),
        MenuNode::submenu(
            "Filter",
            vec![
                MenuNode::item("ps.filter.last_filter", "Last Filter", "F"),
                MenuNode::Separator,
                MenuNode::item(
                    "ps.filter.convert_for_smart_filters",
                    "Convert for Smart Filters",
                    "",
                ),
                MenuNode::Separator,
                MenuNode::item("ps.filter.neural_filters", "Neural Filters…", ""),
                MenuNode::item("ps.filter.filter_gallery", "Filter Gallery…", ""),
                MenuNode::item("filter.adaptive_wide_angle", "Adaptive Wide Angle…", "A"),
                MenuNode::item("filter.camera_raw", "Camera Raw Filter…", "A"),
                MenuNode::item("ps.filter.ai_denoise", "AI Denoise…", ""),
                MenuNode::item("ps.filter.ai_sharpen", "AI Sharpen…", ""),
                MenuNode::item("ps.filter.lens_correction", "Lens Correction…", "R"),
                MenuNode::item("ps.filter.liquify", "Liquify…", "X"),
                MenuNode::item("ps.filter.vanishing_point", "Vanishing Point…", "V"),
                MenuNode::Separator,
                MenuNode::submenu(
                    "Blur",
                    vec![
                        MenuNode::item("filter.average", "Average", ""),
                        MenuNode::item("filter.blur3", "Blur", ""),
                        MenuNode::item("filter.blur_more", "Blur More", ""),
                        MenuNode::item("filter.box_blur", "Box Blur…", ""),
                        MenuNode::item("filter.gaussian_blur", "Gaussian Blur…", ""),
                        MenuNode::item("filter.lens_blur", "Lens Blur…", ""),
                        MenuNode::item("filter.motion_blur", "Motion Blur…", ""),
                        MenuNode::item("ps.filter.blur.radial_blur", "Radial Blur…", ""),
                        MenuNode::item("ps.filter.blur.shape_blur", "Shape Blur…", ""),
                        MenuNode::item("filter.smart_blur", "Smart Blur…", ""),
                        MenuNode::item("filter.surface_blur", "Surface Blur…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Blur Gallery",
                    vec![
                        MenuNode::item("filter.field_blur", "Field Blur…", ""),
                        MenuNode::item("filter.iris_blur", "Iris Blur…", ""),
                        MenuNode::item("filter.tilt_shift", "Tilt-Shift…", ""),
                        MenuNode::item("filter.path_blur", "Path Blur…", ""),
                        MenuNode::item("filter.spin_blur", "Spin Blur…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Distort",
                    vec![
                        MenuNode::item("filter.displace", "Displace…", ""),
                        MenuNode::item("filter.pinch", "Pinch…", ""),
                        MenuNode::item("filter.polar", "Polar Coordinates…", ""),
                        MenuNode::item("filter.ripple", "Ripple…", ""),
                        MenuNode::item("filter.shear", "Shear…", ""),
                        MenuNode::item("filter.spherize", "Spherize…", ""),
                        MenuNode::item("filter.twirl", "Twirl…", ""),
                        MenuNode::item("filter.wave", "Wave…", ""),
                        MenuNode::item("filter.zigzag", "ZigZag…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Noise",
                    vec![
                        MenuNode::item("filter.add_noise", "Add Noise…", ""),
                        MenuNode::item("filter.despeckle", "Despeckle", ""),
                        MenuNode::item("filter.dust", "Dust & Scratches…", ""),
                        MenuNode::item("filter.median", "Median…", ""),
                        MenuNode::item("filter.reduce_noise", "Reduce Noise…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Pixelate",
                    vec![
                        MenuNode::item("filter.color_halftone", "Color Halftone…", ""),
                        MenuNode::item("filter.crystallize", "Crystallize…", ""),
                        MenuNode::item("filter.facet", "Facet", ""),
                        MenuNode::item("filter.fragment", "Fragment", ""),
                        MenuNode::item("filter.mezzotint", "Mezzotint…", ""),
                        MenuNode::item("filter.mosaic", "Mosaic…", ""),
                        MenuNode::item("filter.pointillize", "Pointillize…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Render",
                    vec![
                        MenuNode::item("ps.filter.render.flame", "Flame…", ""),
                        MenuNode::item("ps.filter.render.picture_frame", "Picture Frame…", ""),
                        MenuNode::item("ps.filter.render.tree", "Tree…", ""),
                        MenuNode::item("filter.clouds", "Clouds", ""),
                        MenuNode::item("filter.difference_clouds", "Difference Clouds", ""),
                        MenuNode::item("filter.fibers", "Fibers…", ""),
                        MenuNode::item("filter.lens_flare", "Lens Flare…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Sharpen",
                    vec![
                        MenuNode::item("filter.sharpen", "Sharpen", ""),
                        MenuNode::item("filter.sharpen_edges", "Sharpen Edges", ""),
                        MenuNode::item("filter.sharpen_more", "Sharpen More", ""),
                        MenuNode::item("filter.smart_sharpen", "Smart Sharpen…", ""),
                        MenuNode::item("filter.usm", "Unsharp Mask…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Stylize",
                    vec![
                        MenuNode::item("filter.diffuse", "Diffuse…", ""),
                        MenuNode::item("filter.emboss", "Emboss…", ""),
                        MenuNode::item("filter.extrude", "Extrude…", ""),
                        MenuNode::item("filter.find_edges", "Find Edges", ""),
                        MenuNode::item("filter.oil_paint", "Oil Paint…", ""),
                        MenuNode::item("filter.solarize", "Solarize", ""),
                        MenuNode::item("filter.tiles", "Tiles…", ""),
                        MenuNode::item("filter.trace_contour", "Trace Contour…", ""),
                        MenuNode::item("filter.wind", "Wind…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Video",
                    vec![
                        MenuNode::item("filter.de_interlace", "De-Interlace…", ""),
                        MenuNode::item("filter.ntsc_colors", "NTSC Colors", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Other",
                    vec![
                        MenuNode::item("ps.filter.other.custom", "Custom…", ""),
                        MenuNode::item("filter.high_pass", "High Pass…", ""),
                        MenuNode::item("filter.hsb_hsl", "HSB/HSL", ""),
                        MenuNode::item("ps.filter.other.maximum", "Maximum…", ""),
                        MenuNode::item("ps.filter.other.minimum", "Minimum…", ""),
                        MenuNode::item("ps.filter.other.offset", "Offset…", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Russet",
                    vec![
                        MenuNode::item("filter.relight", "Relight…", ""),
                        MenuNode::item("filter.lighting_effects", "Lighting Effects…", ""),
                    ],
                ),
                MenuNode::Separator,
                MenuNode::submenu("Filter Gallery (All 47)", build_filter_gallery_47_nodes()),
                MenuNode::submenu(
                    "Neural Filters (Local AI)",
                    vec![
                        MenuNode::item("filter.neural.skin", "Skin Smoothing", ""),
                        MenuNode::item("filter.neural.style", "Style Transfer", ""),
                        MenuNode::item("filter.neural.colorize", "Colorize (AI)", ""),
                        MenuNode::item("filter.neural.super_zoom", "Super Zoom (2× Upscale)", ""),
                        MenuNode::item("filter.neural.depth_blur", "Depth Blur", ""),
                    ],
                ),
            ],
        ),
        MenuNode::submenu(
            "View",
            vec![
                MenuNode::submenu(
                    "Proof Setup",
                    vec![
                        MenuNode::item("ps.view.proof_setup.custom", "Custom…", ""),
                        MenuNode::item("ps.view.proof_setup.working_cmyk", "Working CMYK", ""),
                        MenuNode::item(
                            "ps.view.proof_setup.working_cyan_plate",
                            "Working Cyan Plate",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.proof_setup.working_magenta_plate",
                            "Working Magenta Plate",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.proof_setup.working_yellow_plate",
                            "Working Yellow Plate",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.proof_setup.working_black_plate",
                            "Working Black Plate",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.proof_setup.working_cmy_plates",
                            "Working CMY Plates",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.proof_setup.legacy_macintosh_rgb_gamma_1_8",
                            "Legacy Macintosh RGB (Gamma 1.8)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.proof_setup.internet_standard_rgb_srgb",
                            "Internet Standard RGB (sRGB)",
                            "",
                        ),
                        MenuNode::item("ps.view.proof_setup.monitor_rgb", "Monitor RGB", ""),
                        MenuNode::item(
                            "ps.view.proof_setup.color_blindness_protanopia_type",
                            "Color Blindness - Protanopia-type",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.proof_setup.color_blindness_deuteranopia_type",
                            "Color Blindness - Deuteranopia-type",
                            "",
                        ),
                    ],
                ),
                MenuNode::item("ps.view.proof_colors", "Proof Colors", "Y"),
                MenuNode::item("ps.view.gamut_warning", "Gamut Warning", "Y"),
                MenuNode::submenu(
                    "Pixel Aspect Ratio",
                    vec![
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.custom_pixel_aspect_ratio",
                            "Custom Pixel Aspect Ratio…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.delete_pixel_aspect_ratio",
                            "Delete Pixel Aspect Ratio…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.reset_pixel_aspect_ratios",
                            "Reset Pixel Aspect Ratios…",
                            "",
                        ),
                        MenuNode::item("ps.view.pixel_aspect_ratio.square", "Square", ""),
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.d1_dv_ntsc_0_91",
                            "D1/DV NTSC (0.91)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.d1_dv_pal_1_09",
                            "D1/DV PAL (1.09)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.d1_dv_ntsc_widescreen_1_21",
                            "D1/DV NTSC Widescreen (1.21)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.hdv_1080_dvcpro_hd_720_1_33",
                            "HDV 1080/DVCPRO HD 720 (1.33)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.d1_dv_pal_widescreen_1_46",
                            "D1/DV PAL Widescreen (1.46)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.anamorphic_2_1_2",
                            "Anamorphic 2:1 (2)",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.pixel_aspect_ratio.dvcpro_hd_1080_1_5",
                            "DVCPRO HD 1080 (1.5)",
                            "",
                        ),
                    ],
                ),
                MenuNode::item(
                    "ps.view.pixel_aspect_ratio_correction",
                    "Pixel Aspect Ratio Correction",
                    "",
                ),
                MenuNode::item(
                    "ps.view.32_bit_preview_options",
                    "32-bit Preview Options…",
                    "",
                ),
                MenuNode::item("view.zoom_in", "Zoom In", "+"),
                MenuNode::item("view.zoom_out", "Zoom Out", "-"),
                MenuNode::item("view.fit", "Fit on Screen", "0"),
                MenuNode::item(
                    "ps.view.fit_layer_s_on_screen",
                    "Fit Layer(s) on Screen",
                    "",
                ),
                MenuNode::item(
                    "ps.view.fit_artboard_on_screen",
                    "Fit Artboard on Screen",
                    "",
                ),
                MenuNode::item("view.100", "100%", "1"),
                MenuNode::item("view.200", "200%", ""),
                MenuNode::item("ps.view.print_size", "Print Size", ""),
                MenuNode::item("ps.view.actual_size", "Actual Size", ""),
                MenuNode::item("ps.view.flip_horizontal", "Flip Horizontal", ""),
                MenuNode::item("ps.view.pattern_preview", "Pattern Preview", ""),
                MenuNode::submenu(
                    "Screen Mode",
                    vec![
                        MenuNode::item("view.screen_standard", "Standard Screen Mode", ""),
                        MenuNode::item(
                            "view.screen_full_menus",
                            "Full Screen Mode With Menu Bar",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.screen_mode.full_screen_mode",
                            "Full Screen Mode",
                            "",
                        ),
                    ],
                ),
                MenuNode::Separator,
                MenuNode::item("ps.view.extras", "Extras", "H"),
                MenuNode::submenu(
                    "Show",
                    vec![
                        MenuNode::item("ps.view.show.layer_edges", "Layer Edges", ""),
                        MenuNode::item("ps.view.show.selection_edges", "Selection Edges", ""),
                        MenuNode::item("ps.view.show.target_path", "Target Path", "H"),
                        MenuNode::item("ps.view.show.grid", "Grid", "'"),
                        MenuNode::item("ps.view.show.guides", "Guides", ";"),
                        MenuNode::item("ps.view.show.canvas_guides", "Canvas Guides", ""),
                        MenuNode::item("ps.view.show.artboard_guides", "Artboard Guides", ""),
                        MenuNode::item("ps.view.show.artboard_names", "Artboard Names", ""),
                        MenuNode::item("ps.view.show.count", "Count", ""),
                        MenuNode::item("ps.view.show.smart_guides", "Smart Guides", ""),
                        MenuNode::item("ps.view.show.slices", "Slices", ""),
                        MenuNode::item("ps.view.show.notes", "Notes", ""),
                        MenuNode::item("ps.view.show.pixel_grid", "Pixel Grid", ""),
                        MenuNode::item(
                            "ps.view.show.pattern_preview_tile_bounds",
                            "Pattern Preview Tile Bounds",
                            "",
                        ),
                        MenuNode::item("ps.view.show.mesh", "Mesh", ""),
                        MenuNode::item("ps.view.show.edit_pins", "Edit Pins", ""),
                        MenuNode::item("ps.view.show.all", "All", ""),
                        MenuNode::item("ps.view.show.none", "None", ""),
                        MenuNode::item(
                            "ps.view.show.show_extras_options",
                            "Show Extras Options…",
                            "",
                        ),
                    ],
                ),
                MenuNode::Separator,
                MenuNode::item("ps.view.rulers", "Rulers", "R"),
                MenuNode::item("ps.view.snap", "Snap", ";"),
                MenuNode::submenu(
                    "Snap To",
                    vec![
                        MenuNode::item("ps.view.snap_to.guides", "Guides", ""),
                        MenuNode::item("ps.view.snap_to.grid", "Grid", ""),
                        MenuNode::item("ps.view.snap_to.layers", "Layers", ""),
                        MenuNode::item("ps.view.snap_to.slices", "Slices", ""),
                        MenuNode::item("ps.view.snap_to.document_bounds", "Document Bounds", ""),
                        MenuNode::item("ps.view.snap_to.all", "All", ""),
                        MenuNode::item("ps.view.snap_to.none", "None", ""),
                    ],
                ),
                MenuNode::submenu(
                    "Guides",
                    vec![
                        MenuNode::item(
                            "ps.view.guides.edit_selected_guides",
                            "Edit Selected Guides",
                            "",
                        ),
                        MenuNode::item("ps.view.guides.lock_guides", "Lock Guides", ";"),
                        MenuNode::item("ps.view.guides.clear_guides", "Clear Guides", ""),
                        MenuNode::item(
                            "ps.view.guides.clear_selected_guides",
                            "Clear Selected Guides",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.guides.clear_selected_artboard_guides",
                            "Clear Selected Artboard Guides",
                            "",
                        ),
                        MenuNode::item(
                            "ps.view.guides.clear_canvas_guides",
                            "Clear Canvas Guides",
                            "",
                        ),
                        MenuNode::item("ps.view.guides.new_guide", "New Guide…", ""),
                        MenuNode::item("ps.view.guides.new_guide_layout", "New Guide Layout…", ""),
                        MenuNode::item(
                            "ps.view.guides.new_guides_from_shape",
                            "New Guides From Shape",
                            "",
                        ),
                    ],
                ),
                MenuNode::item("ps.view.lock_slices", "Lock Slices", ""),
                MenuNode::item("ps.view.clear_slices", "Clear Slices", ""),
                MenuNode::Separator,
                MenuNode::item(
                    "ps.view.quick_compare",
                    "Quick Compare (Split Original)",
                    "\\",
                ),
                MenuNode::item("ps.view.quiet_mode", "Quiet Mode", ""),
                MenuNode::submenu(
                    "Menu Bars",
                    vec![
                        MenuNode::MenuBarToggle { is_global: true },
                        MenuNode::MenuBarToggle { is_global: false },
                    ],
                ),
            ],
        ),
        MenuNode::submenu(
            "Plugins",
            vec![MenuNode::item(
                "ps.plugins.plugins_panel",
                "Plugins Panel",
                "",
            )],
        ),
        MenuNode::submenu(
            "Window",
            vec![
                MenuNode::submenu(
                    "Arrange",
                    vec![
                        MenuNode::item(
                            "ps.window.arrange.tile_all_vertically",
                            "Tile All Vertically",
                            "",
                        ),
                        MenuNode::item(
                            "ps.window.arrange.tile_all_horizontally",
                            "Tile All Horizontally",
                            "",
                        ),
                        MenuNode::item("ps.window.arrange.2_up_horizontal", "2-up Horizontal", ""),
                        MenuNode::item("ps.window.arrange.2_up_vertical", "2-up Vertical", ""),
                        MenuNode::item("ps.window.arrange.3_up_horizontal", "3-up Horizontal", ""),
                        MenuNode::item("ps.window.arrange.3_up_vertical", "3-up Vertical", ""),
                        MenuNode::item("ps.window.arrange.3_up_stacked", "3-up Stacked", ""),
                        MenuNode::item("ps.window.arrange.4_up", "4-up", ""),
                        MenuNode::item("ps.window.arrange.6_up", "6-up", ""),
                        MenuNode::item(
                            "ps.window.arrange.consolidate_all_to_tabs",
                            "Consolidate All to Tabs",
                            "",
                        ),
                        MenuNode::item("ps.window.arrange.cascade", "Cascade", ""),
                        MenuNode::item("ps.window.arrange.tile", "Tile", ""),
                        MenuNode::item("ps.window.arrange.float_in_window", "Float in Window", ""),
                        MenuNode::item(
                            "ps.window.arrange.float_all_in_windows",
                            "Float All in Windows",
                            "",
                        ),
                        MenuNode::item("ps.window.arrange.match_zoom", "Match Zoom", ""),
                        MenuNode::item("ps.window.arrange.match_location", "Match Location", ""),
                        MenuNode::item("ps.window.arrange.match_rotation", "Match Rotation", ""),
                        MenuNode::item("ps.window.arrange.match_all", "Match All", ""),
                        MenuNode::item("ps.window.arrange.new_window", "New Window", ""),
                        MenuNode::item("ps.window.arrange.minimize", "Minimize", "M"),
                        MenuNode::item(
                            "ps.window.arrange.bring_all_to_front",
                            "Bring All to Front",
                            "",
                        ),
                    ],
                ),
                MenuNode::submenu(
                    "Workspace",
                    vec![
                        MenuNode::item(
                            "ps.window.workspace.essentials_default",
                            "Essentials (Default)",
                            "",
                        ),
                        MenuNode::item("ps.window.workspace.motion", "Motion", ""),
                        MenuNode::item("ps.window.workspace.painting", "Painting", ""),
                        MenuNode::item("ps.window.workspace.photography", "Photography", ""),
                        MenuNode::item(
                            "ps.window.workspace.graphic_and_web",
                            "Graphic and Web",
                            "",
                        ),
                        MenuNode::item(
                            "ps.window.workspace.reset_essentials",
                            "Reset Essentials",
                            "",
                        ),
                        MenuNode::item("ps.window.workspace.new_workspace", "New Workspace…", ""),
                        MenuNode::item(
                            "ps.window.workspace.delete_workspace",
                            "Delete Workspace…",
                            "",
                        ),
                        MenuNode::item(
                            "ps.window.workspace.keyboard_shortcuts_and_menus",
                            "Keyboard Shortcuts & Menus…",
                            "",
                        ),
                        MenuNode::item("ps.window.workspace.lock_workspace", "Lock Workspace", ""),
                    ],
                ),
                MenuNode::Separator,
                MenuNode::item("window.actions", "Actions", ""),
                MenuNode::item("window.workflow_flowchart", "Workflow Flowchart…", ""),
                MenuNode::item("window.adjustments", "Adjustments", ""),
                MenuNode::item("window.brush_settings", "Brush Settings", ""),
                MenuNode::item("ps.window.brushes", "Brushes", ""),
                MenuNode::item("ps.window.canvas_hud", "Canvas HUD", ""),
                MenuNode::item("window.channels", "Channels", ""),
                MenuNode::item("window.character", "Character", ""),
                MenuNode::item("ps.window.character_styles", "Character Styles", ""),
                MenuNode::item("ps.window.clone_source", "Clone Source", ""),
                MenuNode::item("window.color", "Color", ""),
                MenuNode::item("ps.window.comments", "Comments", ""),
                MenuNode::item("ps.window.glyphs", "Glyphs", ""),
                MenuNode::item("window.gradients", "Gradients", ""),
                MenuNode::item("window.histogram", "Histogram", ""),
                MenuNode::item("window.history", "History", ""),
                MenuNode::item("window.info", "Info", ""),
                MenuNode::item("window.layer_comps", "Layer Comps", ""),
                MenuNode::item("window.layers", "Layers", ""),
                MenuNode::item("window.libraries", "Libraries", ""),
                MenuNode::item("ps.window.materials", "Materials", ""),
                MenuNode::item("ps.window.measurement_log", "Measurement Log", ""),
                MenuNode::item("window.navigator", "Navigator", ""),
                MenuNode::item("ps.window.notes", "Notes", ""),
                MenuNode::item("ps.window.paragraph", "Paragraph", ""),
                MenuNode::item("ps.window.paragraph_styles", "Paragraph Styles", ""),
                MenuNode::item("window.paths", "Paths", ""),
                MenuNode::item("window.patterns", "Patterns", ""),
                MenuNode::item("window.properties", "Properties", ""),
                MenuNode::item("ps.window.shapes", "Shapes", ""),
                MenuNode::item("ps.window.styles", "Styles", ""),
                MenuNode::item("window.swatches", "Swatches", ""),
                MenuNode::item("ps.window.timeline", "Timeline", ""),
                MenuNode::item("ps.window.tool_presets", "Tool Presets", ""),
                MenuNode::item("ps.window.version_history", "Version History", ""),
                MenuNode::Separator,
                MenuNode::item("ps.window.application_frame", "Application Frame", ""),
                MenuNode::item("ps.window.options", "Options", ""),
                MenuNode::item("ps.window.tools", "Tools", ""),
                MenuNode::item("ps.window.contextual_task_bar", "Contextual Task Bar", ""),
                MenuNode::Separator,
                MenuNode::item("window.helper", "Workflow Guide (Intelligent Helper)", ""),
                MenuNode::submenu(
                    "Menu Bars",
                    vec![
                        MenuNode::MenuBarToggle { is_global: true },
                        MenuNode::MenuBarToggle { is_global: false },
                    ],
                ),
            ],
        ),
        MenuNode::submenu(
            "Help",
            vec![
                MenuNode::item("ps.help.photato_help", "Russet Help…", "/"),
                MenuNode::item("ps.help.hands_on_tutorials", "Hands-on Tutorials…", ""),
                MenuNode::item("ps.help.what_s_new", "What's New…", ""),
                MenuNode::item("ps.help.system_info", "System Info…", ""),
                MenuNode::item("ps.help.copy_diagnostics", "Copy Diagnostics Bundle", ""),
                MenuNode::item("ps.help.gpu_compatibility", "GPU Compatibility…", ""),
                MenuNode::item(
                    "ps.help.workspace_feature_map",
                    "Workspace Feature Map…",
                    "",
                ),
                MenuNode::item(
                    "ps.help.port_status_and_shortcuts",
                    "Port Status & Shortcuts",
                    "",
                ),
                MenuNode::item(
                    "ps.help.open_source_and_credits",
                    "Open Source & Credits…",
                    "",
                ),
                MenuNode::item(
                    "ps.help.photato_automation_api",
                    "Russet Automation API…",
                    "",
                ),
            ],
        ),
    ]
}

fn build_filter_gallery_47_nodes() -> Vec<MenuNode> {
    let groups: &[(&str, &[(&str, &str)])] = &[
        (
            "Artistic",
            &[
                ("filter.fg.colored_pencil", "Colored Pencil"),
                ("filter.fg.cutout", "Cutout"),
                ("filter.fg.dry_brush", "Dry Brush"),
                ("filter.fg.film_grain", "Film Grain"),
                ("filter.fg.fresco", "Fresco"),
                ("filter.fg.neon_glow", "Neon Glow"),
                ("filter.fg.paint_daubs", "Paint Daubs"),
                ("filter.fg.palette_knife", "Palette Knife"),
                ("filter.fg.plastic_wrap", "Plastic Wrap"),
                ("filter.fg.poster_edges", "Poster Edges"),
                ("filter.fg.rough_pastels", "Rough Pastels"),
                ("filter.fg.smudge_stick", "Smudge Stick"),
                ("filter.fg.sponge", "Sponge"),
                ("filter.fg.underpainting", "Underpainting"),
                ("filter.fg.watercolor", "Watercolor"),
            ],
        ),
        (
            "Brush Strokes",
            &[
                ("filter.fg.accented_edges", "Accented Edges"),
                ("filter.fg.angled_strokes", "Angled Strokes"),
                ("filter.fg.crosshatch", "Crosshatch"),
                ("filter.fg.dark_strokes", "Dark Strokes"),
                ("filter.fg.ink_outlines", "Ink Outlines"),
                ("filter.fg.spatter", "Spatter"),
                ("filter.fg.sprayed_strokes", "Sprayed Strokes"),
                ("filter.fg.sumi_e", "Sumi-e"),
            ],
        ),
        (
            "Distort",
            &[
                ("filter.fg.diffuse_glow", "Diffuse Glow"),
                ("filter.fg.glass", "Glass"),
                ("filter.fg.ocean_ripple", "Ocean Ripple"),
            ],
        ),
        (
            "Sketch",
            &[
                ("filter.fg.bas_relief", "Bas Relief"),
                ("filter.fg.chalk_charcoal", "Chalk & Charcoal"),
                ("filter.fg.charcoal", "Charcoal"),
                ("filter.fg.chrome", "Chrome"),
                ("filter.fg.conte_crayon", "Conté Crayon"),
                ("filter.fg.graphic_pen", "Graphic Pen"),
                ("filter.fg.halftone_pattern", "Halftone Pattern"),
                ("filter.fg.note_paper", "Note Paper"),
                ("filter.fg.photocopy", "Photocopy"),
                ("filter.fg.plaster", "Plaster"),
                ("filter.fg.reticulation", "Reticulation"),
                ("filter.fg.stamp", "Stamp"),
                ("filter.fg.torn_edges", "Torn Edges"),
                ("filter.fg.water_paper", "Water Paper"),
            ],
        ),
        ("Stylize", &[("filter.fg.glowing_edges", "Glowing Edges")]),
        (
            "Texture",
            &[
                ("filter.fg.craquelure", "Craquelure"),
                ("filter.fg.grain", "Grain"),
                ("filter.fg.mosaic_tiles", "Mosaic Tiles"),
                ("filter.fg.patchwork", "Patchwork"),
                ("filter.fg.stained_glass", "Stained Glass"),
                ("filter.fg.texturizer", "Texturizer"),
            ],
        ),
    ];
    groups
        .iter()
        .map(|&(gname, items)| {
            MenuNode::submenu(
                gname,
                items
                    .iter()
                    .map(|&(id, lbl)| MenuNode::item(id, lbl, ""))
                    .collect(),
            )
        })
        .collect()
}
