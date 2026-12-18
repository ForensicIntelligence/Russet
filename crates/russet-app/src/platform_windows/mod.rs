//! Native Windows Win32 + Fluent Dark DWM shell for Russet (Wave N3).
//!
//! Zero Electron, zero WebView, zero egui. Pure Rust driving native Win32 (`HWND`, `HMENU`,
//! DWM Dark Mode, double-buffered GDI/DIB canvas, owned floating document windows, native
//! modeless `DialogSpec` windows, movable About card, and Windows `IFileOpenDialog`/`IFileSaveDialog`).

mod canvas;
mod dialogs;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, FrameRect, InvalidateRect, SetBkColor, SetBkMode, SetTextColor, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, FF_SWISS, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, TBM_SETPOS,
    TBM_SETRANGEMAX, TBM_SETRANGEMIN,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateMenu, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, DrawMenuBar, GetClientRect, GetDlgCtrlID, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, LoadCursorW, MoveWindow, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetMenu, SetTimer, SetWindowLongPtrW, SetWindowTextW, ShowWindow, TrackPopupMenu,
    TranslateMessage, BS_AUTOCHECKBOX, BS_PUSHBUTTON, CBN_SELCHANGE, CBS_DROPDOWNLIST,
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA,
    HMENU, IDC_ARROW, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, SW_HIDE, SW_SHOW, TPM_LEFTALIGN,
    TPM_TOPALIGN, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY, WM_HSCROLL, WM_LBUTTONDOWN, WM_PAINT,
    WM_RBUTTONDOWN, WM_SETFONT, WM_SIZE, WM_TIMER, WM_USER, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN,
    WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE,
};

const TBM_GETPOS: u32 = WM_USER;

use russet_core::{BlendMode, LayerId};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_ui_core::{
    build_full_menu_tree, ActiveTool, CommandOutcome, ControlValue, MenuBarPrefs, MenuNode,
    RussetSession, SpectrumDark, UpdateHints,
};

use crate::launch::LaunchConfig;

use self::canvas::{canvas_wnd_proc, CANVAS_CLASS_NAME};
use self::dialogs::{
    about_wnd_proc, create_win_about_card, create_win_dialog_window, dialog_wnd_proc,
    enable_dark_titlebar, update_win_dialog_label, WinAboutDragState, WinDialogState,
    ABOUT_CLASS_NAME, DIALOG_CLASS_NAME,
};

const MAIN_CLASS_NAME: &str = "RussetWinMain";
const FLOATING_CLASS_NAME: &str = "RussetWinFloatingDoc";
const RAIL_CLASS_NAME: &str = "RussetWinToolRail";
const TABBAR_CLASS_NAME: &str = "RussetWinTabBar";
const INAPP_MENU_CLASS_NAME: &str = "RussetWinInAppMenu";

const TIMER_ANTS: usize = 1;
const MENU_CMD_BASE: usize = 20000;
const TOOL_SUB_CMD_BASE: usize = 40000;

const ID_OPT_SIZE: isize = 5001;
const ID_OPT_HARD: isize = 5002;
const ID_OPT_OPACITY: isize = 5003;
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

thread_local! {
    static WIN_APP: RefCell<Option<WinAppState>> = const { RefCell::new(None) };
}

pub fn with_win_app<R>(f: impl FnOnce(&mut WinAppState) -> R) -> Option<R> {
    WIN_APP.with(|cell| {
        let mut b = cell.borrow_mut();
        b.as_mut().map(f)
    })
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
    pub rail_hwnd: HWND,
    pub tabbar_hwnd: HWND,
    pub main_canvas_hwnd: HWND,
    pub dock_hwnd: HWND,
    pub dock_body_hwnd: HWND,
    pub status_hwnd: HWND,
    pub ui_font: HFONT,
    pub panel_brush: HBRUSH,
    pub chrome_brush: HBRUSH,
    pub field_brush: HBRUSH,
    pub global_hmenu: HMENU,
    pub top_level_popups: Vec<(String, HMENU)>,
    pub menu_id_by_cmd: Vec<String>,
    pub floating_windows: HashMap<u64, FloatingWinEntry>,
    pub about_hwnd: Option<HWND>,
    pub about_drag: WinAboutDragState,
    pub active_dialog: Option<WinDialogState>,
    pub active_dock_tab: usize,
    pub dock_children: Vec<HWND>,
    pub layer_ids_by_row: Vec<LayerId>,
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
            CommandOutcome::RequestQuit => unsafe {
                PostQuitMessage(0);
            },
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

    pub fn sync_active_dialog(&mut self) {
        if let Some(dlg) = self.session.active_dialog.as_ref() {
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
            let rail_w = if self.session.show_tools_rail { 46 } else { 0 };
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
            let _ = MoveWindow(self.tabbar_hwnd, rail_w, body_y, center_w, tab_h, true);
            let _ = MoveWindow(
                self.main_canvas_hwnd,
                rail_w,
                body_y + tab_h,
                center_w,
                (body_h - tab_h).max(60),
                true,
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
                34,
                dock_w,
                (body_h - 34).max(40),
                true,
            );
            let _ = MoveWindow(self.status_hwnd, 0, h - status_h, w, status_h, true);
        }
    }

    pub fn refresh_chrome(&mut self) {
        self.layout_all();
        self.refresh_options_labels();
        self.rebuild_dock_body();
        self.refresh_status_bar();
        unsafe {
            let _ = InvalidateRect(self.rail_hwnd, None, true);
            let _ = InvalidateRect(self.tabbar_hwnd, None, true);
            let _ = InvalidateRect(self.in_app_menu_hwnd, None, true);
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
        unsafe {
            let s1 = utf16_null(&lbl);
            let _ = SetWindowTextW(self.opt_tool_lbl, PCWSTR(s1.as_ptr()));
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
    }

    fn rebuild_dock_body(&mut self) {
        unsafe {
            for h in self.dock_children.drain(..) {
                let _ = DestroyWindow(h);
            }
            self.layer_ids_by_row.clear();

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

                    let mut ry = 36;
                    for layer in tab.doc.layers.iter().rev() {
                        if ry > h - 64 {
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
                        let lbl = if selected {
                            format!("> {}", layer.name)
                        } else {
                            layer.name.clone()
                        };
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

                    let actions = ["+", "Dup", "Up", "Dn", "Flat", "Del"];
                    let bw = (w - 16) / 6;
                    for (i, lbl) in actions.iter().enumerate() {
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
                            72 + r * 28,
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
                2 => {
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
                _ => {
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

        for (i, title) in ["Layers", "Color", "Adjust", "History"].iter().enumerate() {
            let t = utf16_null(title);
            if let Ok(b) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(btn_cls.as_ptr()),
                PCWSTR(t.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
                6 + i as i32 * 64,
                5,
                62,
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
            34,
            270,
            h - 94,
            dock_hwnd,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("dock_body: {e}"))?;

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
                rail_hwnd,
                tabbar_hwnd,
                main_canvas_hwnd,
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
                about_hwnd: None,
                about_drag: WinAboutDragState { down_pt: None },
                active_dialog: None,
                active_dock_tab: 0,
                dock_children: Vec::new(),
                layer_ids_by_row: Vec::new(),
                space_held: false,
                start_time: Instant::now(),
            });
        });

        with_win_app(|app| {
            app.apply_menu_bar_prefs();
            app.refresh_chrome();
            if !cfg.no_splash && cfg.open_paths.is_empty() {
                app.show_about_window();
            }
        });

        let _ = SetTimer(main_hwnd, TIMER_ANTS, 33, None);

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
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: proc_fn,
        hInstance: hinst,
        hCursor: cursor,
        hbrBackground: bg,
        lpszClassName: PCWSTR(wname.as_ptr()),
        ..Default::default()
    };
    let _ = RegisterClassExW(&wc);
}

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
            return with_win_app(|app| LRESULT(app.panel_brush.0 as isize)).unwrap_or(LRESULT(0));
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            SetTextColor(
                hdc,
                COLORREF(SpectrumDark::TEXT_PRIMARY.to_win32_colorref()),
            );
            SetBkColor(hdc, COLORREF(SpectrumDark::FIELD.to_win32_colorref()));
            return with_win_app(|app| LRESULT(app.field_brush.0 as isize)).unwrap_or(LRESULT(0));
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
                _ => {}
            });
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as usize;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let ctrl = HWND(lparam.0 as *mut _);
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
                if (ID_DOCK_TAB_BASE..ID_DOCK_TAB_BASE + 4).contains(&iid) {
                    app.active_dock_tab = (iid - ID_DOCK_TAB_BASE) as usize;
                    app.rebuild_dock_body();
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
                } else if (ID_LAYER_ACTION_BASE..ID_LAYER_ACTION_BASE + 6).contains(&iid) {
                    let cmds = [
                        "layer.new_layer",
                        "layer.duplicate",
                        "layer.arrange.bring_forward",
                        "layer.arrange.send_backward",
                        "layer.flatten",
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
                        let vis = SendMessageW(
                            ctrl,
                            windows::Win32::UI::WindowsAndMessaging::BM_GETCHECK,
                            WPARAM(0),
                            LPARAM(0),
                        )
                        .0 != 0;
                        app.session.set_layer_visibility(lid, vis);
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
                }
            });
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

unsafe extern "system" fn rail_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let gidx = ((y - 6) / 30).max(0) as usize;
            with_win_app(|app| {
                if let Some(group) = ActiveTool::GROUPS.get(gidx) {
                    let cur = app.session.tool;
                    let next = if let Some(pos) = group.iter().position(|&t| t == cur) {
                        group[(pos + 1) % group.len()]
                    } else {
                        app.session
                            .remembered_tools
                            .get(&gidx)
                            .copied()
                            .unwrap_or(group[0])
                    };
                    app.session.select_tool(next);
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let gidx = ((y - 6) / 30).max(0) as usize;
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
                let mut pt = POINT { x: 46, y };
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

            let well = CreateSolidBrush(COLORREF(SpectrumDark::SELECTED_WELL.to_win32_colorref()));
            let accent = CreateSolidBrush(COLORREF(SpectrumDark::ACCENT.to_win32_colorref()));
            SetBkMode(hdc, TRANSPARENT);

            with_win_app(|app| {
                for (gidx, group) in ActiveTool::GROUPS.iter().enumerate() {
                    let ty = 6 + gidx as i32 * 30;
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
                        left: 4,
                        top: ty,
                        right: 42,
                        bottom: ty + 26,
                    };
                    if is_active {
                        FillRect(hdc, &tr, well);
                        FrameRect(hdc, &tr, accent);
                        let bar = RECT {
                            left: 2,
                            top: ty + 2,
                            right: 5,
                            bottom: ty + 24,
                        };
                        FillRect(hdc, &bar, accent);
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
                }
                // FG / BG color swatches at bottom of rail
                let sy = 6 + ActiveTool::GROUPS.len() as i32 * 30 + 10;
                let bg_c = app.session.bg_color;
                let fg_c = app.session.fg_color;
                let b_br = CreateSolidBrush(COLORREF(
                    (bg_c[0] as u32) | ((bg_c[1] as u32) << 8) | ((bg_c[2] as u32) << 16),
                ));
                let f_br = CreateSolidBrush(COLORREF(
                    (fg_c[0] as u32) | ((fg_c[1] as u32) << 8) | ((fg_c[2] as u32) << 16),
                ));
                let bg_rc = RECT {
                    left: 16,
                    top: sy + 12,
                    right: 40,
                    bottom: sy + 34,
                };
                let fg_rc = RECT {
                    left: 6,
                    top: sy,
                    right: 30,
                    bottom: sy + 22,
                };
                FillRect(hdc, &bg_rc, b_br);
                FillRect(hdc, &fg_rc, f_br);
                let _ = DeleteObject(b_br);
                let _ = DeleteObject(f_br);
            });
            let _ = DeleteObject(well);
            let _ = DeleteObject(accent);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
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
                // Float/Dock button on right edge
                if x >= rc.right - 84 && !app.session.tabs.is_empty() {
                    if let Some(tab) = app.session.active_tab_mut() {
                        tab.floating = !tab.floating;
                    }
                    app.sync_floating_windows();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                    return;
                }
                let mut tx = 6;
                for i in 0..app.session.tabs.len() {
                    let tw = 160;
                    if x >= tx && x < tx + tw {
                        if x >= tx + tw - 22 {
                            app.session.close_tab_force(i);
                            app.sync_floating_windows();
                        } else {
                            app.session.active_tab = i;
                        }
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                        return;
                    }
                    tx += tw + 4;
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
            FillRect(hdc, &rc, bg);
            SetBkMode(hdc, TRANSPARENT);
            with_win_app(|app| {
                let mut tx = 6;
                for (i, tab) in app.session.tabs.iter().enumerate() {
                    let is_act = i == app.session.active_tab;
                    let tw = 160;
                    let mut tr = RECT {
                        left: tx,
                        top: 3,
                        right: tx + tw,
                        bottom: 25,
                    };
                    if is_act {
                        FillRect(hdc, &tr, active_br);
                        FrameRect(hdc, &tr, accent);
                        SetTextColor(hdc, COLORREF(0x00FFFFFF));
                    } else {
                        SetTextColor(hdc, COLORREF(SpectrumDark::TEXT_MUTED.to_win32_colorref()));
                    }
                    let mut txt = utf16_slice(&format!("  {}   x", tab.display_title()));
                    DrawTextW(hdc, &mut txt, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                    tx += tw + 4;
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
