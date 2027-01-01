#![allow(unused_imports, dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, AnyThread, DeclaredClass, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertStyle, NSAppearance,
    NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationActivationPolicy, NSApplicationDelegate, NSApplicationDelegateReply,
    NSAutoresizingMaskOptions, NSBackingStoreType, NSBezelStyle, NSBezierPath, NSBox, NSBoxType,
    NSButton, NSColor, NSColorSpace, NSColorWell, NSControl, NSControlSize, NSControlStateValueOff,
    NSControlStateValueOn, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSFont,
    NSImage, NSImageScaling, NSImageView, NSMenu, NSMenuItem, NSModalResponseOK, NSOpenPanel,
    NSPasteboard, NSPopUpButton, NSSavePanel, NSScreen, NSScrollView, NSScroller,
    NSScrollerKnobStyle, NSScrollerPart, NSScrollerStyle, NSSegmentedControl, NSSlider,
    NSTextAlignment, NSTextField, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow,
    NSWindowDidDeminiaturizeNotification, NSWindowDidMoveNotification,
    NSWindowDidResizeNotification, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSData, NSDate, NSDefaultRunLoopMode, NSNotification,
    NSNotificationCenter, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSTimer,
    NSURL,
};

use russet_core::{BlendMode, LayerId};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_scripting::{ScriptHostCallbacks, ScriptUiResult, ScriptUiWidget};
use russet_ui_core::{
    build_full_menu_tree, ActiveTool, BackgroundChoice, CommandOutcome, ControlValue, DialogKind,
    DimensionUnit, GradientStyleUi, InteractiveCanvasKind, MenuBarPrefs, MenuNode, NewDocCategory,
    NewDocPreset, PendingExportRequest, Point2, ResolutionUnit, RussetSession,
    SelectionCombineMode, SpectrumDark, UpdateHints, Vec2,
};

use crate::launch::LaunchConfig;

use self::canvas_view::RussetCanvasView;
use self::dialogs::{
    build_native_dialog_panel, create_about_panel, create_splash_panel, make_label,
    refresh_dialog_canvases, sync_all_dialog_value_labels, update_dialog_value_label,
    NativeDialogPanel, RussetAboutPanel,
};
use self::home_and_new::{
    build_native_new_doc_panel, create_home_view, probe_macos_clipboard, read_macos_clipboard,
    write_macos_clipboard, NativeNewDocPanel, RussetHomeView,
};

use super::*;

impl MacAppState {
    pub fn build_canvas_context_menu(&self) -> Retained<NSMenu> {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(self.mtm), &NSString::from_str("Canvas"));
        let add_ctx_item = |m: &NSMenu, title: &str, sel_name: Sel, tag: isize| {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.mtm),
                    &NSString::from_str(title),
                    Some(sel_name),
                    &NSString::from_str(""),
                )
            };
            item.setTag(tag);
            unsafe {
                item.setTarget(Some(&*self.target));
            }
            m.addItem(&item);
        };

        if self.session.tool.is_brush_tool() {
            let sz_header = NSMenuItem::new(self.mtm);
            sz_header.setTitle(&NSString::from_str(&format!(
                "Brush Size ({:.0} px) & Hardness ({:.0}%)",
                self.session.brush.size,
                self.session.brush.hardness * 100.0
            )));
            sz_header.setEnabled(false);
            menu.addItem(&sz_header);
            for &sz in &[6_isize, 16, 32, 64, 128, 256] {
                add_ctx_item(
                    &menu,
                    &format!("Size: {sz} px"),
                    sel!(canvasQuickBrushSize:),
                    sz,
                );
            }
            menu.addItem(&NSMenuItem::separatorItem(self.mtm));
            for &(lbl, pct) in &[
                ("Hardness: 0% (Soft Round)", 0_isize),
                ("Hardness: 50% (Medium)", 50),
                ("Hardness: 85% (Crisp)", 85),
                ("Hardness: 100% (Hard Round)", 100),
            ] {
                add_ctx_item(&menu, lbl, sel!(canvasQuickBrushHardness:), pct);
            }
            menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        } else if self.session.tool.is_selection_tool()
            || self
                .session
                .active_tab_ref()
                .and_then(|t| t.doc.selection.as_ref())
                .is_some()
        {
            add_ctx_item(&menu, "Deselect (⌘D)", sel!(contextCommandTriggered:), 1);
            add_ctx_item(
                &menu,
                "Select Inverse (⇧⌘I)",
                sel!(contextCommandTriggered:),
                2,
            );
            add_ctx_item(&menu, "Feather…", sel!(contextCommandTriggered:), 3);
            menu.addItem(&NSMenuItem::separatorItem(self.mtm));
            add_ctx_item(&menu, "Fill…", sel!(contextCommandTriggered:), 4);
            add_ctx_item(&menu, "Stroke…", sel!(contextCommandTriggered:), 5);
            add_ctx_item(
                &menu,
                "Layer via Copy (⌘J)",
                sel!(contextCommandTriggered:),
                6,
            );
            menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        }

        add_ctx_item(
            &menu,
            "Free Transform (⌘T)",
            sel!(contextCommandTriggered:),
            7,
        );
        add_ctx_item(
            &menu,
            "Duplicate Layer (⌘J)",
            sel!(contextCommandTriggered:),
            6,
        );
        add_ctx_item(&menu, "New Layer", sel!(contextCommandTriggered:), 10);
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        let is_floating = self.session.active_tab_ref().is_some_and(|t| t.floating);
        add_ctx_item(
            &menu,
            if is_floating {
                "Move to Main Window (Dock Tab)"
            } else {
                "Float in Window"
            },
            sel!(contextCommandTriggered:),
            19,
        );
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        add_ctx_item(
            &menu,
            "Fit on Screen (⌘0)",
            sel!(contextCommandTriggered:),
            15,
        );
        add_ctx_item(&menu, "100% (⌘1)", sel!(contextCommandTriggered:), 16);
        add_ctx_item(
            &menu,
            "Toggle Rulers (⌘R)",
            sel!(contextCommandTriggered:),
            17,
        );
        add_ctx_item(
            &menu,
            "Toggle Quick Compare (\\)",
            sel!(contextCommandTriggered:),
            18,
        );
        menu
    }

    pub fn build_tab_context_menu(&self, uid: u64) -> Retained<NSMenu> {
        let is_floating = self
            .session
            .tabs
            .iter()
            .find(|t| t.uid == uid)
            .map(|t| t.floating)
            .unwrap_or(false);
        let menu = NSMenu::initWithTitle(NSMenu::alloc(self.mtm), &NSString::from_str("Document"));
        let add_item = |title: &str, action: u64| {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.mtm),
                    &NSString::from_str(title),
                    Some(sel!(tabContextAction:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(((uid << 4) | action) as isize);
            unsafe {
                item.setTarget(Some(&*self.target));
            }
            menu.addItem(&item);
        };

        add_item("Close (⌘W)", 1);
        add_item("Close Others", 2);
        add_item("Close All", 3);
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        add_item(
            if is_floating {
                "Move to Main Window (Dock Tab)"
            } else {
                "Float in Window"
            },
            4,
        );
        add_item("Consolidate All to Tabs", 5);
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        add_item("Duplicate…", 6);
        add_item("Image Size…", 7);
        add_item("Canvas Size…", 8);
        menu
    }

    pub fn build_layer_context_menu(&self) -> Retained<NSMenu> {
        let (sel_count, has_mask, is_clipped, is_so) = self
            .session
            .active_tab_ref()
            .map(|t| {
                let al = t.doc.active_layer_id.and_then(|id| t.doc.layer(id));
                (
                    t.selected_layers.len().max(1),
                    al.is_some_and(|l| l.mask.is_some()),
                    al.is_some_and(|l| l.clipped),
                    al.is_some_and(|l| {
                        matches!(l.content, russet_core::LayerContent::SmartObject(_))
                    }),
                )
            })
            .unwrap_or((1, false, false, false));
        let menu = NSMenu::initWithTitle(NSMenu::alloc(self.mtm), &NSString::from_str("Layer"));
        let add_item = |title: &str, tag: isize| {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.mtm),
                    &NSString::from_str(title),
                    Some(sel!(contextCommandTriggered:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(tag);
            unsafe {
                item.setTarget(Some(&*self.target));
            }
            menu.addItem(&item);
        };
        add_item("Rename Layer…", 8);
        add_item("Duplicate Layer (⌘J)", 6);
        let del_label = if sel_count > 1 {
            format!("Delete {sel_count} Layers")
        } else {
            "Delete Layer".to_string()
        };
        add_item(&del_label, 9);
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        if has_mask {
            add_item("Apply Layer Mask", 21);
            add_item("Delete Layer Mask", 22);
        } else {
            add_item("Add Layer Mask", 20);
        }
        add_item(
            if is_clipped {
                "Release Clipping Mask (⌥⌘G)"
            } else {
                "Create Clipping Mask (⌥⌘G)"
            },
            23,
        );
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        if is_so {
            add_item("Edit Smart Object Contents", 25);
            add_item("Rasterize Smart Object", 26);
        } else {
            add_item("Convert to Smart Object", 24);
            add_item("Rasterize Layer", 26);
        }
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        add_item("New Layer", 10);
        add_item("Group Layers (⌘G)", 11);
        add_item("Ungroup Layers (⇧⌘G)", 27);
        add_item("Merge Down (⌘E)", 12);
        add_item("Merge Visible (⇧⌘E)", 28);
        add_item("Flatten Image", 13);
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        add_item("Blending Options / Layer Style…", 14);
        menu
    }

    pub fn build_new_adj_layer_menu(&self) -> Retained<NSMenu> {
        let menu = NSMenu::initWithTitle(
            NSMenu::alloc(self.mtm),
            &NSString::from_str("New Fill or Adjustment Layer"),
        );
        let items: [(&str, isize); 10] = [
            ("Solid Color…", 38),
            ("Gradient…", 39),
            ("Levels…", 30),
            ("Curves…", 31),
            ("Brightness/Contrast…", 32),
            ("Hue/Saturation…", 33),
            ("Color Balance…", 34),
            ("Black & White…", 35),
            ("Vibrance…", 36),
            ("Invert", 37),
        ];
        for (idx, (title, tag)) in items.iter().enumerate() {
            if idx == 2 {
                menu.addItem(&NSMenuItem::separatorItem(self.mtm));
            }
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.mtm),
                    &NSString::from_str(title),
                    Some(sel!(contextCommandTriggered:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(*tag);
            unsafe {
                item.setTarget(Some(&*self.target));
            }
            menu.addItem(&item);
        }
        menu
    }

    pub fn build_floating_windows_menu(&self) -> Option<Retained<NSMenu>> {
        let floating: Vec<(usize, u64, String)> = self
            .session
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.floating)
            .map(|(i, t)| (i, t.uid, t.display_title()))
            .collect();
        if floating.is_empty() {
            return None;
        }
        let menu = NSMenu::initWithTitle(
            NSMenu::alloc(self.mtm),
            &NSString::from_str("Floating Windows"),
        );
        for (idx, uid, title) in floating {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.mtm),
                    &NSString::from_str(&title),
                    Some(sel!(raiseFloatingWindowClicked:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(uid as isize);
            if idx == self.session.active_tab {
                item.setState(NSControlStateValueOn);
            }
            unsafe {
                item.setTarget(Some(&*self.target));
            }
            menu.addItem(&item);
        }
        menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        let dock_all = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm),
                &NSString::from_str("Consolidate All to Tabs"),
                Some(sel!(raiseFloatingWindowClicked:)),
                &NSString::from_str(""),
            )
        };
        dock_all.setTag(0);
        unsafe {
            dock_all.setTarget(Some(&*self.target));
        }
        menu.addItem(&dock_all);
        Some(menu)
    }

    pub(super) fn on_menu_tag(&mut self, tag: usize) {
        let Some(cmd_id) = self.menu_id_by_tag.get(tag).cloned() else {
            return;
        };
        // If a modal/text dialog is currently key, let standard text field Copy/Cut/Paste/SelectAll work!
        let dialog_is_key = self
            .active_dialog_panel
            .as_ref()
            .is_some_and(|d| d.panel.isKeyWindow())
            || self
                .new_doc_panel
                .as_ref()
                .is_some_and(|d| d.panel.isKeyWindow());
        if dialog_is_key {
            let text_sel = match cmd_id.as_str() {
                "edit.copy" | "ps.edit.copy" => Some(sel!(copy:)),
                "edit.cut" | "ps.edit.cut" => Some(sel!(cut:)),
                "edit.paste" | "ps.edit.paste" => Some(sel!(paste:)),
                "sel.all" | "ps.select.all" => Some(sel!(selectAll:)),
                _ => None,
            };
            if let Some(s) = text_sel {
                let app = NSApplication::sharedApplication(self.mtm);
                unsafe {
                    app.sendAction_to_from(s, None, None);
                }
                return;
            }
        }
        match cmd_id.as_str() {
            "__toggle_global_menu__" => {
                let cur = self.session.menu_prefs.show_global_menu;
                if self.session.menu_prefs.set_global(!cur) {
                    self.session.menu_prefs.save();
                    self.apply_menu_bar_prefs();
                } else {
                    self.session.status_message =
                        "At least one menu bar (Global or In-App) must stay enabled.".to_string();
                    self.refresh_status_bar();
                }
                return;
            }
            "__toggle_in_app_menu__" => {
                let cur = self.session.menu_prefs.show_in_app_menu;
                if self.session.menu_prefs.set_in_app(!cur) {
                    self.session.menu_prefs.save();
                    self.apply_menu_bar_prefs();
                } else {
                    self.session.status_message =
                        "At least one menu bar (Global or In-App) must stay enabled.".to_string();
                    self.refresh_status_bar();
                }
                return;
            }
            _ => {}
        }
        let (outcome, hints) = self.session.execute_command(&cmd_id);
        self.handle_command_outcome(outcome, hints);
    }

    pub fn refresh_dynamic_menus(&mut self) {
        let can_undo = self
            .session
            .active_tab_ref()
            .is_some_and(|t| t.history.can_undo());
        let can_redo = self
            .session
            .active_tab_ref()
            .is_some_and(|t| t.history.can_redo());
        let has_sel = self
            .session
            .active_tab_ref()
            .is_some_and(|t| t.doc.selection.is_some());
        let has_file = self
            .session
            .active_tab_ref()
            .is_some_and(|t| t.file_path.is_some());
        let multi_tabs = self.session.tabs.len() > 1;
        let has_doc = !self.session.tabs.is_empty();

        // Update contextual enabled states on File, Edit, Image, Select items
        let update_enabled = |menu: &NSMenu| {
            let count = menu.numberOfItems();
            for i in 0..count {
                if let Some(item) = menu.itemAtIndex(i) {
                    let tag = item.tag();
                    if tag >= 0 {
                        if let Some(cmd_id) = self.menu_id_by_tag.get(tag as usize) {
                            let enabled = match cmd_id.as_str() {
                                "edit.undo" | "ps.edit.undo" => can_undo,
                                "edit.redo" | "ps.edit.redo" => can_redo,
                                "sel.deselect" | "ps.select.deselect" | "image.crop" => has_sel,
                                "file.close_others" => multi_tabs,
                                "ps.file.revert" => has_file,
                                "file.close" | "file.close_all" | "file.save" | "file.save_as" => {
                                    has_doc
                                }
                                _ => true,
                            };
                            item.setEnabled(enabled);
                        }
                    }
                }
            }
        };

        // 1. Update contextual enabling + dynamic Open Recent submenu on File menu
        if let Some(file_top) = self
            .global_main_menu
            .itemWithTitle(&NSString::from_str("File"))
        {
            if let Some(file_menu) = file_top.submenu() {
                file_menu.setAutoenablesItems(false);
                update_enabled(&file_menu);
                if let Some(recent_item) =
                    file_menu.itemWithTitle(&NSString::from_str("Open Recent"))
                {
                    if let Some(recent_sub) = recent_item.submenu() {
                        recent_sub.setAutoenablesItems(false);
                        recent_sub.removeAllItems();
                        let entries = self.session.recent_files.items.clone();
                        if entries.is_empty() {
                            let empty = unsafe {
                                NSMenuItem::initWithTitle_action_keyEquivalent(
                                    NSMenuItem::alloc(self.mtm),
                                    &NSString::from_str("No Recent Files"),
                                    None,
                                    &NSString::from_str(""),
                                )
                            };
                            empty.setEnabled(false);
                            recent_sub.addItem(&empty);
                        } else {
                            for (idx, ent) in entries.iter().take(12).enumerate() {
                                let label = ent
                                    .path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(&ent.name);
                                let it = unsafe {
                                    NSMenuItem::initWithTitle_action_keyEquivalent(
                                        NSMenuItem::alloc(self.mtm),
                                        &NSString::from_str(label),
                                        Some(sel!(menuRecentFileSelected:)),
                                        &NSString::from_str(""),
                                    )
                                };
                                it.setTag(idx as isize);
                                unsafe {
                                    it.setTarget(Some(&*self.target));
                                }
                                recent_sub.addItem(&it);
                            }
                            recent_sub.addItem(&NSMenuItem::separatorItem(self.mtm));
                        }
                        if let Some(clear_tag) = self
                            .menu_id_by_tag
                            .iter()
                            .position(|id| id == "file.clear_recent")
                        {
                            let clr = unsafe {
                                NSMenuItem::initWithTitle_action_keyEquivalent(
                                    NSMenuItem::alloc(self.mtm),
                                    &NSString::from_str("Clear Recent File List"),
                                    Some(sel!(menuCommandTriggered:)),
                                    &NSString::from_str(""),
                                )
                            };
                            clr.setTag(clear_tag as isize);
                            clr.setEnabled(!entries.is_empty());
                            unsafe {
                                clr.setTarget(Some(&*self.target));
                            }
                            recent_sub.addItem(&clr);
                        }
                    }
                }
            }
        }
        for name in ["Edit", "Image", "Select"] {
            if let Some(top) = self
                .global_main_menu
                .itemWithTitle(&NSString::from_str(name))
            {
                if let Some(sub) = top.submenu() {
                    sub.setAutoenablesItems(false);
                    update_enabled(&sub);
                }
            }
        }

        // 2. Dynamic open documents list at bottom of Window menu (with checkmark on active tab)
        if let Some(win_top) = self
            .global_main_menu
            .itemWithTitle(&NSString::from_str("Window"))
        {
            if let Some(win_menu) = win_top.submenu() {
                for idx in (0..win_menu.numberOfItems()).rev() {
                    if let Some(it) = win_menu.itemAtIndex(idx) {
                        if it.tag() >= 89_999 {
                            win_menu.removeItemAtIndex(idx);
                        }
                    }
                }
                if !self.session.tabs.is_empty() {
                    let sep = NSMenuItem::separatorItem(self.mtm);
                    sep.setTag(89_999);
                    win_menu.addItem(&sep);
                    for (i, tab) in self.session.tabs.iter().enumerate() {
                        let it = unsafe {
                            NSMenuItem::initWithTitle_action_keyEquivalent(
                                NSMenuItem::alloc(self.mtm),
                                &NSString::from_str(&tab.display_title()),
                                Some(sel!(menuWindowDocSelected:)),
                                &NSString::from_str(""),
                            )
                        };
                        it.setTag((90_000 + i) as isize);
                        it.setState(if i == self.session.active_tab {
                            NSControlStateValueOn
                        } else {
                            NSControlStateValueOff
                        });
                        unsafe {
                            it.setTarget(Some(&*self.target));
                        }
                        win_menu.addItem(&it);
                    }
                }
            }
        }
    }
}

pub(super) fn build_full_nsmenu_bar(
    mtm: MainThreadMarker,
    target: &MacActionTarget,
    id_table: &mut Vec<String>,
) -> (Retained<NSMenu>, Vec<Retained<NSMenu>>, Vec<String>) {
    let root = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("MainMenu"));
    let mut top_menus = Vec::new();
    let mut top_titles = Vec::new();
    let tree = build_full_menu_tree();

    // Build ONE unified macOS Application Menu ("Russet") merging catalog items + menu bar toggles.
    let populate_app_menu =
        |menu: &NSMenu, catalog_children: &[MenuNode], id_table: &mut Vec<String>| {
            if catalog_children.is_empty() {
                add_menu_action(
                    mtm,
                    menu,
                    "About Russet…",
                    "help.about",
                    "",
                    NSEventModifierFlags::empty(),
                    target,
                    id_table,
                );
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                add_menu_action(
                    mtm,
                    menu,
                    "Preferences…",
                    "edit.preferences.general",
                    ",",
                    NSEventModifierFlags::Command,
                    target,
                    id_table,
                );
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                add_menu_action(
                    mtm,
                    menu,
                    "Toggle Global Menu Bar",
                    "__toggle_global_menu__",
                    "",
                    NSEventModifierFlags::empty(),
                    target,
                    id_table,
                );
                add_menu_action(
                    mtm,
                    menu,
                    "Toggle In-App Menu Bar",
                    "__toggle_in_app_menu__",
                    "",
                    NSEventModifierFlags::empty(),
                    target,
                    id_table,
                );
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                add_menu_action(
                    mtm,
                    menu,
                    "Quit Russet",
                    "file.quit",
                    "q",
                    NSEventModifierFlags::Command,
                    target,
                    id_table,
                );
            } else {
                populate_menu_nodes(mtm, menu, catalog_children, target, id_table);
            }
        };

    let russet_children: &[MenuNode] = tree
        .iter()
        .find_map(|n| match n {
            MenuNode::Submenu { label, children } if *label == "Russet" => {
                Some(children.as_slice())
            }
            _ => None,
        })
        .unwrap_or(&[]);

    // 0th item on `root` is the SINGLE macOS Application Menu ("Russet") — never duplicated!
    let app_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Russet"));
    populate_app_menu(&app_menu, russet_children, id_table);
    app_item.setSubmenu(Some(&app_menu));
    root.addItem(&app_item);

    // Independent NSMenu copy for the In-App Menu Bar's "Russet" button
    let in_app_russet = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Russet"));
    populate_app_menu(&in_app_russet, russet_children, id_table);
    top_menus.push(in_app_russet);
    top_titles.push("Russet".to_string());

    for node in &tree {
        if let MenuNode::Submenu { label, children } = node {
            if *label == "Russet" {
                continue; // Already merged into the single macOS Application Menu above!
            }
            let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(label));
            populate_menu_nodes(mtm, &sub, children, target, id_table);
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(label));
            item.setSubmenu(Some(&sub));
            root.addItem(&item);

            // Independent NSMenu instance for the In-App Menu Bar so AppKit never shares
            // a single NSMenu between `NSApp.mainMenu` and `popUpMenuPositioningItem`.
            let in_app_sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(label));
            populate_menu_nodes(mtm, &in_app_sub, children, target, id_table);
            top_menus.push(in_app_sub);
            top_titles.push((*label).to_string());
        }
    }

    (root, top_menus, top_titles)
}

pub(super) fn build_minimal_nsmenu_bar(
    mtm: MainThreadMarker,
    target: &MacActionTarget,
    id_table: &mut Vec<String>,
) -> Retained<NSMenu> {
    let root = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("MainMenu"));
    let app_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Russet"));
    add_menu_action(
        mtm,
        &app_menu,
        "Restore Global Menu Bar",
        "__toggle_global_menu__",
        "",
        NSEventModifierFlags::empty(),
        target,
        id_table,
    );
    app_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add_menu_action(
        mtm,
        &app_menu,
        "Quit Russet",
        "file.quit",
        "q",
        NSEventModifierFlags::Command,
        target,
        id_table,
    );
    app_item.setSubmenu(Some(&app_menu));
    root.addItem(&app_item);
    root
}

pub(super) fn populate_menu_nodes(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    nodes: &[MenuNode],
    target: &MacActionTarget,
    id_table: &mut Vec<String>,
) {
    for node in nodes {
        match node {
            MenuNode::Separator => {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            MenuNode::Item {
                id,
                label,
                shortcut,
            } => {
                let (key_eq, mods) = macos_menu_shortcut_for_command(id, shortcut);
                add_menu_action(mtm, menu, label, id, &key_eq, mods, target, id_table);
            }
            MenuNode::MenuBarToggle { is_global } => {
                let (lbl, id) = if *is_global {
                    ("Global OS Menu Bar", "__toggle_global_menu__")
                } else {
                    ("In-App Menu Bar", "__toggle_in_app_menu__")
                };
                add_menu_action(
                    mtm,
                    menu,
                    lbl,
                    id,
                    "",
                    NSEventModifierFlags::empty(),
                    target,
                    id_table,
                );
            }
            MenuNode::Submenu { label, children } => {
                let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(label));
                populate_menu_nodes(mtm, &sub, children, target, id_table);
                let item = NSMenuItem::new(mtm);
                item.setTitle(&NSString::from_str(label));
                item.setSubmenu(Some(&sub));
                menu.addItem(&item);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn add_menu_action(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    label: &str,
    cmd_id: &str,
    key_eq: &str,
    mods: NSEventModifierFlags,
    target: &MacActionTarget,
    id_table: &mut Vec<String>,
) {
    let tag = id_table.len();
    id_table.push(cmd_id.to_string());
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(label),
            Some(sel!(menuCommandTriggered:)),
            &NSString::from_str(key_eq),
        )
    };
    if !key_eq.is_empty() {
        item.setKeyEquivalentModifierMask(mods);
    }
    item.setTag(tag as isize);
    unsafe {
        item.setTarget(Some(target));
    }
    menu.addItem(&item);
}

pub(super) fn macos_menu_shortcut_for_command(
    cmd_id: &str,
    shortcut: &str,
) -> (String, NSEventModifierFlags) {
    let cmd = NSEventModifierFlags::Command;
    let shift = NSEventModifierFlags::Shift;
    let opt = NSEventModifierFlags::Option;
    let cmd_shift = cmd | shift;
    let cmd_opt = cmd | opt;
    let cmd_opt_shift = cmd | opt | shift;
    match cmd_id {
        // Russet App menu
        "ps.russet.settings.general" => ("k".into(), cmd),
        "ps.russet.hide_photato" => ("h".into(), cmd),
        "ps.russet.hide_others" => ("h".into(), cmd_opt),
        "app.quit" | "file.quit" => ("q".into(), cmd),
        // File menu
        "file.new" | "ps.file.new" => ("n".into(), cmd),
        "file.open" | "ps.file.open" => ("o".into(), cmd),
        "file.close" | "ps.file.close" => ("w".into(), cmd),
        "file.close_all" => ("w".into(), cmd_opt),
        "file.close_others" => ("p".into(), cmd_opt),
        "file.save" | "ps.file.save" => ("s".into(), cmd),
        "file.save_as" | "ps.file.save_as" => ("s".into(), cmd_shift),
        "ps.file.save_a_copy" => ("s".into(), cmd_opt),
        "ps.file.revert" => ("\u{f70f}".into(), NSEventModifierFlags::empty()), // F12
        "ps.file.export.export_as" => ("w".into(), cmd_opt_shift),
        "ps.file.export.save_for_web" => ("s".into(), cmd_opt_shift),
        "ps.file.file_info" => ("i".into(), cmd_opt_shift),
        "ps.file.print" => ("p".into(), cmd),
        "ps.file.print_one_copy" => ("p".into(), cmd_opt_shift),
        // Edit menu
        "edit.undo" | "ps.edit.undo" => ("z".into(), cmd),
        "edit.redo" | "ps.edit.redo" => ("z".into(), cmd_shift),
        "ps.edit.toggle_last_state" => ("z".into(), cmd_opt),
        "ps.edit.fade" => ("f".into(), cmd_shift),
        "edit.cut" | "ps.edit.cut" => ("x".into(), cmd),
        "edit.copy" | "ps.edit.copy" => ("c".into(), cmd),
        "edit.copy_merged" | "ps.edit.copy_merged" => ("c".into(), cmd_shift),
        "edit.paste" | "ps.edit.paste" => ("v".into(), cmd),
        "ps.edit.paste_special.paste_in_place" => ("v".into(), cmd_shift),
        "ps.edit.paste_special.paste_into" => ("v".into(), cmd_opt_shift),
        "ps.edit.search" => ("f".into(), cmd),
        "edit.fill" => ("\u{f708}".into(), shift), // Shift+F5
        "ps.edit.content_aware_scale" => ("c".into(), cmd_opt_shift),
        "edit.free_transform" => ("t".into(), cmd),
        "ps.edit.transform.again" => ("t".into(), cmd_shift),
        "ps.edit.color_settings" => ("k".into(), cmd_shift),
        "ps.edit.keyboard_shortcuts" => ("k".into(), cmd_opt_shift),
        "ps.edit.menus" => ("m".into(), cmd_opt_shift),
        // Image menu
        "adj.levels" | "ps.image.adjustments.levels" => ("l".into(), cmd),
        "adj.curves" | "ps.image.adjustments.curves" => ("m".into(), cmd),
        "adj.hue_sat" | "ps.image.adjustments.hue_saturation" => ("u".into(), cmd),
        "adj.color_bal" | "ps.image.adjustments.color_balance" => ("b".into(), cmd),
        "adj.bw" | "ps.image.adjustments.black_and_white" => ("b".into(), cmd_opt_shift),
        "adj.invert" | "ps.image.adjustments.invert" => ("i".into(), cmd),
        "adj.desaturate" | "ps.image.adjustments.desaturate" => ("u".into(), cmd_shift),
        "image.auto_tone" => ("l".into(), cmd_shift),
        "image.auto_contrast" => ("l".into(), cmd_opt_shift),
        "image.auto_color" => ("b".into(), cmd_shift),
        "image.size" | "ps.image.image_size" => ("i".into(), cmd_opt),
        "image.canvas_size" | "ps.image.canvas_size" => ("c".into(), cmd_opt),
        // Layer menu
        "ps.layer.new.layer" => ("n".into(), cmd_shift),
        "ps.layer.new.layer_via_copy" | "layer.duplicate" | "ps.layer.duplicate_layer" => {
            ("j".into(), cmd)
        }
        "ps.layer.new.layer_via_cut" => ("j".into(), cmd_shift),
        "ps.layer.create_clipping_mask" => ("g".into(), cmd_opt),
        "ps.layer.group_layers" => ("g".into(), cmd),
        "ps.layer.ungroup_layers" => ("g".into(), cmd_shift),
        "ps.layer.hide_layers" => (",".into(), cmd),
        "ps.layer.arrange.bring_to_front" => ("]".into(), cmd_shift),
        "ps.layer.arrange.bring_forward" => ("]".into(), cmd),
        "ps.layer.arrange.send_backward" => ("[".into(), cmd),
        "ps.layer.arrange.send_to_back" => ("[".into(), cmd_shift),
        "ps.layer.lock_layers" => ("/".into(), cmd),
        "ps.layer.merge_layers" | "ps.layer.merge_down" => ("e".into(), cmd),
        "ps.layer.merge_visible" => ("e".into(), cmd_shift),
        "ps.layer.stamp_down" => ("e".into(), cmd_opt),
        "ps.layer.stamp_visible" => ("e".into(), cmd_opt_shift),
        // Select menu
        "sel.all" | "ps.select.all" => ("a".into(), cmd),
        "sel.deselect" | "ps.select.deselect" => ("d".into(), cmd),
        "sel.reselect" | "ps.select.reselect" => ("d".into(), cmd_shift),
        "sel.inverse" | "ps.select.inverse" => ("i".into(), cmd_shift),
        "ps.select.all_layers" => ("a".into(), cmd_opt),
        "ps.select.find_layers" => ("f".into(), cmd_opt_shift),
        "sel.select_and_mask" => ("r".into(), cmd_opt),
        "sel.feather" => ("\u{f709}".into(), shift), // Shift+F6
        // Filter menu
        "ps.filter.last_filter" => ("f".into(), cmd_opt),
        "filter.camera_raw" => ("a".into(), cmd_shift),
        "filter.adaptive_wide_angle" => ("a".into(), cmd_opt_shift),
        "ps.filter.lens_correction" => ("r".into(), cmd_shift),
        "ps.filter.liquify" => ("x".into(), cmd_shift),
        "ps.filter.vanishing_point" => ("v".into(), cmd_opt),
        // View menu
        "view.fit" | "ps.view.fit_on_screen" => ("0".into(), cmd),
        "view.actual" | "ps.view.100" => ("1".into(), cmd),
        "view.zoom_in" | "ps.view.zoom_in" => ("=".into(), cmd),
        "view.zoom_out" | "ps.view.zoom_out" => ("-".into(), cmd),
        "ps.view.proof_colors" => ("y".into(), cmd),
        "ps.view.gamut_warning" => ("y".into(), cmd_shift),
        "ps.view.extras" => ("h".into(), cmd_shift),
        "ps.view.show.grid" => ("'".into(), cmd),
        "ps.view.show.guides" => (";".into(), cmd),
        "view.rulers" | "ps.view.rulers" => ("r".into(), cmd),
        "ps.view.snap" => (";".into(), cmd_shift),
        "ps.view.guides.lock_guides" => (";".into(), cmd_opt),
        // Window menu
        "window.brush_settings" => ("\u{f708}".into(), NSEventModifierFlags::empty()), // F5
        "window.color" => ("\u{f709}".into(), NSEventModifierFlags::empty()),          // F6
        "window.layers" => ("\u{f70a}".into(), NSEventModifierFlags::empty()),         // F7
        "window.info" => ("\u{f70b}".into(), NSEventModifierFlags::empty()),           // F8
        "window.actions" => ("\u{f70c}".into(), opt),                                  // Opt+F9
        _ => parse_macos_shortcut(shortcut),
    }
}

pub(super) fn parse_macos_shortcut(shortcut: &str) -> (String, NSEventModifierFlags) {
    if shortcut.is_empty() {
        return (String::new(), NSEventModifierFlags::empty());
    }
    let mut mods = NSEventModifierFlags::empty();
    let mut key = String::new();
    for part in shortcut.split('+') {
        let p = part.trim();
        match p {
            "Cmd" | "Ctrl" | "CmdOrCtrl" | "⌘" => mods |= NSEventModifierFlags::Command,
            "Shift" | "⇧" => mods |= NSEventModifierFlags::Shift,
            "Alt" | "Opt" | "Option" | "⌥" => mods |= NSEventModifierFlags::Option,
            "Control" | "⌃" => mods |= NSEventModifierFlags::Control,
            "Plus" => key = "+".to_string(),
            "Minus" => key = "-".to_string(),
            "Space" => key = " ".to_string(),
            "Enter" | "Return" => key = "\r".to_string(),
            "Esc" | "Escape" => key = "\u{1b}".to_string(),
            "Backspace" | "Delete" => key = "\u{8}".to_string(),
            other => {
                if other.len() == 1 {
                    key = other.to_ascii_lowercase();
                }
            }
        }
    }
    if mods.is_empty() {
        (String::new(), NSEventModifierFlags::empty())
    } else {
        (key, mods)
    }
}
