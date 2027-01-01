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
    pub fn layout_all(&self) {
        let bounds = self.root_view.bounds();
        let w = bounds.size.width.max(400.0);
        let h = bounds.size.height.max(300.0);

        let menu_h = if self.session.menu_prefs.show_in_app_menu {
            24.0
        } else {
            0.0
        };
        let opt_h = if self.session.show_options_bar {
            36.0
        } else {
            0.0
        };
        let tab_h = 28.0;
        let status_h = 24.0;
        let rail_w = if self.session.show_tools_rail {
            if self.session.double_column_rail {
                78.0
            } else {
                46.0
            }
        } else {
            0.0
        };
        let dock_w = if self.session.show_right_dock {
            276.0
        } else {
            0.0
        };
        let timeline_h = if self.session.show_timeline {
            108.0
        } else {
            0.0
        };

        self.in_app_menu_bar
            .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, menu_h)));
        self.options_bar.setFrame(NSRect::new(
            NSPoint::new(0.0, menu_h),
            NSSize::new(w, opt_h),
        ));
        self.options_bar.setHidden(!self.session.show_options_bar);

        let body_y = menu_h + opt_h;
        let body_h = (h - body_y - status_h).max(100.0);

        self.tool_rail.setFrame(NSRect::new(
            NSPoint::new(0.0, body_y),
            NSSize::new(rail_w, body_h),
        ));
        self.tool_rail.setHidden(!self.session.show_tools_rail);
        self.rail_bg.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(rail_w, body_h.max(2400.0)),
        ));
        self.layout_tool_rail_items();

        let center_w = (w - rail_w - dock_w).max(160.0);
        self.tab_bar.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y),
            NSSize::new(center_w, tab_h),
        ));
        self.dock_drop_bar.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y),
            NSSize::new(center_w, tab_h),
        ));
        let sb = 14.0;
        let canvas_w = (center_w - sb).max(80.0);
        let canvas_h = (body_h - tab_h - timeline_h - sb).max(80.0);
        self.main_canvas.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y + tab_h),
            NSSize::new(canvas_w, canvas_h),
        ));
        self.main_v_scroller.setFrame(NSRect::new(
            NSPoint::new(rail_w + canvas_w, body_y + tab_h),
            NSSize::new(sb, canvas_h),
        ));
        self.main_h_scroller.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y + tab_h + canvas_h),
            NSSize::new(canvas_w, sb),
        ));
        self.main_scroll_corner.setFrame(NSRect::new(
            NSPoint::new(rail_w + canvas_w, body_y + tab_h + canvas_h),
            NSSize::new(sb, sb),
        ));
        self.sync_scrollbars();
        self.timeline_dock.setFrame(NSRect::new(
            NSPoint::new(rail_w, body_y + body_h - timeline_h),
            NSSize::new(center_w, timeline_h),
        ));
        self.timeline_dock.setHidden(!self.session.show_timeline);

        self.dock_container.setFrame(NSRect::new(
            NSPoint::new(rail_w + center_w, body_y),
            NSSize::new(dock_w, body_h),
        ));
        self.dock_container.setHidden(!self.session.show_right_dock);

        // 3-Pane Stacked Right Dock (Photoshop 27.2.0 / Photato layout)
        let top_h = (body_h * 0.28).clamp(176.0, 214.0);
        let mid_h = (body_h * 0.28).clamp(176.0, 220.0);
        let bot_y = top_h + mid_h;
        let bot_h = (body_h - bot_y).max(160.0);
        let seg_w = (dock_w - 14.0).max(20.0);

        self.dock_top_seg.setFrame(NSRect::new(
            NSPoint::new(7.0, 4.0),
            NSSize::new(seg_w, 22.0),
        ));
        self.dock_top_body.setFrame(NSRect::new(
            NSPoint::new(0.0, 28.0),
            NSSize::new(dock_w, (top_h - 30.0).max(40.0)),
        ));

        self.dock_mid_seg.setFrame(NSRect::new(
            NSPoint::new(7.0, top_h + 4.0),
            NSSize::new(seg_w, 22.0),
        ));
        self.dock_mid_body.setFrame(NSRect::new(
            NSPoint::new(0.0, top_h + 28.0),
            NSSize::new(dock_w, (mid_h - 30.0).max(40.0)),
        ));

        self.dock_bot_seg.setFrame(NSRect::new(
            NSPoint::new(7.0, bot_y + 4.0),
            NSSize::new(seg_w, 22.0),
        ));
        self.dock_bot_body.setFrame(NSRect::new(
            NSPoint::new(0.0, bot_y + 28.0),
            NSSize::new(dock_w, (bot_h - 30.0).max(60.0)),
        ));

        self.status_bar.setFrame(NSRect::new(
            NSPoint::new(0.0, h - status_h),
            NSSize::new(w, status_h),
        ));
        self.status_label.setFrame(NSRect::new(
            NSPoint::new(10.0, 4.0),
            NSSize::new(w - 20.0, 16.0),
        ));

        let show_home = self.session.is_home_visible();
        self.main_v_scroller.setHidden(show_home);
        self.main_h_scroller.setHidden(show_home);
        self.main_scroll_corner.setHidden(show_home);
        self.layout_contextual_task_bar(rail_w, body_y + tab_h, canvas_w, canvas_h, show_home);
        self.home_view.setFrame(NSRect::new(
            NSPoint::new(0.0, menu_h),
            NSSize::new(w, (h - menu_h).max(100.0)),
        ));
        self.home_view.setHidden(!show_home);
        if show_home {
            self.home_view.setNeedsDisplay(true);
        }
    }

    pub fn layout_contextual_task_bar(
        &self,
        canvas_x: f64,
        canvas_y: f64,
        canvas_w: f64,
        canvas_h: f64,
        show_home: bool,
    ) {
        let items = self.session.contextual_task_bar_items();
        if show_home || items.is_empty() || canvas_w < 260.0 || canvas_h < 120.0 {
            self.ctx_task_bar.setHidden(true);
            return;
        }
        let pill_w: f64 = (items
            .iter()
            .map(|it| (it.label.len() as f64 * 6.8 + 26.0).max(76.0))
            .sum::<f64>()
            + 16.0
            + (items.len().saturating_sub(1) as f64) * 6.0)
            .min(canvas_w - 24.0);
        let pill_h = 34.0;
        let px = canvas_x + (canvas_w - pill_w) * 0.5;
        let py = canvas_y + canvas_h - pill_h - 16.0;
        self.ctx_task_bar.setFrame(NSRect::new(
            NSPoint::new(px, py),
            NSSize::new(pill_w, pill_h),
        ));
        self.ctx_task_bar.setHidden(false);
    }

    pub fn rebuild_contextual_task_bar(&mut self) {
        clear_subviews(&self.ctx_task_bar);
        self.ctx_bar_cmds.clear();
        let items = self.session.contextual_task_bar_items();
        if self.session.is_home_visible() || items.is_empty() {
            self.ctx_task_bar.setHidden(true);
            return;
        }
        let b = self.ctx_task_bar.bounds();
        let bg = NSBox::initWithFrame(
            NSBox::alloc(self.mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), b.size),
        );
        bg.setBoxType(NSBoxType::Custom);
        bg.setCornerRadius(8.0);
        bg.setBorderWidth(1.0);
        bg.setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.13, 0.14, 0.16, 0.94,
        ));
        bg.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
            0.30, 0.32, 0.36, 0.90,
        ));
        self.ctx_task_bar.addSubview(&bg);

        let mut x = 8.0;
        for (i, item) in items.iter().enumerate() {
            let bw = (item.label.len() as f64 * 6.8 + 26.0).max(76.0);
            if x + bw > b.size.width - 4.0 {
                break;
            }
            self.ctx_bar_cmds.push(item.command_id.to_string());
            let btn = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(x, 5.0), NSSize::new(bw, 24.0)),
            );
            btn.setBezelStyle(NSBezelStyle::Push);
            btn.setTitle(&NSString::from_str(item.label));
            btn.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            if item.primary {
                btn.setBezelColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.16, 0.50, 0.96, 1.0,
                )));
            }
            btn.setTag(i as isize);
            unsafe {
                btn.setTarget(Some(&*self.target));
                btn.setAction(Some(sel!(ctxBarClicked:)));
            }
            self.ctx_task_bar.addSubview(&btn);
            x += bw + 6.0;
        }
    }

    pub fn refresh_chrome(&mut self) {
        self.layout_all();
        self.refresh_tool_rail();
        self.refresh_options_labels();
        self.rebuild_tab_bar();
        self.rebuild_dock_body();
        self.rebuild_contextual_task_bar();
        self.refresh_status_bar();
        self.refresh_dynamic_menus();
    }


    pub(super) fn layout_tool_rail_items(&self) {
        let dbl = self.session.double_column_rail;
        let rail_w = if dbl { 78.0 } else { 46.0 };
        self.rail_col_toggle.setFrame(NSRect::new(
            NSPoint::new(3.0, 2.0),
            NSSize::new(rail_w - 6.0, 14.0),
        ));
        self.rail_col_toggle
            .setTitle(&NSString::from_str(if dbl { "«" } else { "»" }));

        let start_y = 18.0;
        let step_y = if dbl { 28.0 } else { 27.0 };
        for (i, (_gidx, btn, accent)) in self.tool_buttons.iter().enumerate() {
            let (tx, ty, aw, ah) = if dbl {
                let col = i % 2;
                let row = i / 2;
                (
                    3.0 + col as f64 * 36.0,
                    start_y + row as f64 * step_y,
                    35.0,
                    25.0,
                )
            } else {
                (3.0, start_y + i as f64 * step_y, 40.0, 25.0)
            };
            accent.setFrame(NSRect::new(NSPoint::new(tx, ty), NSSize::new(aw, ah)));
            btn.setFrame(NSRect::new(
                NSPoint::new(tx + 2.0, ty + 1.0),
                NSSize::new(aw - 4.0, ah - 2.0),
            ));
        }

        let rows = if dbl {
            self.tool_buttons.len().div_ceil(2)
        } else {
            self.tool_buttons.len()
        };
        let sw_y = start_y + rows as f64 * step_y + 8.0;
        let sw_x = if dbl { 18.0 } else { 6.0 };
        let bg_rect = NSRect::new(
            NSPoint::new(sw_x + 12.0, sw_y + 11.0),
            NSSize::new(20.0, 20.0),
        );
        let fg_rect = NSRect::new(
            NSPoint::new(sw_x + 2.0, sw_y + 1.0),
            NSSize::new(20.0, 20.0),
        );
        self.bg_swatch_box.setFrame(bg_rect);
        self.bg_swatch_btn.setFrame(bg_rect);
        self.fg_swatch_box.setFrame(fg_rect);
        self.fg_swatch_btn.setFrame(fg_rect);
        self.swap_btn.setFrame(NSRect::new(
            NSPoint::new(sw_x - 2.0, sw_y + 36.0),
            NSSize::new(18.0, 16.0),
        ));
        self.def_btn.setFrame(NSRect::new(
            NSPoint::new(sw_x + 18.0, sw_y + 36.0),
            NSSize::new(18.0, 16.0),
        ));
        let util_y = sw_y + 58.0;
        if dbl {
            self.quick_mask_btn.setFrame(NSRect::new(
                NSPoint::new(4.0, util_y),
                NSSize::new(34.0, 22.0),
            ));
            self.screen_mode_btn.setFrame(NSRect::new(
                NSPoint::new(40.0, util_y),
                NSSize::new(34.0, 22.0),
            ));
        } else {
            self.quick_mask_btn.setFrame(NSRect::new(
                NSPoint::new(4.0, util_y),
                NSSize::new(38.0, 20.0),
            ));
            self.screen_mode_btn.setFrame(NSRect::new(
                NSPoint::new(4.0, util_y + 22.0),
                NSSize::new(38.0, 20.0),
            ));
        }
    }

    pub(super) fn refresh_tool_rail(&self) {
        let active = self.session.tool;
        for (gidx, btn, accent_box) in &self.tool_buttons {
            let group = ActiveTool::GROUPS[*gidx];
            let is_active = group.contains(&active);
            let shown_tool = if is_active {
                active
            } else {
                self.session
                    .remembered_tools
                    .get(gidx)
                    .copied()
                    .unwrap_or(group[0])
            };
            if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(shown_tool.sf_symbol()),
                None,
            ) {
                btn.setImage(Some(&img));
            }
            let sc = shown_tool.shortcut();
            let tip = if !sc.is_empty() {
                format!(
                    "{} ({}) - Right-click for sub-tools",
                    shown_tool.title(),
                    sc
                )
            } else {
                format!("{} - Right-click for sub-tools", shown_tool.title())
            };
            btn.setToolTip(Some(&NSString::from_str(&tip)));
            let tint = if is_active {
                NSColor::whiteColor()
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.76, 0.78, 0.82, 1.0)
            };
            btn.setContentTintColor(Some(&tint));
            btn.ivars().active.set(is_active);
            NSView::setNeedsDisplay(btn, true);
            accent_box.setHidden(true);
        }
        let fg_c = rgb8_to_nscolor(self.session.fg_color);
        let bg_c = rgb8_to_nscolor(self.session.bg_color);
        self.fg_well.setColor(&fg_c);
        self.bg_well.setColor(&bg_c);
        self.fg_swatch_box.setFillColor(&fg_c);
        self.bg_swatch_box.setFillColor(&bg_c);

        // Quick Mask (Q) visual indicator
        let qm_tint = if self.session.quick_mask_mode {
            NSColor::colorWithSRGBRed_green_blue_alpha(0.95, 0.28, 0.34, 1.0)
        } else {
            NSColor::colorWithSRGBRed_green_blue_alpha(0.72, 0.73, 0.76, 1.0)
        };
        self.quick_mask_btn.setContentTintColor(Some(&qm_tint));
        self.quick_mask_btn.setToolTip(Some(&NSString::from_str(
            if self.session.quick_mask_mode {
                "Edit in Standard Mode (Q)"
            } else {
                "Edit in Quick Mask Mode (Q)"
            },
        )));
        self.screen_mode_btn
            .setToolTip(Some(&NSString::from_str(&format!(
                "{} (F)",
                self.session.screen_mode.label()
            ))));
    }

    pub(super) fn refresh_options_labels(&self) {
        let tool = self.session.tool;
        let sc = tool.shortcut();
        let short_name = match tool {
            ActiveTool::Marquee => "Rect Marquee",
            ActiveTool::EllipticalMarquee => "Ellip Marquee",
            ActiveTool::RowMarquee => "Row Marquee",
            ActiveTool::ColumnMarquee => "Col Marquee",
            ActiveTool::PolygonLasso => "Poly Lasso",
            ActiveTool::MagneticLasso => "Mag Lasso",
            ActiveTool::ObjectSelection => "Object Select",
            ActiveTool::QuickSelection => "Quick Select",
            ActiveTool::PerspectiveCrop => "Persp Crop",
            ActiveTool::SpotHealing => "Spot Healing",
            ActiveTool::ContentAwareMove => "Content Move",
            ActiveTool::ColorReplacement => "Color Replace",
            ActiveTool::BackgroundEraser => "BG Eraser",
            ActiveTool::HorizontalType => "Type Tool",
            ActiveTool::VerticalType => "Vert Type",
            _ => tool.title().trim_end_matches(" Tool"),
        };
        let lbl = if !sc.is_empty() {
            format!("{short_name} ({sc})")
        } else {
            short_name.to_string()
        };
        self.opt_tool_label
            .setStringValue(&NSString::from_str(&lbl));

        let is_brush = tool.is_brush_tool();
        let is_sel = tool.is_selection_tool();
        let is_grad = tool == ActiveTool::Gradient;
        let is_crop = matches!(tool, ActiveTool::Crop | ActiveTool::PerspectiveCrop);
        let is_nav = !is_brush && !is_sel && !is_grad && !is_crop;

        // Brush sliders
        self.opt_size_label.setHidden(!is_brush);
        self.opt_size_slider.setHidden(!is_brush);
        self.opt_hard_label.setHidden(!is_brush);
        self.opt_hard_slider.setHidden(!is_brush);
        self.opt_op_label.setHidden(!(is_brush || is_grad));
        self.opt_op_slider.setHidden(!(is_brush || is_grad));
        if is_brush || is_grad {
            self.opt_size_slider
                .setDoubleValue(self.session.brush.size as f64);
            self.opt_size_label
                .setStringValue(&NSString::from_str(&format!(
                    "Size: {:.0} px",
                    self.session.brush.size
                )));
            self.opt_hard_slider
                .setDoubleValue((self.session.brush.hardness * 100.0) as f64);
            self.opt_hard_label
                .setStringValue(&NSString::from_str(&format!(
                    "Hardness: {:.0}%",
                    self.session.brush.hardness * 100.0
                )));
            self.opt_op_slider
                .setDoubleValue((self.session.brush.opacity * 100.0) as f64);
            self.opt_op_label
                .setStringValue(&NSString::from_str(&format!(
                    "Opacity: {:.0}%",
                    self.session.brush.opacity * 100.0
                )));
        }

        // Selection combine + feather + tolerance
        self.opt_sel_combine.setHidden(!is_sel);
        self.opt_feather_label.setHidden(!is_sel);
        self.opt_feather_slider.setHidden(!is_sel);
        let show_tol = matches!(
            tool,
            ActiveTool::MagicWand | ActiveTool::QuickSelection | ActiveTool::ObjectSelection
        );
        self.opt_tol_label.setHidden(!show_tol);
        self.opt_tol_slider.setHidden(!show_tol);
        if is_sel {
            let seg = match self.session.sel_opts.combine {
                SelectionCombineMode::New => 0,
                SelectionCombineMode::Add => 1,
                SelectionCombineMode::Subtract => 2,
                SelectionCombineMode::Intersect => 3,
            };
            self.opt_sel_combine.setSelectedSegment(seg);
            self.opt_feather_slider
                .setDoubleValue(self.session.sel_opts.feather_px as f64);
            self.opt_feather_label
                .setStringValue(&NSString::from_str(&format!(
                    "Feather: {:.0} px",
                    self.session.sel_opts.feather_px
                )));
            self.opt_tol_slider
                .setDoubleValue(self.session.sel_opts.tolerance as f64);
            self.opt_tol_label
                .setStringValue(&NSString::from_str(&format!(
                    "Tolerance: {}",
                    self.session.sel_opts.tolerance
                )));
        }

        // Gradient styles
        self.opt_grad_style.setHidden(!is_grad);
        if is_grad {
            let gseg = match self.session.grad_opts.style {
                GradientStyleUi::Linear => 0,
                GradientStyleUi::Radial => 1,
                GradientStyleUi::Angle => 2,
                GradientStyleUi::Reflected => 3,
                GradientStyleUi::Diamond => 4,
            };
            self.opt_grad_style.setSelectedSegment(gseg);
        }

        // Crop Commit/Cancel
        self.opt_crop_ok_btn.setHidden(!is_crop);
        self.opt_crop_cancel_btn.setHidden(!is_crop);

        // Navigation / General quick buttons (hide when specialized extra tool options occupy x=196..)
        let has_dedicated_extra = matches!(
            tool,
            ActiveTool::Move
                | ActiveTool::Eyedropper
                | ActiveTool::ColorSampler
                | ActiveTool::HorizontalType
                | ActiveTool::VerticalType
                | ActiveTool::TypeMask
                | ActiveTool::Rectangle
                | ActiveTool::Ellipse
                | ActiveTool::Triangle
                | ActiveTool::Polygon
                | ActiveTool::Star
                | ActiveTool::Line
                | ActiveTool::CustomShape
        );
        self.opt_fit_btn.setHidden(!is_nav || has_dedicated_extra);
        self.opt_actual_btn
            .setHidden(!is_nav || has_dedicated_extra);
        self.opt_rulers_btn
            .setHidden(!is_nav || has_dedicated_extra);

        self.rebuild_tool_extra_options();
    }

    pub(super) fn rebuild_tool_extra_options(&self) {
        clear_subviews(&self.opt_extra_box);
        let tool = self.session.tool;
        // Position `opt_extra_box` strictly outside sibling sliders so it never intercepts clicks.
        let base_x = if matches!(
            tool,
            ActiveTool::Move
                | ActiveTool::Eyedropper
                | ActiveTool::ColorSampler
                | ActiveTool::HorizontalType
                | ActiveTool::VerticalType
                | ActiveTool::TypeMask
                | ActiveTool::Rectangle
                | ActiveTool::Ellipse
                | ActiveTool::Triangle
                | ActiveTool::Polygon
                | ActiveTool::Star
                | ActiveTool::Line
                | ActiveTool::CustomShape
        ) {
            192.0
        } else if matches!(tool, ActiveTool::Crop | ActiveTool::PerspectiveCrop) {
            422.0
        } else if matches!(tool, ActiveTool::Marquee | ActiveTool::EllipticalMarquee) {
            600.0
        } else if matches!(
            tool,
            ActiveTool::Brush
                | ActiveTool::Pencil
                | ActiveTool::Eraser
                | ActiveTool::MixerBrush
                | ActiveTool::CloneStamp
                | ActiveTool::HealingBrush
                | ActiveTool::SpotHealing
                | ActiveTool::Dodge
                | ActiveTool::Burn
                | ActiveTool::MagicWand
                | ActiveTool::QuickSelection
        ) {
            800.0
        } else {
            self.opt_extra_box.setHidden(true);
            return;
        };
        self.opt_extra_box.setHidden(false);
        self.opt_extra_box.setFrame(NSRect::new(
            NSPoint::new(base_x, 0.0),
            NSSize::new(720.0, 35.0),
        ));
        let add_pop = |label: &str, items: &[&str], sel_idx: usize, x: f64, w: f64, tag: isize| {
            let lx = (x - base_x).max(0.0);
            let lbl = make_label(
                self.mtm,
                label,
                NSRect::new(NSPoint::new(lx, 10.0), NSSize::new(56.0, 16.0)),
                10.5,
                false,
            );
            self.opt_extra_box.addSubview(&lbl);
            let pop = NSPopUpButton::initWithFrame_pullsDown(
                NSPopUpButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(lx + 56.0, 5.0), NSSize::new(w, 24.0)),
                false,
            );
            for &it in items {
                pop.addItemWithTitle(&NSString::from_str(it));
            }
            pop.selectItemAtIndex(sel_idx.min(items.len().saturating_sub(1)) as isize);
            pop.setTag(tag);
            unsafe {
                pop.setTarget(Some(&*self.target));
                pop.setAction(Some(sel!(optExtraPopChanged:)));
            }
            self.opt_extra_box.addSubview(&pop);
        };
        let add_check = |title: &str, on: bool, x: f64, w: f64, tag: isize| {
            let lx = (x - base_x).max(0.0);
            let cb = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(lx, 7.0), NSSize::new(w, 22.0)),
            );
            cb.setButtonType(objc2_app_kit::NSButtonType::Switch);
            cb.setTitle(&NSString::from_str(title));
            cb.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            cb.setState(if on { 1 } else { 0 });
            cb.setTag(tag);
            unsafe {
                cb.setTarget(Some(&*self.target));
                cb.setAction(Some(sel!(optExtraToggleChanged:)));
            }
            self.opt_extra_box.addSubview(&cb);
        };

        if tool == ActiveTool::Move {
            add_check("Auto-Select", self.move_auto_select, 196.0, 96.0, 9);
            add_check(
                "Show Transform Controls",
                self.move_show_transform,
                298.0,
                168.0,
                10,
            );
            let align_specs: [(&str, &str, isize); 6] = [
                ("align.horizontal.left", "Align Left Edges", 10),
                ("align.horizontal.center", "Align Horizontal Centers", 11),
                ("align.horizontal.right", "Align Right Edges", 12),
                ("align.vertical.top", "Align Top Edges", 13),
                ("align.vertical.center", "Align Vertical Centers", 14),
                ("align.vertical.bottom", "Align Bottom Edges", 15),
            ];
            let sep = make_bg_box(
                self.mtm,
                NSRect::new(NSPoint::new(284.0, 7.0), NSSize::new(1.0, 21.0)),
                SpectrumDark::LINE,
            );
            self.opt_extra_box.addSubview(&sep);
            for (i, &(sym, tip, tag)) in align_specs.iter().enumerate() {
                let b = NSButton::initWithFrame(
                    NSButton::alloc(self.mtm),
                    NSRect::new(
                        NSPoint::new(294.0 + i as f64 * 28.0, 6.0),
                        NSSize::new(25.0, 23.0),
                    ),
                );
                b.setBordered(false);
                b.setTitle(&NSString::from_str(""));
                if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    &NSString::from_str(sym),
                    None,
                ) {
                    b.setImage(Some(&img));
                }
                b.setContentTintColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(
                    0.82, 0.84, 0.88, 1.0,
                )));
                b.setToolTip(Some(&NSString::from_str(tip)));
                b.setTag(tag);
                unsafe {
                    b.setTarget(Some(&*self.target));
                    b.setAction(Some(sel!(optionsQuickCmdClicked:)));
                }
                self.opt_extra_box.addSubview(&b);
            }
            // 1-click Align To: Selection / Canvas pill (aligned with Photato!)
            let align_pill = NSButton::initWithFrame(
                NSButton::alloc(self.mtm),
                NSRect::new(NSPoint::new(468.0, 6.0), NSSize::new(78.0, 22.0)),
            );
            align_pill.setBezelStyle(NSBezelStyle::Push);
            align_pill.setFont(Some(&NSFont::systemFontOfSize(10.5)));
            align_pill.setTitle(&NSString::from_str(if self.session.align_to_canvas {
                "Canvas"
            } else {
                "Selection"
            }));
            let align_tint = if self.session.align_to_canvas {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.28, 0.64, 1.0, 1.0)
            } else {
                NSColor::colorWithSRGBRed_green_blue_alpha(0.84, 0.86, 0.90, 1.0)
            };
            align_pill.setContentTintColor(Some(&align_tint));
            align_pill.setToolTip(Some(&NSString::from_str(
                "Align To: click to toggle between Selection and Canvas",
            )));
            align_pill.setTag(16);
            unsafe {
                align_pill.setTarget(Some(&*self.target));
                align_pill.setAction(Some(sel!(optionsQuickCmdClicked:)));
            }
            self.opt_extra_box.addSubview(&align_pill);
        } else if matches!(tool, ActiveTool::Crop | ActiveTool::PerspectiveCrop) {
            add_pop(
                "Ratio:",
                &[
                    "Free",
                    "1:1 (Square)",
                    "4:5 (Portrait)",
                    "16:9 (Wide)",
                    "Original",
                ],
                self.session.crop_aspect.to_index(),
                424.0,
                124.0,
                7,
            );
        } else if matches!(
            tool,
            ActiveTool::Brush | ActiveTool::Pencil | ActiveTool::Eraser | ActiveTool::MixerBrush
        ) {
            let flow_lbl = make_label(
                self.mtm,
                &format!("Flow: {:.0}%", self.session.brush.flow * 100.0),
                NSRect::new(NSPoint::new(4.0, 10.0), NSSize::new(66.0, 16.0)),
                10.5,
                false,
            );
            self.opt_extra_box.addSubview(&flow_lbl);
            let flow_sl = NSSlider::initWithFrame(
                NSSlider::alloc(self.mtm),
                NSRect::new(NSPoint::new(72.0, 8.0), NSSize::new(74.0, 20.0)),
            );
            flow_sl.setMinValue(1.0);
            flow_sl.setMaxValue(100.0);
            flow_sl.setDoubleValue((self.session.brush.flow * 100.0) as f64);
            flow_sl.setContinuous(true);
            flow_sl.setTag(5);
            unsafe {
                flow_sl.setTarget(Some(&*self.target));
                flow_sl.setAction(Some(sel!(optExtraSliderChanged:)));
            }
            self.opt_extra_box.addSubview(&flow_sl);
            add_pop(
                "Sym:",
                &["Off", "Vertical", "Horizontal", "Dual", "Radial 4"],
                self.session.brush.symmetry_mode as usize,
                956.0,
                96.0,
                1,
            );
        } else if matches!(
            tool,
            ActiveTool::CloneStamp | ActiveTool::HealingBrush | ActiveTool::SpotHealing
        ) {
            add_check("Aligned", self.session.brush.clone_aligned, 830.0, 74.0, 1);
            add_check(
                "Sample All",
                self.session.brush.sample_all_layers,
                908.0,
                90.0,
                2,
            );
        } else if matches!(tool, ActiveTool::Dodge | ActiveTool::Burn) {
            add_pop(
                "Range:",
                &["Shadows", "Midtones", "Highlights"],
                self.session.brush.dodge_burn_range as usize,
                830.0,
                104.0,
                3,
            );
        } else if matches!(tool, ActiveTool::MagicWand | ActiveTool::QuickSelection) {
            add_check(
                "Contiguous",
                self.session.sel_opts.contiguous,
                804.0,
                92.0,
                3,
            );
            add_check(
                "Sample All",
                self.session.sel_opts.sample_all_layers,
                900.0,
                90.0,
                4,
            );
        } else if matches!(tool, ActiveTool::Marquee | ActiveTool::EllipticalMarquee) {
            add_pop(
                "Style:",
                &["Normal", "Fixed Ratio", "Fixed Size"],
                self.session.sel_opts.marquee_style as usize,
                604.0,
                108.0,
                5,
            );
        } else if matches!(tool, ActiveTool::Eyedropper | ActiveTool::ColorSampler) {
            add_pop(
                "Sample:",
                &[
                    "Point", "3×3 Avg", "5×5 Avg", "11×11", "31×31", "51×51", "101×101",
                ],
                self.session.brush.eyedropper_sample_size,
                196.0,
                110.0,
                2,
            );
        } else if matches!(
            tool,
            ActiveTool::HorizontalType | ActiveTool::VerticalType | ActiveTool::TypeMask
        ) {
            let families = [
                "Helvetica Neue",
                "SF Pro",
                "Georgia",
                "Menlo",
                "Avenir",
                "Futura",
            ];
            let cur_fam = families
                .iter()
                .position(|&f| f == self.session.type_opts.font_family)
                .unwrap_or(0);
            add_pop("Font:", &families, cur_fam, 196.0, 128.0, 6);
            let lbl = make_label(
                self.mtm,
                &format!("Size: {:.0}pt", self.session.type_opts.size_pt),
                NSRect::new(NSPoint::new(196.0, 10.0), NSSize::new(66.0, 16.0)),
                10.5,
                false,
            );
            self.opt_extra_box.addSubview(&lbl);
            let sl = NSSlider::initWithFrame(
                NSSlider::alloc(self.mtm),
                NSRect::new(NSPoint::new(264.0, 8.0), NSSize::new(88.0, 20.0)),
            );
            sl.setMinValue(8.0);
            sl.setMaxValue(180.0);
            sl.setDoubleValue(self.session.type_opts.size_pt as f64);
            sl.setContinuous(true);
            sl.setTag(1);
            unsafe {
                sl.setTarget(Some(&*self.target));
                sl.setAction(Some(sel!(optExtraSliderChanged:)));
            }
            self.opt_extra_box.addSubview(&sl);
            add_check("Bold", self.session.type_opts.bold, 554.0, 52.0, 5);
            add_check("Italic", self.session.type_opts.italic, 610.0, 56.0, 6);
            add_pop(
                "Align:",
                &["Left", "Center", "Right"],
                self.session.type_opts.align as usize,
                670.0,
                76.0,
                4,
            );
            let sw = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(616.0, 8.0), NSSize::new(22.0, 19.0)),
            );
            sw.setBoxType(NSBoxType::Custom);
            sw.setCornerRadius(2.0);
            sw.setBorderWidth(1.0);
            sw.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.7, 0.72, 0.76, 1.0,
            ));
            sw.setFillColor(&rgb8_to_nscolor(self.session.fg_color));
            self.opt_extra_box.addSubview(&sw);
        } else if matches!(
            tool,
            ActiveTool::Rectangle
                | ActiveTool::Ellipse
                | ActiveTool::Triangle
                | ActiveTool::Polygon
                | ActiveTool::Star
                | ActiveTool::Line
                | ActiveTool::CustomShape
        ) {
            add_check("Fill", self.session.shape_opts.fill_enabled, 196.0, 48.0, 7);
            let fsw = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(54.0, 8.0), NSSize::new(22.0, 19.0)),
            );
            fsw.setBoxType(NSBoxType::Custom);
            fsw.setCornerRadius(2.0);
            fsw.setBorderWidth(1.0);
            fsw.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.7, 0.72, 0.76, 1.0,
            ));
            fsw.setFillColor(&rgb8_to_nscolor(self.session.fg_color));
            self.opt_extra_box.addSubview(&fsw);

            add_check(
                "Stroke",
                self.session.shape_opts.stroke_enabled,
                276.0,
                62.0,
                8,
            );
            let ssw = NSBox::initWithFrame(
                NSBox::alloc(self.mtm),
                NSRect::new(NSPoint::new(148.0, 8.0), NSSize::new(22.0, 19.0)),
            );
            ssw.setBoxType(NSBoxType::Custom);
            ssw.setCornerRadius(2.0);
            ssw.setBorderWidth(1.0);
            ssw.setBorderColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                0.7, 0.72, 0.76, 1.0,
            ));
            ssw.setFillColor(&rgb8_to_nscolor(self.session.bg_color));
            self.opt_extra_box.addSubview(&ssw);

            let lbl = make_label(
                self.mtm,
                &format!(
                    "Width: {:.0}px  Sides: {}",
                    self.session.shape_opts.stroke_width, self.session.shape_opts.polygon_sides
                ),
                NSRect::new(NSPoint::new(182.0, 10.0), NSSize::new(136.0, 16.0)),
                11.0,
                false,
            );
            self.opt_extra_box.addSubview(&lbl);
            let sl = NSSlider::initWithFrame(
                NSSlider::alloc(self.mtm),
                NSRect::new(NSPoint::new(322.0, 8.0), NSSize::new(90.0, 20.0)),
            );
            sl.setMinValue(0.0);
            sl.setMaxValue(32.0);
            sl.setDoubleValue(self.session.shape_opts.stroke_width as f64);
            sl.setContinuous(true);
            sl.setTag(2);
            unsafe {
                sl.setTarget(Some(&*self.target));
                sl.setAction(Some(sel!(optExtraSliderChanged:)));
            }
            self.opt_extra_box.addSubview(&sl);
        }
    }

}

pub(super) fn make_bg_box(
    mtm: MainThreadMarker,
    frame: NSRect,
    color: russet_ui_core::Rgba8,
) -> Retained<NSBox> {
    let b = NSBox::initWithFrame(NSBox::alloc(mtm), frame);
    b.setBoxType(NSBoxType::Custom);
    b.setBorderWidth(0.0);
    b.setFillColor(&rgba8_to_nscolor(color));
    b
}

pub(super) fn clear_subviews(view: &NSView) {
    let subs = view.subviews();
    for i in (0..subs.count()).rev() {
        let v = subs.objectAtIndex(i);
        v.removeFromSuperview();
    }
}

pub(super) fn rgba8_to_nscolor(c: russet_ui_core::Rgba8) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        c.r as f64 / 255.0,
        c.g as f64 / 255.0,
        c.b as f64 / 255.0,
        c.a as f64 / 255.0,
    )
}

pub(super) fn rgb8_to_nscolor(c: [u8; 3]) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        c[0] as f64 / 255.0,
        c[1] as f64 / 255.0,
        c[2] as f64 / 255.0,
        1.0,
    )
}

pub(super) fn nscolor_to_rgb8(color: &NSColor) -> [u8; 3] {
    let mut r = 0.0_f64;
    let mut g = 0.0_f64;
    let mut b = 0.0_f64;
    let mut a = 1.0_f64;
    if let Some(srgb) = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) {
        unsafe {
            srgb.getRed_green_blue_alpha(&mut r, &mut g, &mut b, &mut a);
        }
    }
    [
        (r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (b.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

pub(super) fn blend_modes_list() -> Vec<BlendMode> {
    vec![
        BlendMode::Normal,
        BlendMode::Dissolve,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::LinearBurn,
        BlendMode::DarkerColor,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::LinearDodge,
        BlendMode::LighterColor,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::VividLight,
        BlendMode::LinearLight,
        BlendMode::PinLight,
        BlendMode::HardMix,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Subtract,
        BlendMode::Divide,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ]
}

pub(super) fn quick_adjust_commands() -> &'static [(&'static str, &'static str)] {
    &[
        ("Levels…", "adj.levels"),
        ("Curves…", "adj.curves"),
        ("Brightness / Contrast…", "adj.bc"),
        ("Hue / Saturation…", "adj.hue_sat"),
        ("Exposure…", "adj.exposure"),
        ("Vibrance…", "adj.vibrance"),
        ("Color Balance…", "adj.color_bal"),
        ("Black & White…", "adj.bw"),
        ("Photo Filter…", "adj.photo_filter"),
        ("Channel Mixer…", "adj.channel_mixer"),
        ("Posterize…", "adj.posterize"),
        ("Threshold…", "adj.threshold"),
        ("Invert", "adj.invert"),
        ("Gaussian Blur…", "filter.gaussian_blur"),
        ("Unsharp Mask…", "filter.usm"),
        ("Reduce Noise…", "filter.reduce_noise"),
        ("Camera Raw Filter…", "filter.camera_raw"),
    ]
}

pub(super) fn spectrum_swatches() -> &'static [[u8; 3]] {
    &[
        [0, 0, 0],
        [64, 64, 64],
        [128, 128, 128],
        [192, 192, 192],
        [255, 255, 255],
        [38, 128, 235],
        [235, 64, 52],
        [245, 146, 39],
        [247, 211, 49],
        [72, 196, 110],
        [45, 180, 214],
        [152, 84, 235],
        [140, 26, 26],
        [156, 86, 18],
        [163, 134, 18],
        [26, 117, 57],
        [20, 96, 138],
        [89, 36, 150],
    ]
}

pub(super) fn make_layer_thumbnail_image(
    layer: &russet_core::Layer,
    _doc_w: u32,
    _doc_h: u32,
) -> Option<Retained<NSImage>> {
    use russet_core::LayerContent;

    let sym_icon = |name: &str| {
        NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
    };

    let tw: usize = 64;
    let th: usize = 48;
    let mut rgba = vec![0u8; tw * th * 4];

    // Fill 8px Photoshop checkerboard backdrop first
    for y in 0..th {
        for x in 0..tw {
            let light = ((x / 8) + (y / 8)) % 2 == 0;
            let c = if light { 204u8 } else { 153u8 };
            let i = (y * tw + x) * 4;
            rgba[i] = c;
            rgba[i + 1] = c;
            rgba[i + 2] = c;
            rgba[i + 3] = 255;
        }
    }

    let composite_pixel = |buf: &mut [u8], idx: usize, p: russet_core::Pixel| {
        let a = p.a.clamp(0.0, 1.0);
        let inv = 1.0 - a;
        let br = buf[idx] as f32 / 255.0;
        let bg = buf[idx + 1] as f32 / 255.0;
        let bb = buf[idx + 2] as f32 / 255.0;
        buf[idx] = ((p.r.clamp(0.0, 1.0) * a + br * inv) * 255.0).round() as u8;
        buf[idx + 1] = ((p.g.clamp(0.0, 1.0) * a + bg * inv) * 255.0).round() as u8;
        buf[idx + 2] = ((p.b.clamp(0.0, 1.0) * a + bb * inv) * 255.0).round() as u8;
        buf[idx + 3] = 255;
    };

    match &layer.content {
        LayerContent::Raster(surf) => {
            let sw = surf.width().max(1);
            let sh = surf.height().max(1);
            for y in 0..th {
                let sy = ((y as u64 * sh as u64) / th as u64).min(sh as u64 - 1) as u32;
                for x in 0..tw {
                    let sx = ((x as u64 * sw as u64) / tw as u64).min(sw as u64 - 1) as u32;
                    let p = surf.get_pixel_f32(sx, sy);
                    composite_pixel(&mut rgba, (y * tw + x) * 4, p);
                }
            }
        }
        LayerContent::PagedRaster(paged) => {
            let sw = paged.width().max(1);
            let sh = paged.height().max(1);
            for y in 0..th {
                let sy = ((y as u64 * sh as u64) / th as u64).min(sh as u64 - 1) as u32;
                for x in 0..tw {
                    let sx = ((x as u64 * sw as u64) / tw as u64).min(sw as u64 - 1) as u32;
                    let p = paged.get_pixel_f32(sx, sy);
                    composite_pixel(&mut rgba, (y * tw + x) * 4, p);
                }
            }
        }
        LayerContent::SolidFill(px) => {
            for y in 0..th {
                for x in 0..tw {
                    composite_pixel(&mut rgba, (y * tw + x) * 4, *px);
                }
            }
        }
        LayerContent::GradientFill(g) => {
            let c0 = g
                .gradient
                .color_stops
                .first()
                .map(|s| s.rgb)
                .unwrap_or([0, 0, 0]);
            let c1 = g
                .gradient
                .color_stops
                .last()
                .map(|s| s.rgb)
                .unwrap_or([255, 255, 255]);
            for y in 0..th {
                for x in 0..tw {
                    let t = x as f32 / (tw - 1) as f32;
                    let p = russet_core::Pixel::new(
                        (c0[0] as f32 * (1.0 - t) + c1[0] as f32 * t) / 255.0,
                        (c0[1] as f32 * (1.0 - t) + c1[1] as f32 * t) / 255.0,
                        (c0[2] as f32 * (1.0 - t) + c1[2] as f32 * t) / 255.0,
                        1.0,
                    );
                    composite_pixel(&mut rgba, (y * tw + x) * 4, p);
                }
            }
        }
        LayerContent::SmartObject(so) => {
            if let Some(surf) = so.raster_cache.as_ref() {
                let sw = surf.width().max(1);
                let sh = surf.height().max(1);
                for y in 0..th {
                    let sy = ((y as u64 * sh as u64) / th as u64).min(sh as u64 - 1) as u32;
                    for x in 0..tw {
                        let sx = ((x as u64 * sw as u64) / tw as u64).min(sw as u64 - 1) as u32;
                        let p = surf.get_pixel_f32(sx, sy);
                        composite_pixel(&mut rgba, (y * tw + x) * 4, p);
                    }
                }
            } else {
                return sym_icon("doc.on.doc");
            }
        }
        LayerContent::Adjustment(_) => return sym_icon("circle.lefthalf.filled"),
        LayerContent::Text(_) => return sym_icon("textformat"),
        LayerContent::VectorShape(_) => return sym_icon("square.on.circle"),
        LayerContent::Group { .. } => return sym_icon("folder"),
    }

    let cs = CGColorSpace::new_device_rgb()?;
    let data = objc2_core_foundation::CFData::from_bytes(&rgba);
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let bitmap_info = CGBitmapInfo(CGImageAlphaInfo::Last.0);
    let cg = unsafe {
        CGImage::new(
            tw,
            th,
            8,
            32,
            tw * 4,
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
        NSSize::new(32.0, 24.0),
    ))
}

pub(super) fn make_canvas_scroller(
    mtm: MainThreadMarker,
    frame: NSRect,
    uid: u64,
    vertical: bool,
    target: &MacActionTarget,
) -> Retained<NSScroller> {
    let sc = NSScroller::initWithFrame(NSScroller::alloc(mtm), frame);
    sc.setScrollerStyle(NSScrollerStyle::Legacy);
    sc.setKnobStyle(NSScrollerKnobStyle::Light);
    sc.setControlSize(NSControlSize::Small);
    sc.setEnabled(false);
    sc.setKnobProportion(1.0);
    sc.setDoubleValue(0.5);
    sc.setTag(uid as isize);
    unsafe {
        sc.setTarget(Some(target));
        sc.setAction(Some(if vertical {
            sel!(canvasVScrollerChanged:)
        } else {
            sel!(canvasHScrollerChanged:)
        }));
    }
    sc
}

pub(super) const SAVE_FORMAT_CHOICES: &[(&str, &str)] = &[
    ("PNG (*.png)", "png"),
    ("JPEG (*.jpg)", "jpg"),
    ("Photoshop (*.psd)", "psd"),
    ("Large Document Format (*.psb)", "psb"),
    ("TIFF (*.tiff)", "tiff"),
    ("WebP (*.webp)", "webp"),
    ("Photoshop PDF / PDF/X (*.pdf)", "pdf"),
    ("Linear DNG (*.dng)", "dng"),
    ("OpenEXR (*.exr)", "exr"),
    ("CompuServe GIF (*.gif)", "gif"),
    ("BMP (*.bmp)", "bmp"),
    ("Targa (*.tga)", "tga"),
    ("Photato (*.photato)", "photato"),
    ("Russet (*.russet)", "russet"),
];

pub(super) fn stem_without_ext(name: &str) -> String {
    let p = std::path::Path::new(name);
    if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        let known = [
            "png", "jpg", "jpeg", "psd", "psb", "tif", "tiff", "webp", "pdf", "dng", "exr", "gif",
            "bmp", "tga", "photato", "russet", "hdr", "avif", "heic", "svg",
        ];
        if known.contains(&lower.as_str()) {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                if !stem.is_empty() {
                    return stem.to_string();
                }
            }
        }
    }
    name.to_string()
}

