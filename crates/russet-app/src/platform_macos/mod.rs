#![allow(unused_imports)]
//! Native macOS AppKit shell for Russet (Wave N2).
//!
//! Zero Electron, zero WebView, zero egui. Pure Rust driving Apple AppKit (`NSApplication`,
//! `NSWindow`, `NSPanel`, `NSMenu`, `NSView`, CoreGraphics, SF Symbols, native trackpad
//! gestures, and child-window floating documents) backed by `russet-ui-core::RussetSession`.

mod canvas_view;
mod cursors;
mod dialogs;
mod home_and_new;
mod voice_mic;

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

thread_local! {
    static MAC_APP: RefCell<Option<MacAppState>> = const { RefCell::new(None) };
    static PENDING_OPEN_FILES: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

static PENDING_UPDATE_RESULT: std::sync::Mutex<Option<(bool, russet_ui_core::UpdateCheckResult)>> =
    std::sync::Mutex::new(None);
static UPDATE_CHECK_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static PENDING_INSTALL_RESULT: std::sync::Mutex<
    Option<(bool, Result<russet_ui_core::InstallAction, String>)>,
> = std::sync::Mutex::new(None);
static UPDATE_INSTALL_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn spawn_github_update_install(rel: russet_ui_core::GitHubRelease, interactive: bool) {
    use std::sync::atomic::Ordering;
    if UPDATE_INSTALL_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return;
    }
    let tag = rel.tag_name.clone();
    with_mac_app(|app| {
        app.session.status_message = format!("Downloading Russet {tag} from GitHub Releases…");
        app.refresh_chrome();
    });
    std::thread::spawn(move || {
        let res = russet_ui_core::install_release_update(&rel);
        if let Ok(mut guard) = PENDING_INSTALL_RESULT.lock() {
            *guard = Some((interactive, res));
        }
        UPDATE_INSTALL_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}

fn handle_completed_update_install(
    mtm: MainThreadMarker,
    interactive: bool,
    result: Result<russet_ui_core::InstallAction, String>,
) {
    match result {
        Ok(russet_ui_core::InstallAction::Relaunching(tag)) => {
            with_mac_app(|app| {
                app.session.status_message = format!("Installing Russet {tag} and relaunching…");
                app.refresh_chrome();
            });
            let ns_app = NSApplication::sharedApplication(mtm);
            ns_app.terminate(None);
        }
        Ok(russet_ui_core::InstallAction::OpenedBrowser(_)) => {}
        Err(err) => {
            with_mac_app(|app| {
                app.session.status_message = format!("Update failed: {err}");
                app.refresh_chrome();
            });
            if interactive {
                let err_alert = NSAlert::new(mtm);
                err_alert.setAlertStyle(NSAlertStyle::Warning);
                err_alert.setMessageText(&NSString::from_str("Update Failed"));
                err_alert.setInformativeText(&NSString::from_str(&err));
                err_alert.addButtonWithTitle(&NSString::from_str("OK"));
                let _ = err_alert.runModal();
            }
        }
    }
}

fn spawn_github_update_check(manual: bool, include_prereleases: bool) {
    use std::sync::atomic::Ordering;
    if UPDATE_CHECK_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let result =
            russet_ui_core::check_github_releases(env!("CARGO_PKG_VERSION"), include_prereleases);
        if let Ok(mut guard) = PENDING_UPDATE_RESULT.lock() {
            *guard = Some((manual, result));
        }
        UPDATE_CHECK_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}

fn handle_completed_update_check(
    mtm: MainThreadMarker,
    manual: bool,
    result: russet_ui_core::UpdateCheckResult,
) {
    use russet_ui_core::{
        can_self_replace_macos_bundle, install_release_update, open_url_in_browser, InstallAction,
        UpdateCheckResult,
    };

    let auto_install =
        with_mac_app(|app| app.session.menu_prefs.auto_install_updates).unwrap_or(false);

    match result {
        UpdateCheckResult::Available(rel) => {
            let tag = rel.tag_name.clone();
            with_mac_app(|app| {
                app.session.status_message =
                    format!("Update available: Russet {tag} on GitHub Releases");
                app.refresh_chrome();
            });
            let can_inplace = can_self_replace_macos_bundle().is_some()
                && rel
                    .asset_url
                    .as_deref()
                    .is_some_and(|u| u.to_ascii_lowercase().ends_with(".zip"));
            if !manual && auto_install && can_inplace {
                spawn_github_update_install(rel, false);
                return;
            }
            let alert = NSAlert::new(mtm);
            alert.setAlertStyle(NSAlertStyle::Informational);
            alert.setMessageText(&NSString::from_str(&format!(
                "Russet {} is Available",
                rel.tag_name
            )));
            let snippet: String = rel.notes.trim().chars().take(380).collect();
            let body = if snippet.is_empty() {
                "A newer GitHub Release of Russet is ready to install.".to_string()
            } else {
                snippet
            };
            alert.setInformativeText(&NSString::from_str(&body));
            if can_inplace {
                alert.addButtonWithTitle(&NSString::from_str("Install & Relaunch"));
                alert.addButtonWithTitle(&NSString::from_str("View on GitHub"));
                alert.addButtonWithTitle(&NSString::from_str("Later"));
                let resp = alert.runModal();
                if resp == NSAlertFirstButtonReturn {
                    spawn_github_update_install(rel, true);
                } else if resp == NSAlertSecondButtonReturn {
                    let _ = open_url_in_browser(&rel.html_url);
                }
            } else {
                alert.addButtonWithTitle(&NSString::from_str("Download from GitHub"));
                alert.addButtonWithTitle(&NSString::from_str("Later"));
                if alert.runModal() == NSAlertFirstButtonReturn {
                    let _ = open_url_in_browser(&rel.html_url);
                }
            }
        }
        UpdateCheckResult::UpToDate { installed } => {
            if manual {
                let msg = format!(
                    "You are up to date (Russet v{installed} is the latest GitHub Release)."
                );
                with_mac_app(|app| {
                    app.session.status_message = msg.clone();
                    app.refresh_chrome();
                });
                let alert = NSAlert::new(mtm);
                alert.setAlertStyle(NSAlertStyle::Informational);
                alert.setMessageText(&NSString::from_str("Russet is Up to Date"));
                alert.setInformativeText(&NSString::from_str(&msg));
                alert.addButtonWithTitle(&NSString::from_str("OK"));
                let _ = alert.runModal();
            }
        }
        UpdateCheckResult::Error(err) => {
            if manual {
                with_mac_app(|app| {
                    app.session.status_message = err.clone();
                    app.refresh_chrome();
                });
                let alert = NSAlert::new(mtm);
                alert.setAlertStyle(NSAlertStyle::Warning);
                alert.setMessageText(&NSString::from_str("Update Check Failed"));
                alert.setInformativeText(&NSString::from_str(&err));
                alert.addButtonWithTitle(&NSString::from_str("OK"));
                let _ = alert.runModal();
            }
        }
    }
}

fn is_extendscript_path(p: &std::path::Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let low = e.to_ascii_lowercase();
            low == "jsx" || low == "jsxbin" || low == "js"
        })
        .unwrap_or(false)
}

mod docks;
mod menus;
mod options_bar;
mod widgets;
use menus::*;
use options_bar::*;
use widgets::*;

pub struct FloatingWindowEntry {
    pub window: Retained<RussetFloatingDocWindow>,
    pub canvas: Retained<RussetCanvasView>,
    pub v_scroller: Retained<NSScroller>,
    pub h_scroller: Retained<NSScroller>,
}

pub struct MacAppState {
    pub mtm: MainThreadMarker,
    pub session: RussetSession,
    pub target: Retained<MacActionTarget>,
    pub main_window: Retained<NSWindow>,
    pub root_view: Retained<RussetRootView>,
    pub in_app_menu_bar: Retained<RussetFlippedView>,
    pub options_bar: Retained<RussetFlippedView>,
    pub tool_rail: Retained<RussetFlippedView>,
    pub tab_bar: Retained<RussetFlippedView>,
    pub dock_drop_bar: Retained<NSBox>,
    pub main_canvas: Retained<RussetCanvasView>,
    pub main_v_scroller: Retained<NSScroller>,
    pub main_h_scroller: Retained<NSScroller>,
    pub main_scroll_corner: Retained<NSBox>,
    pub ctx_task_bar: Retained<RussetFlippedView>,
    pub ctx_bar_cmds: Vec<String>,
    pub dock_container: Retained<RussetFlippedView>,
    pub dock_top_seg: Retained<NSSegmentedControl>,
    pub dock_top_body: Retained<RussetFlippedView>,
    pub dock_mid_seg: Retained<NSSegmentedControl>,
    pub dock_mid_body: Retained<RussetFlippedView>,
    pub dock_bot_seg: Retained<NSSegmentedControl>,
    pub dock_bot_body: Retained<RussetFlippedView>,
    pub timeline_dock: Retained<RussetFlippedView>,
    pub opt_extra_box: Retained<RussetFlippedView>,
    pub prop_keys: Vec<String>,
    pub status_bar: Retained<RussetFlippedView>,
    pub status_label: Retained<NSTextField>,
    pub tool_buttons: Vec<(usize, Retained<RussetToolButton>, Retained<NSBox>)>,
    pub rail_bg: Retained<NSBox>,
    pub rail_col_toggle: Retained<NSButton>,
    pub fg_well: Retained<NSColorWell>,
    pub bg_well: Retained<NSColorWell>,
    pub fg_swatch_box: Retained<NSBox>,
    pub bg_swatch_box: Retained<NSBox>,
    pub fg_swatch_btn: Retained<NSButton>,
    pub bg_swatch_btn: Retained<NSButton>,
    pub swap_btn: Retained<NSButton>,
    pub def_btn: Retained<NSButton>,
    pub quick_mask_btn: Retained<NSButton>,
    pub screen_mode_btn: Retained<NSButton>,
    pub opt_size_slider: Retained<NSSlider>,
    pub opt_size_label: Retained<NSTextField>,
    pub opt_hard_slider: Retained<NSSlider>,
    pub opt_hard_label: Retained<NSTextField>,
    pub opt_op_slider: Retained<NSSlider>,
    pub opt_op_label: Retained<NSTextField>,
    pub opt_tool_label: Retained<NSTextField>,
    pub opt_sel_combine: Retained<NSSegmentedControl>,
    pub opt_feather_label: Retained<NSTextField>,
    pub opt_feather_slider: Retained<NSSlider>,
    pub opt_tol_label: Retained<NSTextField>,
    pub opt_tol_slider: Retained<NSSlider>,
    pub opt_grad_style: Retained<NSSegmentedControl>,
    pub opt_fit_btn: Retained<NSButton>,
    pub opt_actual_btn: Retained<NSButton>,
    pub opt_rulers_btn: Retained<NSButton>,
    pub opt_crop_ok_btn: Retained<NSButton>,
    pub opt_crop_cancel_btn: Retained<NSButton>,
    pub menu_id_by_tag: Vec<String>,
    pub top_level_nsmenus: Vec<Retained<NSMenu>>,
    pub global_main_menu: Retained<NSMenu>,
    pub minimal_main_menu: Retained<NSMenu>,
    pub floating_windows: HashMap<u64, FloatingWindowEntry>,
    pub floating_hidden_with_main: Vec<u64>,
    pub home_view: Retained<RussetHomeView>,
    pub new_doc_panel: Option<NativeNewDocPanel>,
    pub splash_panel: Option<Retained<RussetAboutPanel>>,
    pub splash_ready_at: Option<Instant>,
    pub splash_fade_started: Option<Instant>,
    pub about_panel: Option<Retained<RussetAboutPanel>>,
    pub active_dialog_panel: Option<NativeDialogPanel>,
    pub top_dock_tab: usize,
    pub mid_dock_tab: usize,
    pub bot_dock_tab: usize,
    pub move_auto_select: bool,
    pub move_show_transform: bool,
    pub last_synced_clipboard_rev: u64,
    pub last_pasteboard_change_count: isize,
    pub dragging_float_uid: Option<u64>,
    pub pending_dock_uid: Option<u64>,
    pub dock_drop_bar_visible: bool,
    pub tear_off_suppress_dock_until_exit: bool,
    pub pending_float_origin: HashMap<u64, NSPoint>,
    pub start_time: Instant,
    #[allow(dead_code)]
    pub ants_timer: Option<Retained<NSTimer>>,
    #[allow(dead_code)]
    pub app_delegate: Retained<RussetAppDelegate>,
}

impl MacAppState {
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

    /// Tightened dock hot-zone matching Photato: ONLY the 28px top document tab bar strip
    /// (with tiny 4px tolerance), preventing accidental tab docking when moving floating windows.
    pub fn master_dock_zone_screen_rect(&self) -> NSRect {
        let local = self.tab_bar.bounds();
        if local.size.width > 10.0 && local.size.height > 4.0 {
            let in_win = self.tab_bar.convertRect_toView(local, None);
            let mut scr = self.main_window.convertRectToScreen(in_win);
            scr.origin.y -= 2.0;
            scr.size.height += 4.0;
            return scr;
        }
        let mf = self.main_window.frame();
        let content = self.main_window.contentRectForFrameRect(mf);
        let top_offset = if self.session.menu_prefs.show_in_app_menu {
            24.0
        } else {
            0.0
        } + if self.session.show_options_bar {
            36.0
        } else {
            0.0
        };
        let zone_h = 32.0;
        let top_y = content.origin.y + content.size.height - top_offset;
        NSRect::new(
            NSPoint::new(content.origin.x + 36.0, top_y - zone_h),
            NSSize::new((content.size.width - 72.0).max(120.0), zone_h),
        )
    }

    pub fn persist_main_window_frame(&mut self) {
        if self.main_window.isMiniaturized() || !self.main_window.isVisible() {
            return;
        }
        let f = self.main_window.frame();
        if f.size.width < 600.0 || f.size.height < 400.0 {
            return;
        }
        let next = Some([
            f.origin.x.round() as i32,
            f.origin.y.round() as i32,
            f.size.width.round() as i32,
            f.size.height.round() as i32,
        ]);
        if self.session.menu_prefs.window_frame != next {
            self.session.menu_prefs.window_frame = next;
            self.session.menu_prefs.save();
        }
    }

    /// Promotes floating window `uid` above all sibling child windows of `main_window`
    /// and makes it key (avoiding macOS child-window z-order pinning).
    pub fn promote_floating_window_to_front(&self, uid: u64) {
        let Some(entry) = self.floating_windows.get(&uid) else {
            return;
        };
        if entry.window.isMiniaturized() || self.floating_hidden_with_main.contains(&uid) {
            return;
        }
        if self.dragging_float_uid != Some(uid) {
            if entry.window.parentWindow().is_some() {
                self.main_window.removeChildWindow(&entry.window);
            }
            unsafe {
                self.main_window
                    .addChildWindow_ordered(&entry.window, NSWindowOrderingMode::Above);
            }
        }
        entry.window.makeKeyAndOrderFront(None);
        let _ = entry.window.makeFirstResponder(Some(&entry.canvas));
    }

    /// Cycles across ALL open documents (docked tabs AND floating windows) for `Cmd-~` / `Cmd-\``.
    pub fn cycle_active_document(&mut self, delta: isize) {
        if self.session.tabs.len() <= 1 {
            return;
        }
        self.session.cycle_tab(delta);
        self.refresh_chrome();
        self.invalidate_all_canvases();
        if let Some(tab) = self.session.active_tab_ref() {
            let target_uid = if tab.floating { tab.uid } else { 0 };
            self.focus_document_window(target_uid);
        }
    }

    pub fn float_tab_at_screen_point(
        &mut self,
        uid: u64,
        screen_pt: NSPoint,
    ) -> Option<Retained<RussetFloatingDocWindow>> {
        if let Some(idx) = self.session.tabs.iter().position(|t| t.uid == uid) {
            self.session.tabs[idx].floating = true;
            self.session.active_tab = idx;
            self.pending_float_origin.insert(uid, screen_pt);
            self.dragging_float_uid = Some(uid);
            self.pending_dock_uid = None;
            self.tear_off_suppress_dock_until_exit = true;
            self.sync_floating_windows();
            self.refresh_chrome();
            self.invalidate_all_canvases();
            return self.floating_windows.get(&uid).map(|e| e.window.clone());
        }
        None
    }

    pub fn on_floating_window_did_move(&mut self, obj_ptr: usize) {
        let Some(uid) = self
            .floating_windows
            .iter()
            .find(|(_, e)| Retained::as_ptr(&e.window) as usize == obj_ptr)
            .map(|(&uid, _)| uid)
        else {
            return;
        };
        if let Some(entry) = self.floating_windows.get(&uid) {
            entry.window.ivars().last_frame.set(entry.window.frame());
        }
        let left_down = (NSEvent::pressedMouseButtons() & 1) != 0;
        if !left_down {
            return;
        }
        self.dragging_float_uid = Some(uid);
        let mouse = NSEvent::mouseLocation();
        let zone = self.master_dock_zone_screen_rect();
        let in_zone = mouse.x >= zone.origin.x
            && mouse.x <= zone.origin.x + zone.size.width
            && mouse.y >= zone.origin.y
            && mouse.y <= zone.origin.y + zone.size.height;
        if self.tear_off_suppress_dock_until_exit {
            if !in_zone {
                self.tear_off_suppress_dock_until_exit = false;
            } else {
                return;
            }
        }
        let next_pending = in_zone.then_some(uid);
        self.pending_dock_uid = next_pending;
        if in_zone != self.dock_drop_bar_visible {
            self.dock_drop_bar_visible = in_zone;
            self.dock_drop_bar.setHidden(!in_zone);
        }
    }

    pub fn dock_tab_by_uid(&mut self, uid: u64) {
        if self.dock_drop_bar_visible {
            self.dock_drop_bar_visible = false;
            self.dock_drop_bar.setHidden(true);
        }
        self.pending_dock_uid = None;
        self.dragging_float_uid = None;
        self.tear_off_suppress_dock_until_exit = false;
        if let Some(idx) = self.session.tabs.iter().position(|t| t.uid == uid) {
            self.session.tabs[idx].floating = false;
            self.session.active_tab = idx;
            self.sync_floating_windows();
            self.refresh_chrome();
            self.invalidate_all_canvases();
            self.main_window.makeKeyAndOrderFront(None);
            self.restore_active_canvas_focus();
        }
    }

    pub fn finish_floating_drag_if_needed(&mut self) {
        if self.dragging_float_uid.is_none() && self.pending_dock_uid.is_none() {
            return;
        }
        self.dragging_float_uid = None;
        self.tear_off_suppress_dock_until_exit = false;
        if let Some(dock_uid) = self.pending_dock_uid.take() {
            self.dock_tab_by_uid(dock_uid);
        } else {
            if self.dock_drop_bar_visible {
                self.dock_drop_bar_visible = false;
                self.dock_drop_bar.setHidden(true);
            }
            self.keep_floating_windows_above_main();
        }
    }

    pub fn tick_ants(&mut self) {
        if self.session.has_live_ants() {
            // Only redraw canvases when marching ants actually exist (avoiding 50Hz idle redraws!).
            self.main_canvas.setNeedsDisplay(true);
            for entry in self.floating_windows.values() {
                if entry.window.isVisible() && !entry.window.isMiniaturized() {
                    entry.canvas.setNeedsDisplay(true);
                }
            }
        }
        // Complete redocking or re-attaching cleanly once the user releases the mouse button
        // after a titlebar drag or tab tear-off drag.
        if self.dragging_float_uid.is_some() || self.pending_dock_uid.is_some() {
            let left_down = (NSEvent::pressedMouseButtons() & 1) != 0;
            if !left_down {
                self.finish_floating_drag_if_needed();
            }
        }
    }

    pub fn tick_splash_fade(&mut self) -> Option<(Retained<RussetAboutPanel>, Retained<NSWindow>)> {
        let _panel = self.splash_panel.as_ref()?;
        if self.splash_fade_started.is_none() {
            if let Some(ready_at) = self.splash_ready_at {
                self.splash_fade_started = Some(ready_at);
            }
        }
        if let Some(t0) = self.splash_fade_started {
            if t0.elapsed().as_secs_f64() >= SPLASH_PERSIST_DURATION_SECS {
                self.splash_ready_at = None;
                self.splash_fade_started = None;
                return self
                    .splash_panel
                    .take()
                    .map(|p| (p, self.main_window.clone()));
            }
        }
        None
    }

    pub fn invalidate_all_canvases(&self) {
        self.main_canvas.setNeedsDisplay(true);
        for entry in self.floating_windows.values() {
            entry.canvas.setNeedsDisplay(true);
        }
        self.sync_scrollbars();
    }

    pub fn sync_scrollbars(&self) {
        let sync_pair = |tab_idx: Option<usize>, vp: Vec2, v_sc: &NSScroller, h_sc: &NSScroller| {
            if let Some(tab) = tab_idx.and_then(|i| self.session.tabs.get(i)) {
                let vm = tab.scroll_metrics(vp, true);
                let hm = tab.scroll_metrics(vp, false);
                v_sc.setEnabled(vm.can_scroll);
                v_sc.setKnobProportion(vm.knob_proportion as f64);
                v_sc.setDoubleValue(vm.fraction as f64);
                h_sc.setEnabled(hm.can_scroll);
                h_sc.setKnobProportion(hm.knob_proportion as f64);
                h_sc.setDoubleValue(hm.fraction as f64);
            } else {
                v_sc.setEnabled(false);
                v_sc.setKnobProportion(1.0);
                v_sc.setDoubleValue(0.5);
                h_sc.setEnabled(false);
                h_sc.setKnobProportion(1.0);
                h_sc.setDoubleValue(0.5);
            }
        };
        let mb = self.main_canvas.bounds();
        let mvp = Vec2::new(mb.size.width as f32, mb.size.height as f32);
        sync_pair(
            self.resolve_tab_index(0),
            mvp,
            &self.main_v_scroller,
            &self.main_h_scroller,
        );
        for (&uid, entry) in &self.floating_windows {
            let fb = entry.canvas.bounds();
            let fvp = Vec2::new(fb.size.width as f32, fb.size.height as f32);
            sync_pair(
                self.resolve_tab_index(uid),
                fvp,
                &entry.v_scroller,
                &entry.h_scroller,
            );
        }
    }

    pub fn on_canvas_scroller_changed(&mut self, uid: u64, vertical: bool, sender: &NSScroller) {
        let Some(tab_idx) = self.resolve_tab_index(uid) else {
            return;
        };
        let b = if uid == 0 {
            self.main_canvas.bounds()
        } else if let Some(entry) = self.floating_windows.get(&uid) {
            entry.canvas.bounds()
        } else {
            return;
        };
        let vp = Vec2::new(b.size.width as f32, b.size.height as f32);
        if let Some(tab) = self.session.tabs.get_mut(tab_idx) {
            let m = tab.scroll_metrics(vp, vertical);
            if !m.can_scroll || m.max_pan <= 0.001 {
                tab.clamp_pan(vp);
            } else {
                let vp_dim = if vertical { vp.y } else { vp.x };
                let part = sender.hitPart();
                #[allow(deprecated)]
                if part == NSScrollerPart::DecrementPage {
                    if vertical {
                        tab.pan.y += vp_dim * 0.85;
                    } else {
                        tab.pan.x += vp_dim * 0.85;
                    }
                    tab.clamp_pan(vp);
                } else if part == NSScrollerPart::IncrementPage {
                    if vertical {
                        tab.pan.y -= vp_dim * 0.85;
                    } else {
                        tab.pan.x -= vp_dim * 0.85;
                    }
                    tab.clamp_pan(vp);
                } else if part == NSScrollerPart::DecrementLine {
                    if vertical {
                        tab.pan.y += 40.0;
                    } else {
                        tab.pan.x += 40.0;
                    }
                    tab.clamp_pan(vp);
                } else if part == NSScrollerPart::IncrementLine {
                    if vertical {
                        tab.pan.y -= 40.0;
                    } else {
                        tab.pan.x -= 40.0;
                    }
                    tab.clamp_pan(vp);
                } else {
                    tab.set_scroll_fraction(vp, vertical, sender.doubleValue() as f32);
                }
            }
        }
        self.invalidate_all_canvases();
    }

    /// Restores keyboard & window focus to the active document's canvas (docked OR floating)
    /// without stealing focus from any open dialog/modal panel or resurrecting a minimized window.
    pub fn restore_active_canvas_focus(&self) {
        if self.active_dialog_panel.is_some()
            || self.new_doc_panel.is_some()
            || self.about_panel.is_some()
            || self.session.show_home_screen
            || self.main_window.isMiniaturized()
        {
            return;
        }
        if let Some(tab) = self.session.active_tab_ref() {
            if tab.floating {
                if let Some(entry) = self.floating_windows.get(&tab.uid) {
                    if !entry.window.isMiniaturized()
                        && !self.floating_hidden_with_main.contains(&tab.uid)
                    {
                        entry.window.makeKeyAndOrderFront(None);
                        let _ = entry.window.makeFirstResponder(Some(&entry.canvas));
                        return;
                    }
                }
            }
        }
        let _ = self.main_window.makeFirstResponder(Some(&self.main_canvas));
    }

    /// Collects all currently visible, non-minimized floating document windows to hide alongside
    /// `main_window` when `main_window` minimizes (or enters the Home screen).
    pub fn collect_floating_to_hide_with_main(&mut self) -> Vec<Retained<RussetFloatingDocWindow>> {
        let mut out = Vec::new();
        for tab in &self.session.tabs {
            if !tab.floating {
                continue;
            }
            if let Some(entry) = self.floating_windows.get(&tab.uid) {
                if entry.window.isVisible() && !entry.window.isMiniaturized() {
                    if !self.floating_hidden_with_main.contains(&tab.uid) {
                        self.floating_hidden_with_main.push(tab.uid);
                    }
                    out.push(entry.window.clone());
                }
            }
        }
        out
    }

    /// Restores every floating document window that was hidden with `main_window` on minimize,
    /// leaving individually minimized floating windows minimized in the Dock.
    pub fn restore_floating_after_main_deminiaturize(&mut self) {
        if self.session.show_home_screen || self.main_window.isMiniaturized() {
            return;
        }
        let uids = std::mem::take(&mut self.floating_hidden_with_main);
        for uid in uids {
            if let Some(entry) = self.floating_windows.get(&uid) {
                if !entry.window.isMiniaturized() {
                    if entry.window.parentWindow().is_none() {
                        unsafe {
                            self.main_window
                                .addChildWindow_ordered(&entry.window, NSWindowOrderingMode::Above);
                        }
                    }
                    entry.window.orderFront(None);
                    entry.canvas.setNeedsDisplay(true);
                }
            }
        }
        self.keep_floating_windows_above_main();
    }

    /// Re-attaches an individually restored floating document window above `main_window`
    /// once it finishes deminiaturizing from the Dock.
    pub fn on_floating_window_did_deminiaturize(&mut self, uid: u64) {
        self.floating_hidden_with_main.retain(|&u| u != uid);
        if let Some(idx) = self.session.tabs.iter().position(|t| t.uid == uid) {
            self.session.active_tab = idx;
            self.session.set_home_visible(false);
        }
        self.keep_floating_windows_above_main();
        self.refresh_chrome();
        self.invalidate_all_canvases();
        if let Some(entry) = self.floating_windows.get(&uid) {
            if !entry.window.isMiniaturized() {
                entry.window.makeKeyAndOrderFront(None);
                let _ = entry.window.makeFirstResponder(Some(&entry.canvas));
            }
        }
    }

    /// Keeps every visible, non-minimized floating document window attached as a child window of
    /// `main_window` (exact Photato `keepFloatingDocumentAboveFrame` semantics) so clicking
    /// right-side panels or tools can never bury a floating image behind the workspace.
    pub fn keep_floating_windows_above_main(&self) {
        if !self.main_window.isVisible()
            || self.main_window.isMiniaturized()
            || self.session.show_home_screen
        {
            return;
        }
        for (&uid, entry) in &self.floating_windows {
            if self.dragging_float_uid == Some(uid)
                || entry.window.isMiniaturized()
                || self.floating_hidden_with_main.contains(&uid)
                || !entry.window.isVisible()
            {
                continue;
            }
            if entry.window.parentWindow().is_none() {
                unsafe {
                    self.main_window
                        .addChildWindow_ordered(&entry.window, NSWindowOrderingMode::Above);
                }
            }
        }
        if self.active_dialog_panel.is_none() {
            if let Some(tab) = self.session.active_tab_ref().filter(|t| t.floating) {
                if let Some(entry) = self.floating_windows.get(&tab.uid) {
                    if entry.window.isVisible()
                        && !entry.window.isMiniaturized()
                        && !self.floating_hidden_with_main.contains(&tab.uid)
                        && self.dragging_float_uid != Some(tab.uid)
                    {
                        entry.window.orderFront(None);
                    }
                }
            }
        }
    }

    pub fn sync_clipboard_to_macos(&mut self) {
        if let Some(text) = self.session.pending_text_clipboard.take() {
            let pb = NSPasteboard::generalPasteboard();
            pb.clearContents();
            let ns = NSString::from_str(&text);
            let _ = unsafe { pb.setString_forType(&ns, objc2_app_kit::NSPasteboardTypeString) };
        }
        if self.session.clipboard_revision != self.last_synced_clipboard_rev {
            self.last_synced_clipboard_rev = self.session.clipboard_revision;
            if let Some(cb) = self.session.clipboard.as_ref() {
                self.last_pasteboard_change_count = write_macos_clipboard(&cb.surface, cb.dpi);
            }
        }
    }

    pub fn pull_macos_clipboard_if_changed(&mut self) {
        let pb = NSPasteboard::generalPasteboard();
        let cc = pb.changeCount();
        if cc != self.last_pasteboard_change_count || self.session.clipboard.is_none() {
            if let Some((surf, dpi)) = read_macos_clipboard() {
                self.session.set_external_clipboard(surf, dpi);
            }
            self.last_pasteboard_change_count = cc;
        }
    }

    pub fn apply_hints(&mut self, hints: UpdateHints) {
        self.sync_clipboard_to_macos();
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
                self.run_open_panel(true);
            }
            CommandOutcome::RequestSaveFile { save_as } => {
                let pending_export = self.session.pending_export_request.take();
                let existing = self
                    .session
                    .active_tab_ref()
                    .and_then(|t| t.file_path.clone());
                if !save_as && pending_export.is_none() {
                    if let Some(p) = existing {
                        if let Err(e) = self.session.save_active_to(&p) {
                            self.session.status_message = format!("Save failed: {e}");
                        }
                        self.apply_hints(hints);
                        return;
                    }
                }
                let default_ext = pending_export
                    .as_ref()
                    .map(|r| r.format_ext.as_str())
                    .or_else(|| {
                        existing
                            .as_ref()
                            .and_then(|p| p.extension())
                            .and_then(|e| e.to_str())
                    })
                    .unwrap_or("png")
                    .to_ascii_lowercase();
                let stem = self
                    .session
                    .active_tab_ref()
                    .map(|t| stem_without_ext(&t.doc.name))
                    .unwrap_or_else(|| "Untitled".to_string());
                let suggested = format!("{stem}.{default_ext}");
                self.run_save_panel_inner(&suggested, pending_export);
            }
            CommandOutcome::OpenAbout => {
                self.show_about_panel();
            }
            CommandOutcome::CheckForUpdates => {
                self.session.status_message = "Checking GitHub Releases for updates…".to_string();
                self.refresh_chrome();
                spawn_github_update_check(true, self.session.menu_prefs.include_prereleases);
            }
            CommandOutcome::OpenDialog(kind) => {
                if self.session.active_dialog.as_ref().map(|d| d.spec.kind) != Some(kind) {
                    let dh = self.session.open_dialog(kind);
                    self.apply_hints(dh);
                }
                self.sync_active_dialog();
            }
            CommandOutcome::SwitchDockTab(idx) => {
                match idx {
                    0 => {
                        self.bot_dock_tab = 0;
                        self.dock_bot_seg.setSelectedSegment(0);
                    }
                    1 => {
                        self.bot_dock_tab = 1;
                        self.dock_bot_seg.setSelectedSegment(1);
                    }
                    2 => {
                        self.mid_dock_tab = 2;
                        self.dock_mid_seg.setSelectedSegment(2);
                    }
                    3 => {
                        self.top_dock_tab = 0;
                        self.dock_top_seg.setSelectedSegment(0);
                    }
                    4 => {
                        self.mid_dock_tab = 1;
                        self.dock_mid_seg.setSelectedSegment(1);
                    }
                    5 => {
                        self.mid_dock_tab = 3;
                        self.dock_mid_seg.setSelectedSegment(3);
                    }
                    6 => {
                        self.mid_dock_tab = 0;
                        self.dock_mid_seg.setSelectedSegment(0);
                    }
                    _ => {
                        self.top_dock_tab = 3;
                        self.dock_top_seg.setSelectedSegment(3);
                    }
                }
                self.rebuild_dock_body();
            }
            CommandOutcome::RequestLoadAtn => {
                self.run_load_atn_panel();
            }
            CommandOutcome::RequestRunScript => {
                self.run_script_file_panel();
            }
            CommandOutcome::RequestLoadPlugin => {
                self.run_plugin_file_panel();
            }
            CommandOutcome::CloseTab(idx) => {
                self.request_close_tab(idx);
            }
            CommandOutcome::MenuBarChanged => {
                self.apply_menu_bar_prefs();
            }
            CommandOutcome::RequestQuit => {
                if self.confirm_dirty_quit() {
                    let app = NSApplication::sharedApplication(self.mtm);
                    app.terminate(None);
                }
            }
        }
        self.apply_hints(hints);
        self.sync_floating_windows();
    }

    /// Prompts with a native macOS `NSAlert` (`Save` / `Don't Save` / `Cancel`) if the tab is dirty.
    /// Returns `true` if closed (or saved & closed), `false` if cancelled.
    pub fn request_close_tab(&mut self, idx: usize) -> bool {
        let Some((name, dirty, existing_path)) = self
            .session
            .tabs
            .get(idx)
            .map(|t| (t.doc.name.clone(), t.dirty, t.file_path.clone()))
        else {
            return false;
        };
        if dirty {
            let alert = NSAlert::new(self.mtm);
            alert.setAlertStyle(NSAlertStyle::Warning);
            alert.setMessageText(&NSString::from_str(&format!(
                "Save changes to the Russet document \"{}\" before closing?",
                name
            )));
            alert.setInformativeText(&NSString::from_str(
                "If you don't save, your changes will be lost.",
            ));
            alert.addButtonWithTitle(&NSString::from_str("Save"));
            alert.addButtonWithTitle(&NSString::from_str("Don't Save"));
            alert.addButtonWithTitle(&NSString::from_str("Cancel"));
            let resp = alert.runModal();
            if resp == NSAlertFirstButtonReturn {
                self.session.active_tab = idx;
                if let Some(p) = existing_path {
                    if let Err(e) = self.session.save_active_to(&p) {
                        self.session.status_message = format!("Save failed: {e}");
                        self.refresh_status_bar();
                        return false;
                    }
                } else {
                    let suggested = format!("{name}.png");
                    self.run_save_panel(&suggested);
                    if self.session.tabs.get(idx).map(|t| t.dirty).unwrap_or(false) {
                        return false;
                    }
                }
            } else if resp != NSAlertSecondButtonReturn {
                return false;
            }
        }
        self.session.close_tab_force(idx);
        self.sync_floating_windows();
        self.refresh_chrome();
        self.invalidate_all_canvases();
        true
    }

    pub fn confirm_dirty_quit(&mut self) -> bool {
        if !self.session.has_dirty_tabs() {
            if let Some(dir) = russet_ui_core::CrashRecoveryManager::default_dir() {
                russet_ui_core::CrashRecoveryManager::new(dir).clear_all();
            }
            return true;
        }
        let dirty_count = self.session.tabs.iter().filter(|t| t.dirty).count();
        let alert = NSAlert::new(self.mtm);
        alert.setAlertStyle(NSAlertStyle::Warning);
        alert.setMessageText(&NSString::from_str(&format!(
            "You have {} unsaved document{}. Quit Russet anyway?",
            dirty_count,
            if dirty_count == 1 { "" } else { "s" }
        )));
        alert.setInformativeText(&NSString::from_str(
            "Unsaved changes will be lost if you quit without saving.",
        ));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        alert.addButtonWithTitle(&NSString::from_str("Discard & Quit"));
        let resp = alert.runModal();
        let ok = resp == NSAlertSecondButtonReturn;
        if ok {
            if let Some(dir) = russet_ui_core::CrashRecoveryManager::default_dir() {
                russet_ui_core::CrashRecoveryManager::new(dir).clear_all();
            }
        }
        ok
    }

    pub(super) fn select_tool_group(&mut self, group_idx: usize) {
        self.on_tool_rail_click(group_idx, false, 1);
    }

    pub fn on_tool_rail_click(&mut self, group_idx: usize, option_held: bool, click_count: u8) {
        let b = self.main_canvas.bounds();
        let vp =
            russet_ui_core::Vec2::new(b.size.width.max(1.0) as f32, b.size.height.max(1.0) as f32);
        let hints = self
            .session
            .on_toolbar_tool_click(group_idx, option_held, click_count, vp);
        self.apply_hints(hints);
        // Keep keyboard & window focus on the active document (docked OR floating)!
        self.restore_active_canvas_focus();
    }

    pub fn build_tool_group_flyout(&self, group_idx: usize) -> Option<Retained<NSMenu>> {
        let group = ActiveTool::GROUPS.get(group_idx)?;
        let menu = NSMenu::initWithTitle(NSMenu::alloc(self.mtm), &NSString::from_str("Tools"));
        for (sidx, &tool) in group.iter().enumerate() {
            let sc = tool.shortcut();
            let title = if !sc.is_empty() {
                format!("{}   ({})", tool.title(), sc)
            } else {
                tool.title().to_string()
            };
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.mtm),
                    &NSString::from_str(&title),
                    Some(sel!(toolSubItemClicked:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(((group_idx << 8) | sidx) as isize);
            if tool == self.session.tool {
                item.setState(NSControlStateValueOn);
            }
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(tool.sf_symbol()),
                None,
            ) {
                item.setImage(Some(&img));
            }
            unsafe {
                item.setTarget(Some(&*self.target));
            }
            menu.addItem(&item);
        }
        Some(menu)
    }

    pub fn show_about_panel(&mut self) {
        if let Some(splash) = self.splash_panel.take() {
            self.splash_ready_at = None;
            self.splash_fade_started = None;
            splash.ivars().is_closing.set(true);
            splash.orderOut(None);
        }
        self.close_about_panel();
        let gpu_summary = format!(
            "{} ({})",
            self.session.engine.kind().label(),
            self.session.engine.device_name()
        );
        let panel = create_about_panel(self.mtm, &gpu_summary);
        unsafe {
            self.main_window
                .addChildWindow_ordered(&panel, NSWindowOrderingMode::Above);
        }
        panel.makeKeyAndOrderFront(None);
        self.about_panel = Some(panel);
    }

    pub fn close_about_panel(&mut self) {
        if let Some(panel) = self.about_panel.take() {
            panel.ivars().is_closing.set(true);
            self.main_window.removeChildWindow(&panel);
            panel.orderOut(None);
        }
    }

    pub fn open_file_dialog(&mut self) {
        self.run_open_panel(true);
    }

    pub fn dispatch_command(&mut self, id: &str) {
        if matches!(
            id,
            "edit.paste"
                | "ps.edit.paste"
                | "ps.edit.paste_special.paste_in_place"
                | "ps.edit.paste_special.paste_into"
                | "ps.edit.paste_special.paste_outside"
                | "ps.edit.paste_special.paste_without_formatting"
                | "file.new_clipboard"
        ) {
            self.sync_clipboard_to_macos();
            self.pull_macos_clipboard_if_changed();
        }
        let (out, hints) = self.session.execute_command(id);
        self.sync_clipboard_to_macos();
        if id == "file.new_clipboard" {
            let b = self.main_canvas.bounds();
            let vp = Vec2::new(b.size.width as f32, b.size.height as f32);
            let idx = self.session.active_tab;
            if let Some(tab) = self.session.tabs.get(idx) {
                if tab.doc.width as f32 > vp.x - 48.0 || tab.doc.height as f32 > vp.y - 48.0 {
                    self.session.fit_tab_to_viewport(idx, vp);
                }
            }
        }
        self.handle_command_outcome(out, hints);
    }

    pub fn open_new_document_window(&mut self) {
        if let Some(old) = self.new_doc_panel.take() {
            old.panel.orderOut(None);
        }
        self.sync_clipboard_to_macos();
        self.pull_macos_clipboard_if_changed();
        let cb = self
            .session
            .clipboard
            .as_ref()
            .map(|c| russet_ui_core::ClipboardImageProbe {
                width: c.surface.width(),
                height: c.surface.height(),
                ppi: c.dpi as f64,
            })
            .or_else(probe_macos_clipboard);
        let default_name = self.session.next_untitled_name();
        let nd = build_native_new_doc_panel(self.mtm, &self.main_window, default_name, cb);
        let presets = self
            .session
            .new_doc_catalog
            .presets_for(nd.category, nd.clipboard_probe, "");
        nd.update_grid(presets);
        self.new_doc_panel = Some(nd);
    }

    pub fn new_doc_select_category(&mut self, cat: NewDocCategory) {
        if let Some(nd) = self.new_doc_panel.as_mut() {
            nd.category = cat;
            let q = nd.filter_field.stringValue().to_string();
            let presets =
                self.session
                    .new_doc_catalog
                    .presets_for(nd.category, nd.clipboard_probe, &q);
            nd.update_grid(presets);
        }
    }

    pub fn new_doc_refresh_grid(&mut self) {
        if let Some(nd) = self.new_doc_panel.as_ref() {
            let q = nd.filter_field.stringValue().to_string();
            let presets =
                self.session
                    .new_doc_catalog
                    .presets_for(nd.category, nd.clipboard_probe, &q);
            nd.update_grid(presets);
        }
    }

    pub fn new_doc_select_preset(&mut self, preset: &NewDocPreset) {
        if let Some(nd) = self.new_doc_panel.as_mut() {
            nd.draft.apply_preset(preset);
            nd.push_draft_to_controls();
            let q = nd.filter_field.stringValue().to_string();
            let presets =
                self.session
                    .new_doc_catalog
                    .presets_for(nd.category, nd.clipboard_probe, &q);
            nd.update_grid(presets);
        }
    }

    pub fn new_doc_set_unit(&mut self, unit: DimensionUnit) {
        if let Some(nd) = self.new_doc_panel.as_mut() {
            nd.pull_controls_to_draft();
            nd.draft.set_unit(unit);
            nd.push_draft_to_controls();
        }
    }

    pub fn new_doc_set_res_unit(&mut self, ru: ResolutionUnit) {
        if let Some(nd) = self.new_doc_panel.as_mut() {
            nd.pull_controls_to_draft();
            nd.draft.set_res_unit(ru);
            nd.push_draft_to_controls();
        }
    }

    pub fn new_doc_set_orientation(&mut self, landscape: bool) {
        if let Some(nd) = self.new_doc_panel.as_mut() {
            nd.pull_controls_to_draft();
            nd.draft.set_orientation(landscape);
            nd.push_draft_to_controls();
        }
    }

    pub fn new_doc_sync_draft_from_fields(&mut self) {
        if let Some(nd) = self.new_doc_panel.as_mut() {
            nd.pull_controls_to_draft();
        }
    }

    pub fn new_doc_custom_color_picked(&mut self) {
        if let Some(nd) = self.new_doc_panel.as_mut() {
            nd.pull_controls_to_draft();
            nd.draft.background = BackgroundChoice::Custom;
            nd.push_draft_to_controls();
        }
    }

    pub fn new_doc_toggle_advanced(&mut self) {
        if let Some(nd) = self.new_doc_panel.as_mut() {
            nd.draft.advanced_expanded = !nd.draft.advanced_expanded;
            nd.push_draft_to_controls();
        }
    }

    pub fn new_doc_save_preset(&mut self) {
        if let Some(nd) = self.new_doc_panel.as_mut() {
            nd.pull_controls_to_draft();
            let preset = nd.draft.to_custom_preset(&nd.draft.name, true);
            nd.draft.selected_preset_id = preset.id.clone();
            self.session.new_doc_catalog.save_custom(preset);
            nd.category = NewDocCategory::Saved;
            let presets = self.session.new_doc_catalog.presets_for(
                NewDocCategory::Saved,
                nd.clipboard_probe,
                "",
            );
            nd.update_grid(presets);
        }
    }

    pub fn new_doc_commit_create(&mut self) {
        let Some(mut nd) = self.new_doc_panel.take() else {
            return;
        };
        nd.pull_controls_to_draft();
        let draft = nd.draft.clone();
        nd.panel.orderOut(None);
        let idx = self.session.create_document_from_draft(&draft);
        let b = self.main_canvas.bounds();
        self.session.fit_tab_to_viewport(
            idx,
            russet_ui_core::Vec2::new(b.size.width as f32, b.size.height as f32),
        );
        self.sync_floating_windows();
        self.refresh_chrome();
        self.invalidate_all_canvases();
        self.main_window.makeKeyAndOrderFront(None);
        let _ = self.main_window.makeFirstResponder(Some(&self.main_canvas));
    }

    pub fn sync_active_dialog(&mut self) {
        if let Some(dlg) = self.session.active_dialog.as_ref() {
            if dlg.spec.kind == DialogKind::NewDocument {
                self.session.active_dialog = None;
                self.open_new_document_window();
                return;
            }
            let needs_rebuild = match self.active_dialog_panel.as_ref() {
                None => true,
                Some(existing) => {
                    existing.kind != dlg.spec.kind
                        || !existing.panel.isVisible()
                        || (dlg.spec.kind == DialogKind::Settings
                            && existing.settings_cat != dlg.settings_category)
                        || (dlg.spec.kind == DialogKind::KeyboardShortcuts
                            && (existing.shortcuts_query != dlg.text("search", "")
                                || existing.shortcuts_scope != dlg.choice("scope", 0)))
                        || (dlg.spec.kind == DialogKind::WelcomeTour
                            && (existing.tour_route != dlg.choice("tour_route", 0)
                                || existing.tour_step != dlg.choice("tour_step", 0)))
                        || (dlg.spec.kind == DialogKind::WorkflowFlowchart
                            && existing.flowchart_rev != self.session.flowchart_revision)
                        || (dlg.spec.kind == DialogKind::ScriptActionStudio
                            && existing.flowchart_rev != self.session.script_studio_revision)
                }
            };
            if needs_rebuild {
                let preserved_origin = self
                    .active_dialog_panel
                    .as_ref()
                    .filter(|old| old.kind == dlg.spec.kind)
                    .map(|old| old.panel.frame().origin);
                let was_editing_ai_prompt = self
                    .active_dialog_panel
                    .as_ref()
                    .and_then(|old| {
                        if old.kind == DialogKind::WorkflowFlowchart {
                            old.panel.firstResponder().map(|fr| {
                                old.flowchart_prompt_field.as_ref().is_some_and(|f| unsafe {
                                    let fr_ptr = std::ptr::from_ref(&*fr).cast::<()>();
                                    let f_ptr = std::ptr::from_ref(&**f).cast::<()>();
                                    let ed: Option<Retained<AnyObject>> =
                                        msg_send![&**f, currentEditor];
                                    ed.is_some_and(|e| {
                                        std::ptr::from_ref(&*e).cast::<()>() == fr_ptr
                                    }) || f_ptr == fr_ptr
                                })
                            })
                        } else {
                            None
                        }
                    })
                    .unwrap_or(false);
                if let Some(old) = self.active_dialog_panel.take() {
                    old.panel.ivars().is_closing.set(true);
                    old.panel.orderOut(None);
                }
                let panel = build_native_dialog_panel(
                    self.mtm,
                    &self.main_window,
                    &self.session,
                    dlg,
                    &self.target,
                    preserved_origin,
                );
                if was_editing_ai_prompt {
                    if let Some(ref field) = panel.flowchart_prompt_field {
                        let _ = panel.panel.makeFirstResponder(Some(field));
                        let utf16_len = field.stringValue().len();
                        unsafe {
                            let ed: Option<Retained<AnyObject>> =
                                msg_send![&**field, currentEditor];
                            if let Some(ed) = ed {
                                let range = objc2_foundation::NSRange::new(utf16_len, 0);
                                let _: () = msg_send![&*ed, setSelectedRange: range];
                            }
                        }
                    }
                }
                self.active_dialog_panel = Some(panel);
            } else if let Some(existing) = self.active_dialog_panel.as_ref() {
                refresh_dialog_canvases(existing);
                sync_all_dialog_value_labels(existing, dlg);
            }
        } else {
            self.close_active_dialog_panel();
        }
    }

    pub fn close_active_dialog_panel(&mut self) {
        if let Some(nd) = self.active_dialog_panel.take() {
            nd.panel.ivars().is_closing.set(true);
            nd.panel.orderOut(None);
        }
    }

    pub(super) fn on_dialog_control_changed(&mut self, ctrl_idx: usize, value: ControlValue) {
        let key = self
            .active_dialog_panel
            .as_ref()
            .and_then(|p| p.control_keys.get(ctrl_idx).cloned());
        let Some(key) = key else {
            return;
        };
        if let Some(nd) = self.active_dialog_panel.as_ref() {
            update_dialog_value_label(nd, &key, &value);
        }
        let hints = self.session.set_dialog_value(&key, value);
        if let (Some(nd), Some(dlg)) = (
            self.active_dialog_panel.as_ref(),
            self.session.active_dialog.as_ref(),
        ) {
            refresh_dialog_canvases(nd);
            sync_all_dialog_value_labels(nd, dlg);
        }
        self.apply_hints(hints);
    }

    pub fn apply_menu_bar_prefs(&mut self) {
        let app = NSApplication::sharedApplication(self.mtm);
        if self.session.menu_prefs.show_global_menu {
            app.setMainMenu(Some(&self.global_main_menu));
        } else {
            app.setMainMenu(Some(&self.minimal_main_menu));
        }
        self.in_app_menu_bar
            .setHidden(!self.session.menu_prefs.show_in_app_menu);
        self.layout_all();
    }

    /// Synchronizes floating `DocTab` entries with native child `RussetFloatingDocWindow`s
    /// (`NSWindow` children attached to `main_window` when visible, matching Photato).
    pub fn sync_floating_windows(&mut self) {
        let floating_uids: Vec<(u64, String)> = self
            .session
            .tabs
            .iter()
            .filter(|t| t.floating)
            .map(|t| (t.uid, t.display_title()))
            .collect();
        let active_uid = self
            .session
            .active_tab_ref()
            .filter(|t| t.floating)
            .map(|t| t.uid);

        let stale: Vec<u64> = self
            .floating_windows
            .keys()
            .copied()
            .filter(|uid| !floating_uids.iter().any(|(u, _)| u == uid))
            .collect();
        for uid in stale {
            self.floating_hidden_with_main.retain(|&u| u != uid);
            if let Some(entry) = self.floating_windows.remove(&uid) {
                entry.window.ivars().is_closing.set(true);
                if let Some(parent) = entry.window.parentWindow() {
                    parent.removeChildWindow(&entry.window);
                }
                entry.window.orderOut(None);
            }
        }

        let main_ready = self.main_window.isVisible()
            && !self.main_window.isMiniaturized()
            && !self.session.show_home_screen;
        if main_ready && !self.floating_hidden_with_main.is_empty() {
            let to_show = std::mem::take(&mut self.floating_hidden_with_main);
            for uid in to_show {
                if let Some(entry) = self.floating_windows.get(&uid) {
                    if !entry.window.isMiniaturized() {
                        if entry.window.parentWindow().is_none() {
                            unsafe {
                                self.main_window.addChildWindow_ordered(
                                    &entry.window,
                                    NSWindowOrderingMode::Above,
                                );
                            }
                        }
                        entry.window.orderFront(None);
                    }
                }
            }
        }

        for (i, (uid, title)) in floating_uids.into_iter().enumerate() {
            if let Some(entry) = self.floating_windows.get(&uid) {
                entry.window.setTitle(&NSString::from_str(&title));
                entry.canvas.setNeedsDisplay(true);
                if main_ready
                    && !entry.window.isMiniaturized()
                    && !self.floating_hidden_with_main.contains(&uid)
                {
                    if self.dragging_float_uid != Some(uid)
                        && entry.window.isVisible()
                        && entry.window.parentWindow().is_none()
                    {
                        unsafe {
                            self.main_window
                                .addChildWindow_ordered(&entry.window, NSWindowOrderingMode::Above);
                        }
                    }
                    if active_uid == Some(uid)
                        && self.active_dialog_panel.is_none()
                        && entry.window.isVisible()
                        && !entry.window.isKeyWindow()
                    {
                        entry.window.orderFront(None);
                    }
                }
                continue;
            }
            let pf = self.main_window.frame();
            let w = 840.0;
            let h = 600.0;
            let offset = (i as f64) * 26.0;
            let rect = if let Some(pt) = self.pending_float_origin.remove(&uid) {
                let vis = NSScreen::mainScreen(self.mtm)
                    .map(|s| s.visibleFrame())
                    .unwrap_or(NSRect::new(
                        NSPoint::new(0.0, 0.0),
                        NSSize::new(1440.0, 900.0),
                    ));
                let ox = (pt.x - w * 0.5).clamp(
                    vis.origin.x,
                    (vis.origin.x + vis.size.width - w).max(vis.origin.x),
                );
                let oy = (pt.y - h + 14.0).clamp(
                    vis.origin.y,
                    (vis.origin.y + vis.size.height - h).max(vis.origin.y),
                );
                NSRect::new(NSPoint::new(ox, oy), NSSize::new(w, h))
            } else {
                NSRect::new(
                    NSPoint::new(pf.origin.x + 110.0 + offset, pf.origin.y + 90.0 - offset),
                    NSSize::new(w, h),
                )
            };
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Resizable
                | NSWindowStyleMask::Miniaturizable;
            let this =
                self.mtm
                    .alloc::<RussetFloatingDocWindow>()
                    .set_ivars(FloatingDocWindowIvars {
                        tab_uid: uid,
                        is_closing: Cell::new(false),
                        last_frame: Cell::new(rect),
                    });
            let win: Retained<RussetFloatingDocWindow> = unsafe {
                msg_send![
                    super(this),
                    initWithContentRect: rect,
                    styleMask: style,
                    backing: NSBackingStoreType::Buffered,
                    defer: false
                ]
            };
            win.setTitle(&NSString::from_str(&title));
            win.setMinSize(NSSize::new(160.0, 120.0));
            win.setBackgroundColor(Some(&rgba8_to_nscolor(SpectrumDark::CANVAS_BG)));
            if let Some(dark) = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) } {
                win.setAppearance(Some(&dark));
            }
            unsafe {
                win.setReleasedWhenClosed(false);
            }
            let sb = 14.0;
            let float_root = new_flipped_view(
                self.mtm,
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h)),
            );
            float_root.setWantsLayer(true);
            let canvas = RussetCanvasView::new(
                self.mtm,
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - sb, h - sb)),
                uid,
            );
            canvas.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            let v_scroller = make_canvas_scroller(
                self.mtm,
                NSRect::new(NSPoint::new(w - sb, 0.0), NSSize::new(sb, h - sb)),
                uid,
                true,
                &self.target,
            );
            v_scroller.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewMinXMargin
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            let h_scroller = make_canvas_scroller(
                self.mtm,
                NSRect::new(NSPoint::new(0.0, h - sb), NSSize::new(w - sb, sb)),
                uid,
                false,
                &self.target,
            );
            h_scroller.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewMinYMargin,
            );
            let corner = make_bg_box(
                self.mtm,
                NSRect::new(NSPoint::new(w - sb, h - sb), NSSize::new(sb, sb)),
                SpectrumDark::TAB,
            );
            corner.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewMinXMargin
                    | NSAutoresizingMaskOptions::ViewMinYMargin,
            );
            float_root.addSubview(&canvas);
            float_root.addSubview(&v_scroller);
            float_root.addSubview(&h_scroller);
            float_root.addSubview(&corner);
            win.setContentView(Some(&float_root));
            if main_ready {
                if self.dragging_float_uid != Some(uid) {
                    unsafe {
                        self.main_window
                            .addChildWindow_ordered(&win, NSWindowOrderingMode::Above);
                    }
                }
                win.makeKeyAndOrderFront(None);
                let _ = win.makeFirstResponder(Some(&canvas));
            } else if !self.floating_hidden_with_main.contains(&uid) {
                self.floating_hidden_with_main.push(uid);
            }
            win.ivars().last_frame.set(win.frame());
            self.floating_windows.insert(
                uid,
                FloatingWindowEntry {
                    window: win,
                    canvas,
                    v_scroller,
                    h_scroller,
                },
            );
        }
    }

    pub(super) fn run_open_panel(&mut self, multi: bool) {
        let panel = NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(multi);
        let resp = panel.runModal();
        if resp == NSModalResponseOK {
            let urls = panel.URLs();
            let mut paths = Vec::new();
            for i in 0..urls.count() {
                let url = urls.objectAtIndex(i);
                if let Some(p) = url.path() {
                    paths.push(PathBuf::from(p.to_string()));
                }
            }
            let b = self.main_canvas.bounds();
            let vp = Vec2::new(b.size.width as f32, b.size.height as f32);
            for p in paths {
                if is_extendscript_path(&p) {
                    let hints = self.session.run_extendscript_file(&p);
                    self.apply_hints(hints);
                    continue;
                }
                match self.session.open_file(&p) {
                    Ok(idx) => {
                        if let Some(tab) = self.session.tabs.get(idx) {
                            if tab.doc.width as f32 > vp.x - 48.0
                                || tab.doc.height as f32 > vp.y - 48.0
                            {
                                self.session.fit_tab_to_viewport(idx, vp);
                            }
                        }
                    }
                    Err(e) => {
                        self.session.status_message = format!("Open failed: {e}");
                    }
                }
            }
            self.sync_floating_windows();
            self.refresh_chrome();
            self.invalidate_all_canvases();
        }
    }

    pub(super) fn run_load_atn_panel(&mut self) {
        let panel = NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(true);
        panel.setMessage(Some(&NSString::from_str(
            "Select Photoshop Action (.atn) file(s) to load",
        )));
        let resp = panel.runModal();
        if resp == NSModalResponseOK {
            let urls = panel.URLs();
            for i in 0..urls.count() {
                let url = urls.objectAtIndex(i);
                if let Some(p) = url.path() {
                    let hints = self
                        .session
                        .actions_load_atn_file(&PathBuf::from(p.to_string()));
                    self.apply_hints(hints);
                }
            }
            self.mid_dock_tab = 2;
            self.dock_mid_seg.setSelectedSegment(2);
            self.rebuild_dock_body();
        }
    }

    pub(super) fn run_script_file_panel(&mut self) {
        let panel = NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(false);
        panel.setMessage(Some(&NSString::from_str(
            "Select a Photoshop ExtendScript (.jsx / .js) file to run",
        )));
        if panel.runModal() == NSModalResponseOK {
            let urls = panel.URLs();
            if urls.count() > 0 {
                if let Some(p) = urls.objectAtIndex(0).path() {
                    let hints = self
                        .session
                        .run_extendscript_file(&PathBuf::from(p.to_string()));
                    self.apply_hints(hints);
                }
            }
        }
    }

    pub(super) fn run_plugin_file_panel(&mut self) {
        let panel = NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(true);
        panel.setAllowsMultipleSelection(false);
        panel.setMessage(Some(&NSString::from_str(
            "Select an Adobe .8bf / .plugin filter, UXP plugin folder, or .jsx script",
        )));
        if panel.runModal() == NSModalResponseOK {
            let urls = panel.URLs();
            if urls.count() > 0 {
                if let Some(p) = urls.objectAtIndex(0).path() {
                    let hints = self
                        .session
                        .load_and_run_plugin_file(&PathBuf::from(p.to_string()));
                    self.apply_hints(hints);
                }
            }
        }
    }

    pub(super) fn run_save_panel(&mut self, suggested_name: &str) {
        self.run_save_panel_inner(suggested_name, None);
    }

    pub(super) fn run_save_panel_inner(
        &mut self,
        suggested_name: &str,
        export_req: Option<PendingExportRequest>,
    ) {
        let panel = NSSavePanel::savePanel(self.mtm);
        panel.setCanCreateDirectories(true);
        panel.setExtensionHidden(false);
        panel.setNameFieldStringValue(&NSString::from_str(suggested_name));

        // Native macOS Format selector accessory view so Save As / Export As can freely switch
        // between PNG, JPEG, PSD, PSB, TIFF, WebP, PDF, OpenEXR, GIF, BMP, TGA, Photato, Russet.
        let initial_ext = std::path::Path::new(suggested_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png")
            .to_ascii_lowercase();
        let initial_idx = SAVE_FORMAT_CHOICES
            .iter()
            .position(|(_, ext)| *ext == initial_ext || (*ext == "jpg" && initial_ext == "jpeg"))
            .unwrap_or(0);

        let accessory = NSView::initWithFrame(
            self.mtm.alloc::<NSView>(),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(340.0, 38.0)),
        );
        let lbl = make_label(
            self.mtm,
            "Format:",
            NSRect::new(NSPoint::new(8.0, 10.0), NSSize::new(62.0, 18.0)),
            12.5,
            false,
        );
        accessory.addSubview(&lbl);

        let popup = NSPopUpButton::initWithFrame_pullsDown(
            self.mtm.alloc::<NSPopUpButton>(),
            NSRect::new(NSPoint::new(72.0, 6.0), NSSize::new(258.0, 26.0)),
            false,
        );
        for (title, _) in SAVE_FORMAT_CHOICES {
            popup.addItemWithTitle(&NSString::from_str(title));
        }
        popup.selectItemAtIndex(initial_idx as isize);
        let fmt_target = RussetSaveFormatTarget::new(self.mtm, panel.clone(), popup.clone());
        unsafe {
            popup.setTarget(Some(&fmt_target));
            popup.setAction(Some(sel!(formatChanged:)));
        }
        accessory.addSubview(&popup);
        panel.setAccessoryView(Some(&accessory));

        let resp = panel.runModal();
        let chosen_idx =
            (popup.indexOfSelectedItem().max(0) as usize).min(SAVE_FORMAT_CHOICES.len() - 1);
        let chosen_ext = SAVE_FORMAT_CHOICES[chosen_idx].1;
        drop(fmt_target);

        if resp == NSModalResponseOK {
            if let Some(url) = panel.URL() {
                if let Some(p) = url.path() {
                    let mut path = PathBuf::from(p.to_string());
                    // Ensure the chosen format extension is applied if the user didn't type one
                    if path.extension().is_none() {
                        path.set_extension(chosen_ext);
                    }
                    let res = if let Some(req) = export_req {
                        self.session.export_active_with_request(&path, &req)
                    } else {
                        self.session.save_active_to(&path)
                    };
                    if let Err(e) = res {
                        self.session.status_message = format!("Save failed: {e}");
                    }
                    self.refresh_chrome();
                }
            }
        }
    }

    /// Hit-tests `screen_pt` (global macOS screen coordinates) against all OTHER visible
    /// Russet document canvases (floating windows and the main docked canvas) for cross-document
    /// Move Tool drag-and-drop compositing.
    pub fn hit_test_other_document_canvas(
        &self,
        src_tab: usize,
        screen_pt: NSPoint,
    ) -> Option<(usize, Point2, u64)> {
        let src_is_floating = self.session.tabs.get(src_tab).is_some_and(|t| t.floating);
        let src_uid = self.session.tabs.get(src_tab).map(|t| t.uid).unwrap_or(0);
        let src_win_num = if src_is_floating {
            self.floating_windows
                .get(&src_uid)
                .map(|e| e.window.windowNumber())
                .unwrap_or(-1)
        } else {
            self.main_window.windowNumber()
        };
        // Query macOS's exact z-ordered frontmost window under `screen_pt`.
        // If the cursor is still over the source document's own window (even when floating above
        // `main_window` or another floating image!), this is a normal in-document move — NEVER
        // misfire a cross-document drop onto a window buried behind it!
        let top_win_num =
            NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(screen_pt, 0, self.mtm);
        if top_win_num == src_win_num {
            return None;
        }
        // 1. Check floating document windows (matching the actual frontmost window under cursor)
        for (&uid, entry) in &self.floating_windows {
            if uid == src_uid || !entry.window.isVisible() || entry.window.isMiniaturized() {
                continue;
            }
            if top_win_num > 0 && entry.window.windowNumber() != top_win_num {
                continue;
            }
            let Some(dst_tab) = self.resolve_tab_index(uid) else {
                continue;
            };
            if dst_tab == src_tab {
                continue;
            }
            let win_pt = entry.window.convertPointFromScreen(screen_pt);
            let local_pt = entry.canvas.convertPoint_fromView(win_pt, None);
            let b = entry.canvas.bounds();
            if local_pt.x >= 0.0
                && local_pt.y >= 0.0
                && local_pt.x <= b.size.width
                && local_pt.y <= b.size.height
            {
                let vp = Vec2::new(b.size.width as f32, b.size.height as f32);
                if let Some(c_pt) = self.session.to_canvas_point(
                    dst_tab,
                    Point2::new(local_pt.x as f32, local_pt.y as f32),
                    vp,
                ) {
                    return Some((dst_tab, c_pt, uid));
                }
            }
        }
        // 2. Check the main workspace's docked canvas ONLY if main_window is the frontmost window
        // under `screen_pt` (not occluded by the source floating window or another floating window).
        if self.main_window.isVisible()
            && !self.main_window.isMiniaturized()
            && !self.session.show_home_screen
            && (top_win_num <= 0 || self.main_window.windowNumber() == top_win_num)
        {
            if let Some(dst_tab) = self.resolve_tab_index(0) {
                if dst_tab != src_tab {
                    let win_pt = self.main_window.convertPointFromScreen(screen_pt);
                    let local_pt = self.main_canvas.convertPoint_fromView(win_pt, None);
                    let b = self.main_canvas.bounds();
                    if local_pt.x >= 0.0
                        && local_pt.y >= 0.0
                        && local_pt.x <= b.size.width
                        && local_pt.y <= b.size.height
                    {
                        let vp = Vec2::new(b.size.width as f32, b.size.height as f32);
                        if let Some(c_pt) = self.session.to_canvas_point(
                            dst_tab,
                            Point2::new(local_pt.x as f32, local_pt.y as f32),
                            vp,
                        ) {
                            return Some((dst_tab, c_pt, 0));
                        }
                    }
                }
            }
        }
        None
    }

    pub fn focus_document_window(&self, uid: u64) {
        if uid == 0 {
            self.main_window.makeKeyAndOrderFront(None);
            let _ = self.main_window.makeFirstResponder(Some(&self.main_canvas));
        } else {
            self.promote_floating_window_to_front(uid);
        }
    }
}

pub fn run_native_macos(engine: ComputeEngine, cfg: LaunchConfig) -> Result<(), String> {
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| "Native macOS AppKit shell must run on the main thread".to_string())?;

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

    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    if let Some(dark) = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) } {
        app.setAppearance(Some(&dark));
    }
    let icon_data = NSData::with_bytes(include_bytes!("../../assets/russet_icon_256.png"));
    if let Some(icon_img) = NSImage::initWithData(NSImage::alloc(), &icon_data) {
        unsafe {
            app.setApplicationIconImage(Some(&icon_img));
        }
    }

    // Show startup splash immediately before building the workspace & menus,
    // keep it visible until the app is ready, then smoothly fade it out.
    let startup_splash = if !cfg.no_splash && cfg.open_paths.is_empty() {
        let gpu_summary = format!("{} ({})", engine.kind().label(), engine.device_name());
        let splash = create_splash_panel(mtm, &gpu_summary);
        splash.orderFrontRegardless();
        splash.displayIfNeeded();
        app.activate();
        Some(splash)
    } else {
        None
    };

    let mut session = RussetSession::new(Arc::new(engine));
    session.script_host = Some(Arc::new(MacScriptHostCallbacks));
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
        if is_extendscript_path(p) {
            let _ = session.run_extendscript_file(p);
            if !session.status_message.is_empty() {
                eprintln!(
                    "[russet] ExtendScript ({}): {}",
                    p.display(),
                    session.status_message
                );
            }
        } else {
            let _ = session.open_file(p);
        }
    }

    let target: Retained<MacActionTarget> = {
        let this = mtm.alloc::<MacActionTarget>().set_ivars(ActionTargetIvars);
        unsafe { msg_send![super(this), init] }
    };

    // Build native NSMenu tree (all 718 PS 27.2.0 + Russet commands)
    let mut menu_id_by_tag: Vec<String> = Vec::new();
    let (global_main_menu, top_level_nsmenus, top_level_titles) =
        build_full_nsmenu_bar(mtm, &target, &mut menu_id_by_tag);
    let minimal_main_menu = build_minimal_nsmenu_bar(mtm, &target, &mut menu_id_by_tag);

    let (wx, wy, ww, wh) = compute_initial_window_frame(mtm, &cfg, &session.menu_prefs);
    let rect = NSRect::new(NSPoint::new(wx, wy), NSSize::new(ww, wh));
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    let main_window_sub: Retained<RussetMainWindow> = {
        let this = mtm.alloc::<RussetMainWindow>().set_ivars(MainWindowIvars);
        unsafe {
            msg_send![
                super(this),
                initWithContentRect: rect,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        }
    };
    let main_window: Retained<NSWindow> = Retained::into_super(main_window_sub);
    main_window.setFrame_display(rect, true);
    main_window.setTitle(&NSString::from_str("Russet - Photato on Rust"));
    if let Some(dark) = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) } {
        main_window.setAppearance(Some(&dark));
    }
    main_window.setBackgroundColor(Some(&rgba8_to_nscolor(SpectrumDark::CANVAS_BG)));

    let root_view: Retained<RussetRootView> = {
        let this = mtm.alloc::<RussetRootView>().set_ivars(RootViewIvars);
        unsafe {
            msg_send![
                super(this),
                initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(ww, wh))
            ]
        }
    };
    root_view.setWantsLayer(true);

    // 1. In-app menu bar strip
    let in_app_menu_bar = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(ww, 24.0)),
    );
    in_app_menu_bar.addSubview(&make_bg_box(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(4000.0, 24.0)),
        SpectrumDark::TAB,
    ));
    {
        let mut mx = 8.0;
        for (idx, title) in top_level_titles.iter().enumerate() {
            let bw = (title.len() as f64 * 7.5 + 16.0).max(40.0);
            let b = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                NSRect::new(NSPoint::new(mx, 2.0), NSSize::new(bw, 20.0)),
            );
            b.setBordered(false);
            b.setTitle(&NSString::from_str(title));
            b.setFont(Some(&NSFont::systemFontOfSize(12.0)));
            b.setTag(idx as isize);
            unsafe {
                b.setTarget(Some(&*target));
                b.setAction(Some(sel!(inAppMenuButtonClicked:)));
            }
            in_app_menu_bar.addSubview(&b);
            mx += bw + 2.0;
        }
    }
    root_view.addSubview(&in_app_menu_bar);

    // 2. Tool Options bar
    let options_bar = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(0.0, 24.0), NSSize::new(ww, 36.0)),
    );
    options_bar.addSubview(&make_bg_box(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(4000.0, 36.0)),
        SpectrumDark::CHROME,
    ));

    let opt_home_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(8.0, 6.0), NSSize::new(26.0, 24.0)),
    );
    opt_home_btn.setBordered(false);
    opt_home_btn.setToolTip(Some(&NSString::from_str("Home Screen")));
    if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str("house"),
        None,
    ) {
        opt_home_btn.setImage(Some(&img));
    } else {
        opt_home_btn.setTitle(&NSString::from_str("⌂"));
    }
    unsafe {
        opt_home_btn.setTarget(Some(&*target));
        opt_home_btn.setAction(Some(sel!(homeClicked:)));
    }
    options_bar.addSubview(&opt_home_btn);

    let opt_tool_label = make_label(
        mtm,
        "Move Tool (V)",
        NSRect::new(NSPoint::new(40.0, 10.0), NSSize::new(150.0, 18.0)),
        12.0,
        true,
    );
    options_bar.addSubview(&opt_tool_label);

    let opt_size_label = make_label(
        mtm,
        "Size: 28 px",
        NSRect::new(NSPoint::new(196.0, 10.0), NSSize::new(84.0, 16.0)),
        11.0,
        false,
    );
    options_bar.addSubview(&opt_size_label);

    let opt_size_slider = NSSlider::initWithFrame(
        NSSlider::alloc(mtm),
        NSRect::new(NSPoint::new(280.0, 8.0), NSSize::new(110.0, 20.0)),
    );
    opt_size_slider.setMinValue(1.0);
    opt_size_slider.setMaxValue(300.0);
    opt_size_slider.setDoubleValue(session.brush.size as f64);
    opt_size_slider.setContinuous(true);
    unsafe {
        opt_size_slider.setTarget(Some(&*target));
        opt_size_slider.setAction(Some(sel!(optionsBrushSizeChanged:)));
    }
    options_bar.addSubview(&opt_size_slider);

    let opt_hard_label = make_label(
        mtm,
        "Hardness: 80%",
        NSRect::new(NSPoint::new(404.0, 10.0), NSSize::new(92.0, 16.0)),
        11.0,
        false,
    );
    options_bar.addSubview(&opt_hard_label);

    let opt_hard_slider = NSSlider::initWithFrame(
        NSSlider::alloc(mtm),
        NSRect::new(NSPoint::new(498.0, 8.0), NSSize::new(96.0, 20.0)),
    );
    opt_hard_slider.setMinValue(0.0);
    opt_hard_slider.setMaxValue(100.0);
    opt_hard_slider.setDoubleValue((session.brush.hardness * 100.0) as f64);
    opt_hard_slider.setContinuous(true);
    unsafe {
        opt_hard_slider.setTarget(Some(&*target));
        opt_hard_slider.setAction(Some(sel!(optionsHardnessChanged:)));
    }
    options_bar.addSubview(&opt_hard_slider);

    let opt_op_label = make_label(
        mtm,
        "Opacity: 100%",
        NSRect::new(NSPoint::new(608.0, 10.0), NSSize::new(90.0, 16.0)),
        11.0,
        false,
    );
    options_bar.addSubview(&opt_op_label);

    let opt_op_slider = NSSlider::initWithFrame(
        NSSlider::alloc(mtm),
        NSRect::new(NSPoint::new(700.0, 8.0), NSSize::new(96.0, 20.0)),
    );
    opt_op_slider.setMinValue(1.0);
    opt_op_slider.setMaxValue(100.0);
    opt_op_slider.setDoubleValue((session.brush.opacity * 100.0) as f64);
    opt_op_slider.setContinuous(true);
    unsafe {
        opt_op_slider.setTarget(Some(&*target));
        opt_op_slider.setAction(Some(sel!(optionsOpacityChanged:)));
    }
    options_bar.addSubview(&opt_op_slider);

    // Context-sensitive Selection controls (New / Add / Sub / Int + Feather + Tolerance)
    let opt_sel_combine = NSSegmentedControl::initWithFrame(
        NSSegmentedControl::alloc(mtm),
        NSRect::new(NSPoint::new(196.0, 6.0), NSSize::new(196.0, 24.0)),
    );
    opt_sel_combine.setSegmentCount(4);
    opt_sel_combine.setLabel_forSegment(&NSString::from_str("New"), 0);
    opt_sel_combine.setLabel_forSegment(&NSString::from_str("Add"), 1);
    opt_sel_combine.setLabel_forSegment(&NSString::from_str("Sub"), 2);
    opt_sel_combine.setLabel_forSegment(&NSString::from_str("Int"), 3);
    opt_sel_combine.setSelectedSegment(0);
    unsafe {
        opt_sel_combine.setTarget(Some(&*target));
        opt_sel_combine.setAction(Some(sel!(optionsSelCombineChanged:)));
    }
    opt_sel_combine.setHidden(true);
    options_bar.addSubview(&opt_sel_combine);

    let opt_feather_label = make_label(
        mtm,
        "Feather: 0 px",
        NSRect::new(NSPoint::new(404.0, 10.0), NSSize::new(88.0, 16.0)),
        11.0,
        false,
    );
    opt_feather_label.setHidden(true);
    options_bar.addSubview(&opt_feather_label);

    let opt_feather_slider = NSSlider::initWithFrame(
        NSSlider::alloc(mtm),
        NSRect::new(NSPoint::new(494.0, 8.0), NSSize::new(96.0, 20.0)),
    );
    opt_feather_slider.setMinValue(0.0);
    opt_feather_slider.setMaxValue(100.0);
    opt_feather_slider.setDoubleValue(0.0);
    opt_feather_slider.setContinuous(true);
    unsafe {
        opt_feather_slider.setTarget(Some(&*target));
        opt_feather_slider.setAction(Some(sel!(optionsFeatherChanged:)));
    }
    opt_feather_slider.setHidden(true);
    options_bar.addSubview(&opt_feather_slider);

    let opt_tol_label = make_label(
        mtm,
        "Tolerance: 32",
        NSRect::new(NSPoint::new(604.0, 10.0), NSSize::new(92.0, 16.0)),
        11.0,
        false,
    );
    opt_tol_label.setHidden(true);
    options_bar.addSubview(&opt_tol_label);

    let opt_tol_slider = NSSlider::initWithFrame(
        NSSlider::alloc(mtm),
        NSRect::new(NSPoint::new(698.0, 8.0), NSSize::new(96.0, 20.0)),
    );
    opt_tol_slider.setMinValue(0.0);
    opt_tol_slider.setMaxValue(255.0);
    opt_tol_slider.setDoubleValue(32.0);
    opt_tol_slider.setContinuous(true);
    unsafe {
        opt_tol_slider.setTarget(Some(&*target));
        opt_tol_slider.setAction(Some(sel!(optionsToleranceChanged:)));
    }
    opt_tol_slider.setHidden(true);
    options_bar.addSubview(&opt_tol_slider);

    // Context-sensitive Gradient styles (Linear / Radial / Angle / Reflected / Diamond)
    let opt_grad_style = NSSegmentedControl::initWithFrame(
        NSSegmentedControl::alloc(mtm),
        NSRect::new(NSPoint::new(196.0, 6.0), NSSize::new(340.0, 24.0)),
    );
    opt_grad_style.setSegmentCount(5);
    opt_grad_style.setLabel_forSegment(&NSString::from_str("Linear"), 0);
    opt_grad_style.setLabel_forSegment(&NSString::from_str("Radial"), 1);
    opt_grad_style.setLabel_forSegment(&NSString::from_str("Angle"), 2);
    opt_grad_style.setLabel_forSegment(&NSString::from_str("Reflected"), 3);
    opt_grad_style.setLabel_forSegment(&NSString::from_str("Diamond"), 4);
    opt_grad_style.setSelectedSegment(0);
    unsafe {
        opt_grad_style.setTarget(Some(&*target));
        opt_grad_style.setAction(Some(sel!(optionsGradStyleChanged:)));
    }
    opt_grad_style.setHidden(true);
    options_bar.addSubview(&opt_grad_style);

    // Context-sensitive Navigation / General & Crop buttons
    let make_opt_btn = |title: &str, x: f64, w: f64, tag: isize| -> Retained<NSButton> {
        let b = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(x, 6.0), NSSize::new(w, 24.0)),
        );
        b.setBezelStyle(NSBezelStyle::Push);
        b.setTitle(&NSString::from_str(title));
        b.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        b.setTag(tag);
        unsafe {
            b.setTarget(Some(&*target));
            b.setAction(Some(sel!(optionsQuickCmdClicked:)));
        }
        b.setHidden(true);
        options_bar.addSubview(&b);
        b
    };
    let opt_fit_btn = make_opt_btn("Fit Screen (⌘0)", 196.0, 112.0, 1);
    let opt_actual_btn = make_opt_btn("100% (⌘1)", 314.0, 88.0, 2);
    let opt_rulers_btn = make_opt_btn("Rulers (⌘R)", 408.0, 92.0, 3);
    let opt_crop_ok_btn = make_opt_btn("✓ Apply Crop", 196.0, 108.0, 4);
    let opt_crop_cancel_btn = make_opt_btn("✕ Cancel", 310.0, 86.0, 5);

    let opt_extra_box = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1400.0, 35.0)),
    );
    options_bar.addSubview(&opt_extra_box);

    options_bar.addSubview(&make_bg_box(
        mtm,
        NSRect::new(NSPoint::new(0.0, 35.0), NSSize::new(4000.0, 1.0)),
        SpectrumDark::LINE,
    ));
    root_view.addSubview(&options_bar);

    // 3. Left Tool Rail (Adobe »/« toggle + 21 tool groups + FG/BG + Quick Mask + Screen Mode)
    let tool_rail = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(0.0, 60.0), NSSize::new(46.0, wh - 84.0)),
    );
    let rail_bg = make_bg_box(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(46.0, 2400.0)),
        SpectrumDark::CHROME,
    );
    tool_rail.addSubview(&rail_bg);

    let rail_col_toggle = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(3.0, 2.0), NSSize::new(40.0, 14.0)),
    );
    rail_col_toggle.setBordered(false);
    rail_col_toggle.setTitle(&NSString::from_str("»"));
    rail_col_toggle.setFont(Some(&NSFont::boldSystemFontOfSize(11.0)));
    rail_col_toggle.setToolTip(Some(&NSString::from_str(
        "Toggle Single / Double Column Toolbar",
    )));
    unsafe {
        rail_col_toggle.setTarget(Some(&*target));
        rail_col_toggle.setAction(Some(sel!(toggleRailColumns:)));
    }
    tool_rail.addSubview(&rail_col_toggle);

    let mut tool_buttons = Vec::new();
    for (gidx, group) in ActiveTool::GROUPS.iter().enumerate() {
        let ty = 18.0 + gidx as f64 * 27.0;
        let accent = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(3.0, ty), NSSize::new(40.0, 25.0)),
        );
        accent.setBoxType(NSBoxType::Custom);
        accent.setCornerRadius(4.0);
        accent.setFillColor(&rgba8_to_nscolor(SpectrumDark::SELECTED_WELL));
        accent.setBorderColor(&rgba8_to_nscolor(SpectrumDark::ACCENT));
        accent.setBorderWidth(1.5);
        accent.setHidden(true);
        tool_rail.addSubview(&accent);

        let btn: Retained<RussetToolButton> = {
            let this = mtm.alloc::<RussetToolButton>().set_ivars(ToolButtonIvars {
                group_idx: gidx,
                has_subtools: group.len() > 1,
                hovered: Cell::new(false),
                active: Cell::new(false),
            });
            unsafe {
                msg_send![
                    super(this),
                    initWithFrame: NSRect::new(NSPoint::new(5.0, ty + 1.0), NSSize::new(36.0, 23.0))
                ]
            }
        };
        btn.setBordered(false);
        btn.setTitle(&NSString::from_str(""));
        btn.setTag(gidx as isize);
        if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(group[0].sf_symbol()),
            None,
        ) {
            btn.setImage(Some(&img));
        }
        unsafe {
            btn.setTarget(Some(&*target));
            btn.setAction(Some(sel!(toolButtonClicked:)));
        }
        tool_rail.addSubview(&btn);
        tool_buttons.push((gidx, btn, accent));
    }

    let sw_y = 18.0 + ActiveTool::GROUPS.len() as f64 * 27.0 + 8.0;
    let bg_well = NSColorWell::initWithFrame(
        NSColorWell::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
    );
    bg_well.setColor(&rgb8_to_nscolor(session.bg_color));
    bg_well.setHidden(true);
    unsafe {
        bg_well.setTarget(Some(&*target));
        bg_well.setAction(Some(sel!(bgColorChanged:)));
    }
    tool_rail.addSubview(&bg_well);

    let fg_well = NSColorWell::initWithFrame(
        NSColorWell::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
    );
    fg_well.setColor(&rgb8_to_nscolor(session.fg_color));
    fg_well.setHidden(true);
    unsafe {
        fg_well.setTarget(Some(&*target));
        fg_well.setAction(Some(sel!(fgColorChanged:)));
    }
    tool_rail.addSubview(&fg_well);

    let make_swatch_box = |frame: NSRect, rgb: [u8; 3]| -> Retained<NSBox> {
        let bx = NSBox::initWithFrame(NSBox::alloc(mtm), frame);
        bx.setBoxType(NSBoxType::Custom);
        bx.setCornerRadius(1.5);
        bx.setBorderWidth(1.5);
        bx.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.78, 0.80, 0.84, 0.95,
        ));
        bx.setFillColor(&rgb8_to_nscolor(rgb));
        bx
    };
    let bg_rect = NSRect::new(NSPoint::new(18.0, sw_y + 11.0), NSSize::new(20.0, 20.0));
    let fg_rect = NSRect::new(NSPoint::new(8.0, sw_y + 1.0), NSSize::new(20.0, 20.0));
    let bg_swatch_box = make_swatch_box(bg_rect, session.bg_color);
    tool_rail.addSubview(&bg_swatch_box);
    let bg_swatch_btn = NSButton::initWithFrame(NSButton::alloc(mtm), bg_rect);
    bg_swatch_btn.setBordered(false);
    bg_swatch_btn.setTransparent(true);
    bg_swatch_btn.setTitle(&NSString::from_str(""));
    bg_swatch_btn.setToolTip(Some(&NSString::from_str("Set Background Color")));
    unsafe {
        bg_swatch_btn.setTarget(Some(&*target));
        bg_swatch_btn.setAction(Some(sel!(bgSwatchClicked:)));
    }
    tool_rail.addSubview(&bg_swatch_btn);

    let fg_swatch_box = make_swatch_box(fg_rect, session.fg_color);
    tool_rail.addSubview(&fg_swatch_box);
    let fg_swatch_btn = NSButton::initWithFrame(NSButton::alloc(mtm), fg_rect);
    fg_swatch_btn.setBordered(false);
    fg_swatch_btn.setTransparent(true);
    fg_swatch_btn.setTitle(&NSString::from_str(""));
    fg_swatch_btn.setToolTip(Some(&NSString::from_str("Set Foreground Color")));
    unsafe {
        fg_swatch_btn.setTarget(Some(&*target));
        fg_swatch_btn.setAction(Some(sel!(fgSwatchClicked:)));
    }
    tool_rail.addSubview(&fg_swatch_btn);

    let swap_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(4.0, sw_y + 38.0), NSSize::new(18.0, 16.0)),
    );
    swap_btn.setBordered(false);
    swap_btn.setTitle(&NSString::from_str("⇄"));
    swap_btn.setFont(Some(&NSFont::systemFontOfSize(10.0)));
    swap_btn.setToolTip(Some(&NSString::from_str(
        "Swap Foreground and Background Colors (X)",
    )));
    unsafe {
        swap_btn.setTarget(Some(&*target));
        swap_btn.setAction(Some(sel!(swapColorsClicked:)));
    }
    tool_rail.addSubview(&swap_btn);

    let def_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(24.0, sw_y + 38.0), NSSize::new(18.0, 16.0)),
    );
    def_btn.setBordered(false);
    def_btn.setTitle(&NSString::from_str("D"));
    def_btn.setFont(Some(&NSFont::systemFontOfSize(10.0)));
    def_btn.setToolTip(Some(&NSString::from_str(
        "Default Foreground and Background Colors (D)",
    )));
    unsafe {
        def_btn.setTarget(Some(&*target));
        def_btn.setAction(Some(sel!(resetColorsClicked:)));
    }
    tool_rail.addSubview(&def_btn);

    let quick_mask_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(4.0, sw_y + 58.0), NSSize::new(38.0, 20.0)),
    );
    quick_mask_btn.setBordered(false);
    quick_mask_btn.setTitle(&NSString::from_str("Q"));
    quick_mask_btn.setFont(Some(&NSFont::boldSystemFontOfSize(10.5)));
    if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str("circle.dashed.inset.filled"),
        None,
    ) {
        quick_mask_btn.setImage(Some(&img));
        quick_mask_btn.setTitle(&NSString::from_str(""));
    }
    unsafe {
        quick_mask_btn.setTarget(Some(&*target));
        quick_mask_btn.setAction(Some(sel!(toggleQuickMask:)));
    }
    tool_rail.addSubview(&quick_mask_btn);

    let screen_mode_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(4.0, sw_y + 80.0), NSSize::new(38.0, 20.0)),
    );
    screen_mode_btn.setBordered(false);
    screen_mode_btn.setTitle(&NSString::from_str("F"));
    screen_mode_btn.setFont(Some(&NSFont::boldSystemFontOfSize(10.5)));
    if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str("macwindow"),
        None,
    ) {
        screen_mode_btn.setImage(Some(&img));
        screen_mode_btn.setTitle(&NSString::from_str(""));
    }
    unsafe {
        screen_mode_btn.setTarget(Some(&*target));
        screen_mode_btn.setAction(Some(sel!(cycleScreenMode:)));
    }
    tool_rail.addSubview(&screen_mode_btn);
    root_view.addSubview(&tool_rail);

    // 4. Document Tab Bar + Blue Redock Drop Highlight Overlay
    let tab_bar = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(46.0, 60.0), NSSize::new(ww - 316.0, 28.0)),
    );
    root_view.addSubview(&tab_bar);

    let dock_drop_bar = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(46.0, 60.0), NSSize::new(ww - 316.0, 28.0)),
    );
    dock_drop_bar.setBoxType(NSBoxType::Custom);
    dock_drop_bar.setCornerRadius(2.0);
    dock_drop_bar.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.15, 0.50, 0.95, 0.28,
    ));
    dock_drop_bar.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.22, 0.62, 1.0, 0.98,
    ));
    dock_drop_bar.setBorderWidth(2.5);
    dock_drop_bar.setHidden(true);
    root_view.addSubview(&dock_drop_bar);

    // 5. Main Native Canvas View + Calibrated Horizontal & Vertical NSScrollers
    let sb = 14.0;
    let main_canvas = RussetCanvasView::new(
        mtm,
        NSRect::new(
            NSPoint::new(46.0, 88.0),
            NSSize::new(ww - 316.0 - sb, wh - 112.0 - sb),
        ),
        0,
    );
    root_view.addSubview(&main_canvas);
    let main_v_scroller = make_canvas_scroller(
        mtm,
        NSRect::new(
            NSPoint::new(ww - 270.0 - sb, 88.0),
            NSSize::new(sb, wh - 112.0 - sb),
        ),
        0,
        true,
        &target,
    );
    root_view.addSubview(&main_v_scroller);
    let main_h_scroller = make_canvas_scroller(
        mtm,
        NSRect::new(
            NSPoint::new(46.0, wh - 24.0 - sb),
            NSSize::new(ww - 316.0 - sb, sb),
        ),
        0,
        false,
        &target,
    );
    root_view.addSubview(&main_h_scroller);
    let main_scroll_corner = make_bg_box(
        mtm,
        NSRect::new(
            NSPoint::new(ww - 270.0 - sb, wh - 24.0 - sb),
            NSSize::new(sb, sb),
        ),
        SpectrumDark::TAB,
    );
    root_view.addSubview(&main_scroll_corner);

    // 5a-bis. Floating Contextual Task Bar (Photoshop 27.2.0 / Photato)
    let ctx_task_bar = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(160.0, wh - 90.0), NSSize::new(420.0, 34.0)),
    );
    ctx_task_bar.setHidden(true);
    root_view.addSubview(&ctx_task_bar);

    // 5b. Collapsible Bottom Timeline Dock (toggled by Window > Timeline)
    let timeline_dock = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(46.0, wh - 24.0), NSSize::new(ww - 322.0, 0.0)),
    );
    timeline_dock.setHidden(true);
    root_view.addSubview(&timeline_dock);

    // 6. Right 3-Pane Stacked Dock Inspector (Color/Swatches/Gradients/Info | Props/Adjust/Actions/History | Layers/Chans/Paths)
    let dock_container = new_flipped_view(
        mtm,
        NSRect::new(
            NSPoint::new(ww - 276.0, 60.0),
            NSSize::new(276.0, wh - 84.0),
        ),
    );
    dock_container.addSubview(&make_bg_box(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(276.0, 2400.0)),
        SpectrumDark::PANEL,
    ));

    let dock_top_seg = NSSegmentedControl::initWithFrame(
        NSSegmentedControl::alloc(mtm),
        NSRect::new(NSPoint::new(7.0, 4.0), NSSize::new(262.0, 22.0)),
    );
    dock_top_seg.setSegmentCount(4);
    dock_top_seg.setLabel_forSegment(&NSString::from_str("Color"), 0);
    dock_top_seg.setLabel_forSegment(&NSString::from_str("Swatch"), 1);
    dock_top_seg.setLabel_forSegment(&NSString::from_str("Grad"), 2);
    dock_top_seg.setLabel_forSegment(&NSString::from_str("Info"), 3);
    dock_top_seg.setSelectedSegment(0);
    unsafe {
        dock_top_seg.setTarget(Some(&*target));
        dock_top_seg.setAction(Some(sel!(dockTopSegChanged:)));
    }
    dock_container.addSubview(&dock_top_seg);

    let dock_top_body = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(0.0, 28.0), NSSize::new(276.0, 180.0)),
    );
    dock_container.addSubview(&dock_top_body);

    let dock_mid_seg = NSSegmentedControl::initWithFrame(
        NSSegmentedControl::alloc(mtm),
        NSRect::new(NSPoint::new(7.0, 214.0), NSSize::new(262.0, 22.0)),
    );
    dock_mid_seg.setSegmentCount(4);
    dock_mid_seg.setLabel_forSegment(&NSString::from_str("Props"), 0);
    dock_mid_seg.setLabel_forSegment(&NSString::from_str("Adjust"), 1);
    dock_mid_seg.setLabel_forSegment(&NSString::from_str("Actions"), 2);
    dock_mid_seg.setLabel_forSegment(&NSString::from_str("History"), 3);
    dock_mid_seg.setSelectedSegment(0);
    unsafe {
        dock_mid_seg.setTarget(Some(&*target));
        dock_mid_seg.setAction(Some(sel!(dockMidSegChanged:)));
    }
    dock_container.addSubview(&dock_mid_seg);

    let dock_mid_body = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(0.0, 238.0), NSSize::new(276.0, 180.0)),
    );
    dock_container.addSubview(&dock_mid_body);

    let dock_bot_seg = NSSegmentedControl::initWithFrame(
        NSSegmentedControl::alloc(mtm),
        NSRect::new(NSPoint::new(7.0, 424.0), NSSize::new(262.0, 22.0)),
    );
    dock_bot_seg.setSegmentCount(3);
    dock_bot_seg.setLabel_forSegment(&NSString::from_str("Layers"), 0);
    dock_bot_seg.setLabel_forSegment(&NSString::from_str("Channels"), 1);
    dock_bot_seg.setLabel_forSegment(&NSString::from_str("Paths"), 2);
    dock_bot_seg.setSelectedSegment(0);
    unsafe {
        dock_bot_seg.setTarget(Some(&*target));
        dock_bot_seg.setAction(Some(sel!(dockBotSegChanged:)));
    }
    dock_container.addSubview(&dock_bot_seg);

    let dock_bot_body = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(0.0, 448.0), NSSize::new(276.0, 280.0)),
    );
    dock_container.addSubview(&dock_bot_body);
    root_view.addSubview(&dock_container);

    // 7. Bottom Status Bar
    let status_bar = new_flipped_view(
        mtm,
        NSRect::new(NSPoint::new(0.0, wh - 24.0), NSSize::new(ww, 24.0)),
    );
    status_bar.addSubview(&make_bg_box(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(4000.0, 24.0)),
        SpectrumDark::TAB,
    ));
    let status_label = make_label(
        mtm,
        "Russet Ready",
        NSRect::new(NSPoint::new(10.0, 4.0), NSSize::new(ww - 20.0, 16.0)),
        11.0,
        false,
    );
    status_bar.addSubview(&status_label);
    root_view.addSubview(&status_bar);

    // Photoshop 2026 Home Screen overlay (visible on initial launch & whenever no documents are open)
    let home_view = create_home_view(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(ww, wh)),
    );
    root_view.addSubview(&home_view);

    main_window.setContentView(Some(&root_view));

    let app_delegate: Retained<RussetAppDelegate> = {
        let this = mtm.alloc::<RussetAppDelegate>().set_ivars(AppDelegateIvars);
        unsafe { msg_send![super(this), init] }
    };
    app.setDelegate(Some(ProtocolObject::from_ref(&*app_delegate)));

    let ants_timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            1.0 / 50.0,
            &target,
            sel!(antsTick:),
            None,
            true,
        )
    };
    unsafe {
        let nc = NSNotificationCenter::defaultCenter();
        nc.addObserver_selector_name_object(
            &target,
            sel!(windowDidDeminiaturizeNotification:),
            Some(NSWindowDidDeminiaturizeNotification),
            None,
        );
        nc.addObserver_selector_name_object(
            &target,
            sel!(windowDidMoveNotification:),
            Some(NSWindowDidMoveNotification),
            None,
        );
        nc.addObserver_selector_name_object(
            &target,
            sel!(windowDidResizeNotification:),
            Some(NSWindowDidResizeNotification),
            None,
        );
    }

    let state = MacAppState {
        mtm,
        session,
        target,
        main_window: main_window.clone(),
        root_view,
        in_app_menu_bar,
        options_bar,
        tool_rail,
        tab_bar,
        dock_drop_bar,
        main_canvas: main_canvas.clone(),
        main_v_scroller,
        main_h_scroller,
        main_scroll_corner,
        ctx_task_bar,
        ctx_bar_cmds: Vec::new(),
        dock_container,
        dock_top_seg,
        dock_top_body,
        dock_mid_seg,
        dock_mid_body,
        dock_bot_seg,
        dock_bot_body,
        timeline_dock,
        opt_extra_box,
        prop_keys: Vec::new(),
        status_bar,
        status_label,
        tool_buttons,
        rail_bg,
        rail_col_toggle,
        fg_well,
        bg_well,
        fg_swatch_box,
        bg_swatch_box,
        fg_swatch_btn,
        bg_swatch_btn,
        swap_btn,
        def_btn,
        quick_mask_btn,
        screen_mode_btn,
        opt_size_slider,
        opt_size_label,
        opt_hard_slider,
        opt_hard_label,
        opt_op_slider,
        opt_op_label,
        opt_tool_label,
        opt_sel_combine,
        opt_feather_label,
        opt_feather_slider,
        opt_tol_label,
        opt_tol_slider,
        opt_grad_style,
        opt_fit_btn,
        opt_actual_btn,
        opt_rulers_btn,
        opt_crop_ok_btn,
        opt_crop_cancel_btn,
        menu_id_by_tag,
        top_level_nsmenus,
        global_main_menu,
        minimal_main_menu,
        floating_windows: HashMap::new(),
        floating_hidden_with_main: Vec::new(),
        home_view,
        new_doc_panel: None,
        splash_panel: startup_splash,
        splash_ready_at: None,
        splash_fade_started: None,
        about_panel: None,
        active_dialog_panel: None,
        top_dock_tab: 0,
        mid_dock_tab: 0,
        bot_dock_tab: 0,
        move_auto_select: true,
        move_show_transform: false,
        last_synced_clipboard_rev: 0,
        last_pasteboard_change_count: -1,
        dragging_float_uid: None,
        pending_dock_uid: None,
        dock_drop_bar_visible: false,
        tear_off_suppress_dock_until_exit: false,
        pending_float_origin: HashMap::new(),
        start_time: Instant::now(),
        ants_timer: Some(ants_timer),
        app_delegate,
    };

    MAC_APP.with(|cell| {
        *cell.borrow_mut() = Some(state);
    });

    let queued = PENDING_OPEN_FILES.with(|q| std::mem::take(&mut *q.borrow_mut()));
    if !queued.is_empty() {
        open_external_files_from_macos(queued);
    }

    with_mac_app(|st| {
        st.apply_menu_bar_prefs();
        st.layout_all();
        st.refresh_chrome();
    });

    main_window.makeKeyAndOrderFront(None);
    let _ = main_window.makeFirstResponder(Some(&main_canvas));
    app.activate();

    // Application is now ready: keep splash floating on top for a brief settle frame, then fade out.
    let show_tour_on_launch = cfg.show_tour;
    let should_auto_check = cfg.open_paths.iter().all(|p| !is_extendscript_path(p));
    let mut auto_check_params: Option<bool> = None;
    with_mac_app(|st| {
        if let Some(splash) = st.splash_panel.as_ref() {
            splash.orderFrontRegardless();
            st.splash_ready_at = Some(Instant::now());
        }
        if show_tour_on_launch {
            st.dispatch_command("ps.help.welcome_tour");
        } else if should_auto_check
            && st
                .session
                .menu_prefs
                .should_show_whats_new(RussetSession::current_build_key())
        {
            st.session
                .menu_prefs
                .mark_whats_new_seen(RussetSession::current_build_key());
            st.session.menu_prefs.save();
            st.dispatch_command("ps.help.what_s_new");
        }
        if should_auto_check {
            if let Some(dir) = russet_ui_core::CrashRecoveryManager::default_dir() {
                let mgr = russet_ui_core::CrashRecoveryManager::new(dir);
                let pending = mgr.pending_files();
                if !pending.is_empty() {
                    let alert = NSAlert::new(st.mtm);
                    alert.setAlertStyle(NSAlertStyle::Informational);
                    alert.setMessageText(&NSString::from_str("Restore Unsaved Documents?"));
                    alert.setInformativeText(&NSString::from_str(&format!(
                        "Russet found {} unsaved recovery snapshot{} from a previous session.",
                        pending.len(),
                        if pending.len() == 1 { "" } else { "s" }
                    )));
                    alert.addButtonWithTitle(&NSString::from_str("Restore Unsaved Documents"));
                    alert.addButtonWithTitle(&NSString::from_str("Discard"));
                    if alert.runModal() == NSAlertFirstButtonReturn {
                        for p in &pending {
                            let _ = st.session.open_file(p);
                        }
                        st.refresh_chrome();
                        st.sync_floating_windows();
                        st.invalidate_all_canvases();
                    }
                    mgr.clear_all();
                }
            }
        }
        if should_auto_check && st.session.menu_prefs.auto_check_updates {
            auto_check_params = Some(st.session.menu_prefs.include_prereleases);
        }
    });
    if let Some(include_pre) = auto_check_params {
        spawn_github_update_check(false, include_pre);
    }

    app.run();
    Ok(())
}

fn compute_initial_window_frame(
    mtm: MainThreadMarker,
    cfg: &LaunchConfig,
    prefs: &MenuBarPrefs,
) -> (f64, f64, f64, f64) {
    let screen = NSScreen::mainScreen(mtm)
        .map(|s| s.visibleFrame())
        .unwrap_or_else(|| NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1440.0, 900.0)));
    if cfg.window_size.is_some() || cfg.window_pos.is_some() {
        let w = cfg
            .window_size
            .map(|s| s[0] as f64)
            .unwrap_or(screen.size.width);
        let h = cfg
            .window_size
            .map(|s| s[1] as f64)
            .unwrap_or(screen.size.height);
        let x = cfg
            .window_pos
            .map(|p| p[0] as f64)
            .unwrap_or_else(|| screen.origin.x + (screen.size.width - w) * 0.5);
        let y = cfg
            .window_pos
            .map(|p| p[1] as f64)
            .unwrap_or_else(|| screen.origin.y + (screen.size.height - h) * 0.5);
        return (x, y, w, h);
    }
    if let Some([sx, sy, sw, sh]) = prefs.window_frame {
        if sw >= 640 && sh >= 480 {
            let w = (sw as f64).min(screen.size.width);
            let h = (sh as f64).min(screen.size.height);
            let x = (sx as f64).clamp(
                screen.origin.x,
                (screen.origin.x + screen.size.width - w).max(screen.origin.x),
            );
            let y = (sy as f64).clamp(
                screen.origin.y,
                (screen.origin.y + screen.size.height - h).max(screen.origin.y),
            );
            return (x, y, w, h);
        }
    }
    // Launch filling the display's full visible workspace frame (matching Photato).
    (
        screen.origin.x,
        screen.origin.y,
        screen.size.width,
        screen.size.height,
    )
}

fn _unused_sel(_: Sel, _: DialogKind, _: &NSControl) {}
