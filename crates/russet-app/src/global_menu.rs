//! Native OS Global Menu Bar controller & unified 12-menu command dispatcher.
//!
//! Cross-platform architecture (x64 & ARM64):
//! - **macOS**: Real top-of-screen Global Menu Bar (`muda::Menu::init_for_nsapp` / `remove_for_nsapp`)
//! - **Windows**: Real native Win32 top window menu bar (`muda::Menu::init_for_hwnd` / `show_for_hwnd` / `hide_for_hwnd`)
//! - **Linux**: Handled by a dedicated top-of-frame Global Menu Bar strip in `menus.rs` (zero GTK window coupling)
//!
//! Strict invariant enforced everywhere: at least one menu bar (`Global` or `In-App`) is ALWAYS active,
//! while both can be active simultaneously.

use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use russet_ai::{
    remove_background, segment_sky, segment_subject, super_resolve, CloudImageProvider,
};
use russet_core::{
    AdjustmentSpec, BlendMode, ColorMode, LayerContent, Pixel, PixelDepth, SelectionMask,
};
use russet_gpu::ComputeBackend;
use russet_imaging::{
    blur_3x3, composite_document, desaturate, equalize, find_edges, sharpen_3x3, sharpen_more_3x3,
    solarize, BlackWhiteWeights, PolarMode, ResamplingMethod, RippleSize, SphereMode, ZigZagStyle,
};

use crate::gui::RussetApp;
use crate::state::{
    ActiveDialog, ActiveTool, BotDockTab, FillChoice, MidDockTab, SecondaryDrawer,
    SelectionModifyKind, TopDockTab,
};

#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::sync::{Mutex, OnceLock};

#[cfg(any(target_os = "macos", target_os = "windows"))]
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

#[cfg(any(target_os = "macos", target_os = "windows"))]
static PENDING_MENU_EVENTS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn event_queue() -> &'static Mutex<Vec<String>> {
    PENDING_MENU_EVENTS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Manages the native OS Global Menu Bar across macOS, Windows, and Linux.
pub struct GlobalMenuController {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    full_menu: Menu,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    chk_global_items: Vec<CheckMenuItem>,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    chk_in_app_items: Vec<CheckMenuItem>,
    #[cfg(target_os = "windows")]
    hwnd: Option<isize>,
    #[cfg(target_os = "windows")]
    hwnd_initialized: bool,
    global_attached: bool,
}

impl GlobalMenuController {
    /// Returns `true` when the OS provides a native Global Menu Bar (`muda` on macOS & Windows).
    pub fn has_native_os_menu() -> bool {
        cfg!(any(target_os = "macos", target_os = "windows"))
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub fn new(
        ctx: egui::Context,
        show_global: bool,
        show_in_app: bool,
        _hwnd: Option<isize>,
    ) -> Self {
        // Wake egui immediately whenever any native OS Global Menu item is clicked
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            if let Ok(mut q) = event_queue().lock() {
                q.push(ev.id.0);
            }
            ctx.request_repaint();
        }));

        let (full_menu, chk_global_items, chk_in_app_items) =
            build_native_12_menus(show_global, show_in_app);

        let mut ctrl = Self {
            full_menu,
            chk_global_items,
            chk_in_app_items,
            #[cfg(target_os = "windows")]
            hwnd: _hwnd,
            #[cfg(target_os = "windows")]
            hwnd_initialized: false,
            global_attached: false,
        };
        ctrl.apply_visibility(show_global, show_in_app);
        ctrl
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    pub fn new(
        _ctx: egui::Context,
        show_global: bool,
        _show_in_app: bool,
        _hwnd: Option<isize>,
    ) -> Self {
        Self {
            global_attached: show_global,
        }
    }

    /// Synchronizes native Global Menu visibility & checkmarks with `(show_global, show_in_app)`.
    pub fn apply_visibility(&mut self, show_global: bool, show_in_app: bool) {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            for item in &self.chk_global_items {
                item.set_checked(show_global);
                // Cannot uncheck Global Menu if In-App Menu is off (invariant: at least one active)
                item.set_enabled(!show_global || show_in_app);
            }
            for item in &self.chk_in_app_items {
                item.set_checked(show_in_app);
                // Cannot uncheck In-App Menu if Global Menu is off (invariant: at least one active)
                item.set_enabled(!show_in_app || show_global);
            }
        }

        #[cfg(target_os = "macos")]
        {
            if show_global && !self.global_attached {
                self.full_menu.init_for_nsapp();
                self.global_attached = true;
            } else if !show_global && self.global_attached {
                self.full_menu.remove_for_nsapp();
                self.global_attached = false;
            }
        }

        #[cfg(target_os = "windows")]
        {
            if let Some(hwnd) = self.hwnd {
                if !self.hwnd_initialized {
                    let _ = unsafe { self.full_menu.init_for_hwnd(hwnd) };
                    self.hwnd_initialized = true;
                    self.global_attached = true;
                }
                if show_global {
                    let _ = unsafe { self.full_menu.show_for_hwnd(hwnd) };
                    self.global_attached = true;
                } else {
                    let _ = unsafe { self.full_menu.hide_for_hwnd(hwnd) };
                    self.global_attached = false;
                }
            }
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = show_in_app;
            self.global_attached = show_global;
        }
    }

    /// Drains any pending native OS Global Menu clicks since last frame.
    pub fn drain_events(&self) -> Vec<String> {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            if let Ok(mut q) = event_queue().lock() {
                return std::mem::take(&mut *q);
            }
        }
        Vec::new()
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn mi(id: &str, text: &str) -> MenuItem {
    MenuItem::with_id(id, text, true, None)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn sep() -> PredefinedMenuItem {
    PredefinedMenuItem::separator()
}

/// Builds the exact 12-menu Photoshop/Photato hierarchy for the native OS Global Menu Bar.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn build_native_12_menus(
    show_global: bool,
    show_in_app: bool,
) -> (Menu, Vec<CheckMenuItem>, Vec<CheckMenuItem>) {
    let menu = Menu::new();
    let mut chk_globals = Vec::new();
    let mut chk_in_apps = Vec::new();

    // 1. Russet (App Menu)
    let settings_sub = Submenu::new("Settings…", true);
    let _ = settings_sub.append_items(&[
        &mi("app.settings_ai", "OpenRouter / OpenUncensored AI…"),
        &mi("app.settings_api", "Local Automation API & Web Studios…"),
        &mi("app.settings_profile", "Color Settings / Convert Profile…"),
        &mi("app.settings_sysinfo", "GPU & System Info…"),
    ]);
    let app_menu = Submenu::new("Russet", true);
    let _ = app_menu.append_items(&[
        &mi("help.about", "About Russet…"),
        &sep(),
        &settings_sub,
        &sep(),
        &mi("app.quit", "Quit Russet"),
    ]);

    // 2. File
    let export_sub = Submenu::new("Export", true);
    let _ = export_sub.append_items(&[
        &mi("file.quick_png", "Quick Export as PNG"),
        &mi("file.export_as", "Export As…"),
        &mi("file.save_as", "Export Layers to PSD…"),
    ]);
    let scripts_sub = Submenu::new("Scripts", true);
    let _ = scripts_sub.append_items(&[
        &mi("file.image_processor", "Image Processor… (Batch Folder)"),
        &sep(),
        &mi("layer.delete_empty", "Delete All Empty Layers"),
        &mi("layer.flatten_masks", "Flatten All Masks"),
    ]);
    let file_menu = Submenu::new("File", true);
    let _ = file_menu.append_items(&[
        &mi("file.new", "New…"),
        &mi("file.new_clipboard", "New from Clipboard"),
        &mi("file.open", "Open…"),
        &sep(),
        &mi("file.close", "Close"),
        &mi("file.close_others", "Close Others"),
        &mi("file.save", "Save"),
        &mi("file.save_as", "Save As…"),
        &sep(),
        &export_sub,
        &sep(),
        &mi("file.place_embedded", "Place Embedded…"),
        &sep(),
        &scripts_sub,
        &sep(),
        &mi("help.sysinfo", "File Info…"),
    ]);

    // 3. Edit
    let transform_sub = Submenu::new("Transform", true);
    let _ = transform_sub.append_items(&[
        &mi("image.rot180", "Rotate 180°"),
        &mi("image.rot90cw", "Rotate 90° Clockwise"),
        &mi("image.rot90ccw", "Rotate 90° Counter Clockwise"),
        &sep(),
        &mi("image.flip_h", "Flip Horizontal"),
        &mi("image.flip_v", "Flip Vertical"),
    ]);
    let edit_menu = Submenu::new("Edit", true);
    let _ = edit_menu.append_items(&[
        &mi("edit.undo", "Undo"),
        &mi("edit.redo", "Redo"),
        &sep(),
        &mi("edit.cut", "Cut"),
        &mi("edit.copy", "Copy"),
        &mi("edit.paste", "Paste"),
        &mi("edit.clear", "Clear"),
        &sep(),
        &mi("edit.fill", "Fill…"),
        &mi("edit.content_aware_fill", "Content-Aware Fill…"),
        &mi("edit.stroke", "Stroke…"),
        &mi(
            "edit.gen_fill",
            "Generative Fill… (OpenRouter / OpenUncensored)",
        ),
        &mi("edit.prompt_edit", "Prompt to Edit…"),
        &sep(),
        &mi("edit.free_transform", "Free Transform"),
        &transform_sub,
        &sep(),
        &mi("app.settings_profile", "Convert to Profile…"),
        &mi(
            "edit.import_preset",
            "Import Adobe Preset (.abr / .grd / .pat / .aco / .ase)…",
        ),
    ]);

    // 4. Image
    let mode_sub = Submenu::new("Mode", true);
    let _ = mode_sub.append_items(&[
        &mi("image.mode_rgb", "RGB Color"),
        &mi("image.mode_gray", "Grayscale"),
        &mi("image.mode_cmyk", "CMYK Color"),
        &mi("image.mode_lab", "Lab Color"),
        &sep(),
        &mi("image.depth_8", "8 Bits/Channel"),
        &mi("image.depth_16", "16 Bits/Channel"),
        &mi("image.depth_32", "32 Bits/Channel (HDR)"),
    ]);
    let adj_sub = Submenu::new("Adjustments", true);
    let _ = adj_sub.append_items(&[
        &mi("adj.bc", "Brightness/Contrast…"),
        &mi("adj.levels", "Levels…"),
        &mi("adj.curves", "Curves…"),
        &mi("adj.exposure", "Exposure…"),
        &sep(),
        &mi("adj.vibrance", "Vibrance…"),
        &mi("adj.hue_sat", "Hue/Saturation…"),
        &mi("adj.color_bal", "Color Balance…"),
        &mi("adj.bw", "Black & White…"),
        &mi("adj.photo_filter", "Photo Filter…"),
        &mi("adj.channel_mixer", "Channel Mixer…"),
        &sep(),
        &mi("adj.invert", "Invert"),
        &mi("adj.posterize", "Posterize…"),
        &mi("adj.threshold", "Threshold…"),
        &mi("adj.gradient_map", "Gradient Map…"),
        &mi("adj.selective_color", "Selective Color…"),
        &mi("adj.color_lookup", "Color Lookup (.cube / .3dl)…"),
        &sep(),
        &mi("adj.desaturate", "Desaturate"),
        &mi("adj.equalize", "Equalize"),
    ]);
    let rot_sub = Submenu::new("Image Rotation", true);
    let _ = rot_sub.append_items(&[
        &mi("image.rot180", "180°"),
        &mi("image.rot90cw", "90° Clockwise"),
        &mi("image.rot90ccw", "90° Counter Clockwise"),
        &sep(),
        &mi("image.flip_h", "Flip Canvas Horizontal"),
        &mi("image.flip_v", "Flip Canvas Vertical"),
    ]);
    let image_menu = Submenu::new("Image", true);
    let _ = image_menu.append_items(&[
        &mode_sub,
        &adj_sub,
        &sep(),
        &mi("image.auto_tone", "Auto Tone"),
        &mi("image.auto_contrast", "Auto Contrast"),
        &sep(),
        &mi("image.size", "Image Size…"),
        &mi("image.upscale_2x", "Generative Upscale (2× Super-Res)"),
        &mi("image.canvas_size", "Canvas Size…"),
        &rot_sub,
        &sep(),
        &mi("image.crop", "Crop"),
        &mi("image.duplicate", "Duplicate…"),
        &mi("image.apply_image", "Apply Image…"),
    ]);

    // 5. Layer
    let new_layer_sub = Submenu::new("New", true);
    let _ = new_layer_sub.append_items(&[
        &mi("layer.new", "Layer…"),
        &mi("layer.new_group", "Group…"),
        &mi("layer.duplicate", "Layer Via Copy"),
    ]);
    let del_layer_sub = Submenu::new("Delete", true);
    let _ = del_layer_sub.append_items(&[
        &mi("layer.delete", "Layer"),
        &mi("layer.delete_hidden", "Hidden Layers"),
    ]);
    let style_sub = Submenu::new("Layer Style", true);
    let _ = style_sub.append_items(&[
        &mi("layer.style", "Blending Options / Drop Shadow / Glow…"),
        &mi("edit.stroke", "Stroke…"),
    ]);
    let fill_layer_sub = Submenu::new("New Fill Layer", true);
    let _ = fill_layer_sub.append(&mi("layer.solid_fill", "Solid Color…"));
    let adj_layer_sub = Submenu::new("New Adjustment Layer", true);
    let _ = adj_layer_sub.append_items(&[
        &mi("layer.adj_invert", "Invert"),
        &mi("layer.adj_bw", "Black & White"),
        &mi("layer.adj_vibrance", "Vibrance"),
        &mi("layer.adj_photofilter", "Photo Filter (Warming 85)"),
    ]);
    let mask_sub = Submenu::new("Layer Mask", true);
    let _ = mask_sub.append_items(&[
        &mi("layer.mask_reveal", "Reveal All"),
        &mi("layer.mask_hide", "Hide All"),
        &mi("layer.mask_sel", "Reveal Selection"),
        &mi("layer.mask_del", "Delete"),
    ]);
    let arrange_sub = Submenu::new("Arrange", true);
    let _ = arrange_sub.append_items(&[
        &mi("layer.bring_front", "Bring to Front"),
        &mi("layer.bring_fwd", "Bring Forward"),
        &mi("layer.send_bwd", "Send Backward"),
        &mi("layer.send_back", "Send to Back"),
    ]);
    let layer_menu = Submenu::new("Layer", true);
    let _ = layer_menu.append_items(&[
        &new_layer_sub,
        &mi("layer.duplicate", "Duplicate Layer…"),
        &del_layer_sub,
        &mi("layer.rename", "Rename Layer…"),
        &sep(),
        &style_sub,
        &fill_layer_sub,
        &adj_layer_sub,
        &sep(),
        &mask_sub,
        &mi("layer.clipping_mask", "Create/Release Clipping Mask"),
        &sep(),
        &arrange_sub,
        &sep(),
        &mi("layer.flatten", "Merge Visible / Flatten Image"),
        &sep(),
        &mi("layer.remove_bg", "Remove Background (On-Device AI)"),
    ]);

    // 6. Type
    let type_menu = Submenu::new("Type", true);
    let _ = type_menu.append_items(&[
        &mi("type.horiz", "Horizontal Type Tool"),
        &mi("type.vert", "Vertical Type Tool"),
        &mi("type.lorem", "Paste Lorem Ipsum"),
    ]);

    // 7. Select
    let sel_mod_sub = Submenu::new("Modify", true);
    let _ = sel_mod_sub.append_items(&[
        &mi("sel.border", "Border…"),
        &mi("sel.expand", "Expand…"),
        &mi("sel.contract", "Contract…"),
        &mi("sel.feather", "Feather…"),
    ]);
    let select_menu = Submenu::new("Select", true);
    let _ = select_menu.append_items(&[
        &mi("sel.all", "All"),
        &mi("sel.deselect", "Deselect"),
        &mi("sel.reselect", "Reselect"),
        &mi("sel.inverse", "Inverse"),
        &sep(),
        &mi("sel.color_range", "Color Range…"),
        &mi("sel.select_and_mask", "Select and Mask…"),
        &sep(),
        &mi("sel.subject", "Subject (On-Device AI)"),
        &mi("sel.sky", "Sky (On-Device AI)"),
        &sep(),
        &sel_mod_sub,
        &sep(),
        &mi("sel.quick_mask", "Toggle Quick Mask Mode"),
    ]);

    // 8. Filter
    let bgal_sub = Submenu::new("Blur Gallery", true);
    let _ = bgal_sub.append_items(&[
        &mi("filter.tilt_shift", "Tilt-Shift…"),
        &mi("filter.iris_blur", "Iris Blur…"),
    ]);
    let blur_sub = Submenu::new("Blur", true);
    let _ = blur_sub.append_items(&[
        &mi("filter.blur3", "Blur"),
        &mi("filter.box_blur", "Box Blur…"),
        &mi("filter.gaussian_blur", "Gaussian Blur…"),
        &mi("filter.motion_blur", "Motion Blur…"),
        &mi("filter.radial_blur", "Radial Blur (Zoom)…"),
        &mi("filter.surface_blur", "Surface Blur…"),
    ]);
    let distort_sub = Submenu::new("Distort", true);
    let _ = distort_sub.append_items(&[
        &mi("filter.pinch", "Pinch…"),
        &mi("filter.polar", "Polar Coordinates…"),
        &mi("filter.ripple", "Ripple…"),
        &mi("filter.spherize", "Spherize…"),
        &mi("filter.twirl", "Twirl…"),
        &mi("filter.zigzag", "ZigZag…"),
    ]);
    let noise_sub = Submenu::new("Noise", true);
    let _ = noise_sub.append_items(&[
        &mi("filter.dust", "Dust & Scratches…"),
        &mi("filter.median", "Median…"),
    ]);
    let pix_sub = Submenu::new("Pixelate", true);
    let _ = pix_sub.append(&mi("filter.mosaic", "Mosaic…"));
    let sharp_sub = Submenu::new("Sharpen", true);
    let _ = sharp_sub.append_items(&[
        &mi("filter.sharpen", "Sharpen"),
        &mi("filter.sharpen_more", "Sharpen More"),
        &mi("filter.usm", "Unsharp Mask…"),
    ]);
    let stylize_sub = Submenu::new("Stylize", true);
    let _ = stylize_sub.append_items(&[
        &mi("filter.emboss", "Emboss…"),
        &mi("filter.find_edges", "Find Edges"),
        &mi("filter.solarize", "Solarize"),
    ]);
    let other_sub = Submenu::new("Other", true);
    let _ = other_sub.append(&mi("filter.high_pass", "High Pass…"));
    let filter_menu = Submenu::new("Filter", true);
    let _ = filter_menu.append_items(&[
        &mi("filter.repeat", "Repeat Last Filter"),
        &sep(),
        &mi("filter.camera_raw", "Camera Raw Filter…"),
        &mi("filter.liquify", "Liquify / Warp…"),
        &bgal_sub,
        &sep(),
        &blur_sub,
        &distort_sub,
        &noise_sub,
        &pix_sub,
        &sharp_sub,
        &stylize_sub,
        &other_sub,
    ]);

    // 9. View (includes Menu Bars submenu!)
    let view_mb_sub = Submenu::new("Menu Bars", true);
    let cg_v = CheckMenuItem::with_id(
        "window.toggle_global_menu",
        "Global Menu Bar",
        !show_global || show_in_app,
        show_global,
        None,
    );
    let ci_v = CheckMenuItem::with_id(
        "window.toggle_in_app_menu",
        "In-App Menu Bar",
        !show_in_app || show_global,
        show_in_app,
        None,
    );
    let _ = view_mb_sub.append_items(&[&cg_v, &ci_v]);
    chk_globals.push(cg_v);
    chk_in_apps.push(ci_v);

    let view_menu = Submenu::new("View", true);
    let _ = view_menu.append_items(&[
        &mi("view.zoom_in", "Zoom In"),
        &mi("view.zoom_out", "Zoom Out"),
        &mi("view.fit", "Fit on Screen"),
        &mi("view.100", "100%"),
        &mi("view.200", "200%"),
        &sep(),
        &mi("view.flip_h", "Toggle Flip Horizontal"),
        &mi("view.reset_rot", "Reset View Rotation (0°)"),
        &mi("view.rulers", "Toggle Rulers"),
        &mi("view.guides", "Toggle Guides"),
        &mi("view.grid", "Toggle Grid"),
        &mi("view.new_guide", "New Guide…"),
        &mi("view.clear_guides", "Clear Guides"),
        &sep(),
        &view_mb_sub,
    ]);

    // 10. Plugins
    let plugins_menu = Submenu::new("Plugins", true);
    let _ = plugins_menu.append_items(&[
        &mi(
            "app.settings_ai",
            "BYOK Cloud AI (OpenRouter / OpenUncensored)…",
        ),
        &mi(
            "app.settings_api",
            "Local Automation API (/v1 & Adobe /v2)…",
        ),
    ]);

    // 11. Window (includes Menu Bars toggles right alongside Options / Tools!)
    let win_mb_sub = Submenu::new("Menu Bars", true);
    let cg_w = CheckMenuItem::with_id(
        "window.toggle_global_menu",
        "Global Menu Bar",
        !show_global || show_in_app,
        show_global,
        None,
    );
    let ci_w = CheckMenuItem::with_id(
        "window.toggle_in_app_menu",
        "In-App Menu Bar",
        !show_in_app || show_global,
        show_in_app,
        None,
    );
    let _ = win_mb_sub.append_items(&[&cg_w, &ci_w]);
    chk_globals.push(cg_w);
    chk_in_apps.push(ci_w);

    let window_menu = Submenu::new("Window", true);
    let _ = window_menu.append_items(&[
        &mi("window.reset", "Reset Essentials Workspace"),
        &sep(),
        &win_mb_sub,
        &sep(),
        &mi("window.color", "Color"),
        &mi("window.swatches", "Swatches"),
        &mi("window.gradients", "Gradients"),
        &mi("window.patterns", "Patterns"),
        &mi("window.histogram", "Histogram"),
        &mi("window.navigator", "Navigator"),
        &sep(),
        &mi("window.properties", "Properties"),
        &mi("window.adjustments", "Adjustments"),
        &mi("window.libraries", "Libraries"),
        &mi("window.helper", "Workflow Guide / Intelligent Helper"),
        &sep(),
        &mi("window.layers", "Layers"),
        &mi("window.channels", "Channels"),
        &mi("window.paths", "Paths"),
        &mi("window.history", "History"),
        &mi("window.actions", "Actions"),
        &sep(),
        &mi("window.brush_settings", "Brush Settings"),
        &mi("window.info", "Info"),
        &mi("window.character", "Character"),
        &mi("window.layer_comps", "Layer Comps"),
        &sep(),
        &mi("window.toggle_options", "Toggle Options Bar"),
        &mi("window.toggle_tools", "Toggle Tools Rail"),
        &mi("window.toggle_contextual", "Toggle Contextual Task Bar"),
        &sep(),
        &mi("app.settings_api", "Local HTTP API & Web Studios…"),
    ]);

    // 12. Help
    let help_menu = Submenu::new("Help", true);
    let _ = help_menu.append_items(&[
        &mi("help.about", "About Russet…"),
        &mi("help.sysinfo", "System Info & GPU Compatibility…"),
        &mi("app.settings_api", "Russet Automation API & Web Studios…"),
        &sep(),
        &mi("help.splash", "Show Splash Screen"),
    ]);

    let _ = menu.append_items(&[
        &app_menu,
        &file_menu,
        &edit_menu,
        &image_menu,
        &layer_menu,
        &type_menu,
        &select_menu,
        &filter_menu,
        &view_menu,
        &plugins_menu,
        &window_menu,
        &help_menu,
    ]);

    (menu, chk_globals, chk_in_apps)
}

/// Dispatches any Global OS Menu command ID into `RussetApp`.
pub fn execute_menu_command(app: &mut RussetApp, ctx: &egui::Context, id: &str) {
    match id {
        "app.settings_ai" => app.open_ai_studio_dialog(CloudImageProvider::OpenRouter),
        "app.settings_api" => app.dialog = Some(ActiveDialog::LocalApiServer),
        "app.settings_profile" => {
            app.dialog = Some(ActiveDialog::ConvertProfile {
                source: 0,
                target: 1,
                intent: 1,
            });
        }
        "app.settings_sysinfo" | "help.sysinfo" => app.dialog = Some(ActiveDialog::SystemInfo),
        "app.quit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),

        // File
        "file.new" => app.open_new_document_dialog(),
        "file.new_clipboard" => app.new_from_clipboard(),
        "file.open" => app.open_file_dialog(),
        "file.close" => app.close_active_tab(),
        "file.close_others" => app.close_other_tabs(),
        "file.save" => app.save_file_dialog(false),
        "file.save_as" => app.save_file_dialog(true),
        "file.quick_png" => app.quick_export_png(),
        "file.export_as" => app.open_export_as_dialog(),
        "file.place_embedded" => app.place_embedded_dialog(),
        "file.image_processor" => {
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
        }

        // Edit
        "edit.undo" => app.undo(),
        "edit.redo" => app.redo(),
        "edit.cut" => {
            app.copy_to_clipboard();
            app.clear_selection_or_layer();
        }
        "edit.copy" => app.copy_to_clipboard(),
        "edit.paste" => app.paste_from_clipboard(),
        "edit.clear" => app.clear_selection_or_layer(),
        "edit.fill" => {
            app.dialog = Some(ActiveDialog::Fill {
                contents: FillChoice::Foreground,
                opacity_pct: 100.0,
            });
        }
        "edit.content_aware_fill" => {
            app.dialog = Some(ActiveDialog::ContentAwareFill {
                iterations: 48,
                feather_px: 2.0,
            });
        }
        "edit.stroke" => app.open_layer_style_dialog(true),
        "edit.gen_fill" => app.open_ai_studio_dialog(CloudImageProvider::OpenRouter),
        "edit.prompt_edit" => app.open_ai_studio_dialog(CloudImageProvider::OpenUncensored),
        "edit.free_transform" => app.start_free_transform(),

        // Image
        "image.mode_rgb" => app.set_document_mode(ColorMode::Rgb),
        "image.mode_gray" => app.set_document_mode(ColorMode::Grayscale),
        "image.mode_cmyk" => app.set_document_mode(ColorMode::Cmyk),
        "image.mode_lab" => app.set_document_mode(ColorMode::Lab),
        "image.depth_8" => app.set_document_depth(PixelDepth::U8),
        "image.depth_16" => app.set_document_depth(PixelDepth::U16),
        "image.depth_32" => app.set_document_depth(PixelDepth::F32),
        "image.auto_tone" => app.apply_active_layer_op("Auto Tone", |_, s| *s = equalize(s)),
        "image.auto_contrast" => app.apply_auto_contrast(),
        "image.size" => {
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
        }
        "image.upscale_2x" => {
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
        }
        "image.canvas_size" => {
            if let Some(tab) = app.tabs.get(app.active_tab) {
                app.dialog = Some(ActiveDialog::CanvasSize {
                    width: tab.doc.width,
                    height: tab.doc.height,
                    anchor_x: 1,
                    anchor_y: 1,
                });
            }
        }
        "image.rot180" => app.rotate_canvas(180),
        "image.rot90cw" => app.rotate_canvas(90),
        "image.rot90ccw" => app.rotate_canvas(-90),
        "image.flip_h" => app.flip_document(true),
        "image.flip_v" => app.flip_document(false),
        "image.crop" => app.crop_to_selection_or_rect(),
        "image.duplicate" => app.duplicate_active_document(),
        "image.apply_image" => {
            app.dialog = Some(ActiveDialog::ApplyImage {
                source_layer_idx: 0,
                channel: 0,
                blend_mode: BlendMode::Multiply,
                opacity_pct: 100.0,
                invert: false,
            });
        }

        // Adjustments
        "adj.bc" => {
            app.dialog = Some(ActiveDialog::BrightnessContrast {
                brightness: 0,
                contrast: 0,
                legacy: false,
            });
        }
        "adj.levels" => {
            app.dialog = Some(ActiveDialog::Levels {
                input_black: 0,
                input_white: 255,
                gamma: 1.0,
                output_black: 0,
                output_white: 255,
            });
        }
        "adj.curves" => {
            app.dialog = Some(ActiveDialog::Curves {
                shadow_out: 64,
                mid_out: 128,
                highlight_out: 192,
            });
        }
        "adj.exposure" => {
            app.dialog = Some(ActiveDialog::Exposure {
                exposure: 0.0,
                offset: 0.0,
                gamma: 1.0,
            });
        }
        "adj.vibrance" => {
            app.dialog = Some(ActiveDialog::Vibrance {
                vibrance: 35.0,
                saturation: 10.0,
            });
        }
        "adj.hue_sat" => {
            app.dialog = Some(ActiveDialog::HueSaturation {
                hue: 0,
                saturation: 0,
                lightness: 0,
                colorize: false,
            });
        }
        "adj.color_bal" => {
            app.dialog = Some(ActiveDialog::ColorBalance {
                cyan_red: 0,
                magenta_green: 0,
                yellow_blue: 0,
                preserve_luminosity: true,
            });
        }
        "adj.bw" => {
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
        }
        "adj.photo_filter" => {
            app.dialog = Some(ActiveDialog::PhotoFilter {
                rgb: [236, 138, 0],
                density: 25.0,
                preserve_luminosity: true,
            });
        }
        "adj.channel_mixer" => {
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
        }
        "adj.invert" => app.apply_active_layer_op("Invert", |eng, s| eng.invert(s)),
        "adj.posterize" => app.dialog = Some(ActiveDialog::Posterize { levels: 4 }),
        "adj.threshold" => app.dialog = Some(ActiveDialog::Threshold { level: 128 }),
        "adj.gradient_map" => {
            app.dialog = Some(ActiveDialog::GradientMap {
                shadow_rgb: [18, 28, 72],
                highlight_rgb: [250, 215, 135],
                reverse: false,
            });
        }
        "adj.selective_color" => {
            app.dialog = Some(ActiveDialog::SelectiveColor {
                range: 0,
                cyan: 0,
                magenta: 0,
                yellow: 0,
                black: 0,
                relative: true,
            });
        }
        "adj.color_lookup" => app.apply_lut_file_dialog(),
        "edit.import_preset" => app.import_adobe_preset_dialog(),
        "adj.desaturate" => app.apply_active_layer_op("Desaturate", |_, s| *s = desaturate(s)),
        "adj.equalize" => app.apply_active_layer_op("Equalize", |_, s| *s = equalize(s)),

        // Layer
        "layer.new" => app.add_new_raster_layer(),
        "layer.new_group" => {
            if let Some(tab) = app.active_tab_mut() {
                let idx = tab.doc.layers.len() + 1;
                tab.doc.add_group(format!("Group {idx}"), true, None);
                tab.commit_state("New Group");
            }
        }
        "layer.duplicate" => app.duplicate_active_layer(),
        "layer.delete" => app.delete_active_layer(),
        "layer.delete_hidden" => app.delete_hidden_or_empty_layers(true),
        "layer.delete_empty" => app.delete_hidden_or_empty_layers(false),
        "layer.flatten_masks" => app.flatten_all_masks(),
        "layer.rename" => {
            if let Some(tab) = app.tabs.get(app.active_tab) {
                let cur = tab
                    .doc
                    .active_layer_id
                    .and_then(|id| tab.doc.layer(id))
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                app.dialog = Some(ActiveDialog::RenameLayer { name: cur });
            }
        }
        "layer.style" => app.open_layer_style_dialog(false),
        "layer.solid_fill" => {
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
        }
        "layer.adj_invert" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.doc
                    .add_adjustment_layer("Invert 1", AdjustmentSpec::Invert, None);
                tab.commit_state("Invert Adjustment Layer");
            }
        }
        "layer.adj_bw" => {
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
        }
        "layer.adj_vibrance" => {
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
        }
        "layer.adj_photofilter" => {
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
        }
        "layer.mask_reveal" => app.add_layer_mask(false, false),
        "layer.mask_hide" => app.add_layer_mask(true, false),
        "layer.mask_sel" => app.add_layer_mask(false, true),
        "layer.mask_del" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(aid) = tab.doc.active_layer_id {
                    if let Some(l) = tab.doc.layer_mut(aid) {
                        l.mask = None;
                    }
                    tab.commit_state("Delete Layer Mask");
                }
            }
        }
        "layer.clipping_mask" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(aid) = tab.doc.active_layer_id {
                    if let Some(l) = tab.doc.layer_mut(aid) {
                        l.clipped = !l.clipped;
                    }
                    tab.commit_state("Toggle Clipping Mask");
                }
            }
        }
        "layer.bring_front" => app.arrange_active_layer(2),
        "layer.bring_fwd" => app.arrange_active_layer(1),
        "layer.send_bwd" => app.arrange_active_layer(-1),
        "layer.send_back" => app.arrange_active_layer(-2),
        "layer.flatten" => app.flatten_active_document(),
        "layer.remove_bg" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Ok(flat) = composite_document(&tab.doc) {
                    let cut = remove_background(&flat, 28.0, 1.0);
                    tab.doc.add_raster_layer("Subject Cutout", cut, None);
                    tab.commit_state("Remove Background");
                }
            }
        }

        // Type
        "type.horiz" => app.select_tool(ActiveTool::HorizontalType),
        "type.vert" => app.select_tool(ActiveTool::VerticalType),
        "type.lorem" => app.add_text_layer("Lorem ipsum dolor sit amet", 36.0),

        // Select
        "sel.all" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.doc.selection =
                    Some(Arc::new(SelectionMask::full(tab.doc.width, tab.doc.height)));
            }
        }
        "sel.deselect" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(sel) = tab.doc.selection.take() {
                    tab.last_selection = Some((*sel).clone());
                }
            }
        }
        "sel.reselect" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Some(prev) = tab.last_selection.clone() {
                    tab.doc.selection = Some(Arc::new(prev));
                }
            }
        }
        "sel.inverse" => app.invert_selection(),
        "sel.color_range" => {
            app.dialog = Some(ActiveDialog::ColorRange {
                mode: 0,
                target_rgb: app.fg_color,
                fuzziness: 48.0,
                invert: false,
            });
        }
        "sel.select_and_mask" => {
            app.dialog = Some(ActiveDialog::SelectAndMask {
                smooth: 0.0,
                feather: 0.0,
                contrast: 0.0,
                shift_edge: 0.0,
                output_mode: 0,
                orig_mask: None,
            });
        }
        "sel.subject" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Ok(flat) = composite_document(&tab.doc) {
                    let m = segment_subject(&flat, 28.0, 1.0);
                    let cov: Vec<u8> = m.bytes().chunks_exact(4).map(|p| p[0]).collect();
                    tab.doc.selection = Some(Arc::new(SelectionMask {
                        width: m.width(),
                        height: m.height(),
                        coverage: cov,
                    }));
                }
            }
        }
        "sel.sky" => {
            if let Some(tab) = app.active_tab_mut() {
                if let Ok(flat) = composite_document(&tab.doc) {
                    let m = segment_sky(&flat);
                    let cov: Vec<u8> = m.bytes().chunks_exact(4).map(|p| p[0]).collect();
                    tab.doc.selection = Some(Arc::new(SelectionMask {
                        width: m.width(),
                        height: m.height(),
                        coverage: cov,
                    }));
                }
            }
        }
        "sel.border" => {
            app.dialog = Some(ActiveDialog::SelectionModify {
                kind: SelectionModifyKind::Border,
                radius_px: 4.0,
            });
        }
        "sel.expand" => {
            app.dialog = Some(ActiveDialog::SelectionModify {
                kind: SelectionModifyKind::Expand,
                radius_px: 4.0,
            });
        }
        "sel.contract" => {
            app.dialog = Some(ActiveDialog::SelectionModify {
                kind: SelectionModifyKind::Contract,
                radius_px: 4.0,
            });
        }
        "sel.feather" => {
            app.dialog = Some(ActiveDialog::SelectionModify {
                kind: SelectionModifyKind::Feather,
                radius_px: 4.0,
            });
        }
        "sel.quick_mask" => app.vis.quick_mask_mode = !app.vis.quick_mask_mode,

        // Filter
        "filter.repeat" => app.repeat_last_filter(),
        "filter.camera_raw" => app.open_camera_raw_dialog(),
        "filter.liquify" => {
            app.dialog = Some(ActiveDialog::LiquifyWarp {
                preset: 1,
                strength: 35.0,
                center_x: 0.5,
                center_y: 0.5,
                radius: 0.5,
            });
        }
        "filter.tilt_shift" => {
            app.dialog = Some(ActiveDialog::BlurGallery {
                is_iris: false,
                blur_radius: 12.0,
                center_x: 0.5,
                center_y: 0.5,
                focus_size: 0.30,
                feather: 0.25,
            });
        }
        "filter.iris_blur" => {
            app.dialog = Some(ActiveDialog::BlurGallery {
                is_iris: true,
                blur_radius: 12.0,
                center_x: 0.5,
                center_y: 0.5,
                focus_size: 0.35,
                feather: 0.25,
            });
        }
        "filter.blur3" => app.apply_active_layer_op("Blur", |_, s| *s = blur_3x3(s)),
        "filter.box_blur" => app.dialog = Some(ActiveDialog::BoxBlur { radius: 4 }),
        "filter.gaussian_blur" => app.dialog = Some(ActiveDialog::GaussianBlur { radius: 8.0 }),
        "filter.motion_blur" => {
            app.dialog = Some(ActiveDialog::MotionBlur {
                angle: 30.0,
                distance: 25.0,
            });
        }
        "filter.radial_blur" => app.dialog = Some(ActiveDialog::RadialBlur { amount: 20.0 }),
        "filter.surface_blur" => {
            app.dialog = Some(ActiveDialog::SurfaceBlur {
                radius: 6,
                threshold: 25,
            });
        }
        "filter.pinch" => app.dialog = Some(ActiveDialog::Pinch { amount: 50.0 }),
        "filter.polar" => {
            app.dialog = Some(ActiveDialog::PolarCoordinates {
                mode: PolarMode::RectangularToPolar,
            });
        }
        "filter.ripple" => {
            app.dialog = Some(ActiveDialog::Ripple {
                amount: 100.0,
                size: RippleSize::Medium,
            });
        }
        "filter.spherize" => {
            app.dialog = Some(ActiveDialog::Spherize {
                amount: 75.0,
                mode: SphereMode::Normal,
            });
        }
        "filter.twirl" => app.dialog = Some(ActiveDialog::Twirl { angle: 90.0 }),
        "filter.zigzag" => {
            app.dialog = Some(ActiveDialog::ZigZag {
                amount: 30.0,
                ridges: 5.0,
                style: ZigZagStyle::PondRipples,
            });
        }
        "filter.dust" => {
            app.dialog = Some(ActiveDialog::DustAndScratches {
                radius: 2,
                threshold: 10,
            });
        }
        "filter.median" => app.dialog = Some(ActiveDialog::Median { radius: 2 }),
        "filter.mosaic" => app.dialog = Some(ActiveDialog::Mosaic { cell_size: 16 }),
        "filter.sharpen" => app.apply_active_layer_op("Sharpen", |_, s| *s = sharpen_3x3(s)),
        "filter.sharpen_more" => {
            app.apply_active_layer_op("Sharpen More", |_, s| *s = sharpen_more_3x3(s));
        }
        "filter.usm" => {
            app.dialog = Some(ActiveDialog::UnsharpMask {
                amount: 150.0,
                radius: 2.0,
                threshold: 0,
            });
        }
        "filter.emboss" => {
            app.dialog = Some(ActiveDialog::Emboss {
                angle: 135.0,
                height: 3,
                amount: 100,
            });
        }
        "filter.find_edges" => app.apply_active_layer_op("Find Edges", |_, s| *s = find_edges(s)),
        "filter.solarize" => app.apply_active_layer_op("Solarize", |_, s| *s = solarize(s)),
        "filter.high_pass" => app.dialog = Some(ActiveDialog::HighPass { radius: 8.0 }),

        // View
        "view.zoom_in" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.zoom = (tab.zoom * 1.25).min(32.0);
            }
        }
        "view.zoom_out" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.zoom = (tab.zoom / 1.25).max(0.05);
            }
        }
        "view.fit" => app.fit_active_canvas(),
        "view.100" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.zoom = 1.0;
                tab.pan = egui::Vec2::ZERO;
            }
        }
        "view.200" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.zoom = 2.0;
            }
        }
        "view.flip_h" => app.vis.view_flip_horizontal = !app.vis.view_flip_horizontal,
        "view.reset_rot" => app.reset_view_rotation(),
        "view.rulers" => app.vis.show_rulers = !app.vis.show_rulers,
        "view.guides" => app.vis.show_guides = !app.vis.show_guides,
        "view.grid" => app.vis.show_grid = !app.vis.show_grid,
        "view.new_guide" => {
            app.dialog = Some(ActiveDialog::NewGuide {
                horizontal: true,
                position: 200.0,
            });
        }
        "view.clear_guides" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.doc.guides.clear();
                tab.commit_state("Clear Guides");
            }
        }

        // Window & Menu Bar Toggles (with strict "at least one active" invariant!)
        "window.toggle_global_menu" => {
            let next = !app.vis.show_global_menu;
            app.set_global_menu_visible(next);
        }
        "window.toggle_in_app_menu" => {
            let next = !app.vis.show_in_app_menu;
            app.set_in_app_menu_visible(next);
        }
        "window.reset" => {
            let (gm, im) = (app.vis.show_global_menu, app.vis.show_in_app_menu);
            app.vis = Default::default();
            app.vis.show_global_menu = gm;
            app.vis.show_in_app_menu = im;
            app.vis.enforce_menu_invariant();
            app.sync_menu_bars();
        }
        "window.color" => {
            app.vis.show_right_dock = true;
            app.vis.top_tab = TopDockTab::Color;
        }
        "window.swatches" => {
            app.vis.show_right_dock = true;
            app.vis.top_tab = TopDockTab::Swatches;
        }
        "window.gradients" => {
            app.vis.show_right_dock = true;
            app.vis.top_tab = TopDockTab::Gradients;
        }
        "window.patterns" => {
            app.vis.show_right_dock = true;
            app.vis.top_tab = TopDockTab::Patterns;
        }
        "window.histogram" => {
            app.vis.show_right_dock = true;
            app.vis.top_tab = TopDockTab::Histogram;
        }
        "window.navigator" => {
            app.vis.show_right_dock = true;
            app.vis.top_tab = TopDockTab::Navigator;
        }
        "window.properties" => {
            app.vis.show_right_dock = true;
            app.vis.mid_tab = MidDockTab::Properties;
        }
        "window.adjustments" => {
            app.vis.show_right_dock = true;
            app.vis.mid_tab = MidDockTab::Adjustments;
        }
        "window.libraries" => {
            app.vis.show_right_dock = true;
            app.vis.mid_tab = MidDockTab::Libraries;
        }
        "window.helper" => {
            app.vis.show_right_dock = true;
            app.vis.mid_tab = MidDockTab::Helper;
        }
        "window.layers" => {
            app.vis.show_right_dock = true;
            app.vis.bot_tab = BotDockTab::Layers;
        }
        "window.channels" => {
            app.vis.show_right_dock = true;
            app.vis.bot_tab = BotDockTab::Channels;
        }
        "window.paths" => {
            app.vis.show_right_dock = true;
            app.vis.bot_tab = BotDockTab::Paths;
        }
        "window.history" => {
            app.vis.show_right_dock = true;
            app.vis.bot_tab = BotDockTab::History;
        }
        "window.actions" => {
            app.vis.show_right_dock = true;
            app.vis.bot_tab = BotDockTab::Actions;
        }
        "window.brush_settings" => {
            app.vis.show_right_dock = true;
            app.vis.secondary_drawer = Some(SecondaryDrawer::BrushSettings);
        }
        "window.info" => {
            app.vis.show_right_dock = true;
            app.vis.secondary_drawer = Some(SecondaryDrawer::Info);
        }
        "window.character" => {
            app.vis.show_right_dock = true;
            app.vis.secondary_drawer = Some(SecondaryDrawer::Character);
        }
        "window.layer_comps" => {
            app.vis.show_right_dock = true;
            app.vis.secondary_drawer = Some(SecondaryDrawer::LayerComps);
        }
        "window.toggle_options" => app.vis.show_options_bar = !app.vis.show_options_bar,
        "window.toggle_tools" => app.vis.show_tools_rail = !app.vis.show_tools_rail,
        "window.toggle_contextual" => app.vis.show_contextual_bar = !app.vis.show_contextual_bar,

        // Help
        "help.about" => app.dialog = Some(ActiveDialog::About),
        "help.splash" => {
            app.splash.shown_at = Instant::now();
            app.splash.visible = true;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use crate::state::WorkspaceVisibility;

    #[test]
    fn menu_bar_invariant_always_keeps_at_least_one_active() {
        let mut vis = WorkspaceVisibility {
            show_global_menu: true,
            show_in_app_menu: false,
            ..Default::default()
        };
        // Cannot turn off Global when In-App is off
        assert!(!vis.set_global_menu(false));
        assert!(vis.show_global_menu);
        assert!(!vis.show_in_app_menu);

        // Both can be active simultaneously
        assert!(vis.set_in_app_menu(true));
        assert!(vis.show_global_menu && vis.show_in_app_menu);

        // Now Global can be turned off since In-App is active
        assert!(vis.set_global_menu(false));
        assert!(!vis.show_global_menu && vis.show_in_app_menu);

        // Cannot turn off In-App while Global is off
        assert!(!vis.set_in_app_menu(false));
        assert!(!vis.show_global_menu && vis.show_in_app_menu);

        // Turning Global back on then turning In-App off succeeds
        assert!(vis.set_global_menu(true));
        assert!(vis.set_in_app_menu(false));
        assert!(vis.show_global_menu && !vis.show_in_app_menu);

        // Sanitizer restores invariant if both were somehow false
        vis.show_global_menu = false;
        vis.show_in_app_menu = false;
        vis.enforce_menu_invariant();
        assert!(vis.show_global_menu || vis.show_in_app_menu);
    }
}
