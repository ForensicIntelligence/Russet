//! 100% Multitouch Trackpad & Touch Gesture Engine (macOS, Windows & Linux · x64 & ARM64).
//!
//! Supported native gestures:
//! - **Pinch-to-Zoom**: Smooth exponential cursor/pinch-center anchored zoom (`winit` `PinchGesture`
//!   -> `egui::Event::Zoom` on macOS, Windows Precision Touchpads & Linux libinput, plus `multi_touch()`).
//! - **Two-Finger Inertial 2D Pan**: Smooth continuous X/Y panning via `MouseWheelUnit::Point`
//!   (distinguished from notched mouse wheel `MouseWheelUnit::Line` which zooms around the cursor).
//! - **Two-Finger Twist Rotation**: Native macOS `NSEventMask::Rotate` local monitor + touchscreen
//!   `multi_touch().rotation_delta` + interactive `RotateView` tool (`R`), rendered at 120 fps via GPU mesh.
//! - **Two-Finger Double-Tap Smart Zoom**: Native macOS `NSEventMask::SmartMagnify` toggles cleanly
//!   between Fit-on-Screen and 100% anchored at the cursor.

use eframe::egui;

#[cfg(target_os = "macos")]
use std::ptr::NonNull;
#[cfg(target_os = "macos")]
use std::sync::{Arc, Mutex};

/// Accumulated native OS trackpad gesture deltas since the previous frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct TrackpadGestureDelta {
    /// Two-finger twist rotation delta in radians (positive = clockwise on screen).
    pub rotation_rad: f32,
    /// Number of two-finger double-tap smart-zoom gestures received.
    pub smart_magnify_taps: u32,
}

/// Cross-platform native multitouch trackpad gesture monitor.
pub struct TrackpadMonitor {
    #[cfg(target_os = "macos")]
    pending: Arc<Mutex<TrackpadGestureDelta>>,
    #[cfg(target_os = "macos")]
    monitor_guard: Option<objc2::rc::Retained<objc2::runtime::AnyObject>>,
}

impl TrackpadMonitor {
    #[cfg(target_os = "macos")]
    pub fn new(ctx: egui::Context) -> Self {
        use block2::RcBlock;
        use objc2_app_kit::{NSEvent, NSEventMask, NSEventType};

        let pending = Arc::new(Mutex::new(TrackpadGestureDelta::default()));
        let pending_cb = pending.clone();

        let mask = NSEventMask::Rotate | NSEventMask::SmartMagnify;
        let handler = RcBlock::new(move |ev_ptr: NonNull<NSEvent>| -> *mut NSEvent {
            let ev = unsafe { ev_ptr.as_ref() };
            let ev_type = ev.r#type();
            let mut woke = false;
            if ev_type == NSEventType::Rotate {
                // AppKit NSEvent.rotation is in degrees counter-clockwise; negate for screen-clockwise rad.
                let deg = ev.rotation();
                if deg.abs() > 1e-4 {
                    if let Ok(mut g) = pending_cb.lock() {
                        g.rotation_rad -= deg.to_radians();
                    }
                    woke = true;
                }
            } else if ev_type == NSEventType::SmartMagnify {
                if let Ok(mut g) = pending_cb.lock() {
                    g.smart_magnify_taps += 1;
                }
                woke = true;
            }
            if woke {
                ctx.request_repaint();
            }
            ev_ptr.as_ptr()
        });

        let monitor =
            unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) };
        Self {
            pending,
            monitor_guard: monitor,
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn new(_ctx: egui::Context) -> Self {
        Self {}
    }

    /// Drains any accumulated native trackpad rotation / smart-zoom events for this frame.
    pub fn drain(&self) -> TrackpadGestureDelta {
        #[cfg(target_os = "macos")]
        {
            if let Ok(mut g) = self.pending.lock() {
                return std::mem::take(&mut *g);
            }
        }
        TrackpadGestureDelta::default()
    }
}

#[cfg(target_os = "macos")]
impl Drop for TrackpadMonitor {
    fn drop(&mut self) {
        if let Some(monitor) = self.monitor_guard.take() {
            unsafe {
                objc2_app_kit::NSEvent::removeMonitor(&monitor);
            }
        }
    }
}

/// Applies smooth zoom multiplied by `factor`, keeping the exact canvas pixel under `anchor` stationary.
pub fn apply_anchored_zoom(
    zoom: &mut f32,
    pan: &mut egui::Vec2,
    avail_center: egui::Pos2,
    anchor: egui::Pos2,
    factor: f32,
) {
    let old_zoom = (*zoom).max(0.05);
    let new_zoom = (old_zoom * factor).clamp(0.05, 32.0);
    let ratio = new_zoom / old_zoom;
    let rel = anchor - (avail_center + *pan);
    *pan -= rel * (ratio - 1.0);
    *zoom = new_zoom;
}

/// Converts a screen-space pointer coordinate into document pixel coordinates (supporting view rotation).
pub fn screen_to_canvas(
    pos: egui::Pos2,
    canvas_center: egui::Pos2,
    doc_w: f32,
    doc_h: f32,
    zoom: f32,
    rot_rad: f32,
) -> (f32, f32) {
    let rel = pos - canvas_center;
    let (ux, uy) = if rot_rad.abs() > 1e-5 {
        let (s, c) = (-rot_rad).sin_cos();
        (rel.x * c - rel.y * s, rel.x * s + rel.y * c)
    } else {
        (rel.x, rel.y)
    };
    let z = zoom.max(1e-4);
    (ux / z + doc_w * 0.5, uy / z + doc_h * 0.5)
}

/// Converts a document pixel coordinate into screen-space coordinates (supporting view rotation).
pub fn canvas_to_screen(
    cx: f32,
    cy: f32,
    canvas_center: egui::Pos2,
    doc_w: f32,
    doc_h: f32,
    zoom: f32,
    rot_rad: f32,
) -> egui::Pos2 {
    let lx = (cx - doc_w * 0.5) * zoom;
    let ly = (cy - doc_h * 0.5) * zoom;
    let (rx, ry) = if rot_rad.abs() > 1e-5 {
        let (s, c) = rot_rad.sin_cos();
        (lx * c - ly * s, lx * s + ly * c)
    } else {
        (lx, ly)
    };
    canvas_center + egui::vec2(rx, ry)
}

/// Renders the document canvas quad with arbitrary GPU rotation and optional horizontal flip.
pub fn draw_canvas_quad(
    painter: &egui::Painter,
    tex_id: Option<egui::TextureId>,
    canvas_center: egui::Pos2,
    doc_size: egui::Vec2,
    zoom: f32,
    rot_rad: f32,
    flip_h: bool,
) {
    let (doc_w, doc_h) = (doc_size.x, doc_size.y);
    let p_tl = canvas_to_screen(0.0, 0.0, canvas_center, doc_w, doc_h, zoom, rot_rad);
    let p_tr = canvas_to_screen(doc_w, 0.0, canvas_center, doc_w, doc_h, zoom, rot_rad);
    let p_br = canvas_to_screen(doc_w, doc_h, canvas_center, doc_w, doc_h, zoom, rot_rad);
    let p_bl = canvas_to_screen(0.0, doc_h, canvas_center, doc_w, doc_h, zoom, rot_rad);

    // Checkerboard backing quad
    painter.add(egui::Shape::convex_polygon(
        vec![p_tl, p_tr, p_br, p_bl],
        egui::Color32::from_rgb(204, 204, 204),
        egui::Stroke::NONE,
    ));

    if let Some(tid) = tex_id {
        let (u0, u1) = if flip_h { (1.0, 0.0) } else { (0.0, 1.0) };
        let mut mesh = egui::Mesh::with_texture(tid);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: p_tl,
            uv: egui::pos2(u0, 0.0),
            color: egui::Color32::WHITE,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: p_tr,
            uv: egui::pos2(u1, 0.0),
            color: egui::Color32::WHITE,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: p_br,
            uv: egui::pos2(u1, 1.0),
            color: egui::Color32::WHITE,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: p_bl,
            uv: egui::pos2(u0, 1.0),
            color: egui::Color32::WHITE,
        });
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(mesh));
    }

    // Crisp viewport border around the rotated quad
    let border = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(90, 94, 104));
    painter.line_segment([p_tl, p_tr], border);
    painter.line_segment([p_tr, p_br], border);
    painter.line_segment([p_br, p_bl], border);
    painter.line_segment([p_bl, p_tl], border);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchored_zoom_keeps_point_under_cursor_stationary() {
        let avail_center = egui::pos2(640.0, 450.0);
        let anchor = egui::pos2(820.0, 310.0);
        let mut zoom = 1.0f32;
        let mut pan = egui::vec2(25.0, -15.0);

        let before = screen_to_canvas(anchor, avail_center + pan, 1280.0, 800.0, zoom, 0.0);
        apply_anchored_zoom(&mut zoom, &mut pan, avail_center, anchor, 1.65);
        let after = screen_to_canvas(anchor, avail_center + pan, 1280.0, 800.0, zoom, 0.0);

        assert!((before.0 - after.0).abs() < 1e-3);
        assert!((before.1 - after.1).abs() < 1e-3);
    }

    #[test]
    fn rotated_canvas_coordinate_round_trip_is_exact() {
        let center = egui::pos2(500.0, 400.0);
        let rot = 37.5f32.to_radians();
        let sp = canvas_to_screen(912.5, 240.25, center, 1920.0, 1080.0, 0.75, rot);
        let (rx, ry) = screen_to_canvas(sp, center, 1920.0, 1080.0, 0.75, rot);
        assert!((rx - 912.5).abs() < 1e-3);
        assert!((ry - 240.25).abs() < 1e-3);
    }

    #[test]
    fn anchored_zoom_preserves_cursor_pixel_while_rotated() {
        let avail_center = egui::pos2(640.0, 450.0);
        let anchor = egui::pos2(490.0, 610.0);
        let rot = (-28.0f32).to_radians();
        let mut zoom = 1.25f32;
        let mut pan = egui::vec2(-40.0, 32.0);

        let before = screen_to_canvas(anchor, avail_center + pan, 1600.0, 1200.0, zoom, rot);
        apply_anchored_zoom(&mut zoom, &mut pan, avail_center, anchor, 0.62);
        let after = screen_to_canvas(anchor, avail_center + pan, 1600.0, 1200.0, zoom, rot);

        assert!((before.0 - after.0).abs() < 1e-3);
        assert!((before.1 - after.1).abs() < 1e-3);
    }
}
