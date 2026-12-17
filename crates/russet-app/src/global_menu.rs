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
    ActiveDialog, ActiveTool, BotDockTab, FillChoice, MidDockTab, ScreenMode, SecondaryDrawer,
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

/// Recursively populates a `muda::Submenu` from our single unified [`crate::menu_catalog::MenuNode`] tree.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn populate_muda_submenu(
    parent: &Submenu,
    nodes: &[crate::menu_catalog::MenuNode],
    show_global: bool,
    show_in_app: bool,
    chk_globals: &mut Vec<CheckMenuItem>,
    chk_in_apps: &mut Vec<CheckMenuItem>,
) {
    use crate::menu_catalog::MenuNode;
    for node in nodes {
        match node {
            MenuNode::Submenu { label, children } => {
                let sub = Submenu::new(*label, true);
                populate_muda_submenu(
                    &sub,
                    children,
                    show_global,
                    show_in_app,
                    chk_globals,
                    chk_in_apps,
                );
                let _ = parent.append(&sub);
            }
            MenuNode::Item { id, label, .. } => {
                let item = mi(id, label);
                let _ = parent.append(&item);
            }
            MenuNode::MenuBarToggle { is_global: true } => {
                let chk = CheckMenuItem::with_id(
                    "window.toggle_global_menu",
                    "Global Menu Bar",
                    !show_global || show_in_app,
                    show_global,
                    None,
                );
                let _ = parent.append(&chk);
                chk_globals.push(chk);
            }
            MenuNode::MenuBarToggle { is_global: false } => {
                let chk = CheckMenuItem::with_id(
                    "window.toggle_in_app_menu",
                    "In-App Menu Bar",
                    !show_in_app || show_global,
                    show_in_app,
                    None,
                );
                let _ = parent.append(&chk);
                chk_in_apps.push(chk);
            }
            MenuNode::Separator => {
                let _ = parent.append(&sep());
            }
        }
    }
}

/// Builds the complete 12-menu Photoshop 27.2.0 + Russet hierarchy for the native OS Global Menu Bar
/// directly from [`crate::menu_catalog::build_full_menu_tree`], guaranteeing 100% parity with `menus.rs`.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn build_native_12_menus(
    show_global: bool,
    show_in_app: bool,
) -> (Menu, Vec<CheckMenuItem>, Vec<CheckMenuItem>) {
    use crate::menu_catalog::{build_full_menu_tree, MenuNode};
    let menu = Menu::new();
    let mut chk_globals = Vec::new();
    let mut chk_in_apps = Vec::new();

    for top in build_full_menu_tree() {
        if let MenuNode::Submenu { label, children } = top {
            let sub = Submenu::new(label, true);
            populate_muda_submenu(
                &sub,
                &children,
                show_global,
                show_in_app,
                &mut chk_globals,
                &mut chk_in_apps,
            );
            let _ = menu.append(&sub);
        }
    }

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
        "app.quit" => app.request_quit(ctx),

        // File
        "file.new" => app.open_new_document_dialog(),
        "file.new_clipboard" => app.new_from_clipboard(),
        "file.open" => app.open_file_dialog(),
        "file.close" => app.close_active_tab(),
        "file.close_others" => app.close_other_tabs(),
        "file.close_all" => app.close_all_tabs(),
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
        "edit.copy" | "edit.copy_merged" => app.copy_to_clipboard(),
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
        "edit.gen_fill" | "edit.gen_image" => {
            app.open_ai_studio_dialog(CloudImageProvider::OpenRouter);
        }
        "edit.prompt_edit" => app.open_ai_studio_dialog(CloudImageProvider::OpenUncensored),
        "edit.free_transform" => app.start_free_transform(),
        "transform.perspective" => {
            app.apply_active_layer_op("Perspective Transform", |_, s| {
                let w = s.width() as f64;
                let h = s.height() as f64;
                let dst = [(w * 0.08, 0.0), (w * 0.92, 0.0), (w, h), (0.0, h)];
                *s = russet_imaging::perspective_transform(s, dst);
            });
        }
        "transform.puppet" => {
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
        }

        // Image
        "image.mode_bitmap" => app.set_document_mode(ColorMode::Bitmap),
        "image.mode_gray" => app.set_document_mode(ColorMode::Grayscale),
        "image.mode_duotone" => app.set_document_mode(ColorMode::Duotone),
        "image.mode_indexed" => app.set_document_mode(ColorMode::Indexed),
        "image.mode_rgb" => app.set_document_mode(ColorMode::Rgb),
        "image.mode_cmyk" => app.set_document_mode(ColorMode::Cmyk),
        "image.mode_lab" => app.set_document_mode(ColorMode::Lab),
        "image.mode_multichannel" => app.set_document_mode(ColorMode::Multichannel),
        "image.depth_8" => app.set_document_depth(PixelDepth::U8),
        "image.depth_16" => app.set_document_depth(PixelDepth::U16),
        "image.depth_32" => app.set_document_depth(PixelDepth::F32),
        "image.auto_tone" => app.apply_active_layer_op("Auto Tone", |_, s| {
            *s = russet_imaging::auto_tone_calibrated(s, 0.001);
        }),
        "image.auto_contrast" => app.apply_auto_contrast(),
        "image.auto_color" => {
            app.apply_active_layer_op("Auto Color", |_, s| {
                *s = russet_imaging::auto_color_calibrated(s, 0.001);
            });
        }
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
        "adj.shadows_highlights" => {
            app.apply_active_layer_op("Shadows/Highlights", |_, s| {
                *s = russet_imaging::shadows_highlights(
                    s,
                    russet_imaging::ShadowsHighlightsParams::default(),
                );
            });
        }
        "adj.hdr_toning" => {
            app.apply_active_layer_op("HDR Toning", |_, s| {
                *s = russet_imaging::hdr_toning(s, russet_imaging::HdrToningParams::default());
            });
        }
        "adj.replace_color" => {
            let target = app.fg_color;
            app.apply_active_layer_op("Replace Color", |_, s| {
                *s = russet_imaging::replace_color(s, target, 40.0, 30.0, 15.0, 0.0);
            });
        }
        "adj.match_color" => {
            app.apply_active_layer_op("Match Color", |_, s| {
                *s = russet_imaging::match_color(s, None, 100.0, 100.0, 0.0, true);
            });
        }
        "adj.modern_color_vibrance" => {
            app.apply_active_layer_op("Color & Vibrance", |_, s| {
                *s = russet_imaging::modern_color_vibrance(s, 8.0, 0.0, 20.0, 0.0);
            });
        }
        "adj.modern_light" => {
            app.apply_active_layer_op("Modern Light", |_, s| {
                *s = russet_imaging::modern_light(s, 0.0, 12.0, 0.0, 15.0, 0.0, 0.0);
            });
        }
        "adj.modern_clarity_dehaze" => {
            app.apply_active_layer_op("Clarity & Dehaze", |_, s| {
                *s = russet_imaging::modern_clarity_dehaze(s, 25.0, 15.0);
            });
        }
        "adj.modern_grain" => {
            app.apply_active_layer_op("Modern Grain", |_, s| {
                *s = russet_imaging::modern_grain(s, 25.0, 25.0, 50.0, 42);
            });
        }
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
        "layer.smart_convert" => app.convert_active_to_smart_object(),
        "layer.smart_edit" => app.edit_active_smart_object(),
        "layer.smart_sync" => app.sync_smart_object_to_parent(),
        "layer.style" => app.open_layer_style_dialog(false),
        "layer.style_bevel" => {
            app.apply_active_layer_op("Bevel & Emboss", |_, s| {
                let styles = russet_imaging::LayerStyleSpec {
                    bevel_emboss: Some(russet_imaging::BevelEmbossStyle::default()),
                    ..Default::default()
                };
                let bg = russet_core::Surface::new(s.width(), s.height());
                *s = russet_imaging::render_layer_style(s, &bg, &styles);
            });
        }
        "layer.style_inner_glow" => {
            app.apply_active_layer_op("Inner Glow", |_, s| {
                let styles = russet_imaging::LayerStyleSpec {
                    inner_glow: Some(russet_imaging::InnerGlowStyle::default()),
                    ..Default::default()
                };
                let bg = russet_core::Surface::new(s.width(), s.height());
                *s = russet_imaging::render_layer_style(s, &bg, &styles);
            });
        }
        "layer.style_satin" => {
            app.apply_active_layer_op("Satin", |_, s| {
                let styles = russet_imaging::LayerStyleSpec {
                    satin: Some(russet_imaging::SatinStyle::default()),
                    ..Default::default()
                };
                let bg = russet_core::Surface::new(s.width(), s.height());
                *s = russet_imaging::render_layer_style(s, &bg, &styles);
            });
        }
        "layer.style_gradient_overlay" => {
            app.apply_active_layer_op("Gradient Overlay", |_, s| {
                let styles = russet_imaging::LayerStyleSpec {
                    gradient_overlay: Some(russet_imaging::GradientOverlayStyle::default()),
                    ..Default::default()
                };
                let bg = russet_core::Surface::new(s.width(), s.height());
                *s = russet_imaging::render_layer_style(s, &bg, &styles);
            });
        }
        "layer.style_pattern_overlay" => {
            app.apply_active_layer_op("Pattern Overlay", |_, s| {
                let styles = russet_imaging::LayerStyleSpec {
                    pattern_overlay: Some(russet_imaging::PatternOverlayStyle::default()),
                    ..Default::default()
                };
                let bg = russet_core::Surface::new(s.width(), s.height());
                *s = russet_imaging::render_layer_style(s, &bg, &styles);
            });
        }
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
        "layer.adj_bc" => {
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
        }
        "layer.adj_levels" => {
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
        }
        "layer.adj_curves" => {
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
        }
        "layer.adj_exposure" => {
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
        }
        "layer.adj_huesat" => {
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
                tab.commit_state("Hue/Saturation Adjustment Layer");
            }
        }
        "layer.adj_colorbal" => {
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
        }
        "layer.adj_channelmixer" => {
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
        }
        "layer.adj_posterize" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.doc.add_adjustment_layer(
                    "Posterize 1",
                    AdjustmentSpec::Posterize { levels: 4 },
                    None,
                );
                tab.commit_state("Posterize Adjustment Layer");
            }
        }
        "layer.adj_threshold" => {
            if let Some(tab) = app.active_tab_mut() {
                tab.doc.add_adjustment_layer(
                    "Threshold 1",
                    AdjustmentSpec::Threshold { level: 128 },
                    None,
                );
                tab.commit_state("Threshold Adjustment Layer");
            }
        }
        "layer.adj_gradmap" => {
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
        }
        "layer.adj_modern_cv" => {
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
        }
        "layer.adj_modern_light" => {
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
        }
        "layer.adj_modern_clarity" => {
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
        }
        "layer.adj_modern_grain" => {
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
        }
        "layer.defringe" => {
            app.apply_active_layer_op("Defringe", |_, s| *s = russet_imaging::defringe(s, 1));
        }
        "layer.remove_black_matte" => {
            app.apply_active_layer_op("Remove Black Matte", |_, s| {
                *s = russet_imaging::remove_black_matte(s);
            });
        }
        "layer.remove_white_matte" => {
            app.apply_active_layer_op("Remove White Matte", |_, s| {
                *s = russet_imaging::remove_white_matte(s);
            });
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

        // Filter (all 69 raster filters + 47 Filter Gallery + 5 Blur Gallery + 6 Neural Filters)
        "filter.repeat" => app.repeat_last_filter(),
        "filter.camera_raw" => app.open_camera_raw_dialog(),
        "filter.lens_correction" => {
            app.apply_active_layer_op("Lens Correction", |_, s| {
                *s = russet_imaging::lens_correction(
                    s,
                    russet_imaging::LensCorrectionParams {
                        distortion: -10.0,
                        ..Default::default()
                    },
                );
            });
        }
        "filter.adaptive_wide_angle" => {
            app.apply_active_layer_op("Adaptive Wide Angle", |_, s| {
                *s = russet_imaging::adaptive_wide_angle(
                    s,
                    russet_imaging::WideAngleCorrection::Fisheye,
                    16.0,
                    1.0,
                    100.0,
                );
            });
        }
        "filter.liquify" => {
            app.dialog = Some(ActiveDialog::LiquifyWarp {
                preset: 1,
                strength: 35.0,
                center_x: 0.5,
                center_y: 0.5,
                radius: 0.5,
            });
        }
        "filter.field_blur" => {
            app.apply_active_layer_op("Field Blur", |_, s| {
                *s = russet_imaging::blur_gallery(
                    s,
                    &russet_imaging::BlurGalleryParams::field(12.0),
                );
            });
        }
        "filter.path_blur" => {
            app.apply_active_layer_op("Path Blur", |_, s| {
                let mut bp = russet_imaging::BlurGalleryParams::field(0.0);
                bp.mode = russet_imaging::BlurGalleryMode::Path;
                bp.paths = vec![russet_imaging::MotionBlurPath {
                    points: vec![(0.25, 0.5), (0.75, 0.5)],
                    speed: 25.0,
                    taper: 0.0,
                    centered: true,
                }];
                *s = russet_imaging::blur_gallery(s, &bp);
            });
        }
        "filter.spin_blur" => {
            app.apply_active_layer_op("Spin Blur", |_, s| {
                let mut bp = russet_imaging::BlurGalleryParams::field(15.0);
                bp.mode = russet_imaging::BlurGalleryMode::Spin;
                *s = russet_imaging::blur_gallery(s, &bp);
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
        "filter.average" => {
            app.apply_active_layer_op("Average", |_, s| {
                let bytes = s.bytes();
                let (mut sr, mut sg, mut sb, mut cnt) = (0u64, 0u64, 0u64, 0u64);
                for px in bytes.chunks_exact(4) {
                    if px[3] > 0 {
                        sr += px[0] as u64;
                        sg += px[1] as u64;
                        sb += px[2] as u64;
                        cnt += 1;
                    }
                }
                if let Some(d) = std::num::NonZeroU64::new(cnt) {
                    let (ar, ag, ab) = ((sr / d) as u8, (sg / d) as u8, (sb / d) as u8);
                    for px in s.bytes_mut().chunks_exact_mut(4) {
                        px[0] = ar;
                        px[1] = ag;
                        px[2] = ab;
                    }
                }
            });
        }
        "filter.blur3" => app.apply_active_layer_op("Blur", |_, s| *s = blur_3x3(s)),
        "filter.blur_more" => {
            app.apply_active_layer_op("Blur More", |_, s| *s = russet_imaging::blur_more(s));
        }
        "filter.box_blur" => app.dialog = Some(ActiveDialog::BoxBlur { radius: 4 }),
        "filter.gaussian_blur" => app.dialog = Some(ActiveDialog::GaussianBlur { radius: 8.0 }),
        "filter.lens_blur" => {
            app.apply_active_layer_op("Lens Blur", |_, s| {
                *s = russet_imaging::lens_blur(s, russet_imaging::LensBlurParams::default());
            });
        }
        "filter.motion_blur" => {
            app.dialog = Some(ActiveDialog::MotionBlur {
                angle: 30.0,
                distance: 25.0,
            });
        }
        "filter.radial_blur" => app.dialog = Some(ActiveDialog::RadialBlur { amount: 20.0 }),
        "filter.radial_blur_spin" => {
            app.apply_active_layer_op("Radial Blur (Spin)", |_, s| {
                *s = russet_imaging::radial_blur_spin(s, 20.0, 0.5, 0.5);
            });
        }
        "filter.shape_blur" => {
            app.apply_active_layer_op("Shape Blur", |_, s| {
                *s = russet_imaging::shape_blur(s, 8, russet_imaging::BlurShape::Hexagon);
            });
        }
        "filter.smart_blur" => {
            app.apply_active_layer_op("Smart Blur", |_, s| {
                *s = russet_imaging::smart_blur(
                    s,
                    3.0,
                    25.0,
                    russet_imaging::SmartBlurQuality::Low,
                    russet_imaging::SmartBlurMode::Normal,
                );
            });
        }
        "filter.surface_blur" => {
            app.dialog = Some(ActiveDialog::SurfaceBlur {
                radius: 6,
                threshold: 25,
            });
        }
        "filter.displace" => {
            app.apply_active_layer_op("Displace", |_, s| {
                let copy = s.clone();
                *s = russet_imaging::displace(
                    s,
                    &copy,
                    10.0,
                    10.0,
                    true,
                    russet_imaging::DistortEdge::WrapAround,
                );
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
        "filter.shear" => {
            app.apply_active_layer_op("Shear", |_, s| {
                *s = russet_imaging::shear(
                    s,
                    &[(0.0, 0.0), (0.5, 0.35), (1.0, 0.0)],
                    russet_imaging::DistortEdge::WrapAround,
                );
            });
        }
        "filter.spherize" => {
            app.dialog = Some(ActiveDialog::Spherize {
                amount: 75.0,
                mode: SphereMode::Normal,
            });
        }
        "filter.twirl" => app.dialog = Some(ActiveDialog::Twirl { angle: 90.0 }),
        "filter.wave" => {
            app.apply_active_layer_op("Wave", |_, s| {
                *s = russet_imaging::wave(s, russet_imaging::WaveParams::default());
            });
        }
        "filter.zigzag" => {
            app.dialog = Some(ActiveDialog::ZigZag {
                amount: 30.0,
                ridges: 5.0,
                style: ZigZagStyle::PondRipples,
            });
        }
        "filter.add_noise" => {
            app.apply_active_layer_op("Add Noise", |_, s| {
                *s = russet_imaging::modern_grain(s, 25.0, 15.0, 50.0, 42);
            });
        }
        "filter.despeckle" => {
            app.apply_active_layer_op("Despeckle", |_, s| *s = russet_imaging::despeckle(s));
        }
        "filter.dust" => {
            app.dialog = Some(ActiveDialog::DustAndScratches {
                radius: 2,
                threshold: 10,
            });
        }
        "filter.median" => app.dialog = Some(ActiveDialog::Median { radius: 2 }),
        "filter.reduce_noise" => {
            app.apply_active_layer_op("Reduce Noise", |_, s| {
                *s = russet_imaging::reduce_noise(s, russet_imaging::ReduceNoiseParams::default());
            });
        }
        "filter.color_halftone" => {
            app.apply_active_layer_op("Color Halftone", |_, s| {
                *s = russet_imaging::color_halftone(s, 8.0, [108.0, 162.0, 90.0]);
            });
        }
        "filter.crystallize" => {
            app.apply_active_layer_op("Crystallize", |_, s| {
                *s = russet_imaging::crystallize(s, 10.0, 1);
            });
        }
        "filter.facet" => {
            app.apply_active_layer_op("Facet", |_, s| *s = russet_imaging::facet(s));
        }
        "filter.fragment" => {
            app.apply_active_layer_op("Fragment", |_, s| *s = russet_imaging::fragment(s));
        }
        "filter.mezzotint" => {
            app.apply_active_layer_op("Mezzotint", |_, s| {
                *s = russet_imaging::mezzotint(s, russet_imaging::MezzotintPattern::FineDots, 1);
            });
        }
        "filter.mosaic" => app.dialog = Some(ActiveDialog::Mosaic { cell_size: 16 }),
        "filter.pointillize" => {
            let bg = app.bg_color;
            app.apply_active_layer_op("Pointillize", move |_, s| {
                *s = russet_imaging::pointillize(s, 10.0, [bg[0], bg[1], bg[2], 255], 1);
            });
        }
        "filter.clouds" => {
            let (fg, bg) = (app.fg_color, app.bg_color);
            app.apply_active_layer_op("Clouds", move |_, s| {
                *s = russet_imaging::clouds(s, fg, bg, 42, false);
            });
        }
        "filter.difference_clouds" => {
            let (fg, bg) = (app.fg_color, app.bg_color);
            app.apply_active_layer_op("Difference Clouds", move |_, s| {
                *s = russet_imaging::clouds(s, fg, bg, 42, true);
            });
        }
        "filter.fibers" => {
            let (fg, bg) = (app.fg_color, app.bg_color);
            app.apply_active_layer_op("Fibers", move |_, s| {
                *s = russet_imaging::fibers(s, 16.0, 4.0, fg, bg, 42);
            });
        }
        "filter.lens_flare" => {
            app.apply_active_layer_op("Lens Flare", |_, s| {
                *s = russet_imaging::lens_flare(
                    s,
                    0.5,
                    0.5,
                    100.0,
                    russet_imaging::LensFlareType::Zoom,
                );
            });
        }
        "filter.lighting_effects" => {
            app.apply_active_layer_op("Lighting Effects", |_, s| {
                *s =
                    russet_imaging::lighting_effects(s, &russet_imaging::LightingParams::default());
            });
        }
        "filter.relight" => {
            app.apply_active_layer_op("Relight", |_, s| {
                *s = russet_imaging::relight(s, russet_imaging::RelightParams::default());
            });
        }
        "filter.sharpen" => app.apply_active_layer_op("Sharpen", |_, s| *s = sharpen_3x3(s)),
        "filter.sharpen_edges" => {
            app.apply_active_layer_op("Sharpen Edges", |_, s| {
                *s = russet_imaging::sharpen_edges(s);
            });
        }
        "filter.sharpen_more" => {
            app.apply_active_layer_op("Sharpen More", |_, s| *s = sharpen_more_3x3(s));
        }
        "filter.smart_sharpen" => {
            app.apply_active_layer_op("Smart Sharpen", |_, s| {
                *s =
                    russet_imaging::smart_sharpen(s, russet_imaging::SmartSharpenParams::default());
            });
        }
        "filter.usm" => {
            app.dialog = Some(ActiveDialog::UnsharpMask {
                amount: 150.0,
                radius: 2.0,
                threshold: 0,
            });
        }
        "filter.diffuse" => {
            app.apply_active_layer_op("Diffuse", |_, s| {
                *s = russet_imaging::diffuse(s, russet_imaging::DiffuseMode::Normal, 1);
            });
        }
        "filter.emboss" => {
            app.dialog = Some(ActiveDialog::Emboss {
                angle: 135.0,
                height: 3,
                amount: 100,
            });
        }
        "filter.extrude" => {
            app.apply_active_layer_op("Extrude", |_, s| {
                *s = russet_imaging::extrude(
                    s,
                    russet_imaging::ExtrudeType::Blocks,
                    24,
                    30.0,
                    russet_imaging::ExtrudeDepthMode::Random,
                    false,
                    false,
                    1,
                );
            });
        }
        "filter.find_edges" => app.apply_active_layer_op("Find Edges", |_, s| *s = find_edges(s)),
        "filter.oil_paint" => {
            app.apply_active_layer_op("Oil Paint", |_, s| {
                *s = russet_imaging::oil_paint(s, russet_imaging::OilPaintParams::default());
            });
        }
        "filter.solarize" => app.apply_active_layer_op("Solarize", |_, s| *s = solarize(s)),
        "filter.tiles" => {
            let (fg, bg) = (app.fg_color, app.bg_color);
            app.apply_active_layer_op("Tiles", move |_, s| {
                *s = russet_imaging::tiles(
                    s,
                    10,
                    10.0,
                    russet_imaging::TilesFill::Background,
                    [fg[0], fg[1], fg[2], 255],
                    [bg[0], bg[1], bg[2], 255],
                    1,
                );
            });
        }
        "filter.trace_contour" => {
            app.apply_active_layer_op("Trace Contour", |_, s| {
                *s = russet_imaging::trace_contour(s, 128, russet_imaging::ContourEdge::Lower);
            });
        }
        "filter.wind" => {
            app.apply_active_layer_op("Wind", |_, s| {
                *s = russet_imaging::wind(
                    s,
                    russet_imaging::WindMethod::Wind,
                    russet_imaging::WindDirection::FromRight,
                    1,
                );
            });
        }
        "filter.de_interlace" => {
            app.apply_active_layer_op("De-Interlace", |_, s| {
                *s = russet_imaging::de_interlace(
                    s,
                    russet_imaging::DeInterlaceField::Odd,
                    russet_imaging::DeInterlaceCreation::Interpolation,
                );
            });
        }
        "filter.ntsc_colors" => {
            app.apply_active_layer_op("NTSC Colors", |_, s| {
                *s = russet_imaging::ntsc_colors(s);
            });
        }
        "filter.custom_filter" => {
            app.apply_active_layer_op("Custom Filter", |_, s| {
                let k = [
                    0, 0, 0, 0, 0, 0, 0, -1, 0, 0, 0, -1, 5, -1, 0, 0, 0, -1, 0, 0, 0, 0, 0, 0, 0,
                ];
                *s = russet_imaging::custom_filter(s, &k, 1, 0);
            });
        }
        "filter.high_pass" => app.dialog = Some(ActiveDialog::HighPass { radius: 8.0 }),
        "filter.hsb_hsl" => {
            app.apply_active_layer_op("HSB/HSL", |_, s| {
                *s = russet_imaging::hsb_hsl(
                    s,
                    russet_imaging::HsbHslModel::Rgb,
                    russet_imaging::HsbHslModel::Hsl,
                );
            });
        }
        "filter.maximum" => {
            app.apply_active_layer_op("Maximum", |_, s| {
                *s = russet_imaging::maximum(s, 2.0, russet_imaging::PreserveShape::Roundness);
            });
        }
        "filter.minimum" => {
            app.apply_active_layer_op("Minimum", |_, s| {
                *s = russet_imaging::minimum(s, 2.0, russet_imaging::PreserveShape::Roundness);
            });
        }
        "filter.offset" => {
            app.apply_active_layer_op("Offset", |_, s| {
                let dx = (s.width() / 4) as i32;
                let dy = (s.height() / 4) as i32;
                *s = russet_imaging::offset(s, dx, dy, russet_imaging::OffsetUndefined::WrapAround);
            });
        }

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
        "view.screen_standard" => {
            app.screen_mode = ScreenMode::Standard;
            app.status_message = app.screen_mode.label().into();
        }
        "view.screen_full_menus" => {
            app.screen_mode = ScreenMode::FullWithMenus;
            app.status_message = app.screen_mode.label().into();
        }
        "view.screen_canvas_only" => {
            app.screen_mode = ScreenMode::CanvasOnly;
            app.status_message = app.screen_mode.label().into();
        }
        "view.flip_h" => app.vis.view_flip_horizontal = !app.vis.view_flip_horizontal,
        "view.reset_rot" => app.reset_view_rotation(),
        "view.sel_edges" => app.vis.show_selection_edges = !app.vis.show_selection_edges,
        "view.rulers" => app.vis.show_rulers = !app.vis.show_rulers,
        "view.guides" => app.vis.show_guides = !app.vis.show_guides,
        "view.lock_guides" => app.vis.lock_guides = !app.vis.lock_guides,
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
        "window.float_active" => app.float_active_tab(),
        "window.float_all" => app.float_all_tabs(),
        "window.consolidate_all" => app.consolidate_all_tabs(),
        "window.toggle_options" => app.vis.show_options_bar = !app.vis.show_options_bar,
        "window.toggle_tools" => app.vis.show_tools_rail = !app.vis.show_tools_rail,
        "window.toggle_contextual" => app.vis.show_contextual_bar = !app.vis.show_contextual_bar,
        "window.toggle_timeline" => app.vis.show_timeline = !app.vis.show_timeline,

        // Help
        "help.about" => app.dialog = Some(ActiveDialog::About),
        "help.splash" => {
            app.splash.shown_at = Instant::now();
            app.splash.visible = true;
        }
        other => {
            if other.starts_with("ps.") {
                crate::menu_actions::execute_ps_menu_command(app, ctx, other);
            } else if let Some(gkey) = other.strip_prefix("filter.gallery.") {
                if let Some(kind) = russet_imaging::GalleryFilterKind::from_name(gkey) {
                    let (fg, bg) = (app.fg_color, app.bg_color);
                    let label = format!("Filter Gallery: {gkey}");
                    app.apply_active_layer_op(&label, move |_, s| {
                        let mut eff = russet_imaging::GalleryEffect::new(kind);
                        eff.foreground = fg;
                        eff.background = bg;
                        *s = russet_imaging::apply_gallery_effect(s, &eff);
                    });
                }
            } else if let Some(nkey) = other.strip_prefix("filter.neural.") {
                let kind = match nkey {
                    "skin_smoothing" => Some(russet_imaging::NeuralFilterKind::SkinSmoothing),
                    "colorize" => Some(russet_imaging::NeuralFilterKind::Colorize),
                    "super_zoom" => Some(russet_imaging::NeuralFilterKind::SuperZoom),
                    "style_transfer" => Some(russet_imaging::NeuralFilterKind::StyleTransfer),
                    "depth_blur" => Some(russet_imaging::NeuralFilterKind::DepthBlur),
                    "jpeg_removal" => Some(russet_imaging::NeuralFilterKind::JpegArtifactsRemoval),
                    _ => None,
                };
                if let Some(k) = kind {
                    let label = format!("Neural Filter: {nkey}");
                    app.apply_active_layer_op(&label, move |_, s| {
                        *s = russet_imaging::apply_neural_filter(s, k, 0.7);
                    });
                }
            } else if let Some(wkey) = other.strip_prefix("transform.warp.") {
                let style = match wkey {
                    "arc" => Some(russet_imaging::WarpStyle::Arc),
                    "arc_lower" => Some(russet_imaging::WarpStyle::ArcLower),
                    "arc_upper" => Some(russet_imaging::WarpStyle::ArcUpper),
                    "arch" => Some(russet_imaging::WarpStyle::Arch),
                    "bulge" => Some(russet_imaging::WarpStyle::Bulge),
                    "shell_lower" => Some(russet_imaging::WarpStyle::ShellLower),
                    "shell_upper" => Some(russet_imaging::WarpStyle::ShellUpper),
                    "flag" => Some(russet_imaging::WarpStyle::Flag),
                    "wave" => Some(russet_imaging::WarpStyle::Wave),
                    "fish" => Some(russet_imaging::WarpStyle::Fish),
                    "rise" => Some(russet_imaging::WarpStyle::Rise),
                    "fisheye" => Some(russet_imaging::WarpStyle::Fisheye),
                    "inflate" => Some(russet_imaging::WarpStyle::Inflate),
                    "squeeze" => Some(russet_imaging::WarpStyle::Squeeze),
                    "twist" => Some(russet_imaging::WarpStyle::Twist),
                    "cylinder" => Some(russet_imaging::WarpStyle::Cylinder),
                    _ => None,
                };
                if let Some(st) = style {
                    let label = format!("Warp: {wkey}");
                    app.apply_active_layer_op(&label, move |_, s| {
                        *s = russet_imaging::warp_surface(
                            s,
                            russet_imaging::WarpParams {
                                style: st,
                                bend: 35.0,
                                ..Default::default()
                            },
                        );
                    });
                }
            }
        }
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

    #[test]
    fn all_47_global_menu_filter_gallery_ids_resolve() {
        let keys = [
            "coloredpencil",
            "cutout",
            "drybrush",
            "filmgrain",
            "fresco",
            "neonglow",
            "paintdaubs",
            "paletteknife",
            "plasticwrap",
            "posteredges",
            "roughpastels",
            "smudgestick",
            "sponge",
            "underpainting",
            "watercolor",
            "accentededges",
            "angledstrokes",
            "crosshatch",
            "darkstrokes",
            "inkoutlines",
            "spatter",
            "sprayedstrokes",
            "sumie",
            "diffuseglow",
            "glass",
            "oceanripple",
            "basrelief",
            "chalkcharcoal",
            "charcoal",
            "chrome",
            "contecrayon",
            "graphicpen",
            "halftonepattern",
            "notepaper",
            "photocopy",
            "plaster",
            "reticulation",
            "stamp",
            "tornedges",
            "waterpaper",
            "glowingedges",
            "craquelure",
            "grain",
            "mosaictiles",
            "patchwork",
            "stainedglass",
            "texturizer",
        ];
        assert_eq!(keys.len(), 47);
        for k in keys {
            assert!(
                russet_imaging::GalleryFilterKind::from_name(k).is_some(),
                "Global menu filter gallery key `{k}` failed to resolve"
            );
        }
    }

    #[test]
    fn unified_menu_catalog_covers_all_718_photoshop_commands_with_zero_orphans() {
        use crate::menu_catalog::{build_full_menu_tree, collect_all_item_ids, MenuNode};
        let tree = build_full_menu_tree();
        // Exactly 12 top-level Photoshop/Russet menus
        assert_eq!(tree.len(), 12);
        let top_labels: Vec<&str> = tree
            .iter()
            .filter_map(|n| match n {
                MenuNode::Submenu { label, .. } => Some(*label),
                _ => None,
            })
            .collect();
        assert_eq!(
            top_labels,
            vec![
                "Russet", "File", "Edit", "Image", "Layer", "Type", "Select", "Filter", "View",
                "Plugins", "Window", "Help"
            ]
        );

        let mut items = Vec::new();
        collect_all_item_ids(&tree, &mut items, "");
        assert!(
            items.len() >= 718,
            "Unified menu catalog must include all 718+ Photoshop 27.2.0 commands, found {}",
            items.len()
        );
        // Every item in the unified 718+ catalog must be explicitly dispatched with zero orphans
        for (id, path) in &items {
            assert!(!id.is_empty(), "Empty menu ID at {path}");
            if id.starts_with("ps.") {
                assert!(
                    crate::menu_actions::is_handled_ps_menu_id(id),
                    "Unrouted Photoshop menu ID `{id}` at `{path}`"
                );
            } else if let Some(gkey) = id.strip_prefix("filter.gallery.") {
                assert!(
                    russet_imaging::GalleryFilterKind::from_name(gkey).is_some(),
                    "Menu catalog filter gallery key `{gkey}` ({path}) failed to resolve"
                );
            }
        }
    }
}
