//! Native Windows Win32 double-buffered Canvas `HWND` (`RussetWinCanvas`).
//!
//! 100% Adobe Photoshop 27.2 feel:
//! - `WM_MOUSEACTIVATE` returns `MA_ACTIVATE` (never eats first click on docked or floating docs!)
//! - Instant hover cursor switching via `WM_SETCURSOR` + `WM_MOUSEMOVE` + `TrackMouseEvent`
//! - Zero-flicker offscreen DIB compositing (`StretchDIBits` -> `BitBlt`) + checkerboard
//! - Animated 4px black-and-white Photoshop marching ants on pixel 1 of drag and committed selections
//! - Live zoom-scaled circular brush ring, center crosshair, Crop Rule-of-Thirds, Gradient line, badges
//! - Complete Adobe modifier matrix (`Ctrl`, `Shift`, `Alt`, `Space`, wheel/pinch zoom & pan)

use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreatePen, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect, FrameRect, GetStockObject,
    LineTo, MoveToEx, SelectObject, SetBkMode, SetTextColor, StretchDIBits, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HDC,
    HOLLOW_BRUSH, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VIRTUAL_KEY, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_MENU,
    VK_OEM_1, VK_OEM_4, VK_OEM_6, VK_OEM_7, VK_OEM_MINUS, VK_OEM_PLUS, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetWindowLongPtrW, LoadCursorW, SetCursor, GWLP_USERDATA,
    IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE,
    MA_ACTIVATE, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR,
};

use russet_ui_core::{
    CursorBadge, CursorKind, KeyCode, Modifiers, Point2, PointerButton, ScreenMode, SpectrumDark,
    Vec2,
};

use super::{utf16_slice, with_win_app};

pub const CANVAS_CLASS_NAME: &str = "RussetWinCanvas";

fn current_modifiers(space_held: bool) -> Modifiers {
    unsafe {
        Modifiers {
            cmd: GetKeyState(VK_CONTROL.0 as i32) < 0,
            shift: GetKeyState(VK_SHIFT.0 as i32) < 0,
            alt: GetKeyState(VK_MENU.0 as i32) < 0,
            ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0,
            space: space_held || GetKeyState(VK_SPACE.0 as i32) < 0,
            caps_lock: (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0,
        }
    }
}

fn lparam_point(lparam: LPARAM) -> Point2 {
    let x = (lparam.0 & 0xFFFF) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    Point2::new(x, y)
}

fn viewport_size(hwnd: HWND) -> Vec2 {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    Vec2::new(
        (rc.right - rc.left).max(1) as f32,
        (rc.bottom - rc.top).max(1) as f32,
    )
}

pub fn apply_win_cursor(kind: CursorKind) {
    let res = match kind {
        CursorKind::Crosshair
        | CursorKind::Eyedropper
        | CursorKind::EyedropperBg
        | CursorKind::ColorSampler
        | CursorKind::CloneTarget
        | CursorKind::ZoomIn
        | CursorKind::ZoomOut
        | CursorKind::Lasso
        | CursorKind::PolygonLasso
        | CursorKind::PolygonLassoClose
        | CursorKind::MagicWand
        | CursorKind::QuickSelectPlus
        | CursorKind::QuickSelectMinus
        | CursorKind::Crop
        | CursorKind::Ruler
        | CursorKind::PaintBucket
        | CursorKind::Pen => IDC_CROSS,
        CursorKind::OpenHand | CursorKind::ClosedHand => IDC_HAND,
        CursorKind::Text => IDC_IBEAM,
        CursorKind::ResizeEW => IDC_SIZEWE,
        CursorKind::ResizeNS => IDC_SIZENS,
        CursorKind::ResizeNWSE | CursorKind::ResizeNESW => IDC_SIZENWSE,
        CursorKind::Move
        | CursorKind::MoveDuplicate
        | CursorKind::SelectionMove
        | CursorKind::SelectionCutMove => IDC_SIZEALL,
        CursorKind::Default | CursorKind::Rotate | CursorKind::CropRotate => IDC_ARROW,
    };
    unsafe {
        if let Ok(hcur) = LoadCursorW(None, res) {
            SetCursor(hcur);
        }
    }
}

fn map_vk_to_keycode(vk: u16) -> Option<KeyCode> {
    let v = VIRTUAL_KEY(vk);
    match v {
        VK_RETURN => Some(KeyCode::Enter),
        VK_ESCAPE => Some(KeyCode::Escape),
        VK_TAB => Some(KeyCode::Tab),
        VK_SPACE => Some(KeyCode::Space),
        VK_BACK => Some(KeyCode::Backspace),
        VK_DELETE => Some(KeyCode::Delete),
        VK_LEFT => Some(KeyCode::ArrowLeft),
        VK_RIGHT => Some(KeyCode::ArrowRight),
        VK_UP => Some(KeyCode::ArrowUp),
        VK_DOWN => Some(KeyCode::ArrowDown),
        VK_OEM_4 => Some(KeyCode::OpenBracket),
        VK_OEM_6 => Some(KeyCode::CloseBracket),
        VK_OEM_PLUS => Some(KeyCode::Plus),
        VK_OEM_MINUS => Some(KeyCode::Minus),
        VK_OEM_1 => Some(KeyCode::Semicolon),
        VK_OEM_7 => Some(KeyCode::Quote),
        _ => {
            if (b'A' as u16..=b'Z' as u16).contains(&vk) {
                Some(KeyCode::Char((vk as u8 as char).to_ascii_lowercase()))
            } else if (b'0' as u16..=b'9' as u16).contains(&vk) {
                Some(KeyCode::Char(vk as u8 as char))
            } else {
                None
            }
        }
    }
}

pub unsafe extern "system" fn canvas_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let uid = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u64;
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_ACTIVATE as isize),
        WM_SETCURSOR => {
            let mut handled = false;
            let vp = viewport_size(hwnd);
            with_win_app(|app| {
                if let Some(tab_idx) = app.resolve_tab_index(uid) {
                    let ov = app.session.overlay_frame(tab_idx, vp);
                    apply_win_cursor(ov.cursor);
                    handled = true;
                }
            });
            if handled {
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            let pos = lparam_point(lparam);
            let vp = viewport_size(hwnd);
            with_win_app(|app| {
                let mods = current_modifiers(app.space_held);
                if let Some(tab_idx) = app.resolve_tab_index(uid) {
                    let hints = app.session.on_pointer_move(tab_idx, pos, vp, mods);
                    let ov = app.session.overlay_frame(tab_idx, vp);
                    apply_win_cursor(ov.cursor);
                    app.apply_hints(hints);
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            apply_win_cursor(CursorKind::Default);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MBUTTONDOWN => {
            let _ = SetFocus(hwnd);
            SetCapture(hwnd);
            let btn = if msg == WM_MBUTTONDOWN {
                PointerButton::Middle
            } else {
                PointerButton::Primary
            };
            let clicks: u8 = if msg == WM_LBUTTONDBLCLK { 2 } else { 1 };
            let pos = lparam_point(lparam);
            let vp = viewport_size(hwnd);
            with_win_app(|app| {
                let mods = current_modifiers(app.space_held);
                let tab_idx = app.resolve_tab_index(uid).unwrap_or(usize::MAX);
                let (outcome, hints) = app
                    .session
                    .on_pointer_down_clicks(tab_idx, pos, vp, btn, mods, clicks);
                app.handle_command_outcome(outcome, hints);
            });
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let _ = SetFocus(hwnd);
            let pos = lparam_point(lparam);
            with_win_app(|app| {
                if let Some(tab_idx) = app.resolve_tab_index(uid) {
                    app.session.active_tab = tab_idx;
                    app.show_canvas_context_menu(hwnd, pos);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let _ = ReleaseCapture();
            let pos = lparam_point(lparam);
            let vp = viewport_size(hwnd);
            with_win_app(|app| {
                let mods = current_modifiers(app.space_held);
                if let Some(tab_idx) = app.resolve_tab_index(uid) {
                    let hints = app.session.on_pointer_up(tab_idx, pos, vp, mods);
                    app.apply_hints(hints);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            let vp = viewport_size(hwnd);
            let pos = Vec2::new(vp.x * 0.5, vp.y * 0.5);
            with_win_app(|app| {
                let mods = current_modifiers(app.space_held);
                if let Some(tab_idx) = app.resolve_tab_index(uid) {
                    let hints = app.session.on_scroll(
                        tab_idx,
                        Vec2::new(0.0, delta * 36.0),
                        Point2::new(pos.x, pos.y),
                        vp,
                        mods,
                        false,
                    );
                    app.apply_hints(hints);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            let vp = viewport_size(hwnd);
            let pos = Point2::new(vp.x * 0.5, vp.y * 0.5);
            with_win_app(|app| {
                let mods = current_modifiers(app.space_held);
                if let Some(tab_idx) = app.resolve_tab_index(uid) {
                    let hints = app.session.on_scroll(
                        tab_idx,
                        Vec2::new(-delta * 36.0, 0.0),
                        pos,
                        vp,
                        mods,
                        false,
                    );
                    app.apply_hints(hints);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = (wparam.0 & 0xFFFF) as u16;
            let vp = viewport_size(hwnd);
            with_win_app(|app| {
                if VIRTUAL_KEY(vk) == VK_SPACE {
                    app.space_held = true;
                    let mods = current_modifiers(true);
                    let hints = app.session.on_modifiers_changed(mods);
                    app.apply_hints(hints);
                    return;
                }
                if let Some(kc) = map_vk_to_keycode(vk) {
                    let mods = current_modifiers(app.space_held);
                    let (outcome, hints) = app.session.on_key_down(kc, mods, vp);
                    app.handle_command_outcome(outcome, hints);
                }
            });
            LRESULT(0)
        }
        WM_KEYUP => {
            let vk = (wparam.0 & 0xFFFF) as u16;
            if VIRTUAL_KEY(vk) == VK_SPACE {
                with_win_app(|app| {
                    app.space_held = false;
                    let mods = current_modifiers(false);
                    let hints = app.session.on_modifiers_changed(mods);
                    app.apply_hints(hints);
                });
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_canvas(hwnd, hdc, uid);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint_canvas(hwnd: HWND, screen_hdc: HDC, uid: u64) {
    let mut rc = RECT::default();
    let _ = GetClientRect(hwnd, &mut rc);
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);

    let mem_dc = CreateCompatibleDC(screen_hdc);
    let mem_bmp = CreateCompatibleBitmap(screen_hdc, w, h);
    let old_bmp = SelectObject(mem_dc, mem_bmp);

    let bg_color = with_win_app(|app| {
        if app.session.screen_mode == ScreenMode::FullScreen {
            COLORREF(0x000000)
        } else {
            COLORREF(SpectrumDark::CANVAS_BG.to_win32_colorref())
        }
    })
    .unwrap_or(COLORREF(SpectrumDark::CANVAS_BG.to_win32_colorref()));

    let bg_brush = CreateSolidBrush(bg_color);
    FillRect(mem_dc, &rc, bg_brush);
    let _ = DeleteObject(bg_brush);

    let vp = Vec2::new(w as f32, h as f32);
    with_win_app(|app| {
        let Some(tab_idx) = app.resolve_tab_index(uid) else {
            SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(
                mem_dc,
                COLORREF(SpectrumDark::TEXT_MUTED.to_win32_colorref()),
            );
            let mut text =
                utf16_slice("Russet  |  Ctrl+N New Document  |  Ctrl+O Open Image / PSD / PSB");
            let mut tr = rc;
            DrawTextW(
                mem_dc,
                &mut text,
                &mut tr,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            return;
        };

        let ov = app.session.overlay_frame(tab_idx, vp);
        let phase = app.ants_phase() as f32;
        let rx = ov.canvas_center.x - ov.canvas_size.x * 0.5;
        let ry = ov.canvas_center.y - ov.canvas_size.y * 0.5;
        let dst = RECT {
            left: rx.round() as i32,
            top: ry.round() as i32,
            right: (rx + ov.canvas_size.x).round() as i32,
            bottom: (ry + ov.canvas_size.y).round() as i32,
        };

        // Checkerboard under transparent areas
        let light = CreateSolidBrush(COLORREF(0x00CCCCCC));
        let dark = CreateSolidBrush(COLORREF(0x00999999));
        FillRect(mem_dc, &dst, light);
        let cell = 10;
        let mut cy = dst.top;
        let mut row = 0;
        while cy < dst.bottom {
            let mut cx = dst.left;
            let mut col = 0;
            while cx < dst.right {
                if (row + col) % 2 == 1 {
                    let tile = RECT {
                        left: cx,
                        top: cy,
                        right: (cx + cell).min(dst.right),
                        bottom: (cy + cell).min(dst.bottom),
                    };
                    FillRect(mem_dc, &tile, dark);
                }
                cx += cell;
                col += 1;
            }
            cy += cell;
            row += 1;
        }
        let _ = DeleteObject(light);
        let _ = DeleteObject(dark);

        // Blit composited RGBA8 surface (respecting Channels panel solo/visibility) as top-down BGRA32 DIB
        if let Some(surf) = app.session.ensure_display_rgba8_for_tab(tab_idx) {
            let sw = surf.width() as i32;
            let sh = surf.height() as i32;
            let rgba = surf.bytes();
            let mut bgra = vec![0u8; rgba.len()];
            for (dst_px, src_px) in bgra.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
                let a = src_px[3] as u32;
                let inv = 255 - a;
                dst_px[0] = ((src_px[2] as u32 * a + 204 * inv) / 255) as u8;
                dst_px[1] = ((src_px[1] as u32 * a + 204 * inv) / 255) as u8;
                dst_px[2] = ((src_px[0] as u32 * a + 204 * inv) / 255) as u8;
                dst_px[3] = 255;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: sw,
                    biHeight: -sh, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            StretchDIBits(
                mem_dc,
                dst.left,
                dst.top,
                (dst.right - dst.left).max(1),
                (dst.bottom - dst.top).max(1),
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

        // Crisp 1px border around document canvas
        let border_br = CreateSolidBrush(COLORREF(0x00181818));
        FrameRect(mem_dc, &dst, border_br);
        let _ = DeleteObject(border_br);

        // 1. Committed selection marching ants (4px white base + animated 4px black dashes)
        let white_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00FFFFFF));
        let black_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00000000));
        if !ov.selection_contour_screen.is_empty() {
            let old_p = SelectObject(mem_dc, white_pen);
            for &(a, b) in &ov.selection_contour_screen {
                let _ = MoveToEx(mem_dc, a.x.round() as i32, a.y.round() as i32, None);
                let _ = LineTo(mem_dc, b.x.round() as i32, b.y.round() as i32);
            }
            SelectObject(mem_dc, black_pen);
            for &(a, b) in &ov.selection_contour_screen {
                let diag = (a.x + a.y + phase).rem_euclid(8.0);
                if diag < 4.0 {
                    let _ = MoveToEx(mem_dc, a.x.round() as i32, a.y.round() as i32, None);
                    let _ = LineTo(mem_dc, b.x.round() as i32, b.y.round() as i32);
                }
            }
            SelectObject(mem_dc, old_p);
        }

        // 2. Live marquee / lasso preview marching ants
        for (poly, closed) in &ov.live_ants_polylines {
            if poly.len() < 2 {
                continue;
            }
            let old_p = SelectObject(mem_dc, white_pen);
            for pair in poly.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let _ = MoveToEx(mem_dc, a.x.round() as i32, a.y.round() as i32, None);
                let _ = LineTo(mem_dc, b.x.round() as i32, b.y.round() as i32);
            }
            if *closed {
                let (a, b) = (poly[poly.len() - 1], poly[0]);
                let _ = MoveToEx(mem_dc, a.x.round() as i32, a.y.round() as i32, None);
                let _ = LineTo(mem_dc, b.x.round() as i32, b.y.round() as i32);
            }
            SelectObject(mem_dc, black_pen);
            for (i, pair) in poly.windows(2).enumerate() {
                if ((i as f32 + phase) as i32 / 2) % 2 == 0 {
                    let (a, b) = (pair[0], pair[1]);
                    let _ = MoveToEx(mem_dc, a.x.round() as i32, a.y.round() as i32, None);
                    let _ = LineTo(mem_dc, b.x.round() as i32, b.y.round() as i32);
                }
            }
            SelectObject(mem_dc, old_p);
        }

        // 3. Live zoom-scaled circular brush cursor + crosshair
        if let Some((center, radius)) = ov.brush_ring {
            let r = radius.max(2.0).round() as i32;
            let cx = center.x.round() as i32;
            let cy = center.y.round() as i32;
            let old_br = SelectObject(mem_dc, GetStockObject(HOLLOW_BRUSH));
            let old_p = SelectObject(mem_dc, black_pen);
            let _ = Ellipse(mem_dc, cx - r - 1, cy - r - 1, cx + r + 1, cy + r + 1);
            SelectObject(mem_dc, white_pen);
            let _ = Ellipse(mem_dc, cx - r, cy - r, cx + r, cy + r);
            let _ = MoveToEx(mem_dc, cx - 4, cy, None);
            let _ = LineTo(mem_dc, cx + 5, cy);
            let _ = MoveToEx(mem_dc, cx, cy - 4, None);
            let _ = LineTo(mem_dc, cx, cy + 5);
            SelectObject(mem_dc, old_p);
            SelectObject(mem_dc, old_br);
        }

        // 4. Live Crop Rule-of-Thirds overlay
        if let Some(cr) = ov.crop_rect_screen {
            let c_rc = RECT {
                left: cr.x.round() as i32,
                top: cr.y.round() as i32,
                right: (cr.x + cr.w).round() as i32,
                bottom: (cr.y + cr.h).round() as i32,
            };
            let w_br = CreateSolidBrush(COLORREF(0x00FFFFFF));
            FrameRect(mem_dc, &c_rc, w_br);
            let _ = DeleteObject(w_br);
            let old_p = SelectObject(mem_dc, white_pen);
            for k in 1..=2 {
                let fx = c_rc.left + ((c_rc.right - c_rc.left) * k) / 3;
                let fy = c_rc.top + ((c_rc.bottom - c_rc.top) * k) / 3;
                let _ = MoveToEx(mem_dc, fx, c_rc.top, None);
                let _ = LineTo(mem_dc, fx, c_rc.bottom);
                let _ = MoveToEx(mem_dc, c_rc.left, fy, None);
                let _ = LineTo(mem_dc, c_rc.right, fy);
            }
            SelectObject(mem_dc, old_p);
        }

        // 5. Free Transform (Ctrl+T) 8-handle Adobe Spectrum Blue bounding box + center pivot
        if let Some(quad) = ov.transform_quad_screen {
            let accent_pen = CreatePen(
                PS_SOLID,
                1,
                COLORREF(SpectrumDark::ACCENT.to_win32_colorref()),
            );
            let accent_br = CreateSolidBrush(COLORREF(SpectrumDark::ACCENT.to_win32_colorref()));
            let white_br = CreateSolidBrush(COLORREF(0x00FFFFFF));
            let old_p = SelectObject(mem_dc, accent_pen);
            let _ = MoveToEx(
                mem_dc,
                quad[0].x.round() as i32,
                quad[0].y.round() as i32,
                None,
            );
            for pt in &quad[1..] {
                let _ = LineTo(mem_dc, pt.x.round() as i32, pt.y.round() as i32);
            }
            let _ = LineTo(mem_dc, quad[0].x.round() as i32, quad[0].y.round() as i32);
            let mids = [
                Point2::new((quad[0].x + quad[1].x) * 0.5, (quad[0].y + quad[1].y) * 0.5),
                Point2::new((quad[1].x + quad[2].x) * 0.5, (quad[1].y + quad[2].y) * 0.5),
                Point2::new((quad[2].x + quad[3].x) * 0.5, (quad[2].y + quad[3].y) * 0.5),
                Point2::new((quad[3].x + quad[0].x) * 0.5, (quad[3].y + quad[0].y) * 0.5),
            ];
            for hp in quad.iter().chain(mids.iter()) {
                let hr = RECT {
                    left: hp.x.round() as i32 - 3,
                    top: hp.y.round() as i32 - 3,
                    right: hp.x.round() as i32 + 4,
                    bottom: hp.y.round() as i32 + 4,
                };
                FillRect(mem_dc, &hr, white_br);
                FrameRect(mem_dc, &hr, accent_br);
            }
            let cx = (quad[0].x + quad[2].x) * 0.5;
            let cy = (quad[0].y + quad[2].y) * 0.5;
            let old_br = SelectObject(mem_dc, GetStockObject(HOLLOW_BRUSH));
            let _ = Ellipse(
                mem_dc,
                cx.round() as i32 - 5,
                cy.round() as i32 - 5,
                cx.round() as i32 + 5,
                cy.round() as i32 + 5,
            );
            let _ = MoveToEx(mem_dc, cx.round() as i32 - 8, cy.round() as i32, None);
            let _ = LineTo(mem_dc, cx.round() as i32 + 9, cy.round() as i32);
            let _ = MoveToEx(mem_dc, cx.round() as i32, cy.round() as i32 - 8, None);
            let _ = LineTo(mem_dc, cx.round() as i32, cy.round() as i32 + 9);
            SelectObject(mem_dc, old_br);
            SelectObject(mem_dc, old_p);
            let _ = DeleteObject(accent_pen);
            let _ = DeleteObject(accent_br);
            let _ = DeleteObject(white_br);
        }

        // 6. Quick Mask (Q) ruby-red border & badge
        if ov.quick_mask_active {
            let ruby_br = CreateSolidBrush(COLORREF(0x003428E0));
            FrameRect(mem_dc, &dst, ruby_br);
            let mut qm_rc = RECT {
                left: dst.left + 8,
                top: dst.top + 8,
                right: dst.left + 126,
                bottom: dst.top + 28,
            };
            FillRect(mem_dc, &qm_rc, ruby_br);
            SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(mem_dc, COLORREF(0x00FFFFFF));
            let mut qtxt = utf16_slice("QUICK MASK (Q)");
            DrawTextW(
                mem_dc,
                &mut qtxt,
                &mut qm_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            let _ = DeleteObject(ruby_br);
        }

        // 7. Quick Compare (\) split divider + Before / After pills
        if let Some(split) = ov.quick_compare_split {
            let sx =
                dst.left + ((dst.right - dst.left) as f32 * split.clamp(0.05, 0.95)).round() as i32;
            let accent_pen = CreatePen(
                PS_SOLID,
                2,
                COLORREF(SpectrumDark::ACCENT.to_win32_colorref()),
            );
            let old_p = SelectObject(mem_dc, accent_pen);
            let _ = MoveToEx(mem_dc, sx, dst.top, None);
            let _ = LineTo(mem_dc, sx, dst.bottom);
            SelectObject(mem_dc, old_p);
            let _ = DeleteObject(accent_pen);
            let pill_br = CreateSolidBrush(COLORREF(0x00242220));
            SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(mem_dc, COLORREF(0x00FFFFFF));
            for (lbl, px) in [("Before", sx - 64), ("After", sx + 8)] {
                let mut pr = RECT {
                    left: px,
                    top: dst.top + 8,
                    right: px + 56,
                    bottom: dst.top + 26,
                };
                FillRect(mem_dc, &pr, pill_br);
                let mut u = utf16_slice(lbl);
                DrawTextW(
                    mem_dc,
                    &mut u,
                    &mut pr,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            let _ = DeleteObject(pill_br);
        }

        // 8. Color Sampler (#1..#4) crosshair pins
        for &(pt, idx) in &ov.color_samplers {
            let px = pt.x.round() as i32;
            let py = pt.y.round() as i32;
            let old_p = SelectObject(mem_dc, black_pen);
            let _ = MoveToEx(mem_dc, px - 6, py, None);
            let _ = LineTo(mem_dc, px + 7, py);
            let _ = MoveToEx(mem_dc, px, py - 6, None);
            let _ = LineTo(mem_dc, px, py + 7);
            SelectObject(mem_dc, white_pen);
            let _ = MoveToEx(mem_dc, px - 5, py, None);
            let _ = LineTo(mem_dc, px + 6, py);
            let _ = MoveToEx(mem_dc, px, py - 5, None);
            let _ = LineTo(mem_dc, px, py + 6);
            SelectObject(mem_dc, old_p);
            let mut nr = RECT {
                left: px + 5,
                top: py + 4,
                right: px + 24,
                bottom: py + 18,
            };
            SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(mem_dc, COLORREF(0x00FFFFFF));
            let mut u = utf16_slice(&format!("#{idx}"));
            DrawTextW(
                mem_dc,
                &mut u,
                &mut nr,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        // 9. Live Gradient / Ruler vector line
        if let Some((p0, p1)) = ov.vector_line {
            let old_p = SelectObject(mem_dc, white_pen);
            let _ = MoveToEx(mem_dc, p0.x.round() as i32, p0.y.round() as i32, None);
            let _ = LineTo(mem_dc, p1.x.round() as i32, p1.y.round() as i32);
            SelectObject(mem_dc, old_p);
        }

        // 10. Modifier badge (+ / - / x / Copy / Sample / Clone / Close / Constrain / Center / BG)
        if ov.cursor_badge != CursorBadge::None {
            if let Some(hp) = ov.cursor_pos {
                let txt = match ov.cursor_badge {
                    CursorBadge::Add => "+",
                    CursorBadge::Subtract => "-",
                    CursorBadge::Intersect => "x",
                    CursorBadge::Duplicate => "++",
                    CursorBadge::SampleColor => "o",
                    CursorBadge::CloneSource => "@",
                    CursorBadge::CloseLoop => "O",
                    CursorBadge::Constrain => "[]",
                    CursorBadge::Center => "()",
                    CursorBadge::Background => "BG",
                    CursorBadge::None => "",
                };
                if !txt.is_empty() {
                    let mut br = RECT {
                        left: (hp.x + 12.0) as i32,
                        top: (hp.y + 12.0) as i32,
                        right: (hp.x + 34.0) as i32,
                        bottom: (hp.y + 28.0) as i32,
                    };
                    let b_bg = CreateSolidBrush(COLORREF(0x00222222));
                    FillRect(mem_dc, &br, b_bg);
                    let _ = DeleteObject(b_bg);
                    SetBkMode(mem_dc, TRANSPARENT);
                    SetTextColor(mem_dc, COLORREF(0x00FFFFFF));
                    let mut u = utf16_slice(txt);
                    DrawTextW(
                        mem_dc,
                        &mut u,
                        &mut br,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
        }

        // 10b. Live Cyan Photoshop Guides (dragged from Rulers)
        if !ov.guides_screen.is_empty() {
            let cyan_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00FFE04A));
            let old_p = SelectObject(mem_dc, cyan_pen);
            for &(a, b) in &ov.guides_screen {
                let _ = MoveToEx(mem_dc, a.x.round() as i32, a.y.round() as i32, None);
                let _ = LineTo(mem_dc, b.x.round() as i32, b.y.round() as i32);
            }
            SelectObject(mem_dc, old_p);
            let _ = DeleteObject(cyan_pen);
        }

        // 10c. Live Ctrl+Alt+Drag Ruby Brush Size/Hardness HUD
        if let Some((center, radius, _hard)) = ov.brush_hud_drag {
            let r = radius.max(3.0).round() as i32;
            let cx = center.x.round() as i32;
            let cy = center.y.round() as i32;
            let ruby_pen = CreatePen(PS_SOLID, 2, COLORREF(0x003428E8));
            let old_br = SelectObject(mem_dc, GetStockObject(HOLLOW_BRUSH));
            let old_p = SelectObject(mem_dc, ruby_pen);
            let _ = Ellipse(mem_dc, cx - r, cy - r, cx + r, cy + r);
            SelectObject(mem_dc, old_p);
            SelectObject(mem_dc, old_br);
            let _ = DeleteObject(ruby_pen);
        }

        // 10d. Live Two-Tone Eyedropper Color Sampling Ring HUD
        if let Some((cp, new_rgb, prev_rgb)) = ov.eyedropper_ring {
            let cx = cp.x.round() as i32;
            let cy = cp.y.round() as i32;
            let top_br = CreateSolidBrush(COLORREF(
                (new_rgb[0] as u32) | ((new_rgb[1] as u32) << 8) | ((new_rgb[2] as u32) << 16),
            ));
            let bot_br = CreateSolidBrush(COLORREF(
                (prev_rgb[0] as u32) | ((prev_rgb[1] as u32) << 8) | ((prev_rgb[2] as u32) << 16),
            ));
            let top_rc = RECT {
                left: cx - 20,
                top: cy - 34,
                right: cx + 20,
                bottom: cy - 18,
            };
            let bot_rc = RECT {
                left: cx - 20,
                top: cy - 18,
                right: cx + 20,
                bottom: cy - 2,
            };
            FillRect(mem_dc, &top_rc, top_br);
            FillRect(mem_dc, &bot_rc, bot_br);
            let _ = DeleteObject(top_br);
            let _ = DeleteObject(bot_br);
        }

        // 10e. Live Rotate View Compass HUD
        if let Some((center, rot)) = ov.rotate_compass {
            let cx = center.x.round() as i32;
            let cy = center.y.round() as i32;
            let r = 36;
            let old_br = SelectObject(mem_dc, GetStockObject(HOLLOW_BRUSH));
            let old_p = SelectObject(mem_dc, white_pen);
            let _ = Ellipse(mem_dc, cx - r, cy - r, cx + r, cy + r);
            let red_pen = CreatePen(PS_SOLID, 2, COLORREF(0x003830F0));
            SelectObject(mem_dc, red_pen);
            let ang = rot - std::f32::consts::FRAC_PI_2;
            let nx = cx + (ang.cos() * 30.0).round() as i32;
            let ny = cy + (ang.sin() * 30.0).round() as i32;
            let _ = MoveToEx(mem_dc, cx, cy, None);
            let _ = LineTo(mem_dc, nx, ny);
            SelectObject(mem_dc, old_p);
            SelectObject(mem_dc, old_br);
            let _ = DeleteObject(red_pen);
        }

        // 10f. Live Pen Tool Bézier path + tangent handles
        if ov.pen_path_screen.len() >= 2 {
            let blue_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00FF9020));
            let old_p = SelectObject(mem_dc, blue_pen);
            let p0 = ov.pen_path_screen[0];
            let _ = MoveToEx(mem_dc, p0.x.round() as i32, p0.y.round() as i32, None);
            for pt in &ov.pen_path_screen[1..] {
                let _ = LineTo(mem_dc, pt.x.round() as i32, pt.y.round() as i32);
            }
            SelectObject(mem_dc, old_p);
            let _ = DeleteObject(blue_pen);
        }
        if !ov.pen_knots_screen.is_empty() {
            let blue_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00FF9020));
            let blue_br = CreateSolidBrush(COLORREF(0x00FF9020));
            let white_br = CreateSolidBrush(COLORREF(0x00FFFFFF));
            let old_p = SelectObject(mem_dc, blue_pen);
            for &(anchor, h_in, h_out, selected) in &ov.pen_knots_screen {
                let ax = anchor.x.round() as i32;
                let ay = anchor.y.round() as i32;
                for h in [h_in, h_out] {
                    let hx = h.x.round() as i32;
                    let hy = h.y.round() as i32;
                    if (hx - ax).abs() > 1 || (hy - ay).abs() > 1 {
                        let _ = MoveToEx(mem_dc, ax, ay, None);
                        let _ = LineTo(mem_dc, hx, hy);
                        let hr = RECT {
                            left: hx - 3,
                            top: hy - 3,
                            right: hx + 4,
                            bottom: hy + 4,
                        };
                        FillRect(mem_dc, &hr, blue_br);
                    }
                }
                let ar = RECT {
                    left: ax - 3,
                    top: ay - 3,
                    right: ax + 4,
                    bottom: ay + 4,
                };
                FillRect(mem_dc, &ar, if selected { blue_br } else { white_br });
                FrameRect(mem_dc, &ar, blue_br);
            }
            SelectObject(mem_dc, old_p);
            let _ = DeleteObject(blue_pen);
            let _ = DeleteObject(blue_br);
            let _ = DeleteObject(white_br);
        }

        // 10g. Live On-Canvas Type Editing Caret
        if let Some((a, b)) = ov.text_caret_screen {
            let old_p = SelectObject(mem_dc, black_pen);
            let _ = MoveToEx(mem_dc, a.x.round() as i32, a.y.round() as i32, None);
            let _ = LineTo(mem_dc, b.x.round() as i32, b.y.round() as i32);
            SelectObject(mem_dc, white_pen);
            let _ = MoveToEx(mem_dc, a.x.round() as i32 + 1, a.y.round() as i32, None);
            let _ = LineTo(mem_dc, b.x.round() as i32 + 1, b.y.round() as i32);
            SelectObject(mem_dc, old_p);
        }

        // 10h. Live Blur Gallery Focal Pin Gizmo
        if let Some((pin, outer_r, inner_r)) = ov.blur_pin_screen {
            let cx = pin.x.round() as i32;
            let cy = pin.y.round() as i32;
            let or = outer_r.round() as i32;
            let ir = inner_r.round() as i32;
            let old_br = SelectObject(mem_dc, GetStockObject(HOLLOW_BRUSH));
            let old_p = SelectObject(mem_dc, white_pen);
            let _ = Ellipse(mem_dc, cx - or, cy - or, cx + or, cy + or);
            let _ = Ellipse(mem_dc, cx - ir, cy - ir, cx + ir, cy + ir);
            let _ = Ellipse(mem_dc, cx - 5, cy - 5, cx + 5, cy + 5);
            SelectObject(mem_dc, old_p);
            SelectObject(mem_dc, old_br);
        }

        // 11. Live Adobe floating HUD readout pill (W/H, D/A, dX/dY, Zoom%)
        if let Some((pt, ref text)) = ov.hud_pill {
            let pw = ((text.len() as i32) * 7 + 16).max(60);
            let mut pr = RECT {
                left: (pt.x + 16.0).round() as i32,
                top: (pt.y + 18.0).round() as i32,
                right: (pt.x + 16.0).round() as i32 + pw,
                bottom: (pt.y + 38.0).round() as i32,
            };
            let hud_bg = CreateSolidBrush(COLORREF(0x0022201E));
            let hud_border = CreateSolidBrush(COLORREF(0x00525252));
            FillRect(mem_dc, &pr, hud_bg);
            FrameRect(mem_dc, &pr, hud_border);
            SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(mem_dc, COLORREF(0x00F4F4F4));
            let mut u = utf16_slice(text);
            DrawTextW(
                mem_dc,
                &mut u,
                &mut pr,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            let _ = DeleteObject(hud_bg);
            let _ = DeleteObject(hud_border);
        }

        // 12. Photoshop Pixel Rulers (Ctrl+R) along top & left 18px edges + blue tracker hairlines
        if ov.show_rulers {
            let rsz = 18;
            let r_bg = CreateSolidBrush(COLORREF(SpectrumDark::CHROME.to_win32_colorref()));
            let r_line = CreateSolidBrush(COLORREF(SpectrumDark::LINE.to_win32_colorref()));
            let top_rc = RECT {
                left: rsz,
                top: 0,
                right: w,
                bottom: rsz,
            };
            let left_rc = RECT {
                left: 0,
                top: rsz,
                right: rsz,
                bottom: h,
            };
            let corner_rc = RECT {
                left: 0,
                top: 0,
                right: rsz,
                bottom: rsz,
            };
            FillRect(mem_dc, &top_rc, r_bg);
            FillRect(mem_dc, &left_rc, r_bg);
            FillRect(mem_dc, &corner_rc, r_bg);
            FrameRect(mem_dc, &corner_rc, r_line);
            let tick_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00999999));
            let old_p = SelectObject(mem_dc, tick_pen);
            let zoom = ov.zoom.max(0.05);
            let step = if zoom >= 2.0 {
                25.0
            } else if zoom >= 0.8 {
                50.0
            } else if zoom >= 0.35 {
                100.0
            } else {
                250.0
            };
            let min_doc_x = (((rsz as f32) - rx) / zoom / step).floor() as i32;
            let max_doc_x = (((w as f32) - rx) / zoom / step).ceil() as i32;
            for k in min_doc_x..=max_doc_x {
                let sx = (rx + (k as f32) * step * zoom).round() as i32;
                if sx >= rsz && sx <= w {
                    let _ = MoveToEx(mem_dc, sx, rsz - 7, None);
                    let _ = LineTo(mem_dc, sx, rsz);
                }
            }
            let min_doc_y = (((rsz as f32) - ry) / zoom / step).floor() as i32;
            let max_doc_y = (((h as f32) - ry) / zoom / step).ceil() as i32;
            for k in min_doc_y..=max_doc_y {
                let sy = (ry + (k as f32) * step * zoom).round() as i32;
                if sy >= rsz && sy <= h {
                    let _ = MoveToEx(mem_dc, rsz - 7, sy, None);
                    let _ = LineTo(mem_dc, rsz, sy);
                }
            }
            if let Some(cp) = ov.cursor_pos {
                let acc_pen = CreatePen(
                    PS_SOLID,
                    1,
                    COLORREF(SpectrumDark::ACCENT.to_win32_colorref()),
                );
                SelectObject(mem_dc, acc_pen);
                let cx = cp.x.round() as i32;
                let cy = cp.y.round() as i32;
                if cx >= rsz && cx <= w {
                    let _ = MoveToEx(mem_dc, cx, 0, None);
                    let _ = LineTo(mem_dc, cx, rsz);
                }
                if cy >= rsz && cy <= h {
                    let _ = MoveToEx(mem_dc, 0, cy, None);
                    let _ = LineTo(mem_dc, rsz, cy);
                }
                SelectObject(mem_dc, tick_pen);
                let _ = DeleteObject(acc_pen);
            }
            SelectObject(mem_dc, old_p);
            let _ = DeleteObject(tick_pen);
            let _ = DeleteObject(r_bg);
            let _ = DeleteObject(r_line);
        }

        let _ = DeleteObject(white_pen);
        let _ = DeleteObject(black_pen);
    });

    let _ = BitBlt(screen_hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    let _ = DeleteObject(mem_bmp);
    let _ = DeleteDC(mem_dc);
}

#[allow(dead_code)]
fn _unused_pcwstr(_: PCWSTR, _: POINT) {}
