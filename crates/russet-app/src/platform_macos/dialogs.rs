//! Native macOS AppKit movable modeless `NSPanel` DialogRenderer (all 80 `DialogSpec` dialogs)
//! AND native movable borderless `About Russet` Spectrum card (drag to move, click-in/out & Esc to close).

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, AnyThread, DeclaredClass, MainThreadOnly, Message};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSBackingStoreType,
    NSBezelStyle, NSBezierPath, NSBox, NSBoxType, NSButton, NSButtonType, NSColor, NSColorWell,
    NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventType, NSFont, NSImage,
    NSImageScaling, NSImageView, NSPanel, NSPopUpButton, NSScrollView, NSSlider, NSTextAlignment,
    NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
};
use objc2_foundation::{MainThreadMarker, NSData, NSPoint, NSRect, NSSize, NSString};

use russet_ui_core::{
    build_full_menu_tree, ActiveDialogState, ActiveTool, ControlValue, DialogControl, DialogKind,
    FlowNodeKind, InteractiveCanvasKind, MenuNode, RussetSession, ScriptParamControl,
    ScriptStudioFilter, SpectrumDark, ONBOARDING_STEPS, SETTINGS_CATEGORIES,
};

use super::canvas_view::draw_rgba8_surface;
use super::{
    cancel_dialog_panel_safe, close_about_panel_safe, commit_dialog_panel_safe, dismiss_splash_now,
    handle_dialog_canvas_pointer, with_mac_app, FlippedViewIvars, MacActionTarget,
    RussetFlippedView,
};

const SPLASH_JPG: &[u8] = include_bytes!("../../assets/russet_splash.jpg");
const TOUR_JPG: &[u8] = include_bytes!("../../assets/russet_tour.jpg");
const ICON_PNG: &[u8] = include_bytes!("../../assets/russet_icon_256.png");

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
            if self.ivars().is_splash {
                dismiss_splash_now();
                return;
            }
            if event.keyCode() == 53 {
                close_about_panel_safe();
                return;
            }
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }

        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if self.ivars().is_splash {
                match event.r#type() {
                    NSEventType::LeftMouseDown
                    | NSEventType::RightMouseDown
                    | NSEventType::OtherMouseDown
                    | NSEventType::KeyDown
                    | NSEventType::Pressure
                    | NSEventType::DirectTouch => {
                        dismiss_splash_now();
                        return;
                    }
                    _ => {}
                }
                let _: () = unsafe { msg_send![super(self), sendEvent: event] };
                return;
            }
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
                        close_about_panel_safe();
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
    let w = 660.0;
    let h = 496.0;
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
        0.106, 0.082, 0.075, 0.99,
    )));
    if let Some(dark) = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) } {
        panel.setAppearance(Some(&dark));
    }

    let content = NSView::initWithFrame(NSView::alloc(mtm), rect);
    content.setWantsLayer(true);

    // Warm burnished-copper top accent bar (#E86A2C)
    let accent_bar = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, h - 3.0), NSSize::new(w, 3.0)),
    );
    accent_bar.setBoxType(NSBoxType::Custom);
    accent_bar.setBorderWidth(0.0);
    accent_bar.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.910, 0.416, 0.173, 1.0,
    ));
    content.addSubview(&accent_bar);

    // Bespoke 16:9 Russet mascot hero artwork
    let img_rect = NSRect::new(NSPoint::new(18.0, h - 369.0), NSSize::new(624.0, 351.0));
    let data = NSData::with_bytes(SPLASH_JPG);
    if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
        let iv = NSImageView::initWithFrame(NSImageView::alloc(mtm), img_rect);
        iv.setImage(Some(&img));
        iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        content.addSubview(&iv);
    }

    // Miniature Russet app icon next to title
    let icon_data = NSData::with_bytes(ICON_PNG);
    if let Some(icon_img) = NSImage::initWithData(NSImage::alloc(), &icon_data) {
        let icon_view = NSImageView::initWithFrame(
            NSImageView::alloc(mtm),
            NSRect::new(NSPoint::new(20.0, 66.0), NSSize::new(42.0, 42.0)),
        );
        icon_view.setImage(Some(&icon_img));
        icon_view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        content.addSubview(&icon_view);
    }

    let title = make_label(
        mtm,
        "Russet",
        NSRect::new(NSPoint::new(72.0, 86.0), NSSize::new(110.0, 26.0)),
        20.0,
        true,
    );
    title.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.98, 0.94, 0.90, 1.0,
    )));
    content.addSubview(&title);

    let tagline = make_label(
        mtm,
        "PHOTATO ON RUST",
        NSRect::new(NSPoint::new(152.0, 89.0), NSSize::new(200.0, 18.0)),
        11.0,
        true,
    );
    tagline.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.95, 0.52, 0.27, 1.0,
    )));
    content.addSubview(&tagline);

    let ver = make_label(
        mtm,
        &format!(
            "Version {}  ·  Native macOS AppKit + {}  ·  718 PS 27.2.0 Commands",
            env!("CARGO_PKG_VERSION"),
            gpu_summary
        ),
        NSRect::new(NSPoint::new(72.0, 64.0), NSSize::new(566.0, 18.0)),
        11.5,
        false,
    );
    ver.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.82, 0.78, 0.75, 1.0,
    )));
    content.addSubview(&ver);

    let sub = make_label(
        mtm,
        "100% Pure Rust  ·  Zero Electron  ·  Zero WebView  ·  MIT OR Apache-2.0",
        NSRect::new(NSPoint::new(22.0, 40.0), NSSize::new(616.0, 18.0)),
        11.0,
        false,
    );
    sub.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.72, 0.68, 0.65, 1.0,
    )));
    content.addSubview(&sub);

    let foot_text = if is_splash {
        "© 2026 FI Forensic Intelligence, Ltd.  ·  Starting pure-Rust GPU workspace..."
    } else {
        "© 2026 FI Forensic Intelligence, Ltd.  ·  Click anywhere or press Esc to close  ·  Drag to move"
    };
    let foot = make_label(
        mtm,
        foot_text,
        NSRect::new(NSPoint::new(22.0, 16.0), NSSize::new(616.0, 16.0)),
        10.0,
        false,
    );
    foot.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.58, 0.54, 0.52, 1.0,
    )));
    content.addSubview(&foot);

    panel.setContentView(Some(&content));
    panel.center();
    panel
}

pub struct InteractiveCanvasIvars {
    pub kind: InteractiveCanvasKind,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetInteractiveCanvasView"]
    #[ivars = InteractiveCanvasIvars]
    pub struct RussetInteractiveCanvasView;

    impl RussetInteractiveCanvasView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let w = bounds.size.width.round().max(16.0) as u32;
            let h = bounds.size.height.round().max(16.0) as u32;
            let kind = self.ivars().kind;
            let pixels = with_mac_app(|app| {
                app.session
                    .active_dialog
                    .as_ref()
                    .map(|dlg| dlg.render_interactive_canvas(kind, w, h))
            })
            .flatten();
            if let Some(rgba) = pixels {
                draw_rgba8_surface(&rgba, w, h, bounds);
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.forward_pointer(event, 0);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.forward_pointer(event, 1);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.forward_pointer(event, 2);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.forward_pointer(event, 3);
        }
    }
);

impl RussetInteractiveCanvasView {
    fn forward_pointer(&self, event: &NSEvent, phase: u8) {
        let local = self.convertPoint_fromView(event.locationInWindow(), None);
        let bounds = self.bounds();
        let w = bounds.size.width.round().max(16.0) as u32;
        let h = bounds.size.height.round().max(16.0) as u32;
        handle_dialog_canvas_pointer(
            self.ivars().kind,
            phase,
            local.x as f32,
            local.y as f32,
            w,
            h,
        );
    }

    pub fn new(
        mtm: MainThreadMarker,
        frame: NSRect,
        kind: InteractiveCanvasKind,
    ) -> Retained<Self> {
        let this = mtm
            .alloc::<Self>()
            .set_ivars(InteractiveCanvasIvars { kind });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

pub struct DialogPanelIvars {
    pub is_closing: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetDialogPanel"]
    #[ivars = DialogPanelIvars]
    pub struct RussetDialogPanel;

    impl RussetDialogPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }

        #[unsafe(method(performClose:))]
        fn perform_close(&self, _sender: Option<&AnyObject>) {
            if !self.ivars().is_closing.get() {
                self.ivars().is_closing.set(true);
                cancel_dialog_panel_safe();
            }
        }

        #[unsafe(method(close))]
        fn close_window(&self) {
            let was_closing = self.ivars().is_closing.replace(true);
            let _: () = unsafe { msg_send![super(self), close] };
            if !was_closing {
                cancel_dialog_panel_safe();
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            match event.keyCode() {
                53 => {
                    // Escape -> Cancel dialog
                    if !self.ivars().is_closing.get() {
                        self.ivars().is_closing.set(true);
                        cancel_dialog_panel_safe();
                    }
                    return;
                }
                36 | 76 => {
                    // Return / Enter -> Commit dialog
                    if !self.ivars().is_closing.get() {
                        self.ivars().is_closing.set(true);
                        commit_dialog_panel_safe();
                    }
                    return;
                }
                _ => {}
            }
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }
    }
);

/// Holds a live native macOS movable `NSPanel` built dynamically from any `DialogSpec`.
pub struct NativeDialogPanel {
    pub kind: DialogKind,
    pub panel: Retained<RussetDialogPanel>,
    pub value_labels: Vec<(String, Retained<NSTextField>, &'static str, u8)>,
    pub sliders: Vec<(String, Retained<NSSlider>)>,
    pub toggles: Vec<(String, Retained<NSButton>)>,
    pub dropdowns: Vec<(String, Retained<NSPopUpButton>)>,
    pub color_wells: Vec<(String, Retained<NSColorWell>)>,
    pub control_keys: Vec<String>,
    pub interactive_canvases: Vec<Retained<RussetInteractiveCanvasView>>,
    pub settings_cat: usize,
    pub shortcuts_query: String,
    pub shortcuts_scope: usize,
    pub tour_route: usize,
    pub tour_step: usize,
    pub flowchart_rev: u64,
    pub flowchart_prompt_field: Option<Retained<NSTextField>>,
}

pub struct FlowchartCanvasIvars {
    pub wires: Vec<(f64, f64, f64, f64, bool)>, // (x0, y0, x1, y1, is_variable)
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RussetFlowchartWiresView"]
    #[ivars = FlowchartCanvasIvars]
    pub struct RussetFlowchartWiresView;

    impl RussetFlowchartWiresView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            NSColor::colorWithSRGBRed_green_blue_alpha(0.06, 0.075, 0.11, 1.0).setFill();
            NSBezierPath::fillRect(bounds);

            // Subtle dot grid
            NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.09).setFill();
            let mut y = 20.0;
            while y < bounds.size.height {
                let mut x = 20.0;
                while x < bounds.size.width {
                    NSBezierPath::fillRect(NSRect::new(NSPoint::new(x, y), NSSize::new(1.5, 1.5)));
                    x += 28.0;
                }
                y += 28.0;
            }

            // Smooth cubic Bezier wires
            for &(x0, y0, x1, y1, is_var) in &self.ivars().wires {
                let p = NSBezierPath::bezierPath();
                p.moveToPoint(NSPoint::new(x0, y0));
                let ctrl = ((x1 - x0).abs() * 0.45).max(52.0);
                p.curveToPoint_controlPoint1_controlPoint2(
                    NSPoint::new(x1, y1),
                    NSPoint::new(x0 + ctrl, y0),
                    NSPoint::new(x1 - ctrl, y1),
                );
                p.setLineWidth(if is_var { 2.4 } else { 2.6 });
                if is_var {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.96, 0.74, 0.22, 0.92).setStroke();
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.28, 0.72, 1.0, 0.92).setStroke();
                }
                p.stroke();

                // Small arrow dot at destination
                let dot = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
                    NSPoint::new(x1 - 3.5, y1 - 3.5),
                    NSSize::new(7.0, 7.0),
                ));
                if is_var {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.96, 0.74, 0.22, 1.0).setFill();
                } else {
                    NSColor::colorWithSRGBRed_green_blue_alpha(0.28, 0.72, 1.0, 1.0).setFill();
                }
                dot.fill();
            }
        }
    }
);

fn make_flipped(mtm: MainThreadMarker, frame: NSRect) -> Retained<RussetFlippedView> {
    let this = mtm.alloc::<RussetFlippedView>().set_ivars(FlippedViewIvars);
    unsafe { msg_send![super(this), initWithFrame: frame] }
}

fn create_base_dialog_panel(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    title: &str,
    width: f64,
    height: f64,
) -> (Retained<RussetDialogPanel>, Retained<NSView>) {
    let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
    let this = mtm
        .alloc::<RussetDialogPanel>()
        .set_ivars(DialogPanelIvars {
            is_closing: Cell::new(false),
        });
    let panel: Retained<RussetDialogPanel> = unsafe {
        msg_send![
            super(this),
            initWithContentRect: rect,
            styleMask: style,
            backing: NSBackingStoreType::Buffered,
            defer: false
        ]
    };
    panel.setTitle(&NSString::from_str(title));
    panel.setMovable(true);
    panel.setFloatingPanel(true);
    panel.setLevel(4);
    panel.setHidesOnDeactivate(true);
    unsafe {
        panel.setReleasedWhenClosed(false);
    }
    let bg = SpectrumDark::PANEL.to_f64_rgba();
    panel.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        bg.0, bg.1, bg.2, bg.3,
    )));
    if let Some(dark) = unsafe { NSAppearance::appearanceNamed(NSAppearanceNameDarkAqua) } {
        panel.setAppearance(Some(&dark));
    }
    let content = NSView::initWithFrame(NSView::alloc(mtm), rect);
    let pf = parent.frame();
    let ox = (pf.origin.x + pf.size.width - width - 300.0).max(pf.origin.x + 64.0);
    let oy = pf.origin.y + (pf.size.height - height) * 0.5;
    panel.setFrameOrigin(NSPoint::new(ox, oy));
    (panel, content)
}

fn collect_menu_shortcuts(
    nodes: &[MenuNode],
    prefix: &str,
    out: &mut Vec<(String, String, String)>,
) {
    for n in nodes {
        match n {
            MenuNode::Submenu { label, children } => {
                let next = if prefix.is_empty() {
                    (*label).to_string()
                } else {
                    format!("{prefix} > {label}")
                };
                collect_menu_shortcuts(children, &next, out);
            }
            MenuNode::Item {
                label, shortcut, ..
            } => {
                let sc = if shortcut.is_empty() {
                    String::new()
                } else {
                    format!("⌘{shortcut}")
                };
                out.push(((*label).to_string(), prefix.to_string(), sc));
            }
            MenuNode::MenuBarToggle { .. } | MenuNode::Separator => {}
        }
    }
}

fn build_keyboard_shortcuts_studio(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
) -> NativeDialogPanel {
    let width = 760.0;
    let height = 540.0;
    let (panel, content) =
        create_base_dialog_panel(mtm, parent, "Keyboard Shortcuts and Menus", width, height);

    let mut control_keys = Vec::new();
    let mut dropdowns = Vec::new();
    let query = dlg.text("search", "");
    let scope = dlg.choice("scope", 0);

    // Top bar: Set dropdown, Shortcuts For dropdown, Search field
    let set_lbl = make_label(
        mtm,
        "Set:",
        NSRect::new(NSPoint::new(16.0, height - 36.0), NSSize::new(34.0, 20.0)),
        12.0,
        true,
    );
    content.addSubview(&set_lbl);
    let set_pop = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(52.0, height - 38.0), NSSize::new(178.0, 24.0)),
        false,
    );
    set_pop.addItemWithTitle(&NSString::from_str("Photoshop Defaults"));
    set_pop.addItemWithTitle(&NSString::from_str("Russet Custom"));
    set_pop.selectItemAtIndex(0);
    content.addSubview(&set_pop);

    let for_lbl = make_label(
        mtm,
        "Shortcuts For:",
        NSRect::new(NSPoint::new(244.0, height - 36.0), NSSize::new(92.0, 20.0)),
        12.0,
        false,
    );
    content.addSubview(&for_lbl);

    let scope_idx = control_keys.len();
    control_keys.push("scope".to_string());
    let scope_pop = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(338.0, height - 38.0), NSSize::new(168.0, 24.0)),
        false,
    );
    scope_pop.addItemWithTitle(&NSString::from_str("Application Menus"));
    scope_pop.addItemWithTitle(&NSString::from_str("Tools (65 Tools)"));
    scope_pop.addItemWithTitle(&NSString::from_str("All Shortcuts"));
    scope_pop.selectItemAtIndex(scope.min(2) as isize);
    scope_pop.setTag(scope_idx as isize);
    unsafe {
        scope_pop.setTarget(Some(target));
        scope_pop.setAction(Some(sel!(dialogDropdownChanged:)));
    }
    content.addSubview(&scope_pop);
    dropdowns.push(("scope".to_string(), scope_pop));

    let search_idx = control_keys.len();
    control_keys.push("search".to_string());
    let search_tf = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(520.0, height - 37.0), NSSize::new(224.0, 22.0)),
    );
    search_tf.setPlaceholderString(Some(&NSString::from_str("Search shortcuts (Enter)…")));
    search_tf.setStringValue(&NSString::from_str(&query));
    search_tf.setTag(search_idx as isize);
    unsafe {
        search_tf.setTarget(Some(target));
        search_tf.setAction(Some(sel!(dialogTextChanged:)));
    }
    content.addSubview(&search_tf);

    // Table column header bar
    let hdr_y = height - 68.0;
    let hdr_bg = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(16.0, hdr_y), NSSize::new(width - 32.0, 24.0)),
    );
    hdr_bg.setBoxType(NSBoxType::Custom);
    hdr_bg.setBorderWidth(0.0);
    hdr_bg.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.14, 0.14, 0.16, 1.0,
    ));
    content.addSubview(&hdr_bg);

    for (txt, x, w) in [
        ("Application Menu Command / Tool", 24.0, 310.0),
        ("Menu Group / Category", 342.0, 250.0),
        ("Shortcut", 602.0, 130.0),
    ] {
        let l = make_label(
            mtm,
            txt,
            NSRect::new(NSPoint::new(x, hdr_y + 3.0), NSSize::new(w, 18.0)),
            11.0,
            true,
        );
        l.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.76, 0.78, 0.82, 1.0,
        )));
        content.addSubview(&l);
    }

    // Build filtered rows
    let mut rows: Vec<(String, String, String)> = Vec::new();
    if scope == 0 || scope == 2 {
        let tree = build_full_menu_tree();
        collect_menu_shortcuts(&tree, "", &mut rows);
    }
    if scope == 1 || scope == 2 {
        for group in ActiveTool::GROUPS {
            for &tool in *group {
                rows.push((
                    tool.title().to_string(),
                    "Tools".to_string(),
                    tool.shortcut().to_string(),
                ));
            }
        }
    }
    let q_low = query.trim().to_lowercase();
    if !q_low.is_empty() {
        rows.retain(|(cmd, cat, sc)| {
            cmd.to_lowercase().contains(&q_low)
                || cat.to_lowercase().contains(&q_low)
                || sc.to_lowercase().contains(&q_low)
        });
    }
    let total_shown = rows.len();

    // Scrollable command table
    let scroll_h = height - 132.0;
    let scroll_rect = NSRect::new(
        NSPoint::new(16.0, 56.0),
        NSSize::new(width - 32.0, scroll_h),
    );
    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), scroll_rect);
    scroll.setHasVerticalScroller(true);
    scroll.setDrawsBackground(true);
    scroll.setBackgroundColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.11, 0.11, 0.13, 1.0,
    ));

    let row_h = 22.0;
    let doc_h = ((total_shown as f64) * row_h).max(scroll_h);
    let doc_view = make_flipped(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width - 48.0, doc_h)),
    );
    for (i, (cmd, cat, sc)) in rows.iter().take(800).enumerate() {
        let ry = i as f64 * row_h;
        if i % 2 == 1 {
            let stripe = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(NSPoint::new(0.0, ry), NSSize::new(width - 48.0, row_h)),
            );
            stripe.setBoxType(NSBoxType::Custom);
            stripe.setBorderWidth(0.0);
            stripe.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.145, 0.145, 0.165, 1.0,
            ));
            doc_view.addSubview(&stripe);
        }
        let c_lbl = make_label(
            mtm,
            cmd,
            NSRect::new(NSPoint::new(8.0, ry + 2.0), NSSize::new(310.0, 18.0)),
            11.5,
            false,
        );
        doc_view.addSubview(&c_lbl);
        let g_lbl = make_label(
            mtm,
            cat,
            NSRect::new(NSPoint::new(324.0, ry + 2.0), NSSize::new(252.0, 18.0)),
            11.0,
            false,
        );
        g_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.66, 0.68, 0.72, 1.0,
        )));
        doc_view.addSubview(&g_lbl);
        if !sc.is_empty() {
            let s_lbl = make_label(
                mtm,
                sc,
                NSRect::new(NSPoint::new(584.0, ry + 2.0), NSSize::new(112.0, 18.0)),
                11.5,
                true,
            );
            s_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.42, 0.72, 1.0, 1.0,
            )));
            doc_view.addSubview(&s_lbl);
        }
    }
    scroll.setDocumentView(Some(&doc_view));
    content.addSubview(&scroll);

    // Footer separator & status + buttons
    let fsep = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 48.0), NSSize::new(width, 1.0)),
    );
    fsep.setBoxType(NSBoxType::Separator);
    content.addSubview(&fsep);

    let count_lbl = make_label(
        mtm,
        &format!("Showing {total_shown} shortcuts  ·  Photoshop 27.2.0 Defaults"),
        NSRect::new(NSPoint::new(16.0, 16.0), NSSize::new(340.0, 18.0)),
        11.0,
        false,
    );
    count_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.66, 0.68, 0.72, 1.0,
    )));
    content.addSubview(&count_lbl);

    let reset_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(width - 284.0, 11.0), NSSize::new(98.0, 28.0)),
    );
    reset_btn.setBezelStyle(NSBezelStyle::Push);
    reset_btn.setTitle(&NSString::from_str("Use Default"));
    unsafe {
        reset_btn.setTarget(Some(target));
        reset_btn.setAction(Some(sel!(dialogResetClicked:)));
    }
    content.addSubview(&reset_btn);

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
    ok_btn.setTitle(&NSString::from_str("OK"));
    ok_btn.setKeyEquivalent(&NSString::from_str("\r"));
    unsafe {
        ok_btn.setTarget(Some(target));
        ok_btn.setAction(Some(sel!(dialogOkClicked:)));
    }
    content.addSubview(&ok_btn);

    panel.setContentView(Some(&content));
    panel.makeKeyAndOrderFront(None);

    NativeDialogPanel {
        kind: dlg.spec.kind,
        panel,
        value_labels: Vec::new(),
        sliders: Vec::new(),
        toggles: Vec::new(),
        dropdowns,
        color_wells: Vec::new(),
        control_keys,
        interactive_canvases: Vec::new(),
        settings_cat: 0,
        shortcuts_query: query,
        shortcuts_scope: scope,
        tour_route: 0,
        tour_step: 0,
        flowchart_rev: 0,
        flowchart_prompt_field: None,
    }
}

fn build_settings_studio(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
    preserved_origin: Option<NSPoint>,
) -> NativeDialogPanel {
    let width = 760.0;
    let height = 520.0;
    let cat = dlg
        .settings_category
        .min(SETTINGS_CATEGORIES.len().saturating_sub(1));
    let cat_name = SETTINGS_CATEGORIES[cat];
    let (panel, content) = create_base_dialog_panel(
        mtm,
        parent,
        &format!("Preferences - {cat_name}"),
        width,
        height,
    );
    // Preserve exact user-dragged position across category switches; otherwise center on main window.
    if let Some(origin) = preserved_origin {
        panel.setFrameOrigin(origin);
    } else {
        let pf = parent.frame();
        let cx = pf.origin.x + (pf.size.width - width) * 0.5;
        let cy = pf.origin.y + (pf.size.height - height) * 0.5;
        panel.setFrameOrigin(NSPoint::new(cx, cy));
    }

    let mut value_labels = Vec::new();
    let mut sliders = Vec::new();
    let mut toggles = Vec::new();
    let mut dropdowns = Vec::new();
    let mut control_keys = Vec::new();

    // Left 204px sidebar: all 21 Photoshop 27.2.0 Settings categories
    let side_w = 204.0;
    let side_scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 50.0), NSSize::new(side_w, height - 50.0)),
    );
    side_scroll.setHasVerticalScroller(true);
    side_scroll.setDrawsBackground(true);
    side_scroll.setBackgroundColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.12, 0.12, 0.14, 1.0,
    ));
    let row_h = 24.0;
    let side_doc = make_flipped(
        mtm,
        NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(
                side_w - 14.0,
                (SETTINGS_CATEGORIES.len() as f64) * row_h + 12.0,
            ),
        ),
    );
    for (i, name) in SETTINGS_CATEGORIES.iter().enumerate() {
        let ry = 6.0 + i as f64 * row_h;
        if i == cat {
            let hl = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(
                    NSPoint::new(6.0, ry),
                    NSSize::new(side_w - 22.0, row_h - 2.0),
                ),
            );
            hl.setBoxType(NSBoxType::Custom);
            hl.setBorderWidth(0.0);
            hl.setCornerRadius(4.0);
            hl.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.15, 0.50, 0.92, 0.85,
            ));
            side_doc.addSubview(&hl);
        }
        let btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(
                NSPoint::new(10.0, ry),
                NSSize::new(side_w - 28.0, row_h - 2.0),
            ),
        );
        btn.setBordered(false);
        btn.setAlignment(NSTextAlignment::Left);
        let font = if i == cat {
            NSFont::boldSystemFontOfSize(11.5)
        } else {
            NSFont::systemFontOfSize(11.5)
        };
        btn.setFont(Some(&font));
        btn.setTitle(&NSString::from_str(name));
        btn.setTag(i as isize);
        unsafe {
            btn.setTarget(Some(target));
            btn.setAction(Some(sel!(dialogSettingsCatClicked:)));
        }
        side_doc.addSubview(&btn);
    }
    side_scroll.setDocumentView(Some(&side_doc));
    content.addSubview(&side_scroll);

    // Vertical divider
    let vsep = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(side_w, 50.0), NSSize::new(1.0, height - 50.0)),
    );
    vsep.setBoxType(NSBoxType::Separator);
    content.addSubview(&vsep);

    // Right pane header + controls tailored to the selected category (always sharing real session keys)
    let rx = side_w + 20.0;
    let rw = width - rx - 20.0;
    let hdr = make_label(
        mtm,
        cat_name,
        NSRect::new(NSPoint::new(rx, height - 38.0), NSSize::new(rw, 24.0)),
        15.0,
        true,
    );
    content.addSubview(&hdr);

    let sub = make_label(
        mtm,
        match cat {
            0 => "Core imaging engine, color picker, interpolation, and startup behavior.",
            1 => "Appearance, Spectrum Dark UI theme, global OS menu bar, and in-app menus.",
            2 => "Document tabs, floating windows, auto-collapse docks, and workspace panels.",
            4 => "Scrubby zoom, spring-loaded tool keys, and Adobe modifier behavior.",
            5 => "History states limit and non-linear undo/redo snapshots.",
            8 => "Metal / Vulkan / DirectX 12 GPU compute acceleration and cache tiling.",
            13 => "Default ruler units and pixel/print resolution defaults.",
            14 => "Gridline spacing, guides color, and snapping tolerances.",
            15 => "Adobe .8bf native filter plugins, UXP manifest plugins, and ExtendScript.",
            20 => "Camera Raw Develop Engine defaults (9-stage Photato/Russet pipeline).",
            _ => "Photoshop 27.2.0 compatible preferences persisted across sessions.",
        },
        NSRect::new(NSPoint::new(rx, height - 58.0), NSSize::new(rw, 18.0)),
        11.0,
        false,
    );
    sub.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.66, 0.68, 0.72, 1.0,
    )));
    content.addSubview(&sub);

    // Render all declarative Settings controls cleanly on the right pane
    let mut y = height - 74.0;
    let row_step = 30.0;
    for ctrl in &dlg.spec.controls {
        if matches!(
            ctrl,
            DialogControl::Dropdown {
                key: "category",
                ..
            } | DialogControl::Separator
        ) {
            continue;
        }
        y -= row_step;
        if y < 60.0 {
            break;
        }
        match *ctrl {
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
                    NSRect::new(NSPoint::new(rx, y + 4.0), NSSize::new(165.0, 20.0)),
                    12.0,
                    false,
                );
                content.addSubview(&lbl);
                let pop = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(rx + 170.0, y + 2.0),
                        NSSize::new(rw - 174.0, 24.0),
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
                dropdowns.push((key.to_string(), pop));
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
                    NSRect::new(NSPoint::new(rx, y + 4.0), NSSize::new(rw, 20.0)),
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
                toggles.push((key.to_string(), cb));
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
                    NSRect::new(NSPoint::new(rx, y + 4.0), NSSize::new(165.0, 20.0)),
                    12.0,
                    false,
                );
                content.addSubview(&lbl);
                let sl = NSSlider::initWithFrame(
                    NSSlider::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(rx + 170.0, y + 3.0),
                        NSSize::new(rw - 266.0, 22.0),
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
                sliders.push((key.to_string(), sl));

                let tf = NSTextField::initWithFrame(
                    NSTextField::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(rx + rw - 88.0, y + 3.0),
                        NSSize::new(62.0, 22.0),
                    ),
                );
                tf.setAlignment(NSTextAlignment::Right);
                tf.setFont(Some(&NSFont::systemFontOfSize(11.5)));
                tf.setStringValue(&NSString::from_str(&val.to_string()));
                tf.setTag(idx as isize);
                unsafe {
                    tf.setTarget(Some(target));
                    tf.setAction(Some(sel!(dialogIntTextChanged:)));
                }
                content.addSubview(&tf);
                value_labels.push((key.to_string(), tf, unit, 0));
                if !unit.is_empty() {
                    let ul = make_label(
                        mtm,
                        unit,
                        NSRect::new(
                            NSPoint::new(rx + rw - 24.0, y + 4.0),
                            NSSize::new(24.0, 18.0),
                        ),
                        11.0,
                        false,
                    );
                    content.addSubview(&ul);
                }
            }
            DialogControl::InfoText { text } => {
                let info_lbl = make_label(
                    mtm,
                    text,
                    NSRect::new(NSPoint::new(rx, y + 4.0), NSSize::new(rw, 20.0)),
                    11.0,
                    false,
                );
                info_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.66, 0.70, 0.76, 1.0,
                )));
                content.addSubview(&info_lbl);
            }
            _ => {}
        }
    }

    // Footer: Prev, Next, Reset Defaults, Cancel, OK
    let fsep = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 49.0), NSSize::new(width, 1.0)),
    );
    fsep.setBoxType(NSBoxType::Separator);
    content.addSubview(&fsep);

    let prev_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(16.0, 11.0), NSSize::new(64.0, 28.0)),
    );
    prev_btn.setBezelStyle(NSBezelStyle::Push);
    prev_btn.setTitle(&NSString::from_str("Prev"));
    prev_btn.setTag(cat.saturating_sub(1) as isize);
    unsafe {
        prev_btn.setTarget(Some(target));
        prev_btn.setAction(Some(sel!(dialogSettingsCatClicked:)));
    }
    content.addSubview(&prev_btn);

    let next_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(86.0, 11.0), NSSize::new(64.0, 28.0)),
    );
    next_btn.setBezelStyle(NSBezelStyle::Push);
    next_btn.setTitle(&NSString::from_str("Next"));
    next_btn.setTag((cat + 1).min(SETTINGS_CATEGORIES.len() - 1) as isize);
    unsafe {
        next_btn.setTarget(Some(target));
        next_btn.setAction(Some(sel!(dialogSettingsCatClicked:)));
    }
    content.addSubview(&next_btn);

    let auto_save_lbl = make_label(
        mtm,
        "Changes save automatically",
        NSRect::new(NSPoint::new(164.0, 15.0), NSSize::new(220.0, 18.0)),
        11.0,
        false,
    );
    auto_save_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.58, 0.78, 0.62, 1.0,
    )));
    content.addSubview(&auto_save_lbl);

    let reset_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(width - 332.0, 11.0), NSSize::new(146.0, 28.0)),
    );
    reset_btn.setBezelStyle(NSBezelStyle::Push);
    reset_btn.setTitle(&NSString::from_str("Reset Preferences"));
    unsafe {
        reset_btn.setTarget(Some(target));
        reset_btn.setAction(Some(sel!(dialogResetClicked:)));
    }
    content.addSubview(&reset_btn);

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
    ok_btn.setTitle(&NSString::from_str("OK"));
    ok_btn.setKeyEquivalent(&NSString::from_str("\r"));
    unsafe {
        ok_btn.setTarget(Some(target));
        ok_btn.setAction(Some(sel!(dialogOkClicked:)));
    }
    content.addSubview(&ok_btn);

    panel.setContentView(Some(&content));
    panel.makeKeyAndOrderFront(None);

    NativeDialogPanel {
        kind: dlg.spec.kind,
        panel,
        value_labels,
        sliders,
        toggles,
        dropdowns,
        color_wells: Vec::new(),
        control_keys,
        interactive_canvases: Vec::new(),
        settings_cat: cat,
        shortcuts_query: String::new(),
        shortcuts_scope: 0,
        tour_route: 0,
        tour_step: 0,
        flowchart_rev: 0,
        flowchart_prompt_field: None,
    }
}

fn make_wrapped_label(
    mtm: MainThreadMarker,
    text: &str,
    frame: NSRect,
    size: f64,
    bold: bool,
    rgba: (f64, f64, f64, f64),
) -> Retained<NSTextField> {
    let tf = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    tf.setFrame(frame);
    let font = if bold {
        NSFont::boldSystemFontOfSize(size)
    } else {
        NSFont::systemFontOfSize(size)
    };
    tf.setFont(Some(&font));
    tf.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        rgba.0, rgba.1, rgba.2, rgba.3,
    )));
    tf
}

/// Builds the bespoke warm-obsidian-and-copper `Welcome to Russet` interactive studio tour window.
fn build_welcome_tour_studio(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
) -> NativeDialogPanel {
    let width = 720.0;
    let height = 580.0;
    let tour_route = dlg.choice("tour_route", 0).min(2);
    let route_key = match tour_route {
        1 => Some("switching"),
        2 => Some("beginner"),
        _ => None,
    };
    let steps: Vec<_> = route_key
        .map(|rk| {
            ONBOARDING_STEPS
                .iter()
                .filter(|s| s.route == rk)
                .copied()
                .collect()
        })
        .unwrap_or_default();
    let tour_step = if steps.is_empty() {
        0
    } else {
        dlg.choice("tour_step", 0).min(steps.len() - 1)
    };
    let current = steps.get(tour_step).copied();

    let (panel, content) =
        create_base_dialog_panel(mtm, parent, "Welcome to Russet", width, height);
    // Center gracefully over parent window
    let pf = parent.frame();
    let cx = pf.origin.x + (pf.size.width - width) * 0.5;
    let cy = pf.origin.y + (pf.size.height - height) * 0.5;
    panel.setFrameOrigin(NSPoint::new(cx, cy));
    panel.setMovableByWindowBackground(true);
    panel.setHidesOnDeactivate(false);

    // Rich dark obsidian-espresso studio background (#16110F)
    let bg_color = NSColor::colorWithSRGBRed_green_blue_alpha(0.086, 0.067, 0.059, 1.0);
    panel.setBackgroundColor(Some(&bg_color));
    let bg_box = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height)),
    );
    bg_box.setBoxType(NSBoxType::Custom);
    bg_box.setBorderWidth(0.0);
    bg_box.setFillColor(&bg_color);
    content.addSubview(&bg_box);

    // Hero banner stage (top 244px) with true 16:9 aspect-fill (zero vertical squashing!)
    let hero_h = 244.0;
    let hero_y = height - hero_h;
    let hero_clip = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, hero_y), NSSize::new(width, hero_h)),
    );
    hero_clip.setWantsLayer(true);
    unsafe {
        let _: () = msg_send![&*hero_clip, setClipsToBounds: true];
    }
    let data = NSData::with_bytes(TOUR_JPG);
    if let Some(img) = NSImage::initWithData(NSImage::alloc(), &data) {
        // 16:9 natural height at width=720 is 405px; center vertically with goggles comfortably inside top edge
        let nat_h = width * (9.0 / 16.0);
        let y_off = (hero_h - nat_h) * 0.5 - 32.0;
        let iv = NSImageView::initWithFrame(
            NSImageView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, y_off), NSSize::new(width, nat_h)),
        );
        iv.setImage(Some(&img));
        iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
        hero_clip.addSubview(&iv);
    }
    content.addSubview(&hero_clip);

    // Pixel-exact non-overlapping 68-step smooth gradient scrim over lower 136px (zero overlap lines!)
    let scrim_total = 136i32;
    let slice = 2i32;
    let count = scrim_total / slice;
    for i in 0..count {
        let t = 1.0 - (i as f64 / (count - 1) as f64); // 1.0 at bottom, 0.0 at top
        let alpha = t * t * 0.99;
        let scrim = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(
                NSPoint::new(0.0, hero_y + (i * slice) as f64),
                NSSize::new(width, slice as f64),
            ),
        );
        scrim.setBoxType(NSBoxType::Custom);
        scrim.setBorderWidth(0.0);
        scrim.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.086, 0.067, 0.059, alpha,
        ));
        content.addSubview(&scrim);
    }

    // Burnished copper 3px top accent hairline (#E86A2C)
    let copper_bar = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, height - 3.0), NSSize::new(width, 3.0)),
    );
    copper_bar.setBoxType(NSBoxType::Custom);
    copper_bar.setBorderWidth(0.0);
    copper_bar.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.910, 0.416, 0.173, 1.0,
    ));
    content.addSubview(&copper_bar);

    // Top-right branded version/step pill
    let badge_text = if tour_route == 1 {
        format!(
            "Rs  ·  Switching from Photoshop  ·  Step {} of {}",
            tour_step + 1,
            steps.len()
        )
    } else if tour_route == 2 {
        format!(
            "Rs  ·  Guided First Edit  ·  Step {} of {}",
            tour_step + 1,
            steps.len()
        )
    } else {
        format!(
            "Rs  ·  Russet v{}  ·  Welcome Tour",
            env!("CARGO_PKG_VERSION")
        )
    };
    let pill_w = if tour_route == 0 { 226.0 } else { 296.0 };
    let pill_box = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(
            NSPoint::new(width - pill_w - 16.0, height - 38.0),
            NSSize::new(pill_w, 24.0),
        ),
    );
    pill_box.setBoxType(NSBoxType::Custom);
    pill_box.setCornerRadius(12.0);
    pill_box.setBorderWidth(1.0);
    pill_box.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.910, 0.416, 0.173, 0.45,
    ));
    pill_box.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.09, 0.07, 0.06, 0.82,
    ));
    content.addSubview(&pill_box);

    let pill_lbl = make_label(
        mtm,
        &badge_text,
        NSRect::new(
            NSPoint::new(width - pill_w - 10.0, height - 35.0),
            NSSize::new(pill_w - 12.0, 18.0),
        ),
        11.0,
        true,
    );
    pill_lbl.setAlignment(NSTextAlignment::Center);
    pill_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.98, 0.90, 0.84, 1.0,
    )));
    content.addSubview(&pill_lbl);

    // Hero bottom-left eyebrow + bold title + subtitle
    if let Some(step) = current {
        let eyebrow = make_label(
            mtm,
            step.eyebrow,
            NSRect::new(NSPoint::new(24.0, hero_y + 44.0), NSSize::new(660.0, 16.0)),
            10.5,
            true,
        );
        eyebrow.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.95, 0.52, 0.27, 1.0,
        )));
        content.addSubview(&eyebrow);

        let title = make_label(
            mtm,
            step.title,
            NSRect::new(NSPoint::new(24.0, hero_y + 12.0), NSSize::new(672.0, 30.0)),
            22.0,
            true,
        );
        title.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.99, 0.96, 0.93, 1.0,
        )));
        content.addSubview(&title);
    } else {
        let eyebrow = make_label(
            mtm,
            "WELCOME TO RUSSET  ·  PHOTATO ON RUST",
            NSRect::new(NSPoint::new(24.0, hero_y + 62.0), NSSize::new(660.0, 16.0)),
            10.5,
            true,
        );
        eyebrow.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.95, 0.52, 0.27, 1.0,
        )));
        content.addSubview(&eyebrow);

        let title = make_label(
            mtm,
            "Your Cross-Platform Rust Studio Awaits",
            NSRect::new(NSPoint::new(24.0, hero_y + 30.0), NSSize::new(672.0, 30.0)),
            23.0,
            true,
        );
        title.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.99, 0.96, 0.93, 1.0,
        )));
        content.addSubview(&title);

        let sub = make_label(
            mtm,
            "Pick a quick track below: switch seamlessly from Photoshop 27.2 or walk through your first edit.",
            NSRect::new(NSPoint::new(24.0, hero_y + 10.0), NSSize::new(672.0, 18.0)),
            12.0,
            false,
        );
        sub.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.84, 0.79, 0.75, 1.0,
        )));
        content.addSubview(&sub);
    }

    // Body area: y in [54.0 .. hero_y]
    let footer_h = 52.0;

    if let Some(step) = current {
        // 1. Clickable Step Progress Bar
        let mut sx = 24.0;
        let bar_y = hero_y - 36.0;
        for (i, st) in steps.iter().enumerate() {
            let active = i == tour_step;
            let done = i < tour_step;
            let pill_title = if active {
                format!("{}. {}", i + 1, st.title)
            } else {
                format!("{}", i + 1)
            };
            let pw = if active {
                (pill_title.len() as f64 * 6.5 + 24.0).clamp(150.0, 310.0)
            } else {
                30.0
            };
            let pbox = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(NSPoint::new(sx, bar_y), NSSize::new(pw, 24.0)),
            );
            pbox.setBoxType(NSBoxType::Custom);
            pbox.setCornerRadius(12.0);
            pbox.setBorderWidth(1.0);
            if active {
                pbox.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.910, 0.416, 0.173, 0.25,
                ));
                pbox.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.910, 0.416, 0.173, 0.75,
                ));
            } else if done {
                pbox.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.910, 0.416, 0.173, 0.12,
                ));
                pbox.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.910, 0.416, 0.173, 0.32,
                ));
            } else {
                pbox.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    1.0, 1.0, 1.0, 0.05,
                ));
                pbox.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    1.0, 1.0, 1.0, 0.10,
                ));
            }
            content.addSubview(&pbox);

            let pbtn = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                NSRect::new(
                    NSPoint::new(sx + 2.0, bar_y + 1.0),
                    NSSize::new(pw - 4.0, 22.0),
                ),
            );
            pbtn.setBordered(false);
            pbtn.setTitle(&NSString::from_str(&pill_title));
            let pf = if active {
                NSFont::boldSystemFontOfSize(11.0)
            } else {
                NSFont::systemFontOfSize(11.0)
            };
            pbtn.setFont(Some(&pf));
            pbtn.setTag(i as isize);
            unsafe {
                pbtn.setTarget(Some(target));
                pbtn.setAction(Some(sel!(dialogTourSelectStep:)));
            }
            content.addSubview(&pbtn);

            sx += pw + 8.0;
        }

        // 2. Numbered dark-espresso instruction cards
        let mut cy_card = bar_y - 10.0;
        let card_h = 60.0;
        for (idx, instr) in step.instructions.iter().enumerate() {
            cy_card -= card_h;
            let card = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(
                    NSPoint::new(24.0, cy_card),
                    NSSize::new(width - 48.0, card_h),
                ),
            );
            card.setBoxType(NSBoxType::Custom);
            card.setCornerRadius(10.0);
            card.setBorderWidth(1.0);
            card.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.133, 0.102, 0.090, 1.0,
            ));
            card.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 0.90, 0.82, 0.10,
            ));
            content.addSubview(&card);

            // Numbered copper circle badge
            let badge = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(
                    NSPoint::new(36.0, cy_card + card_h - 32.0),
                    NSSize::new(22.0, 22.0),
                ),
            );
            badge.setBoxType(NSBoxType::Custom);
            badge.setCornerRadius(11.0);
            badge.setBorderWidth(1.0);
            badge.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.910, 0.416, 0.173, 0.20,
            ));
            badge.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.910, 0.416, 0.173, 0.50,
            ));
            content.addSubview(&badge);

            let num_lbl = make_label(
                mtm,
                &format!("{}", idx + 1),
                NSRect::new(
                    NSPoint::new(36.0, cy_card + card_h - 30.0),
                    NSSize::new(22.0, 18.0),
                ),
                11.0,
                true,
            );
            num_lbl.setAlignment(NSTextAlignment::Center);
            num_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.96, 0.55, 0.30, 1.0,
            )));
            content.addSubview(&num_lbl);

            let body_lbl = make_wrapped_label(
                mtm,
                instr,
                NSRect::new(
                    NSPoint::new(68.0, cy_card + 8.0),
                    NSSize::new(width - 104.0, card_h - 16.0),
                ),
                12.0,
                false,
                (0.91, 0.88, 0.85, 1.0),
            );
            content.addSubview(&body_lbl);
            cy_card -= 10.0;
        }

        // 3. Keycap Shortcuts Strip
        if !step.shortcuts.is_empty() {
            let hdr_y = cy_card - 14.0;
            let sh_lbl = make_label(
                mtm,
                "KEY SHORTCUTS FOR THIS STEP",
                NSRect::new(NSPoint::new(24.0, hdr_y), NSSize::new(300.0, 14.0)),
                9.5,
                true,
            );
            sh_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.66, 0.60, 0.56, 1.0,
            )));
            content.addSubview(&sh_lbl);

            let row_y = hdr_y - 28.0;
            let mut kx = 24.0;
            for &(key, label) in step.shortcuts {
                let kw = (key.len() as f64 * 6.8 + 14.0).max(32.0);
                let lw = (label.len() as f64 * 6.2 + 10.0).max(40.0);
                if kx + kw + lw > width - 24.0 {
                    break;
                }
                let kbox = NSBox::initWithFrame(
                    NSBox::alloc(mtm),
                    NSRect::new(NSPoint::new(kx, row_y), NSSize::new(kw, 22.0)),
                );
                kbox.setBoxType(NSBoxType::Custom);
                kbox.setCornerRadius(5.0);
                kbox.setBorderWidth(1.0);
                kbox.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.18, 0.14, 0.125, 1.0,
                ));
                kbox.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    1.0, 0.88, 0.78, 0.22,
                ));
                content.addSubview(&kbox);

                let klbl = make_label(
                    mtm,
                    key,
                    NSRect::new(
                        NSPoint::new(kx + 2.0, row_y + 2.0),
                        NSSize::new(kw - 4.0, 17.0),
                    ),
                    10.5,
                    true,
                );
                klbl.setAlignment(NSTextAlignment::Center);
                klbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.98, 0.94, 0.90, 1.0,
                )));
                content.addSubview(&klbl);

                let desc = make_label(
                    mtm,
                    label,
                    NSRect::new(
                        NSPoint::new(kx + kw + 5.0, row_y + 3.0),
                        NSSize::new(lw, 16.0),
                    ),
                    11.0,
                    false,
                );
                desc.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.78, 0.73, 0.69, 1.0,
                )));
                content.addSubview(&desc);

                kx += kw + lw + 6.0;
            }
        }

        // 4. Contextual quick action buttons (Open Practice Canvas + Read Help)
        let act_y = footer_h + 14.0;
        let mut ax = 24.0;
        if tour_route == 2 && tour_step == 0 {
            let pbtn = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                NSRect::new(NSPoint::new(ax, act_y), NSSize::new(164.0, 28.0)),
            );
            pbtn.setBezelStyle(NSBezelStyle::Push);
            pbtn.setTitle(&NSString::from_str("Open Practice Canvas"));
            unsafe {
                pbtn.setTarget(Some(target));
                pbtn.setAction(Some(sel!(dialogTourPractice:)));
            }
            content.addSubview(&pbtn);
            ax += 174.0;
        }
        let hbtn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(ax, act_y), NSSize::new(166.0, 28.0)),
        );
        hbtn.setBezelStyle(NSBezelStyle::Push);
        hbtn.setTitle(&NSString::from_str("Read Help for This Step"));
        unsafe {
            hbtn.setTarget(Some(target));
            hbtn.setAction(Some(sel!(dialogTourHelp:)));
        }
        content.addSubview(&hbtn);
    } else {
        // Chooser view: two bespoke interactive Track Cards side-by-side
        let card_w = (width - 62.0) * 0.5;
        let card_h = 178.0;
        let card_y = hero_y - card_h - 18.0;

        let tracks = [
            (
                1isize,
                "4 STEPS",
                "Coming from Photoshop 27.2",
                "Jump straight to familiar tools, 8-point Crop, stylus dynamics, Live Macro export, RAW/AI Smart Layers & .photato-kit sync.",
                "Start Photoshop Track  →",
                (0.910, 0.416, 0.173), // Burnished Copper
            ),
            (
                2isize,
                "5 STEPS",
                "Guide Me Through an Edit",
                "Walk step-by-step through a complete first project: open a practice canvas, paint on layers, mask, adjust tone, and export.",
                "Start Guided Edit  →",
                (0.165, 0.720, 0.640), // Iridescent Teal
            ),
        ];

        for (i, (tag, badge_str, title_str, desc_str, cta_str, accent)) in tracks.iter().enumerate()
        {
            let cx_card = 24.0 + i as f64 * (card_w + 14.0);
            let card = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(NSPoint::new(cx_card, card_y), NSSize::new(card_w, card_h)),
            );
            card.setBoxType(NSBoxType::Custom);
            card.setCornerRadius(12.0);
            card.setBorderWidth(1.2);
            card.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.133, 0.102, 0.090, 1.0,
            ));
            card.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                accent.0, accent.1, accent.2, 0.55,
            ));
            content.addSubview(&card);

            // Top accent strip inside card
            let strip = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(
                    NSPoint::new(cx_card + 16.0, card_y + card_h - 32.0),
                    NSSize::new(72.0, 20.0),
                ),
            );
            strip.setBoxType(NSBoxType::Custom);
            strip.setCornerRadius(10.0);
            strip.setBorderWidth(0.8);
            strip.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                accent.0, accent.1, accent.2, 0.18,
            ));
            strip.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                accent.0, accent.1, accent.2, 0.45,
            ));
            content.addSubview(&strip);

            let blbl = make_label(
                mtm,
                badge_str,
                NSRect::new(
                    NSPoint::new(cx_card + 18.0, card_y + card_h - 30.0),
                    NSSize::new(68.0, 16.0),
                ),
                10.0,
                true,
            );
            blbl.setAlignment(NSTextAlignment::Center);
            blbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                accent.0, accent.1, accent.2, 1.0,
            )));
            content.addSubview(&blbl);

            let tlbl = make_label(
                mtm,
                title_str,
                NSRect::new(
                    NSPoint::new(cx_card + 16.0, card_y + card_h - 62.0),
                    NSSize::new(card_w - 32.0, 22.0),
                ),
                15.0,
                true,
            );
            tlbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.98, 0.95, 0.92, 1.0,
            )));
            content.addSubview(&tlbl);

            let dlbl = make_wrapped_label(
                mtm,
                desc_str,
                NSRect::new(
                    NSPoint::new(cx_card + 16.0, card_y + 44.0),
                    NSSize::new(card_w - 32.0, 68.0),
                ),
                11.8,
                false,
                (0.79, 0.74, 0.70, 1.0),
            );
            content.addSubview(&dlbl);

            let cta_btn = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                NSRect::new(
                    NSPoint::new(cx_card + 16.0, card_y + 12.0),
                    NSSize::new(card_w - 32.0, 28.0),
                ),
            );
            cta_btn.setBezelStyle(NSBezelStyle::Push);
            cta_btn.setTitle(&NSString::from_str(cta_str));
            cta_btn.setTag(*tag);
            unsafe {
                cta_btn.setTarget(Some(target));
                cta_btn.setAction(Some(sel!(dialogTourSelectTrack:)));
            }
            content.addSubview(&cta_btn);
        }

        // Bottom highlight pills strip
        let pills = [
            "Native AppKit · Win32 · GTK4",
            "100% Pure Rust + Multi-GPU",
            "Free & Open Source · MIT/Apache-2.0",
        ];
        let pill_w_item = (width - 48.0 - 20.0) / 3.0;
        let py = card_y - 44.0;
        for (i, text) in pills.iter().enumerate() {
            let px = 24.0 + i as f64 * (pill_w_item + 10.0);
            let hbox = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(NSPoint::new(px, py), NSSize::new(pill_w_item, 28.0)),
            );
            hbox.setBoxType(NSBoxType::Custom);
            hbox.setCornerRadius(8.0);
            hbox.setBorderWidth(1.0);
            hbox.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 0.95, 0.90, 0.04,
            ));
            hbox.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 0.90, 0.82, 0.09,
            ));
            content.addSubview(&hbox);

            let hlbl = make_label(
                mtm,
                text,
                NSRect::new(
                    NSPoint::new(px + 6.0, py + 6.0),
                    NSSize::new(pill_w_item - 12.0, 16.0),
                ),
                10.5,
                false,
            );
            hlbl.setAlignment(NSTextAlignment::Center);
            hlbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.82, 0.77, 0.73, 1.0,
            )));
            content.addSubview(&hlbl);
        }
    }

    // Footer bar (#110D0C)
    let footer_bg = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, footer_h)),
    );
    footer_bg.setBoxType(NSBoxType::Custom);
    footer_bg.setBorderWidth(0.0);
    footer_bg.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.067, 0.051, 0.047, 1.0,
    ));
    content.addSubview(&footer_bg);

    let fsep = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, footer_h), NSSize::new(width, 1.0)),
    );
    fsep.setBoxType(NSBoxType::Custom);
    fsep.setBorderWidth(0.0);
    fsep.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        1.0, 0.92, 0.85, 0.10,
    ));
    content.addSubview(&fsep);

    let skip_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(18.0, 12.0), NSSize::new(92.0, 28.0)),
    );
    skip_btn.setBezelStyle(NSBezelStyle::Push);
    skip_btn.setTitle(&NSString::from_str("Skip Tour"));
    skip_btn.setKeyEquivalent(&NSString::from_str("\u{1b}"));
    unsafe {
        skip_btn.setTarget(Some(target));
        skip_btn.setAction(Some(sel!(dialogCancelClicked:)));
    }
    content.addSubview(&skip_btn);

    if tour_route != 0 {
        let track_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(118.0, 12.0), NSSize::new(110.0, 28.0)),
        );
        track_btn.setBezelStyle(NSBezelStyle::Push);
        track_btn.setTitle(&NSString::from_str("Choose Track"));
        track_btn.setTag(0);
        unsafe {
            track_btn.setTarget(Some(target));
            track_btn.setAction(Some(sel!(dialogTourSelectTrack:)));
        }
        content.addSubview(&track_btn);

        let back_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(width - 210.0, 12.0), NSSize::new(78.0, 28.0)),
        );
        back_btn.setBezelStyle(NSBezelStyle::Push);
        back_btn.setTitle(&NSString::from_str("Back"));
        unsafe {
            back_btn.setTarget(Some(target));
            back_btn.setAction(Some(sel!(dialogTourBack:)));
        }
        content.addSubview(&back_btn);

        let is_last = tour_step + 1 >= steps.len();
        let next_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(width - 124.0, 12.0), NSSize::new(106.0, 28.0)),
        );
        next_btn.setBezelStyle(NSBezelStyle::Push);
        next_btn.setTitle(&NSString::from_str(if is_last {
            "Start Editing"
        } else {
            "Next  →"
        }));
        next_btn.setKeyEquivalent(&NSString::from_str("\r"));
        unsafe {
            next_btn.setTarget(Some(target));
            if is_last {
                next_btn.setAction(Some(sel!(dialogOkClicked:)));
            } else {
                next_btn.setAction(Some(sel!(dialogTourNext:)));
            }
        }
        content.addSubview(&next_btn);
    } else {
        let start_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(width - 134.0, 12.0), NSSize::new(116.0, 28.0)),
        );
        start_btn.setBezelStyle(NSBezelStyle::Push);
        start_btn.setTitle(&NSString::from_str("Start Editing"));
        start_btn.setKeyEquivalent(&NSString::from_str("\r"));
        unsafe {
            start_btn.setTarget(Some(target));
            start_btn.setAction(Some(sel!(dialogOkClicked:)));
        }
        content.addSubview(&start_btn);
    }

    panel.setContentView(Some(&content));
    panel.makeKeyAndOrderFront(None);

    NativeDialogPanel {
        kind: dlg.spec.kind,
        panel,
        value_labels: Vec::new(),
        sliders: Vec::new(),
        toggles: Vec::new(),
        dropdowns: Vec::new(),
        color_wells: Vec::new(),
        control_keys: Vec::new(),
        interactive_canvases: Vec::new(),
        settings_cat: 0,
        shortcuts_query: String::new(),
        shortcuts_scope: 0,
        tour_route,
        tour_step,
        flowchart_rev: 0,
        flowchart_prompt_field: None,
    }
}

fn build_whats_new_studio(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
) -> NativeDialogPanel {
    let width = 620.0;
    let height = 520.0;
    let (panel, content) =
        create_base_dialog_panel(mtm, parent, "What's New in Russet", width, height);
    let pf = parent.frame();
    let cx = pf.origin.x + (pf.size.width - width) * 0.5;
    let cy = pf.origin.y + (pf.size.height - height) * 0.5;
    panel.setFrameOrigin(NSPoint::new(cx, cy));

    let hdr = make_label(
        mtm,
        "What's New in Russet",
        NSRect::new(
            NSPoint::new(20.0, height - 42.0),
            NSSize::new(width - 40.0, 26.0),
        ),
        18.0,
        true,
    );
    content.addSubview(&hdr);
    let sub = make_label(
        mtm,
        "Recent release highlights and previous build changes",
        NSRect::new(
            NSPoint::new(20.0, height - 62.0),
            NSSize::new(width - 40.0, 18.0),
        ),
        11.5,
        false,
    );
    sub.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.66, 0.68, 0.72, 1.0,
    )));
    content.addSubview(&sub);

    let scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(
            NSPoint::new(16.0, 56.0),
            NSSize::new(width - 32.0, height - 126.0),
        ),
    );
    scroll.setHasVerticalScroller(true);
    scroll.setDrawsBackground(false);

    let doc_w = width - 48.0;
    let doc_h = 520.0;
    let doc = make_flipped(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(doc_w, doc_h)),
    );

    let add_card = |y: f64, h: f64, badge: &str, title: &str, bullets: &[&str], accent: bool| {
        let card = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(2.0, y), NSSize::new(doc_w - 4.0, h)),
        );
        card.setBoxType(NSBoxType::Custom);
        card.setCornerRadius(10.0);
        card.setBorderWidth(1.0);
        if accent {
            card.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.91, 0.42, 0.17, 0.12,
            ));
            card.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.91, 0.42, 0.17, 0.45,
            ));
        } else {
            card.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 1.0, 1.0, 0.04,
            ));
            card.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 1.0, 1.0, 0.12,
            ));
        }
        doc.addSubview(&card);

        let badge_box = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(16.0, y + 12.0), NSSize::new(112.0, 20.0)),
        );
        badge_box.setBoxType(NSBoxType::Custom);
        badge_box.setBorderWidth(0.0);
        badge_box.setCornerRadius(10.0);
        if accent {
            badge_box.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.91, 0.42, 0.17, 1.0,
            ));
        } else {
            badge_box.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.32, 0.34, 0.38, 1.0,
            ));
        }
        doc.addSubview(&badge_box);

        let bl = make_label(
            mtm,
            badge,
            NSRect::new(NSPoint::new(16.0, y + 14.0), NSSize::new(112.0, 16.0)),
            9.5,
            true,
        );
        bl.setAlignment(NSTextAlignment::Center);
        doc.addSubview(&bl);

        let tl = make_label(
            mtm,
            title,
            NSRect::new(
                NSPoint::new(138.0, y + 12.0),
                NSSize::new(doc_w - 154.0, 20.0),
            ),
            13.5,
            true,
        );
        doc.addSubview(&tl);

        let mut by = y + 40.0;
        for b in bullets {
            let lbl = make_label(
                mtm,
                b,
                NSRect::new(NSPoint::new(18.0, by), NSSize::new(doc_w - 36.0, 36.0)),
                11.5,
                false,
            );
            lbl.setUsesSingleLineMode(false);
            lbl.setMaximumNumberOfLines(3);
            lbl.setPreferredMaxLayoutWidth(doc_w - 36.0);
            if let Some(cell) = lbl.cell() {
                unsafe {
                    let _: () = msg_send![&*cell, setWraps: true];
                    let _: () = msg_send![&*cell, setLineBreakMode: 0usize];
                }
            }
            doc.addSubview(&lbl);
            by += 38.0;
        }
    };

    let current_bullets = [
        "• Script & Action Runner Studio GUI (File > Scripts > Script & Action Studio…): Run Photoshop Actions (.atn), ExtendScript (.jsx), Axon (.axon), and Flowchart (.flow.json) scripts through one visual studio with live Preview and output logs.",
        "• Auto-Generated Parameter GUI: Scans // @param annotations, top-level JS vars, Axon Kernel DSL op args, and Flowchart Variables to build live native sliders, toggles, and palette pickers synced with code.",
        "• Open, Tune, Preview, Save & Run: Load any .jsx, .atn, .axon, or .flow.json from disk, tune values visually, execute in one undoable step (Cmd+Z), or save back to disk.",
        "• 100% Per-Commit Parity with Photato v1.3.0: Identical Script & Action Runner Studio, Axon VM, AI Flowchart Builder, Developer ID signing & GitHub auto-updater.",
    ];
    let prev_bullets = [
        "• Axon Compiled Algorithmic Workflow Steps (Window > Workflow Flowchart…): Click Create Axon for out-of-band artistic/procedural styles, inspect live Preview & compiled kernel code, and chain multiple Axons per workflow.",
        "• Compiled Algorithm Only (Zero Prompts Stored · 0 AI Calls on Run): AI derives compiled Axon kernel code once per change; previews & runs execute natively across all CPU cores via rayon.",
        "• Verified live on Starry Night (Van Gogh & Van Gogh on LSD) with 100% parity with Photato v1.2.0.",
    ];
    add_card(
        6.0,
        204.0,
        "LATEST BUILD",
        "Russet v1.3.0 (Build 1112)",
        &current_bullets,
        true,
    );
    add_card(
        222.0,
        162.0,
        "PREVIOUS BUILD",
        "Russet v1.2.0 (Build 1111)",
        &prev_bullets,
        false,
    );

    scroll.setDocumentView(Some(&doc));
    content.addSubview(&scroll);

    let fsep = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 50.0), NSSize::new(width, 1.0)),
    );
    fsep.setBoxType(NSBoxType::Separator);
    content.addSubview(&fsep);

    let mut toggles = Vec::new();
    let mut control_keys = Vec::new();
    let dont_show = dlg.bool("dont_show_again", false);
    control_keys.push("dont_show_again".to_string());
    let cb = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(20.0, 15.0), NSSize::new(210.0, 20.0)),
    );
    cb.setButtonType(NSButtonType::Switch);
    cb.setTitle(&NSString::from_str("Don't show this again"));
    cb.setState(if dont_show {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    cb.setTag(0);
    unsafe {
        cb.setTarget(Some(target));
        cb.setAction(Some(sel!(dialogToggleChanged:)));
    }
    content.addSubview(&cb);
    toggles.push(("dont_show_again".to_string(), cb));

    let ok_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(width - 114.0, 11.0), NSSize::new(94.0, 28.0)),
    );
    ok_btn.setBezelStyle(NSBezelStyle::Push);
    ok_btn.setTitle(&NSString::from_str("Continue"));
    ok_btn.setKeyEquivalent(&NSString::from_str("\r"));
    unsafe {
        ok_btn.setTarget(Some(target));
        ok_btn.setAction(Some(sel!(dialogOkClicked:)));
    }
    content.addSubview(&ok_btn);

    panel.setContentView(Some(&content));
    panel.makeKeyAndOrderFront(None);

    NativeDialogPanel {
        kind: dlg.spec.kind,
        panel,
        value_labels: Vec::new(),
        sliders: Vec::new(),
        toggles,
        dropdowns: Vec::new(),
        color_wells: Vec::new(),
        control_keys,
        interactive_canvases: Vec::new(),
        settings_cat: 0,
        shortcuts_query: String::new(),
        shortcuts_scope: 0,
        tour_route: 0,
        tour_step: 0,
        flowchart_rev: 0,
        flowchart_prompt_field: None,
    }
}

fn surface_to_ns_image(surface: &russet_core::Surface) -> Option<Retained<NSImage>> {
    let w = surface.width();
    let h = surface.height();
    if w == 0 || h == 0 {
        return None;
    }
    let bytes = surface.to_rgba8_vec();
    let cs = CGColorSpace::new_device_rgb()?;
    let data = objc2_core_foundation::CFData::from_bytes(&bytes);
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let bitmap_info = CGBitmapInfo(CGImageAlphaInfo::Last.0);
    let cg = unsafe {
        CGImage::new(
            w as usize,
            h as usize,
            8,
            32,
            (w as usize) * 4,
            Some(&cs),
            bitmap_info,
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }?;
    Some(NSImage::initWithCGImage_size(
        NSImage::alloc(),
        &cg,
        NSSize::new(w as f64, h as f64),
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_axon_preview_card(
    mtm: MainThreadMarker,
    side: &NSView,
    target: &MacActionTarget,
    sidebar_w: f64,
    sy: &mut f64,
    header: &str,
    program: &russet_ui_core::AxonProgram,
    preview_surface: Option<&russet_core::Surface>,
    is_pending: bool,
    strength_opt: Option<(u64, f64)>,
) {
    let has_preview = preview_surface.is_some();
    let preview_h = if has_preview { 166.0 } else { 22.0 };
    let slider_h = if strength_opt.is_some() { 38.0 } else { 0.0 };
    let card_h = 56.0 + preview_h + slider_h + 106.0 + 36.0;

    let card = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(
            NSPoint::new(10.0, *sy),
            NSSize::new(sidebar_w - 20.0, card_h),
        ),
    );
    card.setBoxType(NSBoxType::Custom);
    card.setCornerRadius(10.0);
    card.setBorderWidth(1.25);
    card.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.145, 0.125, 0.215, 0.98,
    ));
    card.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.86, 0.34, 0.98, 0.60,
    ));
    side.addSubview(&card);

    let mut cy = *sy + 8.0;
    let hdr = make_label(
        mtm,
        header,
        NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 36.0, 14.0)),
        9.5,
        true,
    );
    hdr.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.94, 0.68, 1.0, 1.0,
    )));
    side.addSubview(&hdr);
    cy += 15.0;

    let name_lbl = make_label(
        mtm,
        &program.algorithm_name,
        NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 36.0, 17.0)),
        12.0,
        true,
    );
    side.addSubview(&name_lbl);
    cy += 17.0;

    let short_hash: String = program.algorithm_hash.chars().take(8).collect();
    let meta = format!(
        "Compiled once · #{short_hash} · {} ops · 0 AI calls on run",
        program.ops.len()
    );
    let meta_lbl = make_label(
        mtm,
        &meta,
        NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 36.0, 14.0)),
        9.5,
        false,
    );
    meta_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.72, 0.78, 0.88, 1.0,
    )));
    side.addSubview(&meta_lbl);
    cy += 18.0;

    if let Some(surf) = preview_surface {
        let pframe = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(
                NSPoint::new(18.0, cy),
                NSSize::new(sidebar_w - 36.0, preview_h - 4.0),
            ),
        );
        pframe.setBoxType(NSBoxType::Custom);
        pframe.setCornerRadius(8.0);
        pframe.setBorderWidth(1.5);
        pframe.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.04, 0.05, 0.08, 1.0,
        ));
        pframe.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.84, 0.34, 0.96, 0.70,
        ));
        side.addSubview(&pframe);

        if let Some(img) = surface_to_ns_image(surf) {
            let iv = NSImageView::initWithFrame(
                NSImageView::alloc(mtm),
                NSRect::new(
                    NSPoint::new(22.0, cy + 4.0),
                    NSSize::new(sidebar_w - 44.0, preview_h - 12.0),
                ),
            );
            iv.setImage(Some(&img));
            iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            side.addSubview(&iv);
        }
        cy += preview_h + 2.0;
    } else {
        let no_prev = make_label(
            mtm,
            "Open an image to see the live Axon Preview.",
            NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 36.0, 16.0)),
            10.0,
            false,
        );
        side.addSubview(&no_prev);
        cy += 22.0;
    }

    if let Some((node_id, strength)) = strength_opt {
        let sl_lbl = make_label(
            mtm,
            &format!("Strength: {:.0}%", strength * 100.0),
            NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 36.0, 15.0)),
            10.5,
            false,
        );
        side.addSubview(&sl_lbl);
        cy += 16.0;
        let slider = NSSlider::initWithFrame(
            NSSlider::alloc(mtm),
            NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 36.0, 18.0)),
        );
        slider.setMinValue(0.0);
        slider.setMaxValue(1.0);
        slider.setDoubleValue(strength);
        slider.setTag((node_id as isize) << 8);
        unsafe {
            slider.setTarget(Some(target));
            slider.setAction(Some(sel!(flowchartParamSliderChanged:)));
        }
        side.addSubview(&slider);
        cy += 22.0;
    }

    let code_hdr = make_label(
        mtm,
        "COMPILED ALGORITHM (NO PROMPT STORED)",
        NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 36.0, 13.0)),
        8.8,
        true,
    );
    code_hdr.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.65, 0.72, 0.82, 1.0,
    )));
    side.addSubview(&code_hdr);
    cy += 15.0;

    let code_box = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 36.0, 84.0)),
    );
    code_box.setBoxType(NSBoxType::Custom);
    code_box.setCornerRadius(6.0);
    code_box.setBorderWidth(1.0);
    code_box.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.055, 0.07, 0.105, 1.0,
    ));
    code_box.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        1.0, 1.0, 1.0, 0.12,
    ));
    side.addSubview(&code_box);

    let code_lbl = make_wrapped_label(
        mtm,
        &program.algorithm_source,
        NSRect::new(
            NSPoint::new(24.0, cy + 4.0),
            NSSize::new(sidebar_w - 48.0, 76.0),
        ),
        8.6,
        false,
        (0.76, 0.92, 1.0, 1.0),
    );
    if let Some(mono) = NSFont::fontWithName_size(&NSString::from_str("Menlo"), 8.6) {
        code_lbl.setFont(Some(&mono));
    }
    side.addSubview(&code_lbl);
    cy += 90.0;

    if is_pending {
        let add_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 116.0, 24.0)),
        );
        add_btn.setBezelStyle(NSBezelStyle::Push);
        add_btn.setTitle(&NSString::from_str("+ Add to Workflow"));
        unsafe {
            add_btn.setTarget(Some(target));
            add_btn.setAction(Some(sel!(flowchartAddPendingAxon:)));
        }
        side.addSubview(&add_btn);

        let dis_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(sidebar_w - 92.0, cy), NSSize::new(74.0, 24.0)),
        );
        dis_btn.setBezelStyle(NSBezelStyle::Push);
        dis_btn.setTitle(&NSString::from_str("Dismiss"));
        unsafe {
            dis_btn.setTarget(Some(target));
            dis_btn.setAction(Some(sel!(flowchartDismissPendingAxon:)));
        }
        side.addSubview(&dis_btn);
    } else {
        let run_one = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(18.0, cy), NSSize::new(sidebar_w - 36.0, 24.0)),
        );
        run_one.setBezelStyle(NSBezelStyle::Push);
        run_one.setTitle(&NSString::from_str("▶ Run This Axon Only"));
        unsafe {
            run_one.setTarget(Some(target));
            run_one.setAction(Some(sel!(flowchartRunSelectedAxon:)));
        }
        side.addSubview(&run_one);
    }

    *sy += card_h + 10.0;
}

fn build_workflow_flowchart_studio(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    session: &RussetSession,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
) -> NativeDialogPanel {
    let width = 1180.0;
    let height = 700.0;
    let (panel, content) =
        create_base_dialog_panel(mtm, parent, "Workflow Flowchart Builder", width, height);
    panel.setHidesOnDeactivate(false);
    // Position Flowchart Builder cleanly to the lower-right of the main workspace so the live
    // document canvas stays visible alongside the flowchart as edits run!
    let pf = parent.frame();
    let fx = (pf.origin.x + pf.size.width - width - 36.0).max(pf.origin.x + 24.0);
    let fy = (pf.origin.y + 40.0).max(pf.origin.y + (pf.size.height - height) * 0.35);
    panel.setFrameOrigin(NSPoint::new(fx, fy));

    // ── Top Toolbar (y = height - 48 .. height) ──
    let tb_bg = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, height - 48.0), NSSize::new(width, 48.0)),
    );
    tb_bg.setBoxType(NSBoxType::Custom);
    tb_bg.setBorderWidth(0.0);
    tb_bg.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.10, 0.12, 0.165, 1.0,
    ));
    content.addSubview(&tb_bg);

    let title_lbl = make_label(
        mtm,
        "Workflow Flowchart",
        NSRect::new(NSPoint::new(14.0, height - 34.0), NSSize::new(150.0, 20.0)),
        13.5,
        true,
    );
    content.addSubview(&title_lbl);

    // Full "+ Add Node" popup menu covering ALL 13 non-source node types (100% parity with Photato)
    let add_popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(166.0, height - 37.0), NSSize::new(138.0, 26.0)),
        true,
    );
    add_popup.addItemWithTitle(&NSString::from_str("+ Add Node"));
    for kind in FlowNodeKind::ALL.iter().skip(1) {
        add_popup.addItemWithTitle(&NSString::from_str(kind.default_title()));
    }
    unsafe {
        add_popup.setTarget(Some(target));
        add_popup.setAction(Some(sel!(flowchartAddNodePopup:)));
    }
    content.addSubview(&add_popup);

    // Quick-add shortcuts for the most common nodes right beside "+ Add Node"
    let quick_nodes: &[(&str, isize)] = &[("+ Variable", 1), ("+ Blur", 3)];
    let mut bx = 310.0;
    for &(lbl, tag) in quick_nodes {
        let bw = 76.0;
        let btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(bx, height - 37.0), NSSize::new(bw, 26.0)),
        );
        btn.setBezelStyle(NSBezelStyle::Push);
        btn.setTitle(&NSString::from_str(lbl));
        btn.setTag(tag);
        unsafe {
            btn.setTarget(Some(target));
            btn.setAction(Some(sel!(flowchartAddNode:)));
        }
        content.addSubview(&btn);
        bx += bw + 4.0;
    }

    // Smart Suggestions toggle
    let sug_cb = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(474.0, height - 34.0), NSSize::new(196.0, 20.0)),
    );
    sug_cb.setButtonType(NSButtonType::Switch);
    sug_cb.setTitle(&NSString::from_str("Smart Suggestions (Top 3)"));
    sug_cb.setState(if session.menu_prefs.flowchart_smart_suggestions {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    unsafe {
        sug_cb.setTarget(Some(target));
        sug_cb.setAction(Some(sel!(flowchartToggleSuggestions:)));
    }
    content.addSubview(&sug_cb);

    // Optional AI Workflow Builder toggle
    let ai_cb = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(674.0, height - 34.0), NSSize::new(98.0, 20.0)),
    );
    ai_cb.setButtonType(NSButtonType::Switch);
    ai_cb.setTitle(&NSString::from_str("AI Builder"));
    ai_cb.setState(if session.menu_prefs.flowchart_ai_builder_enabled {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    unsafe {
        ai_cb.setTarget(Some(target));
        ai_cb.setAction(Some(sel!(flowchartToggleAiBuilder:)));
    }
    content.addSubview(&ai_cb);

    // Walkthrough replay button
    let wt_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(762.0, height - 37.0), NSSize::new(92.0, 26.0)),
    );
    wt_btn.setBezelStyle(NSBezelStyle::Push);
    wt_btn.setTitle(&NSString::from_str("Walkthrough"));
    unsafe {
        wt_btn.setTarget(Some(target));
        wt_btn.setAction(Some(sel!(flowchartPlayWalkthrough:)));
    }
    content.addSubview(&wt_btn);

    // Script & Action Runner Studio GUI button
    let sg_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(858.0, height - 37.0), NSSize::new(88.0, 26.0)),
    );
    sg_btn.setBezelStyle(NSBezelStyle::Push);
    sg_btn.setTitle(&NSString::from_str("Script GUI…"));
    unsafe {
        sg_btn.setTarget(Some(target));
        sg_btn.setAction(Some(sel!(flowchartOpenScriptStudio:)));
    }
    content.addSubview(&sg_btn);

    // Copy .jsx button
    let jsx_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(950.0, height - 37.0), NSSize::new(82.0, 26.0)),
    );
    jsx_btn.setBezelStyle(NSBezelStyle::Push);
    jsx_btn.setTitle(&NSString::from_str("Copy .jsx"));
    unsafe {
        jsx_btn.setTarget(Some(target));
        jsx_btn.setAction(Some(sel!(flowchartCopyJsx:)));
    }
    content.addSubview(&jsx_btn);

    // Primary Run Flow button
    let run_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(
            NSPoint::new(1036.0, height - 37.0),
            NSSize::new(128.0, 26.0),
        ),
    );
    run_btn.setBezelStyle(NSBezelStyle::Push);
    run_btn.setTitle(&NSString::from_str(if session.is_flowchart_running() {
        "Running…"
    } else {
        "Run Flow"
    }));
    run_btn.setEnabled(!session.is_flowchart_running());
    run_btn.setKeyEquivalent(&NSString::from_str("\r"));
    unsafe {
        run_btn.setTarget(Some(target));
        run_btn.setAction(Some(sel!(flowchartRunFlow:)));
    }
    content.addSubview(&run_btn);

    // ── Optional AI Workflow Builder Bar (Real-Time Typing + Lazy Voice Mic + App AI Settings) ──
    let mut top_body = height - 48.0;
    let mut prompt_field_out: Option<Retained<NSTextField>> = None;
    if session.menu_prefs.flowchart_ai_builder_enabled {
        let has_vstatus = session.flowchart_voice_status.is_some();
        let ah = if has_vstatus { 62.0 } else { 44.0 };
        let ai_bg = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, top_body - ah), NSSize::new(width, ah)),
        );
        ai_bg.setBoxType(NSBoxType::Custom);
        ai_bg.setBorderWidth(0.0);
        ai_bg.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.11, 0.145, 0.22, 1.0,
        ));
        content.addSubview(&ai_bg);

        let row_y = top_body - 32.0;
        let ai_lbl = make_label(
            mtm,
            "AI Workflow Builder",
            NSRect::new(NSPoint::new(14.0, row_y + 2.0), NSSize::new(136.0, 18.0)),
            12.0,
            true,
        );
        ai_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.56, 0.80, 1.0, 1.0,
        )));
        content.addSubview(&ai_lbl);

        let field = NSTextField::initWithFrame(
            NSTextField::alloc(mtm),
            NSRect::new(NSPoint::new(152.0, row_y), NSSize::new(566.0, 24.0)),
        );
        field.setEditable(true);
        field.setBezeled(true);
        field.setPlaceholderString(Some(&NSString::from_str(
            "Describe a workflow or Axon style: e.g. 'Make this look like Van Gogh' or 'soft glow blur 2, vivid colors'",
        )));
        field.setStringValue(&NSString::from_str(&session.flowchart_ai_prompt));
        unsafe {
            field.setTarget(Some(target));
            field.setAction(Some(sel!(flowchartRefineAi:)));
        }
        content.addSubview(&field);
        prompt_field_out = Some(field);

        // Axon Compiled Algorithm Creator button
        let axon_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(724.0, row_y - 1.0), NSSize::new(122.0, 26.0)),
        );
        axon_btn.setBezelStyle(NSBezelStyle::Push);
        axon_btn.setTitle(&NSString::from_str(if session.flowchart_creating_axon {
            "Compiling…"
        } else {
            "⚡ Create Axon"
        }));
        unsafe {
            axon_btn.setTarget(Some(target));
            axon_btn.setAction(Some(sel!(flowchartCreateAxon:)));
        }
        content.addSubview(&axon_btn);

        // Voice Microphone button (requests mic/speech permission ONLY on click!)
        let mic_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(852.0, row_y - 1.0), NSSize::new(98.0, 26.0)),
        );
        mic_btn.setBezelStyle(NSBezelStyle::Push);
        mic_btn.setTitle(&NSString::from_str(if session.flowchart_voice_listening {
            "⏹ Listening…"
        } else {
            "🎤 Voice"
        }));
        unsafe {
            mic_btn.setTarget(Some(target));
            mic_btn.setAction(Some(sel!(flowchartToggleVoice:)));
        }
        content.addSubview(&mic_btn);

        let refine_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(956.0, row_y - 1.0), NSSize::new(96.0, 26.0)),
        );
        refine_btn.setBezelStyle(NSBezelStyle::Push);
        refine_btn.setTitle(&NSString::from_str(if session.flowchart_ai_refining {
            "Refining…"
        } else {
            "Refine AI"
        }));
        unsafe {
            refine_btn.setTarget(Some(target));
            refine_btn.setAction(Some(sel!(flowchartRefineAi:)));
        }
        content.addSubview(&refine_btn);

        let settings_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(1058.0, row_y - 1.0), NSSize::new(108.0, 26.0)),
        );
        settings_btn.setBezelStyle(NSBezelStyle::Push);
        settings_btn.setTitle(&NSString::from_str("AI Settings…"));
        unsafe {
            settings_btn.setTarget(Some(target));
            settings_btn.setAction(Some(sel!(flowchartOpenAiSettings:)));
        }
        content.addSubview(&settings_btn);

        if let Some(ref vmsg) = session.flowchart_voice_status {
            let vlbl = make_label(
                mtm,
                vmsg,
                NSRect::new(
                    NSPoint::new(152.0, top_body - ah + 6.0),
                    NSSize::new(width - 170.0, 16.0),
                ),
                10.5,
                false,
            );
            vlbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 0.78, 0.42, 1.0,
            )));
            content.addSubview(&vlbl);
        }

        top_body -= ah;
    }

    // ── Optional First-Time Animated Walkthrough Prompt OR Live Caption Banner ──
    if !session.menu_prefs.flowchart_walkthrough_seen {
        let bh = 54.0;
        let banner = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, top_body - bh), NSSize::new(width, bh)),
        );
        banner.setBoxType(NSBoxType::Custom);
        banner.setBorderWidth(0.0);
        banner.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.13, 0.24, 0.42, 1.0,
        ));
        content.addSubview(&banner);

        let b_title = make_label(
            mtm,
            "New to Workflow Flowchart? Try the Quick Animated Walkthrough",
            NSRect::new(
                NSPoint::new(16.0, top_body - 24.0),
                NSSize::new(660.0, 18.0),
            ),
            12.5,
            true,
        );
        content.addSubview(&b_title);

        let b_sub = make_label(
            mtm,
            "Watch Russet build a complete action with a live Variable (`contrast_boost`), wire Smart Suggestions, and run it live on your image.",
            NSRect::new(NSPoint::new(16.0, top_body - 44.0), NSSize::new(720.0, 16.0)),
            11.0,
            false,
        );
        b_sub.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.84, 0.90, 0.98, 1.0,
        )));
        content.addSubview(&b_sub);

        let play_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(
                NSPoint::new(width - 266.0, top_body - 40.0),
                NSSize::new(186.0, 26.0),
            ),
        );
        play_btn.setBezelStyle(NSBezelStyle::Push);
        play_btn.setTitle(&NSString::from_str("Play Animated Walkthrough"));
        unsafe {
            play_btn.setTarget(Some(target));
            play_btn.setAction(Some(sel!(flowchartPlayWalkthrough:)));
        }
        content.addSubview(&play_btn);

        let skip_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(
                NSPoint::new(width - 74.0, top_body - 40.0),
                NSSize::new(60.0, 26.0),
            ),
        );
        skip_btn.setBezelStyle(NSBezelStyle::Push);
        skip_btn.setTitle(&NSString::from_str("Skip"));
        unsafe {
            skip_btn.setTarget(Some(target));
            skip_btn.setAction(Some(sel!(flowchartSkipWalkthrough:)));
        }
        content.addSubview(&skip_btn);

        top_body -= bh;
    } else if let Some(cap) = session.flowchart_caption.as_deref() {
        let bh = 32.0;
        let banner = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, top_body - bh), NSSize::new(width, bh)),
        );
        banner.setBoxType(NSBoxType::Custom);
        banner.setBorderWidth(0.0);
        banner.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.12, 0.22, 0.36, 1.0,
        ));
        content.addSubview(&banner);

        let cap_lbl = make_label(
            mtm,
            cap,
            NSRect::new(
                NSPoint::new(16.0, top_body - 24.0),
                NSSize::new(width - 32.0, 18.0),
            ),
            11.5,
            true,
        );
        content.addSubview(&cap_lbl);
        top_body -= bh;
    }

    // ── Bottom Status Bar (height 30px) ──
    let status_h = 30.0;
    let sb = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, status_h)),
    );
    sb.setBoxType(NSBoxType::Custom);
    sb.setBorderWidth(0.0);
    sb.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.09, 0.105, 0.14, 1.0,
    ));
    content.addSubview(&sb);

    let status_lbl = make_label(
        mtm,
        &session.flowchart_status,
        NSRect::new(NSPoint::new(14.0, 6.0), NSSize::new(width - 28.0, 18.0)),
        11.0,
        false,
    );
    status_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.74, 0.80, 0.88, 1.0,
    )));
    content.addSubview(&status_lbl);

    // ── Main Split: Left Graph Canvas (840px) | Right Inspector Sidebar (340px) ──
    let sidebar_w = 340.0;
    let canvas_w = width - sidebar_w;
    let body_h = (top_body - status_h).max(200.0);

    let node_w = 164.0;
    let node_h = 74.0;

    // Collect wire endpoints in flipped canvas coordinates
    let mut wires = Vec::new();
    for e in &session.flowchart.edges {
        if let (Some(src), Some(dst)) = (
            session.flowchart.node(e.from_node_id),
            session.flowchart.node(e.to_node_id),
        ) {
            let x0 = src.x + node_w;
            let y0 = src.y + node_h * 0.5;
            let x1 = dst.x;
            let y1 = dst.y + node_h * 0.5;
            wires.push((x0, y0, x1, y1, src.kind == FlowNodeKind::Variable));
        }
    }

    let graph_view: Retained<RussetFlowchartWiresView> = {
        let this = mtm
            .alloc::<RussetFlowchartWiresView>()
            .set_ivars(FlowchartCanvasIvars { wires });
        unsafe {
            msg_send![
                super(this),
                initWithFrame: NSRect::new(NSPoint::new(0.0, status_h), NSSize::new(canvas_w, body_h))
            ]
        }
    };

    // Place node cards + clickable IN / OUT port buttons inside the flipped graph_view
    for node in &session.flowchart.nodes {
        let is_selected = session.flowchart_selected_node == Some(node.id);
        let is_running = session.flowchart_active_node == Some(node.id);
        let is_done = session.flowchart_completed_nodes.contains(&node.id);
        let (ar, ag, ab) = node.kind.category().accent_rgb();

        let card = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(node.x, node.y), NSSize::new(node_w, node_h)),
        );
        card.setBoxType(NSBoxType::Custom);
        card.setCornerRadius(10.0);
        card.setBorderWidth(if is_running {
            3.0
        } else if is_selected {
            2.0
        } else {
            1.0
        });
        card.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            if is_running { 0.18 } else { 0.13 },
            if is_running { 0.21 } else { 0.16 },
            if is_running { 0.28 } else { 0.22 },
            0.98,
        ));
        if is_running {
            card.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 0.78, 0.22, 1.0,
            ));
        } else if is_selected {
            card.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(ar, ag, ab, 1.0));
        } else {
            card.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                1.0, 1.0, 1.0, 0.16,
            ));
        }
        graph_view.addSubview(&card);

        let stripe = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(
                NSPoint::new(node.x + 8.0, node.y + 6.0),
                NSSize::new(node_w - 16.0, 4.0),
            ),
        );
        stripe.setBoxType(NSBoxType::Custom);
        stripe.setBorderWidth(0.0);
        stripe.setCornerRadius(2.0);
        stripe.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(ar, ag, ab, 1.0));
        graph_view.addSubview(&stripe);

        let heading = if is_running {
            format!("▶ {}", node.title)
        } else if is_done {
            format!("✓ {}", node.title)
        } else {
            node.title.clone()
        };
        let n_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(
                NSPoint::new(node.x + 8.0, node.y + 13.0),
                NSSize::new(node_w - 16.0, 22.0),
            ),
        );
        n_btn.setBordered(false);
        n_btn.setTitle(&NSString::from_str(&heading));
        n_btn.setFont(Some(&NSFont::boldSystemFontOfSize(11.5)));
        n_btn.setTag(node.id as isize);
        unsafe {
            n_btn.setTarget(Some(target));
            n_btn.setAction(Some(sel!(flowchartSelectNode:)));
        }
        graph_view.addSubview(&n_btn);

        let summary = if node.kind == FlowNodeKind::Axon {
            if let Some(ref prog) = node.axon_program {
                let sh: String = prog.algorithm_hash.chars().take(6).collect();
                format!("{} ops · #{sh}", prog.ops.len())
            } else {
                "Axon Step".into()
            }
        } else if node.kind == FlowNodeKind::Variable {
            format!(
                "{} = {:.1}",
                node.variable_name.as_deref().unwrap_or("var"),
                node.variable_value.unwrap_or(0.0)
            )
        } else {
            let resolved = session.flowchart.resolved_parameters(node.id);
            if resolved.is_empty() {
                node.kind.category().label().to_string()
            } else {
                resolved
                    .iter()
                    .take(2)
                    .map(|(k, v)| format!("{k}: {v:.1}"))
                    .collect::<Vec<_>>()
                    .join(" · ")
            }
        };
        let sub_lbl = make_label(
            mtm,
            &summary,
            NSRect::new(
                NSPoint::new(node.x + 10.0, node.y + 36.0),
                NSSize::new(node_w - 20.0, 16.0),
            ),
            10.0,
            false,
        );
        sub_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.72, 0.78, 0.88, 1.0,
        )));
        graph_view.addSubview(&sub_lbl);

        // Input port button
        if node.kind.has_input_port() {
            let in_sel = session
                .flowchart_selected_port
                .is_some_and(|p| p.node_id == node.id && !p.is_output);
            let in_btn = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                NSRect::new(
                    NSPoint::new(node.x + 6.0, node.y + 52.0),
                    NSSize::new(42.0, 18.0),
                ),
            );
            in_btn.setBezelStyle(NSBezelStyle::Push);
            in_btn.setTitle(&NSString::from_str(if in_sel {
                "● IN"
            } else {
                "○ IN"
            }));
            in_btn.setFont(Some(&NSFont::boldSystemFontOfSize(9.0)));
            in_btn.setTag(node.id as isize);
            unsafe {
                in_btn.setTarget(Some(target));
                in_btn.setAction(Some(sel!(flowchartSelectInPort:)));
            }
            graph_view.addSubview(&in_btn);
        }

        // Output port button
        if node.kind.has_output_port() {
            let out_sel = session
                .flowchart_selected_port
                .is_some_and(|p| p.node_id == node.id && p.is_output);
            let out_btn = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                NSRect::new(
                    NSPoint::new(node.x + node_w - 54.0, node.y + 52.0),
                    NSSize::new(48.0, 18.0),
                ),
            );
            out_btn.setBezelStyle(NSBezelStyle::Push);
            out_btn.setTitle(&NSString::from_str(if out_sel {
                "OUT ●"
            } else {
                "OUT ○"
            }));
            out_btn.setFont(Some(&NSFont::boldSystemFontOfSize(9.0)));
            out_btn.setTag(node.id as isize);
            unsafe {
                out_btn.setTarget(Some(target));
                out_btn.setAction(Some(sel!(flowchartSelectOutPort:)));
            }
            graph_view.addSubview(&out_btn);
        }
    }
    content.addSubview(&graph_view);

    // ── Right Sidebar (Scrollable Axon Live Preview + Smart Suggestions + Selected Node Inspector) ──
    let side_scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(
            NSPoint::new(canvas_w, status_h),
            NSSize::new(sidebar_w, body_h),
        ),
    );
    side_scroll.setHasVerticalScroller(true);
    side_scroll.setDrawsBackground(true);
    side_scroll.setBackgroundColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.10, 0.12, 0.165, 1.0,
    ));

    let side = make_flipped(
        mtm,
        NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(sidebar_w, body_h.max(920.0)),
        ),
    );

    let mut sy = 12.0;

    // 1) Pending Axon Live Preview + Compiled Code Card (shown immediately after Create Axon!)
    if let Some(ref pending_prog) = session.flowchart_pending_axon {
        build_axon_preview_card(
            mtm,
            &side,
            target,
            sidebar_w,
            &mut sy,
            "AXON COMPILED STEP (LIVE PREVIEW)",
            pending_prog,
            session.flowchart_pending_axon_preview.as_ref(),
            true,
            None,
        );
    }

    // 2) If an Axon node is selected (and no pending Axon hides it), show Selected Axon Live Preview card near top!
    let selected_axon_shown = if session.flowchart_pending_axon.is_none() {
        if let Some(node) = session
            .flowchart_selected_node
            .and_then(|id| session.flowchart.node(id))
            .filter(|n| n.kind == FlowNodeKind::Axon)
        {
            if let Some(ref prog) = node.axon_program {
                let strength = node.params.get("strength").copied().unwrap_or(1.0);
                build_axon_preview_card(
                    mtm,
                    &side,
                    target,
                    sidebar_w,
                    &mut sy,
                    "SELECTED AXON NODE (LIVE PREVIEW)",
                    prog,
                    session.flowchart_selected_axon_preview.as_ref(),
                    false,
                    Some((node.id, strength)),
                );
                true
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    let sug_hdr = make_label(
        mtm,
        "SMART PATH SUGGESTIONS (TOP 3)",
        NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 16.0)),
        10.5,
        true,
    );
    sug_hdr.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.42, 0.78, 1.0, 1.0,
    )));
    side.addSubview(&sug_hdr);
    sy += 22.0;

    if !session.menu_prefs.flowchart_smart_suggestions {
        let off_lbl = make_wrapped_label(
            mtm,
            "Smart Suggestions are turned off. Toggle 'Smart Suggestions (Top 3)' above to re-enable.",
            NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 44.0)),
            11.0,
            false,
            (0.75, 0.80, 0.88, 1.0),
        );
        side.addSubview(&off_lbl);
        sy += 52.0;
    } else {
        let suggestions = session.flowchart_current_suggestions();
        if suggestions.is_empty() {
            let empty_lbl = make_wrapped_label(
                mtm,
                "Click any node's IN or OUT port on the canvas to see the 3 most likely connected paths.",
                NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 44.0)),
                11.0,
                false,
                (0.75, 0.80, 0.88, 1.0),
            );
            side.addSubview(&empty_lbl);
            sy += 52.0;
        } else {
            for (idx, sug) in suggestions.iter().enumerate() {
                let card_h = 68.0;
                let scard = NSBox::initWithFrame(
                    NSBox::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(12.0, sy),
                        NSSize::new(sidebar_w - 24.0, card_h),
                    ),
                );
                scard.setBoxType(NSBoxType::Custom);
                scard.setCornerRadius(8.0);
                scard.setBorderWidth(1.0);
                scard.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    1.0, 1.0, 1.0, 0.05,
                ));
                scard.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.28, 0.72, 1.0, 0.35,
                ));
                side.addSubview(&scard);

                let s_btn = NSButton::initWithFrame(
                    NSButton::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(18.0, sy + 6.0),
                        NSSize::new(sidebar_w - 36.0, 22.0),
                    ),
                );
                s_btn.setBezelStyle(NSBezelStyle::Push);
                s_btn.setTitle(&NSString::from_str(&format!(
                    "+ {} ({}%)",
                    sug.title, sug.confidence_pct
                )));
                s_btn.setTag(idx as isize);
                unsafe {
                    s_btn.setTarget(Some(target));
                    s_btn.setAction(Some(sel!(flowchartApplySuggestion:)));
                }
                side.addSubview(&s_btn);

                let r_lbl = make_wrapped_label(
                    mtm,
                    &sug.reason,
                    NSRect::new(
                        NSPoint::new(20.0, sy + 32.0),
                        NSSize::new(sidebar_w - 40.0, 32.0),
                    ),
                    10.0,
                    false,
                    (0.75, 0.80, 0.88, 1.0),
                );
                side.addSubview(&r_lbl);
                sy += card_h + 8.0;
            }
        }
    }

    sy += 8.0;
    let insp_hdr = make_label(
        mtm,
        "SELECTED NODE INSPECTOR",
        NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 16.0)),
        10.5,
        true,
    );
    insp_hdr.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.96, 0.74, 0.22, 1.0,
    )));
    side.addSubview(&insp_hdr);
    sy += 22.0;

    if let Some(node) = session
        .flowchart_selected_node
        .and_then(|id| session.flowchart.node(id))
    {
        let nt = make_label(
            mtm,
            &node.title,
            NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 18.0)),
            12.5,
            true,
        );
        side.addSubview(&nt);
        sy += 22.0;

        if node.kind == FlowNodeKind::Axon && selected_axon_shown {
            // Already rendered full Axon Live Preview + Strength + Compiled Code card above!
        } else if node.kind == FlowNodeKind::Variable {
            let vname = node.variable_name.as_deref().unwrap_or("contrast_boost");
            let vval = node.variable_value.unwrap_or(42.0);
            let name_field = NSTextField::initWithFrame(
                NSTextField::alloc(mtm),
                NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 22.0)),
            );
            name_field.setStringValue(&NSString::from_str(vname));
            name_field.setEditable(true);
            name_field.setBezeled(true);
            name_field.setTag(node.id as isize);
            unsafe {
                name_field.setTarget(Some(target));
                name_field.setAction(Some(sel!(flowchartVarNameChanged:)));
            }
            side.addSubview(&name_field);
            sy += 26.0;

            let vl = make_label(
                mtm,
                &format!("Value: {vval:.1}"),
                NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 18.0)),
                11.0,
                false,
            );
            side.addSubview(&vl);
            sy += 20.0;

            let slider = NSSlider::initWithFrame(
                NSSlider::alloc(mtm),
                NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 22.0)),
            );
            slider.setMinValue(-100.0);
            slider.setMaxValue(100.0);
            slider.setDoubleValue(vval);
            slider.setTag(node.id as isize);
            unsafe {
                slider.setTarget(Some(target));
                slider.setAction(Some(sel!(flowchartVarSliderChanged:)));
            }
            side.addSubview(&slider);
            sy += 30.0;
        } else {
            let resolved = session.flowchart.resolved_parameters(node.id);
            for (pidx, (k, _)) in node.params.iter().enumerate() {
                let val = resolved.get(k).copied().unwrap_or(0.0);
                let pl = make_label(
                    mtm,
                    &format!("{k}: {val:.1}"),
                    NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 16.0)),
                    10.5,
                    false,
                );
                side.addSubview(&pl);
                sy += 17.0;

                let (min_v, max_v) = match k.as_str() {
                    "radius" => (0.5, 20.0),
                    "gamma" => (0.2, 3.0),
                    "strength" => (0.0, 10.0),
                    _ => (-100.0, 255.0),
                };
                let slider = NSSlider::initWithFrame(
                    NSSlider::alloc(mtm),
                    NSRect::new(NSPoint::new(14.0, sy), NSSize::new(sidebar_w - 28.0, 20.0)),
                );
                slider.setMinValue(min_v);
                slider.setMaxValue(max_v);
                slider.setDoubleValue(val);
                slider.setTag(((node.id as isize) << 8) | (pidx as isize));
                unsafe {
                    slider.setTarget(Some(target));
                    slider.setAction(Some(sel!(flowchartParamSliderChanged:)));
                }
                side.addSubview(&slider);
                sy += 24.0;
            }
        }

        if node.kind != FlowNodeKind::ActiveImage {
            let rm_btn = NSButton::initWithFrame(
                NSButton::alloc(mtm),
                NSRect::new(NSPoint::new(14.0, sy + 6.0), NSSize::new(124.0, 24.0)),
            );
            rm_btn.setBezelStyle(NSBezelStyle::Push);
            rm_btn.setTitle(&NSString::from_str("Remove Node"));
            unsafe {
                rm_btn.setTarget(Some(target));
                rm_btn.setAction(Some(sel!(flowchartRemoveNode:)));
            }
            side.addSubview(&rm_btn);
        }
    }

    let total_side_h = (sy + 48.0).max(body_h);
    side.setFrameSize(NSSize::new(sidebar_w, total_side_h));
    side_scroll.setDocumentView(Some(&side));
    content.addSubview(&side_scroll);
    panel.setContentView(Some(&content));
    panel.makeKeyAndOrderFront(None);

    NativeDialogPanel {
        kind: dlg.spec.kind,
        panel,
        value_labels: Vec::new(),
        sliders: Vec::new(),
        toggles: Vec::new(),
        dropdowns: Vec::new(),
        color_wells: Vec::new(),
        control_keys: Vec::new(),
        interactive_canvases: Vec::new(),
        settings_cat: 0,
        shortcuts_query: String::new(),
        shortcuts_scope: 0,
        tour_route: 0,
        tour_step: 0,
        flowchart_rev: session.flowchart_revision,
        flowchart_prompt_field: prompt_field_out,
    }
}

fn build_script_action_studio(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    session: &RussetSession,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
) -> NativeDialogPanel {
    let width = 1080.0;
    let height = 660.0;
    let (panel, content) =
        create_base_dialog_panel(mtm, parent, "Script & Action Runner Studio", width, height);
    panel.setHidesOnDeactivate(false);
    let pf = parent.frame();
    let fx = (pf.origin.x + pf.size.width - width - 36.0).max(pf.origin.x + 24.0);
    let fy = (pf.origin.y + 40.0).max(pf.origin.y + (pf.size.height - height) * 0.35);
    panel.setFrameOrigin(NSPoint::new(fx, fy));

    // Top bar
    let tb_bg = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, height - 48.0), NSSize::new(width, 48.0)),
    );
    tb_bg.setBoxType(NSBoxType::Custom);
    tb_bg.setBorderWidth(0.0);
    tb_bg.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.10, 0.12, 0.165, 1.0,
    ));
    content.addSubview(&tb_bg);

    let title_lbl = make_label(
        mtm,
        "Script & Action Studio",
        NSRect::new(NSPoint::new(14.0, height - 34.0), NSSize::new(166.0, 20.0)),
        13.5,
        true,
    );
    content.addSubview(&title_lbl);

    // Filter buttons
    let mut fx_btn = 186.0;
    for (idx, &flt) in ScriptStudioFilter::ALL.iter().enumerate() {
        let bw = match flt {
            ScriptStudioFilter::All => 46.0,
            ScriptStudioFilter::Actions => 98.0,
            ScriptStudioFilter::ExtendScript => 124.0,
            ScriptStudioFilter::Ours => 152.0,
        };
        let active = session.script_studio_filter == flt;
        let btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(fx_btn, height - 37.0), NSSize::new(bw, 26.0)),
        );
        btn.setBezelStyle(NSBezelStyle::Push);
        btn.setTitle(&NSString::from_str(&if active {
            format!("● {}", flt.label())
        } else {
            flt.label().to_string()
        }));
        btn.setTag(idx as isize);
        unsafe {
            btn.setTarget(Some(target));
            btn.setAction(Some(sel!(scriptStudioSetFilter:)));
        }
        content.addSubview(&btn);
        fx_btn += bw + 4.0;
    }

    let open_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(626.0, height - 37.0), NSSize::new(124.0, 26.0)),
    );
    open_btn.setBezelStyle(NSBezelStyle::Push);
    open_btn.setTitle(&NSString::from_str("Open Script/.atn…"));
    unsafe {
        open_btn.setTarget(Some(target));
        open_btn.setAction(Some(sel!(scriptStudioOpenFile:)));
    }
    content.addSubview(&open_btn);

    let save_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(754.0, height - 37.0), NSSize::new(66.0, 26.0)),
    );
    save_btn.setBezelStyle(NSBezelStyle::Push);
    save_btn.setTitle(&NSString::from_str("Save…"));
    unsafe {
        save_btn.setTarget(Some(target));
        save_btn.setAction(Some(sel!(scriptStudioSaveFile:)));
    }
    content.addSubview(&save_btn);

    let flow_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(824.0, height - 37.0), NSSize::new(86.0, 26.0)),
    );
    flow_btn.setBezelStyle(NSBezelStyle::Push);
    flow_btn.setTitle(&NSString::from_str("Flowchart"));
    unsafe {
        flow_btn.setTarget(Some(target));
        flow_btn.setAction(Some(sel!(scriptStudioOpenFlowchart:)));
    }
    content.addSubview(&flow_btn);

    let run_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(NSPoint::new(914.0, height - 37.0), NSSize::new(152.0, 26.0)),
    );
    run_btn.setBezelStyle(NSBezelStyle::Push);
    run_btn.setTitle(&NSString::from_str("▶ Run with GUI Settings"));
    run_btn.setKeyEquivalent(&NSString::from_str("\r"));
    unsafe {
        run_btn.setTarget(Some(target));
        run_btn.setAction(Some(sel!(scriptStudioRunSelected:)));
    }
    content.addSubview(&run_btn);

    // Bottom console bar
    let console_h = 34.0;
    let cb = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, console_h)),
    );
    cb.setBoxType(NSBoxType::Custom);
    cb.setBorderWidth(0.0);
    cb.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.075, 0.095, 0.135, 1.0,
    ));
    content.addSubview(&cb);

    let c_lbl = make_label(
        mtm,
        &session.script_studio_console,
        NSRect::new(NSPoint::new(14.0, 8.0), NSSize::new(width - 28.0, 18.0)),
        10.5,
        false,
    );
    c_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.72, 0.88, 0.82, 1.0,
    )));
    if let Some(mono) = NSFont::fontWithName_size(&NSString::from_str("Menlo"), 10.5) {
        c_lbl.setFont(Some(&mono));
    }
    content.addSubview(&c_lbl);

    let body_h = height - 48.0 - console_h;

    // Left Library Scroll List (280px)
    let list_w = 280.0;
    let list_scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, console_h), NSSize::new(list_w, body_h)),
    );
    list_scroll.setHasVerticalScroller(true);
    list_scroll.setDrawsBackground(true);
    list_scroll.setBackgroundColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.085, 0.105, 0.145, 1.0,
    ));
    let list_doc = make_flipped(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(list_w, body_h)),
    );
    let mut ly = 12.0;
    let lhdr = make_label(
        mtm,
        "SCRIPTS & ACTIONS LIBRARY",
        NSRect::new(NSPoint::new(12.0, ly), NSSize::new(list_w - 24.0, 14.0)),
        9.5,
        true,
    );
    lhdr.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.65, 0.72, 0.84, 1.0,
    )));
    list_doc.addSubview(&lhdr);
    ly += 20.0;

    for (idx, item) in session.script_studio_filtered_items().iter().enumerate() {
        let selected = item.id == session.script_studio_selected_id;
        let (ar, ag, ab) = item.kind.accent_rgb();
        let ch = 64.0;
        let card = NSBox::initWithFrame(
            NSBox::alloc(mtm),
            NSRect::new(NSPoint::new(10.0, ly), NSSize::new(list_w - 20.0, ch)),
        );
        card.setBoxType(NSBoxType::Custom);
        card.setCornerRadius(8.0);
        card.setBorderWidth(if selected { 1.6 } else { 1.0 });
        card.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            if selected { 0.17 } else { 0.125 },
            if selected { 0.22 } else { 0.145 },
            if selected { 0.34 } else { 0.195 },
            1.0,
        ));
        card.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            if selected { ar } else { 1.0 },
            if selected { ag } else { 1.0 },
            if selected { ab } else { 1.0 },
            if selected { 0.95 } else { 0.10 },
        ));
        list_doc.addSubview(&card);

        let kind_lbl = make_label(
            mtm,
            &item.kind.display_name().to_ascii_uppercase(),
            NSRect::new(
                NSPoint::new(18.0, ly + 5.0),
                NSSize::new(list_w - 36.0, 12.0),
            ),
            8.5,
            true,
        );
        kind_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            ar, ag, ab, 1.0,
        )));
        list_doc.addSubview(&kind_lbl);

        let sel_btn = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(
                NSPoint::new(16.0, ly + 17.0),
                NSSize::new(list_w - 32.0, 20.0),
            ),
        );
        sel_btn.setBordered(false);
        sel_btn.setTitle(&NSString::from_str(&item.name));
        sel_btn.setFont(Some(&NSFont::boldSystemFontOfSize(11.5)));
        sel_btn.setTag(idx as isize);
        unsafe {
            sel_btn.setTarget(Some(target));
            sel_btn.setAction(Some(sel!(scriptStudioSelectItem:)));
        }
        list_doc.addSubview(&sel_btn);

        let sub = make_wrapped_label(
            mtm,
            &item.subtitle,
            NSRect::new(
                NSPoint::new(18.0, ly + 37.0),
                NSSize::new(list_w - 36.0, 24.0),
            ),
            9.5,
            false,
            (0.68, 0.74, 0.84, 1.0),
        );
        list_doc.addSubview(&sub);
        ly += ch + 7.0;
    }
    list_doc.setFrameSize(NSSize::new(list_w, (ly + 16.0).max(body_h)));
    list_scroll.setDocumentView(Some(&list_doc));
    content.addSubview(&list_scroll);

    // Center: Interactive Auto-Generated Parameter GUI + Live Preview
    let code_w = if session.script_studio_show_code {
        350.0
    } else {
        0.0
    };
    let center_w = width - list_w - code_w;
    let center_scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(
            NSPoint::new(list_w, console_h),
            NSSize::new(center_w, body_h),
        ),
    );
    center_scroll.setHasVerticalScroller(true);
    center_scroll.setDrawsBackground(true);
    center_scroll.setBackgroundColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
        0.095, 0.115, 0.16, 1.0,
    ));
    let center_doc = make_flipped(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(center_w, body_h)),
    );

    let mut cy = 14.0;
    if let Some(item) = session.script_studio_selected_item() {
        let (ar, ag, ab) = item.kind.accent_rgb();
        let name_lbl = make_label(
            mtm,
            &item.name,
            NSRect::new(NSPoint::new(16.0, cy), NSSize::new(center_w - 126.0, 20.0)),
            14.0,
            true,
        );
        center_doc.addSubview(&name_lbl);

        let code_cb = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(center_w - 104.0, cy), NSSize::new(92.0, 20.0)),
        );
        code_cb.setButtonType(NSButtonType::Switch);
        code_cb.setTitle(&NSString::from_str("Show Code"));
        code_cb.setState(if session.script_studio_show_code {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        unsafe {
            code_cb.setTarget(Some(target));
            code_cb.setAction(Some(sel!(scriptStudioToggleCode:)));
        }
        center_doc.addSubview(&code_cb);
        cy += 22.0;

        let sub_lbl = make_label(
            mtm,
            &item.subtitle,
            NSRect::new(NSPoint::new(16.0, cy), NSSize::new(center_w - 32.0, 16.0)),
            10.5,
            false,
        );
        sub_lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.70, 0.76, 0.86, 1.0,
        )));
        center_doc.addSubview(&sub_lbl);
        cy += 24.0;

        if let Some(ref surf) = session.script_studio_preview {
            let phdr = make_label(
                mtm,
                "LIVE GUI PREVIEW",
                NSRect::new(NSPoint::new(16.0, cy), NSSize::new(center_w - 32.0, 14.0)),
                9.5,
                true,
            );
            phdr.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.48, 0.82, 1.0, 1.0,
            )));
            center_doc.addSubview(&phdr);
            cy += 16.0;

            let ph = 180.0;
            let pbox = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(NSPoint::new(16.0, cy), NSSize::new(center_w - 32.0, ph)),
            );
            pbox.setBoxType(NSBoxType::Custom);
            pbox.setCornerRadius(8.0);
            pbox.setBorderWidth(1.2);
            pbox.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.04, 0.05, 0.08, 1.0,
            ));
            pbox.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                ar, ag, ab, 0.65,
            ));
            center_doc.addSubview(&pbox);

            if let Some(img) = surface_to_ns_image(surf) {
                let iv = NSImageView::initWithFrame(
                    NSImageView::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(22.0, cy + 6.0),
                        NSSize::new(center_w - 44.0, ph - 12.0),
                    ),
                );
                iv.setImage(Some(&img));
                iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                center_doc.addSubview(&iv);
            }
            cy += ph + 14.0;
        }

        let ghdr = make_label(
            mtm,
            &format!(
                "INTERACTIVE PARAMETER GUI ({} CONTROLS)",
                session.script_studio_params.len()
            ),
            NSRect::new(NSPoint::new(16.0, cy), NSSize::new(center_w - 32.0, 16.0)),
            10.5,
            true,
        );
        ghdr.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            ar, ag, ab, 1.0,
        )));
        center_doc.addSubview(&ghdr);
        cy += 22.0;

        if session.script_studio_params.is_empty() {
            let empty = make_wrapped_label(
                mtm,
                "No tunable variables detected in this item. Click 'Run with GUI Settings' to execute directly, or open any .jsx / .axon / .flow.json with parameters.",
                NSRect::new(NSPoint::new(16.0, cy), NSSize::new(center_w - 32.0, 44.0)),
                10.5,
                false,
                (0.68, 0.74, 0.84, 1.0),
            );
            center_doc.addSubview(&empty);
            cy += 50.0;
        } else {
            for (pidx, param) in session.script_studio_params.iter().enumerate() {
                match &param.control {
                    ScriptParamControl::Slider {
                        min,
                        max,
                        value,
                        step,
                    } => {
                        let val_str = if *step < 1.0 {
                            format!("{value:.2}")
                        } else {
                            format!("{value:.0}")
                        };
                        let pl = make_label(
                            mtm,
                            &format!("{}: {val_str}", param.label),
                            NSRect::new(NSPoint::new(16.0, cy), NSSize::new(center_w - 32.0, 16.0)),
                            11.0,
                            false,
                        );
                        center_doc.addSubview(&pl);
                        cy += 18.0;

                        let sl = NSSlider::initWithFrame(
                            NSSlider::alloc(mtm),
                            NSRect::new(NSPoint::new(16.0, cy), NSSize::new(center_w - 32.0, 20.0)),
                        );
                        sl.setMinValue(*min);
                        sl.setMaxValue(*max);
                        sl.setDoubleValue(*value);
                        sl.setTag(pidx as isize);
                        unsafe {
                            sl.setTarget(Some(target));
                            sl.setAction(Some(sel!(scriptStudioParamSlider:)));
                        }
                        center_doc.addSubview(&sl);
                        cy += 26.0;
                    }
                    ScriptParamControl::Toggle { value } => {
                        let cb = NSButton::initWithFrame(
                            NSButton::alloc(mtm),
                            NSRect::new(NSPoint::new(16.0, cy), NSSize::new(center_w - 32.0, 20.0)),
                        );
                        cb.setButtonType(NSButtonType::Switch);
                        cb.setTitle(&NSString::from_str(&param.label));
                        cb.setState(if *value {
                            NSControlStateValueOn
                        } else {
                            NSControlStateValueOff
                        });
                        cb.setTag(pidx as isize);
                        unsafe {
                            cb.setTarget(Some(target));
                            cb.setAction(Some(sel!(scriptStudioParamToggle:)));
                        }
                        center_doc.addSubview(&cb);
                        cy += 26.0;
                    }
                    ScriptParamControl::Choice { options, selected } => {
                        let cl = make_label(
                            mtm,
                            &param.label,
                            NSRect::new(NSPoint::new(16.0, cy + 3.0), NSSize::new(130.0, 16.0)),
                            11.0,
                            false,
                        );
                        center_doc.addSubview(&cl);
                        let pop = NSPopUpButton::initWithFrame_pullsDown(
                            NSPopUpButton::alloc(mtm),
                            NSRect::new(
                                NSPoint::new(152.0, cy),
                                NSSize::new((center_w - 170.0).max(140.0), 24.0),
                            ),
                            false,
                        );
                        for opt in options {
                            pop.addItemWithTitle(&NSString::from_str(opt));
                        }
                        pop.selectItemAtIndex(
                            (*selected).min(options.len().saturating_sub(1)) as isize
                        );
                        pop.setTag(pidx as isize);
                        unsafe {
                            pop.setTarget(Some(target));
                            pop.setAction(Some(sel!(scriptStudioParamChoice:)));
                        }
                        center_doc.addSubview(&pop);
                        cy += 30.0;
                    }
                }
            }
        }
    }
    center_doc.setFrameSize(NSSize::new(center_w, (cy + 24.0).max(body_h)));
    center_scroll.setDocumentView(Some(&center_doc));
    content.addSubview(&center_scroll);

    // Right: Live Script Source viewer synced with GUI controls
    if session.script_studio_show_code {
        let code_scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            NSRect::new(
                NSPoint::new(list_w + center_w, console_h),
                NSSize::new(code_w, body_h),
            ),
        );
        code_scroll.setHasVerticalScroller(true);
        code_scroll.setDrawsBackground(true);
        code_scroll.setBackgroundColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.06, 0.075, 0.11, 1.0,
        ));
        let src_text = session
            .script_studio_selected_item()
            .map(|i| i.source.as_str())
            .unwrap_or("");
        let line_count = src_text.lines().count().max(12) as f64;
        let doc_h = (line_count * 15.0 + 50.0).max(body_h);
        let code_doc = make_flipped(
            mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(code_w, doc_h)),
        );
        let chdr = make_label(
            mtm,
            "LIVE SCRIPT SOURCE (SYNCED WITH GUI)",
            NSRect::new(NSPoint::new(12.0, 12.0), NSSize::new(code_w - 24.0, 14.0)),
            9.5,
            true,
        );
        chdr.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.62, 0.72, 0.85, 1.0,
        )));
        code_doc.addSubview(&chdr);

        let src_lbl = make_wrapped_label(
            mtm,
            src_text,
            NSRect::new(
                NSPoint::new(12.0, 32.0),
                NSSize::new(code_w - 24.0, doc_h - 40.0),
            ),
            9.8,
            false,
            (0.78, 0.92, 1.0, 1.0),
        );
        if let Some(mono) = NSFont::fontWithName_size(&NSString::from_str("Menlo"), 9.8) {
            src_lbl.setFont(Some(&mono));
        }
        code_doc.addSubview(&src_lbl);
        code_scroll.setDocumentView(Some(&code_doc));
        content.addSubview(&code_scroll);
    }

    panel.setContentView(Some(&content));
    panel.makeKeyAndOrderFront(None);

    NativeDialogPanel {
        kind: dlg.spec.kind,
        panel,
        value_labels: Vec::new(),
        sliders: Vec::new(),
        toggles: Vec::new(),
        dropdowns: Vec::new(),
        color_wells: Vec::new(),
        control_keys: Vec::new(),
        interactive_canvases: Vec::new(),
        settings_cat: 0,
        shortcuts_query: String::new(),
        shortcuts_scope: 0,
        tour_route: 0,
        tour_step: 0,
        flowchart_rev: session.script_studio_revision,
        flowchart_prompt_field: None,
    }
}

/// Dynamically builds a native macOS `DarkAqua` movable `NSPanel` for ANY of Russet's 80 dialogs.
pub fn build_native_dialog_panel(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    session: &RussetSession,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
    preserved_origin: Option<NSPoint>,
) -> NativeDialogPanel {
    if dlg.spec.kind == DialogKind::ScriptActionStudio {
        let p = build_script_action_studio(mtm, parent, session, dlg, target);
        if let Some(origin) = preserved_origin {
            p.panel.setFrameOrigin(origin);
        }
        return p;
    }
    if dlg.spec.kind == DialogKind::WorkflowFlowchart {
        let p = build_workflow_flowchart_studio(mtm, parent, session, dlg, target);
        if let Some(origin) = preserved_origin {
            p.panel.setFrameOrigin(origin);
        }
        return p;
    }
    if dlg.spec.kind == DialogKind::KeyboardShortcuts {
        let p = build_keyboard_shortcuts_studio(mtm, parent, dlg, target);
        if let Some(origin) = preserved_origin {
            p.panel.setFrameOrigin(origin);
        }
        return p;
    }
    if dlg.spec.kind == DialogKind::Settings {
        return build_settings_studio(mtm, parent, dlg, target, preserved_origin);
    }
    if dlg.spec.kind == DialogKind::WelcomeTour {
        let p = build_welcome_tour_studio(mtm, parent, dlg, target);
        if let Some(origin) = preserved_origin {
            p.panel.setFrameOrigin(origin);
        }
        return p;
    }
    if dlg.spec.kind == DialogKind::WhatsNew {
        return build_whats_new_studio(mtm, parent, dlg, target);
    }

    let width = dlg.spec.width.max(380.0) as f64;
    let row_h = 30.0;
    let footer_h = 52.0;
    let top_pad = 14.0;
    let rows_h: f64 = dlg
        .spec
        .controls
        .iter()
        .map(|c| match c {
            DialogControl::InteractiveCanvas { height, .. } => (*height as f64) + 12.0,
            DialogControl::Separator => 14.0,
            _ => row_h,
        })
        .sum::<f64>()
        + 14.0;
    let needs_scroll = rows_h > 560.0;
    let body_view_h = rows_h.min(560.0);
    let height = (top_pad + body_view_h + footer_h).clamp(150.0, 680.0);

    let (panel, content) = create_base_dialog_panel(mtm, parent, dlg.spec.title, width, height);

    let inner_w = if needs_scroll { width - 16.0 } else { width };
    let container_h = if needs_scroll { rows_h } else { body_view_h };
    let body_view = make_flipped(
        mtm,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(inner_w, container_h)),
    );

    let mut y = 6.0;
    let mut value_labels = Vec::new();
    let mut sliders = Vec::new();
    let mut toggles = Vec::new();
    let mut dropdowns = Vec::new();
    let mut color_wells = Vec::new();
    let mut control_keys = Vec::new();
    let mut interactive_canvases = Vec::new();

    for ctrl in &dlg.spec.controls {
        let step_h = match ctrl {
            DialogControl::InteractiveCanvas { height: ch, .. } => (*ch as f64) + 12.0,
            DialogControl::Separator => 14.0,
            _ => row_h,
        };
        match *ctrl {
            DialogControl::InteractiveCanvas {
                kind,
                width: cw,
                height: ch,
                ..
            } => {
                let vw = (cw as f64).min(inner_w - 32.0);
                let vh = ch as f64;
                let vx = ((inner_w - vw) * 0.5).max(16.0);
                let view = RussetInteractiveCanvasView::new(
                    mtm,
                    NSRect::new(NSPoint::new(vx, y + 4.0), NSSize::new(vw, vh)),
                    kind,
                );
                body_view.addSubview(&view);
                interactive_canvases.push(view);
            }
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
                    NSRect::new(NSPoint::new(16.0, y + 5.0), NSSize::new(124.0, 20.0)),
                    12.0,
                    false,
                );
                body_view.addSubview(&lbl);

                let unit_w = if unit.is_empty() { 0.0 } else { 22.0 };
                let field_w = 56.0;
                let sl_w = (inner_w - 142.0 - field_w - unit_w - 24.0).max(70.0);
                let sl = NSSlider::initWithFrame(
                    NSSlider::alloc(mtm),
                    NSRect::new(NSPoint::new(142.0, y + 4.0), NSSize::new(sl_w, 22.0)),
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
                body_view.addSubview(&sl);
                sliders.push((key.to_string(), sl));

                let fx = inner_w - field_w - unit_w - 16.0;
                let tf = NSTextField::initWithFrame(
                    NSTextField::alloc(mtm),
                    NSRect::new(NSPoint::new(fx, y + 4.0), NSSize::new(field_w, 21.0)),
                );
                tf.setAlignment(NSTextAlignment::Right);
                tf.setFont(Some(&NSFont::systemFontOfSize(11.5)));
                tf.setStringValue(&NSString::from_str(&format!(
                    "{:.*}",
                    decimals as usize, val
                )));
                tf.setTag(idx as isize);
                unsafe {
                    tf.setTarget(Some(target));
                    tf.setAction(Some(sel!(dialogFloatTextChanged:)));
                }
                body_view.addSubview(&tf);
                value_labels.push((key.to_string(), tf, unit, decimals));

                if !unit.is_empty() {
                    let ul = make_label(
                        mtm,
                        unit,
                        NSRect::new(
                            NSPoint::new(fx + field_w + 3.0, y + 5.0),
                            NSSize::new(unit_w, 18.0),
                        ),
                        11.0,
                        false,
                    );
                    ul.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                        0.68, 0.70, 0.74, 1.0,
                    )));
                    body_view.addSubview(&ul);
                }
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
                    NSRect::new(NSPoint::new(16.0, y + 5.0), NSSize::new(136.0, 20.0)),
                    12.0,
                    false,
                );
                body_view.addSubview(&lbl);

                if (max - min) <= 500 {
                    let unit_w = if unit.is_empty() { 0.0 } else { 32.0 };
                    let field_w = 54.0;
                    let sl_w = (inner_w - 154.0 - field_w - unit_w - 24.0).max(60.0);
                    let sl = NSSlider::initWithFrame(
                        NSSlider::alloc(mtm),
                        NSRect::new(NSPoint::new(154.0, y + 4.0), NSSize::new(sl_w, 22.0)),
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
                    body_view.addSubview(&sl);
                    sliders.push((key.to_string(), sl));

                    let fx = inner_w - field_w - unit_w - 16.0;
                    let tf = NSTextField::initWithFrame(
                        NSTextField::alloc(mtm),
                        NSRect::new(NSPoint::new(fx, y + 4.0), NSSize::new(field_w, 21.0)),
                    );
                    tf.setAlignment(NSTextAlignment::Right);
                    tf.setFont(Some(&NSFont::systemFontOfSize(11.5)));
                    tf.setStringValue(&NSString::from_str(&val.to_string()));
                    tf.setTag(idx as isize);
                    unsafe {
                        tf.setTarget(Some(target));
                        tf.setAction(Some(sel!(dialogIntTextChanged:)));
                    }
                    body_view.addSubview(&tf);
                    value_labels.push((key.to_string(), tf, unit, 0));

                    if !unit.is_empty() {
                        let ul = make_label(
                            mtm,
                            unit,
                            NSRect::new(
                                NSPoint::new(fx + field_w + 3.0, y + 5.0),
                                NSSize::new(unit_w, 18.0),
                            ),
                            11.0,
                            false,
                        );
                        ul.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                            0.68, 0.70, 0.74, 1.0,
                        )));
                        body_view.addSubview(&ul);
                    }
                } else {
                    let tf = NSTextField::initWithFrame(
                        NSTextField::alloc(mtm),
                        NSRect::new(NSPoint::new(156.0, y + 4.0), NSSize::new(110.0, 22.0)),
                    );
                    tf.setAlignment(NSTextAlignment::Right);
                    tf.setStringValue(&NSString::from_str(&val.to_string()));
                    tf.setTag(idx as isize);
                    unsafe {
                        tf.setTarget(Some(target));
                        tf.setAction(Some(sel!(dialogIntTextChanged:)));
                    }
                    body_view.addSubview(&tf);
                    value_labels.push((key.to_string(), tf, unit, 0));
                    if !unit.is_empty() {
                        let u = make_label(
                            mtm,
                            unit,
                            NSRect::new(NSPoint::new(272.0, y + 5.0), NSSize::new(40.0, 20.0)),
                            11.5,
                            false,
                        );
                        body_view.addSubview(&u);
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
                    NSRect::new(
                        NSPoint::new(16.0, y + 5.0),
                        NSSize::new(inner_w - 32.0, 20.0),
                    ),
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
                body_view.addSubview(&cb);
                toggles.push((key.to_string(), cb));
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
                    NSRect::new(NSPoint::new(16.0, y + 5.0), NSSize::new(136.0, 20.0)),
                    12.0,
                    false,
                );
                body_view.addSubview(&lbl);

                let pop = NSPopUpButton::initWithFrame_pullsDown(
                    NSPopUpButton::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(154.0, y + 3.0),
                        NSSize::new(inner_w - 172.0, 24.0),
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
                body_view.addSubview(&pop);
                dropdowns.push((key.to_string(), pop));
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
                    NSRect::new(NSPoint::new(16.0, y + 5.0), NSSize::new(116.0, 20.0)),
                    12.0,
                    false,
                );
                body_view.addSubview(&lbl);
                let tf = NSTextField::initWithFrame(
                    NSTextField::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(136.0, y + 4.0),
                        NSSize::new(inner_w - 154.0, 22.0),
                    ),
                );
                tf.setStringValue(&NSString::from_str(&val));
                tf.setTag(idx as isize);
                unsafe {
                    tf.setTarget(Some(target));
                    tf.setAction(Some(sel!(dialogTextChanged:)));
                }
                body_view.addSubview(&tf);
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
                    NSRect::new(NSPoint::new(16.0, y + 5.0), NSSize::new(136.0, 20.0)),
                    12.0,
                    false,
                );
                body_view.addSubview(&lbl);
                let cw = NSColorWell::initWithFrame(
                    NSColorWell::alloc(mtm),
                    NSRect::new(NSPoint::new(156.0, y + 3.0), NSSize::new(48.0, 24.0)),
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
                body_view.addSubview(&cw);
                color_wells.push((key.to_string(), cw));
            }
            DialogControl::InfoText { text } => {
                let is_header = text.len() < 26 && !text.ends_with('.');
                let lbl = make_label(
                    mtm,
                    text,
                    NSRect::new(
                        NSPoint::new(16.0, y + 6.0),
                        NSSize::new(inner_w - 32.0, 20.0),
                    ),
                    if is_header { 12.0 } else { 11.0 },
                    is_header,
                );
                if !is_header {
                    lbl.setTextColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                        0.72, 0.74, 0.78, 1.0,
                    )));
                }
                body_view.addSubview(&lbl);
            }
            DialogControl::Separator => {
                let sep = NSBox::initWithFrame(
                    NSBox::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(14.0, y + 6.0),
                        NSSize::new(inner_w - 28.0, 1.0),
                    ),
                );
                sep.setBoxType(NSBoxType::Separator);
                body_view.addSubview(&sep);
            }
        }
        y += step_h;
    }

    if needs_scroll {
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            NSRect::new(
                NSPoint::new(0.0, footer_h),
                NSSize::new(width, height - footer_h - top_pad),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        scroll.setDocumentView(Some(&body_view));
        content.addSubview(&scroll);
    } else {
        body_view.setFrame(NSRect::new(
            NSPoint::new(0.0, footer_h),
            NSSize::new(width, height - footer_h - top_pad),
        ));
        content.addSubview(&body_view);
    }

    // Footer separator + Preview toggle + Reset + Cancel / OK buttons
    let fsep = NSBox::initWithFrame(
        NSBox::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, footer_h - 4.0), NSSize::new(width, 1.0)),
    );
    fsep.setBoxType(NSBoxType::Separator);
    content.addSubview(&fsep);

    if dlg.spec.previewable {
        let pv = NSButton::initWithFrame(
            NSButton::alloc(mtm),
            NSRect::new(NSPoint::new(16.0, 14.0), NSSize::new(82.0, 22.0)),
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

    let reset_btn = NSButton::initWithFrame(
        NSButton::alloc(mtm),
        NSRect::new(
            NSPoint::new(if dlg.spec.previewable { 102.0 } else { 16.0 }, 11.0),
            NSSize::new(66.0, 28.0),
        ),
    );
    reset_btn.setBezelStyle(NSBezelStyle::Push);
    reset_btn.setTitle(&NSString::from_str("Reset"));
    unsafe {
        reset_btn.setTarget(Some(target));
        reset_btn.setAction(Some(sel!(dialogResetClicked:)));
    }
    content.addSubview(&reset_btn);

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
    panel.makeKeyAndOrderFront(None);

    NativeDialogPanel {
        kind: dlg.spec.kind,
        panel,
        value_labels,
        sliders,
        toggles,
        dropdowns,
        color_wells,
        control_keys,
        interactive_canvases,
        settings_cat: 0,
        shortcuts_query: String::new(),
        shortcuts_scope: 0,
        tour_route: 0,
        tour_step: 0,
        flowchart_rev: 0,
        flowchart_prompt_field: None,
    }
}

pub fn refresh_dialog_canvases(panel: &NativeDialogPanel) {
    for view in &panel.interactive_canvases {
        view.setNeedsDisplay(true);
    }
}

pub fn sync_all_dialog_value_labels(panel: &NativeDialogPanel, dlg: &ActiveDialogState) {
    for (k, _, _, _) in &panel.value_labels {
        if let Some(v) = dlg.values.get(k) {
            update_dialog_value_label(panel, k, v);
        }
    }
    for (k, sl) in &panel.sliders {
        if let Some(v) = dlg.values.get(k) {
            match *v {
                ControlValue::Float(f) => sl.setDoubleValue(f),
                ControlValue::Int(i) => sl.setDoubleValue(i as f64),
                _ => {}
            }
        }
    }
    for (k, cb) in &panel.toggles {
        if let Some(ControlValue::Bool(b)) = dlg.values.get(k) {
            cb.setState(if *b {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
    }
    for (k, pop) in &panel.dropdowns {
        if let Some(ControlValue::Choice(idx)) = dlg.values.get(k) {
            let max_i = (pop.numberOfItems() as usize).saturating_sub(1);
            pop.selectItemAtIndex((*idx).min(max_i) as isize);
        }
    }
    for (k, cw) in &panel.color_wells {
        if let Some(ControlValue::Rgb(rgb)) = dlg.values.get(k) {
            cw.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                rgb[0] as f64 / 255.0,
                rgb[1] as f64 / 255.0,
                rgb[2] as f64 / 255.0,
                1.0,
            ));
        }
    }
}

pub fn update_dialog_value_label(panel: &NativeDialogPanel, key: &str, value: &ControlValue) {
    for (k, lbl, _unit, dec) in &panel.value_labels {
        if k == key {
            let txt = match value {
                ControlValue::Float(v) => format!("{:.*}", *dec as usize, v),
                ControlValue::Int(v) => format!("{v}"),
                _ => continue,
            };
            lbl.setStringValue(&NSString::from_str(&txt));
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
