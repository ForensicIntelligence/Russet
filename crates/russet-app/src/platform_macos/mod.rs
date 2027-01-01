//! Native macOS AppKit shell for Russet (Wave N2).
//!
//! Zero Electron, zero WebView, zero egui. Pure Rust driving Apple AppKit (`NSApplication`,
//! `NSWindow`, `NSPanel`, `NSMenu`, `NSView`, CoreGraphics, SF Symbols, native trackpad
//! gestures, and child-window floating documents) backed by `russet-ui-core::RussetSession`.

mod canvas_view;
mod cursors;
mod dialogs;
mod home_and_new;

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
                match install_release_update(&rel) {
                    Ok(InstallAction::Relaunching(_)) => {
                        let ns_app = NSApplication::sharedApplication(mtm);
                        ns_app.terminate(None);
                    }
                    Ok(InstallAction::OpenedBrowser(_)) => {}
                    Err(err) => {
                        with_mac_app(|app| {
                            app.session.status_message = format!("Auto-update failed: {err}");
                            app.refresh_chrome();
                        });
                    }
                }
                return;
            }
            if manual {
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
                        match install_release_update(&rel) {
                            Ok(InstallAction::Relaunching(_)) => {
                                let ns_app = NSApplication::sharedApplication(mtm);
                                ns_app.terminate(None);
                            }
                            Ok(InstallAction::OpenedBrowser(_)) => {}
                            Err(err) => {
                                let err_alert = NSAlert::new(mtm);
                                err_alert.setAlertStyle(NSAlertStyle::Warning);
                                err_alert.setMessageText(&NSString::from_str("Update Failed"));
                                err_alert.setInformativeText(&NSString::from_str(&err));
                                err_alert.addButtonWithTitle(&NSString::from_str("OK"));
                                let _ = err_alert.runModal();
                            }
                        }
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

/// Native macOS AppKit host bridge for Adobe Photoshop ExtendScript (`.jsx`):
/// powers `alert()`, `confirm()`, `prompt()`, `File.openDialog()`, `File.saveDialog()`,
/// `Folder.selectDialog()`, and interactive `ScriptUI` (`new Window("dialog", ...)`).
struct MacScriptHostCallbacks;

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

fn open_external_files_from_macos(paths: Vec<PathBuf>) {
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

const SPLASH_PERSIST_DURATION_SECS: f64 = 3.0;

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
fn event_dismisses_splash(event: &NSEvent) -> bool {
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

fn new_flipped_view(mtm: MainThreadMarker, frame: NSRect) -> Retained<RussetFlippedView> {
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

fn render_hsb_2d_square(w: u32, h: u32, hsv: (f32, f32, f32)) -> Vec<u8> {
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
            let _: () = unsafe { msg_send![super(self), mouseDown: event] };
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
                _ => return,
            };
            with_mac_app(|app| {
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
        }
    }
);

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
        resp == NSAlertSecondButtonReturn
    }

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

    fn on_menu_tag(&mut self, tag: usize) {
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

    fn select_tool_group(&mut self, group_idx: usize) {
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
                }
            };
            if needs_rebuild {
                let preserved_origin = self
                    .active_dialog_panel
                    .as_ref()
                    .filter(|old| old.kind == dlg.spec.kind)
                    .map(|old| old.panel.frame().origin);
                if let Some(old) = self.active_dialog_panel.take() {
                    old.panel.ivars().is_closing.set(true);
                    old.panel.orderOut(None);
                }
                let panel = build_native_dialog_panel(
                    self.mtm,
                    &self.main_window,
                    dlg,
                    &self.target,
                    preserved_origin,
                );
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

    fn on_dialog_control_changed(&mut self, ctrl_idx: usize, value: ControlValue) {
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

    fn run_open_panel(&mut self, multi: bool) {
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

    fn run_load_atn_panel(&mut self) {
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

    fn run_script_file_panel(&mut self) {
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

    fn run_plugin_file_panel(&mut self) {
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

    fn run_save_panel(&mut self, suggested_name: &str) {
        self.run_save_panel_inner(suggested_name, None);
    }

    fn run_save_panel_inner(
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

    pub fn layout_all(&self) {
        let bounds = self.root_view.bounds();
        let w = bounds.size.width.max(400.0);
        let h = bounds.size.height.max(300.0);

        let menu_h = if self.session.menu_prefs.show_in_app_menu {
            24.0
        } else {
            0.0
        };
        let opt_h = if self.session.show_options_bar {
            36.0
        } else {
            0.0
        };
        let tab_h = 28.0;
        let status_h = 24.0;
        let rail_w = if self.session.show_tools_rail {
            if self.session.double_column_rail {
                78.0
            } else {
                46.0
            }
        } else {
            0.0
        };
        let dock_w = if self.session.show_right_dock {
            276.0
        } else {
            0.0
        };
        let timeline_h = if self.session.show_timeline {
            108.0
        } else {
            0.0
        };

        self.in_app_menu_bar
            .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, menu_h)));
        self.options_bar.setFrame(NSRect::new(
            NSPoint::new(0.0, menu_h),
            NSSize::new(w, opt_h),
        ));
        self.options_bar.setHidden(!self.session.show_options_bar);

        let body_y = menu_h + opt_h;
        let body_h = (h - body_y - status_h).max(100.0);

        self.tool_rail.setFrame(NSRect::new(
            NSPoint::new(0.0, body_y),
            NSSize::new(rail_w, body_h),
        ));
        self.tool_rail.setHidden(!self.session.show_tools_rail);
        self.rail_bg.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(rail_w, body_h.max(2400.0)),
        ));
        self.layout_tool_rail_items();

        let center_w = (w - rail_w - dock_w).max(160.0);
        self.tab_bar.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y),
            NSSize::new(center_w, tab_h),
        ));
        self.dock_drop_bar.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y),
            NSSize::new(center_w, tab_h),
        ));
        let sb = 14.0;
        let canvas_w = (center_w - sb).max(80.0);
        let canvas_h = (body_h - tab_h - timeline_h - sb).max(80.0);
        self.main_canvas.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y + tab_h),
            NSSize::new(canvas_w, canvas_h),
        ));
        self.main_v_scroller.setFrame(NSRect::new(
            NSPoint::new(rail_w + canvas_w, body_y + tab_h),
            NSSize::new(sb, canvas_h),
        ));
        self.main_h_scroller.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y + tab_h + canvas_h),
            NSSize::new(canvas_w, sb),
        ));
        self.main_scroll_corner.setFrame(NSRect::new(
            NSPoint::new(rail_w + canvas_w, body_y + tab_h + canvas_h),
            NSSize::new(sb, sb),
        ));
        self.sync_scrollbars();
        self.timeline_dock.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y + body_h - timeline_h),
            NSSize::new(center_w, timeline_h),
        ));
        self.timeline_dock.setHidden(!self.session.show_timeline);

        self.dock_container.setFrame(NSRect::new(
            NSPoint::new(rail_w + center_w, body_y),
            NSSize::new(dock_w, body_h),
        ));
        self.dock_container.setHidden(!self.session.show_right_dock);

        // 3-Pane Stacked Right Dock (Photoshop 27.2.0 / Photato layout)
        let top_h = (body_h * 0.28).clamp(176.0, 214.0);
        let mid_h = (body_h * 0.28).clamp(176.0, 220.0);
        let bot_y = top_h + mid_h;
        let bot_h = (body_h - bot_y).max(160.0);
        let seg_w = (dock_w - 14.0).max(20.0);

        self.dock_top_seg.setFrame(NSRect::new(
            NSPoint::new(7.0, 4.0),
            NSSize::new(seg_w, 22.0),
        ));
        self.dock_top_body.setFrame(NSRect::new(
            NSPoint::new(0.0, 28.0),
            NSSize::new(dock_w, (top_h - 30.0).max(40.0)),
        ));

        self.dock_mid_seg.setFrame(NSRect::new(
            NSPoint::new(7.0, top_h + 4.0),
            NSSize::new(seg_w, 22.0),
        ));
        self.dock_mid_body.setFrame(NSRect::new(
            NSPoint::new(0.0, top_h + 28.0),
            NSSize::new(dock_w, (mid_h - 30.0).max(40.0)),
        ));

        self.dock_bot_seg.setFrame(NSRect::new(
            NSPoint::new(7.0, bot_y + 4.0),
            NSSize::new(seg_w, 22.0),
        ));
        self.dock_bot_body.setFrame(NSRect::new(
            NSPoint::new(0.0, bot_y + 28.0),
            NSSize::new(dock_w, (bot_h - 30.0).max(60.0)),
        ));

        self.status_bar.setFrame(NSRect::new(
            NSPoint::new(0.0, h - status_h),
            NSSize::new(w, status_h),
        ));
        self.status_label.setFrame(NSRect::new(
            NSPoint::new(10.0, 4.0),
            NSSize::new(w - 20.0, 16.0),
        ));

        let show_home = self.session.is_home_visible();
        self.main_v_scroller.setHidden(show_home);
        self.main_h_scroller.setHidden(show_home);
        self.main_scroll_corner.setHidden(show_home);
        self.layout_contextual_task_bar(rail_w, body_y + tab_h, canvas_w, canvas_h, show_home);
        self.home_view.setFrame(NSRect::new(
            NSPoint::new(0.0, menu_h),
            NSSize::new(w, (h - menu_h).max(100.0)),
        ));
        self.home_view.setHidden(!show_home);
        if show_home {
            self.home_view.setNeedsDisplay(true);
        }
    }

    pub fn layout_contextual_task_bar(
        &self,
        canvas_x: f64,
        canvas_y: f64,
        canvas_w: f64,
        canvas_h: f64,
        show_home: bool,
    ) {
        let items = self.session.contextual_task_bar_items();
        if show_home || items.is_empty() || canvas_w < 260.0 || canvas_h < 120.0 {
            self.ctx_task_bar.setHidden(true);
            return;
        }
        let pill_w: f64 = (items
            .iter()
            .map(|it| (it.label.len() as f64 * 6.8 + 26.0).max(76.0))
            .sum::<f64>()
            + 16.0
            + (items.len().saturating_sub(1) as f64) * 6.0)
            .min(canvas_w - 24.0);
        let pill_h = 34.0;
        let px = canvas_x + (canvas_w - pill_w) * 0.5;
        let py = canvas_y + canvas_h - pill_h - 16.0;
        self.ctx_task_bar.setFrame(NSRect::new(
            NSPoint::new(px, py),
            NSSize::new(pill_w, pill_h),
        ));
        self.ctx_task_bar.setHidden(false);
    }

    pub fn rebuild_contextual_task_bar(&mut self) {
        clear_subviews(&self.ctx_task_bar);
        self.ctx_bar_cmds.clear();
        let items = self.session.contextual_task_bar_items();
        if self.session.is_home_visible() || items.is_empty() {
            self.ctx_task_bar.setHidden(true);
            return;
        }
        let b = self.ctx_task_bar.bounds();
        let bg = NSBox::initWithFrame(
            NSBox::alloc(self.mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), b.size),
        );
        bg.setBoxType(NSBoxType::Custom);
        bg.setCornerRadius(8.0);
        bg.setBorderWidth(1.0);
        bg.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.13, 0.14, 0.16, 0.94,
        ));
        bg.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.30, 0.32, 0.36, 0.90,
        ));
        self.ctx_task_bar.addSubview(&bg);

        let mut x = 8.0;
        for (i, item) in items.iter().enumerate() {
            let bw = (item.label.len() as f64 * 6.8 + 26.0).max(76.0);
            if x + bw > b.size.width - 4.0 {
                break;
            }
            self.ctx_bar_cmds.push(item.command_id.to_string());
            let btn = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(x, 5.0), NSSize::new(bw, 24.0)),
            );
            btn.setBezelStyle(NSBezelStyle::Push);
            btn.setTitle(&NSString::from_str(item.label));
            btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            if item.primary {
                btn.setBezelColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.16, 0.50, 0.96, 1.0,
                )));
            }
            btn.setTag(i as isize);
            unsafe {
                btn.setTarget(Some(&*self.target));
                btn.setAction(Some(sel!(ctxBarClicked:)));
            }
            self.ctx_task_bar.addSubview(&btn);
            x += bw + 6.0;
        }
    }

    pub fn refresh_chrome(&mut self) {
        self.layout_all();
        self.refresh_tool_rail();
        self.refresh_options_labels();
        self.rebuild_tab_bar();
        self.rebuild_dock_body();
        self.rebuild_contextual_task_bar();
        self.refresh_status_bar();
        self.refresh_dynamic_menus();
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

    fn layout_tool_rail_items(&self) {
        let dbl = self.session.double_column_rail;
        let rail_w = if dbl { 78.0 } else { 46.0 };
        self.rail_col_toggle.setFrame(NSRect::new(
            NSPoint::new(3.0, 2.0),
            NSSize::new(rail_w - 6.0, 14.0),
        ));
        self.rail_col_toggle
            .setTitle(&NSString::from_str(if dbl { "«" } else { "»" }));

        let start_y = 18.0;
        let step_y = if dbl { 28.0 } else { 27.0 };
        for (i, (_gidx, btn, accent)) in self.tool_buttons.iter().enumerate() {
            let (tx, ty, aw, ah) = if dbl {
                let col = i % 2;
                let row = i / 2;
                (
                    3.0 + col as f64 * 36.0,
                    start_y + row as f64 * step_y,
                    35.0,
                    25.0,
                )
            } else {
                (3.0, start_y + i as f64 * step_y, 40.0, 25.0)
            };
            accent.setFrame(NSRect::new(NSPoint::new(tx, ty), NSSize::new(aw, ah)));
            btn.setFrame(NSRect::new(
                NSPoint::new(tx + 2.0, ty + 1.0),
                NSSize::new(aw - 4.0, ah - 2.0),
            ));
        }

        let rows = if dbl {
            self.tool_buttons.len().div_ceil(2)
        } else {
            self.tool_buttons.len()
        };
        let sw_y = start_y + rows as f64 * step_y + 8.0;
        let sw_x = if dbl { 18.0 } else { 6.0 };
        let bg_rect = NSRect::new(
            NSPoint::new(sw_x + 12.0, sw_y + 11.0),
            NSSize::new(20.0, 20.0),
        );
        let fg_rect = NSRect::new(
            NSPoint::new(sw_x + 2.0, sw_y + 1.0),
            NSSize::new(20.0, 20.0),
        );
        self.bg_swatch_box.setFrame(bg_rect);
        self.bg_swatch_btn.setFrame(bg_rect);
        self.fg_swatch_box.setFrame(fg_rect);
        self.fg_swatch_btn.setFrame(fg_rect);
        self.swap_btn.setFrame(NSRect::new(
            NSPoint::new(sw_x - 2.0, sw_y + 36.0),
            NSSize::new(18.0, 16.0),
        ));
        self.def_btn.setFrame(NSRect::new(
            NSPoint::new(sw_x + 18.0, sw_y + 36.0),
            NSSize::new(18.0, 16.0),
        ));
        let util_y = sw_y + 58.0;
        if dbl {
            self.quick_mask_btn.setFrame(NSRect::new(
                NSPoint::new(4.0, util_y),
                NSSize::new(34.0, 22.0),
            ));
            self.screen_mode_btn.setFrame(NSRect::new(
                NSPoint::new(40.0, util_y),
                NSSize::new(34.0, 22.0),
            ));
        } else {
            self.quick_mask_btn.setFrame(NSRect::new(
                NSPoint::new(4.0, util_y),
                NSSize::new(38.0, 20.0),
            ));
            self.screen_mode_btn.setFrame(NSRect::new(
                NSPoint::new(4.0, util_y + 22.0),
                NSSize::new(38.0, 20.0),
            ));
        }
    }

    fn refresh_tool_rail(&self) {
        let active = self.session.tool;
        for (gidx, btn, accent_box) in &self.tool_buttons {
            let group = ActiveTool::GROUPS[*gidx];
            let is_active = group.contains(&active);
            let shown_tool = if is_active {
                active
            } else {
                self.session
                    .remembered_tools
                    .get(gidx)
                    .copied()
                    .unwrap_or(group[0])
            };
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(shown_tool.sf_symbol()),
                None,
            ) {
                btn.setImage(Some(&img));
            }
            let sc = shown_tool.shortcut();
            let tip = if !sc.is_empty() {
                format!(
                    "{} ({}) - Right-click for sub-tools",
                    shown_tool.title(),
                    sc
                )
            } else {
                format!("{} - Right-click for sub-tools", shown_tool.title())
            };
            btn.setToolTip(Some(&NSString::from_str(&tip)));
            let tint = if is_active {
                NSColor::whiteColor()
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.76, 0.78, 0.82, 1.0)
            };
            btn.setContentTintColor(Some(&tint));
            btn.ivars().active.set(is_active);
            NSView::setNeedsDisplay(btn, true);
            accent_box.setHidden(true);
        }
        let fg_c = rgb8_to_nscolor(self.session.fg_color);
        let bg_c = rgb8_to_nscolor(self.session.bg_color);
        self.fg_well.setColor(&fg_c);
        self.bg_well.setColor(&bg_c);
        self.fg_swatch_box.setFillColor(&fg_c);
        self.bg_swatch_box.setFillColor(&bg_c);

        // Quick Mask (Q) visual indicator
        let qm_tint = if self.session.quick_mask_mode {
            NSColor::colorWithSRGBRed_green_blue_alpha(0.95, 0.28, 0.34, 1.0)
        } else {
            NSColor::colorWithSRGBRed_green_blue_alpha(0.72, 0.73, 0.76, 1.0)
        };
        self.quick_mask_btn.setContentTintColor(Some(&qm_tint));
        self.quick_mask_btn.setToolTip(Some(&NSString::from_str(
            if self.session.quick_mask_mode {
                "Edit in Standard Mode (Q)"
            } else {
                "Edit in Quick Mask Mode (Q)"
            },
        )));
        self.screen_mode_btn
            .setToolTip(Some(&NSString::from_str(&format!(
                "{} (F)",
                self.session.screen_mode.label()
            ))));
    }

    fn refresh_options_labels(&self) {
        let tool = self.session.tool;
        let sc = tool.shortcut();
        let short_name = match tool {
            ActiveTool::Marquee => "Rect Marquee",
            ActiveTool::EllipticalMarquee => "Ellip Marquee",
            ActiveTool::RowMarquee => "Row Marquee",
            ActiveTool::ColumnMarquee => "Col Marquee",
            ActiveTool::PolygonLasso => "Poly Lasso",
            ActiveTool::MagneticLasso => "Mag Lasso",
            ActiveTool::ObjectSelection => "Object Select",
            ActiveTool::QuickSelection => "Quick Select",
            ActiveTool::PerspectiveCrop => "Persp Crop",
            ActiveTool::SpotHealing => "Spot Healing",
            ActiveTool::ContentAwareMove => "Content Move",
            ActiveTool::ColorReplacement => "Color Replace",
            ActiveTool::BackgroundEraser => "BG Eraser",
            ActiveTool::HorizontalType => "Type Tool",
            ActiveTool::VerticalType => "Vert Type",
            _ => tool.title().trim_end_matches(" Tool"),
        };
        let lbl = if !sc.is_empty() {
            format!("{short_name} ({sc})")
        } else {
            short_name.to_string()
        };
        self.opt_tool_label
            .setStringValue(&NSString::from_str(&lbl));

        let is_brush = tool.is_brush_tool();
        let is_sel = tool.is_selection_tool();
        let is_grad = tool == ActiveTool::Gradient;
        let is_crop = matches!(tool, ActiveTool::Crop | ActiveTool::PerspectiveCrop);
        let is_nav = !is_brush && !is_sel && !is_grad && !is_crop;

        // Brush sliders
        self.opt_size_label.setHidden(!is_brush);
        self.opt_size_slider.setHidden(!is_brush);
        self.opt_hard_label.setHidden(!is_brush);
        self.opt_hard_slider.setHidden(!is_brush);
        self.opt_op_label.setHidden(!(is_brush || is_grad));
        self.opt_op_slider.setHidden(!(is_brush || is_grad));
        if is_brush || is_grad {
            self.opt_size_slider
                .setDoubleValue(self.session.brush.size as f64);
            self.opt_size_label
                .setStringValue(&NSString::from_str(&format!(
                    "Size: {:.0} px",
                    self.session.brush.size
                )));
            self.opt_hard_slider
                .setDoubleValue((self.session.brush.hardness * 100.0) as f64);
            self.opt_hard_label
                .setStringValue(&NSString::from_str(&format!(
                    "Hardness: {:.0}%",
                    self.session.brush.hardness * 100.0
                )));
            self.opt_op_slider
                .setDoubleValue((self.session.brush.opacity * 100.0) as f64);
            self.opt_op_label
                .setStringValue(&NSString::from_str(&format!(
                    "Opacity: {:.0}%",
                    self.session.brush.opacity * 100.0
                )));
        }

        // Selection combine + feather + tolerance
        self.opt_sel_combine.setHidden(!is_sel);
        self.opt_feather_label.setHidden(!is_sel);
        self.opt_feather_slider.setHidden(!is_sel);
        let show_tol = matches!(
            tool,
            ActiveTool::MagicWand | ActiveTool::QuickSelection | ActiveTool::ObjectSelection
        );
        self.opt_tol_label.setHidden(!show_tol);
        self.opt_tol_slider.setHidden(!show_tol);
        if is_sel {
            let seg = match self.session.sel_opts.combine {
                SelectionCombineMode::New => 0,
                SelectionCombineMode::Add => 1,
                SelectionCombineMode::Subtract => 2,
                SelectionCombineMode::Intersect => 3,
            };
            self.opt_sel_combine.setSelectedSegment(seg);
            self.opt_feather_slider
                .setDoubleValue(self.session.sel_opts.feather_px as f64);
            self.opt_feather_label
                .setStringValue(&NSString::from_str(&format!(
                    "Feather: {:.0} px",
                    self.session.sel_opts.feather_px
                )));
            self.opt_tol_slider
                .setDoubleValue(self.session.sel_opts.tolerance as f64);
            self.opt_tol_label
                .setStringValue(&NSString::from_str(&format!(
                    "Tolerance: {}",
                    self.session.sel_opts.tolerance
                )));
        }

        // Gradient styles
        self.opt_grad_style.setHidden(!is_grad);
        if is_grad {
            let gseg = match self.session.grad_opts.style {
                GradientStyleUi::Linear => 0,
                GradientStyleUi::Radial => 1,
                GradientStyleUi::Angle => 2,
                GradientStyleUi::Reflected => 3,
                GradientStyleUi::Diamond => 4,
            };
            self.opt_grad_style.setSelectedSegment(gseg);
        }

        // Crop Commit/Cancel
        self.opt_crop_ok_btn.setHidden(!is_crop);
        self.opt_crop_cancel_btn.setHidden(!is_crop);

        // Navigation / General quick buttons (hide when specialized extra tool options occupy x=196..)
        let has_dedicated_extra = matches!(
            tool,
            ActiveTool::Move
                | ActiveTool::Eyedropper
                | ActiveTool::ColorSampler
                | ActiveTool::HorizontalType
                | ActiveTool::VerticalType
                | ActiveTool::TypeMask
                | ActiveTool::Rectangle
                | ActiveTool::Ellipse
                | ActiveTool::Triangle
                | ActiveTool::Polygon
                | ActiveTool::Star
                | ActiveTool::Line
                | ActiveTool::CustomShape
        );
        self.opt_fit_btn.setHidden(!is_nav || has_dedicated_extra);
        self.opt_actual_btn
            .setHidden(!is_nav || has_dedicated_extra);
        self.opt_rulers_btn
            .setHidden(!is_nav || has_dedicated_extra);

        self.rebuild_tool_extra_options();
    }

    fn rebuild_tool_extra_options(&self) {
        clear_subviews(&self.opt_extra_box);
        let tool = self.session.tool;
        // Position `opt_extra_box` strictly outside sibling sliders so it never intercepts clicks.
        let base_x = if matches!(
            tool,
            ActiveTool::Move
                | ActiveTool::Eyedropper
                | ActiveTool::ColorSampler
                | ActiveTool::HorizontalType
                | ActiveTool::VerticalType
                | ActiveTool::TypeMask
                | ActiveTool::Rectangle
                | ActiveTool::Ellipse
                | ActiveTool::Triangle
                | ActiveTool::Polygon
                | ActiveTool::Star
                | ActiveTool::Line
                | ActiveTool::CustomShape
        ) {
            192.0
        } else if matches!(tool, ActiveTool::Marquee | ActiveTool::EllipticalMarquee) {
            600.0
        } else if matches!(
            tool,
            ActiveTool::Brush
                | ActiveTool::Pencil
                | ActiveTool::Eraser
                | ActiveTool::MixerBrush
                | ActiveTool::CloneStamp
                | ActiveTool::HealingBrush
                | ActiveTool::SpotHealing
                | ActiveTool::Dodge
                | ActiveTool::Burn
                | ActiveTool::MagicWand
                | ActiveTool::QuickSelection
        ) {
            800.0
        } else {
            self.opt_extra_box.setHidden(true);
            return;
        };
        self.opt_extra_box.setHidden(false);
        self.opt_extra_box.setFrame(NSRect::new(
            NSPoint::new(base_x, 0.0),
            NSSize::new(720.0, 35.0),
        ));
        let add_pop = |label: &str, items: &[&str], sel_idx: usize, x: f64, w: f64, tag: isize| {
            let lx = (x - base_x).max(0.0);
            let lbl = make_label(
                self.mtm,
                label,
                NSRect::new(NSPoint::new(lx, 10.0), NSSize::new(56.0, 16.0)),
                10.5,
                false,
            );
            self.opt_extra_box.addSubview(&lbl);
            let pop = NSPopUpButton::initWithFrame_pullsDown(
                NSPopUpButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(lx + 56.0, 5.0), NSSize::new(w, 24.0)),
                false,
            );
            for &it in items {
                pop.addItemWithTitle(&NSString::from_str(it));
            }
            pop.selectItemAtIndex(sel_idx.min(items.len().saturating_sub(1)) as isize);
            pop.setTag(tag);
            unsafe {
                pop.setTarget(Some(&*self.target));
                pop.setAction(Some(sel!(optExtraPopChanged:)));
            }
            self.opt_extra_box.addSubview(&pop);
        };
        let add_check = |title: &str, on: bool, x: f64, w: f64, tag: isize| {
            let lx = (x - base_x).max(0.0);
            let cb = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(lx, 7.0), NSSize::new(w, 22.0)),
            );
            cb.setButtonType(objc2_app_kit::NSButtonType::Switch);
            cb.setTitle(&NSString::from_str(title));
            cb.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            cb.setState(if on { 1 } else { 0 });
            cb.setTag(tag);
            unsafe {
                cb.setTarget(Some(&*self.target));
                cb.setAction(Some(sel!(optExtraToggleChanged:)));
            }
            self.opt_extra_box.addSubview(&cb);
        };

        if tool == ActiveTool::Move {
            add_check("Auto-Select", self.move_auto_select, 196.0, 96.0, 9);
            add_check(
                "Show Transform Controls",
                self.move_show_transform,
                298.0,
                168.0,
                10,
            );
            let align_specs: [(&str, &str, isize); 6] = [
                ("align.horizontal.left", "Align Left Edges", 10),
                ("align.horizontal.center", "Align Horizontal Centers", 11),
                ("align.horizontal.right", "Align Right Edges", 12),
                ("align.vertical.top", "Align Top Edges", 13),
                ("align.vertical.center", "Align Vertical Centers", 14),
                ("align.vertical.bottom", "Align Bottom Edges", 15),
            ];
            let sep = make_bg_box(
                self.mtm,
                NSRect::new(NSPoint::new(284.0, 7.0), NSSize::new(1.0, 21.0)),
                SpectrumDark::LINE,
            );
            self.opt_extra_box.addSubview(&sep);
            for (i, &(sym, tip, tag)) in align_specs.iter().enumerate() {
                let b = NSButton::initWithFrame(
                    NSButton::alloc(self.mtm),
                    NSRect::new(
                        NSPoint::new(294.0 + i as f64 * 28.0, 6.0),
                        NSSize::new(25.0, 23.0),
                    ),
                );
                b.setBordered(false);
                b.setTitle(&NSString::from_str(""));
                if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    &NSString::from_str(sym),
                    None,
                ) {
                    b.setImage(Some(&img));
                }
                b.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.82, 0.84, 0.88, 1.0,
                )));
                b.setToolTip(Some(&NSString::from_str(tip)));
                b.setTag(tag);
                unsafe {
                    b.setTarget(Some(&*self.target));
                    b.setAction(Some(sel!(optionsQuickCmdClicked:)));
                }
                self.opt_extra_box.addSubview(&b);
            }
        } else if matches!(
            tool,
            ActiveTool::Brush | ActiveTool::Pencil | ActiveTool::Eraser | ActiveTool::MixerBrush
        ) {
            let flow_lbl = make_label(
                self.mtm,
                &format!("Flow: {:.0}%", self.session.brush.flow * 100.0),
                NSRect::new(NSPoint::new(4.0, 10.0), NSSize::new(66.0, 16.0)),
                10.5,
                false,
            );
            self.opt_extra_box.addSubview(&flow_lbl);
            let flow_sl = NSSlider::initWithFrame(
                NSSlider::alloc(self.mtm),
                NSRect::new(NSPoint::new(72.0, 8.0), NSSize::new(74.0, 20.0)),
            );
            flow_sl.setMinValue(1.0);
            flow_sl.setMaxValue(100.0);
            flow_sl.setDoubleValue((self.session.brush.flow * 100.0) as f64);
            flow_sl.setContinuous(true);
            flow_sl.setTag(5);
            unsafe {
                flow_sl.setTarget(Some(&*self.target));
                flow_sl.setAction(Some(sel!(optExtraSliderChanged:)));
            }
            self.opt_extra_box.addSubview(&flow_sl);
            add_pop(
                "Sym:",
                &["Off", "Vertical", "Horizontal", "Dual", "Radial 4"],
                self.session.brush.symmetry_mode as usize,
                956.0,
                96.0,
                1,
            );
        } else if matches!(
            tool,
            ActiveTool::CloneStamp | ActiveTool::HealingBrush | ActiveTool::SpotHealing
        ) {
            add_check("Aligned", self.session.brush.clone_aligned, 830.0, 74.0, 1);
            add_check(
                "Sample All",
                self.session.brush.sample_all_layers,
                908.0,
                90.0,
                2,
            );
        } else if matches!(tool, ActiveTool::Dodge | ActiveTool::Burn) {
            add_pop(
                "Range:",
                &["Shadows", "Midtones", "Highlights"],
                self.session.brush.dodge_burn_range as usize,
                830.0,
                104.0,
                3,
            );
        } else if matches!(tool, ActiveTool::MagicWand | ActiveTool::QuickSelection) {
            add_check(
                "Contiguous",
                self.session.sel_opts.contiguous,
                804.0,
                92.0,
                3,
            );
            add_check(
                "Sample All",
                self.session.sel_opts.sample_all_layers,
                900.0,
                90.0,
                4,
            );
        } else if matches!(tool, ActiveTool::Marquee | ActiveTool::EllipticalMarquee) {
            add_pop(
                "Style:",
                &["Normal", "Fixed Ratio", "Fixed Size"],
                self.session.sel_opts.marquee_style as usize,
                604.0,
                108.0,
                5,
            );
        } else if matches!(tool, ActiveTool::Eyedropper | ActiveTool::ColorSampler) {
            add_pop(
                "Sample:",
                &[
                    "Point", "3×3 Avg", "5×5 Avg", "11×11", "31×31", "51×51", "101×101",
                ],
                self.session.brush.eyedropper_sample_size,
                196.0,
                110.0,
                2,
            );
        } else if matches!(
            tool,
            ActiveTool::HorizontalType | ActiveTool::VerticalType | ActiveTool::TypeMask
        ) {
            let families = [
                "Helvetica Neue",
                "SF Pro",
                "Georgia",
                "Menlo",
                "Avenir",
                "Futura",
            ];
            let cur_fam = families
                .iter()
                .position(|&f| f == self.session.type_opts.font_family)
                .unwrap_or(0);
            add_pop("Font:", &families, cur_fam, 196.0, 128.0, 6);
            let lbl = make_label(
                self.mtm,
                &format!("Size: {:.0}pt", self.session.type_opts.size_pt),
                NSRect::new(NSPoint::new(196.0, 10.0), NSSize::new(66.0, 16.0)),
                10.5,
                false,
            );
            self.opt_extra_box.addSubview(&lbl);
            let sl = NSSlider::initWithFrame(
                NSSlider::alloc(self.mtm),
                NSRect::new(NSPoint::new(264.0, 8.0), NSSize::new(88.0, 20.0)),
            );
            sl.setMinValue(8.0);
            sl.setMaxValue(180.0);
            sl.setDoubleValue(self.session.type_opts.size_pt as f64);
            sl.setContinuous(true);
            sl.setTag(1);
            unsafe {
                sl.setTarget(Some(&*self.target));
                sl.setAction(Some(sel!(optExtraSliderChanged:)));
            }
            self.opt_extra_box.addSubview(&sl);
            add_check("Bold", self.session.type_opts.bold, 554.0, 52.0, 5);
            add_check("Italic", self.session.type_opts.italic, 610.0, 56.0, 6);
            add_pop(
                "Align:",
                &["Left", "Center", "Right"],
                self.session.type_opts.align as usize,
                670.0,
                76.0,
                4,
            );
            let sw = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(616.0, 8.0), NSSize::new(22.0, 19.0)),
            );
            sw.setBoxType(NSBoxType::Custom);
            sw.setCornerRadius(2.0);
            sw.setBorderWidth(1.0);
            sw.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.7, 0.72, 0.76, 1.0,
            ));
            sw.setFillColor(&rgb8_to_nscolor(self.session.fg_color));
            self.opt_extra_box.addSubview(&sw);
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
            add_check("Fill", self.session.shape_opts.fill_enabled, 196.0, 48.0, 7);
            let fsw = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(54.0, 8.0), NSSize::new(22.0, 19.0)),
            );
            fsw.setBoxType(NSBoxType::Custom);
            fsw.setCornerRadius(2.0);
            fsw.setBorderWidth(1.0);
            fsw.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.7, 0.72, 0.76, 1.0,
            ));
            fsw.setFillColor(&rgb8_to_nscolor(self.session.fg_color));
            self.opt_extra_box.addSubview(&fsw);

            add_check(
                "Stroke",
                self.session.shape_opts.stroke_enabled,
                276.0,
                62.0,
                8,
            );
            let ssw = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(148.0, 8.0), NSSize::new(22.0, 19.0)),
            );
            ssw.setBoxType(NSBoxType::Custom);
            ssw.setCornerRadius(2.0);
            ssw.setBorderWidth(1.0);
            ssw.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.7, 0.72, 0.76, 1.0,
            ));
            ssw.setFillColor(&rgb8_to_nscolor(self.session.bg_color));
            self.opt_extra_box.addSubview(&ssw);

            let lbl = make_label(
                self.mtm,
                &format!(
                    "Width: {:.0}px  Sides: {}",
                    self.session.shape_opts.stroke_width, self.session.shape_opts.polygon_sides
                ),
                NSRect::new(NSPoint::new(182.0, 10.0), NSSize::new(136.0, 16.0)),
                11.0,
                false,
            );
            self.opt_extra_box.addSubview(&lbl);
            let sl = NSSlider::initWithFrame(
                NSSlider::alloc(self.mtm),
                NSRect::new(NSPoint::new(322.0, 8.0), NSSize::new(90.0, 20.0)),
            );
            sl.setMinValue(0.0);
            sl.setMaxValue(32.0);
            sl.setDoubleValue(self.session.shape_opts.stroke_width as f64);
            sl.setContinuous(true);
            sl.setTag(2);
            unsafe {
                sl.setTarget(Some(&*self.target));
                sl.setAction(Some(sel!(optExtraSliderChanged:)));
            }
            self.opt_extra_box.addSubview(&sl);
        }
    }

    fn rebuild_tab_bar(&self) {
        clear_subviews(&self.tab_bar);
        let bar_w = self.tab_bar.bounds().size.width.max(200.0);

        // Flush Adobe Photoshop dark tab strip well + bottom 1px hairline
        self.tab_bar.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(bar_w.max(4000.0), 28.0)),
            SpectrumDark::TAB,
        ));
        self.tab_bar.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 27.0), NSSize::new(bar_w.max(4000.0), 1.0)),
            SpectrumDark::LINE,
        ));

        let mut x = 0.0;
        let active_idx = self.session.active_tab;
        let floating_count = self.session.tabs.iter().filter(|t| t.floating).count();
        // Strictly render ONLY docked tabs in the main tab bar so docked & floating never conflict!
        for (i, tab) in self.session.tabs.iter().enumerate() {
            if tab.floating {
                continue;
            }
            let is_active = i == active_idx;
            let title = tab.display_title();
            let tw = (title.len() as f64 * 6.6 + 42.0).clamp(160.0, 420.0);

            // Flush rectangular Adobe tab cell seamlessly joining the canvas
            let cell = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(x, 0.0),
                    NSSize::new(tw, if is_active { 28.0 } else { 27.0 }),
                ),
            );
            cell.setBoxType(NSBoxType::Custom);
            cell.setCornerRadius(0.0);
            cell.setFillColor(&rgba8_to_nscolor(if is_active {
                SpectrumDark::TAB_ACTIVE
            } else {
                SpectrumDark::TAB
            }));
            cell.setBorderWidth(0.0);
            self.tab_bar.addSubview(&cell);

            // Signature 2pt Adobe Spectrum Blue top bar on the active tab
            if is_active {
                self.tab_bar.addSubview(&make_bg_box(
                    self.mtm,
                    NSRect::new(NSPoint::new(x, 0.0), NSSize::new(tw, 2.0)),
                    SpectrumDark::ACCENT,
                ));
            }

            // Right 1px divider between tabs
            self.tab_bar.addSubview(&make_bg_box(
                self.mtm,
                NSRect::new(NSPoint::new(x + tw - 1.0, 0.0), NSSize::new(1.0, 28.0)),
                SpectrumDark::LINE,
            ));

            let btn: Retained<RussetTabButton> = {
                let this = self
                    .mtm
                    .alloc::<RussetTabButton>()
                    .set_ivars(TabButtonIvars {
                        tab_uid: tab.uid,
                        drag_origin: Cell::new(None),
                        torn_off: Cell::new(false),
                        reordered: Cell::new(false),
                    });
                unsafe {
                    msg_send![
                        super(this),
                        initWithFrame: NSRect::new(NSPoint::new(x + 6.0, 2.0), NSSize::new(tw - 28.0, 24.0))
                    ]
                }
            };
            btn.setBordered(false);
            btn.setAlignment(NSTextAlignment::Left);
            btn.setTitle(&NSString::from_str(&title));
            btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            let tab_tint = if is_active {
                NSColor::whiteColor()
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.68, 0.70, 0.74, 1.0)
            };
            btn.setContentTintColor(Some(&tab_tint));
            btn.setTag(tab.uid as isize);
            btn.setToolTip(Some(&NSString::from_str(&format!(
                "{} — Right-click for Tab Options",
                title
            ))));
            unsafe {
                btn.setTarget(Some(&*self.target));
                btn.setAction(Some(sel!(tabButtonClicked:)));
            }
            self.tab_bar.addSubview(&btn);

            let close_btn = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(x + tw - 21.0, 4.0), NSSize::new(18.0, 20.0)),
            );
            close_btn.setBordered(false);
            close_btn.setTitle(&NSString::from_str("×"));
            close_btn.setFont(Some(&NSFont::boldSystemFontOfSize(12.0)));
            close_btn.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.70, 0.72, 0.76, 1.0,
            )));
            close_btn.setTag(tab.uid as isize);
            close_btn.setToolTip(Some(&NSString::from_str("Close Tab (⌘W)")));
            unsafe {
                close_btn.setTarget(Some(&*self.target));
                close_btn.setAction(Some(sel!(tabCloseClicked:)));
            }
            self.tab_bar.addSubview(&close_btn);

            x += tw;
        }

        if !self.session.tabs.is_empty() && bar_w > 120.0 {
            let mut rx = bar_w - 6.0;
            let is_floating = self
                .session
                .active_tab_ref()
                .map(|t| t.floating)
                .unwrap_or(false);
            rx -= 82.0;
            let fbtn = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(rx, 3.0), NSSize::new(82.0, 22.0)),
            );
            fbtn.setBezelStyle(NSBezelStyle::Push);
            fbtn.setTitle(&NSString::from_str(if is_floating {
                "Dock Active"
            } else {
                "Float Win"
            }));
            fbtn.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            unsafe {
                fbtn.setTarget(Some(&*self.target));
                fbtn.setAction(Some(sel!(toggleFloatActiveTab:)));
            }
            self.tab_bar.addSubview(&fbtn);

            if floating_count > 0 && rx > 110.0 {
                rx -= 104.0;
                let wbtn = NSButton::initWithFrame(
                    NSButton::alloc(self.mtm),
                    NSRect::new(NSPoint::new(rx, 3.0), NSSize::new(98.0, 22.0)),
                );
                wbtn.setBezelStyle(NSBezelStyle::Push);
                wbtn.setTitle(&NSString::from_str(&format!(
                    "Floating ({floating_count}) ▾"
                )));
                wbtn.setFont(Some(&NSFont::systemFontOfSize(10.5)));
                unsafe {
                    wbtn.setTarget(Some(&*self.target));
                    wbtn.setAction(Some(sel!(floatingWindowsMenuClicked:)));
                }
                self.tab_bar.addSubview(&wbtn);
            }
        }
    }

    fn rebuild_dock_body(&mut self) {
        clear_subviews(&self.dock_top_body);
        clear_subviews(&self.dock_mid_body);
        clear_subviews(&self.dock_bot_body);

        let tw = self.dock_top_body.bounds().size.width.max(240.0);
        let th = self.dock_top_body.bounds().size.height.max(120.0);
        match self.top_dock_tab {
            0 => self.build_color_inspector(tw, th),
            1 => self.build_swatches_inspector(tw, th),
            2 => self.build_gradients_inspector(tw, th),
            _ => self.build_info_inspector(tw, th),
        }

        let mw = self.dock_mid_body.bounds().size.width.max(240.0);
        let mh = self.dock_mid_body.bounds().size.height.max(120.0);
        match self.mid_dock_tab {
            0 => self.build_properties_inspector(mw, mh),
            1 => self.build_adjust_inspector(mw, mh),
            2 => self.build_actions_inspector(mw, mh),
            _ => self.build_history_inspector(mw, mh),
        }

        let bw = self.dock_bot_body.bounds().size.width.max(240.0);
        let bh = self.dock_bot_body.bounds().size.height.max(140.0);
        match self.bot_dock_tab {
            0 => self.build_layers_inspector(bw, bh),
            1 => self.build_channels_inspector(bw, bh),
            _ => self.build_paths_inspector(bw, bh),
        }

        self.rebuild_timeline_dock();
    }

    fn rebuild_timeline_dock(&self) {
        clear_subviews(&self.timeline_dock);
        if !self.session.show_timeline {
            return;
        }
        let w = self.timeline_dock.bounds().size.width.max(260.0);
        let h = self.timeline_dock.bounds().size.height.max(96.0);
        self.timeline_dock.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w.max(3000.0), h)),
            SpectrumDark::PANEL,
        ));
        self.timeline_dock.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w.max(3000.0), 1.0)),
            SpectrumDark::LINE,
        ));

        let hdr = make_label(
            self.mtm,
            "Timeline (Frame Animation)",
            NSRect::new(NSPoint::new(10.0, 4.0), NSSize::new(172.0, 16.0)),
            11.0,
            true,
        );
        self.timeline_dock.addSubview(&hdr);

        let play_lbl = if self.session.timeline_playing {
            "■ Stop"
        } else {
            "▶ Play"
        };
        let tl_btns: [(&str, f64, f64, isize); 6] = [
            (play_lbl, 190.0, 56.0, 1),
            ("◀", 250.0, 26.0, 2),
            ("▶", 280.0, 26.0, 3),
            ("+ Frame", 316.0, 62.0, 4),
            ("Del", 382.0, 40.0, 5),
            ("×", (w - 28.0).max(430.0), 22.0, 6),
        ];
        for (title, bx, bw, tag) in tl_btns {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(bx, 2.0), NSSize::new(bw, 20.0)),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(title));
            b.setFont(Some(&NSFont::systemFontOfSize(10.0)));
            b.setTag(tag);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(timelineActionClicked:)));
            }
            self.timeline_dock.addSubview(&b);
        }

        let fps_lbl = make_label(
            self.mtm,
            &format!(
                "{} fps  ·  Frame {}/{}",
                self.session.timeline_fps,
                self.session.active_timeline_frame + 1,
                self.session.timeline_frame_count
            ),
            NSRect::new(NSPoint::new(430.0, 4.0), NSSize::new(160.0, 16.0)),
            10.5,
            false,
        );
        self.timeline_dock.addSubview(&fps_lbl);

        self.timeline_dock.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 24.0), NSSize::new(w.max(3000.0), 1.0)),
            SpectrumDark::LINE,
        ));

        // Horizontal clickable frame cards
        let card_w = 72.0;
        let card_h = 68.0;
        for i in 0..self.session.timeline_frame_count.min(18) {
            let cx = 10.0 + i as f64 * (card_w + 8.0);
            if cx + card_w > w - 8.0 {
                break;
            }
            let active = i == self.session.active_timeline_frame;
            let card = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(cx, 30.0), NSSize::new(card_w, card_h)),
            );
            card.setBoxType(NSBoxType::Custom);
            card.setCornerRadius(3.0);
            card.setBorderWidth(if active { 1.5 } else { 1.0 });
            card.setBorderColor(&rgba8_to_nscolor(if active {
                SpectrumDark::ACCENT
            } else {
                SpectrumDark::LINE
            }));
            card.setFillColor(&rgba8_to_nscolor(SpectrumDark::CANVAS_BG));
            self.timeline_dock.addSubview(&card);

            let num = make_label(
                self.mtm,
                &format!("Frame {}", i + 1),
                NSRect::new(
                    NSPoint::new(cx + 4.0, 34.0),
                    NSSize::new(card_w - 8.0, 14.0),
                ),
                10.0,
                active,
            );
            self.timeline_dock.addSubview(&num);

            let dur = make_label(
                self.mtm,
                "0.1 s",
                NSRect::new(
                    NSPoint::new(cx + 4.0, 80.0),
                    NSSize::new(card_w - 8.0, 14.0),
                ),
                9.5,
                false,
            );
            self.timeline_dock.addSubview(&dur);

            let hit = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(cx, 30.0), NSSize::new(card_w, card_h)),
            );
            hit.setBordered(false);
            hit.setTitle(&NSString::from_str(""));
            hit.setTag(i as isize);
            unsafe {
                hit.setTarget(Some(&*self.target));
                hit.setAction(Some(sel!(timelineFrameClicked:)));
            }
            self.timeline_dock.addSubview(&hit);
        }
    }

    fn build_properties_inspector(&mut self, w: f64, h: f64) {
        let snap = self.session.active_layer_properties();
        self.prop_keys.clear();

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 8.0).max(60.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let content_h = (snap.controls.len() as f64 * 46.0 + 64.0).max(h - 8.0);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - 20.0, content_h)),
        );

        let title = make_label(
            self.mtm,
            &snap.title,
            NSRect::new(NSPoint::new(8.0, 6.0), NSSize::new(w - 32.0, 18.0)),
            12.5,
            true,
        );
        content.addSubview(&title);
        let sub = make_label(
            self.mtm,
            &snap.subtitle,
            NSRect::new(NSPoint::new(8.0, 24.0), NSSize::new(w - 32.0, 16.0)),
            10.5,
            false,
        );
        content.addSubview(&sub);

        let mut y = 46.0;
        for ctrl in snap.controls {
            let idx = self.prop_keys.len() as isize;
            match ctrl {
                russet_ui_core::PropertyControl::Slider {
                    key,
                    label,
                    min,
                    max,
                    value,
                    unit,
                } => {
                    self.prop_keys.push(key.to_string());
                    let lbl = make_label(
                        self.mtm,
                        &format!("{label}: {value:.1}{unit}"),
                        NSRect::new(NSPoint::new(8.0, y), NSSize::new(w - 32.0, 15.0)),
                        11.0,
                        false,
                    );
                    content.addSubview(&lbl);
                    let sl = NSSlider::initWithFrame(
                        NSSlider::alloc(self.mtm),
                        NSRect::new(NSPoint::new(8.0, y + 16.0), NSSize::new(w - 34.0, 20.0)),
                    );
                    sl.setMinValue(min);
                    sl.setMaxValue(max);
                    sl.setDoubleValue(value.clamp(min, max));
                    sl.setContinuous(true);
                    sl.setTag(idx);
                    unsafe {
                        sl.setTarget(Some(&*self.target));
                        sl.setAction(Some(sel!(propSliderChanged:)));
                    }
                    content.addSubview(&sl);
                    y += 42.0;
                }
                russet_ui_core::PropertyControl::Toggle { key, label, value } => {
                    self.prop_keys.push(key.to_string());
                    let cb = NSButton::initWithFrame(
                        NSButton::alloc(self.mtm),
                        NSRect::new(NSPoint::new(8.0, y), NSSize::new(w - 32.0, 22.0)),
                    );
                    cb.setButtonType(objc2_app_kit::NSButtonType::Switch);
                    cb.setTitle(&NSString::from_str(label));
                    cb.setFont(Some(&NSFont::systemFontOfSize(11.0)));
                    cb.setState(if value { 1 } else { 0 });
                    cb.setTag(idx);
                    unsafe {
                        cb.setTarget(Some(&*self.target));
                        cb.setAction(Some(sel!(propToggleChanged:)));
                    }
                    content.addSubview(&cb);
                    y += 28.0;
                }
                russet_ui_core::PropertyControl::Choice {
                    key,
                    label,
                    options,
                    selected,
                } => {
                    self.prop_keys.push(key.to_string());
                    let lbl = make_label(
                        self.mtm,
                        label,
                        NSRect::new(NSPoint::new(8.0, y + 4.0), NSSize::new(84.0, 16.0)),
                        11.0,
                        false,
                    );
                    content.addSubview(&lbl);
                    let pop = NSPopUpButton::initWithFrame_pullsDown(
                        NSPopUpButton::alloc(self.mtm),
                        NSRect::new(NSPoint::new(94.0, y), NSSize::new(w - 118.0, 24.0)),
                        false,
                    );
                    for &opt in options {
                        pop.addItemWithTitle(&NSString::from_str(opt));
                    }
                    pop.selectItemAtIndex(selected.min(options.len().saturating_sub(1)) as isize);
                    pop.setTag(idx);
                    unsafe {
                        pop.setTarget(Some(&*self.target));
                        pop.setAction(Some(sel!(propChoiceChanged:)));
                    }
                    content.addSubview(&pop);
                    y += 32.0;
                }
                russet_ui_core::PropertyControl::Action { key, label } => {
                    self.prop_keys.push(key.to_string());
                    let btn = NSButton::initWithFrame(
                        NSButton::alloc(self.mtm),
                        NSRect::new(NSPoint::new(8.0, y), NSSize::new(w - 34.0, 24.0)),
                    );
                    btn.setBezelStyle(NSBezelStyle::Push);
                    btn.setTitle(&NSString::from_str(label));
                    btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
                    btn.setTag(idx);
                    unsafe {
                        btn.setTarget(Some(&*self.target));
                        btn.setAction(Some(sel!(propActionClicked:)));
                    }
                    content.addSubview(&btn);
                    y += 30.0;
                }
            }
        }
        scroll.setDocumentView(Some(&content));
        self.dock_mid_body.addSubview(&scroll);
        self.dock_mid_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_info_inspector(&self, w: f64, h: f64) {
        let info = self.session.info_readout();
        let mut lines = Vec::new();
        lines.push(format!("Doc: {}", info.doc_name));
        if info.has_doc {
            lines.push(format!(
                "Size: {} × {} px @ {:.0} ppi",
                info.width, info.height, info.dpi
            ));
            lines.push(format!("Mode: {} / {}", info.color_mode, info.bit_depth));
            lines.push(format!("Engine: {}", info.engine_mode));
            lines.push(format!(
                "Layers: {}  Mem: {:.2} MB",
                info.layer_count, info.memory_mb
            ));
        }
        if let Some((x, y)) = info.cursor_doc {
            lines.push(format!("Cursor: X: {x} px   Y: {y} px"));
        } else {
            lines.push("Cursor: X: --   Y: --".to_string());
        }
        if let Some([r, g, b, a]) = info.rgba {
            lines.push(format!(
                "RGB: R:{r} G:{g} B:{b} A:{a} ({})",
                info.hex.as_deref().unwrap_or("")
            ));
        } else {
            lines.push("RGB: R:-- G:-- B:--".to_string());
        }
        if let Some([c, m, yk, k]) = info.cmyk {
            lines.push(format!("CMYK: C:{c}% M:{m}% Y:{yk}% K:{k}%"));
        }
        if let Some([hh, ss, bb]) = info.hsb {
            lines.push(format!("HSB: H:{hh}° S:{ss}% B:{bb}%"));
        }
        if let Some((sw, sh)) = info.selection_bounds {
            lines.push(format!("Selection: W:{sw} px  H:{sh} px"));
        }

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 2.0),
                NSSize::new(w - 8.0, (h - 6.0).max(40.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        let content_h = (lines.len() as f64 * 19.0 + 8.0).max(h - 6.0);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - 20.0, content_h)),
        );
        let mut y = 4.0;
        for (i, line) in lines.iter().enumerate() {
            let truncated = if line.chars().count() > 35 {
                let s: String = line.chars().take(34).collect();
                format!("{s}…")
            } else {
                line.clone()
            };
            let lbl = make_label(
                self.mtm,
                &truncated,
                NSRect::new(NSPoint::new(6.0, y), NSSize::new(w - 28.0, 17.0)),
                10.5,
                i == 0,
            );
            content.addSubview(&lbl);
            y += 18.0;
        }
        scroll.setDocumentView(Some(&content));
        self.dock_top_body.addSubview(&scroll);
        self.dock_top_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_channels_inspector(&self, w: f64, h: f64) {
        let Some(tab) = self.session.active_tab_ref() else {
            let lbl = make_label(
                self.mtm,
                "No active document",
                NSRect::new(NSPoint::new(12.0, 14.0), NSSize::new(w - 24.0, 20.0)),
                12.0,
                false,
            );
            self.dock_bot_body.addSubview(&lbl);
            return;
        };

        let cp = &self.session.channels_panel;
        let rows: Vec<(usize, String, bool, bool)> = {
            let mut v = vec![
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
                v.push((
                    4 + i,
                    format!("{} (Alpha)", ch.name),
                    cp.visible_alphas.contains(&i),
                    cp.active_alpha == Some(i),
                ));
            }
            v
        };

        let mut y = 8.0;
        for (row_idx, name, vis, selected) in rows {
            let eye = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(8.0, y), NSSize::new(28.0, 26.0)),
            );
            eye.setBezelStyle(NSBezelStyle::Push);
            eye.setTitle(&NSString::from_str(if vis { "👁" } else { "·" }));
            eye.setTag(row_idx as isize);
            unsafe {
                eye.setTarget(Some(&*self.target));
                eye.setAction(Some(sel!(channelEyeClicked:)));
            }
            self.dock_bot_body.addSubview(&eye);

            let btn = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(40.0, y), NSSize::new(w - 48.0, 26.0)),
            );
            btn.setBezelStyle(NSBezelStyle::Push);
            let title = if selected {
                format!("▸ {name}")
            } else {
                name
            };
            btn.setTitle(&NSString::from_str(&title));
            btn.setAlignment(NSTextAlignment::Left);
            btn.setTag(row_idx as isize);
            unsafe {
                btn.setTarget(Some(&*self.target));
                btn.setAction(Some(sel!(channelRowClicked:)));
            }
            self.dock_bot_body.addSubview(&btn);
            y += 30.0;
        }

        let bar_y = (h - 36.0).max(y + 12.0);
        let btns: [(&str, Sel); 3] = [
            ("Save Sel", sel!(channelSaveSelClicked:)),
            ("Load Sel", sel!(channelLoadSelClicked:)),
            ("Delete", sel!(channelDeleteClicked:)),
        ];
        let bw = (w - 20.0) / 3.0;
        for (i, (title, action)) in btns.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(8.0 + i as f64 * bw, bar_y),
                    NSSize::new(bw - 4.0, 26.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(title));
            b.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(*action));
            }
            self.dock_bot_body.addSubview(&b);
        }
    }

    fn build_paths_inspector(&self, w: f64, h: f64) {
        let pts = self.session.pen_path.knots.len();
        let row_bg = NSBox::initWithFrame(
            NSBox::alloc(self.mtm),
            NSRect::new(NSPoint::new(8.0, 8.0), NSSize::new(w - 16.0, 32.0)),
        );
        row_bg.setBoxType(NSBoxType::Custom);
        row_bg.setCornerRadius(3.0);
        row_bg.setBorderWidth(0.0);
        row_bg.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.20, 0.34, 0.56, 0.75,
        ));
        self.dock_bot_body.addSubview(&row_bg);

        let lbl = make_label(
            self.mtm,
            &format!("Work Path  ({pts} anchors)"),
            NSRect::new(NSPoint::new(16.0, 15.0), NSSize::new(w - 32.0, 18.0)),
            11.5,
            true,
        );
        self.dock_bot_body.addSubview(&lbl);

        let hint = make_label(
            self.mtm,
            "Use Pen Tool (P) to draw cubic Bezier paths, then commit as a vector shape or selection.",
            NSRect::new(NSPoint::new(10.0, 48.0), NSSize::new(w - 20.0, 36.0)),
            10.5,
            false,
        );
        self.dock_bot_body.addSubview(&hint);

        let bar_y = (h - 36.0).max(96.0);
        let pbtns: [(&str, isize); 3] = [("New Path", 1), ("Commit", 2), ("Clear", 3)];
        let bw = (w - 20.0) / 3.0;
        for (i, (title, tag)) in pbtns.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(8.0 + i as f64 * bw, bar_y),
                    NSSize::new(bw - 4.0, 26.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(title));
            b.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            b.setTag(*tag);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(pathPanelActionClicked:)));
            }
            self.dock_bot_body.addSubview(&b);
        }
    }

    fn build_actions_inspector(&self, w: f64, h: f64) {
        let items = self.session.actions_panel.flat_items();
        let sel_idx = self.session.actions_panel.selected_flat_idx;
        let mut y = 6.0;

        let hdr = make_label(
            self.mtm,
            &format!("{} Actions (.atn Studio)", items.len()),
            NSRect::new(NSPoint::new(10.0, y), NSSize::new(w - 20.0, 16.0)),
            11.0,
            true,
        );
        self.dock_mid_body.addSubview(&hdr);
        y += 20.0;

        let scroll_h = (h - 64.0).max(52.0);
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(NSPoint::new(4.0, y), NSSize::new(w - 8.0, scroll_h)),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        let doc_h = (items.len() as f64 * 26.0 + 8.0).max(scroll_h);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - 20.0, doc_h)),
        );
        for (flat_idx, item) in items.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(4.0, 2.0 + flat_idx as f64 * 26.0),
                    NSSize::new(w - 28.0, 24.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            let prefix = if flat_idx == sel_idx { "▶ " } else { "  " };
            let title = format!("{prefix}{} ({})", item.action_name, item.step_count);
            b.setTitle(&NSString::from_str(&title));
            b.setAlignment(NSTextAlignment::Left);
            b.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            b.setTag(flat_idx as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(actionRowClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_mid_body.addSubview(&scroll);

        let bar_y = (h - 32.0).max(y + scroll_h + 2.0);
        let play_btn = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(8.0, bar_y),
                NSSize::new((w - 20.0) * 0.5, 24.0),
            ),
        );
        play_btn.setBezelStyle(NSBezelStyle::Push);
        play_btn.setTitle(&NSString::from_str("▶ Play"));
        play_btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        unsafe {
            play_btn.setTarget(Some(&*self.target));
            play_btn.setAction(Some(sel!(actionPlayClicked:)));
        }
        self.dock_mid_body.addSubview(&play_btn);

        let load_btn = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(12.0 + (w - 20.0) * 0.5, bar_y),
                NSSize::new((w - 20.0) * 0.5, 24.0),
            ),
        );
        load_btn.setBezelStyle(NSBezelStyle::Push);
        load_btn.setTitle(&NSString::from_str("Load .atn…"));
        load_btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        unsafe {
            load_btn.setTarget(Some(&*self.target));
            load_btn.setAction(Some(sel!(actionLoadAtnClicked:)));
        }
        self.dock_mid_body.addSubview(&load_btn);
        self.dock_mid_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_layers_inspector(&self, w: f64, h: f64) {
        let Some(tab) = self.session.active_tab_ref() else {
            let lbl = make_label(
                self.mtm,
                "No active document",
                NSRect::new(NSPoint::new(12.0, 14.0), NSSize::new(w - 24.0, 20.0)),
                12.0,
                false,
            );
            self.dock_bot_body.addSubview(&lbl);
            return;
        };

        let active_layer = tab
            .doc
            .active_layer_id
            .and_then(|id| tab.doc.layers.iter().find(|l| l.id == id));
        let modes = blend_modes_list();

        // Row 1: Kind filter bar (Photoshop 27.2.0 style)
        let flbl = make_label(
            self.mtm,
            "Kind",
            NSRect::new(NSPoint::new(8.0, 4.0), NSSize::new(34.0, 16.0)),
            10.0,
            false,
        );
        self.dock_bot_body.addSubview(&flbl);
        for (i, &(sym, tip)) in [
            ("photo", "Filter Pixel Layers"),
            ("circle.lefthalf.filled", "Filter Adjustment Layers"),
            ("textformat", "Filter Type Layers"),
            ("square.on.circle", "Filter Shape Layers"),
            ("cube", "Filter Smart Objects"),
        ]
        .iter()
        .enumerate()
        {
            let fb = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(46.0 + i as f64 * 26.0, 2.0),
                    NSSize::new(22.0, 18.0),
                ),
            );
            fb.setBordered(false);
            fb.setTitle(&NSString::from_str(""));
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(sym),
                None,
            ) {
                fb.setImage(Some(&img));
            }
            fb.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.70, 0.72, 0.76, 1.0,
            )));
            fb.setToolTip(Some(&NSString::from_str(tip)));
            self.dock_bot_body.addSubview(&fb);
        }

        // Row 2: Blend Mode + Opacity %
        let pop = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(self.mtm),
            NSRect::new(NSPoint::new(8.0, 24.0), NSSize::new(114.0, 22.0)),
            false,
        );
        for m in &modes {
            pop.addItemWithTitle(&NSString::from_str(&format!("{m:?}")));
        }
        if let Some(l) = active_layer {
            if let Some(pos) = modes.iter().position(|m| *m == l.blend_mode) {
                pop.selectItemAtIndex(pos as isize);
            }
        }
        unsafe {
            pop.setTarget(Some(&*self.target));
            pop.setAction(Some(sel!(layerBlendChanged:)));
        }
        self.dock_bot_body.addSubview(&pop);

        let op_lbl = make_label(
            self.mtm,
            &format!(
                "Op:{:.0}%",
                active_layer.map(|l| l.opacity * 100.0).unwrap_or(100.0)
            ),
            NSRect::new(NSPoint::new(126.0, 26.0), NSSize::new(48.0, 16.0)),
            10.0,
            false,
        );
        self.dock_bot_body.addSubview(&op_lbl);

        let op_sl = NSSlider::initWithFrame(
            NSSlider::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(176.0, 25.0),
                NSSize::new((w - 186.0).max(40.0), 18.0),
            ),
        );
        op_sl.setMinValue(0.0);
        op_sl.setMaxValue(100.0);
        op_sl.setDoubleValue(
            active_layer
                .map(|l| (l.opacity * 100.0) as f64)
                .unwrap_or(100.0),
        );
        op_sl.setContinuous(true);
        unsafe {
            op_sl.setTarget(Some(&*self.target));
            op_sl.setAction(Some(sel!(layerOpacityChanged:)));
        }
        self.dock_bot_body.addSubview(&op_sl);

        // Row 3: Lock 4-icon strip + Fill %
        let lk_lbl = make_label(
            self.mtm,
            "Lock:",
            NSRect::new(NSPoint::new(8.0, 50.0), NSSize::new(32.0, 16.0)),
            10.0,
            false,
        );
        self.dock_bot_body.addSubview(&lk_lbl);
        for (i, &(sym, tip)) in [
            ("checkerboard.rectangle", "Lock Transparent Pixels"),
            ("paintbrush", "Lock Image Pixels"),
            (
                "arrow.up.and.down.and.arrow.left.and.right",
                "Lock Position",
            ),
            ("lock.fill", "Lock All"),
        ]
        .iter()
        .enumerate()
        {
            let lb = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(40.0 + i as f64 * 20.0, 48.0),
                    NSSize::new(18.0, 18.0),
                ),
            );
            lb.setBordered(false);
            lb.setTitle(&NSString::from_str(""));
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(sym),
                None,
            ) {
                lb.setImage(Some(&img));
            }
            let is_on = active_layer.is_some_and(|l| match i {
                0 => l.locks.lock_transparent_pixels,
                1 => l.locks.lock_image_pixels,
                2 => l.locks.lock_position,
                _ => l.locks.lock_all || l.is_background,
            });
            let tint = if is_on {
                rgba8_to_nscolor(SpectrumDark::ACCENT)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.68, 0.70, 0.74, 1.0)
            };
            lb.setContentTintColor(Some(&tint));
            lb.setToolTip(Some(&NSString::from_str(tip)));
            if i == 3 {
                lb.setTag(99);
                unsafe {
                    lb.setTarget(Some(&*self.target));
                    lb.setAction(Some(sel!(layerLockClicked:)));
                }
            }
            self.dock_bot_body.addSubview(&lb);
        }

        let fill_lbl = make_label(
            self.mtm,
            &format!(
                "Fill:{:.0}%",
                active_layer
                    .map(|l| l.blending.fill_opacity * 100.0)
                    .unwrap_or(100.0)
            ),
            NSRect::new(NSPoint::new(126.0, 50.0), NSSize::new(48.0, 16.0)),
            10.0,
            false,
        );
        self.dock_bot_body.addSubview(&fill_lbl);

        let fill_sl = NSSlider::initWithFrame(
            NSSlider::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(176.0, 49.0),
                NSSize::new((w - 186.0).max(40.0), 18.0),
            ),
        );
        fill_sl.setMinValue(0.0);
        fill_sl.setMaxValue(100.0);
        fill_sl.setDoubleValue(
            active_layer
                .map(|l| (l.blending.fill_opacity * 100.0) as f64)
                .unwrap_or(100.0),
        );
        fill_sl.setContinuous(true);
        unsafe {
            fill_sl.setTarget(Some(&*self.target));
            fill_sl.setAction(Some(sel!(layerFillOpacityChanged:)));
        }
        self.dock_bot_body.addSubview(&fill_sl);

        self.dock_bot_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 72.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));

        let list_h = (h - 110.0).max(60.0);
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(NSPoint::new(4.0, 75.0), NSSize::new(w - 8.0, list_h)),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let row_h = 38.0;
        let vis_rows = self.session.visible_layer_rows();
        let total_h = (vis_rows.len() as f64 * row_h).max(list_h);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - 20.0, total_h)),
        );

        let mut ry = 2.0;
        for meta in &vis_rows {
            let Some(layer) = tab.doc.layer(meta.id) else {
                continue;
            };
            let selected = tab.doc.active_layer_id == Some(layer.id)
                || tab.selected_layers.contains(&layer.id);
            let row_bg = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(2.0, ry), NSSize::new(w - 24.0, row_h - 2.0)),
            );
            row_bg.setBoxType(NSBoxType::Custom);
            row_bg.setCornerRadius(3.0);
            let row_col = if selected {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.20, 0.34, 0.56, 0.85)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.20, 0.20, 0.22, 1.0)
            };
            row_bg.setFillColor(&row_col);
            row_bg.setBorderWidth(0.0);
            content.addSubview(&row_bg);

            let eye = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(6.0, ry + 8.0), NSSize::new(22.0, 20.0)),
            );
            eye.setBordered(false);
            eye.setTitle(&NSString::from_str(""));
            let sym = if layer.visible { "eye" } else { "eye.slash" };
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(sym),
                None,
            ) {
                eye.setImage(Some(&img));
            }
            let eye_tint = if layer.visible {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.88, 0.90, 0.94, 1.0)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.45, 0.46, 0.50, 0.85)
            };
            eye.setContentTintColor(Some(&eye_tint));
            eye.setTag(layer.id.0 as isize);
            eye.setToolTip(Some(&NSString::from_str("Toggle Layer Visibility")));
            unsafe {
                eye.setTarget(Some(&*self.target));
                eye.setAction(Some(sel!(layerVisToggled:)));
            }
            content.addSubview(&eye);

            let mut x_off = 30.0 + (meta.depth as f64) * 12.0;
            if meta.is_group {
                let disc = NSButton::initWithFrame(
                    NSButton::alloc(self.mtm),
                    NSRect::new(NSPoint::new(x_off, ry + 8.0), NSSize::new(16.0, 20.0)),
                );
                disc.setBordered(false);
                disc.setTitle(&NSString::from_str(if meta.group_expanded {
                    "▾"
                } else {
                    "▸"
                }));
                disc.setFont(Some(&NSFont::systemFontOfSize(11.0)));
                disc.setTag(layer.id.0 as isize);
                unsafe {
                    disc.setTarget(Some(&*self.target));
                    disc.setAction(Some(sel!(layerGroupToggle:)));
                }
                content.addSubview(&disc);
                x_off += 16.0;
            }

            // Live 34x26 layer thumbnail preview (Photoshop/Photato style)
            let thumb_frame = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(x_off, ry + 5.0), NSSize::new(34.0, 26.0)),
            );
            thumb_frame.setBoxType(NSBoxType::Custom);
            thumb_frame.setCornerRadius(1.5);
            thumb_frame.setBorderWidth(1.0);
            thumb_frame.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.42, 0.44, 0.48, 0.9,
            ));
            thumb_frame.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.14, 0.14, 0.16, 1.0,
            ));
            content.addSubview(&thumb_frame);

            let iv = NSImageView::initWithFrame(
                NSImageView::alloc(self.mtm),
                NSRect::new(NSPoint::new(x_off + 1.0, ry + 6.0), NSSize::new(32.0, 24.0)),
            );
            iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            if let Some(thumb_img) =
                make_layer_thumbnail_image(layer, tab.doc.width, tab.doc.height)
            {
                iv.setImage(Some(&thumb_img));
            }
            content.addSubview(&iv);
            x_off += 40.0;

            let mask_reserve = if meta.has_mask { 30.0 } else { 0.0 }
                + if meta.is_locked || layer.is_background {
                    22.0
                } else {
                    0.0
                };
            let prefix = format!(
                "{}{}",
                if meta.clipped { "↳ " } else { "" },
                if !meta.kind_tag.is_empty() {
                    format!("[{}] ", meta.kind_tag)
                } else {
                    String::new()
                },
            );
            let display_name = format!("{prefix}{}", layer.name);

            let name_btn: Retained<RussetLayerRowButton> = {
                let this =
                    self.mtm
                        .alloc::<RussetLayerRowButton>()
                        .set_ivars(LayerRowButtonIvars {
                            layer_id: layer.id.0,
                        });
                unsafe {
                    msg_send![
                        super(this),
                        initWithFrame: NSRect::new(
                            NSPoint::new(x_off, ry + 7.0),
                            NSSize::new((w - 28.0 - x_off - mask_reserve).max(40.0), 22.0)
                        )
                    ]
                }
            };
            name_btn.setBordered(false);
            name_btn.setAlignment(NSTextAlignment::Left);
            name_btn.setTitle(&NSString::from_str(&display_name));
            name_btn.setFont(Some(&NSFont::systemFontOfSize(11.5)));
            name_btn.setTag(layer.id.0 as isize);
            name_btn.setToolTip(Some(&NSString::from_str(
                "Click to select · Double-click to rename · Right-click for Layer Options",
            )));
            unsafe {
                name_btn.setTarget(Some(&*self.target));
                name_btn.setAction(Some(sel!(layerRowClicked:)));
            }
            content.addSubview(&name_btn);

            if meta.has_mask {
                let is_mask_editing = tab.editing_mask && tab.doc.active_layer_id == Some(layer.id);
                let mbtn = NSButton::initWithFrame(
                    NSButton::alloc(self.mtm),
                    NSRect::new(NSPoint::new(w - 54.0, ry + 8.0), NSSize::new(26.0, 20.0)),
                );
                mbtn.setBezelStyle(NSBezelStyle::Push);
                mbtn.setTitle(&NSString::from_str(if !meta.mask_enabled {
                    "×M"
                } else if is_mask_editing {
                    "■M"
                } else {
                    "M"
                }));
                mbtn.setFont(Some(&NSFont::boldSystemFontOfSize(9.5)));
                mbtn.setTag(layer.id.0 as isize);
                mbtn.setToolTip(Some(&NSString::from_str(
                    "Click to toggle painting Layer Mask vs RGB · Option+Click to Enable/Disable Mask",
                )));
                unsafe {
                    mbtn.setTarget(Some(&*self.target));
                    mbtn.setAction(Some(sel!(layerMaskTargetClicked:)));
                }
                content.addSubview(&mbtn);
            }

            if meta.is_locked || layer.is_background {
                let lock_iv = NSImageView::initWithFrame(
                    NSImageView::alloc(self.mtm),
                    NSRect::new(NSPoint::new(w - 44.0, ry + 10.0), NSSize::new(14.0, 14.0)),
                );
                if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    &NSString::from_str("lock.fill"),
                    None,
                ) {
                    lock_iv.setImage(Some(&img));
                }
                lock_iv.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.70, 0.72, 0.76, 0.9,
                )));
                content.addSubview(&lock_iv);
            }

            ry += row_h;
        }
        scroll.setDocumentView(Some(&content));
        self.dock_bot_body.addSubview(&scroll);

        let bar_y = h - 32.0;
        let actions: [(&str, isize, Sel); 6] = [
            ("+", 1, sel!(layerActionClicked:)),
            ("Mask", 7, sel!(layerActionClicked:)),
            ("Adj", 0, sel!(layerAdjMenuClicked:)),
            ("Grp", 8, sel!(layerActionClicked:)),
            ("Dup", 2, sel!(layerActionClicked:)),
            ("Del", 3, sel!(layerActionClicked:)),
        ];
        let bw = (w - 20.0) / 6.0;
        for (i, (lbl, tag, action_sel)) in actions.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(8.0 + i as f64 * bw, bar_y),
                    NSSize::new(bw - 3.0, 24.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(lbl));
            b.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            b.setTag(*tag);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(*action_sel));
            }
            self.dock_bot_body.addSubview(&b);
        }
    }

    fn build_color_inspector(&self, w: f64, h: f64) {
        let fg = self.session.fg_color;
        let bg = self.session.bg_color;
        let picker_h = (h - 46.0).clamp(90.0, 140.0);
        let picker = RussetColor2DView::new(
            self.mtm,
            NSRect::new(NSPoint::new(10.0, 6.0), NSSize::new(w - 20.0, picker_h)),
        );
        self.dock_top_body.addSubview(&picker);

        let bar_y = picker_h + 12.0;
        // Overlapping square BG & FG color chips
        let bg_box = NSBox::initWithFrame(
            NSBox::alloc(self.mtm),
            NSRect::new(NSPoint::new(22.0, bar_y + 6.0), NSSize::new(18.0, 18.0)),
        );
        bg_box.setBoxType(NSBoxType::Custom);
        bg_box.setCornerRadius(1.5);
        bg_box.setBorderWidth(1.0);
        bg_box.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.7, 0.72, 0.75, 1.0,
        ));
        bg_box.setFillColor(&rgb8_to_nscolor(bg));
        self.dock_top_body.addSubview(&bg_box);

        let fg_box = NSBox::initWithFrame(
            NSBox::alloc(self.mtm),
            NSRect::new(NSPoint::new(10.0, bar_y), NSSize::new(20.0, 20.0)),
        );
        fg_box.setBoxType(NSBoxType::Custom);
        fg_box.setCornerRadius(1.5);
        fg_box.setBorderWidth(1.5);
        fg_box.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.92, 0.94, 0.98, 1.0,
        ));
        fg_box.setFillColor(&rgb8_to_nscolor(fg));
        self.dock_top_body.addSubview(&fg_box);

        let hex = make_label(
            self.mtm,
            &format!(
                "#{:02X}{:02X}{:02X}  ({},{},{})",
                fg[0], fg[1], fg[2], fg[0], fg[1], fg[2]
            ),
            NSRect::new(NSPoint::new(48.0, bar_y + 4.0), NSSize::new(146.0, 16.0)),
            10.5,
            true,
        );
        self.dock_top_body.addSubview(&hex);

        let swap = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(NSPoint::new(w - 64.0, bar_y + 1.0), NSSize::new(26.0, 22.0)),
        );
        swap.setBezelStyle(NSBezelStyle::Push);
        swap.setTitle(&NSString::from_str("X"));
        swap.setFont(Some(&NSFont::systemFontOfSize(10.0)));
        unsafe {
            swap.setTarget(Some(&*self.target));
            swap.setAction(Some(sel!(swapColorsClicked:)));
        }
        self.dock_top_body.addSubview(&swap);

        let def = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(NSPoint::new(w - 34.0, bar_y + 1.0), NSSize::new(26.0, 22.0)),
        );
        def.setBezelStyle(NSBezelStyle::Push);
        def.setTitle(&NSString::from_str("D"));
        def.setFont(Some(&NSFont::systemFontOfSize(10.0)));
        unsafe {
            def.setTarget(Some(&*self.target));
            def.setAction(Some(sel!(resetColorsClicked:)));
        }
        self.dock_top_body.addSubview(&def);

        self.dock_top_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_swatches_inspector(&self, w: f64, h: f64) {
        let swatches = spectrum_swatches();
        let cols = 7usize;
        let sz = 30.0;
        let gap = 5.0;
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 8.0).max(40.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        let rows = swatches.len().div_ceil(cols);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w - 20.0, (rows as f64 * (sz + gap) + 12.0).max(h - 8.0)),
            ),
        );
        for (i, rgb) in swatches.iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let bx = 6.0 + c as f64 * (sz + gap);
            let by = 4.0 + r as f64 * (sz + gap);
            let box_v = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(bx, by), NSSize::new(sz, sz)),
            );
            box_v.setBoxType(NSBoxType::Custom);
            box_v.setCornerRadius(2.0);
            box_v.setFillColor(&rgb8_to_nscolor(*rgb));
            box_v.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.35, 0.35, 0.37, 1.0,
            ));
            content.addSubview(&box_v);

            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(bx, by), NSSize::new(sz, sz)),
            );
            b.setBordered(false);
            b.setTitle(&NSString::from_str(""));
            b.setTag(i as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(swatchClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_top_body.addSubview(&scroll);
        self.dock_top_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_gradients_inspector(&self, w: f64, h: f64) {
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 38.0).max(40.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        let presets = russet_ui_core::GradientEditorState::PRESET_NAMES;
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w - 20.0, (presets.len() as f64 * 26.0 + 8.0).max(h - 38.0)),
            ),
        );
        for (i, name) in presets.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(4.0, 2.0 + i as f64 * 26.0),
                    NSSize::new(w - 28.0, 23.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(name));
            b.setAlignment(NSTextAlignment::Left);
            b.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            b.setTag(i as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(gradientPresetClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_top_body.addSubview(&scroll);

        let edit_btn = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(NSPoint::new(8.0, h - 30.0), NSSize::new(w - 16.0, 24.0)),
        );
        edit_btn.setBezelStyle(NSBezelStyle::Push);
        edit_btn.setTitle(&NSString::from_str("Open Gradient Editor…"));
        edit_btn.setFont(Some(&NSFont::systemFontOfSize(10.5)));
        edit_btn.setTag(99);
        unsafe {
            edit_btn.setTarget(Some(&*self.target));
            edit_btn.setAction(Some(sel!(gradientPresetClicked:)));
        }
        self.dock_top_body.addSubview(&edit_btn);
        self.dock_top_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_adjust_inspector(&self, w: f64, h: f64) {
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 8.0).max(60.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let list = quick_adjust_commands();
        let icons = [
            ("chart.bar.fill", "Levels"),
            ("point.topleft.down.curvedto.point.bottomright.up", "Curves"),
            ("sun.max.fill", "B / C"),
            ("paintpalette.fill", "Hue/Sat"),
            ("plusminus.circle", "Exposure"),
            ("sparkles", "Vibrance"),
            ("scale.3d", "Color Bal"),
            ("circle.lefthalf.filled", "B & W"),
            ("camera.filters", "Photo Flt"),
            ("slider.horizontal.3", "Ch Mixer"),
            ("square.grid.2x2.fill", "Posterize"),
            ("circle.righthalf.filled", "Threshold"),
            ("arrow.2.squarepath", "Invert"),
            ("drop.fill", "Gauss Blur"),
            ("triangle.fill", "USM"),
            ("waveform", "Red Noise"),
            ("camera.aperture", "Cam Raw"),
        ];
        let cols = 4usize;
        let cw = ((w - 24.0) / cols as f64).floor();
        let ch = 38.0;
        let rows = list.len().div_ceil(cols);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w - 20.0, (rows as f64 * (ch + 4.0) + 10.0).max(h - 8.0)),
            ),
        );
        for (i, (title, _)) in list.iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let bx = 4.0 + c as f64 * cw;
            let by = 4.0 + r as f64 * (ch + 4.0);
            let (sym, short_lbl) = icons
                .get(i)
                .copied()
                .unwrap_or(("slider.horizontal.3", title));
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(bx, by), NSSize::new(cw - 4.0, ch)),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(short_lbl));
            b.setFont(Some(&NSFont::systemFontOfSize(9.5)));
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(sym),
                None,
            ) {
                b.setImage(Some(&img));
                b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageAbove);
            }
            b.setToolTip(Some(&NSString::from_str(title)));
            b.setTag(i as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(adjustButtonClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_mid_body.addSubview(&scroll);
        self.dock_mid_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_history_inspector(&self, w: f64, h: f64) {
        let Some(tab) = self.session.active_tab_ref() else {
            return;
        };
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 8.0).max(60.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let entries = tab.history.entries();
        let cur = tab.history.cursor();
        let row_h = 22.0;
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w - 20.0, (entries.len() as f64 * row_h + 8.0).max(h - 8.0)),
            ),
        );
        for (i, entry) in entries.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(4.0, 2.0 + i as f64 * row_h),
                    NSSize::new(w - 28.0, 20.0),
                ),
            );
            b.setBordered(i == cur);
            b.setAlignment(NSTextAlignment::Left);
            let marker = if i == cur { "● " } else { "   " };
            b.setTitle(&NSString::from_str(&format!("{}{}", marker, entry.label)));
            b.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            b.setTag(i as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(historyRowClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_mid_body.addSubview(&scroll);
        self.dock_mid_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn refresh_status_bar(&self) {
        let doc_info = if let Some(tab) = self.session.active_tab_ref() {
            format!(
                "{:.0}%   |   Doc: {} × {} px ({:?})   |   Layers: {}   |   Tool: {}",
                tab.zoom * 100.0,
                tab.doc.width,
                tab.doc.height,
                tab.doc.depth,
                tab.doc.layers.len(),
                self.session.tool.title(),
            )
        } else {
            format!("No Document   |   Tool: {}", self.session.tool.title())
        };
        let gpu = format!(
            "{} ({})",
            self.session.engine.kind().label(),
            self.session.engine.device_name()
        );
        let skip_msg = self.session.status_message.is_empty()
            || self.session.status_message.starts_with("Tool:")
            || self.session.status_message.starts_with("Switched to ");
        let text = if skip_msg {
            format!("{doc_info}   |   {gpu}")
        } else {
            format!(
                "{doc_info}   |   {}   |   {gpu}",
                self.session.status_message
            )
        };
        self.status_label.setStringValue(&NSString::from_str(&text));
    }
}

/// Entry point: launches the native macOS AppKit desktop shell.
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

fn build_full_nsmenu_bar(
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

fn build_minimal_nsmenu_bar(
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

fn populate_menu_nodes(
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
fn add_menu_action(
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

fn macos_menu_shortcut_for_command(cmd_id: &str, shortcut: &str) -> (String, NSEventModifierFlags) {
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

fn parse_macos_shortcut(shortcut: &str) -> (String, NSEventModifierFlags) {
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

fn make_bg_box(
    mtm: MainThreadMarker,
    frame: NSRect,
    color: russet_ui_core::Rgba8,
) -> Retained<NSBox> {
    let b = NSBox::initWithFrame(NSBox::alloc(mtm), frame);
    b.setBoxType(NSBoxType::Custom);
    b.setBorderWidth(0.0);
    b.setFillColor(&rgba8_to_nscolor(color));
    b
}

fn clear_subviews(view: &NSView) {
    let subs = view.subviews();
    for i in (0..subs.count()).rev() {
        let v = subs.objectAtIndex(i);
        v.removeFromSuperview();
    }
}

fn rgba8_to_nscolor(c: russet_ui_core::Rgba8) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        c.r as f64 / 255.0,
        c.g as f64 / 255.0,
        c.b as f64 / 255.0,
        c.a as f64 / 255.0,
    )
}

fn rgb8_to_nscolor(c: [u8; 3]) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        c[0] as f64 / 255.0,
        c[1] as f64 / 255.0,
        c[2] as f64 / 255.0,
        1.0,
    )
}

fn nscolor_to_rgb8(color: &NSColor) -> [u8; 3] {
    let mut r = 0.0_f64;
    let mut g = 0.0_f64;
    let mut b = 0.0_f64;
    let mut a = 1.0_f64;
    if let Some(srgb) = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) {
        unsafe {
            srgb.getRed_green_blue_alpha(&mut r, &mut g, &mut b, &mut a);
        }
    }
    [
        (r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (b.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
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
        ("Levels…", "adj.levels"),
        ("Curves…", "adj.curves"),
        ("Brightness / Contrast…", "adj.bc"),
        ("Hue / Saturation…", "adj.hue_sat"),
        ("Exposure…", "adj.exposure"),
        ("Vibrance…", "adj.vibrance"),
        ("Color Balance…", "adj.color_bal"),
        ("Black & White…", "adj.bw"),
        ("Photo Filter…", "adj.photo_filter"),
        ("Channel Mixer…", "adj.channel_mixer"),
        ("Posterize…", "adj.posterize"),
        ("Threshold…", "adj.threshold"),
        ("Invert", "adj.invert"),
        ("Gaussian Blur…", "filter.gaussian_blur"),
        ("Unsharp Mask…", "filter.usm"),
        ("Reduce Noise…", "filter.reduce_noise"),
        ("Camera Raw Filter…", "filter.camera_raw"),
    ]
}

fn spectrum_swatches() -> &'static [[u8; 3]] {
    &[
        [0, 0, 0],
        [64, 64, 64],
        [128, 128, 128],
        [192, 192, 192],
        [255, 255, 255],
        [38, 128, 235],
        [235, 64, 52],
        [245, 146, 39],
        [247, 211, 49],
        [72, 196, 110],
        [45, 180, 214],
        [152, 84, 235],
        [140, 26, 26],
        [156, 86, 18],
        [163, 134, 18],
        [26, 117, 57],
        [20, 96, 138],
        [89, 36, 150],
    ]
}

fn make_layer_thumbnail_image(
    layer: &russet_core::Layer,
    _doc_w: u32,
    _doc_h: u32,
) -> Option<Retained<NSImage>> {
    use russet_core::LayerContent;

    let sym_icon = |name: &str| {
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
    };

    let tw: usize = 64;
    let th: usize = 48;
    let mut rgba = vec![0u8; tw * th * 4];

    // Fill 8px Photoshop checkerboard backdrop first
    for y in 0..th {
        for x in 0..tw {
            let light = ((x / 8) + (y / 8)) % 2 == 0;
            let c = if light { 204u8 } else { 153u8 };
            let i = (y * tw + x) * 4;
            rgba[i] = c;
            rgba[i + 1] = c;
            rgba[i + 2] = c;
            rgba[i + 3] = 255;
        }
    }

    let composite_pixel = |buf: &mut [u8], idx: usize, p: russet_core::Pixel| {
        let a = p.a.clamp(0.0, 1.0);
        let inv = 1.0 - a;
        let br = buf[idx] as f32 / 255.0;
        let bg = buf[idx + 1] as f32 / 255.0;
        let bb = buf[idx + 2] as f32 / 255.0;
        buf[idx] = ((p.r.clamp(0.0, 1.0) * a + br * inv) * 255.0).round() as u8;
        buf[idx + 1] = ((p.g.clamp(0.0, 1.0) * a + bg * inv) * 255.0).round() as u8;
        buf[idx + 2] = ((p.b.clamp(0.0, 1.0) * a + bb * inv) * 255.0).round() as u8;
        buf[idx + 3] = 255;
    };

    match &layer.content {
        LayerContent::Raster(surf) => {
            let sw = surf.width().max(1);
            let sh = surf.height().max(1);
            for y in 0..th {
                let sy = ((y as u64 * sh as u64) / th as u64).min(sh as u64 - 1) as u32;
                for x in 0..tw {
                    let sx = ((x as u64 * sw as u64) / tw as u64).min(sw as u64 - 1) as u32;
                    let p = surf.get_pixel_f32(sx, sy);
                    composite_pixel(&mut rgba, (y * tw + x) * 4, p);
                }
            }
        }
        LayerContent::PagedRaster(paged) => {
            let sw = paged.width().max(1);
            let sh = paged.height().max(1);
            for y in 0..th {
                let sy = ((y as u64 * sh as u64) / th as u64).min(sh as u64 - 1) as u32;
                for x in 0..tw {
                    let sx = ((x as u64 * sw as u64) / tw as u64).min(sw as u64 - 1) as u32;
                    let p = paged.get_pixel_f32(sx, sy);
                    composite_pixel(&mut rgba, (y * tw + x) * 4, p);
                }
            }
        }
        LayerContent::SolidFill(px) => {
            for y in 0..th {
                for x in 0..tw {
                    composite_pixel(&mut rgba, (y * tw + x) * 4, *px);
                }
            }
        }
        LayerContent::GradientFill(g) => {
            let c0 = g
                .gradient
                .color_stops
                .first()
                .map(|s| s.rgb)
                .unwrap_or([0, 0, 0]);
            let c1 = g
                .gradient
                .color_stops
                .last()
                .map(|s| s.rgb)
                .unwrap_or([255, 255, 255]);
            for y in 0..th {
                for x in 0..tw {
                    let t = x as f32 / (tw - 1) as f32;
                    let p = russet_core::Pixel::new(
                        (c0[0] as f32 * (1.0 - t) + c1[0] as f32 * t) / 255.0,
                        (c0[1] as f32 * (1.0 - t) + c1[1] as f32 * t) / 255.0,
                        (c0[2] as f32 * (1.0 - t) + c1[2] as f32 * t) / 255.0,
                        1.0,
                    );
                    composite_pixel(&mut rgba, (y * tw + x) * 4, p);
                }
            }
        }
        LayerContent::SmartObject(so) => {
            if let Some(surf) = so.raster_cache.as_ref() {
                let sw = surf.width().max(1);
                let sh = surf.height().max(1);
                for y in 0..th {
                    let sy = ((y as u64 * sh as u64) / th as u64).min(sh as u64 - 1) as u32;
                    for x in 0..tw {
                        let sx = ((x as u64 * sw as u64) / tw as u64).min(sw as u64 - 1) as u32;
                        let p = surf.get_pixel_f32(sx, sy);
                        composite_pixel(&mut rgba, (y * tw + x) * 4, p);
                    }
                }
            } else {
                return sym_icon("doc.on.doc");
            }
        }
        LayerContent::Adjustment(_) => return sym_icon("circle.lefthalf.filled"),
        LayerContent::Text(_) => return sym_icon("textformat"),
        LayerContent::VectorShape(_) => return sym_icon("square.on.circle"),
        LayerContent::Group { .. } => return sym_icon("folder"),
    }

    let cs = CGColorSpace::new_device_rgb()?;
    let data = objc2_core_foundation::CFData::from_bytes(&rgba);
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let bitmap_info = CGBitmapInfo(CGImageAlphaInfo::Last.0);
    let cg = unsafe {
        CGImage::new(
            tw,
            th,
            8,
            32,
            tw * 4,
            Some(&cs),
            bitmap_info,
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }?;
    Some(NSImage::initWithCGImage_size(
        NSImage::alloc(),
        &cg,
        NSSize::new(32.0, 24.0),
    ))
}

fn make_canvas_scroller(
    mtm: MainThreadMarker,
    frame: NSRect,
    uid: u64,
    vertical: bool,
    target: &MacActionTarget,
) -> Retained<NSScroller> {
    let sc = NSScroller::initWithFrame(NSScroller::alloc(mtm), frame);
    sc.setScrollerStyle(NSScrollerStyle::Legacy);
    sc.setKnobStyle(NSScrollerKnobStyle::Light);
    sc.setControlSize(NSControlSize::Small);
    sc.setEnabled(false);
    sc.setKnobProportion(1.0);
    sc.setDoubleValue(0.5);
    sc.setTag(uid as isize);
    unsafe {
        sc.setTarget(Some(target));
        sc.setAction(Some(if vertical {
            sel!(canvasVScrollerChanged:)
        } else {
            sel!(canvasHScrollerChanged:)
        }));
    }
    sc
}

const SAVE_FORMAT_CHOICES: &[(&str, &str)] = &[
    ("PNG (*.png)", "png"),
    ("JPEG (*.jpg)", "jpg"),
    ("Photoshop (*.psd)", "psd"),
    ("Large Document Format (*.psb)", "psb"),
    ("TIFF (*.tiff)", "tiff"),
    ("WebP (*.webp)", "webp"),
    ("Photoshop PDF / PDF/X (*.pdf)", "pdf"),
    ("Linear DNG (*.dng)", "dng"),
    ("OpenEXR (*.exr)", "exr"),
    ("CompuServe GIF (*.gif)", "gif"),
    ("BMP (*.bmp)", "bmp"),
    ("Targa (*.tga)", "tga"),
    ("Photato (*.photato)", "photato"),
    ("Russet (*.russet)", "russet"),
];

fn stem_without_ext(name: &str) -> String {
    let p = std::path::Path::new(name);
    if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        let known = [
            "png", "jpg", "jpeg", "psd", "psb", "tif", "tiff", "webp", "pdf", "dng", "exr", "gif",
            "bmp", "tga", "photato", "russet", "hdr", "avif", "heic", "svg",
        ];
        if known.contains(&lower.as_str()) {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                if !stem.is_empty() {
                    return stem.to_string();
                }
            }
        }
    }
    name.to_string()
}

struct SaveFormatTargetIvars {
    panel: Retained<NSSavePanel>,
    popup: Retained<NSPopUpButton>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetSaveFormatTarget"]
    #[ivars = SaveFormatTargetIvars]
    struct RussetSaveFormatTarget;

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
    fn new(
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

#[allow(dead_code)]
fn _unused_sel(_: Sel, _: DialogKind, _: &NSControl) {}
