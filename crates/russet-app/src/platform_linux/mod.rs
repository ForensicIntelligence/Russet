//! Native Linux GTK4 + libadwaita shell for Russet (Wave N4).
//!
//! Zero Electron, zero WebView, zero egui. Pure Rust driving native Wayland/X11 GTK4 +
//! libadwaita (`adw::Application`, `adw::ApplicationWindow`, Adwaita Dark + Spectrum CSS,
//! exported `gio::Menu` + optional `PopoverMenuBar`, transient-for floating document windows,
//! native Cairo canvas with 60fps ants, and modeless GTK4 dialogs) backed by `russet-ui-core`.

mod canvas;
mod dialogs;
mod home_and_new;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, Box as GtkBox, Button, CheckButton, ColorDialog, ColorDialogButton,
    CssProvider, DrawingArea, DropDown, GestureClick, Grid, Label, Orientation, PopoverMenu,
    PopoverMenuBar, Scale, ScrolledWindow, Separator, StringList, Window,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use russet_core::BlendMode;
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_ui_core::{
    build_full_menu_tree, hsv_to_rgb, rgb_to_hsv, ActiveTool, CommandOutcome, DialogKind,
    GradientStyleUi, MenuBarPrefs, MenuNode, Point2, PropertyControl, PropertyValue, RussetSession,
    SelectionCombineMode, UpdateHints,
};

use crate::launch::LaunchConfig;

use self::canvas::build_canvas_widget;
use self::dialogs::{
    build_gtk_about_window, build_gtk_dialog_window, build_gtk_splash_window, GtkDialogHandle,
};
use self::home_and_new::{build_gtk_home_screen, build_gtk_new_doc_window};

const SPECTRUM_CSS: &str = r#"
window, .russet-root {
    background-color: #282828;
    color: #ECEEEF;
}
.russet-chrome {
    background-color: #383838;
    border-bottom: 1px solid #1E1E1E;
}
.russet-rail {
    background-color: #383838;
    border-right: 1px solid #1E1E1E;
}
.russet-panel {
    background-color: #323232;
    border-left: 1px solid #1E1E1E;
}
.russet-tabbar {
    background-color: #262626;
    border-bottom: 1px solid #1C1C1C;
}
.russet-statusbar {
    background-color: #2B2B2B;
    border-top: 1px solid #1E1E1E;
    font-size: 11px;
}
button.russet-tool-btn {
    min-width: 34px;
    min-height: 25px;
    padding: 1px 2px;
    background: transparent;
    border: 1px solid transparent;
    border-radius: 4px;
    color: #B8BCC2;
    font-size: 11px;
}
button.russet-tool-btn:hover {
    background-color: #4A4C52;
    color: #FFFFFF;
}
button.russet-tool-active {
    background-color: #1C3D6B;
    border: 1.8px solid #388FFA;
    border-left: 3.5px solid #52AEFF;
    color: #FFFFFF;
}
button.russet-quick-mask-active {
    background-color: #D92638;
    color: #FFFFFF;
    border-radius: 4px;
}
.russet-doc-tab-cell {
    background-color: #2A2A2A;
    border-right: 1px solid #1C1C1C;
    border-top: 2px solid transparent;
    border-radius: 0px;
}
.russet-doc-tab-cell-active {
    background-color: #383838;
    border-right: 1px solid #1C1C1C;
    border-top: 2px solid #2680EB;
    border-radius: 0px;
}
button.russet-doc-tab {
    background: transparent;
    border: none;
    border-radius: 0px;
    padding: 2px 6px;
    font-size: 11px;
    color: #A8ACB2;
}
button.russet-doc-tab-active {
    color: #FFFFFF;
}
.russet-layer-selected {
    background-color: rgba(38, 128, 235, 0.35);
    border-radius: 4px;
}
.russet-about-card {
    background-color: #1C1614;
    border: 1.5px solid #E86A2C;
}
.russet-home-bg {
    background-color: #1E1E1E;
}
.russet-home-header {
    background-color: #262626;
    border-bottom: 1px solid #161616;
}
.russet-home-sidebar {
    background-color: #1C1C1C;
}
.russet-home-badge {
    background-color: #2B1206;
    color: #FF8A4C;
    border: 1.5px solid #E86A2C;
    border-radius: 5px;
    font-weight: 700;
    min-width: 28px;
    min-height: 28px;
    padding: 0 6px;
}
.russet-home-indicator {
    background-color: #FFFFFF;
}
.russet-home-dropzone {
    background-color: #242424;
    border: 1.5px dashed #727272;
    border-radius: 4px;
}
button.russet-newdoc-tab-active {
    color: #FFFFFF;
    border-bottom: 2.5px solid #FFFFFF;
    border-radius: 0px;
}
.russet-ctx-bar {
    background-color: #212328;
    border: 1px solid #4A4E58;
    border-radius: 8px;
    padding: 4px 8px;
    margin: 4px 12px;
}
button.russet-ctx-primary {
    background-color: #2680EB;
    color: #FFFFFF;
    font-weight: 600;
}
.russet-timeline {
    background-color: #232428;
    border-top: 1px solid #1A1B1E;
    padding: 4px 8px;
}
"#;

thread_local! {
    static LINUX_APP: RefCell<Option<LinuxAppState>> = const { RefCell::new(None) };
}

pub fn with_linux_app<R>(f: impl FnOnce(&mut LinuxAppState) -> R) -> Option<R> {
    LINUX_APP.with(|cell| {
        let Ok(mut b) = cell.try_borrow_mut() else {
            return None;
        };
        b.as_mut().map(f)
    })
}

/// Safely closes `About Russet` outside `LINUX_APP`'s `RefCell` borrow so synchronous
/// focus-leave signals cannot re-enter and panic.
pub fn close_about_window_safe() {
    let win = with_linux_app(|app| app.about_window.take()).flatten();
    if let Some(w) = win {
        w.close();
    }
}

pub struct FloatingGtkWindow {
    pub window: Window,
    pub canvas: DrawingArea,
}

pub struct LinuxAppState {
    pub app: adw::Application,
    pub window: adw::ApplicationWindow,
    pub session: RussetSession,
    pub menubar_model: gio::Menu,
    pub in_app_menubar: PopoverMenuBar,
    pub options_bar: GtkBox,
    pub tool_rail: GtkBox,
    pub rail_col_toggle: Button,
    pub tool_grid: Grid,
    pub tab_bar: GtkBox,
    pub main_canvas: DrawingArea,
    pub ctx_task_bar: GtkBox,
    pub timeline_box: GtkBox,
    pub dock_panel: GtkBox,
    pub dock_top_body: GtkBox,
    pub dock_mid_body: GtkBox,
    pub dock_body: GtkBox,
    pub active_dock_top: usize,
    pub active_dock_mid: usize,
    pub status_label: Label,
    pub opt_tool_label: Label,
    pub opt_size_scale: Scale,
    pub opt_size_label: Label,
    pub opt_hard_scale: Scale,
    pub opt_hard_label: Label,
    pub opt_op_scale: Scale,
    pub opt_op_label: Label,
    pub opt_sel_box: GtkBox,
    pub opt_feather_label: Label,
    pub opt_feather_scale: Scale,
    pub opt_grad_box: GtkBox,
    pub opt_nav_box: GtkBox,
    pub opt_crop_box: GtkBox,
    pub opt_extra_box: GtkBox,
    pub tool_buttons: Vec<(usize, Button)>,
    pub fg_btn: ColorDialogButton,
    pub bg_btn: ColorDialogButton,
    pub quick_mask_btn: Button,
    pub screen_mode_btn: Button,
    pub floating_windows: HashMap<u64, FloatingGtkWindow>,
    pub home_screen: GtkBox,
    pub workspace_body: GtkBox,
    pub status_bar_box: GtkBox,
    pub new_doc_window: Option<Window>,
    pub about_window: Option<Window>,
    pub active_dialog: Option<GtkDialogHandle>,
    pub active_dock_tab: usize,
    pub space_held: bool,
    pub start_time: Instant,
}

impl LinuxAppState {
    pub fn resolve_tab_index(&self, uid: u64) -> Option<usize> {
        if uid == 0 {
            if self.session.tabs.is_empty() {
                return None;
            }
            let idx = self.session.active_tab.min(self.session.tabs.len() - 1);
            if self.session.tabs[idx].floating {
                self.session.tabs.iter().position(|t| !t.floating)
            } else {
                Some(idx)
            }
        } else {
            self.session.tabs.iter().position(|t| t.uid == uid)
        }
    }

    pub fn ants_phase(&self) -> f64 {
        (self.start_time.elapsed().as_secs_f64() * 14.0) % 8.0
    }

    pub fn invalidate_all_canvases(&self) {
        self.main_canvas.queue_draw();
        for f in self.floating_windows.values() {
            f.canvas.queue_draw();
        }
    }

    pub fn apply_hints(&mut self, hints: UpdateHints) {
        if hints.redraw_canvas || hints.update_cursor {
            self.invalidate_all_canvases();
        }
        if hints.sync_panels || hints.sync_tabs {
            self.refresh_chrome();
            self.sync_floating_windows();
        }
        if hints.sync_dialogs {
            self.sync_active_dialog();
        }
        if hints.sync_menus {
            self.apply_menu_bar_prefs();
        }
    }

    pub fn handle_command_outcome(&mut self, outcome: CommandOutcome, hints: UpdateHints) {
        match outcome {
            CommandOutcome::Handled | CommandOutcome::Unhandled => {}
            CommandOutcome::RequestOpenFile => {
                if let Some(paths) = rfd::FileDialog::new()
                    .add_filter(
                        "Images & Photoshop",
                        &[
                            "png", "jpg", "jpeg", "webp", "tif", "tiff", "psd", "psb", "photato",
                            "exr",
                        ],
                    )
                    .pick_files()
                {
                    for p in paths {
                        if let Err(e) = self.session.open_file(&p) {
                            self.session.status_message = format!("Open failed: {e}");
                        }
                    }
                }
                self.refresh_chrome();
                self.invalidate_all_canvases();
            }
            CommandOutcome::RequestSaveFile { save_as } => {
                let existing = self
                    .session
                    .active_tab_ref()
                    .and_then(|t| t.file_path.clone());
                if !save_as {
                    if let Some(p) = existing {
                        if let Err(e) = self.session.save_active_to(&p) {
                            self.session.status_message = format!("Save failed: {e}");
                        }
                        self.apply_hints(hints);
                        return;
                    }
                }
                let suggested = self
                    .session
                    .active_tab_ref()
                    .map(|t| format!("{}.png", t.doc.name))
                    .unwrap_or_else(|| "Untitled.png".to_string());
                if let Some(p) = rfd::FileDialog::new().set_file_name(&suggested).save_file() {
                    if let Err(e) = self.session.save_active_to(&p) {
                        self.session.status_message = format!("Save failed: {e}");
                    }
                    self.refresh_chrome();
                }
            }
            CommandOutcome::OpenAbout => {
                self.show_about_window();
            }
            CommandOutcome::CheckForUpdates => {
                let res = russet_ui_core::check_github_releases(
                    env!("CARGO_PKG_VERSION"),
                    self.session.menu_prefs.include_prereleases,
                );
                match res {
                    russet_ui_core::UpdateCheckResult::Available(rel) => {
                        self.session.status_message = format!(
                            "Update available: Russet {} on GitHub Releases",
                            rel.tag_name
                        );
                        let _ = russet_ui_core::open_url_in_browser(&rel.html_url);
                    }
                    russet_ui_core::UpdateCheckResult::UpToDate { installed } => {
                        self.session.status_message =
                            format!("Russet v{installed} is up to date.");
                    }
                    russet_ui_core::UpdateCheckResult::Error(err) => {
                        self.session.status_message = err;
                    }
                }
            }
            CommandOutcome::OpenDialog(kind) => {
                if self.session.active_dialog.as_ref().map(|d| d.spec.kind) != Some(kind) {
                    let dh = self.session.open_dialog(kind);
                    self.apply_hints(dh);
                }
                self.sync_active_dialog();
            }
            CommandOutcome::SwitchDockTab(idx) => {
                self.active_dock_tab = idx.min(7);
                self.rebuild_dock_body();
            }
            CommandOutcome::RequestLoadAtn => {
                if let Some(paths) = rfd::FileDialog::new()
                    .add_filter("Photoshop Actions (.atn)", &["atn"])
                    .pick_files()
                {
                    for p in paths {
                        let h = self.session.actions_load_atn_file(&p);
                        self.apply_hints(h);
                    }
                    self.active_dock_tab = 2;
                    self.rebuild_dock_body();
                }
            }
            CommandOutcome::RequestRunScript => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Photoshop ExtendScript (.jsx, .js)", &["jsx", "js"])
                    .pick_file()
                {
                    let h = self.session.run_extendscript_file(&p);
                    self.apply_hints(h);
                }
            }
            CommandOutcome::RequestLoadPlugin => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter(
                        "Photoshop Plugins (.8bf, .so, UXP manifest.json, .jsx)",
                        &["8bf", "so", "json", "jsx", "js"],
                    )
                    .pick_file()
                {
                    let h = self.session.load_and_run_plugin_file(&p);
                    self.apply_hints(h);
                }
            }
            CommandOutcome::CloseTab(idx) => {
                self.request_close_tab(idx);
            }
            CommandOutcome::MenuBarChanged => {
                self.apply_menu_bar_prefs();
            }
            CommandOutcome::RequestQuit => {
                self.request_quit_app();
            }
        }
        self.apply_hints(hints);
        self.sync_floating_windows();
    }

    pub fn request_close_tab(&mut self, idx: usize) {
        let Some((uid, name, dirty)) = self
            .session
            .tabs
            .get(idx)
            .map(|t| (t.uid, t.doc.name.clone(), t.dirty))
        else {
            return;
        };
        if !dirty {
            self.session.close_tab_force(idx);
            self.sync_floating_windows();
            self.refresh_chrome();
            self.invalidate_all_canvases();
            return;
        }
        let heading = format!("Save changes to \"{}\" before closing?", name);
        let dlg = adw::MessageDialog::new(
            Some(&self.window),
            Some(&heading),
            Some("If you don't save, your changes will be lost."),
        );
        dlg.add_response("cancel", "Cancel");
        dlg.add_response("discard", "Don't Save");
        dlg.add_response("save", "Save");
        dlg.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
        dlg.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dlg.set_default_response(Some("save"));
        dlg.set_close_response("cancel");
        dlg.connect_response(None, move |_, resp| {
            with_linux_app(|app| {
                let Some(pos) = app.session.tabs.iter().position(|t| t.uid == uid) else {
                    return;
                };
                match resp {
                    "save" => {
                        app.session.active_tab = pos;
                        let existing = app.session.tabs[pos].file_path.clone();
                        let saved = if let Some(p) = existing {
                            app.session.save_active_to(&p).is_ok()
                        } else {
                            let suggested = format!("{}.png", app.session.tabs[pos].doc.name);
                            if let Some(p) =
                                rfd::FileDialog::new().set_file_name(&suggested).save_file()
                            {
                                app.session.save_active_to(&p).is_ok()
                            } else {
                                false
                            }
                        };
                        if saved {
                            app.session.close_tab_force(pos);
                            app.sync_floating_windows();
                            app.refresh_chrome();
                            app.invalidate_all_canvases();
                        }
                    }
                    "discard" => {
                        app.session.close_tab_force(pos);
                        app.sync_floating_windows();
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    }
                    _ => {}
                }
            });
        });
        dlg.present();
    }

    pub fn request_quit_app(&self) {
        if !self.session.has_dirty_tabs() {
            self.app.quit();
            return;
        }
        let dirty_count = self.session.tabs.iter().filter(|t| t.dirty).count();
        let heading = format!(
            "You have {} unsaved document{}. Quit Russet?",
            dirty_count,
            if dirty_count == 1 { "" } else { "s" }
        );
        let dlg = adw::MessageDialog::new(
            Some(&self.window),
            Some(&heading),
            Some("Unsaved changes will be lost if you quit without saving."),
        );
        dlg.add_response("cancel", "Cancel");
        dlg.add_response("quit", "Discard & Quit");
        dlg.set_response_appearance("quit", adw::ResponseAppearance::Destructive);
        dlg.set_default_response(Some("cancel"));
        dlg.set_close_response("cancel");
        dlg.connect_response(None, move |_, resp| {
            if resp == "quit" {
                with_linux_app(|app| app.app.quit());
            }
        });
        dlg.present();
    }

    pub fn show_canvas_context_menu(&self, anchor: &DrawingArea, pos: Point2) {
        let menu = gio::Menu::new();
        let add_item = |sec: &gio::Menu, label: &str, cmd: &str| {
            let item = gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(Some("app.cmd"), Some(&cmd.to_variant()));
            sec.append_item(&item);
        };

        if self.session.tool.is_brush_tool() {
            let sz_sec = gio::Menu::new();
            for &sz in &[6, 16, 32, 64, 128, 256] {
                add_item(
                    &sz_sec,
                    &format!("Brush Size: {sz} px"),
                    &format!("__brush_size__{sz}"),
                );
            }
            menu.append_section(None, &sz_sec);
            let hd_sec = gio::Menu::new();
            for &(lbl, pct) in &[
                ("Hardness: 0% (Soft)", 0),
                ("Hardness: 50% (Medium)", 50),
                ("Hardness: 85% (Crisp)", 85),
                ("Hardness: 100% (Hard)", 100),
            ] {
                add_item(&hd_sec, lbl, &format!("__brush_hard__{pct}"));
            }
            menu.append_section(None, &hd_sec);
        } else if self.session.tool.is_selection_tool()
            || self
                .session
                .active_tab_ref()
                .and_then(|t| t.doc.selection.as_ref())
                .is_some()
        {
            let sel_sec = gio::Menu::new();
            add_item(&sel_sec, "Deselect (Ctrl+D)", "select.deselect");
            add_item(&sel_sec, "Select Inverse (Shift+Ctrl+I)", "select.inverse");
            add_item(&sel_sec, "Feather...", "select.feather");
            add_item(&sel_sec, "Fill...", "edit.fill");
            add_item(&sel_sec, "Stroke...", "ps.edit.stroke");
            menu.append_section(None, &sel_sec);
        }

        let gen_sec = gio::Menu::new();
        add_item(&gen_sec, "Free Transform (Ctrl+T)", "edit.free_transform");
        add_item(&gen_sec, "Duplicate Layer (Ctrl+J)", "layer.duplicate");
        add_item(&gen_sec, "New Layer", "ps.layer.new.layer");
        menu.append_section(None, &gen_sec);

        let view_sec = gio::Menu::new();
        add_item(&view_sec, "Fit on Screen (Ctrl+0)", "view.fit");
        add_item(&view_sec, "100% (Ctrl+1)", "view.actual");
        add_item(&view_sec, "Toggle Rulers (Ctrl+R)", "view.rulers");
        add_item(&view_sec, "Toggle Quick Compare (\\)", "__quick_compare__");
        menu.append_section(None, &view_sec);

        let pop = PopoverMenu::from_model(Some(&menu));
        pop.set_parent(anchor);
        pop.set_has_arrow(false);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(
            pos.x.round() as i32,
            pos.y.round() as i32,
            1,
            1,
        )));
        pop.popup();
    }

    pub fn show_about_window(&mut self) {
        self.close_about_window();
        let gpu = format!(
            "{} ({})",
            self.session.engine.kind().label(),
            self.session.engine.device_name()
        );
        self.about_window = Some(build_gtk_about_window(&self.window, &gpu));
    }

    pub fn close_about_window(&mut self) {
        if let Some(w) = self.about_window.take() {
            w.close();
        }
    }

    pub fn run_open_dialog(&mut self) {
        self.handle_command_outcome(CommandOutcome::RequestOpenFile, UpdateHints::all());
    }

    pub fn open_new_document_window(&mut self) {
        if let Some(w) = self.new_doc_window.take() {
            w.close();
        }
        let default_name = self.session.next_untitled_name();
        self.new_doc_window = Some(build_gtk_new_doc_window(&self.window, default_name));
    }

    pub fn sync_active_dialog(&mut self) {
        if let Some(dlg) = self.session.active_dialog.as_ref() {
            if dlg.spec.kind == DialogKind::NewDocument {
                self.session.active_dialog = None;
                self.open_new_document_window();
                return;
            }
            if self.active_dialog.is_none() {
                self.active_dialog = Some(build_gtk_dialog_window(&self.window, dlg));
            }
        } else {
            self.close_dialog_window();
        }
    }

    pub fn close_dialog_window(&mut self) {
        if let Some(d) = self.active_dialog.take() {
            d.window.close();
        }
    }

    pub fn apply_menu_bar_prefs(&mut self) {
        if self.session.menu_prefs.show_global_menu {
            self.app.set_menubar(Some(&self.menubar_model));
        } else {
            self.app.set_menubar(Option::<&gio::MenuModel>::None);
        }
        self.in_app_menubar
            .set_visible(self.session.menu_prefs.show_in_app_menu);
    }

    pub fn sync_floating_windows(&mut self) {
        let floating_uids: Vec<(u64, String)> = self
            .session
            .tabs
            .iter()
            .filter(|t| t.floating)
            .map(|t| (t.uid, t.display_title()))
            .collect();

        let stale: Vec<u64> = self
            .floating_windows
            .keys()
            .copied()
            .filter(|uid| !floating_uids.iter().any(|(u, _)| u == uid))
            .collect();
        for uid in stale {
            if let Some(f) = self.floating_windows.remove(&uid) {
                f.window.close();
            }
        }

        for (uid, title) in floating_uids {
            if let Some(f) = self.floating_windows.get(&uid) {
                f.window.set_title(Some(&title));
                f.canvas.queue_draw();
                continue;
            }
            // `transient_for` keeps floating docs strictly above main window on Wayland & X11!
            let win = Window::builder()
                .title(&title)
                .default_width(840)
                .default_height(600)
                .transient_for(&self.window)
                .modal(false)
                .build();
            let canvas = build_canvas_widget(uid);
            win.set_child(Some(&canvas));
            win.connect_close_request(move |_| {
                with_linux_app(|app| {
                    if let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) {
                        app.session.tabs[idx].floating = false;
                    }
                    app.floating_windows.remove(&uid);
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                });
                gtk4::glib::Propagation::Proceed
            });
            win.present();
            self.floating_windows.insert(
                uid,
                FloatingGtkWindow {
                    window: win,
                    canvas,
                },
            );
        }
    }

    pub fn refresh_chrome(&mut self) {
        let show_home = self.session.is_home_visible();
        self.home_screen.set_visible(show_home);
        self.workspace_body.set_visible(!show_home);
        self.status_bar_box.set_visible(!show_home);
        self.options_bar
            .set_visible(!show_home && self.session.show_options_bar);
        self.tool_rail.set_visible(self.session.show_tools_rail);
        self.dock_panel.set_visible(self.session.show_right_dock);
        self.timeline_box
            .set_visible(!show_home && self.session.show_timeline);
        self.refresh_tool_rail();
        self.refresh_options_labels();
        self.rebuild_tab_bar();
        self.rebuild_contextual_task_bar();
        self.rebuild_timeline_bar();
        self.rebuild_dock_body();
        self.refresh_status_bar();
    }

    fn refresh_tool_rail(&self) {
        let dbl = self.session.double_column_rail;
        self.tool_rail
            .set_size_request(if dbl { 78 } else { 46 }, -1);
        self.rail_col_toggle.set_label(if dbl { "«" } else { "»" });

        // Reflow 21 tool buttons in 1 or 2 columns inside `tool_grid`
        for (_, btn) in &self.tool_buttons {
            if btn.parent().is_some() {
                self.tool_grid.remove(btn);
            }
        }
        let active = self.session.tool;
        for (i, (gidx, btn)) in self.tool_buttons.iter().enumerate() {
            let (col, row) = if dbl {
                ((i % 2) as i32, (i / 2) as i32)
            } else {
                (0, i as i32)
            };
            self.tool_grid.attach(btn, col, row, 1, 1);

            let group = ActiveTool::GROUPS[*gidx];
            let is_active = group.contains(&active);
            let shown = if is_active {
                active
            } else {
                self.session
                    .remembered_tools
                    .get(gidx)
                    .copied()
                    .unwrap_or(group[0])
            };
            let sc = shown.shortcut();
            let base = if !sc.is_empty() {
                sc
            } else {
                &shown.title()[..1]
            };
            let lbl = if group.len() > 1 {
                format!("{base}◢")
            } else {
                base.to_string()
            };
            btn.set_label(&lbl);
            let tip = if !sc.is_empty() {
                format!("{} ({}) - Right-click for sub-tools", shown.title(), sc)
            } else {
                format!("{} - Right-click for sub-tools", shown.title())
            };
            btn.set_tooltip_text(Some(&tip));
            if is_active {
                btn.add_css_class("russet-tool-active");
            } else {
                btn.remove_css_class("russet-tool-active");
            }
        }
        let fg = self.session.fg_color;
        let bg = self.session.bg_color;
        self.fg_btn.set_rgba(&gdk::RGBA::new(
            fg[0] as f32 / 255.0,
            fg[1] as f32 / 255.0,
            fg[2] as f32 / 255.0,
            1.0,
        ));
        self.bg_btn.set_rgba(&gdk::RGBA::new(
            bg[0] as f32 / 255.0,
            bg[1] as f32 / 255.0,
            bg[2] as f32 / 255.0,
            1.0,
        ));
        if self.session.quick_mask_mode {
            self.quick_mask_btn
                .add_css_class("russet-quick-mask-active");
        } else {
            self.quick_mask_btn
                .remove_css_class("russet-quick-mask-active");
        }
        self.screen_mode_btn
            .set_tooltip_text(Some(&format!("{} (F)", self.session.screen_mode.label())));
    }

    fn refresh_options_labels(&self) {
        let tool = self.session.tool;
        let sc = tool.shortcut();
        let txt = if !sc.is_empty() {
            format!("{} ({})", tool.title(), sc)
        } else {
            tool.title().to_string()
        };
        self.opt_tool_label.set_text(&txt);

        let is_brush = tool.is_brush_tool();
        let is_sel = tool.is_selection_tool();
        let is_grad = tool == ActiveTool::Gradient;
        let is_crop = matches!(tool, ActiveTool::Crop | ActiveTool::PerspectiveCrop);
        let is_nav = !is_brush && !is_sel && !is_grad && !is_crop;

        self.opt_size_label.set_visible(is_brush);
        self.opt_size_scale.set_visible(is_brush);
        self.opt_hard_label.set_visible(is_brush);
        self.opt_hard_scale.set_visible(is_brush);
        self.opt_op_label.set_visible(is_brush || is_grad);
        self.opt_op_scale.set_visible(is_brush || is_grad);
        self.opt_sel_box.set_visible(is_sel);
        self.opt_grad_box.set_visible(is_grad);
        self.opt_crop_box.set_visible(is_crop);
        self.opt_nav_box.set_visible(is_nav);

        if is_brush || is_grad {
            self.opt_size_scale
                .set_value(self.session.brush.size as f64);
            self.opt_size_label
                .set_text(&format!("Size: {:.0} px", self.session.brush.size));
            self.opt_hard_scale
                .set_value((self.session.brush.hardness * 100.0) as f64);
            self.opt_hard_label.set_text(&format!(
                "Hardness: {:.0}%",
                self.session.brush.hardness * 100.0
            ));
            self.opt_op_scale
                .set_value((self.session.brush.opacity * 100.0) as f64);
            self.opt_op_label.set_text(&format!(
                "Opacity: {:.0}%",
                self.session.brush.opacity * 100.0
            ));
        }
        if is_sel {
            self.opt_feather_scale
                .set_value(self.session.sel_opts.feather_px as f64);
            self.opt_feather_label.set_text(&format!(
                "Feather: {:.0} px",
                self.session.sel_opts.feather_px
            ));
        }

        // Context-sensitive per-tool extra controls (Wave P3 parity)
        clear_gtk_box(&self.opt_extra_box);
        if matches!(
            tool,
            ActiveTool::Brush | ActiveTool::Pencil | ActiveTool::Eraser | ActiveTool::MixerBrush
        ) {
            self.opt_extra_box.append(&Label::new(Some("Sym:")));
            let dd = DropDown::new(
                Some(StringList::new(&[
                    "Off",
                    "Vertical",
                    "Horizontal",
                    "Dual",
                    "Radial 4",
                ])),
                gtk4::Expression::NONE,
            );
            dd.set_selected((self.session.brush.symmetry_mode as u32).min(4));
            dd.connect_selected_notify(|d| {
                let idx = d.selected() as u8;
                with_linux_app(|app| {
                    app.session.brush.symmetry_mode = idx;
                });
            });
            self.opt_extra_box.append(&dd);
        } else if matches!(
            tool,
            ActiveTool::CloneStamp | ActiveTool::HealingBrush | ActiveTool::SpotHealing
        ) {
            let aligned = CheckButton::with_label("Aligned");
            aligned.set_active(self.session.brush.clone_aligned);
            aligned.connect_toggled(|c| {
                let v = c.is_active();
                with_linux_app(|app| {
                    app.session.brush.clone_aligned = v;
                });
            });
            let sample_all = CheckButton::with_label("Sample All");
            sample_all.set_active(self.session.brush.sample_all_layers);
            sample_all.connect_toggled(|c| {
                let v = c.is_active();
                with_linux_app(|app| {
                    app.session.brush.sample_all_layers = v;
                });
            });
            self.opt_extra_box.append(&aligned);
            self.opt_extra_box.append(&sample_all);
        } else if matches!(tool, ActiveTool::Dodge | ActiveTool::Burn) {
            self.opt_extra_box.append(&Label::new(Some("Range:")));
            let dd = DropDown::new(
                Some(StringList::new(&["Shadows", "Midtones", "Highlights"])),
                gtk4::Expression::NONE,
            );
            dd.set_selected((self.session.brush.dodge_burn_range as u32).min(2));
            dd.connect_selected_notify(|d| {
                let idx = d.selected() as u8;
                with_linux_app(|app| {
                    app.session.brush.dodge_burn_range = idx;
                });
            });
            self.opt_extra_box.append(&dd);
        } else if matches!(tool, ActiveTool::MagicWand | ActiveTool::QuickSelection) {
            let contig = CheckButton::with_label("Contiguous");
            contig.set_active(self.session.sel_opts.contiguous);
            contig.connect_toggled(|c| {
                let v = c.is_active();
                with_linux_app(|app| {
                    app.session.sel_opts.contiguous = v;
                });
            });
            let sample_all = CheckButton::with_label("Sample All");
            sample_all.set_active(self.session.sel_opts.sample_all_layers);
            sample_all.connect_toggled(|c| {
                let v = c.is_active();
                with_linux_app(|app| {
                    app.session.sel_opts.sample_all_layers = v;
                });
            });
            self.opt_extra_box.append(&contig);
            self.opt_extra_box.append(&sample_all);
        } else if matches!(tool, ActiveTool::Marquee | ActiveTool::EllipticalMarquee) {
            self.opt_extra_box.append(&Label::new(Some("Style:")));
            let dd = DropDown::new(
                Some(StringList::new(&["Normal", "Fixed Ratio", "Fixed Size"])),
                gtk4::Expression::NONE,
            );
            dd.set_selected((self.session.sel_opts.marquee_style as u32).min(2));
            dd.connect_selected_notify(|d| {
                let idx = d.selected() as u8;
                with_linux_app(|app| {
                    app.session.sel_opts.marquee_style = idx;
                });
            });
            self.opt_extra_box.append(&dd);
        } else if matches!(tool, ActiveTool::Eyedropper | ActiveTool::ColorSampler) {
            self.opt_extra_box.append(&Label::new(Some("Sample:")));
            let dd = DropDown::new(
                Some(StringList::new(&[
                    "Point", "3x3 Avg", "5x5 Avg", "11x11", "31x31", "51x51", "101x101",
                ])),
                gtk4::Expression::NONE,
            );
            dd.set_selected((self.session.brush.eyedropper_sample_size as u32).min(6));
            dd.connect_selected_notify(|d| {
                let idx = d.selected() as usize;
                with_linux_app(|app| {
                    app.session.brush.eyedropper_sample_size = idx;
                });
            });
            self.opt_extra_box.append(&dd);
        } else if matches!(
            tool,
            ActiveTool::HorizontalType | ActiveTool::VerticalType | ActiveTool::TypeMask
        ) {
            let lbl = Label::new(Some(&format!(
                "Size: {:.0} pt",
                self.session.type_opts.size_pt
            )));
            let adj = Adjustment::new(
                self.session.type_opts.size_pt as f64,
                8.0,
                180.0,
                1.0,
                10.0,
                0.0,
            );
            let sl = Scale::new(Orientation::Horizontal, Some(&adj));
            sl.set_size_request(100, -1);
            sl.set_draw_value(false);
            let lbl_c = lbl.clone();
            sl.connect_value_changed(move |s| {
                let v = s.value() as f32;
                lbl_c.set_text(&format!("Size: {:.0} pt", v));
                with_linux_app(|app| {
                    app.session.type_opts.size_pt = v.clamp(8.0, 180.0);
                });
            });
            let bold = CheckButton::with_label("Bold");
            bold.set_active(self.session.type_opts.bold);
            bold.connect_toggled(|c| {
                let v = c.is_active();
                with_linux_app(|app| {
                    app.session.type_opts.bold = v;
                });
            });
            let italic = CheckButton::with_label("Italic");
            italic.set_active(self.session.type_opts.italic);
            italic.connect_toggled(|c| {
                let v = c.is_active();
                with_linux_app(|app| {
                    app.session.type_opts.italic = v;
                });
            });
            self.opt_extra_box.append(&lbl);
            self.opt_extra_box.append(&sl);
            self.opt_extra_box.append(&bold);
            self.opt_extra_box.append(&italic);
        } else if matches!(
            tool,
            ActiveTool::Rectangle
                | ActiveTool::Ellipse
                | ActiveTool::Triangle
                | ActiveTool::Polygon
                | ActiveTool::Star
                | ActiveTool::Line
                | ActiveTool::CustomShape
        ) {
            let fill = CheckButton::with_label("Fill");
            fill.set_active(self.session.shape_opts.fill_enabled);
            fill.connect_toggled(|c| {
                let v = c.is_active();
                with_linux_app(|app| {
                    app.session.shape_opts.fill_enabled = v;
                });
            });
            let stroke = CheckButton::with_label("Stroke");
            stroke.set_active(self.session.shape_opts.stroke_enabled);
            stroke.connect_toggled(|c| {
                let v = c.is_active();
                with_linux_app(|app| {
                    app.session.shape_opts.stroke_enabled = v;
                });
            });
            let lbl = Label::new(Some(&format!(
                "W: {:.0}px",
                self.session.shape_opts.stroke_width
            )));
            let adj = Adjustment::new(
                self.session.shape_opts.stroke_width as f64,
                0.0,
                32.0,
                1.0,
                4.0,
                0.0,
            );
            let sl = Scale::new(Orientation::Horizontal, Some(&adj));
            sl.set_size_request(80, -1);
            sl.set_draw_value(false);
            let lbl_c = lbl.clone();
            sl.connect_value_changed(move |s| {
                let v = s.value() as f32;
                lbl_c.set_text(&format!("W: {:.0}px", v));
                with_linux_app(|app| {
                    app.session.shape_opts.stroke_width = v.clamp(0.0, 32.0);
                });
            });
            self.opt_extra_box.append(&fill);
            self.opt_extra_box.append(&stroke);
            self.opt_extra_box.append(&lbl);
            self.opt_extra_box.append(&sl);
        }
    }

    fn rebuild_tab_bar(&self) {
        clear_gtk_box(&self.tab_bar);
        let active_idx = self.session.active_tab;
        for (i, tab) in self.session.tabs.iter().enumerate() {
            let uid = tab.uid;
            let is_active = i == active_idx;
            let is_floating = tab.floating;
            let cell = GtkBox::new(Orientation::Horizontal, 0);
            cell.add_css_class(if is_active {
                "russet-doc-tab-cell-active"
            } else {
                "russet-doc-tab-cell"
            });
            let title = format!(
                "{}{}",
                tab.display_title(),
                if is_floating { " [Float]" } else { "" }
            );
            let btn = Button::with_label(&title);
            btn.add_css_class("russet-doc-tab");
            if is_active {
                btn.add_css_class("russet-doc-tab-active");
            }
            btn.set_tooltip_text(Some("Click to switch · Right-click for Tab Options"));
            btn.connect_clicked(move |_| {
                with_linux_app(|app| {
                    if let Some(pos) = app.session.tabs.iter().position(|t| t.uid == uid) {
                        app.session.active_tab = pos;
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    }
                });
            });

            // Right-click Adobe Tab Context Menu
            let rclick = GestureClick::new();
            rclick.set_button(3);
            let btn_anchor = btn.clone();
            rclick.connect_pressed(move |_, _, _, _| {
                let menu = gio::Menu::new();
                let add = |sec: &gio::Menu, label: &str, cmd: String| {
                    let item = gio::MenuItem::new(Some(label), None);
                    item.set_action_and_target_value(Some("app.cmd"), Some(&cmd.to_variant()));
                    sec.append_item(&item);
                };
                let s1 = gio::Menu::new();
                add(&s1, "Close (Ctrl+W)", format!("__tab_close__{uid}"));
                add(&s1, "Close Others", format!("__tab_close_others__{uid}"));
                add(&s1, "Close All", "__tab_close_all__".to_string());
                menu.append_section(None, &s1);
                let s2 = gio::Menu::new();
                add(
                    &s2,
                    if is_floating {
                        "Move to Main Window (Dock Tab)"
                    } else {
                        "Float in Window"
                    },
                    format!("__tab_float__{uid}"),
                );
                add(
                    &s2,
                    "Consolidate All to Tabs",
                    "__tab_consolidate__".to_string(),
                );
                menu.append_section(None, &s2);
                let s3 = gio::Menu::new();
                add(&s3, "Duplicate...", "ps.image.duplicate".to_string());
                add(&s3, "Image Size...", "image.size".to_string());
                add(&s3, "Canvas Size...", "image.canvas_size".to_string());
                menu.append_section(None, &s3);

                let pop = PopoverMenu::from_model(Some(&menu));
                pop.set_parent(&btn_anchor);
                pop.popup();
            });
            btn.add_controller(rclick);

            let close_btn = Button::with_label("×");
            close_btn.add_css_class("flat");
            close_btn.set_tooltip_text(Some("Close Tab (Ctrl+W)"));
            close_btn.connect_clicked(move |_| {
                with_linux_app(|app| {
                    if let Some(pos) = app.session.tabs.iter().position(|t| t.uid == uid) {
                        app.request_close_tab(pos);
                    }
                });
            });
            cell.append(&btn);
            cell.append(&close_btn);
            self.tab_bar.append(&cell);
        }

        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        self.tab_bar.append(&spacer);

        if !self.session.tabs.is_empty() {
            let is_floating = self
                .session
                .active_tab_ref()
                .map(|t| t.floating)
                .unwrap_or(false);
            let fbtn = Button::with_label(if is_floating { "Dock Tab" } else { "Float Win" });
            fbtn.connect_clicked(move |_| {
                with_linux_app(|app| {
                    if let Some(tab) = app.session.active_tab_mut() {
                        tab.floating = !tab.floating;
                    }
                    app.sync_floating_windows();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                });
            });
            self.tab_bar.append(&fbtn);
        }
    }

    fn rebuild_contextual_task_bar(&self) {
        clear_gtk_box(&self.ctx_task_bar);
        let items = self.session.contextual_task_bar_items();
        if self.session.is_home_visible() || items.is_empty() {
            self.ctx_task_bar.set_visible(false);
            return;
        }
        self.ctx_task_bar.set_visible(true);
        for item in items {
            let btn = Button::with_label(item.label);
            if item.primary {
                btn.add_css_class("russet-ctx-primary");
            }
            let cmd = item.command_id;
            btn.connect_clicked(move |_| {
                with_linux_app(|app| {
                    let (outcome, hints) = app.session.execute_command(cmd);
                    app.handle_command_outcome(outcome, hints);
                });
            });
            self.ctx_task_bar.append(&btn);
        }
    }

    fn rebuild_timeline_bar(&self) {
        clear_gtk_box(&self.timeline_box);
        if !self.session.show_timeline || self.session.is_home_visible() {
            return;
        }
        let lbl = Label::new(Some(&format!(
            "Timeline ({} frames · {} fps)",
            self.session.timeline_frame_count, self.session.timeline_fps
        )));
        self.timeline_box.append(&lbl);
        let play = Button::with_label(if self.session.timeline_playing {
            "■ Stop"
        } else {
            "▶ Play"
        });
        play.connect_clicked(|_| {
            with_linux_app(|app| {
                app.session.timeline_playing = !app.session.timeline_playing;
                app.rebuild_timeline_bar();
            });
        });
        let add_f = Button::with_label("+ Frame");
        add_f.connect_clicked(|_| {
            with_linux_app(|app| {
                app.session.timeline_frame_count += 1;
                app.session.active_timeline_frame = app.session.timeline_frame_count - 1;
                app.rebuild_timeline_bar();
            });
        });
        let del_f = Button::with_label("Del");
        del_f.connect_clicked(|_| {
            with_linux_app(|app| {
                app.session.timeline_frame_count =
                    app.session.timeline_frame_count.saturating_sub(1).max(1);
                app.session.active_timeline_frame = app
                    .session
                    .active_timeline_frame
                    .min(app.session.timeline_frame_count - 1);
                app.rebuild_timeline_bar();
            });
        });
        self.timeline_box.append(&play);
        self.timeline_box.append(&add_f);
        self.timeline_box.append(&del_f);
    }

    fn rebuild_dock_body(&self) {
        // 3-Pane Stacked Right Dock (matches macOS AppKit & Photato layout):
        // Top: Color (2D HSB Color Square + Hue Bar) / Swatch / Info
        clear_gtk_box(&self.dock_top_body);
        match self.active_dock_top {
            0 => self.build_color_dock(&self.dock_top_body),
            1 => self.build_swatches_dock_into(&self.dock_top_body),
            _ => self.build_info_dock_into(&self.dock_top_body),
        }
        // Middle: Props (with Remove Background & Select Subject) / 4x4 Adjust / Actions / History
        clear_gtk_box(&self.dock_mid_body);
        match self.active_dock_mid {
            0 => self.build_properties_dock_into(&self.dock_mid_body),
            1 => self.build_adjust_dock_into(&self.dock_mid_body),
            2 => self.build_actions_dock_into(&self.dock_mid_body),
            _ => self.build_history_dock_into(&self.dock_mid_body),
        }
        // Bottom: Layers / Channels
        clear_gtk_box(&self.dock_body);
        match self.active_dock_tab {
            0 => self.build_layers_dock(),
            _ => self.build_channels_dock(),
        }
    }

    fn build_channels_dock(&self) {
        let Some(tab) = self.session.active_tab_ref() else {
            let lbl = Label::new(Some("No active document"));
            lbl.set_margin_top(12);
            self.dock_body.append(&lbl);
            return;
        };
        let cp = &self.session.channels_panel;
        let mut rows: Vec<(usize, String, bool, bool)> = vec![
            (
                0,
                "RGB (Composite)".to_string(),
                cp.show_red && cp.show_green && cp.show_blue,
                cp.solo_rgb.is_none() && cp.active_alpha.is_none(),
            ),
            (1, "Red".to_string(), cp.show_red, cp.solo_rgb == Some(0)),
            (
                2,
                "Green".to_string(),
                cp.show_green,
                cp.solo_rgb == Some(1),
            ),
            (3, "Blue".to_string(), cp.show_blue, cp.solo_rgb == Some(2)),
        ];
        for (i, ch) in tab.doc.alpha_channels.iter().enumerate() {
            rows.push((
                4 + i,
                format!("{} (Alpha)", ch.name),
                cp.visible_alphas.contains(&i),
                cp.active_alpha == Some(i),
            ));
        }
        for (row_idx, name, vis, selected) in rows {
            let row = GtkBox::new(Orientation::Horizontal, 4);
            row.set_margin_start(6);
            row.set_margin_end(6);
            let eye = Button::with_label(if vis { "👁" } else { "·" });
            eye.connect_clicked(move |_| {
                with_linux_app(|app| {
                    let h = app.session.channels_toggle_eye(row_idx);
                    app.apply_hints(h);
                });
            });
            let prefix = if selected { "▸ " } else { "  " };
            let btn = Button::with_label(&format!("{prefix}{name}"));
            btn.set_hexpand(true);
            btn.connect_clicked(move |_| {
                with_linux_app(|app| {
                    let h = app.session.channels_select_row(row_idx);
                    app.apply_hints(h);
                });
            });
            row.append(&eye);
            row.append(&btn);
            self.dock_body.append(&row);
        }
        let bar = GtkBox::new(Orientation::Horizontal, 4);
        bar.set_margin_top(8);
        bar.set_margin_start(6);
        bar.set_margin_end(6);
        let save_b = Button::with_label("Save Sel");
        save_b.set_hexpand(true);
        save_b.connect_clicked(|_| {
            with_linux_app(|app| {
                let h = app.session.channels_save_selection();
                app.apply_hints(h);
            });
        });
        let load_b = Button::with_label("Load Sel");
        load_b.set_hexpand(true);
        load_b.connect_clicked(|_| {
            with_linux_app(|app| {
                let h = app.session.channels_load_selected_as_selection();
                app.apply_hints(h);
            });
        });
        let del_b = Button::with_label("Delete");
        del_b.set_hexpand(true);
        del_b.connect_clicked(|_| {
            with_linux_app(|app| {
                let h = app.session.channels_delete_selected();
                app.apply_hints(h);
            });
        });
        bar.append(&save_b);
        bar.append(&load_b);
        bar.append(&del_b);
        self.dock_body.append(&bar);
    }

    fn build_actions_dock_into(&self, container: &GtkBox) {
        let items = self.session.actions_panel.flat_items();
        let sel_idx = self.session.actions_panel.selected_flat_idx;
        let hdr = Label::new(Some(&format!("{} Actions (.atn Studio)", items.len())));
        hdr.set_halign(Align::Start);
        hdr.set_margin_start(8);
        hdr.set_margin_top(4);
        container.append(&hdr);

        for (flat_idx, item) in items.iter().enumerate() {
            let prefix = if flat_idx == sel_idx { "▶ " } else { "  " };
            let b = Button::with_label(&format!(
                "{prefix}{} ({} steps)",
                item.action_name, item.step_count
            ));
            b.set_margin_start(6);
            b.set_margin_end(6);
            b.connect_clicked(move |_| {
                with_linux_app(|app| {
                    app.session.actions_panel.selected_flat_idx = flat_idx;
                    app.rebuild_dock_body();
                });
            });
            container.append(&b);
        }

        if !self.session.actions_panel.last_report.is_empty() {
            let rep = Label::new(Some(&self.session.actions_panel.last_report));
            rep.set_halign(Align::Start);
            rep.set_margin_start(8);
            rep.add_css_class("dim-label");
            container.append(&rep);
        }

        let bar = GtkBox::new(Orientation::Horizontal, 4);
        bar.set_margin_top(8);
        bar.set_margin_start(6);
        bar.set_margin_end(6);
        let play_b = Button::with_label("▶ Play");
        play_b.set_hexpand(true);
        play_b.connect_clicked(|_| {
            with_linux_app(|app| {
                let h = app.session.actions_play_selected();
                app.apply_hints(h);
            });
        });
        let load_b = Button::with_label("Load .atn…");
        load_b.set_hexpand(true);
        load_b.connect_clicked(|_| {
            with_linux_app(|app| {
                app.handle_command_outcome(CommandOutcome::RequestLoadAtn, UpdateHints::default());
            });
        });
        bar.append(&play_b);
        bar.append(&load_b);
        container.append(&bar);
    }

    fn build_layers_dock(&self) {
        let Some(tab) = self.session.active_tab_ref() else {
            let lbl = Label::new(Some("No active document"));
            lbl.set_margin_top(12);
            self.dock_body.append(&lbl);
            return;
        };

        let active_layer = tab
            .doc
            .active_layer_id
            .and_then(|id| tab.doc.layers.iter().find(|l| l.id == id));
        let modes = blend_modes_list();
        let mode_names: Vec<String> = modes.iter().map(|m| format!("{m:?}")).collect();
        let mode_refs: Vec<&str> = mode_names.iter().map(|s| s.as_str()).collect();

        let top_row = GtkBox::new(Orientation::Horizontal, 6);
        top_row.set_margin_start(6);
        top_row.set_margin_end(6);
        let dd = DropDown::new(Some(StringList::new(&mode_refs)), gtk4::Expression::NONE);
        if let Some(l) = active_layer {
            if let Some(pos) = modes.iter().position(|m| *m == l.blend_mode) {
                dd.set_selected(pos as u32);
            }
        }
        dd.connect_selected_notify(move |d| {
            let idx = d.selected() as usize;
            let modes = blend_modes_list();
            if let Some(&mode) = modes.get(idx) {
                with_linux_app(|app| {
                    if let Some(lid) = app
                        .session
                        .active_tab_ref()
                        .and_then(|t| t.doc.active_layer_id)
                    {
                        app.session.set_layer_blend_mode(lid, mode);
                        app.invalidate_all_canvases();
                    }
                });
            }
        });
        top_row.append(&dd);

        let adj = Adjustment::new(
            active_layer
                .map(|l| (l.opacity * 100.0) as f64)
                .unwrap_or(100.0),
            0.0,
            100.0,
            1.0,
            10.0,
            0.0,
        );
        let op_sl = Scale::new(Orientation::Horizontal, Some(&adj));
        op_sl.set_hexpand(true);
        op_sl.set_draw_value(false);
        op_sl.connect_value_changed(move |s| {
            let v = (s.value() / 100.0).clamp(0.0, 1.0) as f32;
            with_linux_app(|app| {
                if let Some(lid) = app
                    .session
                    .active_tab_ref()
                    .and_then(|t| t.doc.active_layer_id)
                {
                    app.session.set_layer_opacity(lid, v);
                    app.invalidate_all_canvases();
                }
            });
        });
        top_row.append(&op_sl);
        self.dock_body.append(&top_row);

        let scroller = ScrolledWindow::new();
        scroller.set_vexpand(true);
        let list_box = GtkBox::new(Orientation::Vertical, 3);
        list_box.set_margin_start(6);
        list_box.set_margin_end(6);
        list_box.set_margin_top(6);

        let visible_rows = self.session.visible_layer_rows();
        for meta in &visible_rows {
            let Some(layer) = tab.doc.layers.iter().find(|l| l.id == meta.id) else {
                continue;
            };
            let lid = layer.id;
            let row = GtkBox::new(Orientation::Horizontal, 4);
            let selected =
                tab.doc.active_layer_id == Some(lid) || tab.selected_layers.contains(&lid);
            if selected {
                row.add_css_class("russet-layer-selected");
            }
            let eye = Button::from_icon_name(if layer.visible {
                "view-reveal-symbolic"
            } else {
                "view-conceal-symbolic"
            });
            eye.add_css_class("flat");
            eye.set_tooltip_text(Some("Toggle Layer Visibility"));
            let cur_vis = layer.visible;
            eye.connect_clicked(move |_| {
                with_linux_app(|app| {
                    app.session.set_layer_visibility(lid, !cur_vis);
                    app.rebuild_dock_body();
                    app.invalidate_all_canvases();
                });
            });
            let indent = "  ".repeat(meta.depth as usize);
            let grp_mark = if meta.is_group {
                if meta.group_expanded {
                    "▾ "
                } else {
                    "▸ "
                }
            } else {
                ""
            };
            let clip_mark = if meta.clipped { "↳ " } else { "" };
            let tag = if meta.kind_tag.is_empty() {
                String::new()
            } else {
                format!("[{}] ", meta.kind_tag)
            };
            let mask_tag = if meta.has_mask {
                if meta.mask_enabled {
                    " [M]"
                } else {
                    " [M off]"
                }
            } else {
                ""
            };
            let lock_tag = if meta.is_locked { " [L]" } else { "" };
            let display_name = format!(
                "{indent}{grp_mark}{clip_mark}{tag}{}{mask_tag}{lock_tag}",
                layer.name
            );
            let name_btn = Button::with_label(&display_name);
            name_btn.add_css_class("flat");
            name_btn.set_hexpand(true);
            name_btn.set_tooltip_text(Some(
                "Click to select · Double-click to rename · Right-click for Layer Options",
            ));
            name_btn.connect_clicked(move |_| {
                with_linux_app(|app| {
                    app.session.select_layer(lid, false, false);
                    app.rebuild_dock_body();
                    app.invalidate_all_canvases();
                });
            });
            let dbl_click = GestureClick::new();
            dbl_click.set_button(1);
            dbl_click.connect_pressed(move |_, n_press, _, _| {
                if n_press >= 2 {
                    with_linux_app(|app| {
                        app.session.select_layer(lid, false, false);
                        let (outcome, hints) = app.session.execute_command("ps.layer.rename_layer");
                        app.handle_command_outcome(outcome, hints);
                    });
                }
            });
            name_btn.add_controller(dbl_click);

            let rclick = GestureClick::new();
            rclick.set_button(3);
            let nb_anchor = name_btn.clone();
            rclick.connect_pressed(move |_, _, _, _| {
                with_linux_app(|app| {
                    app.session.select_layer(lid, false, false);
                    app.rebuild_dock_body();
                });
                let menu = gio::Menu::new();
                let add = |sec: &gio::Menu, label: &str, cmd: &str| {
                    let item = gio::MenuItem::new(Some(label), None);
                    item.set_action_and_target_value(Some("app.cmd"), Some(&cmd.to_variant()));
                    sec.append_item(&item);
                };
                let s1 = gio::Menu::new();
                add(&s1, "Rename Layer...", "ps.layer.rename_layer");
                add(&s1, "Duplicate Layer (Ctrl+J)", "layer.duplicate");
                add(&s1, "Delete Layer", "layer.delete");
                menu.append_section(None, &s1);
                let s2 = gio::Menu::new();
                add(&s2, "New Layer", "ps.layer.new.layer");
                add(&s2, "Group Layers (Ctrl+G)", "ps.layer.group_layers");
                add(&s2, "Merge Down (Ctrl+E)", "ps.layer.merge_down");
                add(&s2, "Flatten Image", "ps.layer.flatten_image");
                menu.append_section(None, &s2);
                let s3 = gio::Menu::new();
                add(
                    &s3,
                    "Blending Options / Layer Style...",
                    "ps.layer.layer_style.blending_options",
                );
                menu.append_section(None, &s3);
                let pop = PopoverMenu::from_model(Some(&menu));
                pop.set_parent(&nb_anchor);
                pop.popup();
            });
            name_btn.add_controller(rclick);

            row.append(&eye);
            row.append(&name_btn);
            list_box.append(&row);
        }
        scroller.set_child(Some(&list_box));
        self.dock_body.append(&scroller);

        let actions_row1 = GtkBox::new(Orientation::Horizontal, 3);
        actions_row1.set_margin_start(6);
        actions_row1.set_margin_end(6);
        for (lbl, cmd) in [
            ("+", "ps.layer.new.layer"),
            ("Mask", "ps.layer.layer_mask.reveal_all"),
            ("Adj", "ps.layer.new_adjustment_layer.brightness_contrast"),
            ("Grp", "ps.layer.group_layers"),
        ] {
            let b = Button::with_label(lbl);
            b.set_hexpand(true);
            b.connect_clicked(move |_| {
                with_linux_app(|app| {
                    let (outcome, hints) = app.session.execute_command(cmd);
                    app.handle_command_outcome(outcome, hints);
                });
            });
            actions_row1.append(&b);
        }
        self.dock_body.append(&actions_row1);

        let actions_row2 = GtkBox::new(Orientation::Horizontal, 3);
        actions_row2.set_margin_start(6);
        actions_row2.set_margin_end(6);
        actions_row2.set_margin_bottom(6);
        for (lbl, cmd) in [
            ("Dup", "layer.duplicate"),
            ("↑", "ps.layer.arrange.bring_forward"),
            ("↓", "ps.layer.arrange.send_backward"),
            ("Del", "layer.delete"),
        ] {
            let b = Button::with_label(lbl);
            b.set_hexpand(true);
            b.connect_clicked(move |_| {
                with_linux_app(|app| {
                    let (outcome, hints) = app.session.execute_command(cmd);
                    app.handle_command_outcome(outcome, hints);
                });
            });
            actions_row2.append(&b);
        }
        self.dock_body.append(&actions_row2);
    }

    fn build_color_dock(&self, container: &GtkBox) {
        let fg = self.session.fg_color;
        let bg = self.session.bg_color;
        let (h0, s0, v0) = rgb_to_hsv(fg);

        // Interactive 2D HSB Color Square + Rainbow Hue Bar (matches macOS & Photato)
        let hsb_area = DrawingArea::new();
        hsb_area.set_size_request(246, 112);
        hsb_area.set_margin_start(8);
        hsb_area.set_margin_end(8);
        hsb_area.set_margin_top(4);
        hsb_area.set_draw_func(move |_, cr, w, h| {
            let wf = w.max(1) as f64;
            let hf = h.max(1) as f64;
            let sq_w = (wf - 22.0).max(40.0);
            let steps = 28;
            for gy in 0..steps {
                let val = 1.0 - (gy as f32 + 0.5) / steps as f32;
                let y0 = (gy as f64 / steps as f64) * hf;
                let rh = (hf / steps as f64) + 1.0;
                for gx in 0..steps {
                    let sat = (gx as f32 + 0.5) / steps as f32;
                    let x0 = (gx as f64 / steps as f64) * sq_w;
                    let rw = (sq_w / steps as f64) + 1.0;
                    let [r, g, b] = hsv_to_rgb(h0, sat, val);
                    cr.set_source_rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
                    cr.rectangle(x0, y0, rw, rh);
                    let _ = cr.fill();
                }
            }
            // Rainbow Hue strip on right
            let hx = sq_w + 6.0;
            let hw = (wf - hx).max(12.0);
            let hsteps = 36;
            for hy in 0..hsteps {
                let hue = hy as f32 / hsteps as f32;
                let [r, g, b] = hsv_to_rgb(hue, 1.0, 1.0);
                cr.set_source_rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
                cr.rectangle(
                    hx,
                    (hy as f64 / hsteps as f64) * hf,
                    hw,
                    (hf / hsteps as f64) + 1.0,
                );
                let _ = cr.fill();
            }
            // Active S/V crosshair ring
            let cx = (s0 as f64) * sq_w;
            let cy = (1.0 - v0 as f64) * hf;
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.6);
            cr.arc(cx, cy, 4.5, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            // Active Hue indicator line
            let hy_pos = (h0 as f64) * hf;
            cr.rectangle(hx - 1.0, hy_pos - 1.5, hw + 2.0, 3.0);
            let _ = cr.stroke();
        });
        let click = GestureClick::new();
        let hsb_ref = hsb_area.clone();
        click.connect_pressed(move |_, _, x, y| {
            let wf = hsb_ref.width().max(1) as f64;
            let hf = hsb_ref.height().max(1) as f64;
            let sq_w = (wf - 22.0).max(40.0);
            with_linux_app(|app| {
                let (mut ch, mut cs, mut cv) = rgb_to_hsv(app.session.fg_color);
                if x <= sq_w {
                    cs = (x / sq_w).clamp(0.0, 1.0) as f32;
                    cv = (1.0 - y / hf).clamp(0.0, 1.0) as f32;
                } else {
                    ch = (y / hf).clamp(0.0, 0.999) as f32;
                }
                app.session.fg_color = hsv_to_rgb(ch, cs, cv);
                app.refresh_chrome();
            });
        });
        hsb_area.add_controller(click);
        container.append(&hsb_area);

        let row = GtkBox::new(Orientation::Horizontal, 4);
        row.set_margin_start(8);
        row.set_margin_end(8);
        let lbl = Label::new(Some(&format!(
            "#{:02X}{:02X}{:02X} / #{:02X}{:02X}{:02X}",
            fg[0], fg[1], fg[2], bg[0], bg[1], bg[2]
        )));
        lbl.set_hexpand(true);
        let swap = Button::with_label("X");
        swap.set_tooltip_text(Some("Swap FG/BG (X)"));
        swap.connect_clicked(|_| {
            with_linux_app(|app| {
                std::mem::swap(&mut app.session.fg_color, &mut app.session.bg_color);
                app.refresh_chrome();
            });
        });
        let reset = Button::with_label("D");
        reset.set_tooltip_text(Some("Default FG/BG (D)"));
        reset.connect_clicked(|_| {
            with_linux_app(|app| {
                app.session.fg_color = [0, 0, 0];
                app.session.bg_color = [255, 255, 255];
                app.refresh_chrome();
            });
        });
        row.append(&lbl);
        row.append(&swap);
        row.append(&reset);
        container.append(&row);
    }

    fn build_adjust_dock_into(&self, container: &GtkBox) {
        let scroller = ScrolledWindow::new();
        scroller.set_vexpand(true);
        let grid = Grid::new();
        grid.set_row_spacing(3);
        grid.set_column_spacing(3);
        grid.set_margin_start(6);
        grid.set_margin_end(6);
        grid.set_margin_top(4);
        // Compact 4-column Photoshop Adjustments Grid (matches macOS & Photato)
        for (i, &(title, cmd)) in quick_adjust_commands().iter().enumerate() {
            let short = title.split_whitespace().next().unwrap_or(title);
            let b = Button::with_label(short);
            b.set_tooltip_text(Some(title));
            b.set_hexpand(true);
            b.connect_clicked(move |_| {
                with_linux_app(|app| {
                    let (outcome, hints) = app.session.execute_command(cmd);
                    app.handle_command_outcome(outcome, hints);
                });
            });
            grid.attach(&b, (i % 4) as i32, (i / 4) as i32, 1, 1);
        }
        scroller.set_child(Some(&grid));
        container.append(&scroller);
    }

    fn build_swatches_dock_into(&self, container: &GtkBox) {
        let scroller = ScrolledWindow::new();
        scroller.set_vexpand(true);
        let grid_box = GtkBox::new(Orientation::Vertical, 3);
        grid_box.set_margin_start(6);
        grid_box.set_margin_end(6);
        grid_box.set_margin_top(4);
        for chunk in spectrum_swatches().chunks(3) {
            let r = GtkBox::new(Orientation::Horizontal, 3);
            for &(name, rgb) in chunk {
                let b = Button::with_label(name);
                b.set_hexpand(true);
                b.connect_clicked(move |_| {
                    with_linux_app(|app| {
                        app.session.fg_color = rgb;
                        app.refresh_chrome();
                    });
                });
                r.append(&b);
            }
            grid_box.append(&r);
        }
        scroller.set_child(Some(&grid_box));
        container.append(&scroller);
    }

    fn build_history_dock_into(&self, container: &GtkBox) {
        let Some(tab) = self.session.active_tab_ref() else {
            return;
        };
        let scroller = ScrolledWindow::new();
        scroller.set_vexpand(true);
        let vbox = GtkBox::new(Orientation::Vertical, 3);
        vbox.set_margin_start(6);
        vbox.set_margin_end(6);
        vbox.set_margin_top(6);
        let cur = tab.history.cursor();
        for (i, entry) in tab.history.entries().iter().enumerate() {
            let prefix = if i == cur { "● " } else { "  " };
            let b = Button::with_label(&format!("{prefix}{}", entry.label));
            b.add_css_class("flat");
            b.set_halign(Align::Fill);
            b.connect_clicked(move |_| {
                with_linux_app(|app| {
                    if let Some(tab) = app.session.active_tab_mut() {
                        if let Some(doc) = tab.history.jump_to(i).cloned() {
                            tab.doc = doc;
                            tab.dirty = true;
                        }
                    }
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                });
            });
            vbox.append(&b);
        }
        scroller.set_child(Some(&vbox));
        container.append(&scroller);
    }

    fn build_properties_dock_into(&self, container: &GtkBox) {
        let snap = self.session.active_layer_properties();
        let scroller = ScrolledWindow::new();
        scroller.set_vexpand(true);
        let vbox = GtkBox::new(Orientation::Vertical, 6);
        vbox.set_margin_start(8);
        vbox.set_margin_end(8);
        vbox.set_margin_top(6);
        vbox.set_margin_bottom(8);

        let title = Label::new(Some(&snap.title));
        title.set_halign(Align::Start);
        vbox.append(&title);
        let sub = Label::new(Some(&snap.subtitle));
        sub.set_halign(Align::Start);
        sub.add_css_class("dim-label");
        vbox.append(&sub);

        for ctrl in snap.controls {
            match ctrl {
                PropertyControl::Slider {
                    key,
                    label,
                    min,
                    max,
                    value,
                    unit,
                } => {
                    let lbl = Label::new(Some(&format!("{label}: {value:.1}{unit}")));
                    lbl.set_halign(Align::Start);
                    let step = ((max - min) / 200.0).max(0.01);
                    let adj =
                        Adjustment::new(value.clamp(min, max), min, max, step, step * 10.0, 0.0);
                    let sl = Scale::new(Orientation::Horizontal, Some(&adj));
                    sl.set_hexpand(true);
                    sl.set_draw_value(false);
                    let lbl_c = lbl.clone();
                    let key_s = key.to_string();
                    let label_s = label.to_string();
                    let unit_s = unit.to_string();
                    sl.connect_value_changed(move |s| {
                        let v = s.value();
                        lbl_c.set_text(&format!("{label_s}: {v:.1}{unit_s}"));
                        with_linux_app(|app| {
                            if app
                                .session
                                .set_active_layer_property(&key_s, PropertyValue::Float(v))
                            {
                                app.invalidate_all_canvases();
                                app.refresh_status_bar();
                            }
                        });
                    });
                    vbox.append(&lbl);
                    vbox.append(&sl);
                }
                PropertyControl::Toggle { key, label, value } => {
                    let cb = CheckButton::with_label(label);
                    cb.set_active(value);
                    let key_s = key.to_string();
                    cb.connect_toggled(move |c| {
                        let v = c.is_active();
                        with_linux_app(|app| {
                            if app
                                .session
                                .set_active_layer_property(&key_s, PropertyValue::Bool(v))
                            {
                                app.rebuild_dock_body();
                                app.invalidate_all_canvases();
                            }
                        });
                    });
                    vbox.append(&cb);
                }
                PropertyControl::Choice {
                    key,
                    label,
                    options,
                    selected,
                } => {
                    let row = GtkBox::new(Orientation::Horizontal, 6);
                    let lbl = Label::new(Some(label));
                    lbl.set_halign(Align::Start);
                    let dd = DropDown::new(Some(StringList::new(options)), gtk4::Expression::NONE);
                    dd.set_hexpand(true);
                    dd.set_selected(selected.min(options.len().saturating_sub(1)) as u32);
                    let key_s = key.to_string();
                    dd.connect_selected_notify(move |d| {
                        let idx = d.selected() as usize;
                        with_linux_app(|app| {
                            if app
                                .session
                                .set_active_layer_property(&key_s, PropertyValue::Choice(idx))
                            {
                                app.rebuild_dock_body();
                                app.invalidate_all_canvases();
                            }
                        });
                    });
                    row.append(&lbl);
                    row.append(&dd);
                    vbox.append(&row);
                }
                PropertyControl::Action { key, label } => {
                    let b = Button::with_label(label);
                    let key_s = key.to_string();
                    b.connect_clicked(move |_| {
                        with_linux_app(|app| {
                            if app
                                .session
                                .set_active_layer_property(&key_s, PropertyValue::Trigger)
                            {
                                app.refresh_chrome();
                                app.invalidate_all_canvases();
                            }
                        });
                    });
                    vbox.append(&b);
                }
            }
        }
        scroller.set_child(Some(&vbox));
        container.append(&scroller);
    }

    fn build_info_dock_into(&self, container: &GtkBox) {
        let info = self.session.info_readout();
        let vbox = GtkBox::new(Orientation::Vertical, 5);
        vbox.set_margin_start(8);
        vbox.set_margin_end(8);
        vbox.set_margin_top(8);

        let mut lines = vec![format!("Document: {}", info.doc_name)];
        if info.has_doc {
            lines.push(format!(
                "Size: {} x {} px  @ {:.0} ppi",
                info.width, info.height, info.dpi
            ));
            lines.push(format!("Mode: {} / {}", info.color_mode, info.bit_depth));
            lines.push(format!("Engine: {}", info.engine_mode));
            lines.push(format!(
                "Layers: {} ({} paged)   Mem: {:.2} MB",
                info.layer_count, info.paged_layers, info.memory_mb
            ));
        }
        if let Some((cx, cy)) = info.cursor_doc {
            lines.push(format!("Cursor: X: {cx} px   Y: {cy} px"));
        } else {
            lines.push("Cursor: X: --   Y: --".to_string());
        }
        if let Some([r, g, b, a]) = info.rgba {
            lines.push(format!(
                "RGB: R:{r}  G:{g}  B:{b}  A:{a}  ({})",
                info.hex.as_deref().unwrap_or("")
            ));
        } else {
            lines.push("RGB: R:--  G:--  B:--".to_string());
        }
        if let Some([c, m, yk, k]) = info.cmyk {
            lines.push(format!("CMYK: C:{c}%  M:{m}%  Y:{yk}%  K:{k}%"));
        }
        if let Some([hh, ss, bb]) = info.hsb {
            lines.push(format!("HSB: H:{hh} deg  S:{ss}%  B:{bb}%"));
        }
        if let Some((sw, sh)) = info.selection_bounds {
            lines.push(format!("Selection: W: {sw} px   H: {sh} px"));
        }
        lines.push(format!("Active Tool: {}", info.active_tool));

        for line in &lines {
            let lbl = Label::new(Some(line));
            lbl.set_halign(Align::Start);
            vbox.append(&lbl);
        }
        let scroller = ScrolledWindow::new();
        scroller.set_vexpand(true);
        scroller.set_child(Some(&vbox));
        container.append(&scroller);
    }

    fn refresh_status_bar(&self) {
        let doc_info = if let Some(tab) = self.session.active_tab_ref() {
            format!(
                "{:.0}%  |  Doc: {} x {} px ({:?})  |  Layers: {}  |  Tool: {}",
                tab.zoom * 100.0,
                tab.doc.width,
                tab.doc.height,
                tab.doc.depth,
                tab.doc.layers.len(),
                self.session.tool.title(),
            )
        } else {
            format!("No Document  |  Tool: {}", self.session.tool.title())
        };
        let gpu = format!(
            "{} ({})",
            self.session.engine.kind().label(),
            self.session.engine.device_name()
        );
        let text = if self.session.status_message.is_empty() {
            format!("{doc_info}  |  {gpu}")
        } else {
            format!("{doc_info}  |  {}  |  {gpu}", self.session.status_message)
        };
        self.status_label.set_text(&text);
    }
}

/// Entry point: launches the native Linux GTK4 + libadwaita desktop shell.
pub fn run_native_linux(engine: ComputeEngine, cfg: LaunchConfig) -> Result<(), String> {
    if let Some(port) = cfg.api_port {
        let token = cfg
            .api_token
            .clone()
            .unwrap_or_else(|| format!("russet_{}", std::process::id()));
        let api_engine =
            ComputeEngine::with_preference(russet_gpu::BackendPreference::AutoHardware);
        std::thread::spawn(move || {
            if let Ok(rt) = tokio::runtime::Runtime::new() {
                rt.block_on(async move {
                    let st = russet_api::ApiState::with_token_and_engine(token, api_engine);
                    if let Ok((_bound, handle)) = russet_api::bind_loopback(port, st).await {
                        let _ = handle.await;
                    }
                });
            }
        });
    }

    let app = adw::Application::builder()
        .application_id("ca.forensicintelligence.russet")
        .build();

    let engine_cell = RefCell::new(Some(engine));
    let cfg_cell = RefCell::new(Some(cfg));

    app.connect_activate(move |app| {
        let Some(engine) = engine_cell.borrow_mut().take() else {
            return;
        };
        let cfg = cfg_cell.borrow_mut().take().unwrap_or_default();

        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        if let Some(display) = gdk::Display::default() {
            let provider = CssProvider::new();
            provider.load_from_string(SPECTRUM_CSS);
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let show_splash = !cfg.no_splash && cfg.open_paths.is_empty();
        let startup_splash = if show_splash {
            let gpu = format!("{} ({})", engine.kind().label(), engine.device_name());
            Some(build_gtk_splash_window(&gpu))
        } else {
            None
        };

        let mut session = RussetSession::new(Arc::new(engine));
        let mut prefs = MenuBarPrefs::load();
        if let Some(g) = cfg.global_menu {
            prefs.show_global_menu = g;
        }
        if let Some(i) = cfg.in_app_menu {
            prefs.show_in_app_menu = i;
        }
        prefs.enforce_invariant();
        session.menu_prefs = prefs;
        for p in &cfg.open_paths {
            let _ = session.open_file(p);
        }

        // Build complete 718-command Gio::Menu + app-level SimpleAction dispatcher
        let cmd_action = gio::SimpleAction::new("cmd", Some(glib::VariantTy::STRING));
        cmd_action.connect_activate(|_, param| {
            if let Some(id) = param.and_then(|v| v.str()) {
                with_linux_app(|st| match id {
                    "__toggle_global_menu__" => {
                        let cur = st.session.menu_prefs.show_global_menu;
                        if st.session.menu_prefs.set_global(!cur) {
                            st.session.menu_prefs.save();
                            st.apply_menu_bar_prefs();
                        } else {
                            st.session.status_message =
                                "At least one menu bar (Global or In-App) must stay enabled."
                                    .to_string();
                            st.refresh_status_bar();
                        }
                    }
                    "__toggle_in_app_menu__" => {
                        let cur = st.session.menu_prefs.show_in_app_menu;
                        if st.session.menu_prefs.set_in_app(!cur) {
                            st.session.menu_prefs.save();
                            st.apply_menu_bar_prefs();
                        } else {
                            st.session.status_message =
                                "At least one menu bar (Global or In-App) must stay enabled."
                                    .to_string();
                            st.refresh_status_bar();
                        }
                    }
                    other if other.starts_with("__brush_size__") => {
                        if let Ok(sz) = other["__brush_size__".len()..].parse::<f32>() {
                            st.session.brush.size = sz.clamp(1.0, 500.0);
                            st.refresh_options_labels();
                            st.invalidate_all_canvases();
                        }
                    }
                    other if other.starts_with("__brush_hard__") => {
                        if let Ok(pct) = other["__brush_hard__".len()..].parse::<f32>() {
                            st.session.brush.hardness = (pct / 100.0).clamp(0.0, 1.0);
                            st.refresh_options_labels();
                        }
                    }
                    "__quick_compare__" => {
                        st.session.quick_compare = !st.session.quick_compare;
                        st.refresh_chrome();
                        st.invalidate_all_canvases();
                    }
                    other if other.starts_with("__tab_close__") => {
                        if let Ok(uid) = other["__tab_close__".len()..].parse::<u64>() {
                            if let Some(pos) = st.session.tabs.iter().position(|t| t.uid == uid) {
                                st.request_close_tab(pos);
                            }
                        }
                    }
                    other if other.starts_with("__tab_close_others__") => {
                        if let Ok(uid) = other["__tab_close_others__".len()..].parse::<u64>() {
                            let others: Vec<u64> = st
                                .session
                                .tabs
                                .iter()
                                .filter(|t| t.uid != uid)
                                .map(|t| t.uid)
                                .collect();
                            for ouid in others {
                                if let Some(pos) =
                                    st.session.tabs.iter().position(|t| t.uid == ouid)
                                {
                                    st.request_close_tab(pos);
                                }
                            }
                        }
                    }
                    "__tab_close_all__" => {
                        let uids: Vec<u64> = st.session.tabs.iter().map(|t| t.uid).collect();
                        for uid in uids {
                            if let Some(pos) = st.session.tabs.iter().position(|t| t.uid == uid) {
                                st.request_close_tab(pos);
                            }
                        }
                    }
                    other if other.starts_with("__tab_float__") => {
                        if let Ok(uid) = other["__tab_float__".len()..].parse::<u64>() {
                            if let Some(pos) = st.session.tabs.iter().position(|t| t.uid == uid) {
                                st.session.tabs[pos].floating = !st.session.tabs[pos].floating;
                                st.sync_floating_windows();
                                st.refresh_chrome();
                                st.invalidate_all_canvases();
                            }
                        }
                    }
                    "__tab_consolidate__" => {
                        for t in &mut st.session.tabs {
                            t.floating = false;
                        }
                        st.sync_floating_windows();
                        st.refresh_chrome();
                        st.invalidate_all_canvases();
                    }
                    other if other.starts_with("__tool_select__") => {
                        let name = &other["__tool_select__".len()..];
                        for group in ActiveTool::GROUPS {
                            for &t in *group {
                                if format!("{t:?}") == name {
                                    st.session.select_tool(t);
                                    st.refresh_chrome();
                                    st.invalidate_all_canvases();
                                    return;
                                }
                            }
                        }
                    }
                    other => {
                        let (outcome, hints) = st.session.execute_command(other);
                        st.handle_command_outcome(outcome, hints);
                    }
                });
            }
        });
        app.add_action(&cmd_action);

        let menubar_model = build_gio_menubar();
        let in_app_menubar = PopoverMenuBar::from_model(Some(&menubar_model));

        let ww = cfg.window_size.map(|s| s[0] as i32).unwrap_or(1440);
        let wh = cfg.window_size.map(|s| s[1] as i32).unwrap_or(900);
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Russet - Photato on Rust")
            .default_width(ww)
            .default_height(wh)
            .build();

        let root = GtkBox::new(Orientation::Vertical, 0);
        root.add_css_class("russet-root");

        // Header bar
        let header = adw::HeaderBar::new();
        root.append(&header);
        root.append(&in_app_menubar);

        // Options bar
        let options_bar = GtkBox::new(Orientation::Horizontal, 10);
        options_bar.add_css_class("russet-chrome");
        options_bar.set_margin_start(8);
        options_bar.set_margin_end(8);
        options_bar.set_size_request(-1, 36);

        let opt_tool_label = Label::new(Some("Move Tool (V)"));
        opt_tool_label.set_width_chars(18);
        opt_tool_label.set_halign(Align::Start);
        options_bar.append(&opt_tool_label);

        let opt_size_label = Label::new(Some("Size: 28 px"));
        let opt_size_scale = Scale::new(
            Orientation::Horizontal,
            Some(&Adjustment::new(28.0, 1.0, 300.0, 1.0, 10.0, 0.0)),
        );
        opt_size_scale.set_size_request(110, -1);
        opt_size_scale.set_draw_value(false);
        opt_size_scale.connect_value_changed(|s| {
            let v = s.value() as f32;
            with_linux_app(|st| {
                st.session.brush.size = v.clamp(1.0, 500.0);
                st.refresh_options_labels();
                st.invalidate_all_canvases();
            });
        });
        options_bar.append(&opt_size_label);
        options_bar.append(&opt_size_scale);

        let opt_hard_label = Label::new(Some("Hardness: 80%"));
        let opt_hard_scale = Scale::new(
            Orientation::Horizontal,
            Some(&Adjustment::new(80.0, 0.0, 100.0, 1.0, 10.0, 0.0)),
        );
        opt_hard_scale.set_size_request(96, -1);
        opt_hard_scale.set_draw_value(false);
        opt_hard_scale.connect_value_changed(|s| {
            let v = s.value() as f32;
            with_linux_app(|st| {
                st.session.brush.hardness = (v / 100.0).clamp(0.0, 1.0);
                st.refresh_options_labels();
            });
        });
        options_bar.append(&opt_hard_label);
        options_bar.append(&opt_hard_scale);

        let opt_op_label = Label::new(Some("Opacity: 100%"));
        let opt_op_scale = Scale::new(
            Orientation::Horizontal,
            Some(&Adjustment::new(100.0, 1.0, 100.0, 1.0, 10.0, 0.0)),
        );
        opt_op_scale.set_size_request(96, -1);
        opt_op_scale.set_draw_value(false);
        opt_op_scale.connect_value_changed(|s| {
            let v = s.value() as f32;
            with_linux_app(|st| {
                st.session.brush.opacity = (v / 100.0).clamp(0.01, 1.0);
                st.refresh_options_labels();
            });
        });
        options_bar.append(&opt_op_label);
        options_bar.append(&opt_op_scale);

        // Context-sensitive Selection options
        let opt_sel_box = GtkBox::new(Orientation::Horizontal, 4);
        for (lbl, mode) in [
            ("New", SelectionCombineMode::New),
            ("Add", SelectionCombineMode::Add),
            ("Sub", SelectionCombineMode::Subtract),
            ("Int", SelectionCombineMode::Intersect),
        ] {
            let b = Button::with_label(lbl);
            b.connect_clicked(move |_| {
                with_linux_app(|st| {
                    st.session.sel_opts.combine = mode;
                    st.refresh_options_labels();
                });
            });
            opt_sel_box.append(&b);
        }
        let opt_feather_label = Label::new(Some("Feather: 0 px"));
        let opt_feather_scale = Scale::new(
            Orientation::Horizontal,
            Some(&Adjustment::new(0.0, 0.0, 100.0, 1.0, 5.0, 0.0)),
        );
        opt_feather_scale.set_size_request(90, -1);
        opt_feather_scale.set_draw_value(false);
        opt_feather_scale.connect_value_changed(|s| {
            let v = s.value() as f32;
            with_linux_app(|st| {
                st.session.sel_opts.feather_px = v.clamp(0.0, 200.0);
                st.refresh_options_labels();
            });
        });
        opt_sel_box.append(&opt_feather_label);
        opt_sel_box.append(&opt_feather_scale);
        opt_sel_box.set_visible(false);
        options_bar.append(&opt_sel_box);

        // Context-sensitive Gradient options
        let opt_grad_box = GtkBox::new(Orientation::Horizontal, 4);
        for (lbl, style) in [
            ("Linear", GradientStyleUi::Linear),
            ("Radial", GradientStyleUi::Radial),
            ("Angle", GradientStyleUi::Angle),
            ("Reflected", GradientStyleUi::Reflected),
            ("Diamond", GradientStyleUi::Diamond),
        ] {
            let b = Button::with_label(lbl);
            b.connect_clicked(move |_| {
                with_linux_app(|st| {
                    st.session.grad_opts.style = style;
                    st.refresh_options_labels();
                });
            });
            opt_grad_box.append(&b);
        }
        opt_grad_box.set_visible(false);
        options_bar.append(&opt_grad_box);

        // Context-sensitive Crop Apply / Cancel
        let opt_crop_box = GtkBox::new(Orientation::Horizontal, 6);
        let crop_ok = Button::with_label("✓ Apply Crop");
        crop_ok.connect_clicked(|_| {
            with_linux_app(|st| {
                let (o, h) = st.session.execute_command("ps.image.crop");
                st.handle_command_outcome(o, h);
            });
        });
        let crop_cancel = Button::with_label("✕ Cancel");
        crop_cancel.connect_clicked(|_| {
            with_linux_app(|st| {
                if let Some(tab) = st.session.active_tab_mut() {
                    tab.crop_rect = None;
                }
                st.refresh_chrome();
                st.invalidate_all_canvases();
            });
        });
        opt_crop_box.append(&crop_ok);
        opt_crop_box.append(&crop_cancel);
        opt_crop_box.set_visible(false);
        options_bar.append(&opt_crop_box);

        // Context-sensitive Navigation / General quick commands
        let opt_nav_box = GtkBox::new(Orientation::Horizontal, 6);
        for (lbl, cmd) in [
            ("Fit Screen (Ctrl+0)", "view.fit"),
            ("100% (Ctrl+1)", "view.actual"),
            ("Rulers (Ctrl+R)", "view.rulers"),
        ] {
            let b = Button::with_label(lbl);
            b.connect_clicked(move |_| {
                with_linux_app(|st| {
                    let (o, h) = st.session.execute_command(cmd);
                    st.handle_command_outcome(o, h);
                });
            });
            opt_nav_box.append(&b);
        }
        opt_nav_box.set_visible(false);
        options_bar.append(&opt_nav_box);
        let opt_extra_box = GtkBox::new(Orientation::Horizontal, 6);
        options_bar.append(&opt_extra_box);
        root.append(&options_bar);

        // Main horizontal body: Left Tool Rail | Center (TabBar + Canvas) | Right Dock
        let body = GtkBox::new(Orientation::Horizontal, 0);
        body.set_vexpand(true);

        let tool_rail = GtkBox::new(Orientation::Vertical, 2);
        tool_rail.add_css_class("russet-rail");
        tool_rail.set_size_request(46, -1);
        tool_rail.set_margin_top(2);

        let rail_col_toggle = Button::with_label("»");
        rail_col_toggle.add_css_class("flat");
        rail_col_toggle.set_tooltip_text(Some("Toggle Single / Double Column Toolbar"));
        rail_col_toggle.connect_clicked(|_| {
            with_linux_app(|st| {
                st.session.double_column_rail = !st.session.double_column_rail;
                st.refresh_chrome();
                st.invalidate_all_canvases();
            });
        });
        tool_rail.append(&rail_col_toggle);

        let tool_grid = Grid::new();
        tool_grid.set_row_spacing(2);
        tool_grid.set_column_spacing(2);
        tool_grid.set_margin_start(3);
        tool_grid.set_margin_end(3);

        let mut tool_buttons = Vec::new();
        for (gidx, group) in ActiveTool::GROUPS.iter().enumerate() {
            let sc = group[0].shortcut();
            let base = if !sc.is_empty() {
                sc
            } else {
                &group[0].title()[..1]
            };
            let lbl = if group.len() > 1 {
                format!("{base}◢")
            } else {
                base.to_string()
            };
            let btn = Button::with_label(&lbl);
            btn.add_css_class("russet-tool-btn");
            let lclick = GestureClick::new();
            lclick.set_button(1);
            lclick.connect_pressed(move |g, n_press, _, _| {
                let alt = g
                    .current_event_state()
                    .contains(gdk::ModifierType::ALT_MASK);
                let clicks = n_press.clamp(1, 255) as u8;
                with_linux_app(|st| {
                    let vp = russet_ui_core::Vec2::new(
                        st.main_canvas.width().max(1) as f32,
                        st.main_canvas.height().max(1) as f32,
                    );
                    let hints = st.session.on_toolbar_tool_click(gidx, alt, clicks, vp);
                    st.apply_hints(hints);
                });
            });
            btn.add_controller(lclick);

            // Right-click sub-tool flyout popover
            let rclick = GestureClick::new();
            rclick.set_button(3);
            let btn_anchor = btn.clone();
            rclick.connect_pressed(move |_, _, _, _| {
                let menu = gio::Menu::new();
                for &tool in ActiveTool::GROUPS[gidx] {
                    let title = if tool.shortcut().is_empty() {
                        tool.title().to_string()
                    } else {
                        format!("{} ({})", tool.title(), tool.shortcut())
                    };
                    let item = gio::MenuItem::new(Some(&title), None);
                    item.set_action_and_target_value(
                        Some("app.cmd"),
                        Some(&format!("__tool_select__{:?}", tool).to_variant()),
                    );
                    menu.append_item(&item);
                }
                let pop = PopoverMenu::from_model(Some(&menu));
                pop.set_parent(&btn_anchor);
                pop.popup();
            });
            btn.add_controller(rclick);

            tool_grid.attach(&btn, 0, gidx as i32, 1, 1);
            tool_buttons.push((gidx, btn));
        }
        tool_rail.append(&tool_grid);

        tool_rail.append(&Separator::new(Orientation::Horizontal));

        let fg_btn = ColorDialogButton::new(Some(ColorDialog::new()));
        fg_btn.connect_rgba_notify(|b| {
            let c = b.rgba();
            let rgb = [
                (c.red().clamp(0.0, 1.0) * 255.0).round() as u8,
                (c.green().clamp(0.0, 1.0) * 255.0).round() as u8,
                (c.blue().clamp(0.0, 1.0) * 255.0).round() as u8,
            ];
            with_linux_app(|st| {
                st.session.fg_color = rgb;
            });
        });
        let bg_btn = ColorDialogButton::new(Some(ColorDialog::new()));
        bg_btn.connect_rgba_notify(|b| {
            let c = b.rgba();
            let rgb = [
                (c.red().clamp(0.0, 1.0) * 255.0).round() as u8,
                (c.green().clamp(0.0, 1.0) * 255.0).round() as u8,
                (c.blue().clamp(0.0, 1.0) * 255.0).round() as u8,
            ];
            with_linux_app(|st| {
                st.session.bg_color = rgb;
            });
        });
        tool_rail.append(&fg_btn);
        tool_rail.append(&bg_btn);

        let quick_mask_btn = Button::with_label("Q");
        quick_mask_btn.add_css_class("russet-tool-btn");
        quick_mask_btn.set_tooltip_text(Some("Edit in Quick Mask Mode (Q)"));
        quick_mask_btn.connect_clicked(|_| {
            with_linux_app(|st| {
                st.session.quick_mask_mode = !st.session.quick_mask_mode;
                st.refresh_chrome();
                st.invalidate_all_canvases();
            });
        });
        let screen_mode_btn = Button::with_label("F");
        screen_mode_btn.add_css_class("russet-tool-btn");
        screen_mode_btn.set_tooltip_text(Some("Change Screen Mode (F)"));
        screen_mode_btn.connect_clicked(|_| {
            with_linux_app(|st| {
                st.session.screen_mode = st.session.screen_mode.next();
                st.refresh_chrome();
                st.invalidate_all_canvases();
            });
        });
        tool_rail.append(&quick_mask_btn);
        tool_rail.append(&screen_mode_btn);
        body.append(&tool_rail);

        // Center column (Flush Adobe Tab bar + Main canvas)
        let center_col = GtkBox::new(Orientation::Vertical, 0);
        center_col.set_hexpand(true);
        center_col.set_vexpand(true);

        let tab_bar = GtkBox::new(Orientation::Horizontal, 0);
        tab_bar.add_css_class("russet-tabbar");
        tab_bar.set_size_request(-1, 28);
        center_col.append(&tab_bar);

        let main_canvas = build_canvas_widget(0);
        center_col.append(&main_canvas);

        // Floating Contextual Task Bar (Photoshop 27.2.0 / Photato)
        let ctx_task_bar = GtkBox::new(Orientation::Horizontal, 6);
        ctx_task_bar.add_css_class("russet-ctx-bar");
        ctx_task_bar.set_halign(Align::Center);
        center_col.append(&ctx_task_bar);

        // Collapsible Bottom Timeline Dock (Window > Timeline)
        let timeline_box = GtkBox::new(Orientation::Horizontal, 6);
        timeline_box.add_css_class("russet-timeline");
        timeline_box.set_visible(false);
        center_col.append(&timeline_box);

        body.append(&center_col);

        // Right 3-Pane Stacked Dock Inspector (Color/Info | Props/Adjust/Actions/History | Layers/Channels)
        let dock_panel = GtkBox::new(Orientation::Vertical, 2);
        dock_panel.add_css_class("russet-panel");
        dock_panel.set_size_request(276, -1);

        // Pane 1: Color (2D HSB) / Swatch / Info
        let top_tabs = GtkBox::new(Orientation::Horizontal, 3);
        top_tabs.set_margin_top(4);
        top_tabs.set_margin_start(6);
        top_tabs.set_margin_end(6);
        for (idx, title) in ["Color", "Swatch", "Info"].iter().enumerate() {
            let b = Button::with_label(title);
            b.set_hexpand(true);
            b.connect_clicked(move |_| {
                with_linux_app(|st| {
                    st.active_dock_top = idx;
                    st.rebuild_dock_body();
                });
            });
            top_tabs.append(&b);
        }
        dock_panel.append(&top_tabs);
        let dock_top_body = GtkBox::new(Orientation::Vertical, 2);
        dock_top_body.set_size_request(-1, 152);
        dock_panel.append(&dock_top_body);
        dock_panel.append(&Separator::new(Orientation::Horizontal));

        // Pane 2: Props / Adjust / Actions / History
        let mid_tabs = GtkBox::new(Orientation::Horizontal, 3);
        mid_tabs.set_margin_start(6);
        mid_tabs.set_margin_end(6);
        for (idx, title) in ["Props", "Adjust", "Actions", "History"].iter().enumerate() {
            let b = Button::with_label(title);
            b.set_hexpand(true);
            b.connect_clicked(move |_| {
                with_linux_app(|st| {
                    st.active_dock_mid = idx;
                    st.rebuild_dock_body();
                });
            });
            mid_tabs.append(&b);
        }
        dock_panel.append(&mid_tabs);
        let dock_mid_body = GtkBox::new(Orientation::Vertical, 2);
        dock_mid_body.set_size_request(-1, 185);
        dock_panel.append(&dock_mid_body);
        dock_panel.append(&Separator::new(Orientation::Horizontal));

        // Pane 3: Layers / Channels
        let bot_tabs = GtkBox::new(Orientation::Horizontal, 3);
        bot_tabs.set_margin_start(6);
        bot_tabs.set_margin_end(6);
        for (idx, title) in ["Layers", "Channels"].iter().enumerate() {
            let b = Button::with_label(title);
            b.set_hexpand(true);
            b.connect_clicked(move |_| {
                with_linux_app(|st| {
                    st.active_dock_tab = idx;
                    st.rebuild_dock_body();
                });
            });
            bot_tabs.append(&b);
        }
        dock_panel.append(&bot_tabs);

        let dock_body = GtkBox::new(Orientation::Vertical, 4);
        dock_body.set_vexpand(true);
        dock_panel.append(&dock_body);
        body.append(&dock_panel);

        root.append(&body);

        // Status bar
        let status_bar = GtkBox::new(Orientation::Horizontal, 8);
        status_bar.add_css_class("russet-statusbar");
        status_bar.set_size_request(-1, 24);
        let status_label = Label::new(Some("Russet Ready"));
        status_label.set_halign(Align::Start);
        status_label.set_margin_start(8);
        status_bar.append(&status_label);
        root.append(&status_bar);

        let home_screen = build_gtk_home_screen();
        root.append(&home_screen);

        window.set_content(Some(&root));

        LINUX_APP.with(|cell| {
            *cell.borrow_mut() = Some(LinuxAppState {
                app: app.clone(),
                window: window.clone(),
                session,
                menubar_model,
                in_app_menubar,
                options_bar,
                tool_rail,
                rail_col_toggle,
                tool_grid,
                tab_bar,
                main_canvas,
                ctx_task_bar,
                timeline_box,
                dock_panel,
                dock_top_body,
                dock_mid_body,
                dock_body,
                active_dock_top: 0,
                active_dock_mid: 0,
                status_label,
                opt_tool_label,
                opt_size_scale,
                opt_size_label,
                opt_hard_scale,
                opt_hard_label,
                opt_op_scale,
                opt_op_label,
                opt_sel_box,
                opt_feather_label,
                opt_feather_scale,
                opt_grad_box,
                opt_nav_box,
                opt_crop_box,
                opt_extra_box,
                tool_buttons,
                fg_btn,
                bg_btn,
                quick_mask_btn,
                screen_mode_btn,
                floating_windows: HashMap::new(),
                home_screen,
                workspace_body: body,
                status_bar_box: status_bar,
                new_doc_window: None,
                about_window: None,
                active_dialog: None,
                active_dock_tab: 0,
                space_held: false,
                start_time: Instant::now(),
            });
        });

        with_linux_app(|st| {
            st.apply_menu_bar_prefs();
            st.refresh_chrome();
        });

        // 30Hz marching ants animation timer
        glib::timeout_add_local(Duration::from_millis(33), || {
            with_linux_app(|st| {
                if st.session.has_live_ants() {
                    st.invalidate_all_canvases();
                }
            });
            glib::ControlFlow::Continue
        });

        window.connect_close_request(|_| {
            let dirty = with_linux_app(|st| {
                if st.session.has_dirty_tabs() {
                    st.request_quit_app();
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if dirty {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });

        window.present();
        if let Some((splash_win, dismiss_now)) = startup_splash {
            splash_win.set_transient_for(Some(&window));
            let dn_main_key = dismiss_now.clone();
            let main_key_dismiss = EventControllerKey::new();
            main_key_dismiss.connect_key_pressed(move |_, _, _, _| {
                dn_main_key.set(true);
                glib::Propagation::Proceed
            });
            window.add_controller(main_key_dismiss);
            let dn_main_click = dismiss_now.clone();
            let main_click_dismiss = GestureClick::new();
            main_click_dismiss.set_button(0);
            main_click_dismiss.connect_pressed(move |_, _, _, _| {
                dn_main_click.set(true);
            });
            window.add_controller(main_click_dismiss);

            let ready_at = Instant::now();
            glib::timeout_add_local(Duration::from_millis(16), move || {
                if !splash_win.is_visible() {
                    return glib::ControlFlow::Break;
                }
                if dismiss_now.get() {
                    splash_win.close();
                    return glib::ControlFlow::Break;
                }
                if ready_at.elapsed().as_secs_f64() >= 3.0 {
                    splash_win.close();
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }
    });

    app.run_with_args::<&str>(&[]);
    Ok(())
}

fn build_gio_menubar() -> gio::Menu {
    let root = gio::Menu::new();
    let tree = build_full_menu_tree();
    for node in &tree {
        if let MenuNode::Submenu { label, children } = node {
            let sub = gio::Menu::new();
            populate_gio_menu(&sub, children);
            root.append_submenu(Some(label), &sub);
        }
    }
    root
}

fn populate_gio_menu(menu: &gio::Menu, nodes: &[MenuNode]) {
    let mut section = gio::Menu::new();
    for node in nodes {
        match node {
            MenuNode::Separator => {
                if section.n_items() > 0 {
                    menu.append_section(None, &section);
                    section = gio::Menu::new();
                }
            }
            MenuNode::Item {
                id,
                label,
                shortcut,
            } => {
                let text = if shortcut.is_empty() {
                    (*label).to_string()
                } else {
                    format!("{label}   ({shortcut})")
                };
                let item = gio::MenuItem::new(Some(&text), None);
                item.set_action_and_target_value(Some("app.cmd"), Some(&id.to_variant()));
                section.append_item(&item);
            }
            MenuNode::MenuBarToggle { is_global } => {
                let (lbl, id) = if *is_global {
                    ("Global OS Menu Bar", "__toggle_global_menu__")
                } else {
                    ("In-App Menu Bar", "__toggle_in_app_menu__")
                };
                let item = gio::MenuItem::new(Some(lbl), None);
                item.set_action_and_target_value(Some("app.cmd"), Some(&id.to_variant()));
                section.append_item(&item);
            }
            MenuNode::Submenu { label, children } => {
                let sub = gio::Menu::new();
                populate_gio_menu(&sub, children);
                section.append_submenu(Some(label), &sub);
            }
        }
    }
    if section.n_items() > 0 {
        menu.append_section(None, &section);
    }
}

fn clear_gtk_box(b: &GtkBox) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}

fn blend_modes_list() -> Vec<BlendMode> {
    vec![
        BlendMode::Normal,
        BlendMode::Dissolve,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::LinearBurn,
        BlendMode::DarkerColor,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::LinearDodge,
        BlendMode::LighterColor,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::VividLight,
        BlendMode::LinearLight,
        BlendMode::PinLight,
        BlendMode::HardMix,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Subtract,
        BlendMode::Divide,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ]
}

fn quick_adjust_commands() -> &'static [(&'static str, &'static str)] {
    &[
        ("Levels...", "adj.levels"),
        ("Curves...", "adj.curves"),
        ("Brightness / Contrast...", "adj.bc"),
        ("Hue / Saturation...", "adj.hue_sat"),
        ("Exposure...", "adj.exposure"),
        ("Vibrance...", "adj.vibrance"),
        ("Color Balance...", "adj.color_bal"),
        ("Black & White...", "adj.bw"),
        ("Photo Filter...", "adj.photo_filter"),
        ("Posterize...", "adj.posterize"),
        ("Threshold...", "adj.threshold"),
        ("Invert", "adj.invert"),
        ("Gaussian Blur...", "filter.gaussian_blur"),
        ("Unsharp Mask...", "filter.usm"),
        ("Reduce Noise...", "filter.reduce_noise"),
        ("Camera Raw Filter...", "filter.camera_raw"),
    ]
}

fn spectrum_swatches() -> &'static [(&'static str, [u8; 3])] {
    &[
        ("Black", [0, 0, 0]),
        ("Gray", [128, 128, 128]),
        ("White", [255, 255, 255]),
        ("Blue", [38, 128, 235]),
        ("Red", [235, 64, 52]),
        ("Orange", [245, 146, 39]),
        ("Yellow", [247, 211, 49]),
        ("Green", [72, 196, 110]),
        ("Purple", [152, 84, 235]),
    ]
}
