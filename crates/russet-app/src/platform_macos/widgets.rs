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

/// Native macOS AppKit host bridge for Adobe Photoshop ExtendScript (`.jsx`):
/// powers `alert()`, `confirm()`, `prompt()`, `File.openDialog()`, `File.saveDialog()`,
/// `Folder.selectDialog()`, and interactive `ScriptUI` (`new Window("dialog", ...)`).
pub(super) struct MacScriptHostCallbacks;

impl MacScriptHostCallbacks {
    fn flatten_widgets<'a>(
        widgets: &'a [ScriptUiWidget],
        depth: usize,
        out: &mut Vec<(&'a ScriptUiWidget, usize)>,
    ) {
        for w in widgets {
            out.push((w, depth));
            if !w.children.is_empty() {
                Self::flatten_widgets(&w.children, depth + 1, out);
            }
        }
    }
}

impl ScriptHostCallbacks for MacScriptHostCallbacks {
    fn on_alert(&self, message: &str) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Informational);
        alert.setMessageText(&NSString::from_str("Russet Script"));
        alert.setInformativeText(&NSString::from_str(message));
        alert.addButtonWithTitle(&NSString::from_str("OK"));
        let _ = alert.runModal();
    }

    fn on_confirm(&self, message: &str) -> bool {
        let Some(mtm) = MainThreadMarker::new() else {
            return true;
        };
        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Informational);
        alert.setMessageText(&NSString::from_str("Russet Script"));
        alert.setInformativeText(&NSString::from_str(message));
        alert.addButtonWithTitle(&NSString::from_str("OK"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        alert.runModal() == NSAlertFirstButtonReturn
    }

    fn on_prompt(&self, message: &str, default_val: &str) -> Option<String> {
        let mtm = MainThreadMarker::new()?;
        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Informational);
        alert.setMessageText(&NSString::from_str("Russet Script"));
        alert.setInformativeText(&NSString::from_str(message));
        alert.addButtonWithTitle(&NSString::from_str("OK"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        let tf = NSTextField::initWithFrame(
            NSTextField::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 24.0)),
        );
        tf.setStringValue(&NSString::from_str(default_val));
        alert.setAccessoryView(Some(&tf));
        if alert.runModal() == NSAlertFirstButtonReturn {
            Some(tf.stringValue().to_string())
        } else {
            None
        }
    }

    fn on_open_file_dialog(&self, prompt: &str, multi_select: bool) -> Option<Vec<String>> {
        let mtm = MainThreadMarker::new()?;
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(multi_select);
        if !prompt.is_empty() {
            panel.setMessage(Some(&NSString::from_str(prompt)));
        }
        if panel.runModal() == NSModalResponseOK {
            let urls = panel.URLs();
            let mut out = Vec::new();
            for i in 0..urls.count() {
                if let Some(p) = urls.objectAtIndex(i).path() {
                    out.push(p.to_string());
                }
            }
            Some(out)
        } else {
            None
        }
    }

    fn on_save_file_dialog(&self, prompt: &str) -> Option<String> {
        let mtm = MainThreadMarker::new()?;
        let panel = NSSavePanel::savePanel(mtm);
        if !prompt.is_empty() {
            panel.setMessage(Some(&NSString::from_str(prompt)));
        }
        if panel.runModal() == NSModalResponseOK {
            panel.URL().and_then(|u| u.path()).map(|p| p.to_string())
        } else {
            None
        }
    }

    fn on_select_folder_dialog(&self, prompt: &str) -> Option<String> {
        let mtm = MainThreadMarker::new()?;
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseFiles(false);
        panel.setCanChooseDirectories(true);
        panel.setAllowsMultipleSelection(false);
        if !prompt.is_empty() {
            panel.setMessage(Some(&NSString::from_str(prompt)));
        }
        if panel.runModal() == NSModalResponseOK {
            let urls = panel.URLs();
            if urls.count() > 0 {
                return urls.objectAtIndex(0).path().map(|p| p.to_string());
            }
        }
        None
    }

    fn on_show_script_ui(&self, title: &str, widgets: &[ScriptUiWidget]) -> ScriptUiResult {
        let Some(mtm) = MainThreadMarker::new() else {
            return ScriptUiResult {
                code: 1,
                ..Default::default()
            };
        };
        let mut flat = Vec::new();
        Self::flatten_widgets(widgets, 0, &mut flat);

        // Filter to renderable rows (skip standalone OK/Cancel buttons since NSAlert supplies them)
        let rows: Vec<(&ScriptUiWidget, usize)> = flat
            .into_iter()
            .filter(|(w, _)| {
                !(w.kind == "button"
                    && (w.text.eq_ignore_ascii_case("ok") || w.text.eq_ignore_ascii_case("cancel")))
            })
            .collect();

        let width = 340.0_f64;
        let row_h = 28.0_f64;
        let total_h = (rows.len().max(1) as f64 * row_h + 12.0).min(460.0);
        let container = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, total_h)),
        );

        let mut text_fields: Vec<(String, Retained<NSTextField>)> = Vec::new();
        let mut bool_buttons: Vec<(String, Retained<NSButton>)> = Vec::new();
        let mut sliders: Vec<(String, Retained<NSSlider>)> = Vec::new();
        let mut popups: Vec<(String, Retained<NSPopUpButton>)> = Vec::new();

        for (idx, (w, depth)) in rows.iter().enumerate() {
            let indent = (*depth as f64 * 12.0).min(48.0);
            let y = total_h - 8.0 - ((idx + 1) as f64 * row_h);
            let rw = (width - indent - 8.0).max(120.0);

            match w.kind.as_str() {
                "edittext" => {
                    let tf = NSTextField::initWithFrame(
                        NSTextField::alloc(mtm),
                        NSRect::new(NSPoint::new(indent, y + 2.0), NSSize::new(rw, 22.0)),
                    );
                    tf.setStringValue(&NSString::from_str(&w.text));
                    container.addSubview(&tf);
                    text_fields.push((w.id.clone(), tf));
                }
                "checkbox" | "radiobutton" => {
                    let btn = NSButton::initWithFrame(
                        NSButton::alloc(mtm),
                        NSRect::new(NSPoint::new(indent, y + 2.0), NSSize::new(rw, 22.0)),
                    );
                    let btn_type = if w.kind == "radiobutton" {
                        objc2_app_kit::NSButtonType::Radio
                    } else {
                        objc2_app_kit::NSButtonType::Switch
                    };
                    btn.setButtonType(btn_type);
                    btn.setTitle(&NSString::from_str(&w.text));
                    btn.setState(if w.bool_value {
                        NSControlStateValueOn
                    } else {
                        NSControlStateValueOff
                    });
                    container.addSubview(&btn);
                    bool_buttons.push((w.id.clone(), btn));
                }
                "slider" => {
                    let sl = NSSlider::initWithFrame(
                        NSSlider::alloc(mtm),
                        NSRect::new(NSPoint::new(indent, y + 3.0), NSSize::new(rw, 20.0)),
                    );
                    sl.setMinValue(w.min_value);
                    sl.setMaxValue(w.max_value);
                    sl.setDoubleValue(w.value);
                    container.addSubview(&sl);
                    sliders.push((w.id.clone(), sl));
                }
                "dropdownlist" | "listbox" => {
                    let pop = NSPopUpButton::initWithFrame_pullsDown(
                        NSPopUpButton::alloc(mtm),
                        NSRect::new(NSPoint::new(indent, y + 1.0), NSSize::new(rw, 24.0)),
                        false,
                    );
                    for item in &w.items {
                        pop.addItemWithTitle(&NSString::from_str(item));
                    }
                    if w.selected_index < w.items.len() {
                        pop.selectItemAtIndex(w.selected_index as isize);
                    }
                    container.addSubview(&pop);
                    popups.push((w.id.clone(), pop));
                }
                "panel" => {
                    if !w.text.is_empty() {
                        let lbl = make_label(
                            mtm,
                            &w.text,
                            NSRect::new(NSPoint::new(indent, y + 4.0), NSSize::new(rw, 18.0)),
                            12.0,
                            true,
                        );
                        container.addSubview(&lbl);
                    }
                }
                "group" => {}
                _ => {
                    if !w.text.is_empty() {
                        let lbl = make_label(
                            mtm,
                            &w.text,
                            NSRect::new(NSPoint::new(indent, y + 4.0), NSSize::new(rw, 18.0)),
                            12.0,
                            false,
                        );
                        container.addSubview(&lbl);
                    }
                }
            }
        }

        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Informational);
        alert.setMessageText(&NSString::from_str(if title.is_empty() {
            "ScriptUI"
        } else {
            title
        }));
        if !rows.is_empty() {
            alert.setAccessoryView(Some(&container));
        }
        alert.addButtonWithTitle(&NSString::from_str("OK"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        let accepted = alert.runModal() == NSAlertFirstButtonReturn;
        let mut res = ScriptUiResult {
            code: if accepted { 1 } else { 2 },
            ..Default::default()
        };
        if accepted {
            for (id, tf) in text_fields {
                res.text_values.insert(id, tf.stringValue().to_string());
            }
            for (id, btn) in bool_buttons {
                res.bool_values
                    .insert(id, btn.state() == NSControlStateValueOn);
            }
            for (id, sl) in sliders {
                res.num_values.insert(id, sl.doubleValue());
            }
            for (id, pop) in popups {
                let idx = pop.indexOfSelectedItem().max(0) as usize;
                res.selection_indices.insert(id, idx);
            }
        }
        res
    }
}

pub(super) fn open_external_files_from_macos(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    dismiss_splash_now();
    let handled = with_mac_app(|app| {
        for p in &paths {
            let hints = app.session.open_any_external_file(p);
            app.apply_hints(hints);
        }
        if !app.session.tabs.is_empty() {
            app.session.set_home_visible(false);
        }
        app.sync_floating_windows();
        app.refresh_chrome();
        app.invalidate_all_canvases();
        app.main_window.makeKeyAndOrderFront(None);
        app.restore_active_canvas_focus();
        true
    })
    .unwrap_or(false);
    if !handled {
        PENDING_OPEN_FILES.with(|q| q.borrow_mut().extend(paths));
    }
}

pub fn with_mac_app<R>(f: impl FnOnce(&mut MacAppState) -> R) -> Option<R> {
    MAC_APP.with(|cell| {
        let Ok(mut borrow) = cell.try_borrow_mut() else {
            return None;
        };
        borrow.as_mut().map(f)
    })
}

/// Safely closes `About Russet` without holding `MAC_APP`'s `RefCell` across `orderOut`,
/// preventing re-entrant `resignKeyWindow` panics.
pub fn close_about_panel_safe() {
    let pair =
        with_mac_app(|app| app.about_panel.take().map(|p| (p, app.main_window.clone()))).flatten();
    if let Some((panel, main_window)) = pair {
        panel.ivars().is_closing.set(true);
        main_window.removeChildWindow(&panel);
        panel.orderOut(None);
    }
}

pub(super) const SPLASH_PERSIST_DURATION_SECS: f64 = 3.0;

/// Immediately dismisses the startup splash (e.g. on any keystroke, click, or tap), never quitting.
pub fn dismiss_splash_now() {
    let pair = with_mac_app(|app| {
        app.splash_ready_at = None;
        app.splash_fade_started = None;
        app.splash_panel
            .take()
            .map(|p| (p, app.main_window.clone()))
    })
    .flatten();
    if let Some((panel, main_window)) = pair {
        panel.ivars().is_closing.set(true);
        panel.setAlphaValue(0.0);
        panel.orderOut(None);
        main_window.makeKeyAndOrderFront(None);
    }
}

#[inline]
pub(super) fn event_dismisses_splash(event: &NSEvent) -> bool {
    matches!(
        event.r#type(),
        NSEventType::LeftMouseDown
            | NSEventType::RightMouseDown
            | NSEventType::OtherMouseDown
            | NSEventType::KeyDown
            | NSEventType::Pressure
            | NSEventType::DirectTouch
    )
}

/// Safely closes the `New Document` window outside `MAC_APP`'s `RefCell` borrow.
pub fn close_new_doc_panel_safe() {
    let nd = with_mac_app(|app| app.new_doc_panel.take()).flatten();
    if let Some(nd) = nd {
        nd.panel.orderOut(None);
    }
}

/// Safely cancels and closes the active modeless dialog panel outside `MAC_APP`'s `RefCell` borrow.
pub fn cancel_dialog_panel_safe() {
    let panel = with_mac_app(|app| {
        let hints = app.session.cancel_dialog();
        let old = app.active_dialog_panel.take().map(|d| d.panel);
        app.apply_hints(hints);
        app.restore_active_canvas_focus();
        old
    })
    .flatten();
    if let Some(p) = panel {
        p.ivars().is_closing.set(true);
        p.orderOut(None);
    }
}

/// Safely commits and closes the active modeless dialog panel outside `MAC_APP`'s `RefCell` borrow.
pub fn commit_dialog_panel_safe() {
    let (panel, pending_export) = with_mac_app(|app| {
        let hints = app.session.commit_dialog();
        let old = app.active_dialog_panel.take().map(|d| d.panel);
        let export_req = app.session.pending_export_request.take();
        app.apply_hints(hints);
        app.sync_floating_windows();
        app.refresh_chrome();
        app.restore_active_canvas_focus();
        (old, export_req)
    })
    .unwrap_or((None, None));
    if let Some(p) = panel {
        p.ivars().is_closing.set(true);
        p.orderOut(None);
    }
    if let Some(req) = pending_export {
        with_mac_app(|app| {
            let stem = app
                .session
                .active_tab_ref()
                .map(|t| stem_without_ext(&t.doc.name))
                .unwrap_or_else(|| "Untitled".to_string());
            let suggested = format!("{stem}.{}", req.format_ext);
            app.run_save_panel_inner(&suggested, Some(req));
        });
    }
}

/// Safely requests closing a floating document window (with dirty save prompt) via its red close button.
pub fn close_floating_tab_safe(uid: u64) {
    let closed = with_mac_app(|app| {
        if let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) {
            app.request_close_tab(idx)
        } else {
            true
        }
    })
    .unwrap_or(true);
    if !closed {
        with_mac_app(|app| {
            if let Some(entry) = app.floating_windows.get(&uid) {
                entry.window.ivars().is_closing.set(false);
            }
        });
    }
}

/// Native `NSApplicationDelegate` so clicking the Russet icon in the macOS Dock restores
/// minimized floating document windows (even when the main workspace window is still visible)
/// as well as a minimized main workspace window.
pub struct AppDelegateIvars;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetMacAppDelegate"]
    #[ivars = AppDelegateIvars]
    pub struct RussetAppDelegate;

    unsafe impl NSObjectProtocol for RussetAppDelegate {}

    unsafe impl NSApplicationDelegate for RussetAppDelegate {
        #[unsafe(method(application:openURLs:))]
        fn application_open_urls(&self, _sender: &NSApplication, urls: &NSArray<NSURL>) {
            let mut paths = Vec::new();
            for url in urls.iter() {
                if let Some(p) = url.path() {
                    paths.push(PathBuf::from(p.to_string()));
                }
            }
            open_external_files_from_macos(paths);
        }

        #[unsafe(method(application:openFiles:))]
        fn application_open_files(&self, sender: &NSApplication, filenames: &NSArray<NSString>) {
            let paths: Vec<PathBuf> = filenames
                .iter()
                .map(|s| PathBuf::from(s.to_string()))
                .collect();
            open_external_files_from_macos(paths);
            sender.replyToOpenOrPrint(NSApplicationDelegateReply::Success);
        }

        #[unsafe(method(application:openFile:))]
        fn application_open_file(&self, _sender: &NSApplication, filename: &NSString) -> bool {
            open_external_files_from_macos(vec![PathBuf::from(filename.to_string())]);
            true
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn application_should_handle_reopen(
            &self,
            _sender: &NSApplication,
            _has_visible_windows: bool,
        ) -> bool {
            let to_restore = with_mac_app(|app| {
                let main_min = app
                    .main_window
                    .isMiniaturized()
                    .then(|| app.main_window.clone());
                let min_floats: Vec<Retained<RussetFloatingDocWindow>> = app
                    .floating_windows
                    .values()
                    .filter(|e| e.window.isMiniaturized())
                    .map(|e| e.window.clone())
                    .collect();
                (main_min, min_floats)
            });
            if let Some((main_min, min_floats)) = to_restore {
                if let Some(mw) = main_min {
                    mw.deminiaturize(None);
                }
                for fw in min_floats {
                    fw.deminiaturize(None);
                }
                with_mac_app(|app| {
                    app.keep_floating_windows_above_main();
                    app.restore_active_canvas_focus();
                });
            }
            false
        }
    }
);

/// Native main workspace window (`NSWindow` subclass) so minimizing/restoring the main
/// workspace cleanly hides/restores attached floating document windows without ever leaving
/// a floating image stranded on screen.
pub struct MainWindowIvars;

define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetMainWindow"]
    #[ivars = MainWindowIvars]
    pub struct RussetMainWindow;

    impl RussetMainWindow {
        #[unsafe(method(becomeKeyWindow))]
        fn become_key_window(&self) {
            let _: () = unsafe { msg_send![super(self), becomeKeyWindow] };
            with_mac_app(|app| app.keep_floating_windows_above_main());
        }

        #[unsafe(method(becomeMainWindow))]
        fn become_main_window(&self) {
            let _: () = unsafe { msg_send![super(self), becomeMainWindow] };
            with_mac_app(|app| app.keep_floating_windows_above_main());
        }

        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if event_dismisses_splash(event) {
                dismiss_splash_now();
            }
            let _: () = unsafe { msg_send![super(self), sendEvent: event] };
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            let flags = event.modifierFlags();
            if event.keyCode() == 50
                && flags.contains(NSEventModifierFlags::Command)
                && !flags.contains(NSEventModifierFlags::Control)
                && !flags.contains(NSEventModifierFlags::Option)
            {
                let delta = if flags.contains(NSEventModifierFlags::Shift) {
                    -1
                } else {
                    1
                };
                with_mac_app(|app| app.cycle_active_document(delta));
                true
            } else {
                unsafe { msg_send![super(self), performKeyEquivalent: event] }
            }
        }
    }
);

/// Native floating document window (`NSWindow` subclass attached as a child window of
/// `main_window` when visible, matching Photato's `DocumentWorkspaceWindow` so clicking panels
/// never buries the image while individual and workspace minimize/restore both work natively).
pub struct FloatingDocWindowIvars {
    pub tab_uid: u64,
    pub is_closing: Cell<bool>,
    pub last_frame: Cell<NSRect>,
}

define_class!(
    #[unsafe(super(NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetFloatingDocWindow"]
    #[ivars = FloatingDocWindowIvars]
    pub struct RussetFloatingDocWindow;

    impl RussetFloatingDocWindow {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            true
        }

        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if event_dismisses_splash(event) {
                dismiss_splash_now();
            }
            // Detach from `main_window` right BEFORE AppKit begins a titlebar drag so macOS
            // WindowServer uses its native 60/120fps GPU window-move path instead of the ~12fps
            // child-window move loop. Re-attaches automatically on mouse-up!
            if event.r#type() == NSEventType::LeftMouseDown {
                let uid = self.ivars().tab_uid;
                let loc = event.locationInWindow();
                let content_h = self
                    .contentView()
                    .map(|v| v.frame().size.height)
                    .unwrap_or(0.0);
                if loc.y >= content_h {
                    if let Some(parent) = self.parentWindow() {
                        parent.removeChildWindow(self);
                    }
                    with_mac_app(|app| {
                        app.dragging_float_uid = Some(uid);
                    });
                } else {
                    // Clicking anywhere inside a background floating window's canvas immediately
                    // promotes its frame above sibling child windows before delivering the click.
                    with_mac_app(|app| app.promote_floating_window_to_front(uid));
                }
            }
            let _: () = unsafe { msg_send![super(self), sendEvent: event] };
            if event.r#type() == NSEventType::LeftMouseUp {
                with_mac_app(|app| app.finish_floating_drag_if_needed());
            }
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            let flags = event.modifierFlags();
            if event.keyCode() == 50
                && flags.contains(NSEventModifierFlags::Command)
                && !flags.contains(NSEventModifierFlags::Control)
                && !flags.contains(NSEventModifierFlags::Option)
            {
                let delta = if flags.contains(NSEventModifierFlags::Shift) {
                    -1
                } else {
                    1
                };
                with_mac_app(|app| app.cycle_active_document(delta));
                true
            } else {
                unsafe { msg_send![super(self), performKeyEquivalent: event] }
            }
        }

        #[unsafe(method(becomeKeyWindow))]
        fn become_key_window(&self) {
            let _: () = unsafe { msg_send![super(self), becomeKeyWindow] };
            let uid = self.ivars().tab_uid;
            with_mac_app(|app| {
                if let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) {
                    if app.session.active_tab != idx {
                        app.session.active_tab = idx;
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    }
                }
                app.keep_floating_windows_above_main();
            });
        }

        #[unsafe(method(miniaturize:))]
        fn handle_miniaturize(&self, sender: Option<&AnyObject>) {
            // Detach from `main_window` first so minimizing an individual floating image sends
            // only this floating window to the Dock without affecting the main workspace.
            if let Some(parent) = self.parentWindow() {
                parent.removeChildWindow(self);
            }
            let _: () = unsafe { msg_send![super(self), miniaturize: sender] };
        }

        #[unsafe(method(deminiaturize:))]
        fn handle_deminiaturize(&self, sender: Option<&AnyObject>) {
            let _: () = unsafe { msg_send![super(self), deminiaturize: sender] };
            let uid = self.ivars().tab_uid;
            with_mac_app(|app| app.on_floating_window_did_deminiaturize(uid));
        }

        #[unsafe(method(performClose:))]
        fn perform_close(&self, _sender: Option<&AnyObject>) {
            if !self.ivars().is_closing.get() {
                self.ivars().is_closing.set(true);
                if let Some(parent) = self.parentWindow() {
                    parent.removeChildWindow(self);
                }
                close_floating_tab_safe(self.ivars().tab_uid);
            }
        }
    }
);

/// Forwards interactive dialog studio pointer events (Curves spline, Levels handles, Gradient stops).
pub fn handle_dialog_canvas_pointer(
    kind: InteractiveCanvasKind,
    phase: u8,
    x: f32,
    y: f32,
    w: u32,
    h: u32,
) {
    with_mac_app(|app| {
        let hints = app.session.dialog_canvas_pointer(kind, phase, x, y, w, h);
        if let (Some(nd), Some(dlg)) = (
            app.active_dialog_panel.as_ref(),
            app.session.active_dialog.as_ref(),
        ) {
            refresh_dialog_canvases(nd);
            sync_all_dialog_value_labels(nd, dlg);
        }
        app.apply_hints(hints);
    });
}

/// Flipped container `NSView` that calls back into `MacAppState::layout_all()` on resize.
pub struct RootViewIvars;

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetRootView"]
    #[ivars = RootViewIvars]
    pub struct RussetRootView;

    impl RussetRootView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews_with_old_size(&self, _old_size: NSSize) {
            with_mac_app(|app| app.layout_all());
        }
    }
);

/// Flipped generic panel `NSView`.
pub struct FlippedViewIvars;

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetFlippedView"]
    #[ivars = FlippedViewIvars]
    pub struct RussetFlippedView;

    impl RussetFlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

pub(super) fn new_flipped_view(
    mtm: MainThreadMarker,
    frame: NSRect,
) -> Retained<RussetFlippedView> {
    let this = mtm.alloc::<RussetFlippedView>().set_ivars(FlippedViewIvars);
    unsafe { msg_send![super(this), initWithFrame: frame] }
}

/// Interactive Photoshop-style 2D HSB Color Picker Square + Vertical Rainbow Hue Bar.
pub struct Color2DIvars {
    pub drag_hue: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetColor2DView"]
    #[ivars = Color2DIvars]
    pub struct RussetColor2DView;

    impl RussetColor2DView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let w = bounds.size.width.round().max(48.0) as u32;
            let h = bounds.size.height.round().max(48.0) as u32;
            let hsv = with_mac_app(|app| app.session.color_hsv).unwrap_or((0.0, 0.0, 1.0));
            let rgba = render_hsb_2d_square(w, h, hsv);
            canvas_view::draw_rgba8_surface(&rgba, w, h, bounds);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let local = self.convertPoint_fromView(event.locationInWindow(), None);
            let w = self.bounds().size.width.max(48.0);
            let sv_w = (w - 24.0).max(24.0);
            self.ivars().drag_hue.set(local.x >= sv_w + 4.0);
            self.pick_at(local);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            let local = self.convertPoint_fromView(event.locationInWindow(), None);
            self.pick_at(local);
        }
    }
);

impl RussetColor2DView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(Color2DIvars {
            drag_hue: Cell::new(false),
        });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    fn pick_at(&self, pt: NSPoint) {
        let b = self.bounds();
        let w = b.size.width.max(48.0);
        let h = b.size.height.max(48.0);
        let sv_w = (w - 24.0).max(24.0);
        let is_hue = self.ivars().drag_hue.get();
        with_mac_app(|app| {
            let (mut hh, mut ss, mut vv) = app.session.color_hsv;
            if is_hue {
                hh = (pt.y / h).clamp(0.0, 1.0) as f32;
            } else {
                ss = (pt.x / sv_w).clamp(0.0, 1.0) as f32;
                vv = (1.0 - (pt.y / h).clamp(0.0, 1.0)) as f32;
            }
            app.session.color_hsv = (hh, ss, vv);
            app.session.fg_color = russet_ui_core::hsv_to_rgb(hh, ss, vv);
            app.refresh_tool_rail();
            app.rebuild_dock_body();
            app.refresh_status_bar();
        });
        self.setNeedsDisplay(true);
    }
}

pub(super) fn render_hsb_2d_square(w: u32, h: u32, hsv: (f32, f32, f32)) -> Vec<u8> {
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let sv_w = w.saturating_sub(24).max(16);
    let hue_x0 = sv_w + 6;
    let hue_x1 = w.saturating_sub(1);
    let (cur_h, cur_s, cur_v) = hsv;
    for y in 0..h {
        let vy = 1.0 - (y as f32 / (h.saturating_sub(1).max(1)) as f32);
        let hy = y as f32 / (h.saturating_sub(1).max(1)) as f32;
        let hue_rgb = russet_ui_core::hsv_to_rgb(hy, 1.0, 1.0);
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            if x < sv_w {
                let sx = x as f32 / (sv_w.saturating_sub(1).max(1)) as f32;
                let rgb = russet_ui_core::hsv_to_rgb(cur_h, sx, vy);
                buf[o] = rgb[0];
                buf[o + 1] = rgb[1];
                buf[o + 2] = rgb[2];
                buf[o + 3] = 255;
            } else if x >= hue_x0 && x < hue_x1 {
                buf[o] = hue_rgb[0];
                buf[o + 1] = hue_rgb[1];
                buf[o + 2] = hue_rgb[2];
                buf[o + 3] = 255;
            } else {
                buf[o] = 36;
                buf[o + 1] = 36;
                buf[o + 2] = 40;
                buf[o + 3] = 255;
            }
        }
    }
    let set_px = |b: &mut [u8], px: i32, py: i32, c: [u8; 4]| {
        if px >= 0 && py >= 0 && px < w as i32 && py < h as i32 {
            let o = ((py as u32 * w + px as u32) * 4) as usize;
            b[o..o + 4].copy_from_slice(&c);
        }
    };
    for x in 0..sv_w as i32 {
        set_px(&mut buf, x, 0, [78, 80, 86, 255]);
        set_px(&mut buf, x, h as i32 - 1, [78, 80, 86, 255]);
    }
    for y in 0..h as i32 {
        set_px(&mut buf, 0, y, [78, 80, 86, 255]);
        set_px(&mut buf, sv_w as i32 - 1, y, [78, 80, 86, 255]);
        set_px(&mut buf, hue_x0 as i32, y, [78, 80, 86, 255]);
        set_px(&mut buf, hue_x1 as i32 - 1, y, [78, 80, 86, 255]);
    }
    let cx = (cur_s.clamp(0.0, 1.0) * (sv_w.saturating_sub(1)) as f32).round() as i32;
    let cy = ((1.0 - cur_v.clamp(0.0, 1.0)) * (h.saturating_sub(1)) as f32).round() as i32;
    for dy in -6..=6i32 {
        for dx in -6..=6i32 {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if (4.2..=5.6).contains(&d) {
                set_px(&mut buf, cx + dx, cy + dy, [255, 255, 255, 255]);
            } else if (3.1..4.2).contains(&d) || (5.6..=6.4).contains(&d) {
                set_px(&mut buf, cx + dx, cy + dy, [20, 20, 24, 255]);
            }
        }
    }
    let hy_pos = (cur_h.clamp(0.0, 1.0) * (h.saturating_sub(1)) as f32).round() as i32;
    for x in (hue_x0 as i32 - 2)..=(hue_x1 as i32 + 1) {
        set_px(&mut buf, x, hy_pos - 1, [20, 20, 24, 255]);
        set_px(&mut buf, x, hy_pos, [255, 255, 255, 255]);
        set_px(&mut buf, x, hy_pos + 1, [20, 20, 24, 255]);
    }
    buf
}

/// Custom tool button with persistent Adobe Photoshop active highlight, Spectrum hover pill,
/// bottom-right disclosure triangle (`◢`), Option+Click sub-tool cycling, Double-click shortcuts
/// (Hand=Fit, Zoom=100%, Rotate=0°), and right-click flyout for sub-tools in the group.
pub struct ToolButtonIvars {
    pub group_idx: usize,
    pub has_subtools: bool,
    pub hovered: Cell<bool>,
    pub active: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetToolButton"]
    #[ivars = ToolButtonIvars]
    pub struct RussetToolButton;

    impl RussetToolButton {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            let opts = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveInActiveApp
                | NSTrackingAreaOptions::InVisibleRect;
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    opts,
                    Some(self),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.ivars().hovered.set(true);
            NSView::setNeedsDisplay(self, true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.ivars().hovered.set(false);
            NSView::setNeedsDisplay(self, true);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let gidx = self.ivars().group_idx;
            let opt = event.modifierFlags().contains(NSEventModifierFlags::Option);
            let clicks = event.clickCount().clamp(1, 255) as u8;
            if self.ivars().has_subtools && !opt && clicks == 1 {
                let local = self.convertPoint_fromView(event.locationInWindow(), None);
                let b = self.bounds();
                let hit_corner =
                    local.x >= b.size.width - 11.0 && local.y >= b.size.height - 11.0;
                let open_flyout = if hit_corner {
                    true
                } else if let Some(win) = self.window() {
                    let until = NSDate::dateWithTimeIntervalSinceNow(0.24);
                    let up_evt = unsafe {
                        win.nextEventMatchingMask_untilDate_inMode_dequeue(
                            NSEventMask::LeftMouseUp,
                            Some(&until),
                            NSDefaultRunLoopMode,
                            true,
                        )
                    };
                    up_evt.is_none()
                } else {
                    false
                };
                if open_flyout {
                    let menu = with_mac_app(|app| app.build_tool_group_flyout(gidx)).flatten();
                    if let Some(menu) = menu {
                        menu.popUpMenuPositioningItem_atLocation_inView(
                            None,
                            NSPoint::new(b.size.width + 2.0, 0.0),
                            Some(self),
                        );
                    }
                    return;
                }
            }
            with_mac_app(|app| app.on_tool_rail_click(gidx, opt, clicks));
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            let b = self.bounds();
            let is_active = self.ivars().active.get();
            if is_active {
                // Unmistakable persistent Adobe Photoshop active tool highlight
                let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(b, 4.0, 4.0);
                NSColor::colorWithSRGBRed_green_blue_alpha(0.11, 0.24, 0.42, 0.96).setFill();
                pill.fill();
                NSColor::colorWithSRGBRed_green_blue_alpha(0.22, 0.56, 0.98, 1.0).setStroke();
                pill.setLineWidth(1.8);
                pill.stroke();
                // Left 3pt Spectrum blue indicator bar
                let bar = NSRect::new(
                    NSPoint::new(b.origin.x + 1.0, b.origin.y + 2.0),
                    NSSize::new(3.0, (b.size.height - 4.0).max(2.0)),
                );
                NSColor::colorWithSRGBRed_green_blue_alpha(0.32, 0.68, 1.0, 1.0).setFill();
                NSBezierPath::fillRect(bar);
            } else if self.ivars().hovered.get() {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.34, 0.36, 0.40, 0.65).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(b, 4.0, 4.0).fill();
            }
            let _: () = unsafe { msg_send![super(self), drawRect: dirty] };
            if self.ivars().has_subtools {
                let tri = NSBezierPath::bezierPath();
                let x = b.origin.x + b.size.width - 2.0;
                let y = b.origin.y + b.size.height - 2.0;
                tri.moveToPoint(NSPoint::new(x, y));
                tri.lineToPoint(NSPoint::new(x - 4.5, y));
                tri.lineToPoint(NSPoint::new(x, y - 4.5));
                tri.closePath();
                if is_active {
                    NSColor::whiteColor().setFill();
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.76, 0.78, 0.82, 0.90).setFill();
                }
                tri.fill();
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _event: &NSEvent) {
            let gidx = self.ivars().group_idx;
            let menu = with_mac_app(|app| app.build_tool_group_flyout(gidx)).flatten();
            if let Some(menu) = menu {
                let b = self.bounds();
                menu.popUpMenuPositioningItem_atLocation_inView(
                    None,
                    NSPoint::new(b.size.width + 2.0, 0.0),
                    Some(self),
                );
            }
        }
    }
);

/// Custom Adobe document tab button supporting drag tear-off to floating window, horizontal
/// tab reordering, right-click tab context menus, and middle-click close.
pub struct TabButtonIvars {
    pub tab_uid: u64,
    pub drag_origin: Cell<Option<NSPoint>>,
    pub torn_off: Cell<bool>,
    pub reordered: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetTabButton"]
    #[ivars = TabButtonIvars]
    pub struct RussetTabButton;

    impl RussetTabButton {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.ivars().drag_origin.set(Some(event.locationInWindow()));
            self.ivars().torn_off.set(false);
            self.ivars().reordered.set(false);
            let uid = self.ivars().tab_uid;
            with_mac_app(|app| {
                if let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) {
                    if app.session.active_tab != idx {
                        app.session.active_tab = idx;
                        app.sync_floating_windows();
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    }
                }
            });
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            if self.ivars().torn_off.get() {
                return;
            }
            let Some(origin) = self.ivars().drag_origin.get() else {
                return;
            };
            let cur = event.locationInWindow();
            let dx = cur.x - origin.x;
            let dy = (cur.y - origin.y).abs();
            // Dragging a tab vertically out of the tab strip immediately tears it off into a
            // floating window and seamlessly transfers the live mouse drag onto its titlebar!
            if dy >= 22.0 {
                self.ivars().torn_off.set(true);
                self.ivars().drag_origin.set(None);
                let uid = self.ivars().tab_uid;
                let screen_pt = NSEvent::mouseLocation();
                let floated_win = with_mac_app(|app| app.float_tab_at_screen_point(uid, screen_pt))
                    .flatten();
                if let Some(win) = floated_win {
                    win.performWindowDragWithEvent(event);
                }
                return;
            }
            // Horizontal drag along the tab bar reorders docked tabs smoothly.
            if dx.abs() >= 48.0 {
                let step = if dx > 0.0 { 1 } else { -1 };
                let uid = self.ivars().tab_uid;
                self.ivars().drag_origin.set(Some(cur));
                self.ivars().reordered.set(true);
                with_mac_app(|app| {
                    if app.session.shift_docked_tab(uid, step) {
                        app.refresh_chrome();
                    }
                });
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            let torn = self.ivars().torn_off.get();
            self.ivars().drag_origin.set(None);
            self.ivars().torn_off.set(false);
            self.ivars().reordered.set(false);
            if !torn {
                with_mac_app(|app| {
                    app.restore_active_canvas_focus();
                });
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, _event: &NSEvent) {
            let uid = self.ivars().tab_uid;
            let menu = with_mac_app(|app| app.build_tab_context_menu(uid));
            if let Some(menu) = menu {
                let b = self.bounds();
                menu.popUpMenuPositioningItem_atLocation_inView(
                    None,
                    NSPoint::new(0.0, b.size.height + 2.0),
                    Some(self),
                );
            }
        }

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, _event: &NSEvent) {
            // Middle-click tab closes it (with dirty check)
            let uid = self.ivars().tab_uid;
            with_mac_app(|app| {
                if let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) {
                    let _ = app.request_close_tab(idx);
                }
            });
        }
    }
);

/// Custom layer row button supporting double-click Rename, Option+Double-click Layer Style, and right-click Layer menu.
pub struct LayerRowButtonIvars {
    pub layer_id: u64,
}

define_class!(
    #[unsafe(super(NSButton))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetLayerRowButton"]
    #[ivars = LayerRowButtonIvars]
    pub struct RussetLayerRowButton;

    impl RussetLayerRowButton {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let lid = LayerId(self.ivars().layer_id);
            if event.clickCount() >= 2 {
                let opt = event.modifierFlags().contains(NSEventModifierFlags::Option);
                with_mac_app(|app| {
                    app.session.select_layer(lid, false, false);
                    let cmd = if opt {
                        "ps.layer.layer_style.blending_options"
                    } else {
                        "ps.layer.rename_layer"
                    };
                    let (outcome, hints) = app.session.execute_command(cmd);
                    app.handle_command_outcome(outcome, hints);
                });
                return;
            }
            // Track drag-to-reorder with Photoshop's thin double horizontal blue insertion line.
            let Some(win) = self.window() else {
                let _: () = unsafe { msg_send![super(self), mouseDown: event] };
                return;
            };
            let Some(parent_view) = (unsafe { self.superview() }) else {
                let _: () = unsafe { msg_send![super(self), mouseDown: event] };
                return;
            };
            let start_pt = parent_view.convertPoint_fromView(event.locationInWindow(), None);
            let mut dragged = false;
            let mut drop_target: Option<(LayerId, bool)> = None;
            let indicator_h = 5.0;
            let row_h = 36.0;
            let w = parent_view.bounds().size.width.max(120.0);
            let mtm = MainThreadMarker::from(self);
            let bar1 = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(NSPoint::new(6.0, 0.0), NSSize::new(w - 12.0, 1.5)),
            );
            bar1.setBoxType(NSBoxType::Custom);
            bar1.setBorderWidth(0.0);
            bar1.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(0.22, 0.60, 1.0, 1.0));
            bar1.setHidden(true);
            let bar2 = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(NSPoint::new(6.0, 3.0), NSSize::new(w - 12.0, 1.5)),
            );
            bar2.setBoxType(NSBoxType::Custom);
            bar2.setBorderWidth(0.0);
            bar2.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(0.22, 0.60, 1.0, 1.0));
            bar2.setHidden(true);
            parent_view.addSubview(&bar1);
            parent_view.addSubview(&bar2);

            let mask = NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
            let distant = NSDate::distantFuture();
            loop {
                let Some(next) = win.nextEventMatchingMask_untilDate_inMode_dequeue(
                    mask,
                    Some(&distant),
                    unsafe { NSDefaultRunLoopMode },
                    true,
                ) else {
                    break;
                };
                let cur_pt = parent_view.convertPoint_fromView(next.locationInWindow(), None);
                if next.r#type() == NSEventType::LeftMouseUp {
                    break;
                }
                if (cur_pt.y - start_pt.y).abs() >= 5.0 {
                    dragged = true;
                }
                if dragged {
                    let row_order: Vec<(LayerId, bool)> = with_mac_app(|app| {
                        app.session
                            .active_tab_ref()
                            .map(|t| {
                                t.doc
                                    .layers
                                    .iter()
                                    .rev()
                                    .map(|l| (l.id, l.is_background))
                                    .collect()
                            })
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                    if !row_order.is_empty() {
                        let rel_y = (cur_pt.y - 2.0).max(0.0);
                        let ridx = ((rel_y / row_h) as usize).min(row_order.len() - 1);
                        let frac = (rel_y - ridx as f64 * row_h) / row_h;
                        let (tgt_id, is_bg) = row_order[ridx];
                        let above = if is_bg { true } else { frac < 0.5 };
                        let line_y = if above {
                            2.0 + ridx as f64 * row_h - 1.5
                        } else {
                            2.0 + (ridx + 1) as f64 * row_h - indicator_h + 1.5
                        };
                        bar1.setFrameOrigin(NSPoint::new(6.0, line_y));
                        bar2.setFrameOrigin(NSPoint::new(6.0, line_y + 2.5));
                        bar1.setHidden(false);
                        bar2.setHidden(false);
                        drop_target = Some((tgt_id, above));
                    }
                }
            }
            bar1.removeFromSuperview();
            bar2.removeFromSuperview();

            if dragged {
                if let Some((tgt_id, above)) = drop_target {
                    with_mac_app(|app| {
                        if app.session.reorder_layer_relative(lid, tgt_id, above) {
                            app.refresh_chrome();
                            app.invalidate_all_canvases();
                        }
                    });
                }
                return;
            }
            // Normal click without drag -> select layer (honoring Shift/Cmd modifiers!)
            let flags = event.modifierFlags();
            let shift = flags.contains(NSEventModifierFlags::Shift);
            let cmd = flags.contains(NSEventModifierFlags::Command);
            with_mac_app(|app| {
                app.session.select_layer(lid, shift, cmd);
                app.refresh_chrome();
                app.invalidate_all_canvases();
            });
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            let lid = LayerId(self.ivars().layer_id);
            let win_pt = event.locationInWindow();
            let popup = with_mac_app(|app| {
                // Preserve multi-layer selection when right-clicking a layer that is already selected!
                let already_selected = app
                    .session
                    .active_tab_ref()
                    .is_some_and(|t| t.selected_layers.contains(&lid));
                if !already_selected {
                    app.session.select_layer(lid, false, false);
                    app.rebuild_dock_body();
                }
                let anchor = app.dock_bot_body.clone();
                let pt = anchor.convertPoint_fromView(win_pt, None);
                let menu = app.build_layer_context_menu();
                (menu, anchor, pt)
            });
            if let Some((menu, anchor, pt)) = popup {
                menu.popUpMenuPositioningItem_atLocation_inView(None, pt, Some(&anchor));
            }
        }
    }
);

/// Objective-C target routing AppKit menu, button, slider, timer, and dialog events into `MacAppState`.
pub struct ActionTargetIvars;

define_class!(
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetMacActionTarget"]
    #[ivars = ActionTargetIvars]
    pub struct MacActionTarget;

    impl MacActionTarget {
        #[unsafe(method(menuCommandTriggered:))]
        fn menu_command_triggered(&self, sender: &NSMenuItem) {
            let tag = sender.tag() as usize;
            let minimize_target = with_mac_app(|app| {
                if app.menu_id_by_tag.get(tag).map(|s| s.as_str())
                    == Some("ps.window.arrange.minimize")
                {
                    let ns_app = NSApplication::sharedApplication(app.mtm);
                    return Some(
                        ns_app
                            .keyWindow()
                            .unwrap_or_else(|| app.main_window.clone()),
                    );
                }
                app.on_menu_tag(tag);
                None
            })
            .flatten();
            // Trigger `performMiniaturize:` outside `MAC_APP`'s `RefCell` borrow!
            if let Some(win) = minimize_target {
                win.performMiniaturize(None);
            }
        }

        #[unsafe(method(inAppMenuButtonClicked:))]
        fn in_app_menu_button_clicked(&self, sender: &NSButton) {
            let idx = sender.tag() as usize;
            let menu = with_mac_app(|app| app.top_level_nsmenus.get(idx).cloned()).flatten();
            if let Some(menu) = menu {
                let b = sender.bounds();
                let loc = NSPoint::new(0.0, b.size.height + 2.0);
                menu.popUpMenuPositioningItem_atLocation_inView(None, loc, Some(sender));
            }
        }

        #[unsafe(method(floatingWindowsMenuClicked:))]
        fn floating_windows_menu_clicked(&self, sender: &NSButton) {
            let menu = with_mac_app(|app| app.build_floating_windows_menu()).flatten();
            if let Some(menu) = menu {
                let b = sender.bounds();
                let loc = NSPoint::new(0.0, b.size.height + 2.0);
                menu.popUpMenuPositioningItem_atLocation_inView(None, loc, Some(sender));
            }
        }

        #[unsafe(method(raiseFloatingWindowClicked:))]
        fn raise_floating_window_clicked(&self, sender: &NSMenuItem) {
            let uid = sender.tag() as u64;
            let to_reveal = with_mac_app(|app| {
                if uid == 0 {
                    // Consolidate All to Tabs
                    for t in &mut app.session.tabs {
                        t.floating = false;
                    }
                    app.floating_hidden_with_main.clear();
                    app.sync_floating_windows();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    app.restore_active_canvas_focus();
                    None
                } else if let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) {
                    app.session.active_tab = idx;
                    app.session.set_home_visible(false);
                    app.floating_hidden_with_main.retain(|&u| u != uid);
                    app.sync_floating_windows();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    let main_win = app
                        .main_window
                        .isMiniaturized()
                        .then(|| app.main_window.clone());
                    let float_win = app.floating_windows.get(&uid).map(|e| e.window.clone());
                    Some((main_win, float_win, uid))
                } else {
                    None
                }
            })
            .flatten();
            if let Some((main_win, float_win, target_uid)) = to_reveal {
                if let Some(mw) = main_win {
                    mw.deminiaturize(None);
                }
                if let Some(fw) = float_win {
                    if fw.isMiniaturized() {
                        fw.deminiaturize(None);
                    }
                }
                with_mac_app(|app| {
                    app.keep_floating_windows_above_main();
                    if let Some(entry) = app.floating_windows.get(&target_uid) {
                        entry.window.makeKeyAndOrderFront(None);
                        let _ = entry.window.makeFirstResponder(Some(&entry.canvas));
                    }
                });
            }
        }

        #[unsafe(method(toolButtonClicked:))]
        fn tool_button_clicked(&self, sender: &NSButton) {
            let group_idx = sender.tag() as usize;
            with_mac_app(|app| app.select_tool_group(group_idx));
        }

        #[unsafe(method(toolSubItemClicked:))]
        fn tool_sub_item_clicked(&self, sender: &NSMenuItem) {
            let packed = sender.tag() as usize;
            let gidx = packed >> 8;
            let sidx = packed & 0xFF;
            if let Some(group) = ActiveTool::GROUPS.get(gidx) {
                if let Some(&tool) = group.get(sidx) {
                    with_mac_app(|app| {
                        app.session.select_tool(tool);
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                        app.restore_active_canvas_focus();
                    });
                }
            }
        }

        #[unsafe(method(fgColorChanged:))]
        fn fg_color_changed(&self, sender: &NSColorWell) {
            let rgb = nscolor_to_rgb8(&sender.color());
            with_mac_app(|app| {
                app.session.fg_color = rgb;
                app.session.color_hsv = russet_ui_core::rgb_to_hsv(rgb);
                app.refresh_chrome();
            });
        }

        #[unsafe(method(bgColorChanged:))]
        fn bg_color_changed(&self, sender: &NSColorWell) {
            let rgb = nscolor_to_rgb8(&sender.color());
            with_mac_app(|app| {
                app.session.bg_color = rgb;
                app.refresh_chrome();
            });
        }

        #[unsafe(method(fgSwatchClicked:))]
        fn fg_swatch_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.fg_well.activate(true);
            });
        }

        #[unsafe(method(bgSwatchClicked:))]
        fn bg_swatch_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.bg_well.activate(true);
            });
        }

        #[unsafe(method(swapColorsClicked:))]
        fn swap_colors_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                std::mem::swap(&mut app.session.fg_color, &mut app.session.bg_color);
                app.session.color_hsv = russet_ui_core::rgb_to_hsv(app.session.fg_color);
                app.refresh_chrome();
            });
        }

        #[unsafe(method(resetColorsClicked:))]
        fn reset_colors_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.session.fg_color = [0, 0, 0];
                app.session.bg_color = [255, 255, 255];
                app.session.color_hsv = russet_ui_core::rgb_to_hsv(app.session.fg_color);
                app.refresh_chrome();
            });
        }

        #[unsafe(method(tabButtonClicked:))]
        fn tab_button_clicked(&self, sender: &NSButton) {
            let uid = sender.tag() as u64;
            with_mac_app(|app| {
                if let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) {
                    app.session.active_tab = idx;
                    app.sync_floating_windows();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    app.restore_active_canvas_focus();
                }
            });
        }

        #[unsafe(method(tabCloseClicked:))]
        fn tab_close_clicked(&self, sender: &NSButton) {
            let uid = sender.tag() as u64;
            let opt = NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Option);
            with_mac_app(|app| {
                if opt {
                    // Option+Click tab close `×` closes all OTHER tabs (Adobe Photoshop shortcut!)
                    let others: Vec<u64> = app
                        .session
                        .tabs
                        .iter()
                        .filter(|t| t.uid != uid)
                        .map(|t| t.uid)
                        .collect();
                    for ouid in others {
                        if let Some(oi) = app.session.tabs.iter().position(|t| t.uid == ouid) {
                            if !app.request_close_tab(oi) {
                                break;
                            }
                        }
                    }
                } else if let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) {
                    app.request_close_tab(idx);
                }
            });
        }

        #[unsafe(method(tabContextAction:))]
        fn tab_context_action(&self, sender: &NSMenuItem) {
            let packed = sender.tag() as u64;
            let action = packed & 0xF;
            let uid = packed >> 4;
            with_mac_app(|app| {
                let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) else {
                    return;
                };
                match action {
                    1 => {
                        let _ = app.request_close_tab(idx);
                    }
                    2 => {
                        let others: Vec<u64> = app
                            .session
                            .tabs
                            .iter()
                            .filter(|t| t.uid != uid)
                            .map(|t| t.uid)
                            .collect();
                        for ouid in others {
                            if let Some(oi) = app.session.tabs.iter().position(|t| t.uid == ouid) {
                                if !app.request_close_tab(oi) {
                                    break;
                                }
                            }
                        }
                    }
                    3 => {
                        while !app.session.tabs.is_empty() {
                            if !app.request_close_tab(0) {
                                break;
                            }
                        }
                    }
                    4 => {
                        app.session.active_tab = idx;
                        app.session.tabs[idx].floating = !app.session.tabs[idx].floating;
                        app.sync_floating_windows();
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                        app.restore_active_canvas_focus();
                    }
                    5 => {
                        for t in &mut app.session.tabs {
                            t.floating = false;
                        }
                        app.sync_floating_windows();
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                        app.restore_active_canvas_focus();
                    }
                    6 => {
                        app.session.active_tab = idx;
                        let (outcome, hints) = app.session.execute_command("ps.image.duplicate");
                        app.handle_command_outcome(outcome, hints);
                    }
                    7 => {
                        app.session.active_tab = idx;
                        let (outcome, hints) = app.session.execute_command("image.size");
                        app.handle_command_outcome(outcome, hints);
                    }
                    8 => {
                        app.session.active_tab = idx;
                        let (outcome, hints) = app.session.execute_command("image.canvas_size");
                        app.handle_command_outcome(outcome, hints);
                    }
                    _ => {}
                }
            });
        }

        #[unsafe(method(toggleRailColumns:))]
        fn toggle_rail_columns(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.session.double_column_rail = !app.session.double_column_rail;
                app.refresh_chrome();
                app.invalidate_all_canvases();
            });
        }

        #[unsafe(method(toggleQuickMask:))]
        fn toggle_quick_mask(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.session.quick_mask_mode = !app.session.quick_mask_mode;
                app.session.status_message = if app.session.quick_mask_mode {
                    "Quick Mask Mode ON (Q)".to_string()
                } else {
                    "Standard Editing Mode (Q)".to_string()
                };
                app.refresh_chrome();
                app.invalidate_all_canvases();
            });
        }

        #[unsafe(method(cycleScreenMode:))]
        fn cycle_screen_mode(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.session.screen_mode = app.session.screen_mode.next();
                app.session.status_message = app.session.screen_mode.label().to_string();
                app.refresh_chrome();
                app.invalidate_all_canvases();
            });
        }

        #[unsafe(method(optionsSelCombineChanged:))]
        fn options_sel_combine_changed(&self, sender: &NSSegmentedControl) {
            let mode = match sender.selectedSegment() {
                1 => SelectionCombineMode::Add,
                2 => SelectionCombineMode::Subtract,
                3 => SelectionCombineMode::Intersect,
                _ => SelectionCombineMode::New,
            };
            with_mac_app(|app| {
                app.session.sel_opts.combine = mode;
                app.refresh_options_labels();
            });
        }

        #[unsafe(method(optionsFeatherChanged:))]
        fn options_feather_changed(&self, sender: &NSSlider) {
            let v = sender.doubleValue() as f32;
            with_mac_app(|app| {
                app.session.sel_opts.feather_px = v.clamp(0.0, 200.0);
                app.refresh_options_labels();
            });
        }

        #[unsafe(method(optionsToleranceChanged:))]
        fn options_tolerance_changed(&self, sender: &NSSlider) {
            let v = sender.doubleValue().round().clamp(0.0, 255.0) as u8;
            with_mac_app(|app| {
                app.session.sel_opts.tolerance = v;
                app.refresh_options_labels();
            });
        }

        #[unsafe(method(optionsGradStyleChanged:))]
        fn options_grad_style_changed(&self, sender: &NSSegmentedControl) {
            let style = match sender.selectedSegment() {
                1 => GradientStyleUi::Radial,
                2 => GradientStyleUi::Angle,
                3 => GradientStyleUi::Reflected,
                4 => GradientStyleUi::Diamond,
                _ => GradientStyleUi::Linear,
            };
            with_mac_app(|app| {
                app.session.grad_opts.style = style;
                app.refresh_options_labels();
            });
        }

        #[unsafe(method(optionsQuickCmdClicked:))]
        fn options_quick_cmd_clicked(&self, sender: &NSButton) {
            let cmd = match sender.tag() {
                1 => "view.fit",
                2 => "view.actual",
                3 => "view.rulers",
                4 => "ps.image.crop",
                5 => "sel.deselect",
                10 => "ps.layer.align.left_edges",
                11 => "ps.layer.align.horizontal_centers",
                12 => "ps.layer.align.right_edges",
                13 => "ps.layer.align.top_edges",
                14 => "ps.layer.align.vertical_centers",
                15 => "ps.layer.align.bottom_edges",
                16 => "__toggle_align_to_canvas__",
                _ => return,
            };
            with_mac_app(|app| {
                if sender.tag() == 16 {
                    app.session.align_to_canvas = !app.session.align_to_canvas;
                    app.session.status_message = if app.session.align_to_canvas {
                        "Align To: Canvas".to_string()
                    } else {
                        "Align To: Selection".to_string()
                    };
                    app.refresh_options_labels();
                    app.refresh_chrome();
                    return;
                }
                if sender.tag() == 5 {
                    if let Some(tab) = app.session.active_tab_mut() {
                        tab.crop_rect = None;
                    }
                    app.session.status_message = "Crop cancelled".to_string();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    return;
                }
                let (outcome, hints) = app.session.execute_command(cmd);
                app.handle_command_outcome(outcome, hints);
            });
        }

        #[unsafe(method(canvasQuickBrushSize:))]
        fn canvas_quick_brush_size(&self, sender: &NSMenuItem) {
            let sz = sender.tag() as f32;
            with_mac_app(|app| {
                app.session.brush.size = sz.clamp(1.0, 500.0);
                app.refresh_options_labels();
                app.invalidate_all_canvases();
            });
        }

        #[unsafe(method(canvasQuickBrushHardness:))]
        fn canvas_quick_brush_hardness(&self, sender: &NSMenuItem) {
            let pct = sender.tag() as f32;
            with_mac_app(|app| {
                app.session.brush.hardness = (pct / 100.0).clamp(0.0, 1.0);
                app.refresh_options_labels();
                app.invalidate_all_canvases();
            });
        }

        #[unsafe(method(contextCommandTriggered:))]
        fn context_command_triggered(&self, sender: &NSMenuItem) {
            let cmd = match sender.tag() {
                1 => "sel.deselect",
                2 => "sel.inverse",
                3 => "sel.feather",
                4 => "edit.fill",
                5 => "ps.edit.stroke",
                6 => "layer.duplicate",
                7 => "edit.free_transform",
                8 => "ps.layer.rename_layer",
                9 => "layer.delete",
                10 => "ps.layer.new.layer",
                11 => "ps.layer.group_layers",
                12 => "ps.layer.merge_down",
                13 => "ps.layer.flatten_image",
                14 => "ps.layer.layer_style.blending_options",
                15 => "view.fit",
                16 => "view.actual",
                17 => "view.rulers",
                18 => "ps.view.quick_compare",
                19 => "__toggle_float_active__",
                20 => "ps.layer.layer_mask.reveal_selection",
                21 => "ps.layer.layer_mask.apply",
                22 => "ps.layer.layer_mask.delete",
                23 => "ps.layer.create_clipping_mask",
                24 => "ps.layer.smart_objects.convert_to_smart_object",
                25 => "ps.layer.smart_objects.edit_contents",
                26 => "ps.layer.rasterize.layer",
                27 => "ps.layer.ungroup_layers",
                28 => "ps.layer.merge_visible",
                30 => "ps.layer.new_adjustment_layer.levels",
                31 => "ps.layer.new_adjustment_layer.curves",
                32 => "ps.layer.new_adjustment_layer.brightness_contrast",
                33 => "ps.layer.new_adjustment_layer.hue_saturation",
                34 => "ps.layer.new_adjustment_layer.color_balance",
                35 => "ps.layer.new_adjustment_layer.black_and_white",
                36 => "ps.layer.new_adjustment_layer.color_and_vibrance",
                37 => "ps.layer.new_adjustment_layer.invert",
                38 => "ps.layer.new_fill_layer.solid_color",
                39 => "ps.layer.new_fill_layer.gradient",
                _ => return,
            };
            with_mac_app(|app| {
                if sender.tag() == 19 {
                    if let Some(tab) = app.session.active_tab_mut() {
                        tab.floating = !tab.floating;
                    }
                    app.sync_floating_windows();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    app.restore_active_canvas_focus();
                    return;
                }
                if sender.tag() == 18 {
                    app.session.quick_compare = !app.session.quick_compare;
                    app.session.status_message = if app.session.quick_compare {
                        "Quick Compare Split ON (\\)".to_string()
                    } else {
                        "Quick Compare Split OFF".to_string()
                    };
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    app.restore_active_canvas_focus();
                    return;
                }
                let (outcome, hints) = app.session.execute_command(cmd);
                app.handle_command_outcome(outcome, hints);
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(toggleFloatActiveTab:))]
        fn toggle_float_active_tab(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                if let Some(tab) = app.session.active_tab_mut() {
                    tab.floating = !tab.floating;
                }
                app.sync_floating_windows();
                app.refresh_chrome();
                app.invalidate_all_canvases();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(optionsBrushSizeChanged:))]
        fn options_brush_size_changed(&self, sender: &NSSlider) {
            let v = sender.doubleValue() as f32;
            with_mac_app(|app| {
                app.session.brush.size = v.clamp(1.0, 500.0);
                app.refresh_options_labels();
                app.invalidate_all_canvases();
            });
        }

        #[unsafe(method(optionsHardnessChanged:))]
        fn options_hardness_changed(&self, sender: &NSSlider) {
            let v = sender.doubleValue() as f32;
            with_mac_app(|app| {
                app.session.brush.hardness = (v / 100.0).clamp(0.0, 1.0);
                app.refresh_options_labels();
            });
        }

        #[unsafe(method(optionsOpacityChanged:))]
        fn options_opacity_changed(&self, sender: &NSSlider) {
            let v = sender.doubleValue() as f32;
            with_mac_app(|app| {
                app.session.brush.opacity = (v / 100.0).clamp(0.01, 1.0);
                app.refresh_options_labels();
            });
        }

        #[unsafe(method(dockTopSegChanged:))]
        fn dock_top_seg_changed(&self, sender: &NSSegmentedControl) {
            let idx = sender.selectedSegment().max(0) as usize;
            with_mac_app(|app| {
                app.top_dock_tab = idx;
                app.rebuild_dock_body();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(dockMidSegChanged:))]
        fn dock_mid_seg_changed(&self, sender: &NSSegmentedControl) {
            let idx = sender.selectedSegment().max(0) as usize;
            with_mac_app(|app| {
                app.mid_dock_tab = idx;
                app.rebuild_dock_body();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(dockBotSegChanged:))]
        fn dock_bot_seg_changed(&self, sender: &NSSegmentedControl) {
            let idx = sender.selectedSegment().max(0) as usize;
            with_mac_app(|app| {
                app.bot_dock_tab = idx;
                app.rebuild_dock_body();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(layerLockClicked:))]
        fn layer_lock_clicked(&self, _sender: &NSButton) {
            with_mac_app(|app| {
                app.session.toggle_selected_layers_lock();
                app.rebuild_dock_body();
                app.refresh_status_bar();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(layerFillOpacityChanged:))]
        fn layer_fill_opacity_changed(&self, sender: &NSSlider) {
            let v = (sender.doubleValue() / 100.0).clamp(0.0, 1.0) as f32;
            with_mac_app(|app| {
                if let Some(id) = app
                    .session
                    .active_tab_ref()
                    .and_then(|t| t.doc.active_layer_id)
                {
                    app.session.set_layer_fill_opacity(id, v);
                    app.invalidate_all_canvases();
                }
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(gradientPresetClicked:))]
        fn gradient_preset_clicked(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                if idx == 99 {
                    let h = app.session.open_dialog(DialogKind::GradientEditor);
                    app.apply_hints(h);
                } else {
                    let mut gs = russet_ui_core::GradientEditorState::default();
                    gs.apply_preset(idx, app.session.fg_color, app.session.bg_color);
                    let def = gs.to_gradient_definition("Preset Gradient");
                    app.session.custom_gradient = Some(def);
                    app.session.status_message = format!(
                        "Selected gradient preset: {}",
                        russet_ui_core::GradientEditorState::PRESET_NAMES
                            .get(idx)
                            .copied()
                            .unwrap_or("Gradient")
                    );
                    app.refresh_status_bar();
                }
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(pathPanelActionClicked:))]
        fn path_panel_action_clicked(&self, sender: &NSButton) {
            let tag = sender.tag();
            with_mac_app(|app| {
                match tag {
                    1 => {
                        app.session.select_tool(ActiveTool::Pen);
                        app.session.status_message = "Pen Tool ready to draw Work Path".into();
                    }
                    2 => {
                        let _ = app.session.commit_pen_path(false);
                    }
                    3 => {
                        app.session.pen_path.knots.clear();
                        app.session.status_message = "Cleared Work Path".into();
                    }
                    _ => {}
                }
                app.refresh_chrome();
                app.invalidate_all_canvases();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(timelineActionClicked:))]
        fn timeline_action_clicked(&self, sender: &NSButton) {
            let tag = sender.tag();
            with_mac_app(|app| {
                match tag {
                    1 => app.session.timeline_playing = !app.session.timeline_playing,
                    2 => {
                        app.session.active_timeline_frame =
                            app.session.active_timeline_frame.saturating_sub(1);
                    }
                    3 => {
                        let mx = app.session.timeline_frame_count.saturating_sub(1);
                        app.session.active_timeline_frame =
                            (app.session.active_timeline_frame + 1).min(mx);
                    }
                    4 => {
                        app.session.timeline_frame_count =
                            (app.session.timeline_frame_count + 1).min(64);
                        app.session.active_timeline_frame =
                            app.session.timeline_frame_count - 1;
                    }
                    5 => {
                        if app.session.timeline_frame_count > 1 {
                            app.session.timeline_frame_count -= 1;
                            app.session.active_timeline_frame = app
                                .session
                                .active_timeline_frame
                                .min(app.session.timeline_frame_count - 1);
                        }
                    }
                    6 => app.session.show_timeline = false,
                    _ => {}
                }
                app.refresh_chrome();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(timelineFrameClicked:))]
        fn timeline_frame_clicked(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                app.session.active_timeline_frame =
                    idx.min(app.session.timeline_frame_count.saturating_sub(1));
                app.rebuild_timeline_dock();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(propSliderChanged:))]
        fn prop_slider_changed(&self, sender: &NSSlider) {
            let idx = sender.tag().max(0) as usize;
            let val = sender.doubleValue();
            with_mac_app(|app| {
                if let Some(key) = app.prop_keys.get(idx).cloned() {
                    app.session
                        .set_active_layer_property(&key, russet_ui_core::PropertyValue::Float(val));
                    app.invalidate_all_canvases();
                    app.refresh_status_bar();
                }
            });
        }

        #[unsafe(method(propToggleChanged:))]
        fn prop_toggle_changed(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            let on = sender.state() != 0;
            with_mac_app(|app| {
                if let Some(key) = app.prop_keys.get(idx).cloned() {
                    app.session
                        .set_active_layer_property(&key, russet_ui_core::PropertyValue::Bool(on));
                    app.invalidate_all_canvases();
                    app.rebuild_dock_body();
                }
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(propChoiceChanged:))]
        fn prop_choice_changed(&self, sender: &NSPopUpButton) {
            let idx = sender.tag().max(0) as usize;
            let sel = sender.indexOfSelectedItem().max(0) as usize;
            with_mac_app(|app| {
                if let Some(key) = app.prop_keys.get(idx).cloned() {
                    app.session.set_active_layer_property(
                        &key,
                        russet_ui_core::PropertyValue::Choice(sel),
                    );
                    app.invalidate_all_canvases();
                    app.refresh_chrome();
                }
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(propActionClicked:))]
        fn prop_action_clicked(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                if let Some(key) = app.prop_keys.get(idx).cloned() {
                    app.session
                        .set_active_layer_property(&key, russet_ui_core::PropertyValue::Trigger);
                    app.invalidate_all_canvases();
                    app.refresh_chrome();
                }
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(optExtraPopChanged:))]
        fn opt_extra_pop_changed(&self, sender: &NSPopUpButton) {
            let tag = sender.tag();
            let idx = sender.indexOfSelectedItem().max(0) as usize;
            with_mac_app(|app| {
                match tag {
                    1 => app.session.brush.symmetry_mode = idx as u8,
                    2 => app.session.brush.eyedropper_sample_size = idx,
                    3 => app.session.brush.dodge_burn_range = idx as u8,
                    4 => app.session.type_opts.align = idx as u8,
                    5 => app.session.sel_opts.marquee_style = idx as u8,
                    6 => {
                        let families = [
                            "Helvetica Neue",
                            "SF Pro",
                            "Georgia",
                            "Menlo",
                            "Avenir",
                            "Futura",
                        ];
                        if let Some(&fam) = families.get(idx) {
                            app.session.type_opts.font_family = fam.to_string();
                        }
                    }
                    7 => {
                        app.session
                            .set_crop_aspect_preset(russet_ui_core::CropAspectPreset::from_index(idx));
                        app.invalidate_all_canvases();
                    }
                    _ => {}
                }
                app.refresh_status_bar();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(optExtraToggleChanged:))]
        fn opt_extra_toggle_changed(&self, sender: &NSButton) {
            let tag = sender.tag();
            let on = sender.state() != 0;
            with_mac_app(|app| {
                match tag {
                    1 => app.session.brush.clone_aligned = on,
                    2 => app.session.brush.sample_all_layers = on,
                    3 => app.session.sel_opts.contiguous = on,
                    4 => app.session.sel_opts.sample_all_layers = on,
                    5 => app.session.type_opts.bold = on,
                    6 => app.session.type_opts.italic = on,
                    7 => app.session.shape_opts.fill_enabled = on,
                    8 => app.session.shape_opts.stroke_enabled = on,
                    9 => app.move_auto_select = on,
                    10 => app.move_show_transform = on,
                    _ => {}
                }
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(optExtraSliderChanged:))]
        fn opt_extra_slider_changed(&self, sender: &NSSlider) {
            let tag = sender.tag();
            let v = sender.doubleValue() as f32;
            with_mac_app(|app| {
                match tag {
                    1 => app.session.type_opts.size_pt = v.clamp(8.0, 200.0),
                    2 => app.session.shape_opts.stroke_width = v.clamp(0.0, 40.0),
                    3 => app.session.shape_opts.polygon_sides = v.round().clamp(3.0, 24.0) as usize,
                    4 => app.session.brush.dodge_burn_exposure = (v / 100.0).clamp(0.01, 1.0),
                    5 => app.session.brush.flow = (v / 100.0).clamp(0.01, 1.0),
                    _ => {}
                }
                app.refresh_status_bar();
            });
        }

        // ── Channels & Actions Panel callbacks ─────────────────────────────────────────────
        #[unsafe(method(channelRowClicked:))]
        fn channel_row_clicked(&self, sender: &NSButton) {
            let row = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                let hints = app.session.channels_select_row(row);
                app.apply_hints(hints);
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(channelEyeClicked:))]
        fn channel_eye_clicked(&self, sender: &NSButton) {
            let row = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                let hints = app.session.channels_toggle_eye(row);
                app.apply_hints(hints);
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(channelSaveSelClicked:))]
        fn channel_save_sel_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let hints = app.session.channels_save_selection();
                app.apply_hints(hints);
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(channelLoadSelClicked:))]
        fn channel_load_sel_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let hints = app.session.channels_load_selected_as_selection();
                app.apply_hints(hints);
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(channelDeleteClicked:))]
        fn channel_delete_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let hints = app.session.channels_delete_selected();
                app.apply_hints(hints);
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(actionRowClicked:))]
        fn action_row_clicked(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                app.session.actions_panel.selected_flat_idx = idx;
                app.rebuild_dock_body();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(actionPlayClicked:))]
        fn action_play_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let hints = app.session.actions_play_selected();
                app.apply_hints(hints);
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(actionLoadAtnClicked:))]
        fn action_load_atn_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.run_load_atn_panel();
            });
        }

        #[unsafe(method(openGradientEditorClicked:))]
        fn open_gradient_editor_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let dh = app.session.open_dialog(DialogKind::GradientEditor);
                app.apply_hints(dh);
                app.sync_active_dialog();
            });
        }

        #[unsafe(method(layerRowClicked:))]
        fn layer_row_clicked(&self, sender: &NSButton) {
            let id = LayerId(sender.tag() as u64);
            let flags = NSEvent::modifierFlags_class();
            let shift = flags.contains(NSEventModifierFlags::Shift);
            let cmd = flags.contains(NSEventModifierFlags::Command);
            with_mac_app(|app| {
                app.session.select_layer(id, shift, cmd);
                app.rebuild_dock_body();
                app.invalidate_all_canvases();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(layerVisToggled:))]
        fn layer_vis_toggled(&self, sender: &NSButton) {
            let id = LayerId(sender.tag() as u64);
            let opt = NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Option);
            with_mac_app(|app| {
                if opt {
                    // Adobe Photoshop Option+Click on Layer Eye: Solo Layer (toggle)!
                    app.session.solo_layer_visibility(id);
                } else {
                    let current = app
                        .session
                        .active_tab_ref()
                        .and_then(|t| t.doc.layers.iter().find(|l| l.id == id))
                        .map(|l| l.visible)
                        .unwrap_or(true);
                    app.session.set_layer_visibility(id, !current);
                }
                app.rebuild_dock_body();
                app.refresh_status_bar();
                app.invalidate_all_canvases();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(layerOpacityChanged:))]
        fn layer_opacity_changed(&self, sender: &NSSlider) {
            let v = (sender.doubleValue() / 100.0).clamp(0.0, 1.0) as f32;
            with_mac_app(|app| {
                if let Some(id) = app
                    .session
                    .active_tab_ref()
                    .and_then(|t| t.doc.active_layer_id)
                {
                    app.session.set_layer_opacity(id, v);
                    app.invalidate_all_canvases();
                }
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(layerBlendChanged:))]
        fn layer_blend_changed(&self, sender: &NSPopUpButton) {
            let idx = sender.indexOfSelectedItem() as usize;
            let modes = blend_modes_list();
            if let Some(&mode) = modes.get(idx) {
                with_mac_app(|app| {
                    if let Some(id) = app
                        .session
                        .active_tab_ref()
                        .and_then(|t| t.doc.active_layer_id)
                    {
                        app.session.set_layer_blend_mode(id, mode);
                        app.invalidate_all_canvases();
                    }
                    app.restore_active_canvas_focus();
                });
            }
        }

        #[unsafe(method(layerGroupToggle:))]
        fn layer_group_toggle(&self, sender: &NSButton) {
            let id = LayerId(sender.tag() as u64);
            with_mac_app(|app| {
                app.session.toggle_group_expanded(id);
                app.rebuild_dock_body();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(layerMaskTargetClicked:))]
        fn layer_mask_target_clicked(&self, sender: &NSButton) {
            let id = LayerId(sender.tag() as u64);
            let opt = NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Option);
            with_mac_app(|app| {
                if opt {
                    app.session.select_layer(id, false, false);
                    app.session.toggle_layer_mask_enabled();
                } else {
                    let already_mask = app
                        .session
                        .active_tab_ref()
                        .is_some_and(|t| t.doc.active_layer_id == Some(id) && t.editing_mask);
                    app.session.select_layer_mask_target(id, !already_mask);
                }
                app.rebuild_dock_body();
                app.refresh_status_bar();
                app.invalidate_all_canvases();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(layerAdjMenuClicked:))]
        fn layer_adj_menu_clicked(&self, sender: &NSButton) {
            let menu = with_mac_app(|app| app.build_new_adj_layer_menu());
            if let Some(menu) = menu {
                let b = sender.bounds();
                menu.popUpMenuPositioningItem_atLocation_inView(
                    None,
                    NSPoint::new(0.0, b.size.height + 2.0),
                    Some(sender),
                );
            }
        }

        #[unsafe(method(layerActionClicked:))]
        fn layer_action_clicked(&self, sender: &NSButton) {
            let opt = NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Option);
            if sender.tag() == 1 && opt {
                // Option+Click New Layer (`+`) inserts new layer BELOW active layer!
                with_mac_app(|app| {
                    app.session.add_layer_below_active();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    app.restore_active_canvas_focus();
                });
                return;
            }
            if sender.tag() == 7 && opt {
                // Option+Click Mask (`Mask`) adds Hide All / Hide Selection mask!
                with_mac_app(|app| {
                    let (outcome, hints) = app.session.execute_command("ps.layer.layer_mask.hide_selection");
                    app.handle_command_outcome(outcome, hints);
                    app.restore_active_canvas_focus();
                });
                return;
            }
            let cmd = match sender.tag() {
                1 => "ps.layer.new.layer",
                2 => "layer.duplicate",
                3 => "layer.delete",
                4 => "ps.layer.arrange.bring_forward",
                5 => "ps.layer.arrange.send_backward",
                6 => "ps.layer.flatten_image",
                7 => "ps.layer.layer_mask.reveal_selection",
                8 => "ps.layer.group_layers",
                _ => return,
            };
            with_mac_app(|app| {
                let (outcome, hints) = app.session.execute_command(cmd);
                app.handle_command_outcome(outcome, hints);
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(adjustButtonClicked:))]
        fn adjust_button_clicked(&self, sender: &NSButton) {
            let idx = sender.tag() as usize;
            let list = quick_adjust_commands();
            if let Some(&(_, cmd)) = list.get(idx) {
                with_mac_app(|app| {
                    let (outcome, hints) = app.session.execute_command(cmd);
                    app.handle_command_outcome(outcome, hints);
                });
            }
        }

        #[unsafe(method(historyRowClicked:))]
        fn history_row_clicked(&self, sender: &NSButton) {
            let target_idx = sender.tag() as usize;
            with_mac_app(|app| {
                if let Some(tab) = app.session.active_tab_mut() {
                    if let Some(doc) = tab.history.jump_to(target_idx).cloned() {
                        tab.doc = doc;
                        tab.dirty = true;
                    }
                }
                app.refresh_chrome();
                app.invalidate_all_canvases();
                app.restore_active_canvas_focus();
            });
        }

        #[unsafe(method(swatchClicked:))]
        fn swatch_clicked(&self, sender: &NSButton) {
            let idx = sender.tag() as usize;
            let swatches = spectrum_swatches();
            if let Some(&rgb) = swatches.get(idx) {
                with_mac_app(|app| {
                    app.session.fg_color = rgb;
                    app.session.color_hsv = russet_ui_core::rgb_to_hsv(rgb);
                    app.refresh_chrome();
                    app.restore_active_canvas_focus();
                });
            }
        }

        // ── DialogRenderer callbacks ────────────────────────────────────────────────────────
        #[unsafe(method(dialogSliderChanged:))]
        fn dialog_slider_changed(&self, sender: &NSSlider) {
            let idx = sender.tag() as usize;
            let val = sender.doubleValue();
            with_mac_app(|app| app.on_dialog_control_changed(idx, ControlValue::Float(val)));
        }

        #[unsafe(method(dialogIntSliderChanged:))]
        fn dialog_int_slider_changed(&self, sender: &NSSlider) {
            let idx = sender.tag() as usize;
            let val = sender.doubleValue().round() as i64;
            with_mac_app(|app| app.on_dialog_control_changed(idx, ControlValue::Int(val)));
        }

        #[unsafe(method(dialogIntTextChanged:))]
        fn dialog_int_text_changed(&self, sender: &NSTextField) {
            let idx = sender.tag() as usize;
            let s = sender.stringValue().to_string();
            if let Ok(v) = s.trim().parse::<i64>() {
                with_mac_app(|app| app.on_dialog_control_changed(idx, ControlValue::Int(v)));
            }
        }

        #[unsafe(method(dialogFloatTextChanged:))]
        fn dialog_float_text_changed(&self, sender: &NSTextField) {
            let idx = sender.tag() as usize;
            let s = sender.stringValue().to_string();
            if let Ok(v) = s.trim().parse::<f64>() {
                with_mac_app(|app| app.on_dialog_control_changed(idx, ControlValue::Float(v)));
            }
        }

        #[unsafe(method(dialogResetClicked:))]
        fn dialog_reset_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let hints = app.session.reset_active_dialog();
                app.apply_hints(hints);
            });
        }

        #[unsafe(method(dialogSettingsCatClicked:))]
        fn dialog_settings_cat_clicked(&self, sender: &NSButton) {
            let cat = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                let hints = app
                    .session
                    .set_dialog_value("category", ControlValue::Choice(cat));
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..hints
                });
            });
        }

        #[unsafe(method(dialogTourSelectTrack:))]
        fn dialog_tour_select_track(&self, sender: &NSButton) {
            let route = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                let _ = app
                    .session
                    .set_dialog_value("tour_route", ControlValue::Choice(route));
                let hints = app
                    .session
                    .set_dialog_value("tour_step", ControlValue::Choice(0));
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..hints
                });
            });
        }

        #[unsafe(method(dialogTourSelectStep:))]
        fn dialog_tour_select_step(&self, sender: &NSButton) {
            let step = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                let hints = app
                    .session
                    .set_dialog_value("tour_step", ControlValue::Choice(step));
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..hints
                });
            });
        }

        #[unsafe(method(dialogTourBack:))]
        fn dialog_tour_back(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let step = app
                    .session
                    .active_dialog
                    .as_ref()
                    .map(|d| d.choice("tour_step", 0))
                    .unwrap_or(0);
                let hints = if step == 0 {
                    app.session
                        .set_dialog_value("tour_route", ControlValue::Choice(0))
                } else {
                    app.session
                        .set_dialog_value("tour_step", ControlValue::Choice(step - 1))
                };
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..hints
                });
            });
        }

        #[unsafe(method(dialogTourNext:))]
        fn dialog_tour_next(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let step = app
                    .session
                    .active_dialog
                    .as_ref()
                    .map(|d| d.choice("tour_step", 0))
                    .unwrap_or(0);
                let hints = app
                    .session
                    .set_dialog_value("tour_step", ControlValue::Choice(step + 1));
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..hints
                });
            });
        }

        #[unsafe(method(dialogTourPractice:))]
        fn dialog_tour_practice(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let _ = app.session.new_document(
                    "Practice Studio",
                    1200,
                    800,
                    russet_core::PixelDepth::U8,
                    [28, 36, 52, 255],
                );
                app.apply_hints(UpdateHints {
                    redraw_canvas: true,
                    update_cursor: true,
                    sync_panels: true,
                    sync_tabs: true,
                    sync_menus: true,
                    sync_dialogs: false,
                });
            });
        }

        #[unsafe(method(dialogTourHelp:))]
        fn dialog_tour_help(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.dispatch_command("ps.help.photoshop_help");
            });
        }

        #[unsafe(method(flowchartAddNode:))]
        fn flowchart_add_node(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                if let Some(&kind) = russet_ui_core::FlowNodeKind::ALL.get(idx) {
                    app.session.flowchart_add_node(kind);
                    app.apply_hints(UpdateHints {
                        sync_dialogs: true,
                        ..Default::default()
                    });
                }
            });
        }

        #[unsafe(method(flowchartAddNodePopup:))]
        fn flowchart_add_node_popup(&self, sender: &NSPopUpButton) {
            let sel_idx = sender.indexOfSelectedItem();
            if sel_idx >= 1 {
                let idx = sel_idx as usize;
                with_mac_app(|app| {
                    if let Some(&kind) = russet_ui_core::FlowNodeKind::ALL.get(idx) {
                        app.session.flowchart_add_node(kind);
                        app.apply_hints(UpdateHints {
                            sync_dialogs: true,
                            ..Default::default()
                        });
                    }
                });
            }
        }

        #[unsafe(method(flowchartVarNameChanged:))]
        fn flowchart_var_name_changed(&self, sender: &NSTextField) {
            let id = sender.tag().max(0) as u64;
            let name = sender.stringValue().to_string();
            with_mac_app(|app| {
                app.session.flowchart_set_variable_name(id, name);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartParamSliderChanged:))]
        fn flowchart_param_slider_changed(&self, sender: &NSSlider) {
            let packed = sender.tag().max(0) as usize;
            let id = (packed >> 8) as u64;
            let param_idx = packed & 0xFF;
            let val = sender.doubleValue();
            with_mac_app(|app| {
                app.session.flowchart_set_param_by_index(id, param_idx, val);
                if app
                    .session
                    .flowchart
                    .node(id)
                    .is_some_and(|n| n.kind == russet_ui_core::FlowNodeKind::Axon)
                {
                    app.session.flowchart_refresh_selected_axon_preview();
                }
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartSelectNode:))]
        fn flowchart_select_node(&self, sender: &NSButton) {
            let id = sender.tag().max(0) as u64;
            with_mac_app(|app| {
                app.session.flowchart_selected_node = Some(id);
                app.session.flowchart_refresh_selected_axon_preview();
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartSelectInPort:))]
        fn flowchart_select_in_port(&self, sender: &NSButton) {
            let id = sender.tag().max(0) as u64;
            with_mac_app(|app| {
                app.session.flowchart_select_port(russet_ui_core::FlowPortSelection {
                    node_id: id,
                    is_output: false,
                });
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartSelectOutPort:))]
        fn flowchart_select_out_port(&self, sender: &NSButton) {
            let id = sender.tag().max(0) as u64;
            with_mac_app(|app| {
                app.session.flowchart_select_port(russet_ui_core::FlowPortSelection {
                    node_id: id,
                    is_output: true,
                });
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartApplySuggestion:))]
        fn flowchart_apply_suggestion(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                app.session.flowchart_apply_suggestion(idx);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartToggleSuggestions:))]
        fn flowchart_toggle_suggestions(&self, sender: &NSButton) {
            let enabled = sender.state() == NSControlStateValueOn;
            with_mac_app(|app| {
                app.session.flowchart_toggle_suggestions(enabled);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartToggleAiBuilder:))]
        fn flowchart_toggle_ai_builder(&self, sender: &NSButton) {
            let enabled = sender.state() == NSControlStateValueOn;
            if !enabled {
                voice_mic::set_voice_listening(false);
            }
            with_mac_app(|app| {
                app.session.flowchart_toggle_ai_builder(enabled);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartToggleVoice:))]
        fn flowchart_toggle_voice(&self, _sender: &AnyObject) {
            let start = with_mac_app(|app| {
                let next = !app.session.flowchart_voice_listening;
                app.session.flowchart_voice_listening = next;
                app.session.flowchart_voice_status = if next {
                    Some("Requesting Speech & Microphone permission…".into())
                } else {
                    None
                };
                app.session.flowchart_revision += 1;
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
                next
            })
            .unwrap_or(false);
            voice_mic::set_voice_listening(start);
        }

        #[unsafe(method(flowchartCreateAxon:))]
        fn flowchart_create_axon(&self, _sender: &AnyObject) {
            let req_opt = with_mac_app(|app| {
                let live = app
                    .active_dialog_panel
                    .as_ref()
                    .and_then(|p| p.flowchart_prompt_field.as_ref())
                    .map(|f| f.stringValue().to_string())
                    .unwrap_or_else(|| app.session.flowchart_ai_prompt.clone());
                let trimmed = live.trim().to_string();
                if trimmed.is_empty() {
                    return None;
                }
                app.session.flowchart_ai_prompt = trimmed.clone();
                app.session.flowchart_creating_axon = true;
                app.session.flowchart_status =
                    "Axon deriving compiled algorithm once via AI Settings…".into();
                app.session.flowchart_revision += 1;
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
                Some(trimmed)
            })
            .flatten();
            if let Some(req) = req_opt {
                voice_mic::spawn_cloud_ai_axon_derive(req);
            }
        }

        #[unsafe(method(flowchartAddPendingAxon:))]
        fn flowchart_add_pending_axon(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.session.flowchart_add_pending_axon();
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartDismissPendingAxon:))]
        fn flowchart_dismiss_pending_axon(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.session.flowchart_dismiss_pending_axon();
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartRunSelectedAxon:))]
        fn flowchart_run_selected_axon(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let _ = app.session.run_selected_axon_on_active();
                app.apply_hints(UpdateHints::all());
            });
        }

        #[unsafe(method(flowchartRefineAi:))]
        fn flowchart_refine_ai(&self, _sender: &AnyObject) {
            let prompt_opt = with_mac_app(|app| {
                let live = app
                    .active_dialog_panel
                    .as_ref()
                    .and_then(|p| p.flowchart_prompt_field.as_ref())
                    .map(|f| f.stringValue().to_string())
                    .unwrap_or_else(|| app.session.flowchart_ai_prompt.clone());
                let trimmed = live.trim().to_string();
                if trimmed.is_empty() {
                    return None;
                }
                if russet_ui_core::AxonSynthesizer::requires_axon(&trimmed) {
                    app.session.flowchart_ai_prompt = trimmed.clone();
                    app.session.flowchart_creating_axon = true;
                    app.session.flowchart_status =
                        "Axon deriving compiled algorithm once via AI Settings…".into();
                    app.session.flowchart_revision += 1;
                    app.apply_hints(UpdateHints {
                        sync_dialogs: true,
                        ..Default::default()
                    });
                    return Some((true, trimmed));
                }
                app.session.flowchart_apply_ai_prompt_live(trimmed.clone());
                app.session.flowchart_ai_refining = true;
                app.session.flowchart_status =
                    "Refining workflow with configured AI Settings…".into();
                app.session.flowchart_revision += 1;
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
                Some((false, trimmed))
            })
            .flatten();
            if let Some((is_axon, prompt)) = prompt_opt {
                if is_axon {
                    voice_mic::spawn_cloud_ai_axon_derive(prompt);
                } else {
                    voice_mic::spawn_cloud_ai_workflow_refine(prompt);
                }
            }
        }

        #[unsafe(method(flowchartOpenAiSettings:))]
        fn flowchart_open_ai_settings(&self, _sender: &AnyObject) {
            voice_mic::set_voice_listening(false);
            with_mac_app(|app| {
                app.session.flowchart_voice_listening = false;
                app.dispatch_command("app.settings_ai");
            });
        }

        #[unsafe(method(flowchartPlayWalkthrough:))]
        fn flowchart_play_walkthrough(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.session.flowchart_start_walkthrough();
                app.apply_hints(UpdateHints::all());
            });
        }

        #[unsafe(method(flowchartSkipWalkthrough:))]
        fn flowchart_skip_walkthrough(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.session.flowchart_dismiss_walkthrough_prompt();
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartRunFlow:))]
        fn flowchart_run_flow(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let g = app.session.flowchart.clone();
                match app.session.start_flowchart_live_run(
                    g,
                    russet_ui_core::session::FlowchartRunOrigin::Flowchart,
                ) {
                    Ok(hints) => app.apply_hints(hints),
                    Err(e) => {
                        app.session.flowchart_status = format!("Flowchart error: {e}");
                        app.session.flowchart_revision += 1;
                        app.apply_hints(UpdateHints::all());
                    }
                }
            });
        }

        #[unsafe(method(flowchartCopyJsx:))]
        fn flowchart_copy_jsx(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let _ = app.session.flowchart_export_jsx();
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartOpenScriptStudio:))]
        fn flowchart_open_script_studio(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.dispatch_command("ps.file.scripts.studio");
            });
        }

        #[unsafe(method(scriptStudioSetFilter:))]
        fn script_studio_set_filter(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            let flt = russet_ui_core::ScriptStudioFilter::ALL
                .get(idx)
                .copied()
                .unwrap_or(russet_ui_core::ScriptStudioFilter::All);
            with_mac_app(|app| {
                app.session.script_studio_set_filter(flt);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(scriptStudioSelectItem:))]
        fn script_studio_select_item(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                app.session.script_studio_select_by_filtered_index(idx);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(scriptStudioParamSlider:))]
        fn script_studio_param_slider(&self, sender: &NSSlider) {
            let idx = sender.tag().max(0) as usize;
            let val = sender.doubleValue();
            with_mac_app(|app| {
                app.session.script_studio_update_param_slider(idx, val);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(scriptStudioParamToggle:))]
        fn script_studio_param_toggle(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            let val = sender.state() == NSControlStateValueOn;
            with_mac_app(|app| {
                app.session.script_studio_update_param_toggle(idx, val);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(scriptStudioParamChoice:))]
        fn script_studio_param_choice(&self, sender: &NSPopUpButton) {
            let idx = sender.tag().max(0) as usize;
            let sel = sender.indexOfSelectedItem().max(0) as usize;
            with_mac_app(|app| {
                app.session.script_studio_update_param_choice(idx, sel);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(scriptStudioToggleCode:))]
        fn script_studio_toggle_code(&self, sender: &NSButton) {
            let show = sender.state() == NSControlStateValueOn;
            with_mac_app(|app| {
                app.session.script_studio_show_code = show;
                app.session.script_studio_revision += 1;
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(scriptStudioOpenFile:))]
        fn script_studio_open_file(&self, _sender: &AnyObject) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let panel = NSOpenPanel::openPanel(mtm);
            panel.setCanChooseFiles(true);
            panel.setCanChooseDirectories(false);
            panel.setAllowsMultipleSelection(false);
            if panel.runModal() == NSModalResponseOK {
                if let Some(url) = panel.URL() {
                    if let Some(path_str) = url.path().map(|p| p.to_string()) {
                        with_mac_app(|app| {
                            app.session
                                .script_studio_open_file(std::path::Path::new(&path_str));
                            app.apply_hints(UpdateHints {
                                sync_dialogs: true,
                                ..Default::default()
                            });
                        });
                    }
                }
            }
        }

        #[unsafe(method(scriptStudioSaveFile:))]
        fn script_studio_save_file(&self, _sender: &AnyObject) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let info = with_mac_app(|app| {
                app.session
                    .script_studio_selected_item()
                    .map(|i| (i.name.clone(), i.kind.file_extension().to_string(), i.source.clone()))
            })
            .flatten();
            let Some((name, ext, src)) = info else {
                return;
            };
            let panel = NSSavePanel::savePanel(mtm);
            let clean = name.replace([':', ' '], "_");
            let suggested = if clean.ends_with(&format!(".{ext}")) {
                clean
            } else {
                format!("{clean}.{ext}")
            };
            panel.setNameFieldStringValue(&NSString::from_str(&suggested));
            if panel.runModal() == NSModalResponseOK {
                if let Some(url) = panel.URL() {
                    if let Some(path_str) = url.path().map(|p| p.to_string()) {
                        let res = std::fs::write(&path_str, src);
                        with_mac_app(|app| {
                            app.session.script_studio_console = match res {
                                Ok(()) => format!("Saved script to {path_str}."),
                                Err(e) => format!("Save failed: {e}"),
                            };
                            app.session.script_studio_revision += 1;
                            app.apply_hints(UpdateHints {
                                sync_dialogs: true,
                                ..Default::default()
                            });
                        });
                    }
                }
            }
        }

        #[unsafe(method(scriptStudioOpenFlowchart:))]
        fn script_studio_open_flowchart(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.dispatch_command("window.workflow_flowchart");
            });
        }

        #[unsafe(method(scriptStudioRunSelected:))]
        fn script_studio_run_selected(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                let hints = app.session.script_studio_run_selected();
                app.apply_hints(hints);
            });
        }

        #[unsafe(method(flowchartRemoveNode:))]
        fn flowchart_remove_node(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                app.session.flowchart_remove_selected_node();
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(flowchartVarSliderChanged:))]
        fn flowchart_var_slider_changed(&self, sender: &NSSlider) {
            let id = sender.tag().max(0) as u64;
            let val = sender.doubleValue();
            with_mac_app(|app| {
                app.session.flowchart_set_variable_value(id, val);
                app.apply_hints(UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                });
            });
        }

        #[unsafe(method(dialogToggleChanged:))]
        fn dialog_toggle_changed(&self, sender: &NSButton) {
            let idx = sender.tag() as usize;
            let val = sender.state() == NSControlStateValueOn;
            with_mac_app(|app| app.on_dialog_control_changed(idx, ControlValue::Bool(val)));
        }

        #[unsafe(method(dialogDropdownChanged:))]
        fn dialog_dropdown_changed(&self, sender: &NSPopUpButton) {
            let idx = sender.tag() as usize;
            let sel_i = sender.indexOfSelectedItem().max(0) as usize;
            with_mac_app(|app| app.on_dialog_control_changed(idx, ControlValue::Choice(sel_i)));
        }

        #[unsafe(method(dialogTextChanged:))]
        fn dialog_text_changed(&self, sender: &NSTextField) {
            let idx = sender.tag() as usize;
            let val = sender.stringValue().to_string();
            with_mac_app(|app| app.on_dialog_control_changed(idx, ControlValue::Text(val)));
        }

        #[unsafe(method(dialogColorChanged:))]
        fn dialog_color_changed(&self, sender: &NSColorWell) {
            let idx = sender.tag() as usize;
            let rgb = nscolor_to_rgb8(&sender.color());
            with_mac_app(|app| app.on_dialog_control_changed(idx, ControlValue::Rgb(rgb)));
        }

        #[unsafe(method(dialogPreviewToggled:))]
        fn dialog_preview_toggled(&self, sender: &NSButton) {
            let on = sender.state() == NSControlStateValueOn;
            with_mac_app(|app| {
                let hints = app.session.set_dialog_preview(on);
                app.apply_hints(hints);
            });
        }

        #[unsafe(method(dialogCancelClicked:))]
        fn dialog_cancel_clicked(&self, _sender: &AnyObject) {
            cancel_dialog_panel_safe();
        }

        #[unsafe(method(dialogOkClicked:))]
        fn dialog_ok_clicked(&self, _sender: &AnyObject) {
            commit_dialog_panel_safe();
        }

        #[unsafe(method(menuWindowDocSelected:))]
        fn menu_window_doc_selected(&self, sender: &NSMenuItem) {
            let tag = sender.tag();
            if tag >= 90_000 {
                let idx = (tag - 90_000) as usize;
                let to_reveal = with_mac_app(|app| {
                    if idx < app.session.tabs.len() {
                        app.session.active_tab = idx;
                        app.session.set_home_visible(false);
                        let uid = app.session.tabs[idx].uid;
                        let is_floating = app.session.tabs[idx].floating;
                        app.floating_hidden_with_main.retain(|&u| u != uid);
                        app.apply_hints(UpdateHints::all());
                        let main_win = app
                            .main_window
                            .isMiniaturized()
                            .then(|| app.main_window.clone());
                        let float_win = if is_floating {
                            app.floating_windows.get(&uid).map(|e| e.window.clone())
                        } else {
                            None
                        };
                        return Some((main_win, float_win, is_floating, uid));
                    }
                    None
                })
                .flatten();
                if let Some((main_win, float_win, is_floating, uid)) = to_reveal {
                    if let Some(mw) = main_win {
                        mw.deminiaturize(None);
                    }
                    if let Some(fw) = float_win {
                        if fw.isMiniaturized() {
                            fw.deminiaturize(None);
                        }
                    }
                    with_mac_app(|app| {
                        app.keep_floating_windows_above_main();
                        if is_floating {
                            if let Some(entry) = app.floating_windows.get(&uid) {
                                entry.window.makeKeyAndOrderFront(None);
                                let _ = entry.window.makeFirstResponder(Some(&entry.canvas));
                            }
                        } else {
                            app.main_window.makeKeyAndOrderFront(None);
                            let _ = app.main_window.makeFirstResponder(Some(&app.main_canvas));
                        }
                    });
                }
            }
        }

        #[unsafe(method(menuRecentFileSelected:))]
        fn menu_recent_file_selected(&self, sender: &NSMenuItem) {
            let idx = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                if let Some(entry) = app.session.recent_files.items.get(idx).cloned() {
                    let _ = app.session.open_file(&entry.path);
                    app.session.set_home_visible(false);
                    app.apply_hints(UpdateHints::all());
                }
            });
        }

        #[unsafe(method(windowDidMoveNotification:))]
        fn window_did_move_notification(&self, note: &NSNotification) {
            let Some(obj) = note.object() else { return };
            let obj_ptr = Retained::as_ptr(&obj) as usize;
            with_mac_app(|app| {
                if obj_ptr == Retained::as_ptr(&app.main_window) as usize {
                    app.persist_main_window_frame();
                } else {
                    app.on_floating_window_did_move(obj_ptr);
                }
            });
        }

        #[unsafe(method(windowDidResizeNotification:))]
        fn window_did_resize_notification(&self, note: &NSNotification) {
            let Some(obj) = note.object() else { return };
            let obj_ptr = Retained::as_ptr(&obj) as usize;
            with_mac_app(|app| {
                if obj_ptr == Retained::as_ptr(&app.main_window) as usize {
                    app.persist_main_window_frame();
                }
            });
        }

        #[unsafe(method(windowDidDeminiaturizeNotification:))]
        fn window_did_deminiaturize_notification(&self, note: &NSNotification) {
            let obj = note.object();
            with_mac_app(|app| {
                if let Some(ref obj) = obj {
                    let obj_ptr = Retained::as_ptr(obj) as usize;
                    let main_ptr = Retained::as_ptr(&app.main_window) as usize;
                    if obj_ptr == main_ptr {
                        app.restore_floating_after_main_deminiaturize();
                        return;
                    }
                    let matched_uid = app
                        .floating_windows
                        .iter()
                        .find(|(_, e)| Retained::as_ptr(&e.window) as usize == obj_ptr)
                        .map(|(&uid, _)| uid);
                    if let Some(uid) = matched_uid {
                        app.on_floating_window_did_deminiaturize(uid);
                        return;
                    }
                }
                app.keep_floating_windows_above_main();
            });
        }

        #[unsafe(method(homeClicked:))]
        fn home_clicked(&self, _sender: &AnyObject) {
            let to_hide = with_mac_app(|app| {
                app.session.set_home_visible(true);
                let wins = app.collect_floating_to_hide_with_main();
                app.refresh_chrome();
                wins
            })
            .unwrap_or_default();
            for win in to_hide {
                if let Some(parent) = win.parentWindow() {
                    parent.removeChildWindow(&win);
                }
                win.orderOut(None);
            }
        }

        #[unsafe(method(canvasVScrollerChanged:))]
        fn canvas_v_scroller_changed(&self, sender: &NSScroller) {
            let uid = sender.tag().max(0) as u64;
            with_mac_app(|app| {
                app.on_canvas_scroller_changed(uid, true, sender);
            });
        }

        #[unsafe(method(canvasHScrollerChanged:))]
        fn canvas_h_scroller_changed(&self, sender: &NSScroller) {
            let uid = sender.tag().max(0) as u64;
            with_mac_app(|app| {
                app.on_canvas_scroller_changed(uid, false, sender);
            });
        }

        #[unsafe(method(ctxBarClicked:))]
        fn ctx_bar_clicked(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            with_mac_app(|app| {
                if let Some(cmd) = app.ctx_bar_cmds.get(idx).cloned() {
                    let (outcome, hints) = app.session.execute_command(&cmd);
                    app.handle_command_outcome(outcome, hints);
                }
            });
        }

        #[unsafe(method(antsTick:))]
        fn ants_tick(&self, _timer: &NSTimer) {
            let finished_splash = with_mac_app(|app| {
                app.tick_ants();
                // Real-time AI Workflow Builder typing sync (50 Hz, zero-lag rebuild preserving focus)
                if let Some(live_prompt) = app
                    .active_dialog_panel
                    .as_ref()
                    .filter(|p| p.kind == DialogKind::WorkflowFlowchart)
                    .and_then(|p| p.flowchart_prompt_field.as_ref())
                    .map(|f| f.stringValue().to_string())
                {
                    if live_prompt != app.session.flowchart_ai_prompt {
                        app.session.flowchart_apply_ai_prompt_live(live_prompt);
                        app.apply_hints(UpdateHints {
                            sync_dialogs: true,
                            ..Default::default()
                        });
                    }
                }
                // Drain live macOS Speech Recognition voice updates
                if let Some(vu) = voice_mic::take_pending_voice_update() {
                    app.session.flowchart_voice_listening = vu.is_listening;
                    app.session.flowchart_voice_status = vu.status;
                    let mut hints = UpdateHints {
                        sync_dialogs: true,
                        ..Default::default()
                    };
                    if let Some(spoken) = vu.transcript {
                        let cmd = russet_ui_core::AiWorkflowPlanner::voice_command(&spoken);
                        let cleaned =
                            russet_ui_core::AiWorkflowPlanner::clean_voice_prompt(&spoken);
                        if !cleaned.is_empty() {
                            app.session.flowchart_apply_ai_prompt_live(cleaned);
                        }
                        if let Some(c) = cmd {
                            match c {
                                russet_ui_core::VoiceWorkflowCommand::RunFlow => {
                                    voice_mic::set_voice_listening(false);
                                    app.session.flowchart_voice_listening = false;
                                    let _ = app.session.run_flowchart_on_active();
                                    hints = UpdateHints::all();
                                }
                                russet_ui_core::VoiceWorkflowCommand::ClearFlow => {
                                    voice_mic::set_voice_listening(false);
                                    app.session.flowchart_voice_listening = false;
                                    app.session.flowchart_reset_to_starter();
                                }
                                russet_ui_core::VoiceWorkflowCommand::ExportScript => {
                                    let _ = app.session.flowchart_export_jsx();
                                }
                                russet_ui_core::VoiceWorkflowCommand::StopListening => {
                                    voice_mic::set_voice_listening(false);
                                    app.session.flowchart_voice_listening = false;
                                    app.session.flowchart_voice_status = None;
                                }
                            }
                        }
                    }
                    app.session.flowchart_revision += 1;
                    app.apply_hints(hints);
                }
                // Drain compiled Axon algorithm derivation result
                if let Some(axon_prog) = voice_mic::take_pending_axon_derive() {
                    app.session.flowchart_set_pending_axon(axon_prog);
                    app.apply_hints(UpdateHints {
                        sync_dialogs: true,
                        ..Default::default()
                    });
                }
                // Drain optional Cloud AI refinement result
                if let Some(res) = voice_mic::take_pending_cloud_ai_result() {
                    app.session.flowchart_ai_refining = false;
                    match res {
                        Ok(plan) => app.session.flowchart_apply_cloud_plan(plan),
                        Err(msg) => {
                            app.session.flowchart_status = msg;
                            app.session.flowchart_revision += 1;
                        }
                    }
                    app.apply_hints(UpdateHints {
                        sync_dialogs: true,
                        ..Default::default()
                    });
                }
                if let Some(hints) = app.session.flowchart_tick_walkthrough() {
                    app.apply_hints(hints);
                }
                if let Some(hints) = app.session.flowchart_tick_live_run() {
                    app.apply_hints(hints);
                }
                app.tick_splash_fade()
            })
            .flatten();
            if let Some((panel, main_window)) = finished_splash {
                panel.ivars().is_closing.set(true);
                panel.orderOut(None);
                main_window.makeKeyAndOrderFront(None);
            }
            let pending_update = PENDING_UPDATE_RESULT
                .try_lock()
                .ok()
                .and_then(|mut g| g.take());
            if let Some((manual, result)) = pending_update {
                if let Some(mtm) = MainThreadMarker::new() {
                    handle_completed_update_check(mtm, manual, result);
                }
            }
            let pending_install = PENDING_INSTALL_RESULT
                .try_lock()
                .ok()
                .and_then(|mut g| g.take());
            if let Some((interactive, result)) = pending_install {
                if let Some(mtm) = MainThreadMarker::new() {
                    handle_completed_update_install(mtm, interactive, result);
                }
            }
        }
    }
);

pub(super) struct SaveFormatTargetIvars {
    panel: Retained<NSSavePanel>,
    popup: Retained<NSPopUpButton>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetSaveFormatTarget"]
    #[ivars = SaveFormatTargetIvars]
    pub(super) struct RussetSaveFormatTarget;

    impl RussetSaveFormatTarget {
        #[unsafe(method(formatChanged:))]
        fn format_changed(&self, _sender: Option<&AnyObject>) {
            let idx = (self.ivars().popup.indexOfSelectedItem().max(0) as usize)
                .min(SAVE_FORMAT_CHOICES.len() - 1);
            let ext = SAVE_FORMAT_CHOICES[idx].1;
            let current = self.ivars().panel.nameFieldStringValue().to_string();
            let stem = stem_without_ext(&current);
            let next = format!("{stem}.{ext}");
            self.ivars()
                .panel
                .setNameFieldStringValue(&NSString::from_str(&next));
        }
    }
);

impl RussetSaveFormatTarget {
    pub(super) fn new(
        mtm: MainThreadMarker,
        panel: Retained<NSSavePanel>,
        popup: Retained<NSPopUpButton>,
    ) -> Retained<Self> {
        let this = mtm
            .alloc::<Self>()
            .set_ivars(SaveFormatTargetIvars { panel, popup });
        unsafe { msg_send![super(this), init] }
    }
}
