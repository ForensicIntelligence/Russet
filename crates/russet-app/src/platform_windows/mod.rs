//! Native Windows Win32 + Fluent Dark DWM shell for Russet (Wave N3).
//!
//! Zero Electron, zero WebView, zero egui. Pure Rust driving native Win32 (`HWND`, `HMENU`,
//! DWM Dark Mode, double-buffered GDI/DIB canvas, owned floating document windows, native
//! modeless `DialogSpec` windows, movable About card, and Windows `IFileOpenDialog`/`IFileSaveDialog`).

mod canvas;
mod dialogs;
mod home_and_new;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, FrameRect, InvalidateRect, Polygon, SelectObject, SetBkColor, SetBkMode,
    SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FF_SWISS, HBRUSH, HDC, HFONT,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, TBM_SETPOS,
    TBM_SETRANGEMAX, TBM_SETRANGEMIN,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateMenu, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, DrawMenuBar, GetClientRect, GetDlgCtrlID, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, KillTimer, LoadCursorW, MessageBoxW, MoveWindow,
    PostQuitMessage, RegisterClassExW, SendMessageW, SetLayeredWindowAttributes, SetMenu, SetTimer,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, TrackPopupMenu, TranslateMessage,
    BS_AUTOCHECKBOX, BS_PUSHBUTTON, CBN_SELCHANGE, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, HMENU,
    IDC_ARROW, IDNO, IDYES, LWA_ALPHA, MB_ICONWARNING, MB_YESNO, MB_YESNOCANCEL, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, SW_HIDE, SW_SHOW, TPM_LEFTALIGN, TPM_TOPALIGN,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_HSCROLL, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_PAINT, WM_RBUTTONDOWN, WM_SETFONT, WM_SIZE, WM_TIMER, WM_USER, WNDCLASSEXW, WS_CHILD,
    WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

const TBM_GETPOS: u32 = WM_USER;

use russet_core::{BlendMode, LayerId};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_ui_core::{
    build_full_menu_tree, hsv_to_rgb, rgb_to_hsv, ActiveTool, CommandOutcome, ControlValue,
    DialogKind, GradientStyleUi, MenuBarPrefs, MenuNode, NewDocCategory, Point2, PropertyControl,
    PropertyValue, RussetSession, SelectionCombineMode, SpectrumDark, UpdateHints,
};

use crate::launch::LaunchConfig;

use self::canvas::{canvas_wnd_proc, CANVAS_CLASS_NAME};
use self::dialogs::{
    about_wnd_proc, create_win_about_card, create_win_dialog_window, create_win_splash_card,
    dialog_wnd_proc, enable_dark_titlebar, splash_wnd_proc, update_win_dialog_label,
    WinAboutDragState, WinDialogState, ABOUT_CLASS_NAME, DIALOG_CLASS_NAME, SPLASH_CLASS_NAME,
};
use self::home_and_new::{
    create_win_home_view, create_win_new_doc_window, home_wnd_proc, new_doc_wnd_proc,
    WinNewDocState, HOME_CLASS_NAME, NEWDOC_CLASS_NAME,
};

const MAIN_CLASS_NAME: &str = "RussetWinMain";
const FLOATING_CLASS_NAME: &str = "RussetWinFloatingDoc";
const RAIL_CLASS_NAME: &str = "RussetWinToolRail";
const TABBAR_CLASS_NAME: &str = "RussetWinTabBar";
const INAPP_MENU_CLASS_NAME: &str = "RussetWinInAppMenu";

const TIMER_ANTS: usize = 1;
const TIMER_SPLASH: usize = 2;
const MENU_CMD_BASE: usize = 20000;
const TOOL_SUB_CMD_BASE: usize = 40000;
const CTX_CMD_BASE: usize = 45000;
const TAB_CTX_CMD_BASE: usize = 46000;

const ID_OPT_SIZE: isize = 5001;
const ID_OPT_HARD: isize = 5002;
const ID_OPT_OPACITY: isize = 5003;
const ID_OPT_SEL_BASE: isize = 5010;
const ID_OPT_FEATHER: isize = 5015;
const ID_OPT_GRAD_BASE: isize = 5020;
const ID_OPT_QUICK_BASE: isize = 5030;
const ID_DOCK_TAB_BASE: isize = 5100;
const ID_LAYER_BLEND: isize = 5200;
const ID_LAYER_OPACITY: isize = 5201;
const ID_LAYER_ACTION_BASE: isize = 5210;
const ID_LAYER_ROW_BASE: isize = 5300;
const ID_LAYER_EYE_BASE: isize = 5600;
const ID_ADJUST_BASE: isize = 6000;
const ID_HISTORY_BASE: isize = 6200;
const ID_SWATCH_BASE: isize = 6500;
const ID_COLOR_SWAP: isize = 6601;
const ID_COLOR_RESET: isize = 6602;
const ID_CHAN_ROW_BASE: isize = 6700;
const ID_CHAN_EYE_BASE: isize = 6800;
const ID_CHAN_SAVE: isize = 6901;
const ID_CHAN_LOAD: isize = 6902;
const ID_CHAN_DEL: isize = 6903;
const ID_ACTION_ROW_BASE: isize = 7000;
const ID_ACTION_PLAY: isize = 7401;
const ID_ACTION_LOAD: isize = 7402;
const ID_PROP_SLIDER_BASE: isize = 7500;
const ID_PROP_TOGGLE_BASE: isize = 7600;
const ID_PROP_CHOICE_BASE: isize = 7700;
const ID_PROP_ACTION_BASE: isize = 7800;
const ID_CTX_BAR_BASE: isize = 7900;
const ID_TIMELINE_PLAY: isize = 7950;
const ID_TIMELINE_ADD: isize = 7951;
const ID_TIMELINE_DEL: isize = 7952;
const ID_COLOR_HUE: isize = 7960;
const ID_COLOR_SAT: isize = 7961;
const ID_COLOR_VAL: isize = 7962;

thread_local! {
    static WIN_APP: RefCell<Option<WinAppState>> = const { RefCell::new(None) };
}

pub fn with_win_app<R>(f: impl FnOnce(&mut WinAppState) -> R) -> Option<R> {
    WIN_APP.with(|cell| {
        let Ok(mut b) = cell.try_borrow_mut() else {
            return None;
        };
        b.as_mut().map(f)
    })
}

/// Safely destroys `About Russet` outside `WIN_APP`'s `RefCell` borrow so synchronous
/// `WM_ACTIVATE(WA_INACTIVE)` cannot re-enter and panic.
pub fn close_about_window_safe() {
    let hwnd = with_win_app(|app| app.about_hwnd.take()).flatten();
    if let Some(h) = hwnd {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

/// Immediately dismisses the startup splash (e.g. on any keystroke, click, or tap), never quitting.
pub fn dismiss_splash_now() {
    let pair = with_win_app(|app| {
        app.splash_ready_at = None;
        app.splash_fade_started = None;
        app.splash_hwnd.take().map(|h| (h, app.main_hwnd))
    })
    .flatten();
    if let Some((sh, main_hwnd)) = pair {
        unsafe {
            let _ = KillTimer(main_hwnd, TIMER_SPLASH);
            let _ = DestroyWindow(sh);
        }
    }
}

pub fn utf16_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn utf16_slice(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub struct FloatingWinEntry {
    pub hwnd: HWND,
    pub canvas: HWND,
}

pub struct WinAppState {
    pub hinst: HINSTANCE,
    pub session: RussetSession,
    pub main_hwnd: HWND,
    pub in_app_menu_hwnd: HWND,
    pub options_hwnd: HWND,
    pub opt_tool_lbl: HWND,
    pub opt_size_lbl: HWND,
    pub opt_size_sl: HWND,
    pub opt_hard_lbl: HWND,
    pub opt_hard_sl: HWND,
    pub opt_op_lbl: HWND,
    pub opt_op_sl: HWND,
    pub opt_sel_btns: [HWND; 4],
    pub opt_feather_lbl: HWND,
    pub opt_feather_sl: HWND,
    pub opt_grad_btns: [HWND; 5],
    pub opt_quick_btns: [HWND; 5], // Fit, 100%, Rulers, Apply Crop, Cancel Crop
    pub ctx_tab_uid: u64,
    pub rail_hwnd: HWND,
    pub tabbar_hwnd: HWND,
    pub main_canvas_hwnd: HWND,
    pub ctx_bar_hwnd: HWND,
    pub ctx_bar_children: Vec<HWND>,
    pub ctx_bar_cmds: Vec<String>,
    pub timeline_hwnd: HWND,
    pub timeline_children: Vec<HWND>,
    pub dock_hwnd: HWND,
    pub dock_body_hwnd: HWND,
    pub status_hwnd: HWND,
    pub ui_font: HFONT,
    pub panel_brush: HBRUSH,
    #[allow(dead_code)]
    pub chrome_brush: HBRUSH,
    pub field_brush: HBRUSH,
    pub global_hmenu: HMENU,
    pub top_level_popups: Vec<(String, HMENU)>,
    pub menu_id_by_cmd: Vec<String>,
    pub floating_windows: HashMap<u64, FloatingWinEntry>,
    pub home_hwnd: Option<HWND>,
    pub new_doc_window: Option<WinNewDocState>,
    pub splash_hwnd: Option<HWND>,
    pub splash_ready_at: Option<Instant>,
    pub splash_fade_started: Option<Instant>,
    pub about_hwnd: Option<HWND>,
    pub about_drag: WinAboutDragState,
    pub active_dialog: Option<WinDialogState>,
    pub active_dock_tab: usize,
    pub dock_children: Vec<HWND>,
    pub layer_ids_by_row: Vec<LayerId>,
    pub prop_keys: Vec<String>,
    pub prop_slider_ranges: Vec<(f64, f64)>,
    pub space_held: bool,
    pub start_time: Instant,
}

impl WinAppState {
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
        unsafe {
            let _ = InvalidateRect(self.main_canvas_hwnd, None, false);
            for f in self.floating_windows.values() {
                let _ = InvalidateRect(f.canvas, None, false);
            }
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
                        "Photoshop Plugins (.8bf, .dll, UXP manifest.json, .jsx)",
                        &["8bf", "dll", "json", "jsx", "js"],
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
                if self.confirm_dirty_quit() {
                    unsafe {
                        PostQuitMessage(0);
                    }
                }
            }
        }
        self.apply_hints(hints);
        self.sync_floating_windows();
    }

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
            let msg = utf16_null(&format!(
                "Save changes to the Russet document \"{}\" before closing?",
                name
            ));
            let cap = utf16_null("Russet");
            let resp = unsafe {
                MessageBoxW(
                    self.main_hwnd,
                    PCWSTR(msg.as_ptr()),
                    PCWSTR(cap.as_ptr()),
                    MB_YESNOCANCEL | MB_ICONWARNING,
                )
            };
            if resp == IDYES {
                self.session.active_tab = idx;
                if let Some(p) = existing_path {
                    if let Err(e) = self.session.save_active_to(&p) {
                        self.session.status_message = format!("Save failed: {e}");
                        self.refresh_status_bar();
                        return false;
                    }
                } else {
                    let suggested = format!("{name}.png");
                    if let Some(p) = rfd::FileDialog::new().set_file_name(&suggested).save_file() {
                        if let Err(e) = self.session.save_active_to(&p) {
                            self.session.status_message = format!("Save failed: {e}");
                            self.refresh_status_bar();
                            return false;
                        }
                    } else {
                        return false;
                    }
                }
            } else if resp != IDNO {
                return false;
            }
        }
        self.session.close_tab_force(idx);
        self.sync_floating_windows();
        self.refresh_chrome();
        self.invalidate_all_canvases();
        true
    }

    pub fn confirm_dirty_quit(&self) -> bool {
        if !self.session.has_dirty_tabs() {
            return true;
        }
        let dirty_count = self.session.tabs.iter().filter(|t| t.dirty).count();
        let msg = utf16_null(&format!(
            "You have {} unsaved document{}. Quit Russet without saving?",
            dirty_count,
            if dirty_count == 1 { "" } else { "s" }
        ));
        let cap = utf16_null("Russet");
        let resp = unsafe {
            MessageBoxW(
                self.main_hwnd,
                PCWSTR(msg.as_ptr()),
                PCWSTR(cap.as_ptr()),
                MB_YESNO | MB_ICONWARNING,
            )
        };
        resp == IDYES
    }

    pub fn show_canvas_context_menu(&self, hwnd: HWND, pos: Point2) {
        unsafe {
            let popup = CreatePopupMenu().unwrap_or_default();
            let add_item = |id: usize, title: &str, disabled: bool| {
                let w = utf16_null(title);
                let flags = if disabled {
                    MF_STRING | MF_GRAYED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(popup, flags, id, PCWSTR(w.as_ptr()));
            };
            if self.session.tool.is_brush_tool() {
                add_item(
                    0,
                    &format!(
                        "Brush Size ({:.0} px) / Hardness ({:.0}%)",
                        self.session.brush.size,
                        self.session.brush.hardness * 100.0
                    ),
                    true,
                );
                for (i, &sz) in [6, 16, 32, 64, 128, 256].iter().enumerate() {
                    add_item(CTX_CMD_BASE + 100 + i, &format!("Size: {sz} px"), false);
                }
                let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
                for (i, lbl) in [
                    "Hardness: 0% (Soft)",
                    "Hardness: 50% (Medium)",
                    "Hardness: 85% (Crisp)",
                    "Hardness: 100% (Hard)",
                ]
                .iter()
                .enumerate()
                {
                    add_item(CTX_CMD_BASE + 120 + i, lbl, false);
                }
                let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
            } else if self.session.tool.is_selection_tool()
                || self
                    .session
                    .active_tab_ref()
                    .and_then(|t| t.doc.selection.as_ref())
                    .is_some()
            {
                add_item(CTX_CMD_BASE + 1, "Deselect (Ctrl+D)", false);
                add_item(CTX_CMD_BASE + 2, "Select Inverse (Shift+Ctrl+I)", false);
                add_item(CTX_CMD_BASE + 3, "Feather...", false);
                let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
                add_item(CTX_CMD_BASE + 4, "Fill...", false);
                add_item(CTX_CMD_BASE + 5, "Stroke...", false);
                add_item(CTX_CMD_BASE + 6, "Layer via Copy (Ctrl+J)", false);
                let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
            }
            add_item(CTX_CMD_BASE + 7, "Free Transform (Ctrl+T)", false);
            add_item(CTX_CMD_BASE + 6, "Duplicate Layer (Ctrl+J)", false);
            add_item(CTX_CMD_BASE + 10, "New Layer", false);
            let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
            add_item(CTX_CMD_BASE + 15, "Fit on Screen (Ctrl+0)", false);
            add_item(CTX_CMD_BASE + 16, "100% (Ctrl+1)", false);
            add_item(CTX_CMD_BASE + 17, "Toggle Rulers (Ctrl+R)", false);
            add_item(CTX_CMD_BASE + 18, "Toggle Quick Compare (\\)", false);

            let mut pt = POINT {
                x: pos.x.round() as i32,
                y: pos.y.round() as i32,
            };
            let _ = ClientToScreen(hwnd, &mut pt);
            let _ = TrackPopupMenu(
                popup,
                TPM_LEFTALIGN | TPM_TOPALIGN,
                pt.x,
                pt.y,
                0,
                self.main_hwnd,
                None,
            );
            let _ = DestroyMenu(popup);
        }
    }

    pub fn show_tab_context_menu(&mut self, hwnd: HWND, uid: u64, x: i32, y: i32) {
        self.ctx_tab_uid = uid;
        let is_floating = self
            .session
            .tabs
            .iter()
            .find(|t| t.uid == uid)
            .map(|t| t.floating)
            .unwrap_or(false);
        unsafe {
            let popup = CreatePopupMenu().unwrap_or_default();
            let add_item = |offset: usize, title: &str| {
                let w = utf16_null(title);
                let _ = AppendMenuW(
                    popup,
                    MF_STRING,
                    TAB_CTX_CMD_BASE + offset,
                    PCWSTR(w.as_ptr()),
                );
            };
            add_item(1, "Close (Ctrl+W)");
            add_item(2, "Close Others");
            add_item(3, "Close All");
            let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
            add_item(
                4,
                if is_floating {
                    "Move to Main Window (Dock Tab)"
                } else {
                    "Float in Window"
                },
            );
            add_item(5, "Consolidate All to Tabs");
            let _ = AppendMenuW(popup, MF_SEPARATOR, 0, PCWSTR::null());
            add_item(6, "Duplicate...");
            add_item(7, "Image Size...");
            add_item(8, "Canvas Size...");

            let mut pt = POINT { x, y };
            let _ = ClientToScreen(hwnd, &mut pt);
            let _ = TrackPopupMenu(
                popup,
                TPM_LEFTALIGN | TPM_TOPALIGN,
                pt.x,
                pt.y,
                0,
                self.main_hwnd,
                None,
            );
            let _ = DestroyMenu(popup);
        }
    }

    pub fn show_about_window(&mut self) {
        if let Some(h) = self.splash_hwnd.take() {
            self.splash_ready_at = None;
            self.splash_fade_started = None;
            unsafe {
                let _ = KillTimer(self.main_hwnd, TIMER_SPLASH);
                let _ = DestroyWindow(h);
            }
        }
        self.close_about_window();
        let gpu = format!(
            "{} ({})",
            self.session.engine.kind().label(),
            self.session.engine.device_name()
        );
        unsafe {
            self.about_hwnd = create_win_about_card(self.hinst, self.main_hwnd, &gpu);
        }
    }

    pub fn close_about_window(&mut self) {
        if let Some(h) = self.about_hwnd.take() {
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }

    pub fn run_open_dialog(&mut self) {
        self.handle_command_outcome(CommandOutcome::RequestOpenFile, UpdateHints::all());
    }

    pub fn open_new_document_window(&mut self) {
        if let Some(old) = self.new_doc_window.take() {
            unsafe {
                let _ = DestroyWindow(old.hwnd);
            }
        }
        let default_name = self.session.next_untitled_name();
        let presets = self
            .session
            .new_doc_catalog
            .presets_for(NewDocCategory::Recent, None, "");
        let font_wp = WPARAM(self.ui_font.0 as usize);
        self.new_doc_window = unsafe {
            create_win_new_doc_window(self.hinst, self.main_hwnd, font_wp, default_name, presets)
        };
    }

    pub fn sync_active_dialog(&mut self) {
        if let Some(dlg) = self.session.active_dialog.as_ref() {
            if dlg.spec.kind == DialogKind::NewDocument {
                self.session.active_dialog = None;
                self.open_new_document_window();
                return;
            }
            if self.active_dialog.is_none() {
                let font_wp = WPARAM(self.ui_font.0 as usize);
                self.active_dialog =
                    unsafe { create_win_dialog_window(self.hinst, self.main_hwnd, font_wp, dlg) };
            }
        } else {
            self.close_dialog_window();
        }
    }

    pub fn close_dialog_window(&mut self) {
        if let Some(d) = self.active_dialog.take() {
            unsafe {
                let _ = DestroyWindow(d.hwnd);
            }
        }
    }

    pub fn on_dialog_control_changed(&mut self, ctrl_idx: usize, value: ControlValue) {
        let key = self
            .active_dialog
            .as_ref()
            .and_then(|d| d.control_keys.get(ctrl_idx).cloned());
        let Some(key) = key else {
            return;
        };
        if let Some(d) = self.active_dialog.as_ref() {
            unsafe {
                update_win_dialog_label(d, &key, &value);
            }
        }
        let hints = self.session.set_dialog_value(&key, value);
        if let Some(d) = self.active_dialog.as_ref() {
            unsafe {
                let _ = InvalidateRect(d.hwnd, None, false);
            }
        }
        self.apply_hints(hints);
    }

    pub fn apply_menu_bar_prefs(&mut self) {
        unsafe {
            if self.session.menu_prefs.show_global_menu {
                let _ = SetMenu(self.main_hwnd, self.global_hmenu);
            } else {
                let _ = SetMenu(self.main_hwnd, HMENU::default());
            }
            let _ = DrawMenuBar(self.main_hwnd);
            let _ = ShowWindow(
                self.in_app_menu_hwnd,
                if self.session.menu_prefs.show_in_app_menu {
                    SW_SHOW
                } else {
                    SW_HIDE
                },
            );
        }
        self.layout_all();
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
                unsafe {
                    let _ = DestroyWindow(f.hwnd);
                }
            }
        }

        for (i, (uid, title)) in floating_uids.into_iter().enumerate() {
            if let Some(f) = self.floating_windows.get(&uid) {
                let w = utf16_null(&title);
                unsafe {
                    let _ = SetWindowTextW(f.hwnd, PCWSTR(w.as_ptr()));
                    let _ = InvalidateRect(f.canvas, None, false);
                }
                continue;
            }
            unsafe {
                let mut prc = RECT::default();
                let _ = GetWindowRect(self.main_hwnd, &mut prc);
                let off = (i as i32) * 28;
                let fcls = utf16_null(FLOATING_CLASS_NAME);
                let ft = utf16_null(&title);
                // Owned window (`hwndParent = self.main_hwnd`) stays strictly above main frame!
                if let Ok(hwnd) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(fcls.as_ptr()),
                    PCWSTR(ft.as_ptr()),
                    WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0 | WS_VISIBLE.0),
                    prc.left + 90 + off,
                    prc.top + 90 + off,
                    840,
                    600,
                    self.main_hwnd,
                    None,
                    self.hinst,
                    None,
                ) {
                    enable_dark_titlebar(hwnd);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, uid as isize);
                    let mut crc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut crc);
                    let ccls = utf16_null(CANVAS_CLASS_NAME);
                    if let Ok(ch) = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(ccls.as_ptr()),
                        PCWSTR::null(),
                        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                        0,
                        0,
                        crc.right - crc.left,
                        crc.bottom - crc.top,
                        hwnd,
                        None,
                        self.hinst,
                        None,
                    ) {
                        SetWindowLongPtrW(ch, GWLP_USERDATA, uid as isize);
                        self.floating_windows
                            .insert(uid, FloatingWinEntry { hwnd, canvas: ch });
                    }
                }
            }
        }
    }

    pub fn layout_all(&self) {
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(self.main_hwnd, &mut rc);
            let w = (rc.right - rc.left).max(400);
            let h = (rc.bottom - rc.top).max(300);

            let menu_h = if self.session.menu_prefs.show_in_app_menu {
                24
            } else {
                0
            };
            let opt_h = if self.session.show_options_bar { 36 } else { 0 };
            let tab_h = 28;
            let status_h = 24;
            let rail_w = if self.session.show_tools_rail {
                if self.session.double_column_rail {
                    78
                } else {
                    46
                }
            } else {
                0
            };
            let dock_w = if self.session.show_right_dock { 270 } else { 0 };

            let _ = MoveWindow(self.in_app_menu_hwnd, 0, 0, w, menu_h, true);
            let _ = MoveWindow(self.options_hwnd, 0, menu_h, w, opt_h, true);
            let _ = ShowWindow(
                self.options_hwnd,
                if self.session.show_options_bar {
                    SW_SHOW
                } else {
                    SW_HIDE
                },
            );

            let body_y = menu_h + opt_h;
            let body_h = (h - body_y - status_h).max(80);
            let _ = MoveWindow(self.rail_hwnd, 0, body_y, rail_w, body_h, true);
            let _ = ShowWindow(
                self.rail_hwnd,
                if self.session.show_tools_rail {
                    SW_SHOW
                } else {
                    SW_HIDE
                },
            );

            let center_w = (w - rail_w - dock_w).max(160);
            let show_home = self.session.is_home_visible();
            let ctx_items = self.session.contextual_task_bar_items();
            let ctx_h = if !show_home && !ctx_items.is_empty() {
                34
            } else {
                0
            };
            let timeline_h = if !show_home && self.session.show_timeline {
                38
            } else {
                0
            };
            let canvas_h = (body_h - tab_h - ctx_h - timeline_h).max(60);
            let _ = MoveWindow(self.tabbar_hwnd, rail_w, body_y, center_w, tab_h, true);
            let _ = MoveWindow(
                self.main_canvas_hwnd,
                rail_w,
                body_y + tab_h,
                center_w,
                canvas_h,
                true,
            );
            let _ = MoveWindow(
                self.ctx_bar_hwnd,
                rail_w,
                body_y + tab_h + canvas_h,
                center_w,
                ctx_h,
                true,
            );
            let _ = ShowWindow(self.ctx_bar_hwnd, if ctx_h > 0 { SW_SHOW } else { SW_HIDE });
            let _ = MoveWindow(
                self.timeline_hwnd,
                rail_w,
                body_y + tab_h + canvas_h + ctx_h,
                center_w,
                timeline_h,
                true,
            );
            let _ = ShowWindow(
                self.timeline_hwnd,
                if timeline_h > 0 { SW_SHOW } else { SW_HIDE },
            );

            let _ = MoveWindow(
                self.dock_hwnd,
                rail_w + center_w,
                body_y,
                dock_w,
                body_h,
                true,
            );
            let _ = ShowWindow(
                self.dock_hwnd,
                if self.session.show_right_dock {
                    SW_SHOW
                } else {
                    SW_HIDE
                },
            );
            let _ = MoveWindow(
                self.dock_body_hwnd,
                0,
                62,
                dock_w,
                (body_h - 62).max(40),
                true,
            );
            let _ = MoveWindow(self.status_hwnd, 0, h - status_h, w, status_h, true);
            if let Some(hh) = self.home_hwnd {
                let show_home = self.session.is_home_visible();
                let _ = MoveWindow(hh, 0, menu_h, w, (h - menu_h).max(100), true);
                let _ = ShowWindow(hh, if show_home { SW_SHOW } else { SW_HIDE });
                if show_home {
                    let _ = InvalidateRect(hh, None, true);
                }
            }
        }
    }

    pub fn refresh_chrome(&mut self) {
        self.layout_all();
        self.refresh_options_labels();
        self.rebuild_contextual_task_bar();
        self.rebuild_timeline_bar();
        self.rebuild_dock_body();
        self.refresh_status_bar();
        unsafe {
            let _ = InvalidateRect(self.rail_hwnd, None, true);
            let _ = InvalidateRect(self.tabbar_hwnd, None, true);
            let _ = InvalidateRect(self.in_app_menu_hwnd, None, true);
        }
    }

    fn rebuild_contextual_task_bar(&mut self) {
        unsafe {
            for h in self.ctx_bar_children.drain(..) {
                let _ = DestroyWindow(h);
            }
            self.ctx_bar_cmds.clear();
            let items = self.session.contextual_task_bar_items();
            if self.session.is_home_visible() || items.is_empty() {
                return;
            }
            let btn_cls = utf16_null("BUTTON");
            let font_wp = WPARAM(self.ui_font.0 as usize);
            let mut x = 12i32;
            for (i, item) in items.iter().enumerate() {
                let bw = ((item.label.len() as i32) * 7 + 22).max(84);
                self.ctx_bar_cmds.push(item.command_id.to_string());
                let t = utf16_null(item.label);
                if let Ok(b) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(btn_cls.as_ptr()),
                    PCWSTR(t.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                    x,
                    5,
                    bw,
                    24,
                    self.ctx_bar_hwnd,
                    HMENU((ID_CTX_BAR_BASE + i as isize) as *mut _),
                    self.hinst,
                    None,
                ) {
                    SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                    self.ctx_bar_children.push(b);
                }
                x += bw + 6;
            }
        }
    }

    fn rebuild_timeline_bar(&mut self) {
        unsafe {
            for h in self.timeline_children.drain(..) {
                let _ = DestroyWindow(h);
            }
            if !self.session.show_timeline || self.session.is_home_visible() {
                return;
            }
            let static_cls = utf16_null("STATIC");
            let btn_cls = utf16_null("BUTTON");
            let font_wp = WPARAM(self.ui_font.0 as usize);
            let info = utf16_null(&format!(
                "Timeline: {} frames @ {} fps",
                self.session.timeline_frame_count, self.session.timeline_fps
            ));
            if let Ok(lh) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(static_cls.as_ptr()),
                PCWSTR(info.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                12,
                10,
                200,
                18,
                self.timeline_hwnd,
                None,
                self.hinst,
                None,
            ) {
                SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                self.timeline_children.push(lh);
            }
            let play_lbl = if self.session.timeline_playing {
                "Stop"
            } else {
                "Play"
            };
            for (lbl, id, bx, bw) in [
                (play_lbl, ID_TIMELINE_PLAY, 220, 64),
                ("+ Frame", ID_TIMELINE_ADD, 290, 74),
                ("Del", ID_TIMELINE_DEL, 370, 56),
            ] {
                let t = utf16_null(lbl);
                if let Ok(b) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(btn_cls.as_ptr()),
                    PCWSTR(t.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                    bx,
                    7,
                    bw,
                    24,
                    self.timeline_hwnd,
                    HMENU(id as *mut _),
                    self.hinst,
                    None,
                ) {
                    SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                    self.timeline_children.push(b);
                }
            }
        }
    }

    fn refresh_options_labels(&self) {
        let tool = self.session.tool;
        let sc = tool.shortcut();
        let lbl = if !sc.is_empty() {
            format!("{} ({})", tool.title(), sc)
        } else {
            tool.title().to_string()
        };
        let is_brush = tool.is_brush_tool();
        let is_sel = tool.is_selection_tool();
        let is_grad = tool == ActiveTool::Gradient;
        let is_crop = matches!(tool, ActiveTool::Crop | ActiveTool::PerspectiveCrop);
        let is_nav = !is_brush && !is_sel && !is_grad && !is_crop;

        let show = |h: HWND, vis: bool| unsafe {
            let _ = ShowWindow(h, if vis { SW_SHOW } else { SW_HIDE });
        };

        unsafe {
            let s1 = utf16_null(&lbl);
            let _ = SetWindowTextW(self.opt_tool_lbl, PCWSTR(s1.as_ptr()));

            show(self.opt_size_lbl, is_brush);
            show(self.opt_size_sl, is_brush);
            show(self.opt_hard_lbl, is_brush);
            show(self.opt_hard_sl, is_brush);
            show(self.opt_op_lbl, is_brush || is_grad);
            show(self.opt_op_sl, is_brush || is_grad);

            if is_brush || is_grad {
                let s2 = utf16_null(&format!("Size: {:.0} px", self.session.brush.size));
                let _ = SetWindowTextW(self.opt_size_lbl, PCWSTR(s2.as_ptr()));
                SendMessageW(
                    self.opt_size_sl,
                    TBM_SETPOS,
                    WPARAM(1),
                    LPARAM(self.session.brush.size.round() as isize),
                );
                let s3 = utf16_null(&format!(
                    "Hard: {:.0}%",
                    self.session.brush.hardness * 100.0
                ));
                let _ = SetWindowTextW(self.opt_hard_lbl, PCWSTR(s3.as_ptr()));
                SendMessageW(
                    self.opt_hard_sl,
                    TBM_SETPOS,
                    WPARAM(1),
                    LPARAM((self.session.brush.hardness * 100.0).round() as isize),
                );
                let s4 = utf16_null(&format!("Op: {:.0}%", self.session.brush.opacity * 100.0));
                let _ = SetWindowTextW(self.opt_op_lbl, PCWSTR(s4.as_ptr()));
                SendMessageW(
                    self.opt_op_sl,
                    TBM_SETPOS,
                    WPARAM(1),
                    LPARAM((self.session.brush.opacity * 100.0).round() as isize),
                );
            }

            for b in self.opt_sel_btns {
                show(b, is_sel);
            }
            show(self.opt_feather_lbl, is_sel);
            show(self.opt_feather_sl, is_sel);
            if is_sel {
                let sf = utf16_null(&format!(
                    "Feather: {:.0}px",
                    self.session.sel_opts.feather_px
                ));
                let _ = SetWindowTextW(self.opt_feather_lbl, PCWSTR(sf.as_ptr()));
                SendMessageW(
                    self.opt_feather_sl,
                    TBM_SETPOS,
                    WPARAM(1),
                    LPARAM(self.session.sel_opts.feather_px.round() as isize),
                );
            }

            for b in self.opt_grad_btns {
                show(b, is_grad);
            }
            show(self.opt_quick_btns[0], is_nav);
            show(self.opt_quick_btns[1], is_nav);
            show(self.opt_quick_btns[2], is_nav);
            show(self.opt_quick_btns[3], is_crop);
            show(self.opt_quick_btns[4], is_crop);
        }
    }

    fn rebuild_dock_body(&mut self) {
        unsafe {
            for h in self.dock_children.drain(..) {
                let _ = DestroyWindow(h);
            }
            self.layer_ids_by_row.clear();
            self.prop_keys.clear();
            self.prop_slider_ranges.clear();

            let font_wp = WPARAM(self.ui_font.0 as usize);
            let btn_cls = utf16_null("BUTTON");
            let static_cls = utf16_null("STATIC");
            let combo_cls = utf16_null("COMBOBOX");
            let track_cls = utf16_null("msctls_trackbar32");

            let mut rc = RECT::default();
            let _ = GetClientRect(self.dock_body_hwnd, &mut rc);
            let w = (rc.right - rc.left).max(240);
            let h = (rc.bottom - rc.top).max(200);

            match self.active_dock_tab {
                0 => {
                    let Some(tab) = self.session.active_tab_ref() else {
                        let t = utf16_null("No active document");
                        if let Ok(lh) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(static_cls.as_ptr()),
                            PCWSTR(t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                            12,
                            12,
                            w - 24,
                            20,
                            self.dock_body_hwnd,
                            None,
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(lh);
                        }
                        return;
                    };
                    let active_layer = tab
                        .doc
                        .active_layer_id
                        .and_then(|id| tab.doc.layers.iter().find(|l| l.id == id));
                    let modes = blend_modes_list();
                    if let Ok(cb) = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(combo_cls.as_ptr()),
                        PCWSTR::null(),
                        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32),
                        8,
                        6,
                        126,
                        200,
                        self.dock_body_hwnd,
                        HMENU(ID_LAYER_BLEND as *mut _),
                        self.hinst,
                        None,
                    ) {
                        SendMessageW(cb, WM_SETFONT, font_wp, LPARAM(1));
                        for m in &modes {
                            let s = utf16_null(&format!("{m:?}"));
                            SendMessageW(cb, CB_ADDSTRING, WPARAM(0), LPARAM(s.as_ptr() as isize));
                        }
                        if let Some(l) = active_layer {
                            if let Some(pos) = modes.iter().position(|m| *m == l.blend_mode) {
                                SendMessageW(cb, CB_SETCURSEL, WPARAM(pos), LPARAM(0));
                            }
                        }
                        self.dock_children.push(cb);
                    }

                    if let Ok(sl) = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(track_cls.as_ptr()),
                        PCWSTR::null(),
                        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                        140,
                        6,
                        w - 148,
                        24,
                        self.dock_body_hwnd,
                        HMENU(ID_LAYER_OPACITY as *mut _),
                        self.hinst,
                        None,
                    ) {
                        SendMessageW(sl, TBM_SETRANGEMIN, WPARAM(0), LPARAM(0));
                        SendMessageW(sl, TBM_SETRANGEMAX, WPARAM(0), LPARAM(100));
                        let op = active_layer
                            .map(|l| (l.opacity * 100.0).round() as isize)
                            .unwrap_or(100);
                        SendMessageW(sl, TBM_SETPOS, WPARAM(1), LPARAM(op));
                        self.dock_children.push(sl);
                    }

                    let visible_rows = self.session.visible_layer_rows();
                    let mut ry = 36;
                    for meta in &visible_rows {
                        let Some(layer) = tab.doc.layers.iter().find(|l| l.id == meta.id) else {
                            continue;
                        };
                        if ry > h - 88 {
                            break;
                        }
                        let row_idx = self.layer_ids_by_row.len();
                        self.layer_ids_by_row.push(layer.id);
                        if let Ok(eye) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR::null(),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_AUTOCHECKBOX as u32),
                            8,
                            ry + 3,
                            18,
                            18,
                            self.dock_body_hwnd,
                            HMENU((ID_LAYER_EYE_BASE + row_idx as isize) as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(
                                eye,
                                windows::Win32::UI::WindowsAndMessaging::BM_SETCHECK,
                                WPARAM(if layer.visible { 1 } else { 0 }),
                                LPARAM(0),
                            );
                            self.dock_children.push(eye);
                        }
                        let selected = tab.doc.active_layer_id == Some(layer.id)
                            || tab.selected_layers.contains(&layer.id);
                        let indent = "  ".repeat(meta.depth as usize);
                        let grp_mark = if meta.is_group {
                            if meta.group_expanded {
                                "v "
                            } else {
                                "> "
                            }
                        } else {
                            ""
                        };
                        let clip_mark = if meta.clipped { "-> " } else { "" };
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
                        let sel_mark = if selected { "* " } else { "" };
                        let lbl = format!(
                            "{sel_mark}{indent}{grp_mark}{clip_mark}{tag}{}{mask_tag}{lock_tag}",
                            layer.name
                        );
                        let lw = utf16_null(&lbl);
                        if let Ok(rb) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(lw.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            30,
                            ry,
                            w - 38,
                            24,
                            self.dock_body_hwnd,
                            HMENU((ID_LAYER_ROW_BASE + row_idx as isize) as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(rb, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(rb);
                        }
                        ry += 28;
                    }

                    let actions = ["+", "Mask", "Adj", "Grp", "Dup", "Up", "Dn", "Del"];
                    let bw = (w - 16) / 4;
                    for (i, lbl) in actions.iter().enumerate() {
                        let row = (i / 4) as i32;
                        let col = (i % 4) as i32;
                        let t = utf16_null(lbl);
                        if let Ok(b) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            8 + col * bw,
                            h - 58 + row * 27,
                            bw - 3,
                            24,
                            self.dock_body_hwnd,
                            HMENU((ID_LAYER_ACTION_BASE + i as isize) as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(b);
                        }
                    }
                }
                1 => {
                    // Channels Panel (RGB / R / G / B + Alpha channels)
                    let Some(tab) = self.session.active_tab_ref() else {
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
                    let mut y = 8;
                    for (row_idx, name, vis, selected) in rows {
                        let eye_t = utf16_null(if vis { "V" } else { "-" });
                        if let Ok(eb) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(eye_t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            8,
                            y,
                            26,
                            24,
                            self.dock_body_hwnd,
                            HMENU((ID_CHAN_EYE_BASE + row_idx as isize) as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(eb, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(eb);
                        }
                        let prefix = if selected { "> " } else { "  " };
                        let row_t = utf16_null(&format!("{prefix}{name}"));
                        if let Ok(rb) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(row_t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            38,
                            y,
                            w - 46,
                            24,
                            self.dock_body_hwnd,
                            HMENU((ID_CHAN_ROW_BASE + row_idx as isize) as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(rb, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(rb);
                        }
                        y += 28;
                    }
                    let bw = (w - 20) / 3;
                    for (i, (lbl, id)) in [
                        ("Save Sel", ID_CHAN_SAVE),
                        ("Load Sel", ID_CHAN_LOAD),
                        ("Delete", ID_CHAN_DEL),
                    ]
                    .iter()
                    .enumerate()
                    {
                        let t = utf16_null(lbl);
                        if let Ok(b) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            8 + i as i32 * bw,
                            h - 32,
                            bw - 3,
                            24,
                            self.dock_body_hwnd,
                            HMENU(*id as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(b);
                        }
                    }
                }
                2 => {
                    // Actions Panel (.atn Studio)
                    let items = self.session.actions_panel.flat_items();
                    let sel_idx = self.session.actions_panel.selected_flat_idx;
                    let hdr_t = utf16_null(&format!("{} Actions (.atn Studio)", items.len()));
                    if let Ok(lh) = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(static_cls.as_ptr()),
                        PCWSTR(hdr_t.as_ptr()),
                        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                        10,
                        8,
                        w - 20,
                        18,
                        self.dock_body_hwnd,
                        None,
                        self.hinst,
                        None,
                    ) {
                        SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                        self.dock_children.push(lh);
                    }
                    let mut y = 30;
                    for (flat_idx, item) in items.iter().enumerate() {
                        if y > h - 66 {
                            break;
                        }
                        let prefix = if flat_idx == sel_idx { "> " } else { "  " };
                        let t = utf16_null(&format!(
                            "{prefix}{} ({} steps)",
                            item.action_name, item.step_count
                        ));
                        if let Ok(b) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            8,
                            y,
                            w - 16,
                            24,
                            self.dock_body_hwnd,
                            HMENU((ID_ACTION_ROW_BASE + flat_idx as isize) as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(b);
                        }
                        y += 27;
                    }
                    let bw = (w - 20) / 2;
                    for (i, (lbl, id)) in [
                        ("Play Action", ID_ACTION_PLAY),
                        ("Load .atn...", ID_ACTION_LOAD),
                    ]
                    .iter()
                    .enumerate()
                    {
                        let t = utf16_null(lbl);
                        if let Ok(b) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            8 + i as i32 * bw,
                            h - 32,
                            bw - 3,
                            24,
                            self.dock_body_hwnd,
                            HMENU(*id as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(b);
                        }
                    }
                }
                3 => {
                    let fg = self.session.fg_color;
                    let bg = self.session.bg_color;
                    let hex = utf16_null(&format!(
                        "FG #{:02X}{:02X}{:02X}   BG #{:02X}{:02X}{:02X}",
                        fg[0], fg[1], fg[2], bg[0], bg[1], bg[2]
                    ));
                    if let Ok(lh) = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(static_cls.as_ptr()),
                        PCWSTR(hex.as_ptr()),
                        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                        10,
                        10,
                        w - 20,
                        20,
                        self.dock_body_hwnd,
                        None,
                        self.hinst,
                        None,
                    ) {
                        SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                        self.dock_children.push(lh);
                    }
                    for (lbl, id, bx) in [
                        ("Swap (X)", ID_COLOR_SWAP, 10),
                        ("Default (D)", ID_COLOR_RESET, 110),
                    ] {
                        let t = utf16_null(lbl);
                        if let Ok(b) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            bx,
                            36,
                            92,
                            24,
                            self.dock_body_hwnd,
                            HMENU(id as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(b);
                        }
                    }
                    let (h0, s0, v0) = rgb_to_hsv(fg);
                    let track_cls = utf16_null("msctls_trackbar32");
                    for (row_idx, (lbl, id, max_v, cur_v)) in [
                        ("H", ID_COLOR_HUE, 360, (h0 * 360.0).round() as i32),
                        ("S", ID_COLOR_SAT, 100, (s0 * 100.0).round() as i32),
                        ("B", ID_COLOR_VAL, 100, (v0 * 100.0).round() as i32),
                    ]
                    .iter()
                    .enumerate()
                    {
                        let ry = 66 + row_idx as i32 * 24;
                        let lt = utf16_null(lbl);
                        if let Ok(lh) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(static_cls.as_ptr()),
                            PCWSTR(lt.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                            10,
                            ry + 2,
                            18,
                            18,
                            self.dock_body_hwnd,
                            None,
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(lh);
                        }
                        if let Ok(sl) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(track_cls.as_ptr()),
                            PCWSTR::null(),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                            30,
                            ry,
                            w - 40,
                            22,
                            self.dock_body_hwnd,
                            HMENU(*id as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(sl, TBM_SETRANGEMIN, WPARAM(0), LPARAM(0));
                            SendMessageW(sl, TBM_SETRANGEMAX, WPARAM(0), LPARAM(*max_v as isize));
                            SendMessageW(sl, TBM_SETPOS, WPARAM(1), LPARAM(*cur_v as isize));
                            self.dock_children.push(sl);
                        }
                    }
                    for (i, &(name, _)) in spectrum_swatches().iter().enumerate() {
                        let r = i as i32 / 3;
                        let c = i as i32 % 3;
                        let t = utf16_null(name);
                        if let Ok(b) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            10 + c * 82,
                            144 + r * 28,
                            78,
                            24,
                            self.dock_body_hwnd,
                            HMENU((ID_SWATCH_BASE + i as isize) as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(b);
                        }
                    }
                }
                4 => {
                    for (i, &(title, _)) in quick_adjust_commands().iter().enumerate() {
                        let y = 6 + i as i32 * 27;
                        if y > h - 30 {
                            break;
                        }
                        let t = utf16_null(title);
                        if let Ok(b) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(btn_cls.as_ptr()),
                            PCWSTR(t.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                            10,
                            y,
                            w - 20,
                            24,
                            self.dock_body_hwnd,
                            HMENU((ID_ADJUST_BASE + i as isize) as *mut _),
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(b);
                        }
                    }
                }
                5 => {
                    if let Some(tab) = self.session.active_tab_ref() {
                        let cur = tab.history.cursor();
                        for (i, entry) in tab.history.entries().iter().enumerate() {
                            let y = 6 + i as i32 * 25;
                            if y > h - 30 {
                                break;
                            }
                            let prefix = if i == cur { "* " } else { "  " };
                            let t = utf16_null(&format!("{prefix}{}", entry.label));
                            if let Ok(b) = CreateWindowExW(
                                WINDOW_EX_STYLE(0),
                                PCWSTR(btn_cls.as_ptr()),
                                PCWSTR(t.as_ptr()),
                                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                                10,
                                y,
                                w - 20,
                                22,
                                self.dock_body_hwnd,
                                HMENU((ID_HISTORY_BASE + i as isize) as *mut _),
                                self.hinst,
                                None,
                            ) {
                                SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                                self.dock_children.push(b);
                            }
                        }
                    }
                }
                6 => {
                    // Context-sensitive Properties inspector
                    let snap = self.session.active_layer_properties();
                    let title_w = utf16_null(&snap.title);
                    if let Ok(lh) = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(static_cls.as_ptr()),
                        PCWSTR(title_w.as_ptr()),
                        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                        10,
                        6,
                        w - 20,
                        18,
                        self.dock_body_hwnd,
                        None,
                        self.hinst,
                        None,
                    ) {
                        SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                        self.dock_children.push(lh);
                    }
                    let sub_w = utf16_null(&snap.subtitle);
                    if let Ok(lh) = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        PCWSTR(static_cls.as_ptr()),
                        PCWSTR(sub_w.as_ptr()),
                        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                        10,
                        25,
                        w - 20,
                        16,
                        self.dock_body_hwnd,
                        None,
                        self.hinst,
                        None,
                    ) {
                        SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                        self.dock_children.push(lh);
                    }
                    let mut y = 46;
                    for ctrl in snap.controls {
                        if y > h - 34 {
                            break;
                        }
                        let idx = self.prop_keys.len() as isize;
                        match ctrl {
                            PropertyControl::Slider {
                                key,
                                label,
                                min,
                                max,
                                value,
                                unit,
                            } => {
                                self.prop_keys.push(key.to_string());
                                self.prop_slider_ranges.push((min, max));
                                let txt = utf16_null(&format!("{label}: {value:.1}{unit}"));
                                if let Ok(lh) = CreateWindowExW(
                                    WINDOW_EX_STYLE(0),
                                    PCWSTR(static_cls.as_ptr()),
                                    PCWSTR(txt.as_ptr()),
                                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                                    10,
                                    y,
                                    w - 20,
                                    16,
                                    self.dock_body_hwnd,
                                    None,
                                    self.hinst,
                                    None,
                                ) {
                                    SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                                    self.dock_children.push(lh);
                                }
                                if let Ok(sl) = CreateWindowExW(
                                    WINDOW_EX_STYLE(0),
                                    PCWSTR(track_cls.as_ptr()),
                                    PCWSTR::null(),
                                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                                    8,
                                    y + 17,
                                    w - 18,
                                    22,
                                    self.dock_body_hwnd,
                                    HMENU((ID_PROP_SLIDER_BASE + idx) as *mut _),
                                    self.hinst,
                                    None,
                                ) {
                                    SendMessageW(sl, TBM_SETRANGEMIN, WPARAM(0), LPARAM(0));
                                    SendMessageW(sl, TBM_SETRANGEMAX, WPARAM(0), LPARAM(1000));
                                    let span = (max - min).max(1e-6);
                                    let pos = ((value.clamp(min, max) - min) / span * 1000.0)
                                        .round()
                                        as isize;
                                    SendMessageW(sl, TBM_SETPOS, WPARAM(1), LPARAM(pos));
                                    self.dock_children.push(sl);
                                }
                                y += 43;
                            }
                            PropertyControl::Toggle { key, label, value } => {
                                self.prop_keys.push(key.to_string());
                                self.prop_slider_ranges.push((0.0, 1.0));
                                let txt = utf16_null(label);
                                if let Ok(cb) = CreateWindowExW(
                                    WINDOW_EX_STYLE(0),
                                    PCWSTR(btn_cls.as_ptr()),
                                    PCWSTR(txt.as_ptr()),
                                    WINDOW_STYLE(
                                        WS_CHILD.0 | WS_VISIBLE.0 | BS_AUTOCHECKBOX as u32,
                                    ),
                                    10,
                                    y,
                                    w - 20,
                                    20,
                                    self.dock_body_hwnd,
                                    HMENU((ID_PROP_TOGGLE_BASE + idx) as *mut _),
                                    self.hinst,
                                    None,
                                ) {
                                    SendMessageW(cb, WM_SETFONT, font_wp, LPARAM(1));
                                    SendMessageW(
                                        cb,
                                        windows::Win32::UI::WindowsAndMessaging::BM_SETCHECK,
                                        WPARAM(if value { 1 } else { 0 }),
                                        LPARAM(0),
                                    );
                                    self.dock_children.push(cb);
                                }
                                y += 26;
                            }
                            PropertyControl::Choice {
                                key,
                                label,
                                options,
                                selected,
                            } => {
                                self.prop_keys.push(key.to_string());
                                self.prop_slider_ranges.push((0.0, 1.0));
                                let lbl_w = utf16_null(label);
                                if let Ok(lh) = CreateWindowExW(
                                    WINDOW_EX_STYLE(0),
                                    PCWSTR(static_cls.as_ptr()),
                                    PCWSTR(lbl_w.as_ptr()),
                                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                                    10,
                                    y + 3,
                                    82,
                                    18,
                                    self.dock_body_hwnd,
                                    None,
                                    self.hinst,
                                    None,
                                ) {
                                    SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                                    self.dock_children.push(lh);
                                }
                                if let Ok(cb) = CreateWindowExW(
                                    WINDOW_EX_STYLE(0),
                                    PCWSTR(combo_cls.as_ptr()),
                                    PCWSTR::null(),
                                    WINDOW_STYLE(
                                        WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32,
                                    ),
                                    94,
                                    y,
                                    w - 104,
                                    180,
                                    self.dock_body_hwnd,
                                    HMENU((ID_PROP_CHOICE_BASE + idx) as *mut _),
                                    self.hinst,
                                    None,
                                ) {
                                    SendMessageW(cb, WM_SETFONT, font_wp, LPARAM(1));
                                    for &opt in options {
                                        let s = utf16_null(opt);
                                        SendMessageW(
                                            cb,
                                            CB_ADDSTRING,
                                            WPARAM(0),
                                            LPARAM(s.as_ptr() as isize),
                                        );
                                    }
                                    let sel = selected.min(options.len().saturating_sub(1));
                                    SendMessageW(cb, CB_SETCURSEL, WPARAM(sel), LPARAM(0));
                                    self.dock_children.push(cb);
                                }
                                y += 30;
                            }
                            PropertyControl::Action { key, label } => {
                                self.prop_keys.push(key.to_string());
                                self.prop_slider_ranges.push((0.0, 1.0));
                                let txt = utf16_null(label);
                                if let Ok(b) = CreateWindowExW(
                                    WINDOW_EX_STYLE(0),
                                    PCWSTR(btn_cls.as_ptr()),
                                    PCWSTR(txt.as_ptr()),
                                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                                    10,
                                    y,
                                    w - 20,
                                    24,
                                    self.dock_body_hwnd,
                                    HMENU((ID_PROP_ACTION_BASE + idx) as *mut _),
                                    self.hinst,
                                    None,
                                ) {
                                    SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
                                    self.dock_children.push(b);
                                }
                                y += 30;
                            }
                        }
                    }
                }
                _ => {
                    // Live Info telemetry inspector
                    let info = self.session.info_readout();
                    let mut lines = vec![format!("Document: {}", info.doc_name)];
                    if info.has_doc {
                        lines.push(format!(
                            "Size: {} x {} px @ {:.0} ppi",
                            info.width, info.height, info.dpi
                        ));
                        lines.push(format!("Mode: {} / {}", info.color_mode, info.bit_depth));
                        lines.push(format!("Engine: {}", info.engine_mode));
                        lines.push(format!(
                            "Layers: {} ({} paged)  Mem: {:.2} MB",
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
                        lines.push(format!("HSB: H:{hh} deg  S:{ss}%  B:{bb}%"));
                    }
                    if let Some((sw, sh)) = info.selection_bounds {
                        lines.push(format!("Selection: W: {sw} px  H: {sh} px"));
                    }
                    lines.push(format!("Active Tool: {}", info.active_tool));

                    let mut y = 8;
                    for line in &lines {
                        if y > h - 22 {
                            break;
                        }
                        let lw = utf16_null(line);
                        if let Ok(lh) = CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            PCWSTR(static_cls.as_ptr()),
                            PCWSTR(lw.as_ptr()),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                            10,
                            y,
                            w - 20,
                            18,
                            self.dock_body_hwnd,
                            None,
                            self.hinst,
                            None,
                        ) {
                            SendMessageW(lh, WM_SETFONT, font_wp, LPARAM(1));
                            self.dock_children.push(lh);
                        }
                        y += 22;
                    }
                }
            }
        }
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
            format!("  {doc_info}  |  {gpu}")
        } else {
            format!("  {doc_info}  |  {}  |  {gpu}", self.session.status_message)
        };
        let w = utf16_null(&text);
        unsafe {
            let _ = SetWindowTextW(self.status_hwnd, PCWSTR(w.as_ptr()));
        }
    }

    fn dispatch_menu_cmd(&mut self, cmd_idx: usize) {
        let Some(cmd_id) = self.menu_id_by_cmd.get(cmd_idx).cloned() else {
            return;
        };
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
}

/// Entry point: launches the native Windows Win32 desktop shell.
pub fn run_native_windows(engine: ComputeEngine, cfg: LaunchConfig) -> Result<(), String> {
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

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);

        let hinst: HINSTANCE = GetModuleHandleW(None)
            .map_err(|e| format!("GetModuleHandleW: {e}"))?
            .into();
        let panel_brush = CreateSolidBrush(COLORREF(SpectrumDark::PANEL.to_win32_colorref()));
        let chrome_brush = CreateSolidBrush(COLORREF(SpectrumDark::CHROME.to_win32_colorref()));
        let field_brush = CreateSolidBrush(COLORREF(SpectrumDark::FIELD.to_win32_colorref()));
        let arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

        register_class(
            hinst,
            MAIN_CLASS_NAME,
            Some(main_wnd_proc),
            panel_brush,
            arrow,
        );
        register_class(
            hinst,
            FLOATING_CLASS_NAME,
            Some(floating_wnd_proc),
            panel_brush,
            arrow,
        );
        register_class(
            hinst,
            CANVAS_CLASS_NAME,
            Some(canvas_wnd_proc),
            panel_brush,
            arrow,
        );
        register_class(
            hinst,
            RAIL_CLASS_NAME,
            Some(rail_wnd_proc),
            chrome_brush,
            arrow,
        );
        register_class(
            hinst,
            TABBAR_CLASS_NAME,
            Some(tabbar_wnd_proc),
            panel_brush,
            arrow,
        );
        register_class(
            hinst,
            INAPP_MENU_CLASS_NAME,
            Some(inapp_menu_wnd_proc),
            chrome_brush,
            arrow,
        );
        register_class(
            hinst,
            DIALOG_CLASS_NAME,
            Some(dialog_wnd_proc),
            panel_brush,
            arrow,
        );
        register_class(
            hinst,
            ABOUT_CLASS_NAME,
            Some(about_wnd_proc),
            panel_brush,
            arrow,
        );
        register_class(
            hinst,
            SPLASH_CLASS_NAME,
            Some(splash_wnd_proc),
            panel_brush,
            arrow,
        );
        register_class(
            hinst,
            HOME_CLASS_NAME,
            Some(home_wnd_proc),
            panel_brush,
            arrow,
        );
        register_class(
            hinst,
            NEWDOC_CLASS_NAME,
            Some(new_doc_wnd_proc),
            panel_brush,
            arrow,
        );

        // Show startup splash immediately before constructing workspace/menus;
        // once the main workspace is ready, fade it out smoothly.
        let startup_splash_hwnd = if !cfg.no_splash && cfg.open_paths.is_empty() {
            let gpu = format!("{} ({})", engine.kind().label(), engine.device_name());
            create_win_splash_card(hinst, &gpu)
        } else {
            None
        };

        let font_face = utf16_null("Segoe UI");
        let ui_font = CreateFontW(
            -13,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            PCWSTR(font_face.as_ptr()),
        );
        let font_wp = WPARAM(ui_font.0 as usize);

        let mut menu_id_by_cmd = Vec::new();
        let (global_hmenu, top_level_popups) = build_win32_menu_bar(&mut menu_id_by_cmd);

        let w = cfg.window_size.map(|s| s[0] as i32).unwrap_or(1440);
        let h = cfg.window_size.map(|s| s[1] as i32).unwrap_or(900);
        let x = cfg.window_pos.map(|p| p[0] as i32).unwrap_or(CW_USEDEFAULT);
        let y = cfg.window_pos.map(|p| p[1] as i32).unwrap_or(CW_USEDEFAULT);

        let mcls = utf16_null(MAIN_CLASS_NAME);
        let mtitle = utf16_null("Russet - Photato on Rust");
        let main_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(mcls.as_ptr()),
            PCWSTR(mtitle.as_ptr()),
            WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0 | WS_VISIBLE.0),
            x,
            y,
            w,
            h,
            None,
            global_hmenu,
            hinst,
            None,
        )
        .map_err(|e| format!("CreateWindowExW main: {e}"))?;
        enable_dark_titlebar(main_hwnd);

        let static_cls = utf16_null("STATIC");
        let btn_cls = utf16_null("BUTTON");
        let track_cls = utf16_null("msctls_trackbar32");

        let in_app_cls = utf16_null(INAPP_MENU_CLASS_NAME);
        let in_app_menu_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(in_app_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0),
            0,
            0,
            w,
            24,
            main_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("in_app_menu: {e}"))?;

        let options_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(static_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_CLIPCHILDREN.0),
            0,
            0,
            w,
            36,
            main_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("options: {e}"))?;

        let opt_tool_lbl = create_child_label(
            hinst,
            options_hwnd,
            "Move Tool (V)",
            12,
            9,
            170,
            18,
            font_wp,
        );
        let opt_size_lbl =
            create_child_label(hinst, options_hwnd, "Size: 28 px", 188, 9, 78, 18, font_wp);
        let opt_size_sl = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(track_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
            268,
            6,
            110,
            24,
            options_hwnd,
            HMENU(ID_OPT_SIZE as *mut _),
            hinst,
            None,
        )
        .unwrap_or_default();
        SendMessageW(opt_size_sl, TBM_SETRANGEMIN, WPARAM(0), LPARAM(1));
        SendMessageW(opt_size_sl, TBM_SETRANGEMAX, WPARAM(0), LPARAM(300));

        let opt_hard_lbl =
            create_child_label(hinst, options_hwnd, "Hard: 80%", 390, 9, 76, 18, font_wp);
        let opt_hard_sl = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(track_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
            468,
            6,
            96,
            24,
            options_hwnd,
            HMENU(ID_OPT_HARD as *mut _),
            hinst,
            None,
        )
        .unwrap_or_default();
        SendMessageW(opt_hard_sl, TBM_SETRANGEMIN, WPARAM(0), LPARAM(0));
        SendMessageW(opt_hard_sl, TBM_SETRANGEMAX, WPARAM(0), LPARAM(100));

        let opt_op_lbl =
            create_child_label(hinst, options_hwnd, "Op: 100%", 576, 9, 70, 18, font_wp);
        let opt_op_sl = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(track_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
            648,
            6,
            96,
            24,
            options_hwnd,
            HMENU(ID_OPT_OPACITY as *mut _),
            hinst,
            None,
        )
        .unwrap_or_default();
        SendMessageW(opt_op_sl, TBM_SETRANGEMIN, WPARAM(0), LPARAM(1));
        SendMessageW(opt_op_sl, TBM_SETRANGEMAX, WPARAM(0), LPARAM(100));

        // Context-sensitive Selection, Gradient, Crop & Navigation options bar controls
        let make_opt_btn = |title: &str, bx: i32, bw: i32, id: isize| -> HWND {
            let t = utf16_null(title);
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(btn_cls.as_ptr()),
                PCWSTR(t.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | BS_PUSHBUTTON as u32),
                bx,
                6,
                bw,
                24,
                options_hwnd,
                HMENU(id as *mut _),
                hinst,
                None,
            )
            .unwrap_or_default();
            SendMessageW(h, WM_SETFONT, font_wp, LPARAM(1));
            h
        };
        let opt_sel_btns = [
            make_opt_btn("New", 188, 46, ID_OPT_SEL_BASE),
            make_opt_btn("Add", 236, 46, ID_OPT_SEL_BASE + 1),
            make_opt_btn("Sub", 284, 46, ID_OPT_SEL_BASE + 2),
            make_opt_btn("Int", 332, 46, ID_OPT_SEL_BASE + 3),
        ];
        let opt_feather_lbl =
            create_child_label(hinst, options_hwnd, "Feather: 0px", 390, 9, 82, 18, font_wp);
        let _ = ShowWindow(opt_feather_lbl, SW_HIDE);
        let opt_feather_sl = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(track_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0),
            474,
            6,
            96,
            24,
            options_hwnd,
            HMENU(ID_OPT_FEATHER as *mut _),
            hinst,
            None,
        )
        .unwrap_or_default();
        SendMessageW(opt_feather_sl, TBM_SETRANGEMIN, WPARAM(0), LPARAM(0));
        SendMessageW(opt_feather_sl, TBM_SETRANGEMAX, WPARAM(0), LPARAM(100));

        let opt_grad_btns = [
            make_opt_btn("Linear", 188, 58, ID_OPT_GRAD_BASE),
            make_opt_btn("Radial", 248, 58, ID_OPT_GRAD_BASE + 1),
            make_opt_btn("Angle", 308, 56, ID_OPT_GRAD_BASE + 2),
            make_opt_btn("Reflect", 366, 62, ID_OPT_GRAD_BASE + 3),
            make_opt_btn("Diamond", 430, 68, ID_OPT_GRAD_BASE + 4),
        ];
        let opt_quick_btns = [
            make_opt_btn("Fit Screen (Ctrl+0)", 188, 118, ID_OPT_QUICK_BASE),
            make_opt_btn("100% (Ctrl+1)", 310, 96, ID_OPT_QUICK_BASE + 1),
            make_opt_btn("Rulers (Ctrl+R)", 410, 102, ID_OPT_QUICK_BASE + 2),
            make_opt_btn("Apply Crop", 188, 96, ID_OPT_QUICK_BASE + 3),
            make_opt_btn("Cancel Crop", 288, 96, ID_OPT_QUICK_BASE + 4),
        ];

        let rcls = utf16_null(RAIL_CLASS_NAME);
        let rail_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(rcls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
            0,
            36,
            46,
            h - 60,
            main_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("rail: {e}"))?;

        let tcls = utf16_null(TABBAR_CLASS_NAME);
        let tabbar_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(tcls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
            46,
            36,
            w - 316,
            28,
            main_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("tabbar: {e}"))?;

        let ccls = utf16_null(CANVAS_CLASS_NAME);
        let main_canvas_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(ccls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0),
            46,
            64,
            w - 316,
            h - 88,
            main_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("canvas: {e}"))?;
        SetWindowLongPtrW(main_canvas_hwnd, GWLP_USERDATA, 0);

        let dock_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(static_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_CLIPCHILDREN.0),
            w - 270,
            36,
            270,
            h - 60,
            main_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("dock: {e}"))?;

        for (i, title) in [
            "Layers", "Chans", "Acts", "Color", "Adj", "Hist", "Props", "Info",
        ]
        .iter()
        .enumerate()
        {
            let row = (i / 4) as i32;
            let col = (i % 4) as i32;
            let t = utf16_null(title);
            if let Ok(b) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(btn_cls.as_ptr()),
                PCWSTR(t.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                4 + col * 66,
                4 + row * 28,
                63,
                24,
                dock_hwnd,
                HMENU((ID_DOCK_TAB_BASE + i as isize) as *mut _),
                hinst,
                None,
            ) {
                SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
            }
        }

        let dock_body_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(static_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_CLIPCHILDREN.0),
            0,
            62,
            270,
            h - 122,
            dock_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("dock_body: {e}"))?;

        let ctx_bar_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(static_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_CLIPCHILDREN.0),
            46,
            h - 58,
            w - 316,
            34,
            main_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("ctx_bar: {e}"))?;

        let timeline_hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(static_cls.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_CLIPCHILDREN.0),
            46,
            h - 62,
            w - 316,
            38,
            main_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("timeline: {e}"))?;

        let status_hwnd = create_child_label(
            hinst,
            main_hwnd,
            "  Russet Ready",
            0,
            h - 24,
            w,
            24,
            font_wp,
        );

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

        WIN_APP.with(|cell| {
            *cell.borrow_mut() = Some(WinAppState {
                hinst,
                session,
                main_hwnd,
                in_app_menu_hwnd,
                options_hwnd,
                opt_tool_lbl,
                opt_size_lbl,
                opt_size_sl,
                opt_hard_lbl,
                opt_hard_sl,
                opt_op_lbl,
                opt_op_sl,
                opt_sel_btns,
                opt_feather_lbl,
                opt_feather_sl,
                opt_grad_btns,
                opt_quick_btns,
                ctx_tab_uid: 0,
                rail_hwnd,
                tabbar_hwnd,
                main_canvas_hwnd,
                ctx_bar_hwnd,
                ctx_bar_children: Vec::new(),
                ctx_bar_cmds: Vec::new(),
                timeline_hwnd,
                timeline_children: Vec::new(),
                dock_hwnd,
                dock_body_hwnd,
                status_hwnd,
                ui_font,
                panel_brush,
                chrome_brush,
                field_brush,
                global_hmenu,
                top_level_popups,
                menu_id_by_cmd,
                floating_windows: HashMap::new(),
                home_hwnd: create_win_home_view(hinst, main_hwnd),
                new_doc_window: None,
                splash_hwnd: startup_splash_hwnd,
                splash_ready_at: startup_splash_hwnd.map(|_| Instant::now()),
                splash_fade_started: None,
                about_hwnd: None,
                about_drag: WinAboutDragState { down_pt: None },
                active_dialog: None,
                active_dock_tab: 0,
                dock_children: Vec::new(),
                layer_ids_by_row: Vec::new(),
                prop_keys: Vec::new(),
                prop_slider_ranges: Vec::new(),
                space_held: false,
                start_time: Instant::now(),
            });
        });

        with_win_app(|app| {
            app.apply_menu_bar_prefs();
            app.refresh_chrome();
            if app.splash_hwnd.is_some() {
                app.splash_ready_at = Some(Instant::now());
            }
        });

        let _ = SetTimer(main_hwnd, TIMER_ANTS, 33, None);
        if startup_splash_hwnd.is_some() {
            let _ = SetTimer(main_hwnd, TIMER_SPLASH, 16, None);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = DeleteObject(ui_font);
        let _ = DeleteObject(panel_brush);
        let _ = DeleteObject(chrome_brush);
        let _ = DeleteObject(field_brush);
    }
    Ok(())
}

unsafe fn register_class(
    hinst: HINSTANCE,
    name: &str,
    proc_fn: windows::Win32::UI::WindowsAndMessaging::WNDPROC,
    bg: HBRUSH,
    cursor: windows::Win32::UI::WindowsAndMessaging::HCURSOR,
) {
    let wname = utf16_null(name);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: proc_fn,
        hInstance: hinst,
        hCursor: cursor,
        hbrBackground: bg,
        lpszClassName: PCWSTR(wname.as_ptr()),
        ..Default::default()
    };
    let _ = RegisterClassExW(&wc);
}

#[allow(clippy::too_many_arguments)]
unsafe fn create_child_label(
    hinst: HINSTANCE,
    parent: HWND,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font_wp: WPARAM,
) -> HWND {
    let scls = utf16_null("STATIC");
    let t = utf16_null(text);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(scls.as_ptr()),
        PCWSTR(t.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
        x,
        y,
        w,
        h,
        parent,
        None,
        hinst,
        None,
    )
    .unwrap_or_default();
    SendMessageW(hwnd, WM_SETFONT, font_wp, LPARAM(1));
    hwnd
}

unsafe fn build_win32_menu_bar(id_table: &mut Vec<String>) -> (HMENU, Vec<(String, HMENU)>) {
    let bar = CreateMenu().unwrap_or_default();
    let mut popups = Vec::new();
    let tree = build_full_menu_tree();
    for node in &tree {
        if let MenuNode::Submenu { label, children } = node {
            let sub = CreatePopupMenu().unwrap_or_default();
            populate_win32_menu(sub, children, id_table);
            let w = utf16_null(label);
            let _ = AppendMenuW(bar, MF_POPUP, sub.0 as usize, PCWSTR(w.as_ptr()));
            popups.push(((*label).to_string(), sub));
        }
    }
    (bar, popups)
}

unsafe fn populate_win32_menu(menu: HMENU, nodes: &[MenuNode], id_table: &mut Vec<String>) {
    for node in nodes {
        match node {
            MenuNode::Separator => {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            MenuNode::Item {
                id,
                label,
                shortcut,
            } => {
                let idx = id_table.len();
                id_table.push((*id).to_string());
                let text = if shortcut.is_empty() {
                    (*label).to_string()
                } else {
                    format!("{label}\t{shortcut}")
                };
                let w = utf16_null(&text);
                let _ = AppendMenuW(menu, MF_STRING, MENU_CMD_BASE + idx, PCWSTR(w.as_ptr()));
            }
            MenuNode::MenuBarToggle { is_global } => {
                let idx = id_table.len();
                let (lbl, id) = if *is_global {
                    ("Global OS Menu Bar", "__toggle_global_menu__")
                } else {
                    ("In-App Menu Bar", "__toggle_in_app_menu__")
                };
                id_table.push(id.to_string());
                let w = utf16_null(lbl);
                let _ = AppendMenuW(menu, MF_STRING, MENU_CMD_BASE + idx, PCWSTR(w.as_ptr()));
            }
            MenuNode::Submenu { label, children } => {
                let sub = CreatePopupMenu().unwrap_or_default();
                populate_win32_menu(sub, children, id_table);
                let w = utf16_null(label);
                let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(w.as_ptr()));
            }
        }
    }
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_KEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            dismiss_splash_now();
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        WM_SIZE => {
            with_win_app(|app| app.layout_all());
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ANTS {
                with_win_app(|app| {
                    if app.session.has_live_ants() {
                        app.invalidate_all_canvases();
                    }
                });
            } else if wparam.0 == TIMER_SPLASH {
                let mut destroy_splash: Option<HWND> = None;
                with_win_app(|app| {
                    if app.splash_hwnd.is_none() {
                        let _ = KillTimer(hwnd, TIMER_SPLASH);
                        return;
                    }
                    if app.splash_fade_started.is_none() {
                        if let Some(ready_at) = app.splash_ready_at {
                            app.splash_fade_started = Some(ready_at);
                        }
                    }
                    if let Some(t0) = app.splash_fade_started {
                        if t0.elapsed().as_secs_f64() >= 3.0 {
                            app.splash_ready_at = None;
                            app.splash_fade_started = None;
                            destroy_splash = app.splash_hwnd.take();
                            let _ = KillTimer(hwnd, TIMER_SPLASH);
                        }
                    }
                });
                if let Some(sh) = destroy_splash {
                    let _ = DestroyWindow(sh);
                }
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = HDC(wparam.0 as *mut _);
            SetTextColor(
                hdc,
                COLORREF(SpectrumDark::TEXT_PRIMARY.to_win32_colorref()),
            );
            SetBkColor(hdc, COLORREF(SpectrumDark::PANEL.to_win32_colorref()));
            with_win_app(|app| LRESULT(app.panel_brush.0 as isize)).unwrap_or(LRESULT(0))
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            SetTextColor(
                hdc,
                COLORREF(SpectrumDark::TEXT_PRIMARY.to_win32_colorref()),
            );
            SetBkColor(hdc, COLORREF(SpectrumDark::FIELD.to_win32_colorref()));
            with_win_app(|app| LRESULT(app.field_brush.0 as isize)).unwrap_or(LRESULT(0))
        }
        WM_HSCROLL => {
            let sl = HWND(lparam.0 as *mut _);
            let id = GetDlgCtrlID(sl) as isize;
            let pos = SendMessageW(sl, TBM_GETPOS, WPARAM(0), LPARAM(0)).0 as f32;
            with_win_app(|app| match id {
                ID_OPT_SIZE => {
                    app.session.brush.size = pos.clamp(1.0, 500.0);
                    app.refresh_options_labels();
                    app.invalidate_all_canvases();
                }
                ID_OPT_HARD => {
                    app.session.brush.hardness = (pos / 100.0).clamp(0.0, 1.0);
                    app.refresh_options_labels();
                }
                ID_OPT_OPACITY => {
                    app.session.brush.opacity = (pos / 100.0).clamp(0.01, 1.0);
                    app.refresh_options_labels();
                }
                ID_OPT_FEATHER => {
                    app.session.sel_opts.feather_px = pos.clamp(0.0, 200.0);
                    app.refresh_options_labels();
                }
                ID_LAYER_OPACITY => {
                    if let Some(lid) = app
                        .session
                        .active_tab_ref()
                        .and_then(|t| t.doc.active_layer_id)
                    {
                        app.session
                            .set_layer_opacity(lid, (pos / 100.0).clamp(0.0, 1.0));
                        app.invalidate_all_canvases();
                    }
                }
                ID_COLOR_HUE | ID_COLOR_SAT | ID_COLOR_VAL => {
                    let (mut ch, mut cs, mut cv) = rgb_to_hsv(app.session.fg_color);
                    match id {
                        ID_COLOR_HUE => ch = (pos / 360.0).clamp(0.0, 0.999),
                        ID_COLOR_SAT => cs = (pos / 100.0).clamp(0.0, 1.0),
                        _ => cv = (pos / 100.0).clamp(0.0, 1.0),
                    }
                    app.session.fg_color = hsv_to_rgb(ch, cs, cv);
                    app.invalidate_all_canvases();
                }
                _ if (ID_PROP_SLIDER_BASE..ID_PROP_TOGGLE_BASE).contains(&id) => {
                    let idx = (id - ID_PROP_SLIDER_BASE) as usize;
                    if let (Some(key), Some(&(mn, mx))) = (
                        app.prop_keys.get(idx).cloned(),
                        app.prop_slider_ranges.get(idx),
                    ) {
                        let val = mn + (pos as f64 / 1000.0) * (mx - mn);
                        if app
                            .session
                            .set_active_layer_property(&key, PropertyValue::Float(val))
                        {
                            app.invalidate_all_canvases();
                            app.refresh_status_bar();
                        }
                    }
                }
                _ => {}
            });
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let ctrl = HWND(lparam.0 as *mut _);
            if id >= TAB_CTX_CMD_BASE {
                let action = id - TAB_CTX_CMD_BASE;
                with_win_app(|app| {
                    let uid = app.ctx_tab_uid;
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
                                if let Some(oi) =
                                    app.session.tabs.iter().position(|t| t.uid == ouid)
                                {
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
                            app.session.tabs[idx].floating = !app.session.tabs[idx].floating;
                            app.sync_floating_windows();
                            app.refresh_chrome();
                            app.invalidate_all_canvases();
                        }
                        5 => {
                            for t in &mut app.session.tabs {
                                t.floating = false;
                            }
                            app.sync_floating_windows();
                            app.refresh_chrome();
                            app.invalidate_all_canvases();
                        }
                        6 => {
                            app.session.active_tab = idx;
                            let (o, h) = app.session.execute_command("ps.image.duplicate");
                            app.handle_command_outcome(o, h);
                        }
                        7 => {
                            app.session.active_tab = idx;
                            let (o, h) = app.session.execute_command("image.size");
                            app.handle_command_outcome(o, h);
                        }
                        8 => {
                            app.session.active_tab = idx;
                            let (o, h) = app.session.execute_command("image.canvas_size");
                            app.handle_command_outcome(o, h);
                        }
                        _ => {}
                    }
                });
                return LRESULT(0);
            }
            if id >= CTX_CMD_BASE {
                let offset = id - CTX_CMD_BASE;
                with_win_app(|app| {
                    if (100..106).contains(&offset) {
                        let sizes = [6.0, 16.0, 32.0, 64.0, 128.0, 256.0];
                        app.session.brush.size = sizes[offset - 100];
                        app.refresh_options_labels();
                        app.invalidate_all_canvases();
                        return;
                    }
                    if (120..124).contains(&offset) {
                        let hards = [0.0, 0.5, 0.85, 1.0];
                        app.session.brush.hardness = hards[offset - 120];
                        app.refresh_options_labels();
                        return;
                    }
                    if offset == 18 {
                        app.session.quick_compare = !app.session.quick_compare;
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                        return;
                    }
                    let cmd = match offset {
                        1 => "select.deselect",
                        2 => "select.inverse",
                        3 => "select.feather",
                        4 => "edit.fill",
                        5 => "ps.edit.stroke",
                        6 => "layer.duplicate",
                        7 => "edit.free_transform",
                        10 => "ps.layer.new.layer",
                        15 => "view.fit",
                        16 => "view.actual",
                        17 => "view.rulers",
                        _ => return,
                    };
                    let (o, h) = app.session.execute_command(cmd);
                    app.handle_command_outcome(o, h);
                });
                return LRESULT(0);
            }
            if id >= TOOL_SUB_CMD_BASE {
                let packed = id - TOOL_SUB_CMD_BASE;
                let gidx = packed >> 4;
                let sidx = packed & 0xF;
                if let Some(group) = ActiveTool::GROUPS.get(gidx) {
                    if let Some(&tool) = group.get(sidx) {
                        with_win_app(|app| {
                            app.session.select_tool(tool);
                            app.refresh_chrome();
                            app.invalidate_all_canvases();
                        });
                    }
                }
                return LRESULT(0);
            }
            if id >= MENU_CMD_BASE {
                let idx = id - MENU_CMD_BASE;
                with_win_app(|app| app.dispatch_menu_cmd(idx));
                return LRESULT(0);
            }
            let iid = id as isize;
            with_win_app(|app| {
                if (ID_OPT_SEL_BASE..ID_OPT_SEL_BASE + 4).contains(&iid) {
                    app.session.sel_opts.combine = match iid - ID_OPT_SEL_BASE {
                        1 => SelectionCombineMode::Add,
                        2 => SelectionCombineMode::Subtract,
                        3 => SelectionCombineMode::Intersect,
                        _ => SelectionCombineMode::New,
                    };
                    app.refresh_options_labels();
                } else if (ID_OPT_GRAD_BASE..ID_OPT_GRAD_BASE + 5).contains(&iid) {
                    app.session.grad_opts.style = match iid - ID_OPT_GRAD_BASE {
                        1 => GradientStyleUi::Radial,
                        2 => GradientStyleUi::Angle,
                        3 => GradientStyleUi::Reflected,
                        4 => GradientStyleUi::Diamond,
                        _ => GradientStyleUi::Linear,
                    };
                    app.refresh_options_labels();
                } else if (ID_OPT_QUICK_BASE..ID_OPT_QUICK_BASE + 5).contains(&iid) {
                    let off = iid - ID_OPT_QUICK_BASE;
                    if off == 4 {
                        if let Some(tab) = app.session.active_tab_mut() {
                            tab.crop_rect = None;
                        }
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    } else {
                        let cmd = match off {
                            0 => "view.fit",
                            1 => "view.actual",
                            2 => "view.rulers",
                            3 => "ps.image.crop",
                            _ => return,
                        };
                        let (o, h) = app.session.execute_command(cmd);
                        app.handle_command_outcome(o, h);
                    }
                } else if (ID_DOCK_TAB_BASE..ID_DOCK_TAB_BASE + 8).contains(&iid) {
                    app.active_dock_tab = (iid - ID_DOCK_TAB_BASE) as usize;
                    app.rebuild_dock_body();
                } else if (ID_CHAN_ROW_BASE..ID_CHAN_EYE_BASE).contains(&iid) {
                    let row = (iid - ID_CHAN_ROW_BASE) as usize;
                    let hints = app.session.channels_select_row(row);
                    app.apply_hints(hints);
                } else if (ID_CHAN_EYE_BASE..ID_CHAN_SAVE).contains(&iid) {
                    let row = (iid - ID_CHAN_EYE_BASE) as usize;
                    let hints = app.session.channels_toggle_eye(row);
                    app.apply_hints(hints);
                } else if iid == ID_CHAN_SAVE {
                    let hints = app.session.channels_save_selection();
                    app.apply_hints(hints);
                } else if iid == ID_CHAN_LOAD {
                    let hints = app.session.channels_load_selected_as_selection();
                    app.apply_hints(hints);
                } else if iid == ID_CHAN_DEL {
                    let hints = app.session.channels_delete_selected();
                    app.apply_hints(hints);
                } else if (ID_ACTION_ROW_BASE..ID_ACTION_PLAY).contains(&iid) {
                    let idx = (iid - ID_ACTION_ROW_BASE) as usize;
                    app.session.actions_panel.selected_flat_idx = idx;
                    app.rebuild_dock_body();
                } else if iid == ID_ACTION_PLAY {
                    let hints = app.session.actions_play_selected();
                    app.apply_hints(hints);
                } else if iid == ID_ACTION_LOAD {
                    app.handle_command_outcome(
                        CommandOutcome::RequestLoadAtn,
                        UpdateHints::default(),
                    );
                } else if iid == ID_LAYER_BLEND && code == CBN_SELCHANGE {
                    let sel = SendMessageW(ctrl, CB_GETCURSEL, WPARAM(0), LPARAM(0))
                        .0
                        .max(0) as usize;
                    let modes = blend_modes_list();
                    if let (Some(&mode), Some(lid)) = (
                        modes.get(sel),
                        app.session
                            .active_tab_ref()
                            .and_then(|t| t.doc.active_layer_id),
                    ) {
                        app.session.set_layer_blend_mode(lid, mode);
                        app.invalidate_all_canvases();
                    }
                } else if (ID_LAYER_ACTION_BASE..ID_LAYER_ACTION_BASE + 8).contains(&iid) {
                    let cmds = [
                        "ps.layer.new.layer",
                        "ps.layer.layer_mask.reveal_all",
                        "ps.layer.new_adjustment_layer.brightness_contrast",
                        "ps.layer.group_layers",
                        "layer.duplicate",
                        "ps.layer.arrange.bring_forward",
                        "ps.layer.arrange.send_backward",
                        "layer.delete",
                    ];
                    let cmd = cmds[(iid - ID_LAYER_ACTION_BASE) as usize];
                    let (outcome, hints) = app.session.execute_command(cmd);
                    app.handle_command_outcome(outcome, hints);
                } else if (ID_LAYER_ROW_BASE..ID_LAYER_EYE_BASE).contains(&iid) {
                    let row = (iid - ID_LAYER_ROW_BASE) as usize;
                    if let Some(&lid) = app.layer_ids_by_row.get(row) {
                        let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                        let cmd = GetKeyState(VK_CONTROL.0 as i32) < 0;
                        app.session.select_layer(lid, shift, cmd);
                        app.rebuild_dock_body();
                        app.invalidate_all_canvases();
                    }
                } else if (ID_LAYER_EYE_BASE..ID_ADJUST_BASE).contains(&iid) {
                    let row = (iid - ID_LAYER_EYE_BASE) as usize;
                    if let Some(&lid) = app.layer_ids_by_row.get(row) {
                        let alt = GetKeyState(VK_MENU.0 as i32) < 0;
                        if alt {
                            app.session.solo_layer_visibility(lid);
                            app.rebuild_dock_body();
                            app.refresh_status_bar();
                        } else {
                            let vis = SendMessageW(
                                ctrl,
                                windows::Win32::UI::WindowsAndMessaging::BM_GETCHECK,
                                WPARAM(0),
                                LPARAM(0),
                            )
                            .0 != 0;
                            app.session.set_layer_visibility(lid, vis);
                        }
                        app.invalidate_all_canvases();
                    }
                } else if (ID_ADJUST_BASE..ID_HISTORY_BASE).contains(&iid) {
                    let idx = (iid - ID_ADJUST_BASE) as usize;
                    if let Some(&(_, cmd)) = quick_adjust_commands().get(idx) {
                        let (outcome, hints) = app.session.execute_command(cmd);
                        app.handle_command_outcome(outcome, hints);
                    }
                } else if (ID_HISTORY_BASE..ID_SWATCH_BASE).contains(&iid) {
                    let idx = (iid - ID_HISTORY_BASE) as usize;
                    if let Some(tab) = app.session.active_tab_mut() {
                        if let Some(doc) = tab.history.jump_to(idx).cloned() {
                            tab.doc = doc;
                            tab.dirty = true;
                        }
                    }
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                } else if (ID_SWATCH_BASE..ID_COLOR_SWAP).contains(&iid) {
                    let idx = (iid - ID_SWATCH_BASE) as usize;
                    if let Some(&(_, rgb)) = spectrum_swatches().get(idx) {
                        app.session.fg_color = rgb;
                        app.refresh_chrome();
                    }
                } else if iid == ID_COLOR_SWAP {
                    std::mem::swap(&mut app.session.fg_color, &mut app.session.bg_color);
                    app.refresh_chrome();
                } else if iid == ID_COLOR_RESET {
                    app.session.fg_color = [0, 0, 0];
                    app.session.bg_color = [255, 255, 255];
                    app.refresh_chrome();
                } else if (ID_PROP_TOGGLE_BASE..ID_PROP_CHOICE_BASE).contains(&iid) {
                    let idx = (iid - ID_PROP_TOGGLE_BASE) as usize;
                    if let Some(key) = app.prop_keys.get(idx).cloned() {
                        let checked = SendMessageW(
                            ctrl,
                            windows::Win32::UI::WindowsAndMessaging::BM_GETCHECK,
                            WPARAM(0),
                            LPARAM(0),
                        )
                        .0 != 0;
                        if app
                            .session
                            .set_active_layer_property(&key, PropertyValue::Bool(checked))
                        {
                            app.rebuild_dock_body();
                            app.invalidate_all_canvases();
                        }
                    }
                } else if (ID_PROP_CHOICE_BASE..ID_PROP_ACTION_BASE).contains(&iid)
                    && code == CBN_SELCHANGE
                {
                    let idx = (iid - ID_PROP_CHOICE_BASE) as usize;
                    if let Some(key) = app.prop_keys.get(idx).cloned() {
                        let sel = SendMessageW(ctrl, CB_GETCURSEL, WPARAM(0), LPARAM(0))
                            .0
                            .max(0) as usize;
                        if app
                            .session
                            .set_active_layer_property(&key, PropertyValue::Choice(sel))
                        {
                            app.rebuild_dock_body();
                            app.invalidate_all_canvases();
                        }
                    }
                } else if (ID_PROP_ACTION_BASE..ID_CTX_BAR_BASE).contains(&iid) {
                    let idx = (iid - ID_PROP_ACTION_BASE) as usize;
                    if let Some(key) = app.prop_keys.get(idx).cloned() {
                        if app
                            .session
                            .set_active_layer_property(&key, PropertyValue::Trigger)
                        {
                            app.refresh_chrome();
                            app.invalidate_all_canvases();
                        }
                    }
                } else if (ID_CTX_BAR_BASE..ID_TIMELINE_PLAY).contains(&iid) {
                    let idx = (iid - ID_CTX_BAR_BASE) as usize;
                    if let Some(cmd) = app.ctx_bar_cmds.get(idx).cloned() {
                        let (o, h) = app.session.execute_command(&cmd);
                        app.handle_command_outcome(o, h);
                    }
                } else if iid == ID_TIMELINE_PLAY {
                    app.session.timeline_playing = !app.session.timeline_playing;
                    app.rebuild_timeline_bar();
                } else if iid == ID_TIMELINE_ADD {
                    app.session.timeline_frame_count += 1;
                    app.session.active_timeline_frame = app.session.timeline_frame_count - 1;
                    app.rebuild_timeline_bar();
                } else if iid == ID_TIMELINE_DEL {
                    app.session.timeline_frame_count =
                        app.session.timeline_frame_count.saturating_sub(1).max(1);
                    app.session.active_timeline_frame = app
                        .session
                        .active_timeline_frame
                        .min(app.session.timeline_frame_count - 1);
                    app.rebuild_timeline_bar();
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            let allow = with_win_app(|app| app.confirm_dirty_quit()).unwrap_or(true);
            if allow {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn floating_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let uid = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u64;
    match msg {
        WM_KEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            dismiss_splash_now();
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        WM_SIZE => {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            with_win_app(|app| {
                if let Some(f) = app.floating_windows.get(&uid) {
                    let _ =
                        MoveWindow(f.canvas, 0, 0, rc.right - rc.left, rc.bottom - rc.top, true);
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            with_win_app(|app| {
                if let Some(idx) = app.session.tabs.iter().position(|t| t.uid == uid) {
                    app.session.tabs[idx].floating = false;
                }
                app.sync_floating_windows();
                app.refresh_chrome();
                app.invalidate_all_canvases();
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn win_rail_hit_group(x: i32, y: i32, dbl: bool) -> Option<usize> {
    if y < 18 {
        return None;
    }
    let step = if dbl { 28 } else { 27 };
    let row = ((y - 18) / step) as usize;
    let gidx = if dbl {
        let col = if x >= 39 { 1 } else { 0 };
        row * 2 + col
    } else {
        row
    };
    if gidx < ActiveTool::GROUPS.len() {
        Some(gidx)
    } else {
        None
    }
}

unsafe extern "system" fn rail_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let clicks: u8 = if msg == WM_LBUTTONDBLCLK { 2 } else { 1 };
            let alt = GetKeyState(VK_MENU.0 as i32) < 0;
            with_win_app(|app| {
                // Top >> / << single/double-column toolbar toggle
                if y < 18 {
                    app.session.double_column_rail = !app.session.double_column_rail;
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    return;
                }
                let dbl = app.session.double_column_rail;
                if let Some(gidx) = win_rail_hit_group(x, y, dbl) {
                    let mut crc = RECT::default();
                    let _ = GetClientRect(app.main_canvas_hwnd, &mut crc);
                    let vp = russet_ui_core::Vec2::new(
                        (crc.right - crc.left).max(1) as f32,
                        (crc.bottom - crc.top).max(1) as f32,
                    );
                    let hints = app.session.on_toolbar_tool_click(gidx, alt, clicks, vp);
                    app.apply_hints(hints);
                    return;
                }
                let step = if dbl { 28 } else { 27 };
                let rows = if dbl {
                    ActiveTool::GROUPS.len().div_ceil(2) as i32
                } else {
                    ActiveTool::GROUPS.len() as i32
                };
                let util_y = 18 + rows * step + 56;
                if y >= util_y && y < util_y + 22 {
                    if !dbl || x < 39 {
                        app.session.quick_mask_mode = !app.session.quick_mask_mode;
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    } else {
                        app.session.screen_mode = app.session.screen_mode.next();
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    }
                } else if !dbl && y >= util_y + 24 && y < util_y + 46 {
                    app.session.screen_mode = app.session.screen_mode.next();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let dbl = with_win_app(|app| app.session.double_column_rail).unwrap_or(false);
            if let Some(gidx) = win_rail_hit_group(x, y, dbl) {
                if let Some(group) = ActiveTool::GROUPS.get(gidx) {
                    let popup = CreatePopupMenu().unwrap_or_default();
                    for (sidx, &tool) in group.iter().enumerate() {
                        let sc = tool.shortcut();
                        let t = if sc.is_empty() {
                            tool.title().to_string()
                        } else {
                            format!("{} ({})", tool.title(), sc)
                        };
                        let w = utf16_null(&t);
                        let _ = AppendMenuW(
                            popup,
                            MF_STRING,
                            TOOL_SUB_CMD_BASE + ((gidx << 4) | sidx),
                            PCWSTR(w.as_ptr()),
                        );
                    }
                    let mut pt = POINT {
                        x: if dbl { 78 } else { 46 },
                        y,
                    };
                    let _ = ClientToScreen(hwnd, &mut pt);
                    with_win_app(|app| {
                        let _ = TrackPopupMenu(
                            popup,
                            TPM_LEFTALIGN | TPM_TOPALIGN,
                            pt.x,
                            pt.y,
                            0,
                            app.main_hwnd,
                            None,
                        );
                    });
                    let _ = DestroyMenu(popup);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let bg = CreateSolidBrush(COLORREF(SpectrumDark::CHROME.to_win32_colorref()));
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(bg);

            let well = CreateSolidBrush(COLORREF(0x006B3D1C));
            let accent = CreateSolidBrush(COLORREF(SpectrumDark::ACCENT.to_win32_colorref()));
            let tri_br = CreateSolidBrush(COLORREF(0x00C4C0BC));
            let ruby_br = CreateSolidBrush(COLORREF(0x003428E0));
            SetBkMode(hdc, TRANSPARENT);

            with_win_app(|app| {
                let dbl = app.session.double_column_rail;
                let rail_w = if dbl { 78 } else { 46 };
                let step = if dbl { 28 } else { 27 };

                // Top >> / << column toggle
                let mut hdr_rc = RECT {
                    left: 2,
                    top: 1,
                    right: rail_w - 2,
                    bottom: 16,
                };
                SetTextColor(hdc, COLORREF(SpectrumDark::TEXT_MUTED.to_win32_colorref()));
                let mut chev = utf16_slice(if dbl { "<<" } else { ">>" });
                DrawTextW(
                    hdc,
                    &mut chev,
                    &mut hdr_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

                for (gidx, group) in ActiveTool::GROUPS.iter().enumerate() {
                    let (lx, ty, bw, bh) = if dbl {
                        let col = (gidx % 2) as i32;
                        let row = (gidx / 2) as i32;
                        (3 + col * 36, 18 + row * step, 34, 24)
                    } else {
                        (4, 18 + gidx as i32 * step, 38, 24)
                    };
                    let is_active = group.contains(&app.session.tool);
                    let shown = if is_active {
                        app.session.tool
                    } else {
                        app.session
                            .remembered_tools
                            .get(&gidx)
                            .copied()
                            .unwrap_or(group[0])
                    };
                    let mut tr = RECT {
                        left: lx,
                        top: ty,
                        right: lx + bw,
                        bottom: ty + bh,
                    };
                    if is_active {
                        FillRect(hdc, &tr, well);
                        FrameRect(hdc, &tr, accent);
                        SetTextColor(hdc, COLORREF(0x00FFFFFF));
                    } else {
                        SetTextColor(hdc, COLORREF(SpectrumDark::TEXT_MUTED.to_win32_colorref()));
                    }
                    let sc = shown.shortcut();
                    let glyph = if !sc.is_empty() {
                        sc
                    } else {
                        &shown.title()[..1]
                    };
                    let mut u = utf16_slice(glyph);
                    DrawTextW(hdc, &mut u, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

                    // Crisp bottom-right Adobe sub-tool disclosure triangle
                    if group.len() > 1 {
                        let old_b = SelectObject(hdc, tri_br);
                        let pts = [
                            POINT {
                                x: tr.right - 2,
                                y: tr.bottom - 2,
                            },
                            POINT {
                                x: tr.right - 7,
                                y: tr.bottom - 2,
                            },
                            POINT {
                                x: tr.right - 2,
                                y: tr.bottom - 7,
                            },
                        ];
                        let _ = Polygon(hdc, &pts);
                        SelectObject(hdc, old_b);
                    }
                }
                // FG / BG color swatches + Quick Mask (Q) + Screen Mode (F)
                let rows = if dbl {
                    ActiveTool::GROUPS.len().div_ceil(2) as i32
                } else {
                    ActiveTool::GROUPS.len() as i32
                };
                let sy = 18 + rows * step + 8;
                let sx = if dbl { 18 } else { 6 };
                let bg_c = app.session.bg_color;
                let fg_c = app.session.fg_color;
                let b_br = CreateSolidBrush(COLORREF(
                    (bg_c[0] as u32) | ((bg_c[1] as u32) << 8) | ((bg_c[2] as u32) << 16),
                ));
                let f_br = CreateSolidBrush(COLORREF(
                    (fg_c[0] as u32) | ((fg_c[1] as u32) << 8) | ((fg_c[2] as u32) << 16),
                ));
                let bg_rc = RECT {
                    left: sx + 10,
                    top: sy + 12,
                    right: sx + 34,
                    bottom: sy + 34,
                };
                let fg_rc = RECT {
                    left: sx,
                    top: sy,
                    right: sx + 24,
                    bottom: sy + 22,
                };
                FillRect(hdc, &bg_rc, b_br);
                FillRect(hdc, &fg_rc, f_br);
                let _ = DeleteObject(b_br);
                let _ = DeleteObject(f_br);

                let util_y = sy + 48;
                let mut qm_rc = if dbl {
                    RECT {
                        left: 4,
                        top: util_y,
                        right: 37,
                        bottom: util_y + 20,
                    }
                } else {
                    RECT {
                        left: 4,
                        top: util_y,
                        right: 42,
                        bottom: util_y + 20,
                    }
                };
                if app.session.quick_mask_mode {
                    FillRect(hdc, &qm_rc, ruby_br);
                    SetTextColor(hdc, COLORREF(0x00FFFFFF));
                } else {
                    SetTextColor(hdc, COLORREF(SpectrumDark::TEXT_MUTED.to_win32_colorref()));
                }
                let mut qu = utf16_slice("Q");
                DrawTextW(
                    hdc,
                    &mut qu,
                    &mut qm_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

                let mut sm_rc = if dbl {
                    RECT {
                        left: 40,
                        top: util_y,
                        right: 74,
                        bottom: util_y + 20,
                    }
                } else {
                    RECT {
                        left: 4,
                        top: util_y + 24,
                        right: 42,
                        bottom: util_y + 44,
                    }
                };
                SetTextColor(hdc, COLORREF(SpectrumDark::TEXT_MUTED.to_win32_colorref()));
                let mut su = utf16_slice("F");
                DrawTextW(
                    hdc,
                    &mut su,
                    &mut sm_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            });
            let _ = DeleteObject(well);
            let _ = DeleteObject(accent);
            let _ = DeleteObject(tri_br);
            let _ = DeleteObject(ruby_br);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn win_tab_label(tab: &russet_ui_core::DocTab) -> String {
    if tab.floating {
        format!("{} [Float]", tab.display_title())
    } else {
        tab.display_title()
    }
}

fn win_tab_width(title: &str) -> i32 {
    ((title.len() as i32) * 7 + 36).clamp(140, 330)
}

unsafe extern "system" fn tabbar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            with_win_app(|app| {
                if x >= rc.right - 84 && !app.session.tabs.is_empty() {
                    if let Some(tab) = app.session.active_tab_mut() {
                        tab.floating = !tab.floating;
                    }
                    app.sync_floating_windows();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    return;
                }
                let mut tx = 0;
                for i in 0..app.session.tabs.len() {
                    let title = win_tab_label(&app.session.tabs[i]);
                    let tw = win_tab_width(&title);
                    if x >= tx && x < tx + tw {
                        if x >= tx + tw - 22 {
                            let _ = app.request_close_tab(i);
                        } else {
                            app.session.active_tab = i;
                            app.refresh_chrome();
                            app.invalidate_all_canvases();
                        }
                        return;
                    }
                    tx += tw;
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            with_win_app(|app| {
                let mut tx = 0;
                for i in 0..app.session.tabs.len() {
                    let title = win_tab_label(&app.session.tabs[i]);
                    let tw = win_tab_width(&title);
                    if x >= tx && x < tx + tw {
                        let uid = app.session.tabs[i].uid;
                        app.show_tab_context_menu(hwnd, uid, x, y);
                        return;
                    }
                    tx += tw;
                }
            });
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let bg = CreateSolidBrush(COLORREF(SpectrumDark::TAB.to_win32_colorref()));
            let active_br =
                CreateSolidBrush(COLORREF(SpectrumDark::TAB_ACTIVE.to_win32_colorref()));
            let accent = CreateSolidBrush(COLORREF(SpectrumDark::ACCENT.to_win32_colorref()));
            let line = CreateSolidBrush(COLORREF(SpectrumDark::LINE.to_win32_colorref()));
            FillRect(hdc, &rc, bg);
            // Bottom 1px hairline under tab strip
            let bot = RECT {
                left: 0,
                top: rc.bottom - 1,
                right: rc.right,
                bottom: rc.bottom,
            };
            FillRect(hdc, &bot, line);
            SetBkMode(hdc, TRANSPARENT);
            with_win_app(|app| {
                let mut tx = 0;
                for (i, tab) in app.session.tabs.iter().enumerate() {
                    let is_act = i == app.session.active_tab;
                    let title = win_tab_label(tab);
                    let tw = win_tab_width(&title);
                    let tr = RECT {
                        left: tx,
                        top: 0,
                        right: tx + tw,
                        bottom: if is_act { rc.bottom } else { rc.bottom - 1 },
                    };
                    if is_act {
                        FillRect(hdc, &tr, active_br);
                        // Signature 2px Adobe Spectrum Blue top bar on active tab
                        let top_bar = RECT {
                            left: tx,
                            top: 0,
                            right: tx + tw,
                            bottom: 2,
                        };
                        FillRect(hdc, &top_bar, accent);
                        SetTextColor(hdc, COLORREF(0x00FFFFFF));
                    } else {
                        SetTextColor(hdc, COLORREF(SpectrumDark::TEXT_MUTED.to_win32_colorref()));
                    }
                    // 1px vertical separator on right edge of tab
                    let sep = RECT {
                        left: tx + tw - 1,
                        top: 0,
                        right: tx + tw,
                        bottom: rc.bottom,
                    };
                    FillRect(hdc, &sep, line);

                    let mut text_rc = RECT {
                        left: tx + 8,
                        top: 2,
                        right: tx + tw - 22,
                        bottom: rc.bottom - 1,
                    };
                    let mut txt = utf16_slice(&title);
                    DrawTextW(
                        hdc,
                        &mut txt,
                        &mut text_rc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );

                    let mut close_rc = RECT {
                        left: tx + tw - 22,
                        top: 2,
                        right: tx + tw - 2,
                        bottom: rc.bottom - 1,
                    };
                    let mut xtxt = utf16_slice("x");
                    DrawTextW(
                        hdc,
                        &mut xtxt,
                        &mut close_rc,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    tx += tw;
                }
                if !app.session.tabs.is_empty() {
                    let mut fr = RECT {
                        left: rc.right - 82,
                        top: 3,
                        right: rc.right - 4,
                        bottom: 25,
                    };
                    FillRect(hdc, &fr, active_br);
                    SetTextColor(hdc, COLORREF(0x00FFFFFF));
                    let fl = if app
                        .session
                        .active_tab_ref()
                        .map(|t| t.floating)
                        .unwrap_or(false)
                    {
                        "Dock Tab"
                    } else {
                        "Float Win"
                    };
                    let mut fu = utf16_slice(fl);
                    DrawTextW(
                        hdc,
                        &mut fu,
                        &mut fr,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            });
            let _ = DeleteObject(bg);
            let _ = DeleteObject(active_br);
            let _ = DeleteObject(accent);
            let _ = DeleteObject(line);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn inapp_menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            with_win_app(|app| {
                let mut mx = 8;
                for (title, hmenu) in &app.top_level_popups {
                    let mw = (title.len() as i32 * 8 + 16).max(42);
                    if x >= mx && x < mx + mw {
                        let mut pt = POINT { x: mx, y: 24 };
                        let _ = ClientToScreen(hwnd, &mut pt);
                        let _ = TrackPopupMenu(
                            *hmenu,
                            TPM_LEFTALIGN | TPM_TOPALIGN,
                            pt.x,
                            pt.y,
                            0,
                            app.main_hwnd,
                            None,
                        );
                        return;
                    }
                    mx += mw + 2;
                }
            });
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let bg = CreateSolidBrush(COLORREF(SpectrumDark::TAB.to_win32_colorref()));
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(bg);
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(
                hdc,
                COLORREF(SpectrumDark::TEXT_PRIMARY.to_win32_colorref()),
            );
            with_win_app(|app| {
                let mut mx = 8;
                for (title, _) in &app.top_level_popups {
                    let mw = (title.len() as i32 * 8 + 16).max(42);
                    let mut tr = RECT {
                        left: mx,
                        top: 0,
                        right: mx + mw,
                        bottom: 24,
                    };
                    let mut u = utf16_slice(title);
                    DrawTextW(hdc, &mut u, &mut tr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                    mx += mw + 2;
                }
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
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
