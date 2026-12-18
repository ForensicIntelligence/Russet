//! True Retina Adobe Photoshop 27.2 custom `NSCursor` generator & cache.
//!
//! Draws crisp dual-contrast (black outer halo + white inner vector stroke) cursors so every
//! tool pointer, especially Photoshop's iconic open-center **Precision Gunsight**, remains
//! razor-sharp on both pure black and pure white canvases.

use std::cell::RefCell;
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::{NSBezierPath, NSColor, NSCursor, NSImage};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use russet_ui_core::CursorKind;

thread_local! {
    static CURSOR_CACHE: RefCell<HashMap<CursorKind, Retained<NSCursor>>> =
        RefCell::new(HashMap::new());
}

fn dual_stroke(path: &NSBezierPath, outer_w: f64, inner_w: f64) {
    NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.92).setStroke();
    path.setLineWidth(outer_w);
    path.stroke();
    NSColor::whiteColor().setStroke();
    path.setLineWidth(inner_w);
    path.stroke();
}

#[allow(deprecated)]
fn build_image_cursor(
    size: f64,
    hot_x: f64,
    hot_y: f64,
    draw_fn: impl FnOnce(),
) -> Retained<NSCursor> {
    let img = NSImage::initWithSize(NSImage::alloc(), NSSize::new(size, size));
    img.lockFocusFlipped(true);
    draw_fn();
    img.unlockFocus();
    NSCursor::initWithImage_hotSpot(NSCursor::alloc(), &img, NSPoint::new(hot_x, hot_y))
}

fn draw_pointer_arrow(ox: f64, oy: f64, fill_white: bool) {
    let p = NSBezierPath::bezierPath();
    p.moveToPoint(NSPoint::new(ox, oy));
    p.lineToPoint(NSPoint::new(ox, oy + 14.0));
    p.lineToPoint(NSPoint::new(ox + 3.6, oy + 10.6));
    p.lineToPoint(NSPoint::new(ox + 6.4, oy + 15.2));
    p.lineToPoint(NSPoint::new(ox + 8.4, oy + 14.0));
    p.lineToPoint(NSPoint::new(ox + 5.6, oy + 9.4));
    p.lineToPoint(NSPoint::new(ox + 10.2, oy + 9.2));
    p.closePath();
    if fill_white {
        NSColor::whiteColor().setFill();
        p.fill();
        NSColor::blackColor().setStroke();
    } else {
        NSColor::blackColor().setFill();
        p.fill();
        NSColor::whiteColor().setStroke();
    }
    p.setLineWidth(1.1);
    p.stroke();
}

/// Builds Photoshop's iconic 25x25 open-center Precision Gunsight cursor.
fn build_precision_gunsight() -> Retained<NSCursor> {
    build_image_cursor(25.0, 12.5, 12.5, || {
        let arms = NSBezierPath::bezierPath();
        // North arm
        arms.moveToPoint(NSPoint::new(12.5, 1.5));
        arms.lineToPoint(NSPoint::new(12.5, 9.0));
        // South arm
        arms.moveToPoint(NSPoint::new(12.5, 16.0));
        arms.lineToPoint(NSPoint::new(12.5, 23.5));
        // West arm
        arms.moveToPoint(NSPoint::new(1.5, 12.5));
        arms.lineToPoint(NSPoint::new(9.0, 12.5));
        // East arm
        arms.moveToPoint(NSPoint::new(16.0, 12.5));
        arms.lineToPoint(NSPoint::new(23.5, 12.5));
        dual_stroke(&arms, 3.0, 1.1);

        // Single-pixel center target pip (black halo + crisp white dot)
        NSColor::blackColor().setFill();
        NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
            NSPoint::new(11.3, 11.3),
            NSSize::new(2.4, 2.4),
        ))
        .fill();
        NSColor::whiteColor().setFill();
        NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
            NSPoint::new(11.9, 11.9),
            NSSize::new(1.2, 1.2),
        ))
        .fill();
    })
}

fn build_cursor_for(kind: CursorKind) -> Retained<NSCursor> {
    match kind {
        CursorKind::Default => NSCursor::arrowCursor(),
        CursorKind::OpenHand => NSCursor::openHandCursor(),
        CursorKind::ClosedHand => NSCursor::closedHandCursor(),
        CursorKind::Text => NSCursor::IBeamCursor(),
        #[allow(deprecated)]
        CursorKind::ResizeEW => NSCursor::resizeLeftRightCursor(),
        #[allow(deprecated)]
        CursorKind::ResizeNS => NSCursor::resizeUpDownCursor(),
        CursorKind::Crosshair => build_precision_gunsight(),

        CursorKind::Move => build_image_cursor(28.0, 3.0, 2.0, || {
            draw_pointer_arrow(3.0, 2.0, false);
            // 4-way move crosshair badge at bottom-right
            let c = NSBezierPath::bezierPath();
            c.moveToPoint(NSPoint::new(19.0, 14.0));
            c.lineToPoint(NSPoint::new(19.0, 24.0));
            c.moveToPoint(NSPoint::new(14.0, 19.0));
            c.lineToPoint(NSPoint::new(24.0, 19.0));
            dual_stroke(&c, 2.8, 1.1);
        }),

        CursorKind::MoveDuplicate => build_image_cursor(28.0, 3.0, 2.0, || {
            // White offset duplicate arrow underneath, crisp black primary arrow on top
            draw_pointer_arrow(9.0, 6.0, true);
            draw_pointer_arrow(3.0, 2.0, false);
        }),

        CursorKind::SelectionMove => build_image_cursor(28.0, 3.0, 2.0, || {
            draw_pointer_arrow(3.0, 2.0, false);
            // Tiny dashed marquee rectangle at bottom-right
            let r = NSBezierPath::bezierPathWithRect(NSRect::new(
                NSPoint::new(14.0, 15.0),
                NSSize::new(10.0, 8.0),
            ));
            NSColor::blackColor().setStroke();
            r.setLineWidth(2.2);
            r.stroke();
            let dashes: [f64; 2] = [2.5, 2.0];
            unsafe {
                r.setLineDash_count_phase(dashes.as_ptr(), 2, 0.0);
            }
            NSColor::whiteColor().setStroke();
            r.setLineWidth(1.1);
            r.stroke();
        }),

        CursorKind::SelectionCutMove => build_image_cursor(28.0, 3.0, 2.0, || {
            draw_pointer_arrow(3.0, 2.0, false);
            // Tiny scissors blades at bottom-right
            let s = NSBezierPath::bezierPath();
            s.moveToPoint(NSPoint::new(15.0, 15.0));
            s.lineToPoint(NSPoint::new(23.0, 23.0));
            s.moveToPoint(NSPoint::new(23.0, 15.0));
            s.lineToPoint(NSPoint::new(15.0, 23.0));
            dual_stroke(&s, 2.8, 1.1);
        }),

        CursorKind::Lasso => build_image_cursor(26.0, 4.0, 21.0, || {
            let p = NSBezierPath::bezierPath();
            p.appendBezierPathWithOvalInRect(NSRect::new(
                NSPoint::new(5.0, 4.0),
                NSSize::new(16.0, 12.0),
            ));
            p.moveToPoint(NSPoint::new(8.0, 15.0));
            p.lineToPoint(NSPoint::new(4.0, 21.0));
            dual_stroke(&p, 3.0, 1.2);
        }),

        CursorKind::PolygonLasso | CursorKind::PolygonLassoClose => {
            let close = kind == CursorKind::PolygonLassoClose;
            build_image_cursor(28.0, 4.0, 21.0, || {
                let p = NSBezierPath::bezierPath();
                p.moveToPoint(NSPoint::new(4.0, 21.0));
                p.lineToPoint(NSPoint::new(9.0, 14.0));
                p.lineToPoint(NSPoint::new(6.0, 6.0));
                p.lineToPoint(NSPoint::new(19.0, 4.0));
                p.lineToPoint(NSPoint::new(22.0, 12.0));
                p.lineToPoint(NSPoint::new(9.0, 14.0));
                dual_stroke(&p, 3.0, 1.2);
                if close {
                    let ring = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
                        NSPoint::new(17.0, 16.0),
                        NSSize::new(7.5, 7.5),
                    ));
                    dual_stroke(&ring, 2.8, 1.2);
                }
            })
        }

        CursorKind::MagicWand => build_image_cursor(26.0, 6.0, 6.0, || {
            // Wand shaft
            let shaft = NSBezierPath::bezierPath();
            shaft.moveToPoint(NSPoint::new(8.0, 8.0));
            shaft.lineToPoint(NSPoint::new(22.0, 22.0));
            dual_stroke(&shaft, 3.6, 1.5);
            // Sparkle at tip (6, 6)
            let star = NSBezierPath::bezierPath();
            star.moveToPoint(NSPoint::new(6.0, 1.5));
            star.lineToPoint(NSPoint::new(6.0, 10.5));
            star.moveToPoint(NSPoint::new(1.5, 6.0));
            star.lineToPoint(NSPoint::new(10.5, 6.0));
            dual_stroke(&star, 2.6, 1.0);
        }),

        CursorKind::QuickSelectPlus | CursorKind::QuickSelectMinus => {
            let is_plus = kind == CursorKind::QuickSelectPlus;
            build_image_cursor(25.0, 12.5, 12.5, || {
                let p = NSBezierPath::bezierPath();
                p.moveToPoint(NSPoint::new(8.0, 12.5));
                p.lineToPoint(NSPoint::new(17.0, 12.5));
                if is_plus {
                    p.moveToPoint(NSPoint::new(12.5, 8.0));
                    p.lineToPoint(NSPoint::new(12.5, 17.0));
                }
                dual_stroke(&p, 3.0, 1.2);
            })
        }

        CursorKind::Crop => build_image_cursor(26.0, 12.0, 12.0, || {
            let p = NSBezierPath::bezierPath();
            p.moveToPoint(NSPoint::new(7.0, 3.0));
            p.lineToPoint(NSPoint::new(7.0, 18.0));
            p.lineToPoint(NSPoint::new(22.0, 18.0));
            p.moveToPoint(NSPoint::new(3.0, 7.0));
            p.lineToPoint(NSPoint::new(18.0, 7.0));
            p.lineToPoint(NSPoint::new(18.0, 22.0));
            dual_stroke(&p, 3.0, 1.2);
        }),

        CursorKind::CropRotate | CursorKind::Rotate => build_image_cursor(26.0, 13.0, 13.0, || {
            let p = NSBezierPath::bezierPath();
            p.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(
                NSPoint::new(13.0, 13.0),
                7.5,
                210.0,
                30.0,
                false,
            );
            // Arrowhead
            p.moveToPoint(NSPoint::new(17.0, 17.5));
            p.lineToPoint(NSPoint::new(20.5, 17.0));
            p.lineToPoint(NSPoint::new(19.5, 13.5));
            dual_stroke(&p, 3.0, 1.2);
        }),

        CursorKind::Eyedropper | CursorKind::EyedropperBg | CursorKind::ColorSampler => {
            build_image_cursor(28.0, 4.0, 22.0, || {
                // Pipette body pointing to lower-left (4, 22)
                let p = NSBezierPath::bezierPath();
                p.moveToPoint(NSPoint::new(4.0, 22.0));
                p.lineToPoint(NSPoint::new(14.5, 11.5));
                p.lineToPoint(NSPoint::new(17.5, 14.5));
                p.lineToPoint(NSPoint::new(7.0, 22.0));
                p.closePath();
                // Bulb collar + top bulb
                p.moveToPoint(NSPoint::new(13.0, 9.5));
                p.lineToPoint(NSPoint::new(19.5, 16.0));
                p.moveToPoint(NSPoint::new(16.0, 10.5));
                p.lineToPoint(NSPoint::new(20.5, 6.0));
                dual_stroke(&p, 3.0, 1.2);
                if kind == CursorKind::ColorSampler {
                    let ch = NSBezierPath::bezierPath();
                    ch.moveToPoint(NSPoint::new(4.0, 18.0));
                    ch.lineToPoint(NSPoint::new(4.0, 26.0));
                    ch.moveToPoint(NSPoint::new(0.0, 22.0));
                    ch.lineToPoint(NSPoint::new(8.0, 22.0));
                    dual_stroke(&ch, 2.4, 1.0);
                } else if kind == CursorKind::EyedropperBg {
                    let sq = NSBezierPath::bezierPathWithRect(NSRect::new(
                        NSPoint::new(17.0, 18.0),
                        NSSize::new(7.0, 7.0),
                    ));
                    dual_stroke(&sq, 2.6, 1.1);
                }
            })
        }

        CursorKind::CloneTarget => build_image_cursor(27.0, 13.5, 13.5, || {
            let p = NSBezierPath::bezierPath();
            p.appendBezierPathWithOvalInRect(NSRect::new(
                NSPoint::new(6.5, 6.5),
                NSSize::new(14.0, 14.0),
            ));
            p.moveToPoint(NSPoint::new(13.5, 2.0));
            p.lineToPoint(NSPoint::new(13.5, 25.0));
            p.moveToPoint(NSPoint::new(2.0, 13.5));
            p.lineToPoint(NSPoint::new(25.0, 13.5));
            dual_stroke(&p, 3.0, 1.2);
        }),

        CursorKind::PaintBucket => build_image_cursor(26.0, 5.0, 20.0, || {
            let p = NSBezierPath::bezierPath();
            p.moveToPoint(NSPoint::new(7.0, 13.0));
            p.lineToPoint(NSPoint::new(15.0, 5.0));
            p.lineToPoint(NSPoint::new(22.0, 12.0));
            p.lineToPoint(NSPoint::new(14.0, 20.0));
            p.closePath();
            // Paint spill drop
            p.moveToPoint(NSPoint::new(6.5, 14.0));
            p.lineToPoint(NSPoint::new(4.5, 20.5));
            dual_stroke(&p, 3.0, 1.2);
        }),

        CursorKind::Pen => build_image_cursor(26.0, 5.0, 5.0, || {
            let p = NSBezierPath::bezierPath();
            p.moveToPoint(NSPoint::new(5.0, 5.0));
            p.lineToPoint(NSPoint::new(18.0, 10.0));
            p.lineToPoint(NSPoint::new(14.0, 14.0));
            p.lineToPoint(NSPoint::new(10.0, 18.0));
            p.closePath();
            p.moveToPoint(NSPoint::new(5.0, 5.0));
            p.lineToPoint(NSPoint::new(12.5, 12.5));
            dual_stroke(&p, 3.0, 1.2);
        }),

        CursorKind::Ruler => build_image_cursor(26.0, 6.0, 6.0, || {
            // Precision gunsight + tiny ruler bar
            let p = NSBezierPath::bezierPath();
            p.moveToPoint(NSPoint::new(6.0, 1.5));
            p.lineToPoint(NSPoint::new(6.0, 10.5));
            p.moveToPoint(NSPoint::new(1.5, 6.0));
            p.lineToPoint(NSPoint::new(10.5, 6.0));
            p.moveToPoint(NSPoint::new(11.0, 17.0));
            p.lineToPoint(NSPoint::new(23.0, 17.0));
            p.moveToPoint(NSPoint::new(13.0, 14.0));
            p.lineToPoint(NSPoint::new(13.0, 17.0));
            p.moveToPoint(NSPoint::new(17.0, 14.0));
            p.lineToPoint(NSPoint::new(17.0, 17.0));
            p.moveToPoint(NSPoint::new(21.0, 14.0));
            p.lineToPoint(NSPoint::new(21.0, 17.0));
            dual_stroke(&p, 2.8, 1.1);
        }),

        CursorKind::ZoomIn | CursorKind::ZoomOut => {
            let is_in = kind == CursorKind::ZoomIn;
            build_image_cursor(26.0, 10.0, 10.0, || {
                let p = NSBezierPath::bezierPath();
                p.appendBezierPathWithOvalInRect(NSRect::new(
                    NSPoint::new(3.0, 3.0),
                    NSSize::new(14.0, 14.0),
                ));
                p.moveToPoint(NSPoint::new(15.2, 15.2));
                p.lineToPoint(NSPoint::new(22.5, 22.5));
                // + or - inside lens
                p.moveToPoint(NSPoint::new(6.5, 10.0));
                p.lineToPoint(NSPoint::new(13.5, 10.0));
                if is_in {
                    p.moveToPoint(NSPoint::new(10.0, 6.5));
                    p.lineToPoint(NSPoint::new(10.0, 13.5));
                }
                dual_stroke(&p, 3.0, 1.2);
            })
        }

        CursorKind::ResizeNWSE => build_image_cursor(24.0, 12.0, 12.0, || {
            let p = NSBezierPath::bezierPath();
            p.moveToPoint(NSPoint::new(5.0, 5.0));
            p.lineToPoint(NSPoint::new(19.0, 19.0));
            p.moveToPoint(NSPoint::new(5.0, 10.0));
            p.lineToPoint(NSPoint::new(5.0, 5.0));
            p.lineToPoint(NSPoint::new(10.0, 5.0));
            p.moveToPoint(NSPoint::new(14.0, 19.0));
            p.lineToPoint(NSPoint::new(19.0, 19.0));
            p.lineToPoint(NSPoint::new(19.0, 14.0));
            dual_stroke(&p, 3.0, 1.2);
        }),

        CursorKind::ResizeNESW => build_image_cursor(24.0, 12.0, 12.0, || {
            let p = NSBezierPath::bezierPath();
            p.moveToPoint(NSPoint::new(19.0, 5.0));
            p.lineToPoint(NSPoint::new(5.0, 19.0));
            p.moveToPoint(NSPoint::new(14.0, 5.0));
            p.lineToPoint(NSPoint::new(19.0, 5.0));
            p.lineToPoint(NSPoint::new(19.0, 10.0));
            p.moveToPoint(NSPoint::new(5.0, 14.0));
            p.lineToPoint(NSPoint::new(5.0, 19.0));
            p.lineToPoint(NSPoint::new(10.0, 19.0));
            dual_stroke(&p, 3.0, 1.2);
        }),
    }
}

/// Applies the cached Retina Photoshop 27.2 `NSCursor` for `kind`.
pub fn apply_photoshop_cursor(kind: CursorKind) {
    CURSOR_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        let cursor = map.entry(kind).or_insert_with(|| build_cursor_for(kind));
        cursor.set();
    });
}
