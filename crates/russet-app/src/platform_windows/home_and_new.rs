//! Native Windows Win32 Photoshop 2026 Home Screen (`HOME_CLASS_NAME` with `WM_DROPFILES`
//! drag-and-drop) AND 8-tab `New Document` window (`NEWDOC_CLASS_NAME`) with proportional
//! folded-corner + crosshair preset tiles and full `PRESET DETAILS` right panel.

use std::path::PathBuf;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
    FrameRect, InvalidateRect, LineTo, MoveToEx, Rectangle, RoundRect, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, HDC, PAINTSTRUCT,
    PS_DASH, PS_SOLID, TRANSPARENT,
};
use windows::Win32::UI::Controls::Dialogs::{ChooseColorW, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowRect, GetWindowTextW,
    SendMessageW, SetWindowTextW, ShowWindow, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX,
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CBN_SELCHANGE, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, EN_CHANGE, ES_AUTOHSCROLL, HMENU, SW_HIDE, SW_SHOW, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC,
    WM_DROPFILES, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_PAINT, WM_SETFONT, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use russet_ui_core::{
    format_dim, BackgroundChoice, BitDepthChoice, ColorModeChoice, ColorProfileChoice,
    DimensionUnit, NewDocCategory, NewDocDraft, NewDocPreset, PixelAspectRatioChoice,
    ResolutionUnit, SpectrumDark,
};

use super::dialogs::enable_dark_titlebar;
use super::{utf16_null, utf16_slice, with_win_app};

pub const HOME_CLASS_NAME: &str = "RussetWinHome";
pub const NEWDOC_CLASS_NAME: &str = "RussetWinNewDoc";

const ID_ND_NAME: isize = 8101;
const ID_ND_SAVE_PRESET: isize = 8102;
const ID_ND_WIDTH: isize = 8103;
const ID_ND_UNIT: isize = 8104;
const ID_ND_HEIGHT: isize = 8105;
const ID_ND_PORTRAIT: isize = 8106;
const ID_ND_LANDSCAPE: isize = 8107;
const ID_ND_ARTBOARDS: isize = 8108;
const ID_ND_RES: isize = 8109;
const ID_ND_RES_UNIT: isize = 8110;
const ID_ND_MODE: isize = 8111;
const ID_ND_DEPTH: isize = 8112;
const ID_ND_BG: isize = 8113;
const ID_ND_BG_COLOR: isize = 8114;
const ID_ND_ADV_TOGGLE: isize = 8115;
const ID_ND_PROFILE: isize = 8116;
const ID_ND_PAR: isize = 8117;
const ID_ND_FILTER: isize = 8118;
const ID_ND_CLOSE: isize = 8119;
const ID_ND_CREATE: isize = 8120;

pub struct WinNewDocState {
    pub hwnd: HWND,
    pub category: NewDocCategory,
    pub draft: NewDocDraft,
    pub presets: Vec<NewDocPreset>,
    pub name_edit: HWND,
    pub width_edit: HWND,
    pub unit_cb: HWND,
    pub height_edit: HWND,
    pub artboards_chk: HWND,
    pub res_edit: HWND,
    pub res_unit_cb: HWND,
    pub mode_cb: HWND,
    pub depth_cb: HWND,
    pub bg_cb: HWND,
    pub adv_btn: HWND,
    pub profile_cb: HWND,
    pub par_cb: HWND,
    pub filter_edit: HWND,
}

// ── 1. Win32 Photoshop 2026 Home Screen ─────────────────────────────────────────────────────────

pub unsafe fn create_win_home_view(hinst: HINSTANCE, parent: HWND) -> Option<HWND> {
    let cls = utf16_null(HOME_CLASS_NAME);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
        0,
        0,
        1200,
        760,
        parent,
        None,
        hinst,
        None,
    )
    .ok()?;
    DragAcceptFiles(hwnd, true);
    Some(hwnd)
}

pub unsafe extern "system" fn home_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut _);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            let mut paths = Vec::new();
            for i in 0..count {
                let mut buf = [0u16; 1024];
                let n = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                if n > 0 {
                    paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
                }
            }
            DragFinish(hdrop);
            if !paths.is_empty() {
                with_win_app(|app| {
                    for p in &paths {
                        let _ = app.session.open_file(p);
                    }
                    app.sync_floating_windows();
                    app.refresh_chrome();
                    app.invalidate_all_canvases();
                });
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right - rc.left;
            let header_h = 44;
            let sidebar_w = 176;

            // Top-left "Ru" badge returns to Workspace if a doc is open
            if (10..=46).contains(&x) && (4..=40).contains(&y) {
                with_win_app(|app| {
                    if !app.session.tabs.is_empty() {
                        app.session.set_home_visible(false);
                        app.refresh_chrome();
                    }
                });
                return LRESULT(0);
            }
            // Top-right Search icon
            if x >= w - 44 && y <= header_h {
                with_win_app(|app| {
                    let (out, hints) = app.session.execute_command("ps.edit.search");
                    app.handle_command_outcome(out, hints);
                });
                return LRESULT(0);
            }
            // Left sidebar "New file" blue pill
            if (12..=120).contains(&x) && (header_h + 22..=header_h + 62).contains(&y) {
                with_win_app(|app| app.open_new_document_window());
                return LRESULT(0);
            }
            // Left sidebar "Open"
            if (12..=150).contains(&x) && (header_h + 64..=header_h + 100).contains(&y) {
                with_win_app(|app| app.run_open_dialog());
                return LRESULT(0);
            }
            // Center dashed drop zone click -> Open dialog
            let main_w = (w - sidebar_w).max(320);
            let dz_w = (main_w - 110).clamp(320, 1020);
            let dz_h = 264;
            let dz_x = sidebar_w + (main_w - dz_w) / 2;
            let dz_y = header_h + 94;
            if x >= dz_x && x <= dz_x + dz_w && y >= dz_y && y <= dz_y + dz_h {
                with_win_app(|app| app.run_open_dialog());
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            let header_h = 44;
            let sidebar_w = 176;

            // Main background #1E1E1E
            let bg = CreateSolidBrush(COLORREF(0x001E1E1E));
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(bg);

            // Top Header Strip #262626
            let hdr_rc = RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: header_h,
            };
            let hdr_br = CreateSolidBrush(COLORREF(0x00262626));
            FillRect(hdc, &hdr_rc, hdr_br);
            let _ = DeleteObject(hdr_br);

            // Left "Ru" burnished-copper monogram badge (#2B1206 fill, #E86A2C border, #FF8A4C text)
            let badge_br = CreateSolidBrush(COLORREF(0x0006122B));
            let badge_pen = CreatePen(PS_SOLID, 2, COLORREF(0x002C6AE8));
            let old_b = SelectObject(hdc, badge_br);
            let old_p = SelectObject(hdc, badge_pen);
            let _ = RoundRect(hdc, 14, 8, 42, 36, 6, 6);
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
            let _ = DeleteObject(badge_br);
            let _ = DeleteObject(badge_pen);

            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x004C8AFF));
            let mut ru_rc = RECT {
                left: 14,
                top: 8,
                right: 42,
                bottom: 36,
            };
            let mut ru_txt = utf16_slice("Ru");
            DrawTextW(
                hdc,
                &mut ru_txt,
                &mut ru_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            // Left Sidebar #1C1C1C
            let sb_rc = RECT {
                left: 0,
                top: header_h,
                right: sidebar_w,
                bottom: h,
            };
            let sb_br = CreateSolidBrush(COLORREF(0x001C1C1C));
            FillRect(hdc, &sb_rc, sb_br);
            let _ = DeleteObject(sb_br);

            // "New file" Spectrum blue pill
            let pill_br = CreateSolidBrush(COLORREF(0x00E67314));
            let pill_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00E67314));
            let ob = SelectObject(hdc, pill_br);
            let op = SelectObject(hdc, pill_pen);
            let _ = RoundRect(hdc, 16, header_h + 28, 100, header_h + 58, 28, 28);
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            let _ = DeleteObject(pill_br);
            let _ = DeleteObject(pill_pen);
            SetTextColor(hdc, COLORREF(0x00FFFFFF));
            let mut nf_rc = RECT {
                left: 16,
                top: header_h + 28,
                right: 100,
                bottom: header_h + 58,
            };
            let mut nf_txt = utf16_slice("New file");
            DrawTextW(
                hdc,
                &mut nf_txt,
                &mut nf_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            // "Open" label
            let mut op_rc = RECT {
                left: 26,
                top: header_h + 72,
                right: 140,
                bottom: header_h + 94,
            };
            let mut op_txt = utf16_slice("Open");
            DrawTextW(
                hdc,
                &mut op_txt,
                &mut op_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            // Active "Home" nav row with white left bar
            let ind_rc = RECT {
                left: 14,
                top: header_h + 124,
                right: 17,
                bottom: header_h + 142,
            };
            let white_br = CreateSolidBrush(COLORREF(0x00FFFFFF));
            FillRect(hdc, &ind_rc, white_br);
            let _ = DeleteObject(white_br);
            let mut hm_rc = RECT {
                left: 28,
                top: header_h + 122,
                right: 140,
                bottom: header_h + 144,
            };
            let mut hm_txt = utf16_slice("Home");
            DrawTextW(
                hdc,
                &mut hm_txt,
                &mut hm_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            // "Welcome to Russet"
            let main_w = (w - sidebar_w).max(320);
            let mut wel_rc = RECT {
                left: sidebar_w,
                top: header_h + 44,
                right: w,
                bottom: header_h + 76,
            };
            let mut wel_txt = utf16_slice("Welcome to Russet");
            DrawTextW(
                hdc,
                &mut wel_txt,
                &mut wel_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            // Dashed drop zone
            let dz_w = (main_w - 110).clamp(320, 1020);
            let dz_h = 264;
            let dz_x = sidebar_w + (main_w - dz_w) / 2;
            let dz_y = header_h + 94;
            let dz_rc = RECT {
                left: dz_x,
                top: dz_y,
                right: dz_x + dz_w,
                bottom: dz_y + dz_h,
            };
            let dz_br = CreateSolidBrush(COLORREF(0x00242424));
            FillRect(hdc, &dz_rc, dz_br);
            let _ = DeleteObject(dz_br);

            let dash_pen = CreatePen(PS_DASH, 1, COLORREF(0x00727272));
            let old_p2 = SelectObject(hdc, dash_pen);
            let _ = MoveToEx(hdc, dz_x, dz_y, None);
            let _ = LineTo(hdc, dz_x + dz_w, dz_y);
            let _ = LineTo(hdc, dz_x + dz_w, dz_y + dz_h);
            let _ = LineTo(hdc, dz_x, dz_y + dz_h);
            let _ = LineTo(hdc, dz_x, dz_y);
            SelectObject(hdc, old_p2);
            let _ = DeleteObject(dash_pen);

            // Vector photo frame + down arrow
            let cx = dz_x + dz_w / 2;
            let cy = dz_y + 98;
            let icon_pen = CreatePen(PS_SOLID, 2, COLORREF(0x00A0A0A0));
            let old_ip = SelectObject(hdc, icon_pen);
            let _ = MoveToEx(hdc, cx - 30, cy - 18, None);
            let _ = LineTo(hdc, cx + 30, cy - 18);
            let _ = LineTo(hdc, cx + 30, cy + 22);
            let _ = LineTo(hdc, cx - 30, cy + 22);
            let _ = LineTo(hdc, cx - 30, cy - 18);
            let _ = Ellipse(hdc, cx + 8, cy - 12, cx + 18, cy - 2);
            let _ = MoveToEx(hdc, cx, cy + 16, None);
            let _ = LineTo(hdc, cx, cy + 36);
            let _ = MoveToEx(hdc, cx - 7, cy + 29, None);
            let _ = LineTo(hdc, cx, cy + 36);
            let _ = LineTo(hdc, cx + 7, cy + 29);
            SelectObject(hdc, old_ip);
            let _ = DeleteObject(icon_pen);

            SetTextColor(hdc, COLORREF(0x00F2F2F2));
            let mut d1_rc = RECT {
                left: dz_x,
                top: dz_y + 154,
                right: dz_x + dz_w,
                bottom: dz_y + 178,
            };
            let mut d1_txt = utf16_slice("Drag and drop a file");
            DrawTextW(
                hdc,
                &mut d1_txt,
                &mut d1_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            SetTextColor(hdc, COLORREF(0x00B8B8B8));
            let mut d2_rc = RECT {
                left: dz_x,
                top: dz_y + 180,
                right: dz_x + dz_w,
                bottom: dz_y + 202,
            };
            let mut d2_txt = utf16_slice("Or select one from your computer to get started.");
            DrawTextW(
                hdc,
                &mut d2_txt,
                &mut d2_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ── 2. Win32 Photoshop 2026 8-Tab New Document Window ───────────────────────────────────────────

pub unsafe fn create_win_new_doc_window(
    hinst: HINSTANCE,
    parent: HWND,
    font_wp: WPARAM,
    default_name: String,
    presets: Vec<NewDocPreset>,
) -> Option<WinNewDocState> {
    let w = 960;
    let h = 640;
    let mut prc = RECT::default();
    let _ = GetWindowRect(parent, &mut prc);
    let x = prc.left + ((prc.right - prc.left) - w) / 2;
    let y = prc.top + ((prc.bottom - prc.top) - h) / 2;

    let cls = utf16_null(NEWDOC_CLASS_NAME);
    let title = utf16_null("New Document");
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cls.as_ptr()),
        PCWSTR(title.as_ptr()),
        WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_VISIBLE.0),
        x.max(20),
        y.max(20),
        w,
        h,
        parent,
        None,
        hinst,
        None,
    )
    .ok()?;
    enable_dark_titlebar(hwnd);

    let edit_cls = utf16_null("EDIT");
    let btn_cls = utf16_null("BUTTON");
    let cb_cls = utf16_null("COMBOBOX");

    let rx = 652;
    let rw = 282;

    let filter_edit = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(edit_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
        16,
        558,
        604,
        26,
        hwnd,
        HMENU(ID_ND_FILTER as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(filter_edit, WM_SETFONT, font_wp, LPARAM(1));

    let name_w = utf16_null(&default_name);
    let name_edit = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(edit_cls.as_ptr()),
        PCWSTR(name_w.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
        rx,
        78,
        rw - 36,
        24,
        hwnd,
        HMENU(ID_ND_NAME as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(name_edit, WM_SETFONT, font_wp, LPARAM(1));

    let sp_t = utf16_null("Save");
    if let Ok(sb) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(sp_t.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
        rx + rw - 32,
        78,
        32,
        24,
        hwnd,
        HMENU(ID_ND_SAVE_PRESET as *mut _),
        hinst,
        None,
    ) {
        SendMessageW(sb, WM_SETFONT, font_wp, LPARAM(1));
    }

    let width_edit = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(edit_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
        rx,
        130,
        84,
        24,
        hwnd,
        HMENU(ID_ND_WIDTH as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(width_edit, WM_SETFONT, font_wp, LPARAM(1));

    let unit_cb = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cb_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32),
        rx + 92,
        130,
        rw - 92,
        200,
        hwnd,
        HMENU(ID_ND_UNIT as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(unit_cb, WM_SETFONT, font_wp, LPARAM(1));
    for u in DimensionUnit::ALL {
        let s = utf16_null(u.label());
        SendMessageW(
            unit_cb,
            CB_ADDSTRING,
            WPARAM(0),
            LPARAM(s.as_ptr() as isize),
        );
    }

    let height_edit = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(edit_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
        rx,
        182,
        84,
        24,
        hwnd,
        HMENU(ID_ND_HEIGHT as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(height_edit, WM_SETFONT, font_wp, LPARAM(1));

    let pt_lbl = utf16_null("Port");
    if let Ok(b) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(pt_lbl.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
        rx + 92,
        182,
        42,
        24,
        hwnd,
        HMENU(ID_ND_PORTRAIT as *mut _),
        hinst,
        None,
    ) {
        SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
    }

    let ls_lbl = utf16_null("Land");
    if let Ok(b) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(ls_lbl.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
        rx + 138,
        182,
        42,
        24,
        hwnd,
        HMENU(ID_ND_LANDSCAPE as *mut _),
        hinst,
        None,
    ) {
        SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
    }

    let ab_lbl = utf16_null("Artboards");
    let artboards_chk = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(ab_lbl.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_AUTOCHECKBOX as u32),
        rx + 188,
        182,
        92,
        24,
        hwnd,
        HMENU(ID_ND_ARTBOARDS as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(artboards_chk, WM_SETFONT, font_wp, LPARAM(1));

    let res_edit = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(edit_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
        rx,
        234,
        84,
        24,
        hwnd,
        HMENU(ID_ND_RES as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(res_edit, WM_SETFONT, font_wp, LPARAM(1));

    let res_unit_cb = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cb_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32),
        rx + 92,
        234,
        rw - 92,
        160,
        hwnd,
        HMENU(ID_ND_RES_UNIT as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(res_unit_cb, WM_SETFONT, font_wp, LPARAM(1));
    for ru in ResolutionUnit::ALL {
        let s = utf16_null(ru.label());
        SendMessageW(
            res_unit_cb,
            CB_ADDSTRING,
            WPARAM(0),
            LPARAM(s.as_ptr() as isize),
        );
    }

    let mode_cb = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cb_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32),
        rx,
        286,
        168,
        200,
        hwnd,
        HMENU(ID_ND_MODE as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(mode_cb, WM_SETFONT, font_wp, LPARAM(1));
    for m in ColorModeChoice::ALL {
        let s = utf16_null(m.label());
        SendMessageW(
            mode_cb,
            CB_ADDSTRING,
            WPARAM(0),
            LPARAM(s.as_ptr() as isize),
        );
    }

    let depth_cb = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cb_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32),
        rx + 176,
        286,
        rw - 176,
        160,
        hwnd,
        HMENU(ID_ND_DEPTH as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(depth_cb, WM_SETFONT, font_wp, LPARAM(1));
    for d in BitDepthChoice::ALL {
        let s = utf16_null(d.label());
        SendMessageW(
            depth_cb,
            CB_ADDSTRING,
            WPARAM(0),
            LPARAM(s.as_ptr() as isize),
        );
    }

    let bg_cb = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cb_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | CBS_DROPDOWNLIST as u32),
        rx,
        338,
        rw - 44,
        200,
        hwnd,
        HMENU(ID_ND_BG as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(bg_cb, WM_SETFONT, font_wp, LPARAM(1));
    for bg in BackgroundChoice::ALL {
        let s = utf16_null(bg.label());
        SendMessageW(bg_cb, CB_ADDSTRING, WPARAM(0), LPARAM(s.as_ptr() as isize));
    }

    let col_t = utf16_null("Col");
    if let Ok(b) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(col_t.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
        rx + rw - 38,
        338,
        38,
        24,
        hwnd,
        HMENU(ID_ND_BG_COLOR as *mut _),
        hinst,
        None,
    ) {
        SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
    }

    let adv_t = utf16_null("> Advanced Options");
    let adv_btn = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(adv_t.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | BS_PUSHBUTTON as u32),
        rx,
        378,
        160,
        24,
        hwnd,
        HMENU(ID_ND_ADV_TOGGLE as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(adv_btn, WM_SETFONT, font_wp, LPARAM(1));

    let profile_cb = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cb_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | CBS_DROPDOWNLIST as u32),
        rx,
        416,
        rw,
        200,
        hwnd,
        HMENU(ID_ND_PROFILE as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(profile_cb, WM_SETFONT, font_wp, LPARAM(1));
    for cp in ColorProfileChoice::ALL {
        let s = utf16_null(cp.label());
        SendMessageW(
            profile_cb,
            CB_ADDSTRING,
            WPARAM(0),
            LPARAM(s.as_ptr() as isize),
        );
    }
    SendMessageW(profile_cb, CB_SETCURSEL, WPARAM(0), LPARAM(0));

    let par_cb = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(cb_cls.as_ptr()),
        PCWSTR::null(),
        WINDOW_STYLE(WS_CHILD.0 | CBS_DROPDOWNLIST as u32),
        rx,
        452,
        rw,
        200,
        hwnd,
        HMENU(ID_ND_PAR as *mut _),
        hinst,
        None,
    )
    .ok()?;
    SendMessageW(par_cb, WM_SETFONT, font_wp, LPARAM(1));
    for par in PixelAspectRatioChoice::ALL {
        let s = utf16_null(par.label());
        SendMessageW(par_cb, CB_ADDSTRING, WPARAM(0), LPARAM(s.as_ptr() as isize));
    }
    SendMessageW(par_cb, CB_SETCURSEL, WPARAM(0), LPARAM(0));

    let close_t = utf16_null("Close");
    if let Ok(b) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(close_t.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
        rx + rw - 172,
        556,
        78,
        30,
        hwnd,
        HMENU(ID_ND_CLOSE as *mut _),
        hinst,
        None,
    ) {
        SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
    }

    let create_t = utf16_null("Create");
    if let Ok(b) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(btn_cls.as_ptr()),
        PCWSTR(create_t.as_ptr()),
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32),
        rx + rw - 84,
        556,
        84,
        30,
        hwnd,
        HMENU(ID_ND_CREATE as *mut _),
        hinst,
        None,
    ) {
        SendMessageW(b, WM_SETFONT, font_wp, LPARAM(1));
    }

    let mut draft = NewDocDraft {
        name: default_name,
        ..Default::default()
    };
    if let Some(first) = presets.first() {
        draft.apply_preset(first);
    }

    let st = WinNewDocState {
        hwnd,
        category: NewDocCategory::Recent,
        draft,
        presets,
        name_edit,
        width_edit,
        unit_cb,
        height_edit,
        artboards_chk,
        res_edit,
        res_unit_cb,
        mode_cb,
        depth_cb,
        bg_cb,
        adv_btn,
        profile_cb,
        par_cb,
        filter_edit,
    };
    st.push_draft_to_controls();
    let _ = ShowWindow(hwnd, SW_SHOW);
    Some(st)
}

impl WinNewDocState {
    pub unsafe fn push_draft_to_controls(&self) {
        let w = utf16_null(&format_dim(self.draft.width));
        let _ = SetWindowTextW(self.width_edit, PCWSTR(w.as_ptr()));
        let h = utf16_null(&format_dim(self.draft.height));
        let _ = SetWindowTextW(self.height_edit, PCWSTR(h.as_ptr()));
        let r = utf16_null(&format_dim(self.draft.resolution));
        let _ = SetWindowTextW(self.res_edit, PCWSTR(r.as_ptr()));
        if let Some(i) = DimensionUnit::ALL
            .iter()
            .position(|&u| u == self.draft.unit)
        {
            SendMessageW(self.unit_cb, CB_SETCURSEL, WPARAM(i), LPARAM(0));
        }
        if let Some(i) = ResolutionUnit::ALL
            .iter()
            .position(|&ru| ru == self.draft.res_unit)
        {
            SendMessageW(self.res_unit_cb, CB_SETCURSEL, WPARAM(i), LPARAM(0));
        }
        SendMessageW(
            self.artboards_chk,
            BM_SETCHECK,
            WPARAM(usize::from(self.draft.artboards)),
            LPARAM(0),
        );
        if let Some(i) = ColorModeChoice::ALL
            .iter()
            .position(|&m| m == self.draft.color_mode)
        {
            SendMessageW(self.mode_cb, CB_SETCURSEL, WPARAM(i), LPARAM(0));
        }
        if let Some(i) = BitDepthChoice::ALL
            .iter()
            .position(|&d| d == self.draft.depth)
        {
            SendMessageW(self.depth_cb, CB_SETCURSEL, WPARAM(i), LPARAM(0));
        }
        if let Some(i) = BackgroundChoice::ALL
            .iter()
            .position(|&b| b == self.draft.background)
        {
            SendMessageW(self.bg_cb, CB_SETCURSEL, WPARAM(i), LPARAM(0));
        }
        let adv_cmd = if self.draft.advanced_expanded {
            SW_SHOW
        } else {
            SW_HIDE
        };
        let _ = ShowWindow(self.profile_cb, adv_cmd);
        let _ = ShowWindow(self.par_cb, adv_cmd);
        let adv_lbl = utf16_null(if self.draft.advanced_expanded {
            "v Advanced Options"
        } else {
            "> Advanced Options"
        });
        let _ = SetWindowTextW(self.adv_btn, PCWSTR(adv_lbl.as_ptr()));
    }

    pub unsafe fn pull_controls_to_draft(&mut self) {
        self.draft.name = read_hwnd_text(self.name_edit);
        if let Ok(w) = read_hwnd_text(self.width_edit).trim().parse::<f64>() {
            if w > 0.0 {
                self.draft.width = w;
            }
        }
        if let Ok(h) = read_hwnd_text(self.height_edit).trim().parse::<f64>() {
            if h > 0.0 {
                self.draft.height = h;
            }
        }
        if let Ok(r) = read_hwnd_text(self.res_edit).trim().parse::<f64>() {
            if r > 0.0 {
                self.draft.resolution = r;
            }
        }
        self.draft.artboards =
            SendMessageW(self.artboards_chk, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 != 0;
        let mi = SendMessageW(self.mode_cb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
        if let Some(&m) = ColorModeChoice::ALL.get(mi) {
            self.draft.color_mode = m;
        }
        let di = SendMessageW(self.depth_cb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
        if let Some(&d) = BitDepthChoice::ALL.get(di) {
            self.draft.depth = d;
        }
        let bi = SendMessageW(self.bg_cb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
        if let Some(&b) = BackgroundChoice::ALL.get(bi) {
            self.draft.background = b;
        }
        let pi = SendMessageW(self.profile_cb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
        if let Some(&cp) = ColorProfileChoice::ALL.get(pi) {
            self.draft.profile = cp;
        }
        let pari = SendMessageW(self.par_cb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 as usize;
        if let Some(&par) = PixelAspectRatioChoice::ALL.get(pari) {
            self.draft.par = par;
        }
    }
}

unsafe fn read_hwnd_text(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = GetWindowTextW(h, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..n])
}

pub unsafe extern "system" fn new_doc_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE => {
            let h = with_win_app(|app| app.new_doc_window.take().map(|nd| nd.hwnd)).flatten();
            if let Some(hw) = h {
                let _ = DestroyWindow(hw);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = (wparam.0 & 0xFFFF) as u16;
            if vk == VK_ESCAPE.0 {
                let h = with_win_app(|app| app.new_doc_window.take().map(|nd| nd.hwnd)).flatten();
                if let Some(hw) = h {
                    let _ = DestroyWindow(hw);
                }
            } else if vk == VK_RETURN.0 {
                commit_win_new_doc();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let is_dbl = msg == WM_LBUTTONDBLCLK;

            // Top 8 category tabs (y = 0..42)
            if y <= 42 {
                let mut tx = 16;
                for &cat in NewDocCategory::ALL {
                    let tw = (cat.label().len() as i32 * 8 + 20).max(56);
                    if x >= tx && x <= tx + tw {
                        with_win_app(|app| {
                            if let Some(nd) = app.new_doc_window.as_mut() {
                                nd.category = cat;
                                let q = read_hwnd_text(nd.filter_edit);
                                nd.presets = app.session.new_doc_catalog.presets_for(cat, None, &q);
                                let _ = InvalidateRect(nd.hwnd, None, true);
                            }
                        });
                        return LRESULT(0);
                    }
                    tx += tw + 6;
                }
                return LRESULT(0);
            }

            // Left 4-column preset tiles (x = 16..620, y = 76..550)
            if (16..=620).contains(&x) && (76..=550).contains(&y) {
                let col = (x - 16) / 150;
                let row = (y - 76) / 140;
                if (0..4).contains(&col) && row >= 0 {
                    let idx = (row as usize) * 4 + (col as usize);
                    let hit = with_win_app(|app| {
                        if let Some(nd) = app.new_doc_window.as_mut() {
                            if let Some(p) = nd.presets.get(idx).cloned() {
                                nd.draft.apply_preset(&p);
                                nd.push_draft_to_controls();
                                let _ = InvalidateRect(nd.hwnd, None, true);
                                return true;
                            }
                        }
                        false
                    })
                    .unwrap_or(false);
                    if hit && is_dbl {
                        commit_win_new_doc();
                    }
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as isize;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            match id {
                ID_ND_CLOSE => {
                    let h =
                        with_win_app(|app| app.new_doc_window.take().map(|nd| nd.hwnd)).flatten();
                    if let Some(hw) = h {
                        let _ = DestroyWindow(hw);
                    }
                }
                ID_ND_CREATE => {
                    commit_win_new_doc();
                }
                ID_ND_PORTRAIT => {
                    with_win_app(|app| {
                        if let Some(nd) = app.new_doc_window.as_mut() {
                            nd.pull_controls_to_draft();
                            nd.draft.set_orientation(false);
                            nd.push_draft_to_controls();
                        }
                    });
                }
                ID_ND_LANDSCAPE => {
                    with_win_app(|app| {
                        if let Some(nd) = app.new_doc_window.as_mut() {
                            nd.pull_controls_to_draft();
                            nd.draft.set_orientation(true);
                            nd.push_draft_to_controls();
                        }
                    });
                }
                ID_ND_UNIT if code == CBN_SELCHANGE => {
                    with_win_app(|app| {
                        if let Some(nd) = app.new_doc_window.as_mut() {
                            let ui = SendMessageW(nd.unit_cb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0
                                as usize;
                            if let Some(&u) = DimensionUnit::ALL.get(ui) {
                                nd.pull_controls_to_draft();
                                nd.draft.set_unit(u);
                                nd.push_draft_to_controls();
                            }
                        }
                    });
                }
                ID_ND_RES_UNIT if code == CBN_SELCHANGE => {
                    with_win_app(|app| {
                        if let Some(nd) = app.new_doc_window.as_mut() {
                            let ri =
                                SendMessageW(nd.res_unit_cb, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0
                                    as usize;
                            if let Some(&ru) = ResolutionUnit::ALL.get(ri) {
                                nd.pull_controls_to_draft();
                                nd.draft.set_res_unit(ru);
                                nd.push_draft_to_controls();
                            }
                        }
                    });
                }
                ID_ND_ADV_TOGGLE => {
                    with_win_app(|app| {
                        if let Some(nd) = app.new_doc_window.as_mut() {
                            nd.draft.advanced_expanded = !nd.draft.advanced_expanded;
                            nd.push_draft_to_controls();
                        }
                    });
                }
                ID_ND_SAVE_PRESET => {
                    with_win_app(|app| {
                        if let Some(nd) = app.new_doc_window.as_mut() {
                            nd.pull_controls_to_draft();
                            let p = nd.draft.to_custom_preset(&nd.draft.name, true);
                            nd.draft.selected_preset_id = p.id.clone();
                            app.session.new_doc_catalog.save_custom(p);
                            nd.category = NewDocCategory::Saved;
                            nd.presets = app.session.new_doc_catalog.presets_for(
                                NewDocCategory::Saved,
                                None,
                                "",
                            );
                            let _ = InvalidateRect(nd.hwnd, None, true);
                        }
                    });
                }
                ID_ND_FILTER if code == EN_CHANGE => {
                    with_win_app(|app| {
                        if let Some(nd) = app.new_doc_window.as_mut() {
                            let q = read_hwnd_text(nd.filter_edit);
                            nd.presets =
                                app.session
                                    .new_doc_catalog
                                    .presets_for(nd.category, None, &q);
                            let _ = InvalidateRect(nd.hwnd, None, true);
                        }
                    });
                }
                ID_ND_BG_COLOR => {
                    let mut custom = [COLORREF(0); 16];
                    let mut cc = CHOOSECOLORW {
                        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
                        hwndOwner: hwnd,
                        rgbResult: COLORREF(0x00FFFFFF),
                        lpCustColors: custom.as_mut_ptr(),
                        Flags: CC_FULLOPEN | CC_RGBINIT,
                        ..Default::default()
                    };
                    if ChooseColorW(&mut cc).as_bool() {
                        let r = (cc.rgbResult.0 & 0xFF) as u8;
                        let g = ((cc.rgbResult.0 >> 8) & 0xFF) as u8;
                        let b = ((cc.rgbResult.0 >> 16) & 0xFF) as u8;
                        with_win_app(|app| {
                            if let Some(nd) = app.new_doc_window.as_mut() {
                                nd.draft.custom_bg = [r, g, b];
                                nd.draft.background = BackgroundChoice::Custom;
                                nd.push_draft_to_controls();
                            }
                        });
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = HDC(wparam.0 as *mut _);
            SetTextColor(
                hdc,
                COLORREF(SpectrumDark::TEXT_PRIMARY.to_win32_colorref()),
            );
            SetBkColor(hdc, COLORREF(0x00282828));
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

            let bg = CreateSolidBrush(COLORREF(0x001E1E1E));
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(bg);

            // Top Tab Bar
            let tb_rc = RECT {
                left: 0,
                top: 0,
                right: rc.right,
                bottom: 42,
            };
            let tb_br = CreateSolidBrush(COLORREF(0x00262626));
            FillRect(hdc, &tb_rc, tb_br);
            let _ = DeleteObject(tb_br);

            // Right Preset Details sidebar bg
            let rp_rc = RECT {
                left: 636,
                top: 42,
                right: rc.right,
                bottom: rc.bottom,
            };
            let rp_br = CreateSolidBrush(COLORREF(0x00282828));
            FillRect(hdc, &rp_rc, rp_br);
            let _ = DeleteObject(rp_br);

            SetBkMode(hdc, TRANSPARENT);
            let (active_cat, sel_id, presets) = with_win_app(|app| {
                app.new_doc_window.as_ref().map(|nd| {
                    (
                        nd.category,
                        nd.draft.selected_preset_id.clone(),
                        nd.presets.clone(),
                    )
                })
            })
            .flatten()
            .unwrap_or((NewDocCategory::Recent, String::new(), Vec::new()));

            // Draw category tabs + white active underline
            let mut tx = 16;
            for &cat in NewDocCategory::ALL {
                let tw = (cat.label().len() as i32 * 8 + 20).max(56);
                let active = cat == active_cat;
                SetTextColor(hdc, COLORREF(if active { 0x00FFFFFF } else { 0x00AAAAAA }));
                let mut trc = RECT {
                    left: tx,
                    top: 6,
                    right: tx + tw,
                    bottom: 36,
                };
                let mut t = utf16_slice(cat.label());
                DrawTextW(
                    hdc,
                    &mut t,
                    &mut trc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                if active {
                    let ul = RECT {
                        left: tx + 4,
                        top: 39,
                        right: tx + tw - 4,
                        bottom: 42,
                    };
                    let wb = CreateSolidBrush(COLORREF(0x00FFFFFF));
                    FillRect(hdc, &ul, wb);
                    let _ = DeleteObject(wb);
                }
                tx += tw + 6;
            }

            // Section header
            SetTextColor(hdc, COLORREF(0x00A8A8A8));
            let mut sh_rc = RECT {
                left: 16,
                top: 52,
                right: 600,
                bottom: 70,
            };
            let mut sh = utf16_slice(&active_cat.section_header(presets.len()));
            DrawTextW(hdc, &mut sh, &mut sh_rc, DT_LEFT | DT_SINGLELINE);

            // 4-column preset tiles (3 visible rows)
            for (idx, p) in presets.iter().take(12).enumerate() {
                let col = (idx % 4) as i32;
                let row = (idx / 4) as i32;
                let bx = 16 + col * 150;
                let by = 76 + row * 140;
                let tile_rc = RECT {
                    left: bx,
                    top: by,
                    right: bx + 140,
                    bottom: by + 132,
                };
                if p.id == sel_id {
                    let sb = CreateSolidBrush(COLORREF(0x002D2824));
                    FillRect(hdc, &tile_rc, sb);
                    let _ = DeleteObject(sb);
                    let ab = CreateSolidBrush(COLORREF(SpectrumDark::ACCENT.to_win32_colorref()));
                    FrameRect(hdc, &tile_rc, ab);
                    let _ = DeleteObject(ab);
                }
                // Folded-corner icon
                let pen = CreatePen(PS_SOLID, 1, COLORREF(0x00B0B0B0));
                let op = SelectObject(hdc, pen);
                let _ = Rectangle(hdc, bx + 46, by + 22, bx + 94, by + 72);
                let _ = MoveToEx(hdc, bx + 38, by + 22, None);
                let _ = LineTo(hdc, bx + 43, by + 22);
                let _ = MoveToEx(hdc, bx + 46, by + 14, None);
                let _ = LineTo(hdc, bx + 46, by + 19);
                SelectObject(hdc, op);
                let _ = DeleteObject(pen);

                SetTextColor(hdc, COLORREF(0x00FFFFFF));
                let mut n_rc = RECT {
                    left: bx + 4,
                    top: by + 84,
                    right: bx + 136,
                    bottom: by + 102,
                };
                let mut nt = utf16_slice(&p.name);
                DrawTextW(hdc, &mut nt, &mut n_rc, DT_CENTER | DT_SINGLELINE);

                SetTextColor(hdc, COLORREF(0x00AAAAAA));
                let mut s_rc = RECT {
                    left: bx + 4,
                    top: by + 104,
                    right: bx + 136,
                    bottom: by + 122,
                };
                let mut st = utf16_slice(&p.subtitle());
                DrawTextW(hdc, &mut st, &mut s_rc, DT_CENTER | DT_SINGLELINE);
            }

            // Right sidebar labels
            let rx = 652;
            SetTextColor(hdc, COLORREF(0x00A8A8A8));
            for (y, lbl) in [
                (54, "PRESET DETAILS"),
                (110, "Width"),
                (162, "Height              Orientation   Artboards"),
                (214, "Resolution"),
                (266, "Color Mode"),
                (318, "Background Contents"),
            ] {
                let mut lrc = RECT {
                    left: rx,
                    top: y,
                    right: 936,
                    bottom: y + 18,
                };
                let mut lt = utf16_slice(lbl);
                DrawTextW(hdc, &mut lt, &mut lrc, DT_LEFT | DT_SINGLELINE);
            }

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn commit_win_new_doc() {
    let taken = with_win_app(|app| {
        let mut nd = app.new_doc_window.take()?;
        nd.pull_controls_to_draft();
        let draft = nd.draft.clone();
        let idx = app.session.create_document_from_draft(&draft);
        let mut crc = RECT::default();
        let _ = GetClientRect(app.main_canvas_hwnd, &mut crc);
        app.session.fit_tab_to_viewport(
            idx,
            russet_ui_core::Vec2::new((crc.right - crc.left) as f32, (crc.bottom - crc.top) as f32),
        );
        app.sync_floating_windows();
        app.refresh_chrome();
        app.invalidate_all_canvases();
        Some(nd.hwnd)
    })
    .flatten();
    if let Some(hw) = taken {
        let _ = DestroyWindow(hw);
    }
}
