//! Native Linux GTK4 + libadwaita shell for Russet (Wave N4).
//!
//! Zero Electron, zero WebView, zero egui. Pure Rust driving native Wayland/X11 GTK4 +
//! libadwaita (`adw::Application`, `adw::ApplicationWindow`, Adwaita Dark + Spectrum CSS,
//! exported `gio::Menu` + optional `PopoverMenuBar`, transient-for floating document windows,
//! native Cairo canvas with 60fps ants, and modeless GTK4 dialogs) backed by `russet-ui-core`.

mod canvas;
mod dialogs;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, Box as GtkBox, Button, CheckButton, ColorDialog, ColorDialogButton,
    CssProvider, DrawingArea, DropDown, GestureClick, Label, Orientation, PopoverMenu,
    PopoverMenuBar, Scale, ScrolledWindow, Separator, StringList, Window,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use russet_core::BlendMode;
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_ui_core::{
    build_full_menu_tree, ActiveTool, CommandOutcome, MenuBarPrefs, MenuNode, RussetSession,
    UpdateHints,
};

use crate::launch::LaunchConfig;

use self::canvas::build_canvas_widget;
use self::dialogs::{build_gtk_about_window, build_gtk_dialog_window, GtkDialogHandle};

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
    background-color: #2B2B2B;
    border-bottom: 1px solid #1E1E1E;
}
.russet-statusbar {
    background-color: #2B2B2B;
    border-top: 1px solid #1E1E1E;
    font-size: 11px;
}
button.russet-tool-btn {
    min-width: 34px;
    min-height: 26px;
    padding: 2px;
    background: transparent;
    border: 1px solid transparent;
    border-radius: 4px;
    color: #B8BCC2;
}
button.russet-tool-btn:hover {
    background-color: #4A4C52;
    color: #FFFFFF;
}
button.russet-tool-active {
    background-color: #1E1F23;
    border: 1.5px solid #2680EB;
    border-left: 3px solid #2680EB;
    color: #FFFFFF;
}
button.russet-doc-tab {
    background-color: #2B2B2B;
    border: 1px solid #1E1E1E;
    border-radius: 4px;
    padding: 2px 8px;
    font-size: 11px;
}
button.russet-doc-tab-active {
    background-color: #383838;
    border: 1px solid #2680EB;
    color: #FFFFFF;
}
.russet-layer-selected {
    background-color: rgba(38, 128, 235, 0.35);
    border-radius: 4px;
}
.russet-about-card {
    background-color: #323232;
    border: 1.5px solid #2680EB;
}
"#;

thread_local! {
    static LINUX_APP: RefCell<Option<LinuxAppState>> = const { RefCell::new(None) };
}

pub fn with_linux_app<R>(f: impl FnOnce(&mut LinuxAppState) -> R) -> Option<R> {
    LINUX_APP.with(|cell| {
        let mut b = cell.borrow_mut();
        b.as_mut().map(f)
    })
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
    pub tab_bar: GtkBox,
    pub main_canvas: DrawingArea,
    pub dock_panel: GtkBox,
    pub dock_body: GtkBox,
    pub status_label: Label,
    pub opt_tool_label: Label,
    pub opt_size_scale: Scale,
    pub opt_size_label: Label,
    pub opt_hard_scale: Scale,
    pub opt_hard_label: Label,
    pub opt_op_scale: Scale,
    pub opt_op_label: Label,
    pub tool_buttons: Vec<(usize, Button)>,
    pub fg_btn: ColorDialogButton,
    pub bg_btn: ColorDialogButton,
    pub floating_windows: HashMap<u64, FloatingGtkWindow>,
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
            CommandOutcome::OpenDialog(kind) => {
                let dh = self.session.open_dialog(kind);
                self.apply_hints(dh);
                self.sync_active_dialog();
            }
            CommandOutcome::CloseTab(idx) => {
                self.session.close_tab_force(idx);
                self.sync_floating_windows();
                self.refresh_chrome();
                self.invalidate_all_canvases();
            }
            CommandOutcome::MenuBarChanged => {
                self.apply_menu_bar_prefs();
            }
            CommandOutcome::RequestQuit => {
                self.app.quit();
            }
        }
        self.apply_hints(hints);
        self.sync_floating_windows();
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

    pub fn sync_active_dialog(&mut self) {
        if let Some(dlg) = self.session.active_dialog.as_ref() {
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
        self.options_bar.set_visible(self.session.show_options_bar);
        self.tool_rail.set_visible(self.session.show_tools_rail);
        self.dock_panel.set_visible(self.session.show_right_dock);
        self.refresh_tool_rail();
        self.refresh_options_labels();
        self.rebuild_tab_bar();
        self.rebuild_dock_body();
        self.refresh_status_bar();
    }

    fn refresh_tool_rail(&self) {
        let active = self.session.tool;
        for (gidx, btn) in &self.tool_buttons {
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
            let lbl = if !sc.is_empty() {
                sc
            } else {
                &shown.title()[..1]
            };
            btn.set_label(lbl);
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

    fn rebuild_tab_bar(&self) {
        clear_gtk_box(&self.tab_bar);
        let active_idx = self.session.active_tab;
        for (i, tab) in self.session.tabs.iter().enumerate() {
            let uid = tab.uid;
            let pill = GtkBox::new(Orientation::Horizontal, 2);
            let title = format!(
                "{}{}",
                tab.display_title(),
                if tab.floating { " [Float]" } else { "" }
            );
            let btn = Button::with_label(&title);
            btn.add_css_class("russet-doc-tab");
            if i == active_idx {
                btn.add_css_class("russet-doc-tab-active");
            }
            btn.connect_clicked(move |_| {
                with_linux_app(|app| {
                    if let Some(pos) = app.session.tabs.iter().position(|t| t.uid == uid) {
                        app.session.active_tab = pos;
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    }
                });
            });
            let close_btn = Button::with_label("×");
            close_btn.add_css_class("flat");
            close_btn.connect_clicked(move |_| {
                with_linux_app(|app| {
                    if let Some(pos) = app.session.tabs.iter().position(|t| t.uid == uid) {
                        app.session.close_tab_force(pos);
                        app.sync_floating_windows();
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    }
                });
            });
            pill.append(&btn);
            pill.append(&close_btn);
            self.tab_bar.append(&pill);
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

    fn rebuild_dock_body(&self) {
        clear_gtk_box(&self.dock_body);
        match self.active_dock_tab {
            0 => self.build_layers_dock(),
            1 => self.build_color_dock(),
            2 => self.build_adjust_dock(),
            _ => self.build_history_dock(),
        }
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

        for layer in tab.doc.layers.iter().rev() {
            let lid = layer.id;
            let row = GtkBox::new(Orientation::Horizontal, 4);
            let selected =
                tab.doc.active_layer_id == Some(lid) || tab.selected_layers.contains(&lid);
            if selected {
                row.add_css_class("russet-layer-selected");
            }
            let eye = CheckButton::new();
            eye.set_active(layer.visible);
            eye.connect_toggled(move |b| {
                let vis = b.is_active();
                with_linux_app(|app| {
                    app.session.set_layer_visibility(lid, vis);
                    app.invalidate_all_canvases();
                });
            });
            let name_btn = Button::with_label(&layer.name);
            name_btn.add_css_class("flat");
            name_btn.set_hexpand(true);
            name_btn.connect_clicked(move |_| {
                with_linux_app(|app| {
                    app.session.select_layer(lid, false, false);
                    app.rebuild_dock_body();
                    app.invalidate_all_canvases();
                });
            });
            row.append(&eye);
            row.append(&name_btn);
            list_box.append(&row);
        }
        scroller.set_child(Some(&list_box));
        self.dock_body.append(&scroller);

        let actions_row = GtkBox::new(Orientation::Horizontal, 3);
        actions_row.set_margin_start(6);
        actions_row.set_margin_end(6);
        actions_row.set_margin_bottom(6);
        for (lbl, cmd) in [
            ("+", "layer.new_layer"),
            ("Dup", "layer.duplicate"),
            ("↑", "layer.arrange.bring_forward"),
            ("↓", "layer.arrange.send_backward"),
            ("Flat", "layer.flatten"),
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
            actions_row.append(&b);
        }
        self.dock_body.append(&actions_row);
    }

    fn build_color_dock(&self) {
        let fg = self.session.fg_color;
        let bg = self.session.bg_color;
        let lbl = Label::new(Some(&format!(
            "FG #{:02X}{:02X}{:02X}   BG #{:02X}{:02X}{:02X}",
            fg[0], fg[1], fg[2], bg[0], bg[1], bg[2]
        )));
        lbl.set_margin_top(8);
        self.dock_body.append(&lbl);

        let row = GtkBox::new(Orientation::Horizontal, 6);
        row.set_margin_start(8);
        row.set_margin_end(8);
        let swap = Button::with_label("Swap (X)");
        swap.connect_clicked(|_| {
            with_linux_app(|app| {
                std::mem::swap(&mut app.session.fg_color, &mut app.session.bg_color);
                app.refresh_chrome();
            });
        });
        let reset = Button::with_label("Default (D)");
        reset.connect_clicked(|_| {
            with_linux_app(|app| {
                app.session.fg_color = [0, 0, 0];
                app.session.bg_color = [255, 255, 255];
                app.refresh_chrome();
            });
        });
        row.append(&swap);
        row.append(&reset);
        self.dock_body.append(&row);

        let grid_box = GtkBox::new(Orientation::Vertical, 4);
        grid_box.set_margin_start(8);
        grid_box.set_margin_end(8);
        grid_box.set_margin_top(8);
        for chunk in spectrum_swatches().chunks(3) {
            let r = GtkBox::new(Orientation::Horizontal, 4);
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
        self.dock_body.append(&grid_box);
    }

    fn build_adjust_dock(&self) {
        let scroller = ScrolledWindow::new();
        scroller.set_vexpand(true);
        let vbox = GtkBox::new(Orientation::Vertical, 4);
        vbox.set_margin_start(8);
        vbox.set_margin_end(8);
        vbox.set_margin_top(6);
        for &(title, cmd) in quick_adjust_commands() {
            let b = Button::with_label(title);
            b.connect_clicked(move |_| {
                with_linux_app(|app| {
                    let (outcome, hints) = app.session.execute_command(cmd);
                    app.handle_command_outcome(outcome, hints);
                });
            });
            vbox.append(&b);
        }
        scroller.set_child(Some(&vbox));
        self.dock_body.append(&scroller);
    }

    fn build_history_dock(&self) {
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
        self.dock_body.append(&scroller);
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
            provider.load_from_data(SPECTRUM_CSS);
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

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
        root.append(&options_bar);

        // Main horizontal body: Left Tool Rail | Center (TabBar + Canvas) | Right Dock
        let body = GtkBox::new(Orientation::Horizontal, 0);
        body.set_vexpand(true);

        let tool_rail = GtkBox::new(Orientation::Vertical, 2);
        tool_rail.add_css_class("russet-rail");
        tool_rail.set_size_request(46, -1);
        tool_rail.set_margin_top(4);

        let mut tool_buttons = Vec::new();
        for (gidx, group) in ActiveTool::GROUPS.iter().enumerate() {
            let sc = group[0].shortcut();
            let lbl = if !sc.is_empty() {
                sc
            } else {
                &group[0].title()[..1]
            };
            let btn = Button::with_label(lbl);
            btn.add_css_class("russet-tool-btn");
            btn.connect_clicked(move |_| {
                with_linux_app(|st| {
                    let group = ActiveTool::GROUPS[gidx];
                    let next = if let Some(pos) = group.iter().position(|&t| t == st.session.tool) {
                        group[(pos + 1) % group.len()]
                    } else {
                        st.session
                            .remembered_tools
                            .get(&gidx)
                            .copied()
                            .unwrap_or(group[0])
                    };
                    st.session.select_tool(next);
                    st.refresh_chrome();
                    st.invalidate_all_canvases();
                });
            });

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

            tool_rail.append(&btn);
            tool_buttons.push((gidx, btn));
        }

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
        body.append(&tool_rail);

        // Center column (Tab bar + Main canvas)
        let center_col = GtkBox::new(Orientation::Vertical, 0);
        center_col.set_hexpand(true);
        center_col.set_vexpand(true);

        let tab_bar = GtkBox::new(Orientation::Horizontal, 4);
        tab_bar.add_css_class("russet-tabbar");
        tab_bar.set_size_request(-1, 28);
        tab_bar.set_margin_start(4);
        tab_bar.set_margin_end(4);
        center_col.append(&tab_bar);

        let main_canvas = build_canvas_widget(0);
        center_col.append(&main_canvas);
        body.append(&center_col);

        // Right Dock Inspector
        let dock_panel = GtkBox::new(Orientation::Vertical, 4);
        dock_panel.add_css_class("russet-panel");
        dock_panel.set_size_request(270, -1);

        let dock_tabs = GtkBox::new(Orientation::Horizontal, 3);
        dock_tabs.set_margin_top(6);
        dock_tabs.set_margin_start(6);
        dock_tabs.set_margin_end(6);
        for (idx, title) in ["Layers", "Color", "Adjust", "History"].iter().enumerate() {
            let b = Button::with_label(title);
            b.set_hexpand(true);
            b.connect_clicked(move |_| {
                with_linux_app(|st| {
                    st.active_dock_tab = idx;
                    st.rebuild_dock_body();
                });
            });
            dock_tabs.append(&b);
        }
        dock_panel.append(&dock_tabs);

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

        window.set_content(Some(&root));

        let show_splash = !cfg.no_splash && cfg.open_paths.is_empty();

        LINUX_APP.with(|cell| {
            *cell.borrow_mut() = Some(LinuxAppState {
                app: app.clone(),
                window: window.clone(),
                session,
                menubar_model,
                in_app_menubar,
                options_bar,
                tool_rail,
                tab_bar,
                main_canvas,
                dock_panel,
                dock_body,
                status_label,
                opt_tool_label,
                opt_size_scale,
                opt_size_label,
                opt_hard_scale,
                opt_hard_label,
                opt_op_scale,
                opt_op_label,
                tool_buttons,
                fg_btn,
                bg_btn,
                floating_windows: HashMap::new(),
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

        window.present();
        if show_splash {
            with_linux_app(|st| st.show_about_window());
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
        ("Levels...", "image.adjustments.levels"),
        ("Curves...", "image.adjustments.curves"),
        (
            "Brightness / Contrast...",
            "image.adjustments.brightness_contrast",
        ),
        ("Hue / Saturation...", "image.adjustments.hue_saturation"),
        ("Exposure...", "image.adjustments.exposure"),
        ("Vibrance...", "image.adjustments.vibrance"),
        ("Color Balance...", "image.adjustments.color_balance"),
        ("Black & White...", "image.adjustments.black_and_white"),
        ("Photo Filter...", "image.adjustments.photo_filter"),
        ("Posterize...", "image.adjustments.posterize"),
        ("Threshold...", "image.adjustments.threshold"),
        ("Invert", "image.adjustments.invert"),
        ("Gaussian Blur...", "filter.blur.gaussian"),
        ("Unsharp Mask...", "filter.sharpen.unsharp_mask"),
        ("Reduce Noise...", "filter.noise.reduce_noise"),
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
