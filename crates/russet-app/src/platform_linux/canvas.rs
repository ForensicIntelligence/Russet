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

pub fn apply_gtk_cursor(area: &DrawingArea, kind: CursorKind) {
    let name = match kind {
        CursorKind::Crosshair | CursorKind::Eyedropper => "crosshair",
        CursorKind::ZoomIn => "zoom-in",
        CursorKind::ZoomOut => "zoom-out",
        CursorKind::OpenHand => "grab",
        CursorKind::ClosedHand => "grabbing",
        CursorKind::Text => "text",
        CursorKind::ResizeEW => "ew-resize",
        CursorKind::ResizeNS => "ns-resize",
        CursorKind::ResizeNWSE => "nwse-resize",
        CursorKind::ResizeNESW => "nesw-resize",
        CursorKind::Move => "move",
        CursorKind::Default | CursorKind::Rotate => "default",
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
    click.connect_pressed(move |g, _n_press, x, y| {
        area_p.grab_focus();
        let vp = Vec2::new(area_p.width().max(1) as f32, area_p.height().max(1) as f32);
        let btn = match g.current_button() {
            1 => PointerButton::Primary,
            2 => PointerButton::Middle,
            _ => PointerButton::Secondary,
        };
        let st = g.current_event_state();
        with_linux_app(|app| {
            let mods = gdk_mods(st, app.space_held);
            if let Some(tab_idx) = app.resolve_tab_index(tab_uid) {
                app.session.active_tab = tab_idx;
                let hints = app.session.on_pointer_down(
                    tab_idx,
                    Point2::new(x as f32, y as f32),
                    vp,
                    btn,
                    mods,
                );
                app.apply_hints(hints);
            }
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
        let rect = ov.canvas_rect;
        let rx = rect.x as f64;
        let ry = rect.y as f64;
        let rw = rect.w.max(1.0) as f64;
        let rh = rect.h.max(1.0) as f64;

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

        // Blit composited RGBA8 surface via Cairo ARGB32 (premultiplied native-endian BGRA)
        if let Some(surf) = app.session.tabs[tab_idx].ensure_composite_rgba8() {
            let sw = surf.width() as i32;
            let sh = surf.height() as i32;
            if let Some(rgba) = surf.as_u8_slice() {
                let mut bgra = vec![0u8; rgba.len()];
                for (dst, src) in bgra.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
                    let a = src[3] as u32;
                    dst[0] = ((src[2] as u32 * a) / 255) as u8;
                    dst[1] = ((src[1] as u32 * a) / 255) as u8;
                    dst[2] = ((src[0] as u32 * a) / 255) as u8;
                    dst[3] = src[3];
                }
                if let Ok(img) = cairo::ImageSurface::create_for_data(
                    bgra,
                    cairo::Format::ARgb32,
                    sw,
                    sh,
                    sw * 4,
                ) {
                    let _ = cr.save();
                    cr.translate(rx, ry);
                    cr.scale(rw / (sw.max(1) as f64), rh / (sh.max(1) as f64));
                    let _ = cr.set_source_surface(&img, 0.0, 0.0);
                    let _ = cr.paint();
                    let _ = cr.restore();
                }
            }
        }
        let _ = cr.restore();

        // Crisp 1px canvas frame
        cr.set_source_rgb(0.10, 0.10, 0.10);
        cr.set_line_width(1.0);
        cr.rectangle(rx + 0.5, ry + 0.5, rw - 1.0, rh - 1.0);
        let _ = cr.stroke();

        // 1. Committed selection marching ants (4px white base + 4px animated black dashes)
        if !ov.ants_segments.is_empty() {
            cr.set_line_width(1.0);
            cr.set_source_rgb(1.0, 1.0, 1.0);
            for &(a, b) in &ov.ants_segments {
                cr.move_to(a.x as f64, a.y as f64);
                cr.line_to(b.x as f64, b.y as f64);
            }
            let _ = cr.stroke();

            cr.set_source_rgb(0.0, 0.0, 0.0);
            for &(a, b) in &ov.ants_segments {
                let diag = (a.x as f64 + a.y as f64 + phase).rem_euclid(8.0);
                if diag < 4.0 {
                    cr.move_to(a.x as f64, a.y as f64);
                    cr.line_to(b.x as f64, b.y as f64);
                }
            }
            let _ = cr.stroke();
        }

        // 2. Live marquee / lasso preview marching ants
        if ov.live_marquee_poly.len() >= 2 {
            cr.set_line_width(1.0);
            cr.set_dash(&[], 0.0);
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.move_to(
                ov.live_marquee_poly[0].x as f64,
                ov.live_marquee_poly[0].y as f64,
            );
            for p in &ov.live_marquee_poly[1..] {
                cr.line_to(p.x as f64, p.y as f64);
            }
            let _ = cr.stroke();

            cr.set_dash(&[4.0, 4.0], phase);
            cr.set_source_rgb(0.0, 0.0, 0.0);
            cr.move_to(
                ov.live_marquee_poly[0].x as f64,
                ov.live_marquee_poly[0].y as f64,
            );
            for p in &ov.live_marquee_poly[1..] {
                cr.line_to(p.x as f64, p.y as f64);
            }
            let _ = cr.stroke();
            cr.set_dash(&[], 0.0);
        }

        // 3. Live Crop Rule-of-Thirds overlay
        if let Some(cr_rect) = ov.crop_screen_rect {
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

        // 4. Live Gradient line
        if let Some((p0, p1)) = ov.gradient_line {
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

        // 6. Modifier badge (+ / - / x)
        if ov.cursor_badge != CursorBadge::None {
            if let Some(hp) = ov.hover_screen {
                let sym = match ov.cursor_badge {
                    CursorBadge::Add => "+",
                    CursorBadge::Subtract => "-",
                    CursorBadge::Intersect => "x",
                    CursorBadge::None => "",
                };
                if !sym.is_empty() {
                    let bx = hp.x as f64 + 12.0;
                    let by = hp.y as f64 + 12.0;
                    cr.set_source_rgba(0.12, 0.13, 0.15, 0.92);
                    cr.rectangle(bx, by, 16.0, 16.0);
                    let _ = cr.fill();
                    cr.set_source_rgb(1.0, 1.0, 1.0);
                    cr.set_font_size(11.0);
                    cr.move_to(bx + 4.0, by + 12.0);
                    let _ = cr.show_text(sym);
                }
            }
        }
    });
}
