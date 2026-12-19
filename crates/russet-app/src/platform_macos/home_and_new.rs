//! Native macOS AppKit Photoshop 2026 Home Screen (`RussetHomeView`) with live file drag-and-drop
//! AND authentic 8-tab `New Document` window (`NativeNewDocPanel`) with live `NSPasteboard`
//! clipboard probe, 4-column proportional preset tiles, and full `PRESET DETAILS` sidebar.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{define_class, msg_send, sel, AnyThread, DeclaredClass, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSBackingStoreType,
    NSBezierPath, NSBox, NSBoxType, NSButton, NSButtonType, NSColor, NSColorSpace, NSColorWell,
    NSControlStateValueOff, NSControlStateValueOn, NSDragOperation, NSDraggingDestination,
    NSDraggingInfo, NSEvent, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSImage,
    NSPanel, NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeTIFF,
    NSPopUpButton, NSScrollView, NSTextAlignment, NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSData, NSDictionary, NSObject, NSObjectProtocol, NSPoint, NSRect,
    NSSize, NSString, NSURL,
};

use russet_core::{ColorEncoding, PixelDepth, Surface};
use russet_io::{decode_png, decode_tiff, encode_png, RasterEncodeOptions};

use russet_ui_core::{
    format_dim, BackgroundChoice, BitDepthChoice, ClipboardImageProbe, ColorModeChoice,
    ColorProfileChoice, DimensionUnit, NewDocCategory, NewDocDraft, NewDocPreset,
    PixelAspectRatioChoice, ResolutionUnit,
};

use super::dialogs::make_label;
use super::with_mac_app;

/// Writes an RGBA8 `Surface` to the macOS general pasteboard as lossless PNG at exact pixel dimensions & DPI.
/// Returns the resulting `NSPasteboard.changeCount`.
pub fn write_macos_clipboard(surface: &Surface, dpi: f32) -> isize {
    let pb = NSPasteboard::generalPasteboard();
    let opts = RasterEncodeOptions {
        dpi: if dpi.is_finite() && dpi > 0.0 {
            dpi
        } else {
            72.0
        },
        ..Default::default()
    };
    if let Ok(png_bytes) = encode_png(surface, &opts) {
        let ns_data = NSData::with_bytes(&png_bytes);
        pb.clearContents();
        unsafe {
            let _ = pb.setData_forType(Some(&ns_data), NSPasteboardTypePNG);
        }
    }
    pb.changeCount()
}

/// Decodes an image from the macOS general pasteboard at its exact raw pixel dimensions (immune to Retina point scaling).
pub fn read_macos_clipboard() -> Option<(Surface, f32)> {
    let pb = NSPasteboard::generalPasteboard();
    if let Some(png_data) = unsafe { pb.dataForType(NSPasteboardTypePNG) } {
        let bytes = unsafe { png_data.as_bytes_unchecked() };
        if let Ok(decoded) = decode_png(bytes) {
            let s8 = if decoded.surface.depth() == PixelDepth::U8 {
                decoded.surface
            } else {
                decoded
                    .surface
                    .converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            return Some((s8, decoded.dpi));
        }
    }
    if let Some(tiff_data) = unsafe { pb.dataForType(NSPasteboardTypeTIFF) } {
        let bytes = unsafe { tiff_data.as_bytes_unchecked() };
        if let Ok(decoded) = decode_tiff(bytes) {
            let s8 = if decoded.surface.depth() == PixelDepth::U8 {
                decoded.surface
            } else {
                decoded
                    .surface
                    .converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            return Some((s8, decoded.dpi));
        }
    }
    None
}

/// Probes the macOS system pasteboard for an image and returns its exact pixel dimensions.
pub fn probe_macos_clipboard() -> Option<ClipboardImageProbe> {
    let pb = NSPasteboard::generalPasteboard();
    if let Some(png_data) = unsafe { pb.dataForType(NSPasteboardTypePNG) } {
        let bytes = unsafe { png_data.as_bytes_unchecked() };
        if let Ok(decoded) = decode_png(bytes) {
            return Some(ClipboardImageProbe {
                width: decoded.surface.width(),
                height: decoded.surface.height(),
                ppi: decoded.dpi as f64,
            });
        }
    }
    if let Some(tiff_data) = unsafe { pb.dataForType(NSPasteboardTypeTIFF) } {
        let bytes = unsafe { tiff_data.as_bytes_unchecked() };
        if let Ok(decoded) = decode_tiff(bytes) {
            return Some(ClipboardImageProbe {
                width: decoded.surface.width(),
                height: decoded.surface.height(),
                ppi: decoded.dpi as f64,
            });
        }
    }
    let img = NSImage::initWithPasteboard(NSImage::alloc(), &pb)?;
    let reps = img.representations();
    for i in 0..reps.count() {
        let rep = reps.objectAtIndex(i);
        let pw = rep.pixelsWide();
        let ph = rep.pixelsHigh();
        if pw > 0 && ph > 0 {
            let sz = img.size();
            let ppi = if sz.width > 1.0 {
                ((pw as f64 / sz.width) * 72.0).round().clamp(36.0, 1200.0)
            } else {
                72.0
            };
            return Some(ClipboardImageProbe {
                width: pw as u32,
                height: ph as u32,
                ppi,
            });
        }
    }
    let sz = img.size();
    if sz.width >= 1.0 && sz.height >= 1.0 {
        return Some(ClipboardImageProbe {
            width: sz.width.round() as u32,
            height: sz.height.round() as u32,
            ppi: 72.0,
        });
    }
    None
}

// ── 1. Photoshop 2026 Home Screen (`RussetHomeView`) ────────────────────────────────────────────

pub struct HomeViewIvars {
    pub drag_active: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetHomeView"]
    #[ivars = HomeViewIvars]
    pub struct RussetHomeView;

    unsafe impl NSObjectProtocol for RussetHomeView {}

    unsafe impl NSDraggingDestination for RussetHomeView {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, _sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            self.ivars().drag_active.set(true);
            self.setNeedsDisplay(true);
            NSDragOperation::Copy
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _sender: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            self.ivars().drag_active.set(false);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag_operation(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> Bool {
            self.ivars().drag_active.set(false);
            self.setNeedsDisplay(true);
            let pb = sender.draggingPasteboard();
            let mut paths: Vec<PathBuf> = Vec::new();
            if let Some(items) = pb.pasteboardItems() {
                for i in 0..items.count() {
                    let item = items.objectAtIndex(i);
                    let url_str = unsafe { item.stringForType(NSPasteboardTypeFileURL) };
                    if let Some(s) = url_str {
                        if let Some(url) = NSURL::URLWithString(&s) {
                            if let Some(p) = url.path() {
                                paths.push(PathBuf::from(p.to_string()));
                            }
                        }
                    }
                }
            }
            if paths.is_empty() {
                return Bool::NO;
            }
            with_mac_app(|app| {
                for p in &paths {
                    let _ = app.session.open_file(p);
                }
                app.sync_floating_windows();
                app.refresh_chrome();
                app.invalidate_all_canvases();
            });
            Bool::YES
        }
    }

    impl RussetHomeView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let b = self.bounds();
            let w = b.size.width;
            let h = b.size.height;
            let header_h = 44.0;
            let sidebar_w = 176.0;

            // Main background (#1E1E1E)
            NSColor::colorWithSRGBRed_green_blue_alpha(0.118, 0.118, 0.118, 1.0).setFill();
            NSBezierPath::fillRect(b);

            // Top Header Strip (#262626)
            NSColor::colorWithSRGBRed_green_blue_alpha(0.149, 0.149, 0.149, 1.0).setFill();
            NSBezierPath::fillRect(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, header_h)));
            NSColor::colorWithSRGBRed_green_blue_alpha(0.08, 0.08, 0.08, 1.0).setFill();
            NSBezierPath::fillRect(NSRect::new(NSPoint::new(0.0, header_h - 1.0), NSSize::new(w, 1.0)));

            // Left "Ru" Russet burnished-copper monogram badge (28x28)
            let badge_rc = NSRect::new(NSPoint::new(14.0, 8.0), NSSize::new(28.0, 28.0));
            let badge_p = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(badge_rc, 5.0, 5.0);
            NSColor::colorWithSRGBRed_green_blue_alpha(0.169, 0.071, 0.024, 1.0).setFill();
            badge_p.fill();
            NSColor::colorWithSRGBRed_green_blue_alpha(0.910, 0.416, 0.173, 1.0).setStroke();
            badge_p.setLineWidth(1.5);
            badge_p.stroke();
            draw_text_centered(
                "Ru",
                NSRect::new(NSPoint::new(14.0, 13.0), NSSize::new(28.0, 18.0)),
                13.0,
                true,
                NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.541, 0.298, 1.0),
            );

            // Right magnifying glass search icon
            let sx = w - 34.0;
            let sy = 13.0;
            NSColor::colorWithSRGBRed_green_blue_alpha(0.76, 0.76, 0.76, 1.0).setStroke();
            let lens = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
                NSPoint::new(sx, sy),
                NSSize::new(12.0, 12.0),
            ));
            lens.setLineWidth(1.5);
            lens.stroke();
            let handle = NSBezierPath::bezierPath();
            handle.setLineWidth(1.6);
            handle.moveToPoint(NSPoint::new(sx + 10.5, sy + 10.5));
            handle.lineToPoint(NSPoint::new(sx + 15.5, sy + 15.5));
            handle.stroke();

            // Left Sidebar (#1C1C1C)
            NSColor::colorWithSRGBRed_green_blue_alpha(0.110, 0.110, 0.110, 1.0).setFill();
            NSBezierPath::fillRect(NSRect::new(
                NSPoint::new(0.0, header_h),
                NSSize::new(sidebar_w, (h - header_h).max(0.0)),
            ));

            // "New file" Spectrum blue pill button
            let new_btn_rc = NSRect::new(NSPoint::new(16.0, header_h + 28.0), NSSize::new(82.0, 30.0));
            let new_pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(new_btn_rc, 15.0, 15.0);
            NSColor::colorWithSRGBRed_green_blue_alpha(0.078, 0.451, 0.902, 1.0).setFill();
            new_pill.fill();
            draw_text_centered(
                "New file",
                NSRect::new(NSPoint::new(16.0, header_h + 35.0), NSSize::new(82.0, 17.0)),
                12.5,
                true,
                NSColor::whiteColor(),
            );

            // "Open" sidebar action
            draw_text_left(
                "Open",
                NSRect::new(NSPoint::new(28.0, header_h + 72.0), NSSize::new(120.0, 20.0)),
                12.5,
                true,
                NSColor::colorWithSRGBRed_green_blue_alpha(0.88, 0.88, 0.88, 1.0),
            );

            // Divider
            NSColor::colorWithSRGBRed_green_blue_alpha(0.20, 0.20, 0.20, 1.0).setFill();
            NSBezierPath::fillRect(NSRect::new(
                NSPoint::new(16.0, header_h + 106.0),
                NSSize::new(sidebar_w - 32.0, 1.0),
            ));

            // Active "Home" nav item with crisp white left indicator bar + house icon
            let nav_y = header_h + 124.0;
            NSColor::whiteColor().setFill();
            NSBezierPath::fillRect(NSRect::new(NSPoint::new(14.0, nav_y + 2.0), NSSize::new(2.5, 16.0)));
            // Mini vector house icon
            let hx = 26.0;
            let hy = nav_y + 3.0;
            let roof = NSBezierPath::bezierPath();
            roof.moveToPoint(NSPoint::new(hx, hy + 6.5));
            roof.lineToPoint(NSPoint::new(hx + 6.5, hy + 1.0));
            roof.lineToPoint(NSPoint::new(hx + 13.0, hy + 6.5));
            roof.lineToPoint(NSPoint::new(hx + 11.0, hy + 6.5));
            roof.lineToPoint(NSPoint::new(hx + 11.0, hy + 13.0));
            roof.lineToPoint(NSPoint::new(hx + 8.0, hy + 13.0));
            roof.lineToPoint(NSPoint::new(hx + 8.0, hy + 9.0));
            roof.lineToPoint(NSPoint::new(hx + 5.0, hy + 9.0));
            roof.lineToPoint(NSPoint::new(hx + 5.0, hy + 13.0));
            roof.lineToPoint(NSPoint::new(hx + 2.0, hy + 13.0));
            roof.lineToPoint(NSPoint::new(hx + 2.0, hy + 6.5));
            roof.closePath();
            NSColor::whiteColor().setFill();
            roof.fill();
            draw_text_left(
                "Home",
                NSRect::new(NSPoint::new(46.0, nav_y + 2.0), NSSize::new(110.0, 18.0)),
                12.5,
                true,
                NSColor::whiteColor(),
            );

            // Main content area: "Welcome to Russet"
            let main_x = sidebar_w;
            let main_w = (w - sidebar_w).max(320.0);
            draw_text_centered(
                "Welcome to Russet",
                NSRect::new(NSPoint::new(main_x, header_h + 44.0), NSSize::new(main_w, 30.0)),
                22.0,
                false,
                NSColor::colorWithSRGBRed_green_blue_alpha(0.90, 0.90, 0.90, 1.0),
            );

            // Large centered dashed drop zone (exact Photoshop 2026 proportion)
            let dz_w = (main_w - 110.0).clamp(320.0, 1020.0);
            let dz_h = 264.0;
            let dz_x = main_x + (main_w - dz_w) * 0.5;
            let dz_y = header_h + 94.0;
            let dz_rc = NSRect::new(NSPoint::new(dz_x, dz_y), NSSize::new(dz_w, dz_h));

            let is_drag = self.ivars().drag_active.get();
            if is_drag {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.11, 0.17, 0.25, 1.0).setFill();
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.141, 0.141, 0.141, 1.0).setFill();
            }
            let dz_path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(dz_rc, 4.0, 4.0);
            dz_path.fill();

            if is_drag {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.149, 0.502, 0.922, 1.0).setStroke();
                dz_path.setLineWidth(1.8);
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.45, 0.45, 0.45, 1.0).setStroke();
                dz_path.setLineWidth(1.1);
            }
            let dash: [f64; 2] = [4.0, 3.0];
            unsafe {
                dz_path.setLineDash_count_phase(dash.as_ptr(), 2, 0.0);
            }
            dz_path.stroke();

            // Stacked photos + downward arrow vector icon inside drop zone
            let cx = dz_x + dz_w * 0.5;
            let cy = dz_y + 98.0;
            let icon_col = if is_drag {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.32, 0.66, 1.0, 1.0)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.62, 0.62, 0.62, 1.0)
            };
            icon_col.setStroke();

            // Back stacked card edges
            let back1 = NSBezierPath::bezierPath();
            back1.setLineWidth(1.5);
            back1.moveToPoint(NSPoint::new(cx - 24.0, cy - 26.0));
            back1.lineToPoint(NSPoint::new(cx + 24.0, cy - 26.0));
            back1.moveToPoint(NSPoint::new(cx - 18.0, cy - 32.0));
            back1.lineToPoint(NSPoint::new(cx + 18.0, cy - 32.0));
            back1.stroke();

            // Front photo frame
            let frame = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                NSRect::new(NSPoint::new(cx - 32.0, cy - 20.0), NSSize::new(64.0, 44.0)),
                2.0,
                2.0,
            );
            frame.setLineWidth(1.6);
            frame.stroke();

            // Mountain silhouette + sun circle inside frame
            let sun = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
                NSPoint::new(cx + 10.0, cy - 12.0),
                NSSize::new(9.0, 9.0),
            ));
            sun.setLineWidth(1.5);
            sun.stroke();
            let mtn = NSBezierPath::bezierPath();
            mtn.setLineWidth(1.5);
            mtn.moveToPoint(NSPoint::new(cx - 31.0, cy + 16.0));
            mtn.lineToPoint(NSPoint::new(cx - 12.0, cy - 2.0));
            mtn.lineToPoint(NSPoint::new(cx + 2.0, cy + 12.0));
            mtn.lineToPoint(NSPoint::new(cx + 12.0, cy + 3.0));
            mtn.lineToPoint(NSPoint::new(cx + 31.0, cy + 18.0));
            mtn.stroke();

            // Downward drop arrow emerging from bottom center
            let arr = NSBezierPath::bezierPath();
            arr.setLineWidth(1.8);
            arr.moveToPoint(NSPoint::new(cx, cy + 16.0));
            arr.lineToPoint(NSPoint::new(cx, cy + 38.0));
            arr.moveToPoint(NSPoint::new(cx - 7.0, cy + 31.0));
            arr.lineToPoint(NSPoint::new(cx, cy + 38.0));
            arr.lineToPoint(NSPoint::new(cx + 7.0, cy + 31.0));
            arr.stroke();

            // "Drag and drop a file"
            draw_text_centered(
                "Drag and drop a file",
                NSRect::new(NSPoint::new(dz_x, dz_y + 158.0), NSSize::new(dz_w, 22.0)),
                14.0,
                true,
                NSColor::colorWithSRGBRed_green_blue_alpha(0.95, 0.95, 0.95, 1.0),
            );

            // "Or select one from your computer to get started." with blue "select one"
            let line_y = dz_y + 183.0;
            let prefix = "Or ";
            let link = "select one";
            let suffix = " from your computer to get started.";
            let total_w = 278.0;
            let lx = cx - total_w * 0.5;
            draw_text_left(
                prefix,
                NSRect::new(NSPoint::new(lx, line_y), NSSize::new(22.0, 18.0)),
                11.5,
                false,
                NSColor::colorWithSRGBRed_green_blue_alpha(0.75, 0.75, 0.75, 1.0),
            );
            draw_text_left(
                link,
                NSRect::new(NSPoint::new(lx + 18.0, line_y), NSSize::new(62.0, 18.0)),
                11.5,
                true,
                NSColor::colorWithSRGBRed_green_blue_alpha(0.22, 0.56, 0.98, 1.0),
            );
            draw_text_left(
                suffix,
                NSRect::new(NSPoint::new(lx + 77.0, line_y), NSSize::new(220.0, 18.0)),
                11.5,
                false,
                NSColor::colorWithSRGBRed_green_blue_alpha(0.75, 0.75, 0.75, 1.0),
            );

            // Recent Files strip below the drop zone (when user has recent files)
            let recents: Vec<(String, String)> = with_mac_app(|app| {
                app.session
                    .recent_files
                    .items
                    .iter()
                    .take(8)
                    .map(|r| (r.name.clone(), r.dims.clone()))
                    .collect()
            })
            .unwrap_or_default();

            if !recents.is_empty() && dz_y + dz_h + 70.0 < h {
                let ry = dz_y + dz_h + 26.0;
                draw_text_left(
                    "RECENT",
                    NSRect::new(NSPoint::new(dz_x, ry), NSSize::new(200.0, 16.0)),
                    10.5,
                    true,
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.62, 0.62, 0.62, 1.0),
                );
                let cols = ((dz_w / 196.0).floor() as usize).clamp(1, 5);
                let cw = ((dz_w - (cols.saturating_sub(1) as f64) * 12.0) / cols as f64).min(210.0);
                for (idx, (name, dims)) in recents.iter().enumerate() {
                    let col = idx % cols;
                    let row = idx / cols;
                    let cx0 = dz_x + col as f64 * (cw + 12.0);
                    let cy0 = ry + 22.0 + row as f64 * 66.0;
                    if cy0 + 56.0 > h - 12.0 {
                        break;
                    }
                    let card_rc = NSRect::new(NSPoint::new(cx0, cy0), NSSize::new(cw, 54.0));
                    let cp = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(card_rc, 5.0, 5.0);
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.16, 0.16, 0.16, 1.0).setFill();
                    cp.fill();
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.25, 0.25, 0.25, 1.0).setStroke();
                    cp.setLineWidth(1.0);
                    cp.stroke();
                    draw_text_left(
                        name,
                        NSRect::new(NSPoint::new(cx0 + 10.0, cy0 + 10.0), NSSize::new(cw - 20.0, 17.0)),
                        12.0,
                        true,
                        NSColor::whiteColor(),
                    );
                    draw_text_left(
                        dims,
                        NSRect::new(NSPoint::new(cx0 + 10.0, cy0 + 30.0), NSSize::new(cw - 20.0, 15.0)),
                        10.5,
                        false,
                        NSColor::colorWithSRGBRed_green_blue_alpha(0.62, 0.62, 0.62, 1.0),
                    );
                }
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let p = self.convertPoint_fromView(event.locationInWindow(), None);
            let b = self.bounds();
            let w = b.size.width;
            let header_h = 44.0;
            let sidebar_w = 176.0;

            // Top-left "Ru" monogram toggles back to Workspace if any document is open
            if p.x >= 10.0 && p.x <= 46.0 && p.y >= 4.0 && p.y <= 40.0 {
                with_mac_app(|app| {
                    if !app.session.tabs.is_empty() {
                        app.session.set_home_visible(false);
                        app.refresh_chrome();
                        app.invalidate_all_canvases();
                    }
                });
                return;
            }

            // Top-right search magnifying glass
            if p.x >= w - 44.0 && p.y <= header_h {
                with_mac_app(|app| {
                    app.dispatch_command("ps.edit.search");
                });
                return;
            }

            // Left sidebar "New file" blue pill
            if p.x >= 12.0 && p.x <= 120.0 && p.y >= header_h + 22.0 && p.y <= header_h + 62.0 {
                with_mac_app(|app| {
                    app.open_new_document_window();
                });
                return;
            }

            // Left sidebar "Open"
            if p.x >= 12.0 && p.x <= 150.0 && p.y >= header_h + 64.0 && p.y <= header_h + 100.0 {
                with_mac_app(|app| {
                    app.open_file_dialog();
                });
                return;
            }

            // Center dashed drop zone click -> Open file picker
            let main_w = (w - sidebar_w).max(320.0);
            let dz_w = (main_w - 110.0).clamp(320.0, 1020.0);
            let dz_h = 264.0;
            let dz_x = sidebar_w + (main_w - dz_w) * 0.5;
            let dz_y = header_h + 94.0;
            if p.x >= dz_x && p.x <= dz_x + dz_w && p.y >= dz_y && p.y <= dz_y + dz_h {
                with_mac_app(|app| {
                    app.open_file_dialog();
                });
                return;
            }

            // Recent file card click
            let ry = dz_y + dz_h + 26.0;
            if p.y >= ry + 22.0 && p.x >= dz_x && p.x <= dz_x + dz_w {
                let cols = ((dz_w / 196.0).floor() as usize).clamp(1, 5);
                let cw = ((dz_w - (cols.saturating_sub(1) as f64) * 12.0) / cols as f64).min(210.0);
                let col = ((p.x - dz_x) / (cw + 12.0)).floor() as usize;
                let row = ((p.y - (ry + 22.0)) / 66.0).floor() as usize;
                if col < cols {
                    let idx = row * cols + col;
                    let target_path = with_mac_app(|app| {
                        app.session.recent_files.items.get(idx).map(|r| r.path.clone())
                    })
                    .flatten();
                    if let Some(path) = target_path {
                        with_mac_app(|app| {
                            let _ = app.session.open_file(&path);
                            app.sync_floating_windows();
                            app.refresh_chrome();
                            app.invalidate_all_canvases();
                        });
                    }
                }
            }
        }
    }
);

pub fn create_home_view(mtm: MainThreadMarker, frame: NSRect) -> Retained<RussetHomeView> {
    let this = mtm.alloc::<RussetHomeView>().set_ivars(HomeViewIvars {
        drag_active: Cell::new(false),
    });
    let view: Retained<RussetHomeView> = unsafe { msg_send![super(this), initWithFrame: frame] };
    unsafe {
        let types = NSArray::from_slice(&[NSPasteboardTypeFileURL]);
        view.registerForDraggedTypes(&types);
    }
    view
}

// ── 2. Photoshop 2026 New Document Window (`NativeNewDocPanel`) ─────────────────────────────────

pub struct PresetGridIvars {
    pub presets: RefCell<Vec<NewDocPreset>>,
    pub selected_id: RefCell<String>,
    pub header_text: RefCell<String>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetPresetGridView"]
    #[ivars = PresetGridIvars]
    pub struct RussetPresetGridView;

    impl RussetPresetGridView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let b = self.bounds();
            NSColor::colorWithSRGBRed_green_blue_alpha(0.118, 0.118, 0.118, 1.0).setFill();
            NSBezierPath::fillRect(b);

            let header = self.ivars().header_text.borrow().clone();
            draw_text_left(
                &header,
                NSRect::new(NSPoint::new(16.0, 12.0), NSSize::new(b.size.width - 32.0, 16.0)),
                10.5,
                true,
                NSColor::colorWithSRGBRed_green_blue_alpha(0.65, 0.65, 0.65, 1.0),
            );

            let presets = self.ivars().presets.borrow();
            let sel_id = self.ivars().selected_id.borrow().clone();

            if presets.is_empty() {
                draw_text_left(
                    "No presets in this tab yet. Click the Save Preset icon on the right to save one.",
                    NSRect::new(NSPoint::new(16.0, 44.0), NSSize::new(b.size.width - 32.0, 22.0)),
                    12.0,
                    false,
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.55, 0.55, 0.55, 1.0),
                );
                return;
            }

            let cols = 4usize;
            let tile_w = 142.0;
            let tile_h = 136.0;
            let gap = 10.0;
            let pad_x = 16.0;
            let pad_y = 36.0;

            for (idx, p) in presets.iter().enumerate() {
                let col = idx % cols;
                let row = idx / cols;
                let tx = pad_x + col as f64 * (tile_w + gap);
                let ty = pad_y + row as f64 * (tile_h + gap);
                let rc = NSRect::new(NSPoint::new(tx, ty), NSSize::new(tile_w, tile_h));
                let is_sel = p.id == sel_id;

                // Tile background (subtle dark card)
                if is_sel {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.145, 0.157, 0.176, 1.0).setFill();
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.118, 0.118, 0.118, 1.0).setFill();
                }
                let card = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rc, 2.0, 2.0);
                card.fill();

                if is_sel {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.149, 0.502, 0.922, 1.0).setStroke();
                    card.setLineWidth(2.0);
                    card.stroke();

                    let inner = NSBezierPath::bezierPathWithRect(NSRect::new(
                        NSPoint::new(tx + 2.5, ty + 2.5),
                        NSSize::new(tile_w - 5.0, tile_h - 5.0),
                    ));
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.45, 0.72, 1.0, 0.55).setStroke();
                    inner.setLineWidth(0.75);
                    let dash: [f64; 2] = [2.0, 2.0];
                    unsafe {
                        inner.setLineDash_count_phase(dash.as_ptr(), 2, 0.0);
                    }
                    inner.stroke();
                }

                // Draw Photoshop 2026 proportional wireframe icon (Clipboard or Folded-Corner + Crosshair)
                let icon_cx = tx + tile_w * 0.5;
                let icon_cy = ty + 48.0;
                NSColor::colorWithSRGBRed_green_blue_alpha(0.68, 0.68, 0.68, 1.0).setStroke();

                if p.is_clipboard {
                    // Clipboard outline with top clip clamp
                    let bw = 46.0;
                    let bh = 58.0;
                    let bx = icon_cx - bw * 0.5;
                    let by = icon_cy - bh * 0.5 + 3.0;
                    let board = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                        NSRect::new(NSPoint::new(bx, by), NSSize::new(bw, bh)),
                        3.0,
                        3.0,
                    );
                    board.setLineWidth(1.4);
                    board.stroke();
                    let clip = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                        NSRect::new(NSPoint::new(icon_cx - 11.0, by - 4.0), NSSize::new(22.0, 8.0)),
                        2.5,
                        2.5,
                    );
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.145, 0.157, 0.176, 1.0).setFill();
                    clip.fill();
                    clip.setLineWidth(1.4);
                    clip.stroke();
                } else {
                    let aspect = p.aspect_ratio();
                    let max_w = 56.0;
                    let max_h = 52.0;
                    let (pw, ph) = if aspect >= max_w / max_h {
                        (max_w, (max_w / aspect).clamp(24.0, max_h))
                    } else {
                        ((max_h * aspect).clamp(26.0, max_w), max_h)
                    };
                    let px = icon_cx - pw * 0.5;
                    let py = icon_cy - ph * 0.5 + 3.0;
                    let fold = 10.0f64.min(pw * 0.3).min(ph * 0.3);

                    // Top-left crosshair crop marks (exact Photoshop 2026 icon)
                    let crop = NSBezierPath::bezierPath();
                    crop.setLineWidth(1.4);
                    crop.moveToPoint(NSPoint::new(px - 10.0, py));
                    crop.lineToPoint(NSPoint::new(px - 3.5, py));
                    crop.moveToPoint(NSPoint::new(px, py - 10.0));
                    crop.lineToPoint(NSPoint::new(px, py - 3.5));
                    crop.stroke();

                    // Document polygon with folded top-right corner
                    let page = NSBezierPath::bezierPath();
                    page.setLineWidth(1.4);
                    page.moveToPoint(NSPoint::new(px, py));
                    page.lineToPoint(NSPoint::new(px + pw - fold, py));
                    page.lineToPoint(NSPoint::new(px + pw, py + fold));
                    page.lineToPoint(NSPoint::new(px + pw, py + ph));
                    page.lineToPoint(NSPoint::new(px, py + ph));
                    page.closePath();
                    page.stroke();

                    // Fold crease
                    let crease = NSBezierPath::bezierPath();
                    crease.setLineWidth(1.2);
                    crease.moveToPoint(NSPoint::new(px + pw - fold, py));
                    crease.lineToPoint(NSPoint::new(px + pw - fold, py + fold));
                    crease.lineToPoint(NSPoint::new(px + pw, py + fold));
                    crease.stroke();
                }

                // Preset title + subtitle
                draw_text_centered(
                    &p.name,
                    NSRect::new(NSPoint::new(tx + 6.0, ty + 90.0), NSSize::new(tile_w - 12.0, 17.0)),
                    11.5,
                    true,
                    NSColor::whiteColor(),
                );
                draw_text_centered(
                    &p.subtitle(),
                    NSRect::new(NSPoint::new(tx + 4.0, ty + 109.0), NSSize::new(tile_w - 8.0, 15.0)),
                    9.8,
                    false,
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.68, 0.68, 0.68, 1.0),
                );
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let pt = self.convertPoint_fromView(event.locationInWindow(), None);
            let cols = 4usize;
            let tile_w = 142.0;
            let tile_h = 136.0;
            let gap = 10.0;
            let pad_x = 16.0;
            let pad_y = 36.0;
            if pt.x < pad_x || pt.y < pad_y {
                return;
            }
            let col = ((pt.x - pad_x) / (tile_w + gap)).floor() as usize;
            let row = ((pt.y - pad_y) / (tile_h + gap)).floor() as usize;
            if col >= cols {
                return;
            }
            let idx = row * cols + col;
            let chosen = self.ivars().presets.borrow().get(idx).cloned();
            if let Some(preset) = chosen {
                let is_double = event.clickCount() >= 2;
                with_mac_app(|app| {
                    app.new_doc_select_preset(&preset);
                    if is_double {
                        app.new_doc_commit_create();
                    }
                });
            }
        }
    }
);

pub struct NewDocTargetIvars;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetNewDocTarget"]
    #[ivars = NewDocTargetIvars]
    pub struct RussetNewDocTarget;

    impl RussetNewDocTarget {
        #[unsafe(method(tabClicked:))]
        fn tab_clicked(&self, sender: &NSButton) {
            let idx = sender.tag().max(0) as usize;
            if let Some(&cat) = NewDocCategory::ALL.get(idx) {
                with_mac_app(|app| app.new_doc_select_category(cat));
            }
        }

        #[unsafe(method(filterChanged:))]
        fn filter_changed(&self, _sender: &AnyObject) {
            with_mac_app(|app| app.new_doc_refresh_grid());
        }

        #[unsafe(method(unitChanged:))]
        fn unit_changed(&self, sender: &NSPopUpButton) {
            let idx = sender.indexOfSelectedItem().max(0) as usize;
            if let Some(&u) = DimensionUnit::ALL.get(idx) {
                with_mac_app(|app| app.new_doc_set_unit(u));
            }
        }

        #[unsafe(method(resUnitChanged:))]
        fn res_unit_changed(&self, sender: &NSPopUpButton) {
            let idx = sender.indexOfSelectedItem().max(0) as usize;
            if let Some(&ru) = ResolutionUnit::ALL.get(idx) {
                with_mac_app(|app| app.new_doc_set_res_unit(ru));
            }
        }

        #[unsafe(method(portraitClicked:))]
        fn portrait_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| app.new_doc_set_orientation(false));
        }

        #[unsafe(method(landscapeClicked:))]
        fn landscape_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| app.new_doc_set_orientation(true));
        }

        #[unsafe(method(artboardsToggled:))]
        fn artboards_toggled(&self, _sender: &AnyObject) {
            with_mac_app(|app| app.new_doc_sync_draft_from_fields());
        }

        #[unsafe(method(bgChanged:))]
        fn bg_changed(&self, _sender: &AnyObject) {
            with_mac_app(|app| app.new_doc_sync_draft_from_fields());
        }

        #[unsafe(method(bgColorChanged:))]
        fn bg_color_changed(&self, _sender: &AnyObject) {
            with_mac_app(|app| app.new_doc_custom_color_picked());
        }

        #[unsafe(method(bgSwatchClicked:))]
        fn bg_swatch_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| {
                if let Some(nd) = app.new_doc_panel.as_ref() {
                    nd.bg_color_well.activate(true);
                }
            });
        }

        #[unsafe(method(advancedToggled:))]
        fn advanced_toggled(&self, _sender: &AnyObject) {
            with_mac_app(|app| app.new_doc_toggle_advanced());
        }

        #[unsafe(method(savePresetClicked:))]
        fn save_preset_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| app.new_doc_save_preset());
        }

        #[unsafe(method(closeClicked:))]
        fn close_clicked(&self, _sender: &AnyObject) {
            super::close_new_doc_panel_safe();
        }

        #[unsafe(method(createClicked:))]
        fn create_clicked(&self, _sender: &AnyObject) {
            with_mac_app(|app| app.new_doc_commit_create());
        }
    }
);

pub struct NativeNewDocPanel {
    pub panel: Retained<NSPanel>,
    #[allow(dead_code)]
    pub target: Retained<RussetNewDocTarget>,
    pub category: NewDocCategory,
    pub clipboard_probe: Option<ClipboardImageProbe>,
    pub draft: NewDocDraft,
    pub tab_buttons: Vec<(NewDocCategory, Retained<NSButton>, Retained<NSView>)>,
    pub grid_view: Retained<RussetPresetGridView>,
    pub filter_field: Retained<NSTextField>,
    pub name_field: Retained<NSTextField>,
    pub width_field: Retained<NSTextField>,
    pub height_field: Retained<NSTextField>,
    pub unit_popup: Retained<NSPopUpButton>,
    pub portrait_btn: Retained<NSButton>,
    pub landscape_btn: Retained<NSButton>,
    pub artboards_chk: Retained<NSButton>,
    pub res_field: Retained<NSTextField>,
    pub res_unit_popup: Retained<NSPopUpButton>,
    pub mode_popup: Retained<NSPopUpButton>,
    pub depth_popup: Retained<NSPopUpButton>,
    pub bg_popup: Retained<NSPopUpButton>,
    pub bg_color_well: Retained<NSColorWell>,
    pub bg_swatch_box: Retained<NSBox>,
    pub adv_toggle_btn: Retained<NSButton>,
    pub adv_container: Retained<NSView>,
    pub profile_popup: Retained<NSPopUpButton>,
    pub par_popup: Retained<NSPopUpButton>,
}

pub fn build_native_new_doc_panel(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    default_name: String,
    clipboard_probe: Option<ClipboardImageProbe>,
) -> NativeNewDocPanel {
    let w = 960.0;
    let h = 640.0;
    let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h));
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        rect,
        NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
        NSBackingStoreType::Buffered,
        false,
    );
    panel.setTitle(&NSString::from_str("New Document"));
    panel.setMovable(true);
    panel.setFloatingPanel(false);
    panel.setHidesOnDeactivate(false);
    panel.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.118, 0.118, 0.118, 1.0,
    )));
    if let Some(dark) = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) } {
        panel.setAppearance(Some(&dark));
    }

    let target: Retained<RussetNewDocTarget> = {
        let this = mtm
            .alloc::<RussetNewDocTarget>()
            .set_ivars(NewDocTargetIvars);
        unsafe { msg_send![super(this), init] }
    };

    let content = NSView::initWithFrame(NSView::alloc(mtm), rect);
    content.setWantsLayer(true);

    // ── Top Category Tab Bar (y = h - 44 .. h) ──────────────────────────────────────────────
    let tab_bar = make_colored_box(
        mtm,
        NSRect::new(NSPoint::new(0.0, h - 44.0), NSSize::new(w, 44.0)),
        (0.149, 0.149, 0.149, 1.0),
    );
    let tab_sep = make_colored_box(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, 1.0)),
        (0.22, 0.22, 0.22, 1.0),
    );
    tab_bar.addSubview(&tab_sep);

    let mut tab_buttons = Vec::new();
    let mut tx = 18.0;
    for (idx, &cat) in NewDocCategory::ALL.iter().enumerate() {
        let label = if cat == NewDocCategory::Recent {
            format!("◷ {}", cat.label())
        } else {
            cat.label().to_string()
        };
        let bw = (label.len() as f64 * 7.6 + 18.0).max(52.0);
        let btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(tx, 6.0), NSSize::new(bw, 32.0)),
        );
        btn.setTitle(&NSString::from_str(&label));
        btn.setBordered(false);
        btn.setFont(Some(&NSFont::boldSystemFontOfSize(12.0)));
        btn.setTag(idx as isize);
        unsafe {
            btn.setTarget(Some(&*target));
            btn.setAction(Some(sel!(tabClicked:)));
        }
        tab_bar.addSubview(&btn);

        let underline = make_colored_box(
            mtm,
            NSRect::new(NSPoint::new(tx + 4.0, 0.0), NSSize::new(bw - 8.0, 2.5)),
            (1.0, 1.0, 1.0, 1.0),
        );
        underline.setHidden(cat != NewDocCategory::Recent);
        tab_bar.addSubview(&underline);

        tab_buttons.push((cat, btn, underline));
        tx += bw + 8.0;
    }
    content.addSubview(&tab_bar);

    // ── Left Preset Tile Grid + Search Bar (x = 0 .. 636) ───────────────────────────────────
    let left_w = 636.0;
    let body_h = h - 44.0;
    let scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 56.0), NSSize::new(left_w, body_h - 56.0)),
    );
    scroll.setHasVerticalScroller(true);
    scroll.setDrawsBackground(true);
    scroll.setBackgroundColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.118, 0.118, 0.118, 1.0,
    ));

    let grid_view: Retained<RussetPresetGridView> = {
        let this = mtm
            .alloc::<RussetPresetGridView>()
            .set_ivars(PresetGridIvars {
                presets: RefCell::new(Vec::new()),
                selected_id: RefCell::new(String::new()),
                header_text: RefCell::new("YOUR RECENT ITEMS (0)".to_string()),
            });
        unsafe {
            msg_send![
                super(this),
                initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(left_w - 14.0, 520.0))
            ]
        }
    };
    scroll.setDocumentView(Some(&grid_view));
    content.addSubview(&scroll);

    // Bottom filter bar in left pane
    let filter_bar = make_colored_box(
        mtm,
        NSRect::new(NSPoint::new(16.0, 12.0), NSSize::new(left_w - 32.0, 34.0)),
        (0.145, 0.145, 0.145, 1.0),
    );
    let filter_field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(10.0, 6.0), NSSize::new(left_w - 122.0, 22.0)),
    );
    filter_field.setPlaceholderString(Some(&NSString::from_str(
        "Filter presets (e.g. 1080, A4, iPhone, 4K)...",
    )));
    filter_field.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    unsafe {
        filter_field.setTarget(Some(&*target));
        filter_field.setAction(Some(sel!(filterChanged:)));
    }
    filter_bar.addSubview(&filter_field);

    let go_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(left_w - 102.0, 5.0), NSSize::new(56.0, 24.0)),
    );
    go_btn.setTitle(&NSString::from_str("Go"));
    unsafe {
        go_btn.setTarget(Some(&*target));
        go_btn.setAction(Some(sel!(filterChanged:)));
    }
    filter_bar.addSubview(&go_btn);
    content.addSubview(&filter_bar);

    // ── Right PRESET DETAILS Sidebar (x = 636 .. 960) ───────────────────────────────────────
    let right_x = left_w;
    let right_w = w - left_w;
    let right_bg = make_colored_box(
        mtm,
        NSRect::new(NSPoint::new(right_x, 0.0), NSSize::new(right_w, body_h)),
        (0.157, 0.157, 0.157, 1.0),
    );
    let vsep = make_colored_box(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, body_h)),
        (0.22, 0.22, 0.22, 1.0),
    );
    right_bg.addSubview(&vsep);

    let mut y = body_h - 26.0;
    let hdr = make_label(
        mtm,
        "PRESET DETAILS",
        NSRect::new(NSPoint::new(18.0, y), NSSize::new(220.0, 16.0)),
        10.5,
        true,
    );
    hdr.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.65, 0.65, 0.65, 1.0,
    )));
    right_bg.addSubview(&hdr);

    // Name input + Save Preset button
    y -= 32.0;
    let name_field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(18.0, y), NSSize::new(right_w - 68.0, 24.0)),
    );
    name_field.setStringValue(&NSString::from_str(&default_name));
    name_field.setFont(Some(&NSFont::systemFontOfSize(13.0)));
    right_bg.addSubview(&name_field);

    let save_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(
            NSPoint::new(right_w - 44.0, y - 1.0),
            NSSize::new(28.0, 26.0),
        ),
    );
    save_btn.setTitle(&NSString::from_str("⇩"));
    save_btn.setToolTip(Some(&NSString::from_str("Save Preset to Saved tab")));
    unsafe {
        save_btn.setTarget(Some(&*target));
        save_btn.setAction(Some(sel!(savePresetClicked:)));
    }
    right_bg.addSubview(&save_btn);

    // Width + Units
    y -= 26.0;
    right_bg.addSubview(&make_muted_label(mtm, "Width", 18.0, y, 80.0));
    y -= 24.0;
    let width_field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(18.0, y), NSSize::new(86.0, 22.0)),
    );
    width_field.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    right_bg.addSubview(&width_field);

    let unit_popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(
            NSPoint::new(112.0, y - 1.0),
            NSSize::new(right_w - 130.0, 24.0),
        ),
        false,
    );
    for u in DimensionUnit::ALL {
        unit_popup.addItemWithTitle(&NSString::from_str(u.label()));
    }
    unsafe {
        unit_popup.setTarget(Some(&*target));
        unit_popup.setAction(Some(sel!(unitChanged:)));
    }
    right_bg.addSubview(&unit_popup);

    // Height + Orientation + Artboards
    y -= 24.0;
    right_bg.addSubview(&make_muted_label(mtm, "Height", 18.0, y, 80.0));
    right_bg.addSubview(&make_muted_label(mtm, "Orientation", 114.0, y, 80.0));
    right_bg.addSubview(&make_muted_label(mtm, "Artboards", 204.0, y, 80.0));

    y -= 24.0;
    let height_field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(18.0, y), NSSize::new(86.0, 22.0)),
    );
    height_field.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    right_bg.addSubview(&height_field);

    let portrait_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(114.0, y - 1.0), NSSize::new(34.0, 24.0)),
    );
    portrait_btn.setTitle(&NSString::from_str("▯"));
    portrait_btn.setToolTip(Some(&NSString::from_str("Portrait orientation")));
    unsafe {
        portrait_btn.setTarget(Some(&*target));
        portrait_btn.setAction(Some(sel!(portraitClicked:)));
    }
    right_bg.addSubview(&portrait_btn);

    let landscape_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(152.0, y - 1.0), NSSize::new(34.0, 24.0)),
    );
    landscape_btn.setTitle(&NSString::from_str("▭"));
    landscape_btn.setToolTip(Some(&NSString::from_str("Landscape orientation")));
    unsafe {
        landscape_btn.setTarget(Some(&*target));
        landscape_btn.setAction(Some(sel!(landscapeClicked:)));
    }
    right_bg.addSubview(&landscape_btn);

    let artboards_chk = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(204.0, y + 1.0), NSSize::new(24.0, 20.0)),
    );
    artboards_chk.setButtonType(NSButtonType::Switch);
    artboards_chk.setTitle(&NSString::from_str(""));
    unsafe {
        artboards_chk.setTarget(Some(&*target));
        artboards_chk.setAction(Some(sel!(artboardsToggled:)));
    }
    right_bg.addSubview(&artboards_chk);

    // Resolution + Pixels/Inch
    y -= 26.0;
    right_bg.addSubview(&make_muted_label(mtm, "Resolution", 18.0, y, 100.0));
    y -= 24.0;
    let res_field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(18.0, y), NSSize::new(86.0, 22.0)),
    );
    res_field.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    right_bg.addSubview(&res_field);

    let res_unit_popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(
            NSPoint::new(112.0, y - 1.0),
            NSSize::new(right_w - 130.0, 24.0),
        ),
        false,
    );
    for ru in ResolutionUnit::ALL {
        res_unit_popup.addItemWithTitle(&NSString::from_str(ru.label()));
    }
    unsafe {
        res_unit_popup.setTarget(Some(&*target));
        res_unit_popup.setAction(Some(sel!(resUnitChanged:)));
    }
    right_bg.addSubview(&res_unit_popup);

    // Color Mode + Bit Depth
    y -= 26.0;
    right_bg.addSubview(&make_muted_label(mtm, "Color Mode", 18.0, y, 120.0));
    y -= 24.0;
    let mode_popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(18.0, y - 1.0), NSSize::new(178.0, 24.0)),
        false,
    );
    for cm in ColorModeChoice::ALL {
        mode_popup.addItemWithTitle(&NSString::from_str(cm.label()));
    }
    right_bg.addSubview(&mode_popup);

    let depth_popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(
            NSPoint::new(204.0, y - 1.0),
            NSSize::new(right_w - 222.0, 24.0),
        ),
        false,
    );
    for d in BitDepthChoice::ALL {
        depth_popup.addItemWithTitle(&NSString::from_str(d.label()));
    }
    right_bg.addSubview(&depth_popup);

    // Background Contents + Color Swatch
    y -= 26.0;
    right_bg.addSubview(&make_muted_label(
        mtm,
        "Background Contents",
        18.0,
        y,
        180.0,
    ));
    y -= 24.0;
    let bg_popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(
            NSPoint::new(18.0, y - 1.0),
            NSSize::new(right_w - 76.0, 24.0),
        ),
        false,
    );
    for bg in BackgroundChoice::ALL {
        bg_popup.addItemWithTitle(&NSString::from_str(bg.label()));
    }
    unsafe {
        bg_popup.setTarget(Some(&*target));
        bg_popup.setAction(Some(sel!(bgChanged:)));
    }
    right_bg.addSubview(&bg_popup);

    let bg_color_well = NSColorWell::initWithFrame(
        NSColorWell::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
    );
    bg_color_well.setColor(&NSColor::whiteColor());
    bg_color_well.setHidden(true);
    unsafe {
        bg_color_well.setTarget(Some(&*target));
        bg_color_well.setAction(Some(sel!(bgColorChanged:)));
    }
    right_bg.addSubview(&bg_color_well);

    let bg_swatch_box = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(right_w - 46.0, y), NSSize::new(26.0, 22.0)),
    );
    bg_swatch_box.setBoxType(NSBoxType::Custom);
    bg_swatch_box.setCornerRadius(2.0);
    bg_swatch_box.setBorderWidth(1.0);
    bg_swatch_box.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.55, 0.56, 0.60, 0.95,
    ));
    bg_swatch_box.setFillColor(&NSColor::whiteColor());
    right_bg.addSubview(&bg_swatch_box);

    let bg_swatch_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(right_w - 46.0, y), NSSize::new(26.0, 22.0)),
    );
    bg_swatch_btn.setBordered(false);
    bg_swatch_btn.setTitle(&NSString::from_str(""));
    bg_swatch_btn.setToolTip(Some(&NSString::from_str("Choose Background Color")));
    unsafe {
        bg_swatch_btn.setTarget(Some(&*target));
        bg_swatch_btn.setAction(Some(sel!(bgSwatchClicked:)));
    }
    right_bg.addSubview(&bg_swatch_btn);

    // Collapsible Advanced Options
    y -= 30.0;
    let adv_toggle_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(14.0, y), NSSize::new(180.0, 20.0)),
    );
    adv_toggle_btn.setBordered(false);
    adv_toggle_btn.setAlignment(NSTextAlignment::Left);
    adv_toggle_btn.setTitle(&NSString::from_str("▸ Advanced Options"));
    adv_toggle_btn.setFont(Some(&NSFont::boldSystemFontOfSize(11.5)));
    unsafe {
        adv_toggle_btn.setTarget(Some(&*target));
        adv_toggle_btn.setAction(Some(sel!(advancedToggled:)));
    }
    right_bg.addSubview(&adv_toggle_btn);

    let adv_container = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, y - 112.0), NSSize::new(right_w, 108.0)),
    );
    adv_container.addSubview(&make_muted_label(mtm, "Color Profile", 18.0, 88.0, 140.0));
    let profile_popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(18.0, 60.0), NSSize::new(right_w - 36.0, 24.0)),
        false,
    );
    for cp in ColorProfileChoice::ALL {
        profile_popup.addItemWithTitle(&NSString::from_str(cp.label()));
    }
    adv_container.addSubview(&profile_popup);

    adv_container.addSubview(&make_muted_label(
        mtm,
        "Pixel Aspect Ratio",
        18.0,
        36.0,
        160.0,
    ));
    let par_popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(18.0, 8.0), NSSize::new(right_w - 36.0, 24.0)),
        false,
    );
    for par in PixelAspectRatioChoice::ALL {
        par_popup.addItemWithTitle(&NSString::from_str(par.label()));
    }
    adv_container.addSubview(&par_popup);
    adv_container.setHidden(true);
    right_bg.addSubview(&adv_container);

    // Bottom-right Close + Create buttons
    let close_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(right_w - 186.0, 16.0), NSSize::new(78.0, 30.0)),
    );
    close_btn.setTitle(&NSString::from_str("Close"));
    close_btn.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    unsafe {
        close_btn.setTarget(Some(&*target));
        close_btn.setAction(Some(sel!(closeClicked:)));
    }
    right_bg.addSubview(&close_btn);

    let create_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(right_w - 98.0, 16.0), NSSize::new(82.0, 30.0)),
    );
    create_btn.setTitle(&NSString::from_str("Create"));
    create_btn.setKeyEquivalent(&NSString::from_str("\r"));
    create_btn.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.149, 0.502, 0.922, 1.0,
    )));
    unsafe {
        create_btn.setTarget(Some(&*target));
        create_btn.setAction(Some(sel!(createClicked:)));
    }
    right_bg.addSubview(&create_btn);

    content.addSubview(&right_bg);
    panel.setContentView(Some(&content));

    // Center over parent window
    let pf = parent.frame();
    let px = pf.origin.x + (pf.size.width - w) * 0.5;
    let py = pf.origin.y + (pf.size.height - h) * 0.5;
    panel.setFrameOrigin(NSPoint::new(px.max(40.0), py.max(40.0)));
    panel.makeKeyAndOrderFront(None);

    let mut draft = NewDocDraft {
        name: default_name,
        ..Default::default()
    };
    if let Some(cb) = clipboard_probe {
        draft.apply_preset(&cb.to_preset());
    }

    let nd = NativeNewDocPanel {
        panel,
        target,
        category: NewDocCategory::Recent,
        clipboard_probe,
        draft,
        tab_buttons,
        grid_view,
        filter_field,
        name_field,
        width_field,
        height_field,
        unit_popup,
        portrait_btn,
        landscape_btn,
        artboards_chk,
        res_field,
        res_unit_popup,
        mode_popup,
        depth_popup,
        bg_popup,
        bg_color_well,
        bg_swatch_box,
        adv_toggle_btn,
        adv_container,
        profile_popup,
        par_popup,
    };
    nd.push_draft_to_controls();
    nd
}

impl NativeNewDocPanel {
    pub fn push_draft_to_controls(&self) {
        self.width_field
            .setStringValue(&NSString::from_str(&format_dim(self.draft.width)));
        self.height_field
            .setStringValue(&NSString::from_str(&format_dim(self.draft.height)));
        if let Some(idx) = DimensionUnit::ALL
            .iter()
            .position(|&u| u == self.draft.unit)
        {
            self.unit_popup.selectItemAtIndex(idx as isize);
        }
        self.res_field
            .setStringValue(&NSString::from_str(&format_dim(self.draft.resolution)));
        if let Some(idx) = ResolutionUnit::ALL
            .iter()
            .position(|&r| r == self.draft.res_unit)
        {
            self.res_unit_popup.selectItemAtIndex(idx as isize);
        }
        self.artboards_chk.setState(if self.draft.artboards {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        let land = self.draft.is_landscape();
        let active_tint = NSColor::colorWithSRGBRed_green_blue_alpha(0.149, 0.502, 0.922, 1.0);
        let muted_tint = NSColor::colorWithSRGBRed_green_blue_alpha(0.68, 0.68, 0.68, 1.0);
        self.portrait_btn
            .setContentTintColor(Some(if !land { &active_tint } else { &muted_tint }));
        self.landscape_btn
            .setContentTintColor(Some(if land { &active_tint } else { &muted_tint }));

        if let Some(idx) = ColorModeChoice::ALL
            .iter()
            .position(|&m| m == self.draft.color_mode)
        {
            self.mode_popup.selectItemAtIndex(idx as isize);
        }
        if let Some(idx) = BitDepthChoice::ALL
            .iter()
            .position(|&d| d == self.draft.depth)
        {
            self.depth_popup.selectItemAtIndex(idx as isize);
        }
        if let Some(idx) = BackgroundChoice::ALL
            .iter()
            .position(|&b| b == self.draft.background)
        {
            self.bg_popup.selectItemAtIndex(idx as isize);
        }
        let c = self.draft.custom_bg;
        let col = NSColor::colorWithSRGBRed_green_blue_alpha(
            c[0] as f64 / 255.0,
            c[1] as f64 / 255.0,
            c[2] as f64 / 255.0,
            1.0,
        );
        self.bg_color_well.setColor(&col);
        self.bg_swatch_box.setFillColor(&col);
        self.adv_container.setHidden(!self.draft.advanced_expanded);
        self.adv_toggle_btn
            .setTitle(&NSString::from_str(if self.draft.advanced_expanded {
                "▾ Advanced Options"
            } else {
                "▸ Advanced Options"
            }));
    }

    pub fn pull_controls_to_draft(&mut self) {
        self.draft.name = self.name_field.stringValue().to_string();
        if let Ok(w) = self
            .width_field
            .stringValue()
            .to_string()
            .trim()
            .parse::<f64>()
        {
            if w > 0.0 {
                self.draft.width = w;
            }
        }
        if let Ok(h) = self
            .height_field
            .stringValue()
            .to_string()
            .trim()
            .parse::<f64>()
        {
            if h > 0.0 {
                self.draft.height = h;
            }
        }
        if let Ok(r) = self
            .res_field
            .stringValue()
            .to_string()
            .trim()
            .parse::<f64>()
        {
            if r > 0.0 {
                self.draft.resolution = r;
            }
        }
        self.draft.artboards = self.artboards_chk.state() == NSControlStateValueOn;
        if let Some(&m) =
            ColorModeChoice::ALL.get(self.mode_popup.indexOfSelectedItem().max(0) as usize)
        {
            self.draft.color_mode = m;
        }
        if let Some(&d) =
            BitDepthChoice::ALL.get(self.depth_popup.indexOfSelectedItem().max(0) as usize)
        {
            self.draft.depth = d;
        }
        if let Some(&b) =
            BackgroundChoice::ALL.get(self.bg_popup.indexOfSelectedItem().max(0) as usize)
        {
            self.draft.background = b;
        }
        if let Some(&cp) =
            ColorProfileChoice::ALL.get(self.profile_popup.indexOfSelectedItem().max(0) as usize)
        {
            self.draft.profile = cp;
        }
        if let Some(&par) =
            PixelAspectRatioChoice::ALL.get(self.par_popup.indexOfSelectedItem().max(0) as usize)
        {
            self.draft.par = par;
        }
        if let Some(srgb) = self
            .bg_color_well
            .color()
            .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        {
            self.draft.custom_bg = [
                (srgb.redComponent() * 255.0).round().clamp(0.0, 255.0) as u8,
                (srgb.greenComponent() * 255.0).round().clamp(0.0, 255.0) as u8,
                (srgb.blueComponent() * 255.0).round().clamp(0.0, 255.0) as u8,
            ];
        }
    }

    pub fn update_grid(&self, presets: Vec<NewDocPreset>) {
        let count = presets.len();
        let rows = count.div_ceil(4).max(1);
        let grid_h = (36.0 + rows as f64 * 146.0 + 20.0).max(520.0);
        let cur_w = self.grid_view.frame().size.width;
        self.grid_view.setFrameSize(NSSize::new(cur_w, grid_h));
        *self.grid_view.ivars().header_text.borrow_mut() = self.category.section_header(count);
        *self.grid_view.ivars().selected_id.borrow_mut() = self.draft.selected_preset_id.clone();
        *self.grid_view.ivars().presets.borrow_mut() = presets;
        self.grid_view.setNeedsDisplay(true);

        let white = NSColor::whiteColor();
        let muted = NSColor::colorWithSRGBRed_green_blue_alpha(0.66, 0.66, 0.66, 1.0);
        for (cat, btn, underline) in &self.tab_buttons {
            let active = *cat == self.category;
            underline.setHidden(!active);
            btn.setContentTintColor(Some(if active { &white } else { &muted }));
        }
    }
}

fn make_colored_box(
    mtm: MainThreadMarker,
    frame: NSRect,
    rgba: (f64, f64, f64, f64),
) -> Retained<NSView> {
    let v = NSView::initWithFrame(NSView::alloc(mtm), frame);
    v.setWantsLayer(true);
    let col = NSColor::colorWithSRGBRed_green_blue_alpha(rgba.0, rgba.1, rgba.2, rgba.3);
    unsafe {
        let layer: *mut AnyObject = msg_send![&*v, layer];
        if !layer.is_null() {
            let cg = col.CGColor();
            let _: () = msg_send![layer, setBackgroundColor: &*cg];
        }
    }
    v
}

fn make_muted_label(
    mtm: MainThreadMarker,
    text: &str,
    x: f64,
    y: f64,
    w: f64,
) -> Retained<NSTextField> {
    let lbl = make_label(
        mtm,
        text,
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, 16.0)),
        11.0,
        false,
    );
    lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.72, 0.72, 0.72, 1.0,
    )));
    lbl
}

fn draw_text_left(text: &str, rect: NSRect, size: f64, bold: bool, color: Retained<NSColor>) {
    let font = if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    };
    let s = NSString::from_str(text);
    unsafe {
        let keys: [&NSString; 2] = [NSFontAttributeName, NSForegroundColorAttributeName];
        let vals: [&AnyObject; 2] = [&*font, &*color];
        let attrs: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&keys, &vals);
        let _: () = msg_send![&*s, drawInRect: rect, withAttributes: &*attrs];
    }
}

fn draw_text_centered(text: &str, rect: NSRect, size: f64, bold: bool, color: Retained<NSColor>) {
    let font = if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    };
    let s = NSString::from_str(text);
    unsafe {
        let keys: [&NSString; 2] = [NSFontAttributeName, NSForegroundColorAttributeName];
        let vals: [&AnyObject; 2] = [&*font, &*color];
        let attrs: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&keys, &vals);
        let sz: NSSize = msg_send![&*s, sizeWithAttributes: &*attrs];
        let dx = ((rect.size.width - sz.width) * 0.5).max(0.0);
        let pt = NSPoint::new(rect.origin.x + dx, rect.origin.y);
        let _: () = msg_send![&*s, drawAtPoint: pt, withAttributes: &*attrs];
    }
}
