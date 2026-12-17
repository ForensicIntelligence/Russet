//! Unified Photoshop 2026 (27.2.0) + Russet In-App Menu Bar (`Russet`, `File`, `Edit`,
//! `Image`, `Layer`, `Type`, `Select`, `Filter`, `View`, `Plugins`, `Window`, `Help`).
//!
//! Renders recursively from the single declarative catalog in [`crate::menu_catalog`]
//! and dispatches every command through [`crate::global_menu::execute_menu_command`],
//! guaranteeing 100% parity and zero drift with the Native OS Global Menu Bar.

use std::sync::OnceLock;

use eframe::egui;

use crate::global_menu::{execute_menu_command, GlobalMenuController};
use crate::gui::RussetApp;
use crate::menu_catalog::{build_full_menu_tree, MenuNode};
use crate::state::StudioTheme;

static MENU_TREE: OnceLock<Vec<MenuNode>> = OnceLock::new();

fn cached_menu_tree() -> &'static [MenuNode] {
    MENU_TREE.get_or_init(build_full_menu_tree).as_slice()
}

/// Formats menu shortcut text cleanly across macOS (`⌘`) and Windows/Linux (`Ctrl+`).
fn format_menu_label(label: &str, shortcut: &str) -> String {
    if shortcut.is_empty() {
        return label.to_string();
    }
    // Filter out private-use Apple keycap glyphs (e.g. `\u{f70f}` for F12) cleanly.
    let clean_key: String = shortcut
        .chars()
        .map(|c| match c {
            '\u{f704}'..='\u{f70f}' => format!("F{}", (c as u32) - 0xf704 + 1),
            other => other.to_string(),
        })
        .collect();
    if cfg!(target_os = "macos") {
        format!("{label}   ⌘{clean_key}")
    } else {
        format!("{label}   Ctrl+{clean_key}")
    }
}

fn show_single_menu_bar_toggle(app: &mut RussetApp, ui: &mut egui::Ui, is_global: bool) {
    if is_global {
        let mut g = app.vis.show_global_menu;
        let can_toggle = !g || app.vis.show_in_app_menu;
        let resp = ui.add_enabled(can_toggle, egui::Checkbox::new(&mut g, "Global Menu Bar"));
        if !can_toggle {
            resp.on_disabled_hover_text("At least one menu bar must remain active");
        } else if resp.changed() {
            app.set_global_menu_visible(g);
        }
    } else {
        let mut ia = app.vis.show_in_app_menu;
        let can_toggle = !ia || app.vis.show_global_menu;
        let resp = ui.add_enabled(can_toggle, egui::Checkbox::new(&mut ia, "In-App Menu Bar"));
        if !can_toggle {
            resp.on_disabled_hover_text("At least one menu bar must remain active");
        } else if resp.changed() {
            app.set_in_app_menu_visible(ia);
        }
    }
}

fn render_menu_nodes(
    app: &mut RussetApp,
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    nodes: &[MenuNode],
) {
    for node in nodes {
        match node {
            MenuNode::Submenu { label, children } => {
                ui.menu_button(*label, |ui| {
                    if children.len() > 26 {
                        egui::ScrollArea::vertical()
                            .max_height(540.0)
                            .show(ui, |ui| {
                                render_menu_nodes(app, ctx, ui, children);
                            });
                    } else {
                        render_menu_nodes(app, ctx, ui, children);
                    }
                });
            }
            MenuNode::Item {
                id,
                label,
                shortcut,
            } => {
                let text = format_menu_label(label, shortcut);
                if ui.button(text).clicked() {
                    execute_menu_command(app, ctx, id);
                    ui.close_menu();
                }
            }
            MenuNode::MenuBarToggle { is_global } => {
                show_single_menu_bar_toggle(app, ui, *is_global);
            }
            MenuNode::Separator => {
                ui.separator();
            }
        }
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
    let tree = cached_menu_tree();
    egui::menu::bar(ui, |ui| {
        for top in tree {
            if let MenuNode::Submenu { label, children } = top {
                ui.menu_button(*label, |ui| {
                    if children.len() > 26 {
                        egui::ScrollArea::vertical()
                            .max_height(560.0)
                            .show(ui, |ui| {
                                render_menu_nodes(app, ctx, ui, children);
                            });
                    } else {
                        render_menu_nodes(app, ctx, ui, children);
                    }
                });
            }
        }
    });
}
