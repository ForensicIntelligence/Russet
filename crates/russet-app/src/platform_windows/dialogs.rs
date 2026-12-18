//! Native Windows Win32 modeless movable DialogRenderer (all 80 `DialogSpec` dialogs)
//! AND native movable borderless `About Russet` Spectrum card (drag >=3px to move,
//! plain click inside closes, click outside closes, `Esc` closes).

use std::ptr::null_mut;
use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect,
    InvalidateRect, SetBkColor, SetBkMode, SetStretchBltMode, SetTextColor, StretchDIBits,
    UpdateWindow, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DT_LEFT, HALFTONE, HBRUSH,
    HDC, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
use windows::Win32::UI::Controls::{TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect, GetSystemMetrics, GetWindowRect,
    GetWindowTextW, SendMessageW, SetLayeredWindowAttributes, SetWindowTextW, ShowWindow,
    BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CBN_SELCHANGE,
    CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, EN_CHANGE, ES_AUTOHSCROLL, HMENU,
    HTCAPTION, LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, WA_INACTIVE, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT,
    WM_CTLCOLORSTATIC, WM_HSCROLL, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONDOWN, WM_SETFONT, WM_USER, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

const TBM_GETPOS: u32 = WM_USER;

use russet_ui_core::{
    ActiveDialogState, ControlValue, DialogControl, InteractiveCanvasKind, SpectrumDark,
};

use super::{close_about_window_safe, dismiss_splash_now, utf16_null, utf16_slice, with_win_app};

pub const DIALOG_CLASS_NAME: &str = "RussetWinDialog";
pub const ABOUT_CLASS_NAME: &str = "RussetWinAbout";
pub const SPLASH_CLASS_NAME: &str = "RussetWinSplash";

const SPLASH_JPG: &[u8] = include_bytes!("../../assets/russet_splash.jpg");

static SPLASH_BGRA: OnceLock<Option<(i32, i32, Vec<u8>)>> = OnceLock::new();

fn splash_artwork_bgra() -> Option<&'static (i32, i32, Vec<u8>)> {
    SPLASH_BGRA
        .get_or_init(|| {
            let dec = russet_io::decode_standard(SPLASH_JPG, russet_io::ImageFormat::Jpeg).ok()?;
            let w = dec.surface.width() as i32;
            let h = dec.surface.height() as i32;
            let src = dec.surface.bytes();
            let mut bgra = vec![0u8; src.len()];
            for (dst_px, src_px) in bgra.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                dst_px[0] = src_px[2];
                dst_px[1] = src_px[1];
                dst_px[2] = src_px[0];
                dst_px[3] = 255;
            }
            Some((w, h, bgra))
        })
        .as_ref()
}

unsafe fn paint_brand_card(hdc: HDC, rc: &RECT, sub_line: &str, footer_line: &str) {
    // Rich dark espresso-charcoal (#1B1513 -> Win32 BGR 0x0013151B)
    let bg = CreateSolidBrush(COLORREF(0x0013151B));
    FillRect(hdc, rc, bg);
    let _ = DeleteObject(bg);

    // Warm burnished copper top accent bar & border (#E86A2C -> Win32 BGR 0x002C6AE8)
    let copper = CreateSolidBrush(COLORREF(0x002C6AE8));
    FrameRect(hdc, rc, copper);
    let top_bar = RECT {
        left: 0,
        top: 0,
        right: rc.right,
        bottom: 3,
    };
    FillRect(hdc, &top_bar, copper);
    let _ = DeleteObject(copper);

    // Blit bespoke 16:9 Russet mascot hero artwork
    if let Some((sw, sh, bgra)) = splash_artwork_bgra() {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: *sw,
                biHeight: -*sh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        SetStretchBltMode(hdc, HALFTONE);
        StretchDIBits(
            hdc,
            18,
            16,
            (rc.right - 36).max(1),
            340,
            0,
            0,
            *sw,
            *sh,
            Some(bgra.as_ptr().cast()),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }

    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(0x00EAEFF8));
    let mut title_rc = RECT {
        left: 22,
        top: 370,
        right: rc.right - 22,
        bottom: 396,
    };
    let mut t1 = utf16_slice("Russet  ·  PHOTATO ON RUST");
    DrawTextW(hdc, &mut t1, &mut title_rc, DT_LEFT);

    SetTextColor(hdc, COLORREF(0x00BFC5D0));
    let mut sub_rc = RECT {
        left: 22,
        top: 400,
        right: rc.right - 22,
        bottom: 424,
    };
    let mut t2 = utf16_slice(sub_line);
    DrawTextW(hdc, &mut t2, &mut sub_rc, DT_LEFT);

    SetTextColor(hdc, COLORREF(0x008A8F99));
    let mut hint_rc = RECT {
        left: 22,
        top: rc.bottom - 34,
        right: rc.right - 22,
        bottom: rc.bottom - 12,
    };
    let mut t3 = utf16_slice(footer_line);
    DrawTextW(hdc, &mut t3, &mut hint_rc, DT_LEFT);
}

const ID_OK: isize = 9001;
const ID_CANCEL: isize = 9002;
const ID_PREVIEW: isize = 9003;
const ID_CTRL_BASE: isize = 9100;

pub struct WinDialogState {
    pub hwnd: HWND,
    pub control_keys: Vec<String>,
    pub value_labels: Vec<(String, HWND, &'static str, u8)>,
    pub slider_scales: Vec<(usize, f64, f64)>, // (ctrl_idx, min, max)
    pub interactive_rects: Vec<(RECT, InteractiveCanvasKind)>,
    pub active_canvas_drag: Option<usize>,
}

pub struct WinAboutDragState {
    pub down_pt: Option<(i32, i32)>,
}

pub unsafe fn enable_dark_titlebar(hwnd: HWND) {
    let dark: i32 = 1;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        (&dark as *const i32).cast(),
        std::mem::size_of::<i32>() as u32,
    );
}

pub unsafe fn create_win_splash_card(hinst: HINSTANCE, gpu_summary: &str) -> Option<HWND> {
    let w = 640;
    let h = 480;
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let sh = GetSystemMetrics(SM_CYSCREEN);
    let x = ((sw - w) / 2).max(0);
    let y = ((sh - h) / 2).max(0);

    let cls = utf16_null(SPLASH_CLASS_NAME);
    let title = utf16_null(&format!("Russet - {gpu_summary}"));
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_LAYERED.0),
        PCWSTR(cls.as_ptr()),
        PCWSTR(title.as_ptr()),
        WINDOW_STYLE(WS_POPUP.0 | WS_VISIBLE.0),
        x,
        y,
        w,
        h,
        None,
        None,
        hinst,
        None,
    )
    .ok()?;
    enable_dark_titlebar(hwnd);
    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = UpdateWindow(hwnd);
    Some(hwnd)
}

pub unsafe extern "system" fn splash_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_KEYDOWN => {
            if (wparam.0 & 0xFFFF) as u16 == VK_ESCAPE.0 {
                dismiss_splash_now();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            with_win_app(|app| {
                app.about_drag.down_pt = Some((x, y));
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let start_drag = with_win_app(|app| {
                if let Some((dx, dy)) = app.about_drag.down_pt {
                    if ((x - dx).abs() >= 3) || ((y - dy).abs() >= 3) {
                        app.about_drag.down_pt = None;
                        return true;
                    }
                }
                false
            })
            .unwrap_or(false);
            if start_drag {
                let _ = ReleaseCapture();
                SendMessageW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    WPARAM(HTCAPTION as usize),
                    LPARAM(0),
                );
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let was_click =
                with_win_app(|app| app.about_drag.down_pt.take().is_some()).unwrap_or(true);
            if was_click {
                dismiss_splash_now();
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let mut title_buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, &mut title_buf) as usize;
            let gpu_text = if len > 0 {
                String::from_utf16_lossy(&title_buf[..len])
            } else {
                "Native Win32 Pure-Rust Shell".to_string()
            };
            let sub_line = format!(
                "Version {}  |  {}  |  718 PS 27.2.0 Commands",
                env!("CARGO_PKG_VERSION"),
                gpu_text
            );
            paint_brand_card(
                hdc,
                &rc,
                &sub_line,
                "© 2026 FI Forensic Intelligence, Ltd.  |  Starting pure-Rust GPU workspace...",
            );
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub unsafe fn create_win_about_card(
    hinst: HINSTANCE,
    parent: HWND,
    gpu_summary: &str,
) -> Option<HWND> {
    let w = 640;
    let h = 480;
    let mut prc = RECT::default();
    let _ = GetWindowRect(parent, &mut prc);
    let x = prc.left + ((prc.right - prc.left) - w) / 2;
    let y = prc.top + ((prc.bottom - prc.top) - h) / 2;

    let cls = utf16_null(ABOUT_CLASS_NAME);
    let title = utf16_null(&format!("Russet - {gpu_summary}"));
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0),
        PCWSTR(cls.as_ptr()),
        PCWSTR(title.as_ptr()),
        WINDOW_STYLE(WS_POPUP.0 | WS_VISIBLE.0),
        x,
        y,
        w,
        h,
        parent,
        None,
        hinst,
        None,
    )
    .ok()?;
    enable_dark_titlebar(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOW);
    Some(hwnd)
}

pub unsafe extern "system" fn about_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                close_about_window_safe();
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if (wparam.0 & 0xFFFF) as u16 == VK_ESCAPE.0 {
                close_about_window_safe();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            with_win_app(|app| {
                app.about_drag.down_pt = Some((x, y));
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let start_drag = with_win_app(|app| {
                if let Some((dx, dy)) = app.about_drag.down_pt {
                    if ((x - dx).abs() >= 3) || ((y - dy).abs() >= 3) {
                        app.about_drag.down_pt = None;
                        return true;
                    }
                }
                false
            })
            .unwrap_or(false);
            if start_drag {
                let _ = ReleaseCapture();
                SendMessageW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    WPARAM(HTCAPTION as usize),
                    LPARAM(0),
                );
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let was_click =
                with_win_app(|app| app.about_drag.down_pt.take().is_some()).unwrap_or(false);
            if was_click {
                close_about_window_safe();
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let gpu_line = with_win_app(|app| {
                use russet_gpu::ComputeBackend;
                format!(
                    "Version {}  |  Native Win32 + {} ({})  |  718 PS 27.2.0 Commands",
                    env!("CARGO_PKG_VERSION"),
                    app.session.engine.kind().label(),
                    app.session.engine.device_name(),
                )
            })
            .unwrap_or_else(|| "Native Win32 Pure-Rust Shell".to_string());
            paint_brand_card(
                hdc,
                &rc,
                &gpu_line,
                "© 2026 FI Forensic Intelligence, Ltd.  |  Drag to move  |  Click or Esc to close",
            );
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub unsafe fn create_win_dialog_window(
    hinst: HINSTANCE,
    parent: HWND,
    font_wparam: WPARAM,
    dlg: &ActiveDialogState,
) -> Option<WinDialogState> {
    let width = (dlg.spec.width as i32).max(360);
    let row_h = 34;
    let footer_h = 56;
    let rows_h: i32 = dlg
        .spec
        .controls
        .iter()
        .map(|c| match c {
            DialogControl::InteractiveCanvas { height: ch, .. } => (*ch as i32) + 12,
            _ => row_h,
        })
        .sum();
    let height = (rows_h + footer_h + 48).clamp(180, 780);

    let mut prc = RECT::default();
    let _ = GetWindowRect(parent, &mut prc);
    let x = (prc.right - width - 290).max(prc.left + 64);
    let y = prc.top + ((prc.bottom - prc.top) - height) / 2;

    let cls = utf16_null(DIALOG_CLASS_NAME);
    let title = utf16_null(dlg.spec.title);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0),
        PCWSTR(cls.as_ptr()),
        PCWSTR(title.as_ptr()),
        WINDOW_STYLE(WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_VISIBLE.0),
        x,
        y,
        width,
        height,
        parent,
        None,
        hinst,
        None,
    )
    .ok()?;
    enable_dark_titlebar(hwnd);

    let mut control_keys = Vec::new();
    let mut value_labels = Vec::new();
    let mut slider_scales = Vec::new();
    let mut interactive_rects = Vec::new();

    let static_cls = utf16_null("STATIC");
    let track_cls = utf16_null("msctls_trackbar32");
    let btn_cls = utf16_null("BUTTON");
    let edit_cls = utf16_null("EDIT");
    let combo_cls = utf16_null("COMBOBOX");

    let mut y_cur = 14;
    for ctrl in &dlg.spec.controls {
        let idx = control_keys.len();
        let ctrl_id = HMENU((ID_CTRL_BASE + idx as isize) as *mut _);
        match ctrl {
            DialogControl::Slider {
                key,
                label,
                min,
                max,
                default,
                unit,
                decimals,
            } => {
                control_keys.push((*key).to_string());
                let val = dlg.float(key, *default);
                let ltxt = utf16_null(label);
                if let Ok(lh) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(static_cls.as_ptr()),
                    PCWSTR(ltxt.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                    14,
                    y_cur + 4,
                    118,
                    20,
                    hwnd,
                    None,
                    hinst,
                    None,
                ) {
                    SendMessageW(lh, WM_SETFONT, font_wparam, LPARAM(1));
                }

                if let Ok(sl) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(track_cls.as_ptr()),
                    PCWSTR::null(),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0),
                    136,
                    y_cur,
                    width - 232,
                    26,
                    hwnd,
                    ctrl_id,
                    hinst,
                    None,
                ) {
                    SendMessageW(sl, TBM_SETRANGEMIN, WPARAM(0), LPARAM(0));
                    SendMessageW(sl, TBM_SETRANGEMAX, WPARAM(0), LPARAM(1000));
                    let frac = if (max - min).abs() > f64::EPSILON {
                        ((val - min) / (max - min)).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    SendMessageW(
                        sl,
                        TBM_SETPOS,
                        WPARAM(1),
                        LPARAM((frac * 1000.0).round() as isize),
                    );
                    slider_scales.push((idx, *min, *max));
                }

                let vtxt = utf16_null(format!("{:.*} {}", *decimals as usize, val, unit).trim());
                if let Ok(vh) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(static_cls.as_ptr()),
                    PCWSTR(vtxt.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                    width - 88,
                    y_cur + 4,
                    74,
                    20,
                    hwnd,
                    None,
                    hinst,
                    None,
                ) {
                    SendMessageW(vh, WM_SETFONT, font_wparam, LPARAM(1));
                    value_labels.push(((*key).to_string(), vh, *unit, *decimals));
                }
            }
            DialogControl::IntField {
                key,
                label,
                default,
                unit,
                ..
            } => {
                control_keys.push((*key).to_string());
                let val = dlg.int(key, *default);
                let ltxt = utf16_null(&format!("{label} ({unit})"));
                if let Ok(lh) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(static_cls.as_ptr()),
                    PCWSTR(ltxt.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                    14,
                    y_cur + 4,
                    160,
                    20,
                    hwnd,
                    None,
                    hinst,
                    None,
                ) {
                    SendMessageW(lh, WM_SETFONT, font_wparam, LPARAM(1));
                }
                let vtxt = utf16_null(&val.to_string());
                if let Ok(eh) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(edit_cls.as_ptr()),
                    PCWSTR(vtxt.as_ptr()),
                    WINDOW_STYLE(
                        WS_CHILD.0
                            | WS_VISIBLE.0
                            | WS_BORDER.0
                            | WS_TABSTOP.0
                            | ES_AUTOHSCROLL as u32,
                    ),
                    180,
                    y_cur + 2,
                    width - 204,
                    22,
                    hwnd,
                    ctrl_id,
                    hinst,
                    None,
                ) {
                    SendMessageW(eh, WM_SETFONT, font_wparam, LPARAM(1));
                }
            }
            DialogControl::Toggle {
                key,
                label,
                default,
            } => {
                control_keys.push((*key).to_string());
                let on = dlg.bool(key, *default);
                let ltxt = utf16_null(label);
                if let Ok(ch) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(btn_cls.as_ptr()),
                    PCWSTR(ltxt.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32),
                    16,
                    y_cur + 2,
                    width - 32,
                    22,
                    hwnd,
                    ctrl_id,
                    hinst,
                    None,
                ) {
                    SendMessageW(ch, WM_SETFONT, font_wparam, LPARAM(1));
                    SendMessageW(ch, BM_SETCHECK, WPARAM(if on { 1 } else { 0 }), LPARAM(0));
                }
            }
            DialogControl::Dropdown {
                key,
                label,
                options,
                default,
            } => {
                control_keys.push((*key).to_string());
                let sel_i = dlg.choice(key, *default);
                let ltxt = utf16_null(label);
                if let Ok(lh) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(static_cls.as_ptr()),
                    PCWSTR(ltxt.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                    14,
                    y_cur + 4,
                    124,
                    20,
                    hwnd,
                    None,
                    hinst,
                    None,
                ) {
                    SendMessageW(lh, WM_SETFONT, font_wparam, LPARAM(1));
                }
                if let Ok(cb) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(combo_cls.as_ptr()),
                    PCWSTR::null(),
                    WINDOW_STYLE(
                        WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | CBS_DROPDOWNLIST as u32,
                    ),
                    144,
                    y_cur,
                    width - 168,
                    160,
                    hwnd,
                    ctrl_id,
                    hinst,
                    None,
                ) {
                    SendMessageW(cb, WM_SETFONT, font_wparam, LPARAM(1));
                    for opt in *options {
                        let ow = utf16_null(opt);
                        SendMessageW(cb, CB_ADDSTRING, WPARAM(0), LPARAM(ow.as_ptr() as isize));
                    }
                    SendMessageW(cb, CB_SETCURSEL, WPARAM(sel_i), LPARAM(0));
                }
            }
            DialogControl::TextField {
                key,
                label,
                default,
            } => {
                control_keys.push((*key).to_string());
                let val = dlg.text(key, default);
                let ltxt = utf16_null(label);
                if let Ok(lh) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(static_cls.as_ptr()),
                    PCWSTR(ltxt.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                    14,
                    y_cur + 4,
                    124,
                    20,
                    hwnd,
                    None,
                    hinst,
                    None,
                ) {
                    SendMessageW(lh, WM_SETFONT, font_wparam, LPARAM(1));
                }
                let vtxt = utf16_null(&val);
                if let Ok(eh) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(edit_cls.as_ptr()),
                    PCWSTR(vtxt.as_ptr()),
                    WINDOW_STYLE(
                        WS_CHILD.0
                            | WS_VISIBLE.0
                            | WS_BORDER.0
                            | WS_TABSTOP.0
                            | ES_AUTOHSCROLL as u32,
                    ),
                    144,
                    y_cur + 2,
                    width - 168,
                    22,
                    hwnd,
                    ctrl_id,
                    hinst,
                    None,
                ) {
                    SendMessageW(eh, WM_SETFONT, font_wparam, LPARAM(1));
                }
            }
            DialogControl::ColorRgb { key, label, .. } => {
                control_keys.push((*key).to_string());
                let ltxt = utf16_null(&format!("{label}..."));
                if let Ok(bh) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(btn_cls.as_ptr()),
                    PCWSTR(ltxt.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
                    16,
                    y_cur,
                    width - 36,
                    24,
                    hwnd,
                    ctrl_id,
                    hinst,
                    None,
                ) {
                    SendMessageW(bh, WM_SETFONT, font_wparam, LPARAM(1));
                }
            }
            DialogControl::InfoText { text } => {
                let ltxt = utf16_null(text);
                if let Ok(lh) = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(static_cls.as_ptr()),
                    PCWSTR(ltxt.as_ptr()),
                    WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                    14,
                    y_cur + 4,
                    width - 28,
                    20,
                    hwnd,
                    None,
                    hinst,
                    None,
                ) {
                    SendMessageW(lh, WM_SETFONT, font_wparam, LPARAM(1));
                }
            }
            DialogControl::InteractiveCanvas {
                kind,
                width: cw,
                height: ch,
                ..
            } => {
                let vw = (*cw as i32).min(width - 32);
                let vh = *ch as i32;
                let vx = ((width - vw) / 2).max(14);
                interactive_rects.push((
                    RECT {
                        left: vx,
                        top: y_cur + 4,
                        right: vx + vw,
                        bottom: y_cur + 4 + vh,
                    },
                    *kind,
                ));
                y_cur += vh + 12 - row_h;
            }
            DialogControl::Separator => {}
        }
        y_cur += row_h;
    }

    let mut crc = RECT::default();
    let _ = GetClientRect(hwnd, &mut crc);
    let fy = crc.bottom - 38;

    if dlg.spec.previewable {
        let pt = utf16_null("Preview");
        if let Ok(pv) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(btn_cls.as_ptr()),
            PCWSTR(pt.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32),
            16,
            fy + 4,
            96,
            22,
            hwnd,
            HMENU(ID_PREVIEW as *mut _),
            hinst,
            None,
        ) {
            SendMessageW(pv, WM_SETFONT, font_wparam, LPARAM(1));
            SendMessageW(
                pv,
                BM_SETCHECK,
                WPARAM(if dlg.preview_enabled { 1 } else { 0 }),
                LPARAM(0),
            );
        }
    }

    let cancel_t = utf16_null("Cancel");
    if let Ok(cb) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(cancel_t.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
        crc.right - 178,
        fy,
        78,
        28,
        hwnd,
        HMENU(ID_CANCEL as *mut _),
        hinst,
        None,
    ) {
        SendMessageW(cb, WM_SETFONT, font_wparam, LPARAM(1));
    }

    let ok_t = utf16_null(dlg.spec.ok_label);
    if let Ok(ob) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(ok_t.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32),
        crc.right - 92,
        fy,
        78,
        28,
        hwnd,
        HMENU(ID_OK as *mut _),
        hinst,
        None,
    ) {
        SendMessageW(ob, WM_SETFONT, font_wparam, LPARAM(1));
    }

    let _ = ShowWindow(hwnd, SW_SHOW);
    Some(WinDialogState {
        hwnd,
        control_keys,
        value_labels,
        slider_scales,
        interactive_rects,
        active_canvas_drag: None,
    })
}

pub unsafe extern "system" fn dialog_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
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
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let bg = CreateSolidBrush(COLORREF(SpectrumDark::PANEL.to_win32_colorref()));
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(bg);

            let draws: Vec<(RECT, Vec<u8>, i32, i32)> = with_win_app(|app| {
                let mut out = Vec::new();
                if let (Some(wd), Some(dlg)) = (
                    app.active_dialog.as_ref(),
                    app.session.active_dialog.as_ref(),
                ) {
                    for &(r, kind) in &wd.interactive_rects {
                        let w = (r.right - r.left).max(16) as u32;
                        let h = (r.bottom - r.top).max(16) as u32;
                        let rgba = dlg.render_interactive_canvas(kind, w, h);
                        let mut bgra = vec![0u8; rgba.len()];
                        for (dst, src) in bgra.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
                            dst[0] = src[2];
                            dst[1] = src[1];
                            dst[2] = src[0];
                            dst[3] = 255;
                        }
                        out.push((r, bgra, w as i32, h as i32));
                    }
                }
                out
            })
            .unwrap_or_default();

            for (r, bgra, sw, sh) in draws {
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: sw,
                        biHeight: -sh,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                SetStretchBltMode(hdc, HALFTONE);
                StretchDIBits(
                    hdc,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    0,
                    0,
                    sw,
                    sh,
                    Some(bgra.as_ptr().cast()),
                    &bmi,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let phase = if msg == WM_RBUTTONDOWN { 3 } else { 0 };
            let hit = with_win_app(|app| {
                let hit_info = app.active_dialog.as_ref().and_then(|wd| {
                    wd.interactive_rects
                        .iter()
                        .enumerate()
                        .find(|(_, (r, _))| {
                            x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
                        })
                        .map(|(i, &(r, kind))| (i, r, kind))
                });
                if let Some((idx, r, kind)) = hit_info {
                    if phase == 0 {
                        if let Some(wd) = app.active_dialog.as_mut() {
                            wd.active_canvas_drag = Some(idx);
                        }
                    }
                    let w = (r.right - r.left).max(16) as u32;
                    let h = (r.bottom - r.top).max(16) as u32;
                    let hints = app.session.dialog_canvas_pointer(
                        kind,
                        phase,
                        (x - r.left) as f32,
                        (y - r.top) as f32,
                        w,
                        h,
                    );
                    if let (Some(wd), Some(dlg)) = (
                        app.active_dialog.as_ref(),
                        app.session.active_dialog.as_ref(),
                    ) {
                        for (k, _, _, _) in &wd.value_labels {
                            if let Some(v) = dlg.values.get(k) {
                                update_win_dialog_label(wd, k, v);
                            }
                        }
                    }
                    app.apply_hints(hints);
                    return true;
                }
                false
            })
            .unwrap_or(false);
            if hit {
                if phase == 0 {
                    let _ = SetCapture(hwnd);
                }
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let moved = with_win_app(|app| {
                let info = app.active_dialog.as_ref().and_then(|wd| {
                    let idx = wd.active_canvas_drag?;
                    wd.interactive_rects.get(idx).copied()
                });
                if let Some((r, kind)) = info {
                    let w = (r.right - r.left).max(16) as u32;
                    let h = (r.bottom - r.top).max(16) as u32;
                    let hints = app.session.dialog_canvas_pointer(
                        kind,
                        1,
                        (x - r.left) as f32,
                        (y - r.top) as f32,
                        w,
                        h,
                    );
                    if let (Some(wd), Some(dlg)) = (
                        app.active_dialog.as_ref(),
                        app.session.active_dialog.as_ref(),
                    ) {
                        for (k, _, _, _) in &wd.value_labels {
                            if let Some(v) = dlg.values.get(k) {
                                update_win_dialog_label(wd, k, v);
                            }
                        }
                    }
                    app.apply_hints(hints);
                    return true;
                }
                false
            })
            .unwrap_or(false);
            if moved {
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let ended = with_win_app(|app| {
                let idx = app
                    .active_dialog
                    .as_mut()
                    .and_then(|wd| wd.active_canvas_drag.take());
                if let Some(idx) = idx {
                    if let Some((r, kind)) = app
                        .active_dialog
                        .as_ref()
                        .and_then(|wd| wd.interactive_rects.get(idx).copied())
                    {
                        let w = (r.right - r.left).max(16) as u32;
                        let h = (r.bottom - r.top).max(16) as u32;
                        let hints = app.session.dialog_canvas_pointer(
                            kind,
                            2,
                            (x - r.left) as f32,
                            (y - r.top) as f32,
                            w,
                            h,
                        );
                        app.apply_hints(hints);
                    }
                    return true;
                }
                false
            })
            .unwrap_or(false);
            if ended {
                let _ = ReleaseCapture();
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            with_win_app(|app| {
                let hints = app.session.cancel_dialog();
                app.close_dialog_window();
                app.apply_hints(hints);
            });
            LRESULT(0)
        }
        WM_HSCROLL => {
            let sl_hwnd = HWND(lparam.0 as *mut _);
            let pos = SendMessageW(sl_hwnd, TBM_GETPOS, WPARAM(0), LPARAM(0)).0 as f64 / 1000.0;
            let ctrl_id = windows::Win32::UI::WindowsAndMessaging::GetDlgCtrlID(sl_hwnd) as isize;
            if ctrl_id >= ID_CTRL_BASE {
                let idx = (ctrl_id - ID_CTRL_BASE) as usize;
                with_win_app(|app| {
                    let scale = app
                        .active_dialog
                        .as_ref()
                        .and_then(|d| d.slider_scales.iter().find(|s| s.0 == idx).copied());
                    if let Some((_, min, max)) = scale {
                        let val = min + pos.clamp(0.0, 1.0) * (max - min);
                        app.on_dialog_control_changed(idx, ControlValue::Float(val));
                    }
                });
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as isize;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let ctrl_hwnd = HWND(lparam.0 as *mut _);
            if id == ID_OK {
                with_win_app(|app| {
                    let hints = app.session.commit_dialog();
                    app.close_dialog_window();
                    app.apply_hints(hints);
                });
                return LRESULT(0);
            }
            if id == ID_CANCEL {
                with_win_app(|app| {
                    let hints = app.session.cancel_dialog();
                    app.close_dialog_window();
                    app.apply_hints(hints);
                });
                return LRESULT(0);
            }
            if id == ID_PREVIEW {
                let checked = SendMessageW(ctrl_hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0;
                with_win_app(|app| {
                    let hints = app.session.set_dialog_preview(checked);
                    app.apply_hints(hints);
                });
                return LRESULT(0);
            }
            if id >= ID_CTRL_BASE {
                let idx = (id - ID_CTRL_BASE) as usize;
                with_win_app(|app| {
                    let Some(key) = app
                        .active_dialog
                        .as_ref()
                        .and_then(|d| d.control_keys.get(idx).cloned())
                    else {
                        return;
                    };
                    let kind_match = app.session.active_dialog.as_ref().and_then(|d| {
                        d.spec
                            .controls
                            .iter()
                            .find(|c| match c {
                                DialogControl::Toggle { key: k, .. }
                                | DialogControl::Dropdown { key: k, .. }
                                | DialogControl::TextField { key: k, .. }
                                | DialogControl::IntField { key: k, .. }
                                | DialogControl::ColorRgb { key: k, .. } => *k == key,
                                _ => false,
                            })
                            .cloned()
                    });
                    match kind_match {
                        Some(DialogControl::Toggle { .. }) => {
                            let on =
                                SendMessageW(ctrl_hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0;
                            app.on_dialog_control_changed(idx, ControlValue::Bool(on));
                        }
                        Some(DialogControl::Dropdown { .. }) if code == CBN_SELCHANGE => {
                            let sel = SendMessageW(ctrl_hwnd, CB_GETCURSEL, WPARAM(0), LPARAM(0))
                                .0
                                .max(0) as usize;
                            app.on_dialog_control_changed(idx, ControlValue::Choice(sel));
                        }
                        Some(DialogControl::IntField { .. }) if code == EN_CHANGE => {
                            let mut buf = [0u16; 128];
                            let n = GetWindowTextW(ctrl_hwnd, &mut buf) as usize;
                            let s = String::from_utf16_lossy(&buf[..n]);
                            if let Ok(v) = s.trim().parse::<i64>() {
                                app.on_dialog_control_changed(idx, ControlValue::Int(v));
                            }
                        }
                        Some(DialogControl::TextField { .. }) if code == EN_CHANGE => {
                            let mut buf = [0u16; 512];
                            let n = GetWindowTextW(ctrl_hwnd, &mut buf) as usize;
                            let s = String::from_utf16_lossy(&buf[..n]);
                            app.on_dialog_control_changed(idx, ControlValue::Text(s));
                        }
                        Some(DialogControl::ColorRgb { .. }) => {
                            let mut custom = [COLORREF(0); 16];
                            let mut cc = CHOOSECOLORW {
                                lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
                                hwndOwner: hwnd,
                                lpCustColors: custom.as_mut_ptr(),
                                Flags: CC_FULLOPEN | CC_RGBINIT,
                                ..Default::default()
                            };
                            if ChooseColorW(&mut cc).as_bool() {
                                let c = cc.rgbResult.0;
                                let rgb = [
                                    (c & 0xFF) as u8,
                                    ((c >> 8) & 0xFF) as u8,
                                    ((c >> 16) & 0xFF) as u8,
                                ];
                                app.on_dialog_control_changed(idx, ControlValue::Rgb(rgb));
                            }
                        }
                        _ => {}
                    }
                });
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub unsafe fn update_win_dialog_label(state: &WinDialogState, key: &str, value: &ControlValue) {
    for (k, hwnd, unit, dec) in &state.value_labels {
        if k == key {
            let txt = match value {
                ControlValue::Float(v) => format!("{:.*} {}", *dec as usize, v, unit),
                ControlValue::Int(v) => format!("{v} {unit}"),
                _ => continue,
            };
            let s = utf16_null(txt.trim());
            let _ = SetWindowTextW(*hwnd, PCWSTR(s.as_ptr()));
        }
    }
}

#[allow(dead_code)]
fn _unused_win_dlg(_: HBRUSH, _: *mut core::ffi::c_void) {
    let _ = null_mut::<u8>();
}
