//! Native macOS AppKit movable modeless `NSPanel` DialogRenderer (all 80 `DialogSpec` dialogs)
//! AND native movable borderless `About Russet` Spectrum card (drag to move, click-in/out & Esc to close).

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, AnyThread, DeclaredClass, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSBackingStoreType,
    NSBezelStyle, NSBox, NSBoxType, NSButton, NSButtonType, NSColor, NSColorWell,
    NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventType, NSFont, NSImage,
    NSImageScaling, NSImageView, NSPanel, NSPopUpButton, NSSlider, NSTextAlignment, NSTextField,
    NSView, NSWindow, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSData, NSPoint, NSRect, NSSize, NSString};

use russet_ui_core::{ActiveDialogState, ControlValue, DialogControl, SpectrumDark};

use super::{close_about_panel_safe, dismiss_splash_now, MacActionTarget};

const SPLASH_JPG: &[u8] = include_bytes!("../../assets/russet_splash.jpg");

pub struct AboutPanelIvars {
    pub is_splash: bool,
    pub is_closing: Cell<bool>,
    pub pending_drag_down: RefCell<Option<Retained<NSEvent>>>,
}

define_class!(
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetAboutPanel"]
    #[ivars = AboutPanelIvars]
    pub struct RussetAboutPanel;

    impl RussetAboutPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            false
        }

        #[unsafe(method(resignKeyWindow))]
        fn resign_key_window(&self) {
            let _: () = unsafe { msg_send![super(self), resignKeyWindow] };
            if !self.ivars().is_splash && !self.ivars().is_closing.get() {
                close_about_panel_safe();
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if event.keyCode() == 53 {
                if self.ivars().is_splash {
                    dismiss_splash_now();
                } else {
                    close_about_panel_safe();
                }
                return;
            }
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }

        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            match event.r#type() {
                NSEventType::LeftMouseDown => {
                    *self.ivars().pending_drag_down.borrow_mut() = Some(event.retain());
                }
                NSEventType::LeftMouseDragged => {
                    let drag_down = {
                        let guard = self.ivars().pending_drag_down.borrow();
                        if let Some(down) = guard.as_ref() {
                            let dx = event.locationInWindow().x - down.locationInWindow().x;
                            let dy = event.locationInWindow().y - down.locationInWindow().y;
                            if dx.hypot(dy) >= 3.0 {
                                Some(down.clone())
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };
                    if let Some(down) = drag_down {
                        *self.ivars().pending_drag_down.borrow_mut() = None;
                        self.performWindowDragWithEvent(&down);
                        return;
                    }
                }
                NSEventType::LeftMouseUp => {
                    let was_plain_click = self.ivars().pending_drag_down.borrow_mut().take().is_some();
                    if was_plain_click {
                        if self.ivars().is_splash {
                            dismiss_splash_now();
                        } else {
                            close_about_panel_safe();
                        }
                        return;
                    }
                }
                _ => {}
            }
            let _: () = unsafe { msg_send![super(self), sendEvent: event] };
        }
    }
);

/// Builds the native macOS startup splash card (floating, shown until app is ready, then fades out).
pub fn create_splash_panel(mtm: MainThreadMarker, gpu_summary: &str) -> Retained<RussetAboutPanel> {
    let panel = create_card_panel(mtm, gpu_summary, true);
    panel.setLevel(3); // NSFloatingWindowLevel
    panel.setAlphaValue(1.0);
    panel
}

/// Builds the native macOS movable borderless `About Russet` card.
pub fn create_about_panel(mtm: MainThreadMarker, gpu_summary: &str) -> Retained<RussetAboutPanel> {
    create_card_panel(mtm, gpu_summary, false)
}

fn create_card_panel(
    mtm: MainThreadMarker,
    gpu_summary: &str,
    is_splash: bool,
) -> Retained<RussetAboutPanel> {
    let w = 640.0;
    let h = 470.0;
    let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h));
    let this = mtm.alloc::<RussetAboutPanel>().set_ivars(AboutPanelIvars {
        is_splash,
        is_closing: Cell::new(false),
        pending_drag_down: RefCell::new(None),
    });
    let panel: Retained<RussetAboutPanel> = unsafe {
        msg_send![
            super(this),
            initWithContentRect: rect,
            styleMask: NSWindowStyleMask::Borderless,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    panel.setMovable(true);
    panel.setMovableByWindowBackground(true);
    panel.setHasShadow(true);
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.13, 0.14, 0.16, 0.98,
    )));
    if let Some(dark) = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) } {
        panel.setAppearance(Some(&dark));
    }

    let content = NSView::initWithFrame(NSView::alloc(mtm), rect);
    content.setWantsLayer(true);

    // Embedded Photato Man artwork
    let img_rect = NSRect::new(NSPoint::new(20.0, h - 346.0), NSSize::new(600.0, 326.0));
    let data = NSData::with_bytes(SPLASH_JPG);
    if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
        let iv = NSImageView::initWithFrame(NSImageView::alloc(mtm), img_rect);
        iv.setImage(Some(&img));
        iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        content.addSubview(&iv);
    }

    let title = make_label(
        mtm,
        "Russet — Photato on Rust",
        NSRect::new(NSPoint::new(22.0, 92.0), NSSize::new(596.0, 26.0)),
        18.0,
        true,
    );
    content.addSubview(&title);

    let ver = make_label(
        mtm,
        &format!(
            "Version {}  ·  Native macOS AppKit + {}  ·  718 PS 27.2.0 Commands",
            env!("CARGO_PKG_VERSION"),
            gpu_summary
        ),
        NSRect::new(NSPoint::new(22.0, 68.0), NSSize::new(596.0, 20.0)),
        11.5,
        false,
    );
    content.addSubview(&ver);

    let sub = make_label(
        mtm,
        "100% Pure Rust  ·  Zero Electron  ·  Zero WebView  ·  MIT OR Apache-2.0",
        NSRect::new(NSPoint::new(22.0, 46.0), NSSize::new(596.0, 18.0)),
        11.0,
        false,
    );
    content.addSubview(&sub);

    let foot_text = if is_splash {
        "© 2026 FI Forensic Intelligence, Ltd.  ·  Starting workspace..."
    } else {
        "© 2026 FI Forensic Intelligence, Ltd.  ·  Click anywhere or press Esc to close · Drag to move"
    };
    let foot = make_label(
        mtm,
        foot_text,
        NSRect::new(NSPoint::new(22.0, 18.0), NSSize::new(596.0, 16.0)),
        10.0,
        false,
    );
    foot.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.60, 0.62, 0.66, 1.0,
    )));
    content.addSubview(&foot);

    panel.setContentView(Some(&content));
    panel.center();
    panel
}

/// Holds a live native macOS movable `NSPanel` built dynamically from any `DialogSpec`.
pub struct NativeDialogPanel {
    pub panel: Retained<NSPanel>,
    pub value_labels: Vec<(String, Retained<NSTextField>, &'static str, u8)>,
    pub control_keys: Vec<String>,
}

/// Dynamically builds a native macOS `DarkAqua` movable `NSPanel` for ANY of Russet's 80 dialogs.
pub fn build_native_dialog_panel(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
) -> NativeDialogPanel {
    let width = dlg.spec.width.max(360.0) as f64;
    let row_h = 30.0;
    let footer_h = 52.0;
    let top_pad = 16.0;
    let rows_h = (dlg.spec.controls.len() as f64) * row_h + 12.0;
    let height = (top_pad + rows_h + footer_h).clamp(150.0, 620.0);

    let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        rect,
        style,
        NSBackingStoreType::Buffered,
        false,
    );
    panel.setTitle(&NSString::from_str(dlg.spec.title));
    panel.setMovable(true);
    panel.setFloatingPanel(false);
    panel.setHidesOnDeactivate(false);
    let bg = SpectrumDark::PANEL.to_f64_rgba();
    panel.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        bg.0, bg.1, bg.2, bg.3,
    )));
    if let Some(dark) = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) } {
        panel.setAppearance(Some(&dark));
    }

    let content = NSView::initWithFrame(NSView::alloc(mtm), rect);
    let mut y = height - top_pad;
    let mut value_labels = Vec::new();
    let mut control_keys = Vec::new();

    for ctrl in &dlg.spec.controls {
        y -= row_h;
        match *ctrl {
            DialogControl::Slider {
                key,
                label,
                min,
                max,
                default,
                unit,
                decimals,
            } => {
                let val = dlg.float(key, default);
                let idx = control_keys.len();
                control_keys.push(key.to_string());

                let lbl = make_label(
                    mtm,
                    label,
                    NSRect::new(NSPoint::new(16.0, y + 4.0), NSSize::new(124.0, 20.0)),
                    12.0,
                    false,
                );
                content.addSubview(&lbl);

                let sl = NSSlider::initWithFrame(
                    NSSlider::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(142.0, y + 3.0),
                        NSSize::new(width - 224.0, 22.0),
                    ),
                );
                sl.setMinValue(min);
                sl.setMaxValue(max);
                sl.setDoubleValue(val);
                sl.setContinuous(true);
                sl.setTag(idx as isize);
                unsafe {
                    sl.setTarget(Some(target));
                    sl.setAction(Some(sel!(dialogSliderChanged:)));
                }
                content.addSubview(&sl);

                let vtxt = format!("{:.*} {}", decimals as usize, val, unit);
                let vlbl = make_label(
                    mtm,
                    vtxt.trim(),
                    NSRect::new(NSPoint::new(width - 76.0, y + 4.0), NSSize::new(62.0, 20.0)),
                    11.5,
                    false,
                );
                vlbl.setAlignment(NSTextAlignment::Right);
                content.addSubview(&vlbl);
                value_labels.push((key.to_string(), vlbl, unit, decimals));
            }
            DialogControl::IntField {
                key,
                label,
                min,
                max,
                default,
                unit,
            } => {
                let val = dlg.int(key, default);
                let idx = control_keys.len();
                control_keys.push(key.to_string());

                let lbl = make_label(
                    mtm,
                    label,
                    NSRect::new(NSPoint::new(16.0, y + 4.0), NSSize::new(136.0, 20.0)),
                    12.0,
                    false,
                );
                content.addSubview(&lbl);

                if (max - min) <= 500 {
                    let sl = NSSlider::initWithFrame(
                        NSSlider::alloc(mtm),
                        NSRect::new(
                            NSPoint::new(154.0, y + 3.0),
                            NSSize::new(width - 236.0, 22.0),
                        ),
                    );
                    sl.setMinValue(min as f64);
                    sl.setMaxValue(max as f64);
                    sl.setDoubleValue(val as f64);
                    sl.setContinuous(true);
                    sl.setTag(idx as isize);
                    unsafe {
                        sl.setTarget(Some(target));
                        sl.setAction(Some(sel!(dialogIntSliderChanged:)));
                    }
                    content.addSubview(&sl);

                    let vtxt = format!("{val} {unit}");
                    let vlbl = make_label(
                        mtm,
                        vtxt.trim(),
                        NSRect::new(NSPoint::new(width - 76.0, y + 4.0), NSSize::new(62.0, 20.0)),
                        11.5,
                        false,
                    );
                    vlbl.setAlignment(NSTextAlignment::Right);
                    content.addSubview(&vlbl);
                    value_labels.push((key.to_string(), vlbl, unit, 0));
                } else {
                    let tf = NSTextField::initWithFrame(
                        NSTextField::alloc(mtm),
                        NSRect::new(NSPoint::new(156.0, y + 3.0), NSSize::new(110.0, 22.0)),
                    );
                    tf.setStringValue(&NSString::from_str(&val.to_string()));
                    tf.setTag(idx as isize);
                    unsafe {
                        tf.setTarget(Some(target));
                        tf.setAction(Some(sel!(dialogIntTextChanged:)));
                    }
                    content.addSubview(&tf);
                    if !unit.is_empty() {
                        let u = make_label(
                            mtm,
                            unit,
                            NSRect::new(NSPoint::new(272.0, y + 4.0), NSSize::new(40.0, 20.0)),
                            11.5,
                            false,
                        );
                        content.addSubview(&u);
                    }
                }
            }
            DialogControl::Toggle {
                key,
                label,
                default,
            } => {
                let val = dlg.bool(key, default);
                let idx = control_keys.len();
                control_keys.push(key.to_string());
                let cb = NSButton::initWithFrame(
                    NSButton::alloc(mtm),
                    NSRect::new(NSPoint::new(16.0, y + 4.0), NSSize::new(width - 32.0, 20.0)),
                );
                cb.setButtonType(NSButtonType::Switch);
                cb.setTitle(&NSString::from_str(label));
                cb.setState(if val {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
                cb.setTag(idx as isize);
                unsafe {
                    cb.setTarget(Some(target));
                    cb.setAction(Some(sel!(dialogToggleChanged:)));
                }
                content.addSubview(&cb);
            }
            DialogControl::Dropdown {
                key,
                label,
                options,
                default,
            } => {
                let val = dlg.choice(key, default);
                let idx = control_keys.len();
                control_keys.push(key.to_string());

                let lbl = make_label(
                    mtm,
                    label,
                    NSRect::new(NSPoint::new(16.0, y + 4.0), NSSize::new(136.0, 20.0)),
                    12.0,
                    false,
                );
                content.addSubview(&lbl);

                let pop = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(154.0, y + 2.0),
                        NSSize::new(width - 172.0, 24.0),
                    ),
                    false,
                );
                for opt in options {
                    pop.addItemWithTitle(&NSString::from_str(opt));
                }
                pop.selectItemAtIndex(val.min(options.len().saturating_sub(1)) as isize);
                pop.setTag(idx as isize);
                unsafe {
                    pop.setTarget(Some(target));
                    pop.setAction(Some(sel!(dialogDropdownChanged:)));
                }
                content.addSubview(&pop);
            }
            DialogControl::TextField {
                key,
                label,
                default,
            } => {
                let val = dlg.text(key, default);
                let idx = control_keys.len();
                control_keys.push(key.to_string());
                let lbl = make_label(
                    mtm,
                    label,
                    NSRect::new(NSPoint::new(16.0, y + 4.0), NSSize::new(116.0, 20.0)),
                    12.0,
                    false,
                );
                content.addSubview(&lbl);
                let tf = NSTextField::initWithFrame(
                    NSTextField::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(136.0, y + 3.0),
                        NSSize::new(width - 154.0, 22.0),
                    ),
                );
                tf.setStringValue(&NSString::from_str(&val));
                tf.setTag(idx as isize);
                unsafe {
                    tf.setTarget(Some(target));
                    tf.setAction(Some(sel!(dialogTextChanged:)));
                }
                content.addSubview(&tf);
            }
            DialogControl::ColorRgb {
                key,
                label,
                default,
            } => {
                let rgb = dlg.rgb(key, default);
                let idx = control_keys.len();
                control_keys.push(key.to_string());
                let lbl = make_label(
                    mtm,
                    label,
                    NSRect::new(NSPoint::new(16.0, y + 4.0), NSSize::new(136.0, 20.0)),
                    12.0,
                    false,
                );
                content.addSubview(&lbl);
                let cw = NSColorWell::initWithFrame(
                    NSColorWell::alloc(mtm),
                    NSRect::new(NSPoint::new(156.0, y + 2.0), NSSize::new(48.0, 24.0)),
                );
                cw.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    rgb[0] as f64 / 255.0,
                    rgb[1] as f64 / 255.0,
                    rgb[2] as f64 / 255.0,
                    1.0,
                ));
                cw.setTag(idx as isize);
                unsafe {
                    cw.setTarget(Some(target));
                    cw.setAction(Some(sel!(dialogColorChanged:)));
                }
                content.addSubview(&cw);
            }
            DialogControl::InfoText { text } => {
                let lbl = make_label(
                    mtm,
                    text,
                    NSRect::new(NSPoint::new(16.0, y + 4.0), NSSize::new(width - 32.0, 20.0)),
                    11.5,
                    false,
                );
                content.addSubview(&lbl);
            }
            DialogControl::Separator => {
                let sep = NSBox::initWithFrame(
                    NSBox::alloc(mtm),
                    NSRect::new(NSPoint::new(14.0, y + 14.0), NSSize::new(width - 28.0, 1.0)),
                );
                sep.setBoxType(NSBoxType::Separator);
                content.addSubview(&sep);
            }
        }
    }

    // Footer separator + Preview toggle + Cancel / OK buttons
    let fsep = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, footer_h - 4.0), NSSize::new(width, 1.0)),
    );
    fsep.setBoxType(NSBoxType::Separator);
    content.addSubview(&fsep);

    if dlg.spec.previewable {
        let pv = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(16.0, 14.0), NSSize::new(96.0, 22.0)),
        );
        pv.setButtonType(NSButtonType::Switch);
        pv.setTitle(&NSString::from_str("Preview"));
        pv.setState(if dlg.preview_enabled {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        unsafe {
            pv.setTarget(Some(target));
            pv.setAction(Some(sel!(dialogPreviewToggled:)));
        }
        content.addSubview(&pv);
    }

    let cancel_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(width - 178.0, 11.0), NSSize::new(76.0, 28.0)),
    );
    cancel_btn.setBezelStyle(NSBezelStyle::Push);
    cancel_btn.setTitle(&NSString::from_str("Cancel"));
    cancel_btn.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    unsafe {
        cancel_btn.setTarget(Some(target));
        cancel_btn.setAction(Some(sel!(dialogCancelClicked:)));
    }
    content.addSubview(&cancel_btn);

    let ok_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(width - 94.0, 11.0), NSSize::new(78.0, 28.0)),
    );
    ok_btn.setBezelStyle(NSBezelStyle::Push);
    ok_btn.setTitle(&NSString::from_str(dlg.spec.ok_label));
    ok_btn.setKeyEquivalent(&NSString::from_str("\r"));
    unsafe {
        ok_btn.setTarget(Some(target));
        ok_btn.setAction(Some(sel!(dialogOkClicked:)));
    }
    content.addSubview(&ok_btn);

    panel.setContentView(Some(&content));
    // Position neatly beside the canvas (right side of parent window) so image stays visible!
    let pf = parent.frame();
    let ox = (pf.origin.x + pf.size.width - width - 300.0).max(pf.origin.x + 64.0);
    let oy = pf.origin.y + (pf.size.height - height) * 0.5;
    panel.setFrameOrigin(NSPoint::new(ox, oy));
    unsafe {
        parent.addChildWindow_ordered(&panel, NSWindowOrderingMode::Above);
    }
    panel.makeKeyAndOrderFront(None);

    NativeDialogPanel {
        panel,
        value_labels,
        control_keys,
    }
}

pub fn update_dialog_value_label(panel: &NativeDialogPanel, key: &str, value: &ControlValue) {
    for (k, lbl, unit, dec) in &panel.value_labels {
        if k == key {
            let txt = match value {
                ControlValue::Float(v) => format!("{:.*} {}", *dec as usize, v, unit),
                ControlValue::Int(v) => format!("{v} {unit}"),
                _ => continue,
            };
            lbl.setStringValue(&NSString::from_str(txt.trim()));
        }
    }
}

pub fn make_label(
    mtm: MainThreadMarker,
    text: &str,
    frame: NSRect,
    size: f64,
    bold: bool,
) -> Retained<NSTextField> {
    let tf = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    tf.setFrame(frame);
    let font = if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    };
    tf.setFont(Some(&font));
    tf.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.92, 0.93, 0.95, 1.0,
    )));
    tf
}

#[allow(dead_code)]
fn _unused_any(_: Option<&AnyObject>) {}
