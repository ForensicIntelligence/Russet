#![allow(unused_imports, dead_code)]


use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, AnyThread, DeclaredClass, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertStyle, NSAppearance,
    NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationActivationPolicy, NSApplicationDelegate, NSApplicationDelegateReply,
    NSAutoresizingMaskOptions, NSBackingStoreType, NSBezelStyle, NSBezierPath, NSBox, NSBoxType,
    NSButton, NSColor, NSColorSpace, NSColorWell, NSControl, NSControlSize, NSControlStateValueOff,
    NSControlStateValueOn, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSFont,
    NSImage, NSImageScaling, NSImageView, NSMenu, NSMenuItem, NSModalResponseOK, NSOpenPanel,
    NSPasteboard, NSPopUpButton, NSSavePanel, NSScreen, NSScrollView, NSScroller,
    NSScrollerKnobStyle, NSScrollerPart, NSScrollerStyle, NSSegmentedControl, NSSlider,
    NSTextAlignment, NSTextField, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow,
    NSWindowDidDeminiaturizeNotification, NSWindowDidMoveNotification,
    NSWindowDidResizeNotification, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSData, NSDate, NSDefaultRunLoopMode, NSNotification,
    NSNotificationCenter, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSTimer,
    NSURL,
};

use russet_core::{BlendMode, LayerId};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_scripting::{ScriptHostCallbacks, ScriptUiResult, ScriptUiWidget};
use russet_ui_core::{
    build_full_menu_tree, ActiveTool, BackgroundChoice, CommandOutcome, ControlValue, DialogKind,
    DimensionUnit, GradientStyleUi, InteractiveCanvasKind, MenuBarPrefs, MenuNode, NewDocCategory,
    NewDocPreset, PendingExportRequest, Point2, ResolutionUnit, RussetSession,
    SelectionCombineMode, SpectrumDark, UpdateHints, Vec2,
};

use crate::launch::LaunchConfig;

use self::canvas_view::RussetCanvasView;
use self::dialogs::{
    build_native_dialog_panel, create_about_panel, create_splash_panel, make_label,
    refresh_dialog_canvases, sync_all_dialog_value_labels, update_dialog_value_label,
    NativeDialogPanel, RussetAboutPanel,
};
use self::home_and_new::{
    build_native_new_doc_panel, create_home_view, probe_macos_clipboard, read_macos_clipboard,
    write_macos_clipboard, NativeNewDocPanel, RussetHomeView,
};


use super::*;

impl MacAppState {
    pub(super) fn rebuild_tab_bar(&self) {
        clear_subviews(&self.tab_bar);
        let bar_w = self.tab_bar.bounds().size.width.max(200.0);

        // Flush Adobe Photoshop dark tab strip well + bottom 1px hairline
        self.tab_bar.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(bar_w.max(4000.0), 28.0)),
            SpectrumDark::TAB,
        ));
        self.tab_bar.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 27.0), NSSize::new(bar_w.max(4000.0), 1.0)),
            SpectrumDark::LINE,
        ));

        let mut x = 0.0;
        let active_idx = self.session.active_tab;
        let floating_count = self.session.tabs.iter().filter(|t| t.floating).count();
        // Strictly render ONLY docked tabs in the main tab bar so docked & floating never conflict!
        for (i, tab) in self.session.tabs.iter().enumerate() {
            if tab.floating {
                continue;
            }
            let is_active = i == active_idx;
            let title = tab.display_title();
            let tw = (title.len() as f64 * 6.6 + 42.0).clamp(160.0, 420.0);

            // Flush rectangular Adobe tab cell seamlessly joining the canvas
            let cell = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(x, 0.0),
                    NSSize::new(tw, if is_active { 28.0 } else { 27.0 }),
                ),
            );
            cell.setBoxType(NSBoxType::Custom);
            cell.setCornerRadius(0.0);
            cell.setFillColor(&rgba8_to_nscolor(if is_active {
                SpectrumDark::TAB_ACTIVE
            } else {
                SpectrumDark::TAB
            }));
            cell.setBorderWidth(0.0);
            self.tab_bar.addSubview(&cell);

            // Signature 2pt Adobe Spectrum Blue top bar on the active tab
            if is_active {
                self.tab_bar.addSubview(&make_bg_box(
                    self.mtm,
                    NSRect::new(NSPoint::new(x, 0.0), NSSize::new(tw, 2.0)),
                    SpectrumDark::ACCENT,
                ));
            }

            // Right 1px divider between tabs
            self.tab_bar.addSubview(&make_bg_box(
                self.mtm,
                NSRect::new(NSPoint::new(x + tw - 1.0, 0.0), NSSize::new(1.0, 28.0)),
                SpectrumDark::LINE,
            ));

            let btn: Retained<RussetTabButton> = {
                let this = self
                    .mtm
                    .alloc::<RussetTabButton>()
                    .set_ivars(TabButtonIvars {
                        tab_uid: tab.uid,
                        drag_origin: Cell::new(None),
                        torn_off: Cell::new(false),
                        reordered: Cell::new(false),
                    });
                unsafe {
                    msg_send![
                        super(this),
                        initWithFrame: NSRect::new(NSPoint::new(x + 6.0, 2.0), NSSize::new(tw - 28.0, 24.0))
                    ]
                }
            };
            btn.setBordered(false);
            btn.setAlignment(NSTextAlignment::Left);
            btn.setTitle(&NSString::from_str(&title));
            btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            let tab_tint = if is_active {
                NSColor::whiteColor()
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.68, 0.70, 0.74, 1.0)
            };
            btn.setContentTintColor(Some(&tab_tint));
            btn.setTag(tab.uid as isize);
            btn.setToolTip(Some(&NSString::from_str(&format!(
                "{} — Right-click for Tab Options",
                title
            ))));
            unsafe {
                btn.setTarget(Some(&*self.target));
                btn.setAction(Some(sel!(tabButtonClicked:)));
            }
            self.tab_bar.addSubview(&btn);

            let close_btn = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(x + tw - 21.0, 4.0), NSSize::new(18.0, 20.0)),
            );
            close_btn.setBordered(false);
            close_btn.setTitle(&NSString::from_str("×"));
            close_btn.setFont(Some(&NSFont::boldSystemFontOfSize(12.0)));
            close_btn.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.70, 0.72, 0.76, 1.0,
            )));
            close_btn.setTag(tab.uid as isize);
            close_btn.setToolTip(Some(&NSString::from_str("Close Tab (⌘W)")));
            unsafe {
                close_btn.setTarget(Some(&*self.target));
                close_btn.setAction(Some(sel!(tabCloseClicked:)));
            }
            self.tab_bar.addSubview(&close_btn);

            x += tw;
        }

        if !self.session.tabs.is_empty() && bar_w > 120.0 {
            let mut rx = bar_w - 6.0;
            let is_floating = self
                .session
                .active_tab_ref()
                .map(|t| t.floating)
                .unwrap_or(false);
            rx -= 82.0;
            let fbtn = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(rx, 3.0), NSSize::new(82.0, 22.0)),
            );
            fbtn.setBezelStyle(NSBezelStyle::Push);
            fbtn.setTitle(&NSString::from_str(if is_floating {
                "Dock Active"
            } else {
                "Float Win"
            }));
            fbtn.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            unsafe {
                fbtn.setTarget(Some(&*self.target));
                fbtn.setAction(Some(sel!(toggleFloatActiveTab:)));
            }
            self.tab_bar.addSubview(&fbtn);

            if floating_count > 0 && rx > 110.0 {
                rx -= 104.0;
                let wbtn = NSButton::initWithFrame(
                    NSButton::alloc(self.mtm),
                    NSRect::new(NSPoint::new(rx, 3.0), NSSize::new(98.0, 22.0)),
                );
                wbtn.setBezelStyle(NSBezelStyle::Push);
                wbtn.setTitle(&NSString::from_str(&format!(
                    "Floating ({floating_count}) ▾"
                )));
                wbtn.setFont(Some(&NSFont::systemFontOfSize(10.5)));
                unsafe {
                    wbtn.setTarget(Some(&*self.target));
                    wbtn.setAction(Some(sel!(floatingWindowsMenuClicked:)));
                }
                self.tab_bar.addSubview(&wbtn);
            }
        }
    }

    pub(super) fn rebuild_dock_body(&mut self) {
        clear_subviews(&self.dock_top_body);
        clear_subviews(&self.dock_mid_body);
        clear_subviews(&self.dock_bot_body);

        let tw = self.dock_top_body.bounds().size.width.max(240.0);
        let th = self.dock_top_body.bounds().size.height.max(120.0);
        match self.top_dock_tab {
            0 => self.build_color_inspector(tw, th),
            1 => self.build_swatches_inspector(tw, th),
            2 => self.build_gradients_inspector(tw, th),
            _ => self.build_info_inspector(tw, th),
        }

        let mw = self.dock_mid_body.bounds().size.width.max(240.0);
        let mh = self.dock_mid_body.bounds().size.height.max(120.0);
        match self.mid_dock_tab {
            0 => self.build_properties_inspector(mw, mh),
            1 => self.build_adjust_inspector(mw, mh),
            2 => self.build_actions_inspector(mw, mh),
            _ => self.build_history_inspector(mw, mh),
        }

        let bw = self.dock_bot_body.bounds().size.width.max(240.0);
        let bh = self.dock_bot_body.bounds().size.height.max(140.0);
        match self.bot_dock_tab {
            0 => self.build_layers_inspector(bw, bh),
            1 => self.build_channels_inspector(bw, bh),
            _ => self.build_paths_inspector(bw, bh),
        }

        self.rebuild_timeline_dock();
    }

    pub(super) fn rebuild_timeline_dock(&self) {
        clear_subviews(&self.timeline_dock);
        if !self.session.show_timeline {
            return;
        }
        let w = self.timeline_dock.bounds().size.width.max(260.0);
        let h = self.timeline_dock.bounds().size.height.max(96.0);
        self.timeline_dock.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w.max(3000.0), h)),
            SpectrumDark::PANEL,
        ));
        self.timeline_dock.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w.max(3000.0), 1.0)),
            SpectrumDark::LINE,
        ));

        let hdr = make_label(
            self.mtm,
            "Timeline (Frame Animation)",
            NSRect::new(NSPoint::new(10.0, 4.0), NSSize::new(172.0, 16.0)),
            11.0,
            true,
        );
        self.timeline_dock.addSubview(&hdr);

        let play_lbl = if self.session.timeline_playing {
            "■ Stop"
        } else {
            "▶ Play"
        };
        let tl_btns: [(&str, f64, f64, isize); 6] = [
            (play_lbl, 190.0, 56.0, 1),
            ("◀", 250.0, 26.0, 2),
            ("▶", 280.0, 26.0, 3),
            ("+ Frame", 316.0, 62.0, 4),
            ("Del", 382.0, 40.0, 5),
            ("×", (w - 28.0).max(430.0), 22.0, 6),
        ];
        for (title, bx, bw, tag) in tl_btns {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(bx, 2.0), NSSize::new(bw, 20.0)),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(title));
            b.setFont(Some(&NSFont::systemFontOfSize(10.0)));
            b.setTag(tag);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(timelineActionClicked:)));
            }
            self.timeline_dock.addSubview(&b);
        }

        let fps_lbl = make_label(
            self.mtm,
            &format!(
                "{} fps  ·  Frame {}/{}",
                self.session.timeline_fps,
                self.session.active_timeline_frame + 1,
                self.session.timeline_frame_count
            ),
            NSRect::new(NSPoint::new(430.0, 4.0), NSSize::new(160.0, 16.0)),
            10.5,
            false,
        );
        self.timeline_dock.addSubview(&fps_lbl);

        self.timeline_dock.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 24.0), NSSize::new(w.max(3000.0), 1.0)),
            SpectrumDark::LINE,
        ));

        // Horizontal clickable frame cards
        let card_w = 72.0;
        let card_h = 68.0;
        for i in 0..self.session.timeline_frame_count.min(18) {
            let cx = 10.0 + i as f64 * (card_w + 8.0);
            if cx + card_w > w - 8.0 {
                break;
            }
            let active = i == self.session.active_timeline_frame;
            let card = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(cx, 30.0), NSSize::new(card_w, card_h)),
            );
            card.setBoxType(NSBoxType::Custom);
            card.setCornerRadius(3.0);
            card.setBorderWidth(if active { 1.5 } else { 1.0 });
            card.setBorderColor(&rgba8_to_nscolor(if active {
                SpectrumDark::ACCENT
            } else {
                SpectrumDark::LINE
            }));
            card.setFillColor(&rgba8_to_nscolor(SpectrumDark::CANVAS_BG));
            self.timeline_dock.addSubview(&card);

            let num = make_label(
                self.mtm,
                &format!("Frame {}", i + 1),
                NSRect::new(
                    NSPoint::new(cx + 4.0, 34.0),
                    NSSize::new(card_w - 8.0, 14.0),
                ),
                10.0,
                active,
            );
            self.timeline_dock.addSubview(&num);

            let dur = make_label(
                self.mtm,
                "0.1 s",
                NSRect::new(
                    NSPoint::new(cx + 4.0, 80.0),
                    NSSize::new(card_w - 8.0, 14.0),
                ),
                9.5,
                false,
            );
            self.timeline_dock.addSubview(&dur);

            let hit = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(cx, 30.0), NSSize::new(card_w, card_h)),
            );
            hit.setBordered(false);
            hit.setTitle(&NSString::from_str(""));
            hit.setTag(i as isize);
            unsafe {
                hit.setTarget(Some(&*self.target));
                hit.setAction(Some(sel!(timelineFrameClicked:)));
            }
            self.timeline_dock.addSubview(&hit);
        }
    }

    fn build_properties_inspector(&mut self, w: f64, h: f64) {
        let snap = self.session.active_layer_properties();
        self.prop_keys.clear();

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 8.0).max(60.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let content_h = (snap.controls.len() as f64 * 46.0 + 64.0).max(h - 8.0);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - 20.0, content_h)),
        );

        let title = make_label(
            self.mtm,
            &snap.title,
            NSRect::new(NSPoint::new(8.0, 6.0), NSSize::new(w - 32.0, 18.0)),
            12.5,
            true,
        );
        content.addSubview(&title);
        let sub = make_label(
            self.mtm,
            &snap.subtitle,
            NSRect::new(NSPoint::new(8.0, 24.0), NSSize::new(w - 32.0, 16.0)),
            10.5,
            false,
        );
        content.addSubview(&sub);

        let mut y = 46.0;
        for ctrl in snap.controls {
            let idx = self.prop_keys.len() as isize;
            match ctrl {
                russet_ui_core::PropertyControl::Slider {
                    key,
                    label,
                    min,
                    max,
                    value,
                    unit,
                } => {
                    self.prop_keys.push(key.to_string());
                    let lbl = make_label(
                        self.mtm,
                        &format!("{label}: {value:.1}{unit}"),
                        NSRect::new(NSPoint::new(8.0, y), NSSize::new(w - 32.0, 15.0)),
                        11.0,
                        false,
                    );
                    content.addSubview(&lbl);
                    let sl = NSSlider::initWithFrame(
                        NSSlider::alloc(self.mtm),
                        NSRect::new(NSPoint::new(8.0, y + 16.0), NSSize::new(w - 34.0, 20.0)),
                    );
                    sl.setMinValue(min);
                    sl.setMaxValue(max);
                    sl.setDoubleValue(value.clamp(min, max));
                    sl.setContinuous(true);
                    sl.setTag(idx);
                    unsafe {
                        sl.setTarget(Some(&*self.target));
                        sl.setAction(Some(sel!(propSliderChanged:)));
                    }
                    content.addSubview(&sl);
                    y += 42.0;
                }
                russet_ui_core::PropertyControl::Toggle { key, label, value } => {
                    self.prop_keys.push(key.to_string());
                    let cb = NSButton::initWithFrame(
                        NSButton::alloc(self.mtm),
                        NSRect::new(NSPoint::new(8.0, y), NSSize::new(w - 32.0, 22.0)),
                    );
                    cb.setButtonType(objc2_app_kit::NSButtonType::Switch);
                    cb.setTitle(&NSString::from_str(label));
                    cb.setFont(Some(&NSFont::systemFontOfSize(11.0)));
                    cb.setState(if value { 1 } else { 0 });
                    cb.setTag(idx);
                    unsafe {
                        cb.setTarget(Some(&*self.target));
                        cb.setAction(Some(sel!(propToggleChanged:)));
                    }
                    content.addSubview(&cb);
                    y += 28.0;
                }
                russet_ui_core::PropertyControl::Choice {
                    key,
                    label,
                    options,
                    selected,
                } => {
                    self.prop_keys.push(key.to_string());
                    let lbl = make_label(
                        self.mtm,
                        label,
                        NSRect::new(NSPoint::new(8.0, y + 4.0), NSSize::new(84.0, 16.0)),
                        11.0,
                        false,
                    );
                    content.addSubview(&lbl);
                    let pop = NSPopUpButton::initWithFrame_pullsDown(
                        NSPopUpButton::alloc(self.mtm),
                        NSRect::new(NSPoint::new(94.0, y), NSSize::new(w - 118.0, 24.0)),
                        false,
                    );
                    for &opt in options {
                        pop.addItemWithTitle(&NSString::from_str(opt));
                    }
                    pop.selectItemAtIndex(selected.min(options.len().saturating_sub(1)) as isize);
                    pop.setTag(idx);
                    unsafe {
                        pop.setTarget(Some(&*self.target));
                        pop.setAction(Some(sel!(propChoiceChanged:)));
                    }
                    content.addSubview(&pop);
                    y += 32.0;
                }
                russet_ui_core::PropertyControl::Action { key, label } => {
                    self.prop_keys.push(key.to_string());
                    let btn = NSButton::initWithFrame(
                        NSButton::alloc(self.mtm),
                        NSRect::new(NSPoint::new(8.0, y), NSSize::new(w - 34.0, 24.0)),
                    );
                    btn.setBezelStyle(NSBezelStyle::Push);
                    btn.setTitle(&NSString::from_str(label));
                    btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
                    btn.setTag(idx);
                    unsafe {
                        btn.setTarget(Some(&*self.target));
                        btn.setAction(Some(sel!(propActionClicked:)));
                    }
                    content.addSubview(&btn);
                    y += 30.0;
                }
            }
        }
        scroll.setDocumentView(Some(&content));
        self.dock_mid_body.addSubview(&scroll);
        self.dock_mid_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_info_inspector(&self, w: f64, h: f64) {
        let info = self.session.info_readout();
        let mut lines = Vec::new();
        lines.push(format!("Doc: {}", info.doc_name));
        if info.has_doc {
            lines.push(format!(
                "Size: {} × {} px @ {:.0} ppi",
                info.width, info.height, info.dpi
            ));
            lines.push(format!("Mode: {} / {}", info.color_mode, info.bit_depth));
            lines.push(format!("Engine: {}", info.engine_mode));
            lines.push(format!(
                "Layers: {}  Mem: {:.2} MB",
                info.layer_count, info.memory_mb
            ));
        }
        if let Some((x, y)) = info.cursor_doc {
            lines.push(format!("Cursor: X: {x} px   Y: {y} px"));
        } else {
            lines.push("Cursor: X: --   Y: --".to_string());
        }
        if let Some([r, g, b, a]) = info.rgba {
            lines.push(format!(
                "RGB: R:{r} G:{g} B:{b} A:{a} ({})",
                info.hex.as_deref().unwrap_or("")
            ));
        } else {
            lines.push("RGB: R:-- G:-- B:--".to_string());
        }
        if let Some([c, m, yk, k]) = info.cmyk {
            lines.push(format!("CMYK: C:{c}% M:{m}% Y:{yk}% K:{k}%"));
        }
        if let Some([hh, ss, bb]) = info.hsb {
            lines.push(format!("HSB: H:{hh}° S:{ss}% B:{bb}%"));
        }
        if let Some((sw, sh)) = info.selection_bounds {
            lines.push(format!("Selection: W:{sw} px  H:{sh} px"));
        }

        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 2.0),
                NSSize::new(w - 8.0, (h - 6.0).max(40.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        let content_h = (lines.len() as f64 * 19.0 + 8.0).max(h - 6.0);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - 20.0, content_h)),
        );
        let mut y = 4.0;
        for (i, line) in lines.iter().enumerate() {
            let truncated = if line.chars().count() > 35 {
                let s: String = line.chars().take(34).collect();
                format!("{s}…")
            } else {
                line.clone()
            };
            let lbl = make_label(
                self.mtm,
                &truncated,
                NSRect::new(NSPoint::new(6.0, y), NSSize::new(w - 28.0, 17.0)),
                10.5,
                i == 0,
            );
            content.addSubview(&lbl);
            y += 18.0;
        }
        scroll.setDocumentView(Some(&content));
        self.dock_top_body.addSubview(&scroll);
        self.dock_top_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_channels_inspector(&self, w: f64, h: f64) {
        let Some(tab) = self.session.active_tab_ref() else {
            let lbl = make_label(
                self.mtm,
                "No active document",
                NSRect::new(NSPoint::new(12.0, 14.0), NSSize::new(w - 24.0, 20.0)),
                12.0,
                false,
            );
            self.dock_bot_body.addSubview(&lbl);
            return;
        };

        let cp = &self.session.channels_panel;
        let rows: Vec<(usize, String, bool, bool)> = {
            let mut v = vec![
                (
                    0,
                    "RGB (Composite)".to_string(),
                    cp.show_red && cp.show_green && cp.show_blue,
                    cp.solo_rgb.is_none() && cp.active_alpha.is_none(),
                ),
                (1, "Red".to_string(), cp.show_red, cp.solo_rgb == Some(0)),
                (
                    2,
                    "Green".to_string(),
                    cp.show_green,
                    cp.solo_rgb == Some(1),
                ),
                (3, "Blue".to_string(), cp.show_blue, cp.solo_rgb == Some(2)),
            ];
            for (i, ch) in tab.doc.alpha_channels.iter().enumerate() {
                v.push((
                    4 + i,
                    format!("{} (Alpha)", ch.name),
                    cp.visible_alphas.contains(&i),
                    cp.active_alpha == Some(i),
                ));
            }
            v
        };

        let mut y = 8.0;
        for (row_idx, name, vis, selected) in rows {
            let eye = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(8.0, y), NSSize::new(28.0, 26.0)),
            );
            eye.setBezelStyle(NSBezelStyle::Push);
            eye.setTitle(&NSString::from_str(if vis { "👁" } else { "·" }));
            eye.setTag(row_idx as isize);
            unsafe {
                eye.setTarget(Some(&*self.target));
                eye.setAction(Some(sel!(channelEyeClicked:)));
            }
            self.dock_bot_body.addSubview(&eye);

            let btn = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(40.0, y), NSSize::new(w - 48.0, 26.0)),
            );
            btn.setBezelStyle(NSBezelStyle::Push);
            let title = if selected {
                format!("▸ {name}")
            } else {
                name
            };
            btn.setTitle(&NSString::from_str(&title));
            btn.setAlignment(NSTextAlignment::Left);
            btn.setTag(row_idx as isize);
            unsafe {
                btn.setTarget(Some(&*self.target));
                btn.setAction(Some(sel!(channelRowClicked:)));
            }
            self.dock_bot_body.addSubview(&btn);
            y += 30.0;
        }

        let bar_y = (h - 36.0).max(y + 12.0);
        let btns: [(&str, Sel); 3] = [
            ("Save Sel", sel!(channelSaveSelClicked:)),
            ("Load Sel", sel!(channelLoadSelClicked:)),
            ("Delete", sel!(channelDeleteClicked:)),
        ];
        let bw = (w - 20.0) / 3.0;
        for (i, (title, action)) in btns.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(8.0 + i as f64 * bw, bar_y),
                    NSSize::new(bw - 4.0, 26.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(title));
            b.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(*action));
            }
            self.dock_bot_body.addSubview(&b);
        }
    }

    fn build_paths_inspector(&self, w: f64, h: f64) {
        let pts = self.session.pen_path.knots.len();
        let row_bg = NSBox::initWithFrame(
            NSBox::alloc(self.mtm),
            NSRect::new(NSPoint::new(8.0, 8.0), NSSize::new(w - 16.0, 32.0)),
        );
        row_bg.setBoxType(NSBoxType::Custom);
        row_bg.setCornerRadius(3.0);
        row_bg.setBorderWidth(0.0);
        row_bg.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.20, 0.34, 0.56, 0.75,
        ));
        self.dock_bot_body.addSubview(&row_bg);

        let lbl = make_label(
            self.mtm,
            &format!("Work Path  ({pts} anchors)"),
            NSRect::new(NSPoint::new(16.0, 15.0), NSSize::new(w - 32.0, 18.0)),
            11.5,
            true,
        );
        self.dock_bot_body.addSubview(&lbl);

        let hint = make_label(
            self.mtm,
            "Use Pen Tool (P) to draw cubic Bezier paths, then commit as a vector shape or selection.",
            NSRect::new(NSPoint::new(10.0, 48.0), NSSize::new(w - 20.0, 36.0)),
            10.5,
            false,
        );
        self.dock_bot_body.addSubview(&hint);

        let bar_y = (h - 36.0).max(96.0);
        let pbtns: [(&str, isize); 3] = [("New Path", 1), ("Commit", 2), ("Clear", 3)];
        let bw = (w - 20.0) / 3.0;
        for (i, (title, tag)) in pbtns.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(8.0 + i as f64 * bw, bar_y),
                    NSSize::new(bw - 4.0, 26.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(title));
            b.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            b.setTag(*tag);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(pathPanelActionClicked:)));
            }
            self.dock_bot_body.addSubview(&b);
        }
    }

    fn build_actions_inspector(&self, w: f64, h: f64) {
        let items = self.session.actions_panel.flat_items();
        let sel_idx = self.session.actions_panel.selected_flat_idx;
        let mut y = 6.0;

        let hdr = make_label(
            self.mtm,
            &format!("{} Actions (.atn Studio)", items.len()),
            NSRect::new(NSPoint::new(10.0, y), NSSize::new(w - 20.0, 16.0)),
            11.0,
            true,
        );
        self.dock_mid_body.addSubview(&hdr);
        y += 20.0;

        let scroll_h = (h - 64.0).max(52.0);
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(NSPoint::new(4.0, y), NSSize::new(w - 8.0, scroll_h)),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        let doc_h = (items.len() as f64 * 26.0 + 8.0).max(scroll_h);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - 20.0, doc_h)),
        );
        for (flat_idx, item) in items.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(4.0, 2.0 + flat_idx as f64 * 26.0),
                    NSSize::new(w - 28.0, 24.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            let prefix = if flat_idx == sel_idx { "▶ " } else { "  " };
            let title = format!("{prefix}{} ({})", item.action_name, item.step_count);
            b.setTitle(&NSString::from_str(&title));
            b.setAlignment(NSTextAlignment::Left);
            b.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            b.setTag(flat_idx as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(actionRowClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_mid_body.addSubview(&scroll);

        let bar_y = (h - 32.0).max(y + scroll_h + 2.0);
        let play_btn = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(8.0, bar_y),
                NSSize::new((w - 20.0) * 0.5, 24.0),
            ),
        );
        play_btn.setBezelStyle(NSBezelStyle::Push);
        play_btn.setTitle(&NSString::from_str("▶ Play"));
        play_btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        unsafe {
            play_btn.setTarget(Some(&*self.target));
            play_btn.setAction(Some(sel!(actionPlayClicked:)));
        }
        self.dock_mid_body.addSubview(&play_btn);

        let load_btn = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(12.0 + (w - 20.0) * 0.5, bar_y),
                NSSize::new((w - 20.0) * 0.5, 24.0),
            ),
        );
        load_btn.setBezelStyle(NSBezelStyle::Push);
        load_btn.setTitle(&NSString::from_str("Load .atn…"));
        load_btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        unsafe {
            load_btn.setTarget(Some(&*self.target));
            load_btn.setAction(Some(sel!(actionLoadAtnClicked:)));
        }
        self.dock_mid_body.addSubview(&load_btn);
        self.dock_mid_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_layers_inspector(&self, w: f64, h: f64) {
        let Some(tab) = self.session.active_tab_ref() else {
            let lbl = make_label(
                self.mtm,
                "No active document",
                NSRect::new(NSPoint::new(12.0, 14.0), NSSize::new(w - 24.0, 20.0)),
                12.0,
                false,
            );
            self.dock_bot_body.addSubview(&lbl);
            return;
        };

        let active_layer = tab
            .doc
            .active_layer_id
            .and_then(|id| tab.doc.layers.iter().find(|l| l.id == id));
        let modes = blend_modes_list();

        // Row 1: Kind filter bar (Photoshop 27.2.0 style)
        let flbl = make_label(
            self.mtm,
            "Kind",
            NSRect::new(NSPoint::new(8.0, 4.0), NSSize::new(34.0, 16.0)),
            10.0,
            false,
        );
        self.dock_bot_body.addSubview(&flbl);
        for (i, &(sym, tip)) in [
            ("photo", "Filter Pixel Layers"),
            ("circle.lefthalf.filled", "Filter Adjustment Layers"),
            ("textformat", "Filter Type Layers"),
            ("square.on.circle", "Filter Shape Layers"),
            ("cube", "Filter Smart Objects"),
        ]
        .iter()
        .enumerate()
        {
            let fb = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(46.0 + i as f64 * 26.0, 2.0),
                    NSSize::new(22.0, 18.0),
                ),
            );
            fb.setBordered(false);
            fb.setTitle(&NSString::from_str(""));
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(sym),
                None,
            ) {
                fb.setImage(Some(&img));
            }
            fb.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.70, 0.72, 0.76, 1.0,
            )));
            fb.setToolTip(Some(&NSString::from_str(tip)));
            self.dock_bot_body.addSubview(&fb);
        }

        // Row 2: Blend Mode + Opacity %
        let pop = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(self.mtm),
            NSRect::new(NSPoint::new(8.0, 24.0), NSSize::new(114.0, 22.0)),
            false,
        );
        for m in &modes {
            pop.addItemWithTitle(&NSString::from_str(&format!("{m:?}")));
        }
        if let Some(l) = active_layer {
            if let Some(pos) = modes.iter().position(|m| *m == l.blend_mode) {
                pop.selectItemAtIndex(pos as isize);
            }
        }
        unsafe {
            pop.setTarget(Some(&*self.target));
            pop.setAction(Some(sel!(layerBlendChanged:)));
        }
        self.dock_bot_body.addSubview(&pop);

        let op_lbl = make_label(
            self.mtm,
            &format!(
                "Op:{:.0}%",
                active_layer.map(|l| l.opacity * 100.0).unwrap_or(100.0)
            ),
            NSRect::new(NSPoint::new(126.0, 26.0), NSSize::new(48.0, 16.0)),
            10.0,
            false,
        );
        self.dock_bot_body.addSubview(&op_lbl);

        let op_sl = NSSlider::initWithFrame(
            NSSlider::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(176.0, 25.0),
                NSSize::new((w - 186.0).max(40.0), 18.0),
            ),
        );
        op_sl.setMinValue(0.0);
        op_sl.setMaxValue(100.0);
        op_sl.setDoubleValue(
            active_layer
                .map(|l| (l.opacity * 100.0) as f64)
                .unwrap_or(100.0),
        );
        op_sl.setContinuous(true);
        unsafe {
            op_sl.setTarget(Some(&*self.target));
            op_sl.setAction(Some(sel!(layerOpacityChanged:)));
        }
        self.dock_bot_body.addSubview(&op_sl);

        // Row 3: Lock 4-icon strip + Fill %
        let lk_lbl = make_label(
            self.mtm,
            "Lock:",
            NSRect::new(NSPoint::new(8.0, 50.0), NSSize::new(32.0, 16.0)),
            10.0,
            false,
        );
        self.dock_bot_body.addSubview(&lk_lbl);
        for (i, &(sym, tip)) in [
            ("checkerboard.rectangle", "Lock Transparent Pixels"),
            ("paintbrush", "Lock Image Pixels"),
            (
                "arrow.up.and.down.and.arrow.left.and.right",
                "Lock Position",
            ),
            ("lock.fill", "Lock All"),
        ]
        .iter()
        .enumerate()
        {
            let lb = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(40.0 + i as f64 * 20.0, 48.0),
                    NSSize::new(18.0, 18.0),
                ),
            );
            lb.setBordered(false);
            lb.setTitle(&NSString::from_str(""));
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(sym),
                None,
            ) {
                lb.setImage(Some(&img));
            }
            let is_on = active_layer.is_some_and(|l| match i {
                0 => l.locks.lock_transparent_pixels,
                1 => l.locks.lock_image_pixels,
                2 => l.locks.lock_position,
                _ => l.locks.lock_all || l.is_background,
            });
            let tint = if is_on {
                rgba8_to_nscolor(SpectrumDark::ACCENT)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.68, 0.70, 0.74, 1.0)
            };
            lb.setContentTintColor(Some(&tint));
            lb.setToolTip(Some(&NSString::from_str(tip)));
            if i == 3 {
                lb.setTag(99);
                unsafe {
                    lb.setTarget(Some(&*self.target));
                    lb.setAction(Some(sel!(layerLockClicked:)));
                }
            }
            self.dock_bot_body.addSubview(&lb);
        }

        let fill_lbl = make_label(
            self.mtm,
            &format!(
                "Fill:{:.0}%",
                active_layer
                    .map(|l| l.blending.fill_opacity * 100.0)
                    .unwrap_or(100.0)
            ),
            NSRect::new(NSPoint::new(126.0, 50.0), NSSize::new(48.0, 16.0)),
            10.0,
            false,
        );
        self.dock_bot_body.addSubview(&fill_lbl);

        let fill_sl = NSSlider::initWithFrame(
            NSSlider::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(176.0, 49.0),
                NSSize::new((w - 186.0).max(40.0), 18.0),
            ),
        );
        fill_sl.setMinValue(0.0);
        fill_sl.setMaxValue(100.0);
        fill_sl.setDoubleValue(
            active_layer
                .map(|l| (l.blending.fill_opacity * 100.0) as f64)
                .unwrap_or(100.0),
        );
        fill_sl.setContinuous(true);
        unsafe {
            fill_sl.setTarget(Some(&*self.target));
            fill_sl.setAction(Some(sel!(layerFillOpacityChanged:)));
        }
        self.dock_bot_body.addSubview(&fill_sl);

        self.dock_bot_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 72.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));

        let list_h = (h - 110.0).max(60.0);
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(NSPoint::new(4.0, 75.0), NSSize::new(w - 8.0, list_h)),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let row_h = 38.0;
        let vis_rows = self.session.visible_layer_rows();
        let total_h = (vis_rows.len() as f64 * row_h).max(list_h);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w - 20.0, total_h)),
        );

        let mut ry = 2.0;
        for meta in &vis_rows {
            let Some(layer) = tab.doc.layer(meta.id) else {
                continue;
            };
            let selected = tab.doc.active_layer_id == Some(layer.id)
                || tab.selected_layers.contains(&layer.id);
            let row_bg = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(2.0, ry), NSSize::new(w - 24.0, row_h - 2.0)),
            );
            row_bg.setBoxType(NSBoxType::Custom);
            row_bg.setCornerRadius(3.0);
            let row_col = if selected {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.20, 0.34, 0.56, 0.85)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.20, 0.20, 0.22, 1.0)
            };
            row_bg.setFillColor(&row_col);
            row_bg.setBorderWidth(0.0);
            content.addSubview(&row_bg);

            let eye = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(6.0, ry + 8.0), NSSize::new(22.0, 20.0)),
            );
            eye.setBordered(false);
            eye.setTitle(&NSString::from_str(""));
            let sym = if layer.visible { "eye" } else { "eye.slash" };
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(sym),
                None,
            ) {
                eye.setImage(Some(&img));
            }
            let eye_tint = if layer.visible {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.88, 0.90, 0.94, 1.0)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.45, 0.46, 0.50, 0.85)
            };
            eye.setContentTintColor(Some(&eye_tint));
            eye.setTag(layer.id.0 as isize);
            eye.setToolTip(Some(&NSString::from_str("Toggle Layer Visibility")));
            unsafe {
                eye.setTarget(Some(&*self.target));
                eye.setAction(Some(sel!(layerVisToggled:)));
            }
            content.addSubview(&eye);

            let mut x_off = 30.0 + (meta.depth as f64) * 12.0;
            if meta.is_group {
                let disc = NSButton::initWithFrame(
                    NSButton::alloc(self.mtm),
                    NSRect::new(NSPoint::new(x_off, ry + 8.0), NSSize::new(16.0, 20.0)),
                );
                disc.setBordered(false);
                disc.setTitle(&NSString::from_str(if meta.group_expanded {
                    "▾"
                } else {
                    "▸"
                }));
                disc.setFont(Some(&NSFont::systemFontOfSize(11.0)));
                disc.setTag(layer.id.0 as isize);
                unsafe {
                    disc.setTarget(Some(&*self.target));
                    disc.setAction(Some(sel!(layerGroupToggle:)));
                }
                content.addSubview(&disc);
                x_off += 16.0;
            }

            // Live 34x26 layer thumbnail preview (Photoshop/Photato style)
            let thumb_frame = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(x_off, ry + 5.0), NSSize::new(34.0, 26.0)),
            );
            thumb_frame.setBoxType(NSBoxType::Custom);
            thumb_frame.setCornerRadius(1.5);
            thumb_frame.setBorderWidth(1.0);
            thumb_frame.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.42, 0.44, 0.48, 0.9,
            ));
            thumb_frame.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.14, 0.14, 0.16, 1.0,
            ));
            content.addSubview(&thumb_frame);

            let iv = NSImageView::initWithFrame(
                NSImageView::alloc(self.mtm),
                NSRect::new(NSPoint::new(x_off + 1.0, ry + 6.0), NSSize::new(32.0, 24.0)),
            );
            iv.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            if let Some(thumb_img) =
                make_layer_thumbnail_image(layer, tab.doc.width, tab.doc.height)
            {
                iv.setImage(Some(&thumb_img));
            }
            content.addSubview(&iv);
            x_off += 40.0;

            let mask_reserve = if meta.has_mask { 30.0 } else { 0.0 }
                + if meta.is_locked || layer.is_background {
                    22.0
                } else {
                    0.0
                };
            let prefix = format!(
                "{}{}",
                if meta.clipped { "↳ " } else { "" },
                if !meta.kind_tag.is_empty() {
                    format!("[{}] ", meta.kind_tag)
                } else {
                    String::new()
                },
            );
            let display_name = format!("{prefix}{}", layer.name);

            let name_btn: Retained<RussetLayerRowButton> = {
                let this =
                    self.mtm
                        .alloc::<RussetLayerRowButton>()
                        .set_ivars(LayerRowButtonIvars {
                            layer_id: layer.id.0,
                        });
                unsafe {
                    msg_send![
                        super(this),
                        initWithFrame: NSRect::new(
                            NSPoint::new(x_off, ry + 7.0),
                            NSSize::new((w - 28.0 - x_off - mask_reserve).max(40.0), 22.0)
                        )
                    ]
                }
            };
            name_btn.setBordered(false);
            name_btn.setAlignment(NSTextAlignment::Left);
            name_btn.setTitle(&NSString::from_str(&display_name));
            name_btn.setFont(Some(&NSFont::systemFontOfSize(11.5)));
            name_btn.setTag(layer.id.0 as isize);
            name_btn.setToolTip(Some(&NSString::from_str(
                "Click to select · Double-click to rename · Right-click for Layer Options",
            )));
            unsafe {
                name_btn.setTarget(Some(&*self.target));
                name_btn.setAction(Some(sel!(layerRowClicked:)));
            }
            content.addSubview(&name_btn);

            if meta.has_mask {
                let is_mask_editing = tab.editing_mask && tab.doc.active_layer_id == Some(layer.id);
                let mbtn = NSButton::initWithFrame(
                    NSButton::alloc(self.mtm),
                    NSRect::new(NSPoint::new(w - 54.0, ry + 8.0), NSSize::new(26.0, 20.0)),
                );
                mbtn.setBezelStyle(NSBezelStyle::Push);
                mbtn.setTitle(&NSString::from_str(if !meta.mask_enabled {
                    "×M"
                } else if is_mask_editing {
                    "■M"
                } else {
                    "M"
                }));
                mbtn.setFont(Some(&NSFont::boldSystemFontOfSize(9.5)));
                mbtn.setTag(layer.id.0 as isize);
                mbtn.setToolTip(Some(&NSString::from_str(
                    "Click to toggle painting Layer Mask vs RGB · Option+Click to Enable/Disable Mask",
                )));
                unsafe {
                    mbtn.setTarget(Some(&*self.target));
                    mbtn.setAction(Some(sel!(layerMaskTargetClicked:)));
                }
                content.addSubview(&mbtn);
            }

            if meta.is_locked || layer.is_background {
                let lock_iv = NSImageView::initWithFrame(
                    NSImageView::alloc(self.mtm),
                    NSRect::new(NSPoint::new(w - 44.0, ry + 10.0), NSSize::new(14.0, 14.0)),
                );
                if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    &NSString::from_str("lock.fill"),
                    None,
                ) {
                    lock_iv.setImage(Some(&img));
                }
                lock_iv.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.70, 0.72, 0.76, 0.9,
                )));
                content.addSubview(&lock_iv);
            }

            ry += row_h;
        }
        scroll.setDocumentView(Some(&content));
        self.dock_bot_body.addSubview(&scroll);

        let bar_y = h - 32.0;
        let actions: [(&str, isize, Sel); 6] = [
            ("+", 1, sel!(layerActionClicked:)),
            ("Mask", 7, sel!(layerActionClicked:)),
            ("Adj", 0, sel!(layerAdjMenuClicked:)),
            ("Grp", 8, sel!(layerActionClicked:)),
            ("Dup", 2, sel!(layerActionClicked:)),
            ("Del", 3, sel!(layerActionClicked:)),
        ];
        let bw = (w - 20.0) / 6.0;
        for (i, (lbl, tag, action_sel)) in actions.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(8.0 + i as f64 * bw, bar_y),
                    NSSize::new(bw - 3.0, 24.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(lbl));
            b.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            b.setTag(*tag);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(*action_sel));
            }
            self.dock_bot_body.addSubview(&b);
        }
    }

    fn build_color_inspector(&self, w: f64, h: f64) {
        let fg = self.session.fg_color;
        let bg = self.session.bg_color;
        let picker_h = (h - 46.0).clamp(90.0, 140.0);
        let picker = RussetColor2DView::new(
            self.mtm,
            NSRect::new(NSPoint::new(10.0, 6.0), NSSize::new(w - 20.0, picker_h)),
        );
        self.dock_top_body.addSubview(&picker);

        let bar_y = picker_h + 12.0;
        // Overlapping square BG & FG color chips
        let bg_box = NSBox::initWithFrame(
            NSBox::alloc(self.mtm),
            NSRect::new(NSPoint::new(22.0, bar_y + 6.0), NSSize::new(18.0, 18.0)),
        );
        bg_box.setBoxType(NSBoxType::Custom);
        bg_box.setCornerRadius(1.5);
        bg_box.setBorderWidth(1.0);
        bg_box.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.7, 0.72, 0.75, 1.0,
        ));
        bg_box.setFillColor(&rgb8_to_nscolor(bg));
        self.dock_top_body.addSubview(&bg_box);

        let fg_box = NSBox::initWithFrame(
            NSBox::alloc(self.mtm),
            NSRect::new(NSPoint::new(10.0, bar_y), NSSize::new(20.0, 20.0)),
        );
        fg_box.setBoxType(NSBoxType::Custom);
        fg_box.setCornerRadius(1.5);
        fg_box.setBorderWidth(1.5);
        fg_box.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.92, 0.94, 0.98, 1.0,
        ));
        fg_box.setFillColor(&rgb8_to_nscolor(fg));
        self.dock_top_body.addSubview(&fg_box);

        let hex = make_label(
            self.mtm,
            &format!(
                "#{:02X}{:02X}{:02X}  ({},{},{})",
                fg[0], fg[1], fg[2], fg[0], fg[1], fg[2]
            ),
            NSRect::new(NSPoint::new(48.0, bar_y + 4.0), NSSize::new(146.0, 16.0)),
            10.5,
            true,
        );
        self.dock_top_body.addSubview(&hex);

        let swap = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(NSPoint::new(w - 64.0, bar_y + 1.0), NSSize::new(26.0, 22.0)),
        );
        swap.setBezelStyle(NSBezelStyle::Push);
        swap.setTitle(&NSString::from_str("X"));
        swap.setFont(Some(&NSFont::systemFontOfSize(10.0)));
        unsafe {
            swap.setTarget(Some(&*self.target));
            swap.setAction(Some(sel!(swapColorsClicked:)));
        }
        self.dock_top_body.addSubview(&swap);

        let def = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(NSPoint::new(w - 34.0, bar_y + 1.0), NSSize::new(26.0, 22.0)),
        );
        def.setBezelStyle(NSBezelStyle::Push);
        def.setTitle(&NSString::from_str("D"));
        def.setFont(Some(&NSFont::systemFontOfSize(10.0)));
        unsafe {
            def.setTarget(Some(&*self.target));
            def.setAction(Some(sel!(resetColorsClicked:)));
        }
        self.dock_top_body.addSubview(&def);

        self.dock_top_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_swatches_inspector(&self, w: f64, h: f64) {
        let swatches = spectrum_swatches();
        let cols = 7usize;
        let sz = 30.0;
        let gap = 5.0;
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 8.0).max(40.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        let rows = swatches.len().div_ceil(cols);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w - 20.0, (rows as f64 * (sz + gap) + 12.0).max(h - 8.0)),
            ),
        );
        for (i, rgb) in swatches.iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let bx = 6.0 + c as f64 * (sz + gap);
            let by = 4.0 + r as f64 * (sz + gap);
            let box_v = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(bx, by), NSSize::new(sz, sz)),
            );
            box_v.setBoxType(NSBoxType::Custom);
            box_v.setCornerRadius(2.0);
            box_v.setFillColor(&rgb8_to_nscolor(*rgb));
            box_v.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.35, 0.35, 0.37, 1.0,
            ));
            content.addSubview(&box_v);

            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(bx, by), NSSize::new(sz, sz)),
            );
            b.setBordered(false);
            b.setTitle(&NSString::from_str(""));
            b.setTag(i as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(swatchClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_top_body.addSubview(&scroll);
        self.dock_top_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_gradients_inspector(&self, w: f64, h: f64) {
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 38.0).max(40.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        let presets = russet_ui_core::GradientEditorState::PRESET_NAMES;
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w - 20.0, (presets.len() as f64 * 26.0 + 8.0).max(h - 38.0)),
            ),
        );
        for (i, name) in presets.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(4.0, 2.0 + i as f64 * 26.0),
                    NSSize::new(w - 28.0, 23.0),
                ),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(name));
            b.setAlignment(NSTextAlignment::Left);
            b.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            b.setTag(i as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(gradientPresetClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_top_body.addSubview(&scroll);

        let edit_btn = NSButton::initWithFrame(
            NSButton::alloc(self.mtm),
            NSRect::new(NSPoint::new(8.0, h - 30.0), NSSize::new(w - 16.0, 24.0)),
        );
        edit_btn.setBezelStyle(NSBezelStyle::Push);
        edit_btn.setTitle(&NSString::from_str("Open Gradient Editor…"));
        edit_btn.setFont(Some(&NSFont::systemFontOfSize(10.5)));
        edit_btn.setTag(99);
        unsafe {
            edit_btn.setTarget(Some(&*self.target));
            edit_btn.setAction(Some(sel!(gradientPresetClicked:)));
        }
        self.dock_top_body.addSubview(&edit_btn);
        self.dock_top_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_adjust_inspector(&self, w: f64, h: f64) {
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 8.0).max(60.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let list = quick_adjust_commands();
        let icons = [
            ("chart.bar.fill", "Levels"),
            ("point.topleft.down.curvedto.point.bottomright.up", "Curves"),
            ("sun.max.fill", "B / C"),
            ("paintpalette.fill", "Hue/Sat"),
            ("plusminus.circle", "Exposure"),
            ("sparkles", "Vibrance"),
            ("scale.3d", "Color Bal"),
            ("circle.lefthalf.filled", "B & W"),
            ("camera.filters", "Photo Flt"),
            ("slider.horizontal.3", "Ch Mixer"),
            ("square.grid.2x2.fill", "Posterize"),
            ("circle.righthalf.filled", "Threshold"),
            ("arrow.2.squarepath", "Invert"),
            ("drop.fill", "Gauss Blur"),
            ("triangle.fill", "USM"),
            ("waveform", "Red Noise"),
            ("camera.aperture", "Cam Raw"),
        ];
        let cols = 4usize;
        let cw = ((w - 24.0) / cols as f64).floor();
        let ch = 38.0;
        let rows = list.len().div_ceil(cols);
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w - 20.0, (rows as f64 * (ch + 4.0) + 10.0).max(h - 8.0)),
            ),
        );
        for (i, (title, _)) in list.iter().enumerate() {
            let r = i / cols;
            let c = i % cols;
            let bx = 4.0 + c as f64 * cw;
            let by = 4.0 + r as f64 * (ch + 4.0);
            let (sym, short_lbl) = icons
                .get(i)
                .copied()
                .unwrap_or(("slider.horizontal.3", title));
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(bx, by), NSSize::new(cw - 4.0, ch)),
            );
            b.setBezelStyle(NSBezelStyle::Push);
            b.setTitle(&NSString::from_str(short_lbl));
            b.setFont(Some(&NSFont::systemFontOfSize(9.5)));
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(sym),
                None,
            ) {
                b.setImage(Some(&img));
                b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageAbove);
            }
            b.setToolTip(Some(&NSString::from_str(title)));
            b.setTag(i as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(adjustButtonClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_mid_body.addSubview(&scroll);
        self.dock_mid_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    fn build_history_inspector(&self, w: f64, h: f64) {
        let Some(tab) = self.session.active_tab_ref() else {
            return;
        };
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(self.mtm),
            NSRect::new(
                NSPoint::new(4.0, 4.0),
                NSSize::new(w - 8.0, (h - 8.0).max(60.0)),
            ),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);

        let entries = tab.history.entries();
        let cur = tab.history.cursor();
        let row_h = 22.0;
        let content = new_flipped_view(
            self.mtm,
            NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(w - 20.0, (entries.len() as f64 * row_h + 8.0).max(h - 8.0)),
            ),
        );
        for (i, entry) in entries.iter().enumerate() {
            let b = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(
                    NSPoint::new(4.0, 2.0 + i as f64 * row_h),
                    NSSize::new(w - 28.0, 20.0),
                ),
            );
            b.setBordered(i == cur);
            b.setAlignment(NSTextAlignment::Left);
            let marker = if i == cur { "● " } else { "   " };
            b.setTitle(&NSString::from_str(&format!("{}{}", marker, entry.label)));
            b.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            b.setTag(i as isize);
            unsafe {
                b.setTarget(Some(&*self.target));
                b.setAction(Some(sel!(historyRowClicked:)));
            }
            content.addSubview(&b);
        }
        scroll.setDocumentView(Some(&content));
        self.dock_mid_body.addSubview(&scroll);
        self.dock_mid_body.addSubview(&make_bg_box(
            self.mtm,
            NSRect::new(NSPoint::new(0.0, h - 1.0), NSSize::new(w, 1.0)),
            SpectrumDark::LINE,
        ));
    }

    pub(super) fn refresh_status_bar(&self) {
        let doc_info = if let Some(tab) = self.session.active_tab_ref() {
            format!(
                "{:.0}%   |   Doc: {} × {} px ({:?})   |   Layers: {}   |   Tool: {}",
                tab.zoom * 100.0,
                tab.doc.width,
                tab.doc.height,
                tab.doc.depth,
                tab.doc.layers.len(),
                self.session.tool.title(),
            )
        } else {
            format!("No Document   |   Tool: {}", self.session.tool.title())
        };
        let gpu = format!(
            "{} ({})",
            self.session.engine.kind().label(),
            self.session.engine.device_name()
        );
        let skip_msg = self.session.status_message.is_empty()
            || self.session.status_message.starts_with("Tool:")
            || self.session.status_message.starts_with("Switched to ");
        let text = if skip_msg {
            format!("{doc_info}   |   {gpu}")
        } else {
            format!(
                "{doc_info}   |   {}   |   {gpu}",
                self.session.status_message
            )
        };
        self.status_label.setStringValue(&NSString::from_str(&text));
    }
}
