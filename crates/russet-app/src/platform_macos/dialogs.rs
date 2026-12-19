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
    NSImageScaling, NSImageView, NSPanel, NSPopUpButton, NSScrollView, NSSlider, NSTextAlignment,
    NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSData, NSPoint, NSRect, NSSize, NSString};

use russet_ui_core::{
    build_full_menu_tree, ActiveDialogState, ActiveTool, ControlValue, DialogControl, DialogKind,
    InteractiveCanvasKind, MenuNode, SpectrumDark, SETTINGS_CATEGORIES,
};

use super::canvas_view::draw_rgba8_surface;
use super::{
    cancel_dialog_panel_safe, close_about_panel_safe, commit_dialog_panel_safe, dismiss_splash_now,
    handle_dialog_canvas_pointer, with_mac_app, FlippedViewIvars, MacActionTarget,
    RussetFlippedView,
};

const SPLASH_JPG: &[u8] = include_bytes!("../../assets/russet_splash.jpg");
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
}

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
    }
}

fn build_settings_studio(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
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
    }
}

/// Dynamically builds a native macOS `DarkAqua` movable `NSPanel` for ANY of Russet's 80 dialogs.
pub fn build_native_dialog_panel(
    mtm: MainThreadMarker,
    parent: &NSWindow,
    dlg: &ActiveDialogState,
    target: &MacActionTarget,
) -> NativeDialogPanel {
    if dlg.spec.kind == DialogKind::KeyboardShortcuts {
        return build_keyboard_shortcuts_studio(mtm, parent, dlg, target);
    }
    if dlg.spec.kind == DialogKind::Settings {
        return build_settings_studio(mtm, parent, dlg, target);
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
