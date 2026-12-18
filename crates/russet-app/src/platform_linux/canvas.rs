//! Native Linux GTK4 `DrawingArea` canvas widget (`platform_linux::canvas`).
//!
//! 100% Adobe Photoshop 27.2 feel on both Wayland and X11:
//! - Instant hover cursor switching (`gdk::Cursor::from_name`) via `EventControllerMotion`
//! - First click immediately executes the active tool (zero focus-eating)
//! - Crisp Cairo ARGB32 compositing + transparency checkerboard
//! - Animated 4px black-and-white Photoshop marching ants on pixel 1 of drag and committed selections
//! - Live zoom-scaled circular brush cursor + center crosshair + Crop Rule-of-Thirds + Gradient line
//! - Native Wayland/X11 multitouch trackpad pinch (`GestureZoom`) + smooth 2-finger pan (`EventControllerScroll`)

use std::cell::Cell;
use std::rc::Rc;

use gtk4::cairo;
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    DrawingArea, EventControllerKey, EventControllerMotion, EventControllerScroll,
    EventControllerScrollFlags, GestureClick, GestureZoom,
};

use russet_ui_core::{
    CursorBadge, CursorKind, KeyCode, Modifiers, Point2, PointerButton, ScreenMode, SpectrumDark,
    Vec2,
};

use super::with_linux_app;

fn gdk_mods(state: gdk::ModifierType, space_held: bool) -> Modifiers {
    Modifiers {
        cmd: state.contains(gdk::ModifierType::CONTROL_MASK),
        shift: state.contains(gdk::ModifierType::SHIFT_MASK),
        alt: state.contains(gdk::ModifierType::ALT_MASK),
        ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
        space: space_held,
        caps_lock: state.contains(gdk::ModifierType::LOCK_MASK),
    }
}

fn map_gdk_key(key: gdk::Key) -> Option<KeyCode> {
    use gdk::Key;
    match key {
        Key::Return | Key::KP_Enter => Some(KeyCode::Enter),
        Key::Escape => Some(KeyCode::Escape),
        Key::Tab | Key::ISO_Left_Tab => Some(KeyCode::Tab),
        Key::space => Some(KeyCode::Space),
        Key::BackSpace => Some(KeyCode::Backspace),
        Key::Delete => Some(KeyCode::Delete),
        Key::Left => Some(KeyCode::ArrowLeft),
        Key::Right => Some(KeyCode::ArrowRight),
        Key::Up => Some(KeyCode::ArrowUp),
        Key::Down => Some(KeyCode::ArrowDown),
        Key::bracketleft | Key::braceleft => Some(KeyCode::OpenBracket),
        Key::bracketright | Key::braceright => Some(KeyCode::CloseBracket),
        Key::plus | Key::equal | Key::KP_Add => Some(KeyCode::Plus),
        Key::minus | Key::underscore | Key::KP_Subtract => Some(KeyCode::Minus),
        Key::semicolon | Key::colon => Some(KeyCode::Semicolon),
        Key::apostrophe | Key::quotedbl => Some(KeyCode::Quote),
        other => other
            .to_unicode()
            .map(|ch| KeyCode::Char(ch.to_ascii_lowercase())),
    }
}

fn build_gtk_gunsight_cursor() -> gdk::Cursor {
    let sz: i32 = 25;
    let c: i32 = 12;
    let mut data = vec![0u8; (sz * sz * 4) as usize];
    let mut put = |x: i32, y: i32, r: u8, g: u8, b: u8, a: u8| {
        if x >= 0 && y >= 0 && x < sz && y < sz {
            let i = ((y * sz + x) * 4) as usize;
            data[i] = r;
            data[i + 1] = g;
            data[i + 2] = b;
            data[i + 3] = a;
        }
    };
    // Black outer halo for N/S/E/W open-center arms + center pip
    for d in 3..=10 {
        for off in -1..=1 {
            put(c + off, c - d, 0, 0, 0, 235);
            put(c + off, c + d, 0, 0, 0, 235);
            put(c - d, c + off, 0, 0, 0, 235);
            put(c + d, c + off, 0, 0, 0, 235);
        }
    }
    for oy in -1..=1 {
        for ox in -1..=1 {
            put(c + ox, c + oy, 0, 0, 0, 235);
        }
    }
    // Crisp white inner arms + 1px center dot
    for d in 4..=9 {
        put(c, c - d, 255, 255, 255, 255);
        put(c, c + d, 255, 255, 255, 255);
        put(c - d, c, 255, 255, 255, 255);
        put(c + d, c, 255, 255, 255, 255);
    }
    put(c, c, 255, 255, 255, 255);
    let bytes = gtk4::glib::Bytes::from_owned(data);
    let tex = gdk::MemoryTexture::new(
        sz,
        sz,
        gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        (sz * 4) as usize,
    );
    gdk::Cursor::from_texture(&tex, c, c, None)
}

pub fn apply_gtk_cursor(area: &DrawingArea, kind: CursorKind) {
    if kind == CursorKind::Crosshair {
        let cur = build_gtk_gunsight_cursor();
        area.set_cursor(Some(&cur));
        return;
    }
    let name = match kind {
        CursorKind::Crosshair
        | CursorKind::Eyedropper
        | CursorKind::EyedropperBg
        | CursorKind::ColorSampler
        | CursorKind::CloneTarget
        | CursorKind::Lasso
        | CursorKind::PolygonLasso
        | CursorKind::PolygonLassoClose
        | CursorKind::MagicWand
        | CursorKind::QuickSelectPlus
        | CursorKind::QuickSelectMinus
        | CursorKind::Crop
        | CursorKind::Ruler
        | CursorKind::PaintBucket
        | CursorKind::Pen => "crosshair",
        CursorKind::ZoomIn => "zoom-in",
        CursorKind::ZoomOut => "zoom-out",
        CursorKind::OpenHand => "grab",
        CursorKind::ClosedHand => "grabbing",
        CursorKind::Text => "text",
        CursorKind::ResizeEW => "ew-resize",
        CursorKind::ResizeNS => "ns-resize",
        CursorKind::ResizeNWSE => "nwse-resize",
        CursorKind::ResizeNESW => "nesw-resize",
        CursorKind::Move | CursorKind::SelectionMove | CursorKind::SelectionCutMove => "move",
        CursorKind::MoveDuplicate => "copy",
        CursorKind::Default | CursorKind::Rotate | CursorKind::CropRotate => "default",
    };
    area.set_cursor(gdk::Cursor::from_name(name, None).as_ref());
}

/// Builds a native GTK4 `DrawingArea` canvas wired into `RussetSession`.
/// `tab_uid == 0` displays the active docked tab; non-zero displays a floating `DocTab`.
pub fn build_canvas_widget(tab_uid: u64) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_hexpand(true);
    area.set_vexpand(true);
    area.set_focusable(true);
    area.set_can_focus(true);

    // Paint callback
    area.set_draw_func(move |_area, cr, width, height| {
        draw_canvas(cr, width as f64, height as f64, tab_uid);
    });

    // Hover & drag motion
    let motion = EventControllerMotion::new();
    let area_m = area.clone();
    motion.connect_motion(move |ctrl, x, y| {
        let vp = Vec2::new(area_m.width().max(1) as f32, area_m.height().max(1) as f32);
        let st = ctrl.current_event_state();
        with_linux_app(|app| {
            let mods = gdk_mods(st, app.space_held);
            if let Some(tab_idx) = app.resolve_tab_index(tab_uid) {
                let hints =
                    app.session
                        .on_pointer_move(tab_idx, Point2::new(x as f32, y as f32), vp, mods);
                let ov = app.session.overlay_frame(tab_idx, vp);
                apply_gtk_cursor(&area_m, ov.cursor);
                app.apply_hints(hints);
            }
        });
    });
    let area_l = area.clone();
    motion.connect_leave(move |_| {
        apply_gtk_cursor(&area_l, CursorKind::Default);
    });
    area.add_controller(motion);

    // Mouse clicks (button 0 = all buttons: left, middle, right)
    let click = GestureClick::new();
    click.set_button(0);
    let area_p = area.clone();
    click.connect_pressed(move |g, n_press, x, y| {
        area_p.grab_focus();
        let vp = Vec2::new(area_p.width().max(1) as f32, area_p.height().max(1) as f32);
        let button_num = g.current_button();
        if button_num == 3 {
            with_linux_app(|app| {
                if let Some(tab_idx) = app.resolve_tab_index(tab_uid) {
                    app.session.active_tab = tab_idx;
                    app.show_canvas_context_menu(&area_p, Point2::new(x as f32, y as f32));
                }
            });
            return;
        }
        let btn = match button_num {
            1 => PointerButton::Primary,
            2 => PointerButton::Middle,
            _ => PointerButton::Secondary,
        };
        let clicks = n_press.clamp(1, 255) as u8;
        let st = g.current_event_state();
        with_linux_app(|app| {
            let mods = gdk_mods(st, app.space_held);
            let tab_idx = app.resolve_tab_index(tab_uid).unwrap_or(usize::MAX);
            let (outcome, hints) = app.session.on_pointer_down_clicks(
                tab_idx,
                Point2::new(x as f32, y as f32),
                vp,
                btn,
                mods,
                clicks,
            );
            app.handle_command_outcome(outcome, hints);
        });
    });
    let area_r = area.clone();
    click.connect_released(move |g, _n_press, x, y| {
        let vp = Vec2::new(area_r.width().max(1) as f32, area_r.height().max(1) as f32);
        let st = g.current_event_state();
        with_linux_app(|app| {
            let mods = gdk_mods(st, app.space_held);
            if let Some(tab_idx) = app.resolve_tab_index(tab_uid) {
                let hints =
                    app.session
                        .on_pointer_up(tab_idx, Point2::new(x as f32, y as f32), vp, mods);
                app.apply_hints(hints);
            }
        });
    });
    area.add_controller(click);

    // 2-finger trackpad scroll / mouse wheel
    let scroll = EventControllerScroll::new(EventControllerScrollFlags::BOTH_AXES);
    let area_s = area.clone();
    scroll.connect_scroll(move |ctrl, dx, dy| {
        let vp = Vec2::new(area_s.width().max(1) as f32, area_s.height().max(1) as f32);
        let st = ctrl.current_event_state();
        with_linux_app(|app| {
            let mods = gdk_mods(st, app.space_held);
            if let Some(tab_idx) = app.resolve_tab_index(tab_uid) {
                let hints = app.session.on_scroll(
                    tab_idx,
                    Vec2::new((-dx * 24.0) as f32, (-dy * 24.0) as f32),
                    Point2::new(vp.x * 0.5, vp.y * 0.5),
                    vp,
                    mods,
                    true,
                );
                app.apply_hints(hints);
            }
        });
        gtk4::glib::Propagation::Stop
    });
    area.add_controller(scroll);

    // Native Wayland / X11 trackpad pinch-to-zoom
    let zoom = GestureZoom::new();
    let prev_scale = Rc::new(Cell::new(1.0_f64));
    let ps_b = prev_scale.clone();
    zoom.connect_begin(move |_, _| {
        ps_b.set(1.0);
    });
    let area_z = area.clone();
    zoom.connect_scale_changed(move |g, scale| {
        let prev = prev_scale.get().max(0.01);
        let factor = (scale / prev) as f32;
        prev_scale.set(scale);
        let vp = Vec2::new(area_z.width().max(1) as f32, area_z.height().max(1) as f32);
        let center = g
            .bounding_box_center()
            .map(|(cx, cy)| Point2::new(cx as f32, cy as f32))
            .unwrap_or_else(|| Point2::new(vp.x * 0.5, vp.y * 0.5));
        with_linux_app(|app| {
            if let Some(tab_idx) = app.resolve_tab_index(tab_uid) {
                let hints = app.session.on_pinch(tab_idx, factor, center, vp);
                app.apply_hints(hints);
            }
        });
    });
    area.add_controller(zoom);

    // Keyboard & Photoshop modifier keys
    let key_ctrl = EventControllerKey::new();
    let area_k = area.clone();
    key_ctrl.connect_key_pressed(move |_, key, _code, state| {
        let vp = Vec2::new(area_k.width().max(1) as f32, area_k.height().max(1) as f32);
        if key == gdk::Key::space {
            with_linux_app(|app| {
                app.space_held = true;
                let mods = gdk_mods(state, true);
                let hints = app.session.on_modifiers_changed(mods);
                app.apply_hints(hints);
            });
            return gtk4::glib::Propagation::Stop;
        }
        if let Some(kc) = map_gdk_key(key) {
            with_linux_app(|app| {
                let mods = gdk_mods(state, app.space_held);
                let (outcome, hints) = app.session.on_key_down(kc, mods, vp);
                app.handle_command_outcome(outcome, hints);
            });
            return gtk4::glib::Propagation::Stop;
        }
        gtk4::glib::Propagation::Proceed
    });
    key_ctrl.connect_key_released(move |_, key, _code, state| {
        if key == gdk::Key::space {
            with_linux_app(|app| {
                app.space_held = false;
                let mods = gdk_mods(state, false);
                let hints = app.session.on_modifiers_changed(mods);
                app.apply_hints(hints);
            });
        }
    });
    area.add_controller(key_ctrl);

    area
}

fn draw_canvas(cr: &cairo::Context, width: f64, height: f64, tab_uid: u64) {
    let vp = Vec2::new(width.max(1.0) as f32, height.max(1.0) as f32);

    let bg = with_linux_app(|app| {
        if app.session.screen_mode == ScreenMode::FullScreen {
            (0.0, 0.0, 0.0)
        } else {
            let (r, g, b, _) = SpectrumDark::CANVAS_BG.to_f64_rgba();
            (r, g, b)
        }
    })
    .unwrap_or((0.157, 0.157, 0.157));

    cr.set_source_rgb(bg.0, bg.1, bg.2);
    let _ = cr.paint();

    with_linux_app(|app| {
        let Some(tab_idx) = app.resolve_tab_index(tab_uid) else {
            cr.set_source_rgb(0.88, 0.90, 0.92);
            cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
            cr.set_font_size(24.0);
            cr.move_to(width * 0.5 - 42.0, height * 0.46);
            let _ = cr.show_text("Russet");
            cr.set_source_rgb(0.62, 0.65, 0.70);
            cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
            cr.set_font_size(12.5);
            cr.move_to(width * 0.5 - 190.0, height * 0.46 + 26.0);
            let _ = cr.show_text("Ctrl+N New Document  |  Ctrl+O Open Image / PSD / PSB");
            return;
        };

        let ov = app.session.overlay_frame(tab_idx, vp);
        let phase = app.ants_phase();
        let rx = (ov.canvas_center.x - ov.canvas_size.x * 0.5) as f64;
        let ry = (ov.canvas_center.y - ov.canvas_size.y * 0.5) as f64;
        let rw = ov.canvas_size.x.max(1.0) as f64;
        let rh = ov.canvas_size.y.max(1.0) as f64;

        // Checkerboard background
        let _ = cr.save();
        cr.rectangle(rx, ry, rw, rh);
        cr.clip();
        cr.set_source_rgb(0.80, 0.80, 0.80);
        let _ = cr.paint();
        cr.set_source_rgb(0.60, 0.60, 0.60);
        let tile = 10.0;
        let mut cy = ry;
        let mut row = 0;
        while cy < ry + rh {
            let mut cx = rx;
            let mut col = 0;
            while cx < rx + rw {
                if (row + col) % 2 == 1 {
                    cr.rectangle(cx, cy, tile, tile);
                }
                cx += tile;
                col += 1;
            }
            cy += tile;
            row += 1;
        }
        let _ = cr.fill();

        // Blit composited RGBA8 surface (respecting Channels panel solo/visibility) via Cairo ARGB32
        if let Some(surf) = app.session.ensure_display_rgba8_for_tab(tab_idx) {
            let sw = surf.width() as i32;
            let sh = surf.height() as i32;
            let rgba = surf.bytes();
            let mut bgra = vec![0u8; rgba.len()];
            for (dst, src) in bgra.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
                let a = src[3] as u32;
                dst[0] = ((src[2] as u32 * a) / 255) as u8;
                dst[1] = ((src[1] as u32 * a) / 255) as u8;
                dst[2] = ((src[0] as u32 * a) / 255) as u8;
                dst[3] = src[3];
            }
            if let Ok(img) =
                cairo::ImageSurface::create_for_data(bgra, cairo::Format::ARgb32, sw, sh, sw * 4)
            {
                let _ = cr.save();
                cr.translate(rx, ry);
                cr.scale(rw / (sw.max(1) as f64), rh / (sh.max(1) as f64));
                let _ = cr.set_source_surface(&img, 0.0, 0.0);
                let _ = cr.paint();
                let _ = cr.restore();
            }
        }
        let _ = cr.restore();

        // Crisp 1px canvas frame
        cr.set_source_rgb(0.10, 0.10, 0.10);
        cr.set_line_width(1.0);
        cr.rectangle(rx + 0.5, ry + 0.5, rw - 1.0, rh - 1.0);
        let _ = cr.stroke();

        // 1. Committed selection marching ants (4px white base + 4px animated black dashes)
        if !ov.selection_contour_screen.is_empty() {
            cr.set_line_width(1.0);
            cr.set_source_rgb(1.0, 1.0, 1.0);
            for &(a, b) in &ov.selection_contour_screen {
                cr.move_to(a.x as f64, a.y as f64);
                cr.line_to(b.x as f64, b.y as f64);
            }
            let _ = cr.stroke();

            cr.set_source_rgb(0.0, 0.0, 0.0);
            for &(a, b) in &ov.selection_contour_screen {
                let diag = (a.x as f64 + a.y as f64 + phase).rem_euclid(8.0);
                if diag < 4.0 {
                    cr.move_to(a.x as f64, a.y as f64);
                    cr.line_to(b.x as f64, b.y as f64);
                }
            }
            let _ = cr.stroke();
        }

        // 2. Live marquee / lasso preview marching ants
        for (poly, closed) in &ov.live_ants_polylines {
            if poly.len() < 2 {
                continue;
            }
            cr.set_line_width(1.0);
            cr.set_dash(&[], 0.0);
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.move_to(poly[0].x as f64, poly[0].y as f64);
            for p in &poly[1..] {
                cr.line_to(p.x as f64, p.y as f64);
            }
            if *closed {
                cr.close_path();
            }
            let _ = cr.stroke();

            cr.set_dash(&[4.0, 4.0], phase);
            cr.set_source_rgb(0.0, 0.0, 0.0);
            cr.move_to(poly[0].x as f64, poly[0].y as f64);
            for p in &poly[1..] {
                cr.line_to(p.x as f64, p.y as f64);
            }
            if *closed {
                cr.close_path();
            }
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
        }

        // 3. Live Crop Rule-of-Thirds overlay
        if let Some(cr_rect) = ov.crop_rect_screen {
            let cx = cr_rect.x as f64;
            let cy = cr_rect.y as f64;
            let cw = cr_rect.w as f64;
            let ch = cr_rect.h as f64;
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
            cr.set_line_width(1.5);
            cr.rectangle(cx, cy, cw, ch);
            let _ = cr.stroke();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.45);
            cr.set_line_width(1.0);
            for i in 1..=2 {
                let f = i as f64 / 3.0;
                cr.move_to(cx + cw * f, cy);
                cr.line_to(cx + cw * f, cy + ch);
                cr.move_to(cx, cy + ch * f);
                cr.line_to(cx + cw, cy + ch * f);
            }
            let _ = cr.stroke();
        }

        // 4. Live Gradient / Ruler vector line
        if let Some((p0, p1)) = ov.vector_line {
            cr.set_source_rgb(0.0, 0.0, 0.0);
            cr.set_line_width(3.0);
            cr.move_to(p0.x as f64, p0.y as f64);
            cr.line_to(p1.x as f64, p1.y as f64);
            let _ = cr.stroke();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.5);
            cr.move_to(p0.x as f64, p0.y as f64);
            cr.line_to(p1.x as f64, p1.y as f64);
            let _ = cr.stroke();
        }

        // 5. Live zoom-scaled circular brush ring + crosshair
        if let Some((center, radius)) = ov.brush_ring {
            let r = (radius as f64).max(2.0);
            let cx = center.x as f64;
            let cy = center.y as f64;
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.85);
            cr.set_line_width(2.0);
            cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
            cr.set_line_width(1.0);
            cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            cr.move_to(cx - 4.0, cy);
            cr.line_to(cx + 4.0, cy);
            cr.move_to(cx, cy - 4.0);
            cr.line_to(cx, cy + 4.0);
            let _ = cr.stroke();
        }

        // 6. Free Transform (Ctrl+T) 8-handle Adobe Spectrum Blue bounding box + center pivot
        if let Some(quad) = ov.transform_quad_screen {
            cr.set_source_rgba(0.15, 0.50, 0.92, 0.96);
            cr.set_line_width(1.3);
            cr.move_to(quad[0].x as f64, quad[0].y as f64);
            for pt in &quad[1..] {
                cr.line_to(pt.x as f64, pt.y as f64);
            }
            cr.close_path();
            let _ = cr.stroke();
            let mids = [
                Point2::new((quad[0].x + quad[1].x) * 0.5, (quad[0].y + quad[1].y) * 0.5),
                Point2::new((quad[1].x + quad[2].x) * 0.5, (quad[1].y + quad[2].y) * 0.5),
                Point2::new((quad[2].x + quad[3].x) * 0.5, (quad[2].y + quad[3].y) * 0.5),
                Point2::new((quad[3].x + quad[0].x) * 0.5, (quad[3].y + quad[0].y) * 0.5),
            ];
            for hp in quad.iter().chain(mids.iter()) {
                cr.rectangle(hp.x as f64 - 3.5, hp.y as f64 - 3.5, 7.0, 7.0);
                cr.set_source_rgb(1.0, 1.0, 1.0);
                let _ = cr.fill_preserve();
                cr.set_source_rgb(0.15, 0.50, 0.92);
                cr.set_line_width(1.1);
                let _ = cr.stroke();
            }
            let cx = ((quad[0].x + quad[2].x) * 0.5) as f64;
            let cy = ((quad[0].y + quad[2].y) * 0.5) as f64;
            cr.set_source_rgb(0.15, 0.50, 0.92);
            cr.arc(cx, cy, 5.0, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            cr.move_to(cx - 8.0, cy);
            cr.line_to(cx + 8.0, cy);
            cr.move_to(cx, cy - 8.0);
            cr.line_to(cx, cy + 8.0);
            let _ = cr.stroke();
        }

        // 7. Quick Mask (Q) ruby-red overlay tint + badge
        if ov.quick_mask_active {
            cr.set_source_rgba(0.88, 0.14, 0.22, 0.22);
            cr.rectangle(rx, ry, rw, rh);
            let _ = cr.fill();
            cr.set_source_rgba(0.88, 0.14, 0.22, 0.92);
            cr.rectangle(rx + 8.0, ry + 8.0, 118.0, 20.0);
            let _ = cr.fill();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_font_size(11.0);
            cr.move_to(rx + 15.0, ry + 22.0);
            let _ = cr.show_text("QUICK MASK (Q)");
        }

        // 8. Quick Compare (\) split divider + Before / After pills
        if let Some(split) = ov.quick_compare_split {
            let sx = rx + rw * split.clamp(0.05, 0.95) as f64;
            cr.set_source_rgb(0.15, 0.50, 0.92);
            cr.set_line_width(2.0);
            cr.move_to(sx, ry);
            cr.line_to(sx, ry + rh);
            let _ = cr.stroke();
            for (lbl, bx) in [("Before", sx - 64.0), ("After", sx + 8.0)] {
                cr.set_source_rgba(0.10, 0.11, 0.13, 0.88);
                cr.rectangle(bx, ry + 8.0, 56.0, 18.0);
                let _ = cr.fill();
                cr.set_source_rgb(1.0, 1.0, 1.0);
                cr.set_font_size(11.0);
                cr.move_to(bx + 10.0, ry + 21.0);
                let _ = cr.show_text(lbl);
            }
        }

        // 9. Color Sampler (#1..#4) numbered crosshair pins
        for &(pt, idx) in &ov.color_samplers {
            let px = pt.x as f64;
            let py = pt.y as f64;
            cr.set_source_rgb(0.0, 0.0, 0.0);
            cr.set_line_width(2.5);
            cr.move_to(px - 6.0, py);
            cr.line_to(px + 6.0, py);
            cr.move_to(px, py - 6.0);
            cr.line_to(px, py + 6.0);
            let _ = cr.stroke();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.1);
            cr.move_to(px - 5.0, py);
            cr.line_to(px + 5.0, py);
            cr.move_to(px, py - 5.0);
            cr.line_to(px, py + 5.0);
            let _ = cr.stroke();
            cr.set_font_size(10.5);
            cr.move_to(px + 6.0, py + 12.0);
            let _ = cr.show_text(&format!("#{idx}"));
        }

        // 10. Modifier badge (+ / - / x / Copy / Sample / Clone / Close / Constrain / Center / BG)
        if ov.cursor_badge != CursorBadge::None {
            if let Some(hp) = ov.cursor_pos {
                let sym = match ov.cursor_badge {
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
                if !sym.is_empty() {
                    let bx = hp.x as f64 + 12.0;
                    let by = hp.y as f64 + 12.0;
                    let bw = if sym.len() > 1 { 24.0 } else { 18.0 };
                    cr.set_source_rgba(0.12, 0.13, 0.15, 0.92);
                    cr.rectangle(bx, by, bw, 16.0);
                    let _ = cr.fill();
                    cr.set_source_rgb(1.0, 1.0, 1.0);
                    cr.set_font_size(10.5);
                    cr.move_to(bx + 4.0, by + 12.0);
                    let _ = cr.show_text(sym);
                }
            }
        }

        // 10b. Live Cyan Photoshop Guides (dragged from Rulers)
        if !ov.guides_screen.is_empty() {
            cr.set_source_rgba(0.29, 0.88, 1.0, 0.92);
            cr.set_line_width(1.0);
            for &(a, b) in &ov.guides_screen {
                cr.move_to(a.x as f64, a.y as f64);
                cr.line_to(b.x as f64, b.y as f64);
            }
            let _ = cr.stroke();
        }

        // 10c. Live Ctrl+Alt+Drag Ruby Brush Size/Hardness HUD
        if let Some((center, radius, hardness)) = ov.brush_hud_drag {
            let r = (radius as f64).max(3.0);
            let alpha = 0.25 + 0.50 * (hardness as f64);
            cr.set_source_rgba(0.92, 0.14, 0.20, alpha);
            cr.arc(
                center.x as f64,
                center.y as f64,
                r,
                0.0,
                std::f64::consts::TAU,
            );
            let _ = cr.fill_preserve();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.2);
            let _ = cr.stroke();
        }

        // 10d. Live Two-Tone Eyedropper Color Sampling Ring HUD
        if let Some((cp, new_rgb, prev_rgb)) = ov.eyedropper_ring {
            let cx = cp.x as f64;
            let cy = cp.y as f64;
            let r = 34.0;
            cr.set_source_rgba(0.50, 0.50, 0.50, 0.95);
            cr.set_line_width(10.0);
            cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            cr.set_line_width(7.5);
            cr.set_source_rgb(
                new_rgb[0] as f64 / 255.0,
                new_rgb[1] as f64 / 255.0,
                new_rgb[2] as f64 / 255.0,
            );
            cr.arc(cx, cy, r, std::f64::consts::PI, std::f64::consts::TAU);
            let _ = cr.stroke();
            cr.set_source_rgb(
                prev_rgb[0] as f64 / 255.0,
                prev_rgb[1] as f64 / 255.0,
                prev_rgb[2] as f64 / 255.0,
            );
            cr.arc(cx, cy, r, 0.0, std::f64::consts::PI);
            let _ = cr.stroke();
        }

        // 10e. Live Rotate View Compass HUD
        if let Some((center, rot)) = ov.rotate_compass {
            let cx = center.x as f64;
            let cy = center.y as f64;
            let r = 38.0;
            cr.set_source_rgba(0.10, 0.11, 0.13, 0.78);
            cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.5);
            let _ = cr.stroke();
            let ang = rot as f64 - std::f64::consts::FRAC_PI_2;
            cr.set_source_rgb(0.95, 0.22, 0.25);
            cr.set_line_width(2.5);
            cr.move_to(cx, cy);
            cr.line_to(cx + ang.cos() * (r - 6.0), cy + ang.sin() * (r - 6.0));
            let _ = cr.stroke();
        }

        // 10f. Live Pen Tool Bézier path + tangent handles
        if ov.pen_path_screen.len() >= 2 {
            cr.set_source_rgba(0.15, 0.56, 1.0, 0.95);
            cr.set_line_width(1.5);
            let p0 = ov.pen_path_screen[0];
            cr.move_to(p0.x as f64, p0.y as f64);
            for pt in &ov.pen_path_screen[1..] {
                cr.line_to(pt.x as f64, pt.y as f64);
            }
            let _ = cr.stroke();
        }
        for &(anchor, h_in, h_out, selected) in &ov.pen_knots_screen {
            let ax = anchor.x as f64;
            let ay = anchor.y as f64;
            cr.set_source_rgba(0.15, 0.56, 1.0, 0.90);
            cr.set_line_width(1.0);
            for h in [h_in, h_out] {
                let hx = h.x as f64;
                let hy = h.y as f64;
                if (hx - ax).hypot(hy - ay) > 1.5 {
                    cr.move_to(ax, ay);
                    cr.line_to(hx, hy);
                    let _ = cr.stroke();
                    cr.arc(hx, hy, 3.0, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }
            }
            if selected {
                cr.set_source_rgb(0.15, 0.56, 1.0);
            } else {
                cr.set_source_rgb(1.0, 1.0, 1.0);
            }
            cr.rectangle(ax - 3.5, ay - 3.5, 7.0, 7.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(0.15, 0.56, 1.0);
            cr.set_line_width(1.2);
            let _ = cr.stroke();
        }

        // 10g. Live On-Canvas Type Editing Caret
        if let Some((a, b)) = ov.text_caret_screen {
            cr.set_source_rgb(0.0, 0.0, 0.0);
            cr.set_line_width(3.0);
            cr.move_to(a.x as f64, a.y as f64);
            cr.line_to(b.x as f64, b.y as f64);
            let _ = cr.stroke();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.5);
            cr.move_to(a.x as f64, a.y as f64);
            cr.line_to(b.x as f64, b.y as f64);
            let _ = cr.stroke();
        }

        // 10h. Live Blur Gallery Focal Pin Gizmo
        if let Some((pin, outer_r, inner_r)) = ov.blur_pin_screen {
            let cx = pin.x as f64;
            let cy = pin.y as f64;
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.90);
            cr.set_line_width(1.5);
            cr.arc(cx, cy, outer_r as f64, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            cr.set_source_rgba(0.85, 0.92, 1.0, 0.70);
            cr.set_line_width(1.0);
            cr.arc(cx, cy, inner_r as f64, 0.0, std::f64::consts::TAU);
            let _ = cr.stroke();
            cr.set_source_rgb(0.15, 0.56, 1.0);
            cr.arc(cx, cy, 5.0, 0.0, std::f64::consts::TAU);
            let _ = cr.fill_preserve();
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(1.2);
            let _ = cr.stroke();
        }

        // 11. Live Adobe dark floating HUD readout pill (W/H, D/A, dX/dY, Zoom%)
        if let Some((pt, ref text)) = ov.hud_pill {
            let pw = (text.len() as f64 * 6.8 + 16.0).max(60.0);
            let bx = pt.x as f64 + 16.0;
            let by = pt.y as f64 + 18.0;
            cr.set_source_rgba(0.11, 0.12, 0.14, 0.92);
            cr.rectangle(bx, by, pw, 20.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.32, 0.34, 0.38, 0.9);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            cr.set_source_rgb(0.95, 0.96, 0.98);
            cr.set_font_size(11.0);
            cr.move_to(bx + 7.0, by + 14.0);
            let _ = cr.show_text(text);
        }

        // 12. Photoshop Pixel Rulers (Ctrl+R) along top & left 18px edges + blue tracker hairlines
        if ov.show_rulers {
            let rsz = 18.0;
            cr.set_source_rgb(0.22, 0.22, 0.22);
            cr.rectangle(0.0, 0.0, width, rsz);
            cr.rectangle(0.0, 0.0, rsz, height);
            let _ = cr.fill();
            cr.set_source_rgb(0.11, 0.11, 0.11);
            cr.set_line_width(1.0);
            cr.move_to(0.0, rsz);
            cr.line_to(width, rsz);
            cr.move_to(rsz, 0.0);
            cr.line_to(rsz, height);
            let _ = cr.stroke();

            let zoom = (ov.zoom as f64).max(0.05);
            let step = if zoom >= 2.0 {
                25.0
            } else if zoom >= 0.8 {
                50.0
            } else if zoom >= 0.35 {
                100.0
            } else {
                250.0
            };
            cr.set_source_rgba(0.68, 0.70, 0.74, 0.9);
            cr.set_line_width(1.0);
            let min_x = ((rsz - rx) / zoom / step).floor() as i32;
            let max_x = ((width - rx) / zoom / step).ceil() as i32;
            for k in min_x..=max_x {
                let sx = rx + (k as f64) * step * zoom;
                if sx >= rsz && sx <= width {
                    cr.move_to(sx, rsz - 7.0);
                    cr.line_to(sx, rsz);
                }
            }
            let min_y = ((rsz - ry) / zoom / step).floor() as i32;
            let max_y = ((height - ry) / zoom / step).ceil() as i32;
            for k in min_y..=max_y {
                let sy = ry + (k as f64) * step * zoom;
                if sy >= rsz && sy <= height {
                    cr.move_to(rsz - 7.0, sy);
                    cr.line_to(rsz, sy);
                }
            }
            let _ = cr.stroke();

            if let Some(cp) = ov.cursor_pos {
                cr.set_source_rgb(0.15, 0.50, 0.92);
                cr.set_line_width(1.2);
                let cx = cp.x as f64;
                let cy = cp.y as f64;
                if cx >= rsz && cx <= width {
                    cr.move_to(cx, 0.0);
                    cr.line_to(cx, rsz);
                }
                if cy >= rsz && cy <= height {
                    cr.move_to(0.0, cy);
                    cr.line_to(rsz, cy);
                }
                let _ = cr.stroke();
            }
        }
    });
}
