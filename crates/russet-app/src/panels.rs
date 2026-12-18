//! Complete Photato Build 1089 / Photoshop 2026 Right Dock & Collapsed Secondary Icon Strip:
//! - Secondary Icon Strip + Slide-Out Utility Drawers (`Brush Settings`, `Info`, `Character`, `Layer Comps`)
//! - Top Dock: `Color` (smooth GPU-interpolated 2D SB mesh + smooth Hue spectrum + FG/BG stack),
//!   `Swatches` (+ `.aco`/`.ase` import/export), `Gradients`, `Patterns`, `Histogram` (+ stats), `Navigator`
//! - Mid Dock: `Properties` (Transform, 6 Align buttons, Quick Actions, Live Non-Destructive Adjustment
//!   editor, Mask Properties), `Adjustments` (Non-Destructive / Direct), `Libraries`, `Helper`
//! - Bot Dock: `Layers` (Kind filter + search, 27 Blend Modes, 5 Lock icons, live 36×24 layer & mask
//!   thumbnails over checkerboard, pinned footer), `Channels` (live RGB/R/G/B thumbnails + isolation),
//!   `Paths`, `History` (+ Snapshots), `Actions`.

use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use russet_ai::{
    plan_edits_offline, remove_background, segment_sky, segment_subject, super_resolve,
};
use russet_api::{commands::execute_single_mutation, CommandRequest};
use russet_core::{
    AdjustmentSpec, BlendMode, LayerContent, LayerId, Pixel, PixelDepth, SelectionMask, Surface,
};
use russet_gpu::ComputeBackend;
use russet_imaging::{composite_document, BlackWhiteWeights};
use russet_io::{decode_aco, decode_ase, encode_aco, ColorSwatch};

use crate::gui::{hsv_to_rgb, rgb_to_hsv, RussetApp};
use crate::icons::{
    draw_align_icon, draw_lock_icon, draw_trash_icon, show_fg_bg_swatch_stack, SwatchWidgetAction,
};
use crate::state::{
    ActiveDialog, BotDockTab, BrushPreset, ChannelViewMode, LayerFilterKind, MidDockTab,
    ScreenMode, SecondaryDrawer, StudioTheme, TopDockTab, VectorPath,
};

/// Smooth GPU-interpolated 2D Saturation/Brightness spectrum box (`egui::Mesh`, zero banding/blocks).
fn paint_smooth_sb_box(painter: &egui::Painter, rect: egui::Rect, hue: f32) {
    let pure = hsv_to_rgb(hue, 1.0, 1.0);
    let steps = 16usize;
    let mut mesh = egui::Mesh::default();
    let dx = rect.width() / steps as f32;
    let dy = rect.height() / steps as f32;
    for gy in 0..=steps {
        let v = 1.0 - gy as f32 / steps as f32;
        for gx in 0..=steps {
            let s = gx as f32 / steps as f32;
            let r = ((1.0 - s) * 255.0 + s * pure[0] as f32) * v;
            let g = ((1.0 - s) * 255.0 + s * pure[1] as f32) * v;
            let b = ((1.0 - s) * 255.0 + s * pure[2] as f32) * v;
            mesh.colored_vertex(
                egui::pos2(rect.left() + gx as f32 * dx, rect.top() + gy as f32 * dy),
                egui::Color32::from_rgb(r.round() as u8, g.round() as u8, b.round() as u8),
            );
        }
    }
    let stride = (steps + 1) as u32;
    for gy in 0..steps as u32 {
        for gx in 0..steps as u32 {
            let i00 = gy * stride + gx;
            let i10 = i00 + 1;
            let i01 = i00 + stride;
            let i11 = i01 + 1;
            mesh.add_triangle(i00, i10, i11);
            mesh.add_triangle(i00, i11, i01);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Smooth GPU-interpolated vertical 360° Hue spectrum bar (`egui::Mesh`).
fn paint_smooth_hue_bar(painter: &egui::Painter, rect: egui::Rect) {
    const STOPS: [(f32, [u8; 3]); 7] = [
        (0.0 / 6.0, [255, 0, 0]),
        (1.0 / 6.0, [255, 255, 0]),
        (2.0 / 6.0, [0, 255, 0]),
        (3.0 / 6.0, [0, 255, 255]),
        (4.0 / 6.0, [0, 0, 255]),
        (5.0 / 6.0, [255, 0, 255]),
        (1.0, [255, 0, 0]),
    ];
    let mut mesh = egui::Mesh::default();
    for (t, rgb) in STOPS {
        let y = rect.top() + t * rect.height();
        let col = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        mesh.colored_vertex(egui::pos2(rect.left(), y), col);
        mesh.colored_vertex(egui::pos2(rect.right(), y), col);
    }
    for i in 0..6u32 {
        let a = i * 2;
        mesh.add_triangle(a, a + 1, a + 3);
        mesh.add_triangle(a, a + 3, a + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Renders the Photato Right Dock (collapsed secondary icon strip + 3-section main inspector).
pub fn show_photato_right_dock(app: &mut RussetApp, ctx: &egui::Context) {
    if !app.vis.show_right_dock || app.screen_mode == ScreenMode::CanvasOnly {
        return;
    }

    // Ensure cached 36x24 layer, mask, and channel thumbnails are up to date for active tab
    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
        tab.ensure_thumbnails(ctx);
    }

    // 1. Main 3-section Right Dock (pinned to far right)
    let dock_frame = egui::Frame::NONE
        .fill(StudioTheme::PANEL)
        .inner_margin(egui::Margin::same(6))
        .stroke(egui::Stroke::new(1.0_f32, StudioTheme::LINE));

    egui::SidePanel::right("russet_inspector")
        .resizable(true)
        .default_width(316.0)
        .min_width(268.0)
        .frame(dock_frame)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                // SECTION 1: Color | Swatches | Gradients | Patterns | Histogram | Navigator
                ui.horizontal_wrapped(|ui| {
                    for (tab, label) in [
                        (TopDockTab::Color, "Color"),
                        (TopDockTab::Swatches, "Swatches"),
                        (TopDockTab::Gradients, "Gradients"),
                        (TopDockTab::Patterns, "Patterns"),
                        (TopDockTab::Histogram, "Hist"),
                        (TopDockTab::Navigator, "Nav"),
                    ] {
                        if ui
                            .selectable_label(
                                app.vis.top_tab == tab,
                                egui::RichText::new(label).size(11.5),
                            )
                            .clicked()
                        {
                            app.vis.top_tab = tab;
                        }
                    }
                });
                ui.separator();

                match app.vis.top_tab {
                    TopDockTab::Color => ui_color_panel(app, ui),
                    TopDockTab::Swatches => ui_swatches_panel(app, ui),
                    TopDockTab::Gradients => ui_gradients_panel(app, ui),
                    TopDockTab::Patterns => ui_patterns_panel(app, ui),
                    TopDockTab::Histogram => ui_histogram_panel(app, ui),
                    TopDockTab::Navigator => ui_navigator_panel(app, ui),
                }

                ui.add_space(5.0);
                ui.separator();

                // SECTION 2: Properties | Adjustments | Libraries | Helper
                ui.horizontal(|ui| {
                    for (tab, label) in [
                        (MidDockTab::Properties, "Properties"),
                        (MidDockTab::Adjustments, "Adjustments"),
                        (MidDockTab::Libraries, "Libraries"),
                        (MidDockTab::Helper, "Guide"),
                    ] {
                        if ui
                            .selectable_label(
                                app.vis.mid_tab == tab,
                                egui::RichText::new(label).size(11.5),
                            )
                            .clicked()
                        {
                            app.vis.mid_tab = tab;
                        }
                    }
                });
                ui.separator();

                match app.vis.mid_tab {
                    MidDockTab::Properties => ui_properties_panel(app, ui),
                    MidDockTab::Adjustments => ui_adjustments_panel(app, ui),
                    MidDockTab::Libraries => ui_libraries_panel(app, ui),
                    MidDockTab::Helper => ui_helper_panel(app, ui),
                }

                ui.add_space(5.0);
                ui.separator();

                // SECTION 3: Layers | Channels | Paths | History | Actions
                ui.horizontal(|ui| {
                    for (tab, label) in [
                        (BotDockTab::Layers, "Layers"),
                        (BotDockTab::Channels, "Channels"),
                        (BotDockTab::Paths, "Paths"),
                        (BotDockTab::History, "History"),
                        (BotDockTab::Actions, "Actions"),
                    ] {
                        if ui
                            .selectable_label(
                                app.vis.bot_tab == tab,
                                egui::RichText::new(label).size(11.5),
                            )
                            .clicked()
                        {
                            app.vis.bot_tab = tab;
                        }
                    }
                });
                ui.separator();

                match app.vis.bot_tab {
                    BotDockTab::Layers => ui_layers_panel(app, ui),
                    BotDockTab::Channels => ui_channels_panel(app, ui),
                    BotDockTab::Paths => ui_paths_panel(app, ui),
                    BotDockTab::History => ui_history_panel(app, ui),
                    BotDockTab::Actions => ui_actions_panel(app, ui),
                }
            });
        });

    // 2. Collapsed Secondary Icon Strip (immediately left of the main Right Dock — Photato parity!)
    let strip_frame = egui::Frame::NONE
        .fill(StudioTheme::CHROME)
        .inner_margin(egui::Margin::symmetric(2, 6))
        .stroke(egui::Stroke::new(1.0_f32, StudioTheme::LINE));

    egui::SidePanel::right("russet_secondary_strip")
        .resizable(false)
        .exact_width(30.0)
        .frame(strip_frame)
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                let drawer_btns: &[(SecondaryDrawer, &str, &str)] = &[
                    (
                        SecondaryDrawer::BrushSettings,
                        "Br",
                        "Brush Settings & Tip Dynamics",
                    ),
                    (
                        SecondaryDrawer::Info,
                        "i",
                        "Info Panel (Cursor RGB / CMYK / Doc Stats)",
                    ),
                    (SecondaryDrawer::Character, "A", "Character & Typography"),
                    (
                        SecondaryDrawer::LayerComps,
                        "LC",
                        "Layer Comps (Save / Switch States)",
                    ),
                ];
                for &(drawer, lbl, tip) in drawer_btns {
                    let active = app.vis.secondary_drawer == Some(drawer);
                    if ui
                        .add_sized(
                            [24.0, 24.0],
                            egui::SelectableLabel::new(active, egui::RichText::new(lbl).size(10.5)),
                        )
                        .on_hover_text(tip)
                        .clicked()
                    {
                        app.vis.secondary_drawer = if active { None } else { Some(drawer) };
                    }
                }
                ui.separator();
                if ui
                    .add_sized(
                        [24.0, 24.0],
                        egui::SelectableLabel::new(
                            app.vis.bot_tab == BotDockTab::History,
                            egui::RichText::new("Hs").size(10.0),
                        ),
                    )
                    .on_hover_text("History")
                    .clicked()
                {
                    app.vis.bot_tab = BotDockTab::History;
                }
                if ui
                    .add_sized(
                        [24.0, 24.0],
                        egui::SelectableLabel::new(
                            app.vis.bot_tab == BotDockTab::Actions,
                            egui::RichText::new("▶").size(10.5),
                        ),
                    )
                    .on_hover_text("Actions")
                    .clicked()
                {
                    app.vis.bot_tab = BotDockTab::Actions;
                }
                if ui
                    .add_sized(
                        [24.0, 24.0],
                        egui::SelectableLabel::new(
                            app.vis.top_tab == TopDockTab::Histogram,
                            egui::RichText::new("▲").size(10.5),
                        ),
                    )
                    .on_hover_text("Histogram")
                    .clicked()
                {
                    app.vis.top_tab = TopDockTab::Histogram;
                }
                if ui
                    .add_sized(
                        [24.0, 24.0],
                        egui::SelectableLabel::new(
                            app.vis.top_tab == TopDockTab::Navigator,
                            egui::RichText::new("◎").size(11.0),
                        ),
                    )
                    .on_hover_text("Navigator")
                    .clicked()
                {
                    app.vis.top_tab = TopDockTab::Navigator;
                }
            });
        });

    // 3. Optional Slide-Out Secondary Utility Drawer
    if let Some(drawer) = app.vis.secondary_drawer {
        let mut close_drawer = false;
        egui::SidePanel::right("russet_secondary_drawer")
            .resizable(true)
            .default_width(220.0)
            .min_width(190.0)
            .frame(dock_frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let title = match drawer {
                        SecondaryDrawer::BrushSettings => "Brush Settings",
                        SecondaryDrawer::Info => "Info",
                        SecondaryDrawer::Character => "Character",
                        SecondaryDrawer::LayerComps => "Layer Comps",
                    };
                    ui.strong(title);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").clicked() {
                            close_drawer = true;
                        }
                    });
                });
                ui.separator();
                match drawer {
                    SecondaryDrawer::BrushSettings => ui_brush_settings_drawer(app, ui),
                    SecondaryDrawer::Info => ui_info_drawer(app, ui),
                    SecondaryDrawer::Character => ui_character_drawer(app, ui),
                    SecondaryDrawer::LayerComps => ui_layer_comps_drawer(app, ui),
                }
            });
        if close_drawer {
            app.vis.secondary_drawer = None;
        }
    }
}

fn ui_color_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    let active_rgb = if app.editing_bg_swatch {
        app.bg_color
    } else {
        app.fg_color
    };
    let (mut h, mut s, mut v) = app.color_hsv;
    let mut changed = false;

    ui.horizontal(|ui| {
        // Photato-style overlapping FG/BG swatch stack beside the 2D SB spectrum!
        ui.vertical(|ui| {
            match show_fg_bg_swatch_stack(ui, app.fg_color, app.bg_color) {
                SwatchWidgetAction::EditFg => {
                    app.editing_bg_swatch = false;
                    app.color_hsv = rgb_to_hsv(app.fg_color);
                }
                SwatchWidgetAction::EditBg => {
                    app.editing_bg_swatch = true;
                    app.color_hsv = rgb_to_hsv(app.bg_color);
                }
                SwatchWidgetAction::Swap => {
                    std::mem::swap(&mut app.fg_color, &mut app.bg_color);
                    app.color_hsv = rgb_to_hsv(if app.editing_bg_swatch {
                        app.bg_color
                    } else {
                        app.fg_color
                    });
                }
                SwatchWidgetAction::ResetDefault => {
                    app.fg_color = [0, 0, 0];
                    app.bg_color = [255, 255, 255];
                    app.color_hsv = rgb_to_hsv(app.fg_color);
                }
                SwatchWidgetAction::None => {}
            }
            ui.label(
                egui::RichText::new(if app.editing_bg_swatch { "BG" } else { "FG" })
                    .size(9.5)
                    .weak(),
            );
        });

        // Smooth GPU-interpolated 2D SB box
        let box_w = (ui.available_width() - 28.0).max(110.0);
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(box_w, 114.0), egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        paint_smooth_sb_box(&painter, rect, h);
        if (resp.clicked() || resp.dragged()) && resp.interact_pointer_pos().is_some() {
            let p = resp.interact_pointer_pos().unwrap();
            s = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            v = (1.0 - (p.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
            changed = true;
        }
        let marker = egui::pos2(
            rect.left() + s * rect.width(),
            rect.top() + (1.0 - v) * rect.height(),
        );
        painter.circle_stroke(
            marker,
            5.0,
            egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
        );
        painter.circle_stroke(
            marker,
            6.2,
            egui::Stroke::new(1.0_f32, egui::Color32::BLACK),
        );

        // Smooth GPU-interpolated vertical Hue spectrum bar
        let (hrect, hresp) =
            ui.allocate_exact_size(egui::vec2(18.0, 114.0), egui::Sense::click_and_drag());
        let hp = ui.painter_at(hrect);
        paint_smooth_hue_bar(&hp, hrect);
        if (hresp.clicked() || hresp.dragged()) && hresp.interact_pointer_pos().is_some() {
            let p = hresp.interact_pointer_pos().unwrap();
            h = ((p.y - hrect.top()) / hrect.height()).clamp(0.0, 0.999);
            changed = true;
        }
        let hy = hrect.top() + h * hrect.height();
        hp.line_segment(
            [egui::pos2(hrect.left(), hy), egui::pos2(hrect.right(), hy)],
            egui::Stroke::new(2.0_f32, egui::Color32::WHITE),
        );
    });

    if changed {
        app.color_hsv = (h, s, v);
        let rgb = hsv_to_rgb(h, s, v);
        if app.editing_bg_swatch {
            app.bg_color = rgb;
        } else {
            app.fg_color = rgb;
        }
    }

    let [mut r, mut g, mut b] = active_rgb;
    let mut rgb_edit = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("R").size(10.5).weak());
        rgb_edit |= ui
            .add(egui::DragValue::new(&mut r).range(0..=255))
            .changed();
        ui.label(egui::RichText::new("G").size(10.5).weak());
        rgb_edit |= ui
            .add(egui::DragValue::new(&mut g).range(0..=255))
            .changed();
        ui.label(egui::RichText::new("B").size(10.5).weak());
        rgb_edit |= ui
            .add(egui::DragValue::new(&mut b).range(0..=255))
            .changed();
        ui.label(
            egui::RichText::new(format!("#{r:02X}{g:02X}{b:02X}"))
                .size(10.5)
                .weak(),
        );
    });
    if rgb_edit {
        if app.editing_bg_swatch {
            app.bg_color = [r, g, b];
        } else {
            app.fg_color = [r, g, b];
        }
        app.color_hsv = rgb_to_hsv([r, g, b]);
    }
}

fn ui_swatches_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    egui::Grid::new("russet_swatches")
        .num_columns(8)
        .spacing(egui::vec2(3.0, 3.0))
        .show(ui, |ui| {
            for (i, swatch) in app.swatches.iter().enumerate() {
                let rgb = swatch.rgb;
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(26.0, 20.0), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    2.0,
                    egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                );
                let resp = resp.on_hover_text(format!(
                    "{} (#{:02X}{:02X}{:02X})\nLeft-click: FG • Right-click: BG",
                    swatch.name, rgb[0], rgb[1], rgb[2]
                ));
                if resp.clicked() {
                    app.fg_color = rgb;
                    app.editing_bg_swatch = false;
                    app.color_hsv = rgb_to_hsv(rgb);
                } else if resp.secondary_clicked() {
                    app.bg_color = rgb;
                }
                if (i + 1) % 8 == 0 {
                    ui.end_row();
                }
            }
        });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.small_button("+ Add FG").clicked() {
            let [r, g, b] = app.fg_color;
            app.swatches.push(ColorSwatch {
                name: format!("#{r:02X}{g:02X}{:02X}", b),
                rgb: app.fg_color,
            });
        }
        if ui.small_button("Import .aco/.ase").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Photoshop Swatches", &["aco", "ase"])
                .pick_file()
            {
                if let Ok(bytes) = std::fs::read(&path) {
                    let loaded = if path
                        .extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("ase"))
                    {
                        decode_ase(&bytes)
                    } else {
                        decode_aco(&bytes)
                    };
                    if let Ok(list) = loaded {
                        let n = list.len();
                        app.swatches.extend(list);
                        app.status_message = format!("Imported {n} swatches");
                    }
                }
            }
        }
        if ui.small_button("Export .aco").clicked() {
            if let Some(path) = rfd::FileDialog::new()
                .set_file_name("RussetSwatches.aco")
                .add_filter("Photoshop Swatches", &["aco"])
                .save_file()
            {
                if let Ok(bytes) = encode_aco(&app.swatches) {
                    if std::fs::write(&path, bytes).is_ok() {
                        app.status_message = "Exported Photoshop .aco swatches".into();
                    }
                }
            }
        }
    });
}

fn ui_gradients_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    const GRADIENTS: &[(&str, [u8; 3], [u8; 3])] = &[
        ("Sunset Gold", [245, 92, 36], [252, 210, 88]),
        ("Twilight Ocean", [18, 36, 86], [72, 185, 224]),
        ("Emerald Mist", [12, 74, 62], [86, 232, 178]),
        ("Neon Synth", [130, 28, 220], [255, 62, 165]),
        ("Sepia Film", [42, 28, 18], [238, 208, 162]),
        ("Classic Noir", [12, 12, 16], [242, 242, 246]),
        ("Rose Dawn", [165, 42, 92], [255, 198, 178]),
        ("Midnight Steel", [16, 22, 34], [118, 148, 188]),
    ];
    ui.label(
        egui::RichText::new("Click to load into FG → BG & activate Gradient tool:")
            .size(10.5)
            .weak(),
    );
    egui::Grid::new("russet_gradients")
        .num_columns(2)
        .spacing(egui::vec2(6.0, 4.0))
        .show(ui, |ui| {
            for (i, &(name, c0, c1)) in GRADIENTS.iter().enumerate() {
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(132.0, 22.0), egui::Sense::click());
                let mut mesh = egui::Mesh::default();
                let col0 = egui::Color32::from_rgb(c0[0], c0[1], c0[2]);
                let col1 = egui::Color32::from_rgb(c1[0], c1[1], c1[2]);
                mesh.colored_vertex(rect.left_top(), col0);
                mesh.colored_vertex(rect.right_top(), col1);
                mesh.colored_vertex(rect.right_bottom(), col1);
                mesh.colored_vertex(rect.left_bottom(), col0);
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(0, 2, 3);
                ui.painter().add(egui::Shape::mesh(mesh));
                ui.painter().rect_stroke(
                    rect,
                    2.0,
                    egui::Stroke::new(1.0_f32, StudioTheme::LINE),
                    egui::StrokeKind::Inside,
                );
                if resp.on_hover_text(name).clicked() {
                    app.fg_color = c0;
                    app.bg_color = c1;
                    app.color_hsv = rgb_to_hsv(c0);
                    app.select_tool(crate::state::ActiveTool::Gradient);
                    app.status_message = format!("Loaded gradient preset: {name}");
                }
                if (i + 1) % 2 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn ui_patterns_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    ui.label(
        egui::RichText::new("Click to fill active layer / selection with pattern:")
            .size(10.5)
            .weak(),
    );
    let patterns = [
        ("Checkerboard", 0usize),
        ("Diagonal Stripes", 1),
        ("Polka Dots", 2),
        ("Fine Grid", 3),
        ("Crosshatch", 4),
        ("Subtle Grain", 5),
    ];
    egui::Grid::new("russet_patterns")
        .num_columns(2)
        .spacing(egui::vec2(6.0, 4.0))
        .show(ui, |ui| {
            for (i, &(label, kind)) in patterns.iter().enumerate() {
                if ui
                    .add_sized([132.0, 24.0], egui::Button::new(label))
                    .clicked()
                {
                    let fg = app.fg_color;
                    let bg = app.bg_color;
                    app.apply_active_layer_op(format!("Pattern Fill: {label}"), move |_, s| {
                        if s.depth() == PixelDepth::U8 {
                            let (w, h) = (s.width(), s.height());
                            for y in 0..h {
                                for x in 0..w {
                                    let on = match kind {
                                        0 => ((x / 16) + (y / 16)).is_multiple_of(2),
                                        1 => ((x + y) / 8).is_multiple_of(2),
                                        2 => {
                                            let dx = (x % 20) as i32 - 10;
                                            let dy = (y % 20) as i32 - 10;
                                            dx * dx + dy * dy <= 25
                                        }
                                        3 => x.is_multiple_of(16) || y.is_multiple_of(16),
                                        4 => {
                                            (x + y).is_multiple_of(12)
                                                || (x + h - y).is_multiple_of(12)
                                        }
                                        _ => {
                                            ((x.wrapping_mul(374761393)
                                                ^ y.wrapping_mul(668265263))
                                                & 3)
                                                == 0
                                        }
                                    };
                                    let c = if on { fg } else { bg };
                                    s.set_pixel(x, y, [c[0], c[1], c[2], 255]);
                                }
                            }
                        }
                    });
                }
                if (i + 1) % 2 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn ui_histogram_panel(app: &RussetApp, ui: &mut egui::Ui) {
    if let Some(tab) = app.tabs.get(app.active_tab) {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 92.0), egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 3.0, egui::Color32::from_rgb(28, 28, 32));
        let (hr, hg, hb) = &tab.histogram;
        let peak = hr
            .iter()
            .chain(hg.iter())
            .chain(hb.iter())
            .copied()
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let step_x = rect.width() / 256.0;
        let mut sum_lum = 0.0f64;
        let mut total_cnt = 0u64;
        for bin in 0..256usize {
            let x = rect.left() + bin as f32 * step_x;
            let lum_c = (hr[bin] as u64 + hg[bin] as u64 + hb[bin] as u64) / 3;
            sum_lum += bin as f64 * lum_c as f64;
            total_cnt += lum_c;
            for (arr, col) in [
                (hr, egui::Color32::from_rgba_unmultiplied(235, 75, 75, 145)),
                (hg, egui::Color32::from_rgba_unmultiplied(75, 220, 105, 145)),
                (hb, egui::Color32::from_rgba_unmultiplied(85, 150, 245, 145)),
            ] {
                let h = (arr[bin] as f32 / peak).sqrt() * (rect.height() - 4.0);
                if h > 0.5 {
                    painter.line_segment(
                        [
                            egui::pos2(x, rect.bottom()),
                            egui::pos2(x, rect.bottom() - h),
                        ],
                        egui::Stroke::new(step_x.max(1.0), col),
                    );
                }
            }
        }
        let mean = if total_cnt > 0 {
            sum_lum / total_cnt as f64
        } else {
            0.0
        };
        ui.label(
            egui::RichText::new(format!(
                "Mean: {mean:.1}  •  Pixels: {}  •  {:?}",
                tab.doc.width as u64 * tab.doc.height as u64,
                tab.doc.depth
            ))
            .size(10.5)
            .weak(),
        );
    }
}

fn ui_navigator_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    let mut fit_clicked = false;
    let vp_sz = app.last_viewport_size;
    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
        if let Some(tex) = &tab.texture {
            let aspect = tab.doc.width as f32 / tab.doc.height.max(1) as f32;
            let h = 92.0;
            let w = (h * aspect).min(ui.available_width());
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
            ui.painter().image(
                tex.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            // Red viewport box indicator
            let vis_w = (vp_sz.x / (tab.doc.width as f32 * tab.zoom)).min(1.0);
            let vis_h = (vp_sz.y / (tab.doc.height as f32 * tab.zoom)).min(1.0);
            let cx =
                rect.center().x - (tab.pan.x / (tab.doc.width as f32 * tab.zoom)) * rect.width();
            let cy =
                rect.center().y - (tab.pan.y / (tab.doc.height as f32 * tab.zoom)) * rect.height();
            let box_r = egui::Rect::from_center_size(
                egui::pos2(cx, cy),
                egui::vec2(rect.width() * vis_w, rect.height() * vis_h),
            )
            .intersect(rect);
            ui.painter().rect_stroke(
                box_r,
                0.0,
                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(235, 65, 65)),
                egui::StrokeKind::Inside,
            );
        }
        ui.horizontal(|ui| {
            let mut pct = tab.zoom * 100.0;
            if ui
                .add(egui::Slider::new(&mut pct, 10.0..=800.0).suffix("%"))
                .changed()
            {
                tab.zoom = pct / 100.0;
            }
            if ui.small_button("Fit").clicked() {
                fit_clicked = true;
            }
            if ui.small_button("100%").clicked() {
                tab.zoom = 1.0;
                tab.pan = egui::Vec2::ZERO;
            }
        });
    }
    if fit_clicked {
        app.fit_active_canvas();
    }
}

fn ui_properties_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    let mut open_fx = false;
    let mut do_flip_h = false;
    let mut do_flip_v = false;
    let mut do_rot_cw = false;
    let mut do_free_xform = false;
    let mut do_sel_subj = false;
    let mut do_rem_bg = false;
    let mut do_sel_sky = false;
    let mut do_upscale = false;
    let mut align_click = None;

    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
        let (doc_w, doc_h, doc_dpi) = (tab.doc.width, tab.doc.height, tab.doc.dpi);
        if let Some(aid) = tab.doc.active_layer_id {
            if let Some(layer) = tab.doc.layer_mut(aid) {
                let kind_lbl = match &layer.content {
                    LayerContent::Raster(_) | LayerContent::PagedRaster(_) => "Pixel Layer",
                    LayerContent::Adjustment(_) => "Adjustment Layer",
                    LayerContent::SolidFill(_) => "Solid Color Fill",
                    LayerContent::GradientFill(_) => "Gradient Fill (GdFl)",
                    LayerContent::Group { .. } => "Layer Group",
                    LayerContent::Text { .. } => "Type Layer",
                    LayerContent::VectorShape { .. } => "Shape Layer",
                    LayerContent::SmartObject { .. } => "Smart Object",
                };
                ui.strong(kind_lbl);
                ui.add_space(2.0);

                let mut changed = false;

                // Live Non-Destructive `LayerContent::GradientFill` Inspector
                if let LayerContent::GradientFill(gf) = &mut layer.content {
                    ui.horizontal(|ui| {
                        ui.label("Style:");
                        egui::ComboBox::from_id_salt("prop_grad_style")
                            .selected_text(gf.style.label())
                            .width(100.0)
                            .show_ui(ui, |ui| {
                                for st in russet_core::GradientStyleKind::ALL {
                                    changed |= ui
                                        .selectable_value(&mut gf.style, st, st.label())
                                        .changed();
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Method:");
                        egui::ComboBox::from_id_salt("prop_grad_method")
                            .selected_text(gf.gradient.method.label())
                            .width(100.0)
                            .show_ui(ui, |ui| {
                                for m in russet_core::GradientInterpolationMethod::ALL {
                                    changed |= ui
                                        .selectable_value(&mut gf.gradient.method, m, m.label())
                                        .changed();
                                }
                            });
                    });
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut gf.angle_degrees, -180.0..=180.0)
                                .text("Angle")
                                .suffix("°"),
                        )
                        .changed();
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut gf.scale_percent, 10.0..=200.0)
                                .text("Scale")
                                .suffix("%"),
                        )
                        .changed();
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut gf.gradient.smoothness, 0.0..=1.0)
                                .text("Smoothness"),
                        )
                        .changed();
                    ui.horizontal(|ui| {
                        changed |= ui.checkbox(&mut gf.reverse, "Reverse").changed();
                        changed |= ui.checkbox(&mut gf.dither, "Dither").changed();
                    });
                }

                // Live Non-Destructive `LayerContent::Text` Typography, Alignment & Warp Inspector!
                let mut convert_text_to_shape = false;
                let mut rasterize_active = false;
                if let LayerContent::Text(td) = &mut layer.content {
                    ui.label(
                        egui::RichText::new("Live Editable Type (TySh)")
                            .weak()
                            .size(10.5),
                    );
                    if ui.text_edit_multiline(&mut td.text).changed() {
                        layer.name = format!("T: {}", td.text.lines().next().unwrap_or("Text"));
                        changed = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label("Font:");
                        changed |= ui.text_edit_singleline(&mut td.font_family).changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Size:");
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut td.font_size_pt)
                                    .range(6.0..=400.0)
                                    .suffix(" pt"),
                            )
                            .changed();
                        let mut c_rgb = [
                            (td.color.r * 255.0).round() as u8,
                            (td.color.g * 255.0).round() as u8,
                            (td.color.b * 255.0).round() as u8,
                        ];
                        if ui.color_edit_button_srgb(&mut c_rgb).changed() {
                            td.color = russet_core::Pixel::new(
                                c_rgb[0] as f32 / 255.0,
                                c_rgb[1] as f32 / 255.0,
                                c_rgb[2] as f32 / 255.0,
                                1.0,
                            );
                            changed = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        changed |= ui.toggle_value(&mut td.bold, "B").changed();
                        changed |= ui.toggle_value(&mut td.italic, "I").changed();
                        changed |= ui.toggle_value(&mut td.underline, "U").changed();
                        changed |= ui.toggle_value(&mut td.strikethrough, "S").changed();
                        changed |= ui.toggle_value(&mut td.all_caps, "TT").changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Align:");
                        for al in russet_core::TextAlignment::ALL {
                            if ui
                                .selectable_label(td.alignment == al, al.label())
                                .clicked()
                            {
                                td.alignment = al;
                                changed = true;
                            }
                        }
                    });
                    changed |= ui
                        .add(egui::Slider::new(&mut td.tracking, -200.0..=600.0).text("Track"))
                        .changed();
                    ui.horizontal(|ui| {
                        ui.label("Warp:");
                        egui::ComboBox::from_id_salt("text_warp_style")
                            .selected_text(td.warp.style.label())
                            .show_ui(ui, |ui| {
                                for ws in russet_core::TextWarpStyle::ALL {
                                    if ui
                                        .selectable_label(td.warp.style == ws, ws.label())
                                        .clicked()
                                    {
                                        td.warp.style = ws;
                                        changed = true;
                                    }
                                }
                            });
                    });
                    if td.warp.style != russet_core::TextWarpStyle::None {
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut td.warp.bend, -100.0..=100.0).text("Bend %"),
                            )
                            .changed();
                    }
                    ui.horizontal(|ui| {
                        if ui.small_button("Convert to Shape").clicked() {
                            convert_text_to_shape = true;
                        }
                        if ui.small_button("Rasterize").clicked() {
                            rasterize_active = true;
                        }
                    });
                    ui.separator();
                }

                // Live Non-Destructive `LayerContent::VectorShape` Inspector!
                if let LayerContent::VectorShape(vs) = &mut layer.content {
                    ui.label(
                        egui::RichText::new("Live Vector Shape (vmsk/vstk)")
                            .weak()
                            .size(10.5),
                    );
                    ui.horizontal(|ui| {
                        let mut has_fill = !matches!(vs.fill, russet_core::VectorFill::None);
                        if ui.checkbox(&mut has_fill, "Fill").changed() {
                            vs.fill = if has_fill {
                                russet_core::VectorFill::Solid(russet_core::Pixel::new(
                                    0.2, 0.5, 0.9, 1.0,
                                ))
                            } else {
                                russet_core::VectorFill::None
                            };
                            changed = true;
                        }
                        if let russet_core::VectorFill::Solid(px) = &mut vs.fill {
                            let mut c = [
                                (px.r * 255.0).round() as u8,
                                (px.g * 255.0).round() as u8,
                                (px.b * 255.0).round() as u8,
                            ];
                            if ui.color_edit_button_srgb(&mut c).changed() {
                                *px = russet_core::Pixel::new(
                                    c[0] as f32 / 255.0,
                                    c[1] as f32 / 255.0,
                                    c[2] as f32 / 255.0,
                                    1.0,
                                );
                                changed = true;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        let mut has_stroke = vs.stroke.is_some();
                        if ui.checkbox(&mut has_stroke, "Stroke").changed() {
                            vs.stroke = if has_stroke {
                                Some(russet_core::VectorStroke::default())
                            } else {
                                None
                            };
                            changed = true;
                        }
                        if let Some(st) = &mut vs.stroke {
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut st.width)
                                        .range(0.5..=100.0)
                                        .suffix(" px"),
                                )
                                .changed();
                            let mut sc = [
                                (st.color.r * 255.0).round() as u8,
                                (st.color.g * 255.0).round() as u8,
                                (st.color.b * 255.0).round() as u8,
                            ];
                            if ui.color_edit_button_srgb(&mut sc).changed() {
                                st.color = russet_core::Pixel::new(
                                    sc[0] as f32 / 255.0,
                                    sc[1] as f32 / 255.0,
                                    sc[2] as f32 / 255.0,
                                    1.0,
                                );
                                changed = true;
                            }
                        }
                    });
                    if ui.small_button("Rasterize Shape").clicked() {
                        rasterize_active = true;
                    }
                    ui.separator();
                }

                // Live Non-Destructive `LayerContent::SmartObject` + Smart Filter Stack Inspector!
                if let LayerContent::SmartObject(so) = &mut layer.content {
                    let link_lbl = if so.is_linked() {
                        if so.is_link_modified() {
                            "Linked Smart Object (Modified on disk!)"
                        } else {
                            "Linked Smart Object"
                        }
                    } else {
                        "Embedded Smart Object"
                    };
                    ui.label(egui::RichText::new(link_lbl).weak().size(10.5));
                    ui.horizontal(|ui| {
                        let mut sx = so.transform.a as f32;
                        let mut sy = so.transform.d as f32;
                        ui.label("Scale:");
                        if ui
                            .add(egui::DragValue::new(&mut sx).speed(0.02).range(0.05..=8.0))
                            .changed()
                        {
                            so.transform.a = sx as f64;
                            changed = true;
                        }
                        if ui
                            .add(egui::DragValue::new(&mut sy).speed(0.02).range(0.05..=8.0))
                            .changed()
                        {
                            so.transform.d = sy as f64;
                            changed = true;
                        }
                        if ui.small_button("Reset").clicked() {
                            so.transform = russet_core::AffineTransform::IDENTITY;
                            changed = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        changed |= ui
                            .checkbox(&mut so.smart_filters_enabled, "Smart Filters")
                            .changed();
                        ui.menu_button("+ Filter", |ui| {
                            for (lbl, cmd, js) in [
                                ("Gaussian Blur (3px)", "gaussian_blur", r#"{"radius":3.0}"#),
                                (
                                    "Unsharp Mask",
                                    "unsharp_mask",
                                    r#"{"amount":120.0,"radius":1.5,"threshold":0}"#,
                                ),
                                (
                                    "Motion Blur",
                                    "motion_blur",
                                    r#"{"angle":0.0,"distance":12.0}"#,
                                ),
                                (
                                    "Surface Blur",
                                    "surface_blur",
                                    r#"{"radius":5,"threshold":15}"#,
                                ),
                                (
                                    "Oil Paint",
                                    "oil_paint",
                                    r#"{"stylization":4.0,"cleanliness":2.0}"#,
                                ),
                                ("High Pass", "high_pass", r#"{"radius":4.0}"#),
                                ("Twirl", "twirl", r#"{"angle":45.0}"#),
                                ("Desaturate", "desaturate", "{}"),
                            ] {
                                if ui.button(lbl).clicked() {
                                    so.add_smart_filter(lbl, cmd, js);
                                    changed = true;
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                    let mut remove_sf_idx: Option<usize> = None;
                    for (idx, sf) in so.smart_filters.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            changed |= ui.checkbox(&mut sf.enabled, &sf.name).changed();
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut sf.opacity)
                                        .speed(0.05)
                                        .range(0.0..=1.0),
                                )
                                .changed();
                            if ui.small_button("✕").clicked() {
                                remove_sf_idx = Some(idx);
                            }
                        });
                    }
                    if let Some(i) = remove_sf_idx {
                        so.smart_filters.remove(i);
                        changed = true;
                    }
                    ui.separator();
                }

                // Live Vector Mask Inspector!
                let mut delete_vmask = false;
                if let Some(vm_arc) = &mut layer.vector_mask_data {
                    let vm = std::sync::Arc::make_mut(vm_arc);
                    ui.label(egui::RichText::new("Vector Mask (vmsk)").weak().size(10.5));
                    ui.horizontal(|ui| {
                        changed |= ui.checkbox(&mut vm.enabled, "Enabled").changed();
                        changed |= ui.checkbox(&mut vm.inverted, "Invert").changed();
                        if ui.small_button("Delete").clicked() {
                            delete_vmask = true;
                        }
                    });
                    changed |= ui
                        .add(egui::Slider::new(&mut vm.feather, 0.0..=50.0).text("Feather"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(&mut vm.density, 0.0..=1.0).text("Density"))
                        .changed();
                    ui.separator();
                }
                if delete_vmask {
                    layer.vector_mask_data = None;
                    changed = true;
                }

                // Live Non-Destructive `lfx2` Layer Styles Toggle!
                let mut clear_styles = false;
                if let Some(st) = &mut layer.styles {
                    ui.horizontal(|ui| {
                        changed |= ui
                            .checkbox(&mut st.enabled, "Live Layer Styles [fx]")
                            .changed();
                        if ui.small_button("Clear").clicked() {
                            clear_styles = true;
                        }
                    });
                    ui.separator();
                }
                if clear_styles {
                    layer.styles = None;
                    changed = true;
                }

                if rasterize_active {
                    let surf = match &layer.content {
                        LayerContent::Text(td) => Some(russet_imaging::render_text_layer(
                            td,
                            doc_w,
                            doc_h,
                            russet_core::PixelDepth::U8,
                            russet_core::ColorEncoding::SRgb,
                        )),
                        LayerContent::VectorShape(vs) => Some(russet_imaging::render_vector_shape(
                            vs,
                            doc_w,
                            doc_h,
                            russet_core::PixelDepth::U8,
                            russet_core::ColorEncoding::SRgb,
                        )),
                        _ => None,
                    };
                    if let Some(s) = surf {
                        layer.content = LayerContent::Raster(std::sync::Arc::new(s));
                        changed = true;
                    }
                }
                if convert_text_to_shape {
                    if let LayerContent::Text(td) = &layer.content {
                        let (vp, is_out) = russet_imaging::text_to_vector_path(td);
                        layer.content =
                            LayerContent::VectorShape(Box::new(russet_core::VectorShapeData {
                                path: vp,
                                fill: if is_out {
                                    russet_core::VectorFill::Solid(td.color)
                                } else {
                                    russet_core::VectorFill::None
                                },
                                stroke: None,
                                anti_alias: td.anti_alias,
                            }));
                        changed = true;
                    }
                }

                // Live Non-Destructive Re-Editable Type Layer controls (legacy cache compatibility)!
                let mut re_render_text: Option<crate::state::LiveTextMeta> = None;
                if let Some(tm) = tab.text_layers.get_mut(&aid) {
                    ui.label(egui::RichText::new("Live Type Layer").weak().size(10.5));
                    let mut t_changed = false;
                    t_changed |= ui.text_edit_singleline(&mut tm.text).changed();
                    ui.horizontal(|ui| {
                        ui.label("Size:");
                        t_changed |= ui
                            .add(
                                egui::DragValue::new(&mut tm.size_pt)
                                    .range(8.0..=300.0)
                                    .suffix(" pt"),
                            )
                            .changed();
                        t_changed |= ui.color_edit_button_srgb(&mut tm.color).changed();
                    });
                    if t_changed {
                        re_render_text = Some(tm.clone());
                    }
                    ui.separator();
                }
                if let Some(tm) = re_render_text {
                    let surf = crate::typography::rasterize_truetype_text(
                        doc_w,
                        doc_h,
                        tm.x,
                        tm.y,
                        &tm.text,
                        &tm.font_family,
                        tm.size_pt,
                        tm.align,
                        tm.color,
                    );
                    layer.name = format!("T: {}", tm.text);
                    layer.content = LayerContent::Raster(std::sync::Arc::new(surf));
                    changed = true;
                }

                // Live Non-Destructive Adjustment Layer controls right inside Properties!
                if let LayerContent::Adjustment(spec) = &mut layer.content {
                    ui.label(
                        egui::RichText::new("Live Adjustment Parameters")
                            .weak()
                            .size(10.5),
                    );
                    match spec {
                        AdjustmentSpec::BrightnessContrast {
                            brightness,
                            contrast,
                            legacy,
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(brightness, -150.0..=150.0).text("Bright"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(contrast, -50.0..=100.0).text("Contrast"))
                                .changed();
                            changed |= ui.checkbox(legacy, "Legacy").changed();
                        }
                        AdjustmentSpec::Exposure {
                            exposure,
                            offset,
                            gamma,
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(exposure, -5.0..=5.0).text("EV"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(offset, -0.5..=0.5).text("Offset"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(gamma, 0.1..=5.0).text("Gamma"))
                                .changed();
                        }
                        AdjustmentSpec::Vibrance {
                            vibrance,
                            saturation,
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(vibrance, -100.0..=100.0).text("Vib"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(saturation, -100.0..=100.0).text("Sat"))
                                .changed();
                        }
                        AdjustmentSpec::PhotoFilter {
                            density,
                            preserve_luminosity,
                            ..
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(density, 1.0..=100.0).text("Density %"))
                                .changed();
                            changed |= ui.checkbox(preserve_luminosity, "Preserve Lum").changed();
                        }
                        AdjustmentSpec::BlackWhite {
                            red,
                            yellow,
                            green,
                            cyan,
                            blue,
                            magenta,
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(red, -100.0..=200.0).text("R"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(yellow, -100.0..=200.0).text("Y"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(green, -100.0..=200.0).text("G"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(cyan, -100.0..=200.0).text("C"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(blue, -100.0..=200.0).text("B"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(magenta, -100.0..=200.0).text("M"))
                                .changed();
                        }
                        AdjustmentSpec::Posterize { levels } => {
                            changed |= ui
                                .add(egui::Slider::new(levels, 2..=64).text("Levels"))
                                .changed();
                        }
                        AdjustmentSpec::Threshold { level } => {
                            changed |= ui
                                .add(egui::Slider::new(level, 1..=255).text("Level"))
                                .changed();
                        }
                        AdjustmentSpec::Invert => {
                            ui.label(egui::RichText::new("Invert (non-destructive)").weak());
                        }
                        AdjustmentSpec::Levels {
                            in_black,
                            in_white,
                            gamma,
                            out_black,
                            out_white,
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(in_black, 0.0..=253.0).text("In Black"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(gamma, 0.1..=9.99).text("Gamma"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(in_white, 2.0..=255.0).text("In White"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(out_black, 0.0..=255.0).text("Out Black"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(out_white, 0.0..=255.0).text("Out White"))
                                .changed();
                        }
                        AdjustmentSpec::Curves { points } => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Curves ({} control points)",
                                    points.len()
                                ))
                                .weak(),
                            );
                        }
                        AdjustmentSpec::HueSaturation {
                            hue,
                            saturation,
                            lightness,
                            colorize,
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(hue, -180.0..=180.0).text("Hue"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(saturation, -100.0..=100.0).text("Sat"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(lightness, -100.0..=100.0).text("Light"))
                                .changed();
                            changed |= ui.checkbox(colorize, "Colorize").changed();
                        }
                        AdjustmentSpec::ColorBalance {
                            midtones,
                            preserve_luminosity,
                            ..
                        } => {
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut midtones[0], -100.0..=100.0).text("C-R"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut midtones[1], -100.0..=100.0).text("M-G"),
                                )
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut midtones[2], -100.0..=100.0).text("Y-B"),
                                )
                                .changed();
                            changed |= ui
                                .checkbox(preserve_luminosity, "Preserve Luminosity")
                                .changed();
                        }
                        AdjustmentSpec::ChannelMixer { monochrome, .. } => {
                            changed |= ui.checkbox(monochrome, "Monochrome").changed();
                        }
                        AdjustmentSpec::GradientMap { reverse, .. } => {
                            changed |= ui.checkbox(reverse, "Reverse").changed();
                        }
                        AdjustmentSpec::CurvesMulti {
                            rgb,
                            red,
                            green,
                            blue,
                        } => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Multi-Channel Curves (RGB:{} R:{} G:{} B:{})",
                                    rgb.len(),
                                    red.len(),
                                    green.len(),
                                    blue.len()
                                ))
                                .weak()
                                .size(11.0),
                            );
                        }
                        AdjustmentSpec::SelectiveColor { relative, .. } => {
                            changed |= ui.checkbox(relative, "Relative").changed();
                        }
                        AdjustmentSpec::ModernColorVibrance {
                            temperature,
                            tint,
                            vibrance,
                            saturation,
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(temperature, -100.0..=100.0).text("Temp"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(tint, -100.0..=100.0).text("Tint"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(vibrance, -100.0..=100.0).text("Vib"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(saturation, -100.0..=100.0).text("Sat"))
                                .changed();
                        }
                        AdjustmentSpec::ModernLight {
                            exposure,
                            contrast,
                            highlights,
                            shadows,
                            whites,
                            blacks,
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(exposure, -4.0..=4.0).text("Exposure"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(contrast, -100.0..=100.0).text("Contrast"))
                                .changed();
                            changed |= ui
                                .add(
                                    egui::Slider::new(highlights, -100.0..=100.0)
                                        .text("Highlights"),
                                )
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(shadows, -100.0..=100.0).text("Shadows"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(whites, -100.0..=100.0).text("Whites"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(blacks, -100.0..=100.0).text("Blacks"))
                                .changed();
                        }
                        AdjustmentSpec::ModernClarityDehaze { clarity, dehaze } => {
                            changed |= ui
                                .add(egui::Slider::new(clarity, -100.0..=100.0).text("Clarity"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(dehaze, -100.0..=100.0).text("Dehaze"))
                                .changed();
                        }
                        AdjustmentSpec::ModernGrain {
                            amount,
                            size,
                            roughness,
                            ..
                        } => {
                            changed |= ui
                                .add(egui::Slider::new(amount, 0.0..=100.0).text("Amount"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(size, 0.0..=100.0).text("Size"))
                                .changed();
                            changed |= ui
                                .add(egui::Slider::new(roughness, 0.0..=100.0).text("Roughness"))
                                .changed();
                        }
                    }
                    ui.separator();
                }

                // Transform section (Photato parity)
                ui.label(egui::RichText::new("Transform").weak().size(10.5));
                ui.label(
                    egui::RichText::new(format!(
                        "W: {doc_w} px   H: {doc_h} px   ({doc_dpi:.0} ppi)"
                    ))
                    .size(11.0),
                );
                ui.horizontal(|ui| {
                    ui.label("X:");
                    changed |= ui
                        .add(egui::DragValue::new(&mut layer.offset_x).suffix(" px"))
                        .changed();
                    ui.label("Y:");
                    changed |= ui
                        .add(egui::DragValue::new(&mut layer.offset_y).suffix(" px"))
                        .changed();
                });
                ui.horizontal(|ui| {
                    if ui.small_button("Flip H").clicked() {
                        do_flip_h = true;
                    }
                    if ui.small_button("Flip V").clicked() {
                        do_flip_v = true;
                    }
                    if ui.small_button("Rot 90°").clicked() {
                        do_rot_cw = true;
                    }
                    if ui
                        .small_button("⌘T")
                        .on_hover_text("Free Transform (⌘T)")
                        .clicked()
                    {
                        do_free_xform = true;
                    }
                    if ui.small_button("fx Style…").clicked() {
                        open_fx = true;
                    }
                });

                // Align & Distribute row
                ui.add_space(3.0);
                ui.label(
                    egui::RichText::new("Align and Distribute")
                        .weak()
                        .size(10.5),
                );
                ui.horizontal(|ui| {
                    for (ai, tip) in [
                        "Align Left",
                        "Align Center H",
                        "Align Right",
                        "Align Top",
                        "Align Center V",
                        "Align Bottom",
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let (r, resp) =
                            ui.allocate_exact_size(egui::vec2(22.0, 20.0), egui::Sense::click());
                        if resp.hovered() {
                            ui.painter().rect_filled(r, 2.0, StudioTheme::SELECTED);
                        }
                        draw_align_icon(ui.painter(), r, ai);
                        if resp.on_hover_text(tip).clicked() {
                            align_click = Some(ai);
                        }
                    }
                });

                // Mask Properties when a layer mask exists
                if layer.mask.is_some() {
                    ui.add_space(3.0);
                    ui.label(egui::RichText::new("Mask Properties").weak().size(10.5));
                    ui.horizontal(|ui| {
                        changed |= ui
                            .checkbox(&mut layer.mask_properties.enabled, "Enabled")
                            .changed();
                        if ui.small_button("Invert").clicked() {
                            if let Some(m) = &mut layer.mask {
                                let ms = Arc::make_mut(m);
                                for px in ms.bytes_mut().chunks_exact_mut(4) {
                                    px[0] = 255 - px[0];
                                    px[1] = 255 - px[1];
                                    px[2] = 255 - px[2];
                                }
                                changed = true;
                            }
                        }
                        if ui.small_button("Delete").clicked() {
                            layer.mask = None;
                            changed = true;
                        }
                    });
                }

                if changed {
                    tab.doc.revision += 1;
                    tab.dirty = true;
                }
            }
        }

        // Quick Actions (Photato parity)
        ui.add_space(4.0);
        ui.label(egui::RichText::new("Quick Actions").weak().size(10.5));
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("Select Subject").clicked() {
                do_sel_subj = true;
            }
            if ui.small_button("Remove Background").clicked() {
                do_rem_bg = true;
            }
            if ui.small_button("Select Sky").clicked() {
                do_sel_sky = true;
            }
            if ui.small_button("2× Upscale").clicked() {
                do_upscale = true;
            }
        });
    }

    if do_flip_h {
        app.flip_document(true);
    }
    if do_flip_v {
        app.flip_document(false);
    }
    if do_rot_cw {
        app.rotate_canvas(90);
    }
    if do_free_xform {
        app.start_free_transform();
    }
    if open_fx {
        app.open_layer_style_dialog(false);
    }
    if let Some(ai) = align_click {
        app.align_active_layer(ai);
    }
    if do_sel_subj {
        if let Some(tab) = app.active_tab_mut() {
            if let Ok(flat) = composite_document(&tab.doc) {
                let m = segment_subject(&flat, 28.0, 1.0);
                let cov: Vec<u8> = m.bytes().chunks_exact(4).map(|p| p[0]).collect();
                tab.doc.selection = Some(Arc::new(SelectionMask {
                    width: m.width(),
                    height: m.height(),
                    coverage: cov,
                }));
                app.status_message = "Select Subject complete".into();
            }
        }
    }
    if do_sel_sky {
        if let Some(tab) = app.active_tab_mut() {
            if let Ok(flat) = composite_document(&tab.doc) {
                let m = segment_sky(&flat);
                let cov: Vec<u8> = m.bytes().chunks_exact(4).map(|p| p[0]).collect();
                tab.doc.selection = Some(Arc::new(SelectionMask {
                    width: m.width(),
                    height: m.height(),
                    coverage: cov,
                }));
                app.status_message = "Select Sky complete".into();
            }
        }
    }
    if do_rem_bg {
        if let Some(tab) = app.active_tab_mut() {
            if let Ok(flat) = composite_document(&tab.doc) {
                let cut = remove_background(&flat, 28.0, 1.0);
                tab.doc.add_raster_layer("Subject Cutout", cut, None);
                tab.commit_state("Remove Background");
            }
        }
    }
    if do_upscale {
        if let Some(tab) = app.active_tab_mut() {
            if let Ok(flat) = composite_document(&tab.doc) {
                if let Ok(up) = super_resolve(&flat, 2) {
                    tab.doc.width = up.width();
                    tab.doc.height = up.height();
                    tab.doc.layers.clear();
                    tab.doc.add_background_layer(up);
                    tab.commit_state("2× Super-Resolution");
                }
            }
        }
    }
}

fn ui_adjustments_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    ui.checkbox(
        &mut app.vis.adj_non_destructive,
        "Add as Non-Destructive Adjustment Layer",
    );
    let non_dest = app.vis.adj_non_destructive;
    egui::Grid::new("adj_icon_grid")
        .num_columns(3)
        .spacing(egui::vec2(4.0, 4.0))
        .show(ui, |ui| {
            let items: &[(&str, &str)] = &[
                ("Bright/Con", "bc"),
                ("Levels", "levels"),
                ("Curves", "curves"),
                ("Exposure", "exposure"),
                ("Vibrance", "vibrance"),
                ("Hue/Sat", "huesat"),
                ("Color Bal", "colorbal"),
                ("Black & Wht", "bw"),
                ("Photo Filt", "photofilt"),
                ("Ch Mixer", "chmix"),
                ("Invert", "invert"),
                ("Posterize", "posterize"),
                ("Threshold", "threshold"),
                ("Grad Map", "gradmap"),
                ("Sel Color", "selcol"),
            ];
            for (i, &(label, key)) in items.iter().enumerate() {
                if ui
                    .add_sized(
                        [90.0, 22.0],
                        egui::Button::new(egui::RichText::new(label).size(10.5)),
                    )
                    .clicked()
                {
                    if non_dest {
                        let spec = match key {
                            "bc" => Some((
                                "Brightness/Contrast 1",
                                AdjustmentSpec::BrightnessContrast {
                                    brightness: 15.0,
                                    contrast: 15.0,
                                    legacy: false,
                                },
                            )),
                            "exposure" => Some((
                                "Exposure 1",
                                AdjustmentSpec::Exposure {
                                    exposure: 0.35,
                                    offset: 0.0,
                                    gamma: 1.0,
                                },
                            )),
                            "vibrance" => Some((
                                "Vibrance 1",
                                AdjustmentSpec::Vibrance {
                                    vibrance: 35.0,
                                    saturation: 10.0,
                                },
                            )),
                            "bw" => {
                                let d = BlackWhiteWeights::default();
                                Some((
                                    "Black & White 1",
                                    AdjustmentSpec::BlackWhite {
                                        red: d.red,
                                        yellow: d.yellow,
                                        green: d.green,
                                        cyan: d.cyan,
                                        blue: d.blue,
                                        magenta: d.magenta,
                                    },
                                ))
                            }
                            "photofilt" => Some((
                                "Photo Filter 1",
                                AdjustmentSpec::PhotoFilter {
                                    rgb: [236.0 / 255.0, 138.0 / 255.0, 0.0],
                                    density: 25.0,
                                    preserve_luminosity: true,
                                },
                            )),
                            "invert" => Some(("Invert 1", AdjustmentSpec::Invert)),
                            "posterize" => {
                                Some(("Posterize 1", AdjustmentSpec::Posterize { levels: 4 }))
                            }
                            "threshold" => {
                                Some(("Threshold 1", AdjustmentSpec::Threshold { level: 128 }))
                            }
                            _ => None,
                        };
                        if let Some((name, sp)) = spec {
                            if let Some(tab) = app.active_tab_mut() {
                                tab.doc.add_adjustment_layer(name, sp, None);
                                tab.commit_state(format!("Add {name}"));
                            }
                            app.vis.mid_tab = MidDockTab::Properties;
                            continue;
                        }
                    }

                    match key {
                        "bc" => {
                            app.dialog = Some(ActiveDialog::BrightnessContrast {
                                brightness: 0,
                                contrast: 0,
                                legacy: false,
                            });
                        }
                        "levels" => {
                            app.dialog = Some(ActiveDialog::Levels {
                                input_black: 0,
                                input_white: 255,
                                gamma: 1.0,
                                output_black: 0,
                                output_white: 255,
                            });
                        }
                        "curves" => {
                            app.dialog = Some(ActiveDialog::Curves {
                                shadow_out: 64,
                                mid_out: 128,
                                highlight_out: 192,
                            });
                        }
                        "exposure" => {
                            app.dialog = Some(ActiveDialog::Exposure {
                                exposure: 0.0,
                                offset: 0.0,
                                gamma: 1.0,
                            });
                        }
                        "vibrance" => {
                            app.dialog = Some(ActiveDialog::Vibrance {
                                vibrance: 35.0,
                                saturation: 10.0,
                            });
                        }
                        "huesat" => {
                            app.dialog = Some(ActiveDialog::HueSaturation {
                                hue: 0,
                                saturation: 0,
                                lightness: 0,
                                colorize: false,
                            });
                        }
                        "colorbal" => {
                            app.dialog = Some(ActiveDialog::ColorBalance {
                                cyan_red: 0,
                                magenta_green: 0,
                                yellow_blue: 0,
                                preserve_luminosity: true,
                            });
                        }
                        "bw" => {
                            let d = BlackWhiteWeights::default();
                            app.dialog = Some(ActiveDialog::BlackWhite {
                                red: d.red,
                                yellow: d.yellow,
                                green: d.green,
                                cyan: d.cyan,
                                blue: d.blue,
                                magenta: d.magenta,
                                tint: false,
                                tint_rgb: [225, 211, 179],
                            });
                        }
                        "photofilt" => {
                            app.dialog = Some(ActiveDialog::PhotoFilter {
                                rgb: [236, 138, 0],
                                density: 25.0,
                                preserve_luminosity: true,
                            });
                        }
                        "chmix" => {
                            app.dialog = Some(ActiveDialog::ChannelMixer {
                                rr: 100.0,
                                rg: 0.0,
                                rb: 0.0,
                                gr: 0.0,
                                gg: 100.0,
                                gb: 0.0,
                                br: 0.0,
                                bg: 0.0,
                                bb: 100.0,
                                monochrome: false,
                            });
                        }
                        "invert" => {
                            app.apply_active_layer_op("Invert", |eng, s| eng.invert(s));
                        }
                        "posterize" => {
                            app.dialog = Some(ActiveDialog::Posterize { levels: 4 });
                        }
                        "threshold" => {
                            app.dialog = Some(ActiveDialog::Threshold { level: 128 });
                        }
                        "gradmap" => {
                            app.dialog = Some(ActiveDialog::GradientMap {
                                shadow_rgb: [18, 28, 72],
                                highlight_rgb: [250, 215, 135],
                                reverse: false,
                            });
                        }
                        "selcol" => {
                            app.dialog = Some(ActiveDialog::SelectiveColor {
                                range: 0,
                                cyan: 0,
                                magenta: 0,
                                yellow: 0,
                                black: 0,
                                relative: true,
                            });
                        }
                        _ => {}
                    }
                }
                if (i + 1) % 3 == 0 {
                    ui.end_row();
                }
            }
        });
}

fn ui_libraries_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    ui.label(
        egui::RichText::new("Local Asset Library (Zero Cloud Lock-In)")
            .size(10.5)
            .weak(),
    );
    ui.horizontal(|ui| {
        if ui.small_button("+ Save FG Color").clicked() {
            let [r, g, b] = app.fg_color;
            app.swatches.push(ColorSwatch {
                name: format!("Lib #{r:02X}{g:02X}{b:02X}"),
                rgb: app.fg_color,
            });
        }
        if ui.small_button("Place Image…").clicked() {
            app.place_embedded_dialog();
        }
    });
    ui.label(
        egui::RichText::new(format!(
            "Swatches: {}  •  Actions: {}  •  Brush Presets: {}",
            app.swatches.len(),
            app.actions.saved.len(),
            BrushPreset::BUILTINS.len()
        ))
        .size(10.5)
        .weak(),
    );
}

fn ui_helper_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    ui.label(
        egui::RichText::new("Describe an edit in plain English (offline GPU planner):")
            .weak()
            .size(10.5),
    );
    ui.text_edit_singleline(&mut app.assistant.prompt);
    ui.horizontal(|ui| {
        if ui.small_button("Plan").clicked() && !app.assistant.prompt.trim().is_empty() {
            app.assistant.last_plan = Some(plan_edits_offline(&app.assistant.prompt));
        }
        if ui
            .add(egui::Button::new("Plan & Apply").fill(StudioTheme::ACCENT))
            .clicked()
            && !app.assistant.prompt.trim().is_empty()
        {
            let plan = plan_edits_offline(&app.assistant.prompt);
            let t0 = Instant::now();
            let engine = app.engine.clone();
            if let Some(tab) = app.tabs.get_mut(app.active_tab) {
                for st in &plan.steps {
                    let _ = execute_single_mutation(
                        &mut tab.doc,
                        &CommandRequest {
                            command: st.command.clone(),
                            layer_id: None,
                            params: st.params.clone(),
                        },
                        &engine,
                    );
                }
                tab.commit_state(format!("Guide ({} ops)", plan.steps.len()));
            }
            app.status_message = format!(
                "{} ({:.1} ms)",
                plan.summary,
                t0.elapsed().as_secs_f64() * 1000.0
            );
            app.assistant.last_plan = Some(plan);
        }
    });
    ui.horizontal_wrapped(|ui| {
        for &(label, prompt) in &[
            ("Warm Sunset", "warm sunset vibrance and sharpen"),
            ("Noir B&W", "black and white dramatic contrast"),
            ("Soft Glow", "soft dreamy blur glow"),
        ] {
            if ui.small_button(label).clicked() {
                app.assistant.prompt = prompt.into();
            }
        }
    });
    if let Some(plan) = &app.assistant.last_plan {
        for step in &plan.steps {
            ui.label(
                egui::RichText::new(format!("• {}: {}", step.command, step.rationale))
                    .size(10.5)
                    .color(egui::Color32::from_rgb(175, 225, 195)),
            );
        }
    }
}

fn ui_layers_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    let mut open_fx = false;
    let mut add_mask = false;
    let mut do_convert_so = false;
    let mut do_merge_down = false;
    let mut do_merge_visible = false;
    let mut do_flatten = false;

    // Filter & Search bar (matching Photato's `Kind ▾` filter row)
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("layer_filter_kind")
            .width(68.0)
            .selected_text(format!("{:?}", app.vis.layer_filter_kind))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut app.vis.layer_filter_kind, LayerFilterKind::All, "All");
                ui.selectable_value(
                    &mut app.vis.layer_filter_kind,
                    LayerFilterKind::Pixel,
                    "Pixel",
                );
                ui.selectable_value(
                    &mut app.vis.layer_filter_kind,
                    LayerFilterKind::Adjustment,
                    "Adjustment",
                );
                ui.selectable_value(
                    &mut app.vis.layer_filter_kind,
                    LayerFilterKind::Fill,
                    "Fill",
                );
                ui.selectable_value(
                    &mut app.vis.layer_filter_kind,
                    LayerFilterKind::Group,
                    "Group",
                );
            });
        ui.add(
            egui::TextEdit::singleline(&mut app.vis.layer_search)
                .desired_width(ui.available_width())
                .hint_text("Filter layers…"),
        );
    });

    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
        let active_id = tab
            .doc
            .active_layer_id
            .or_else(|| tab.doc.layers.last().map(|l| l.id));

        if let Some(aid) = active_id {
            if let Some(layer) = tab.doc.layer_mut(aid) {
                let mut changed = false;
                // Row 1: Blend Mode + Opacity
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("layer_blend_mode")
                        .width(128.0)
                        .selected_text(format!("{:?}", layer.blend_mode))
                        .show_ui(ui, |ui| {
                            for bm in BlendMode::ALL {
                                if ui
                                    .selectable_value(&mut layer.blend_mode, bm, format!("{bm:?}"))
                                    .changed()
                                {
                                    changed = true;
                                }
                            }
                        });
                    let mut op_pct = (layer.opacity * 100.0).round();
                    ui.label(egui::RichText::new("Opacity:").size(11.0));
                    if ui
                        .add(
                            egui::DragValue::new(&mut op_pct)
                                .range(0.0..=100.0)
                                .suffix("%"),
                        )
                        .changed()
                    {
                        layer.opacity = (op_pct / 100.0).clamp(0.0, 1.0);
                        changed = true;
                    }
                });

                // Row 2: 5 Photoshop Lock Vector Icons + Fill % (exact Photato layout!)
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Lock:").size(10.5).weak());
                    let lock_states = [
                        (
                            layer.locks.lock_transparent_pixels,
                            "Lock Transparent Pixels",
                        ),
                        (layer.locks.lock_image_pixels, "Lock Image Pixels"),
                        (layer.locks.lock_position, "Lock Position"),
                        (false, "Prevent Auto-Nesting"),
                        (layer.locks.lock_all, "Lock All"),
                    ];
                    for (li, (is_on, tip)) in lock_states.into_iter().enumerate() {
                        let (r, resp) =
                            ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
                        if is_on {
                            ui.painter().rect_filled(r, 2.0, StudioTheme::SELECTED);
                        }
                        draw_lock_icon(ui.painter(), r, li, is_on);
                        if resp.on_hover_text(tip).clicked() {
                            match li {
                                0 => {
                                    layer.locks.lock_transparent_pixels =
                                        !layer.locks.lock_transparent_pixels
                                }
                                1 => layer.locks.lock_image_pixels = !layer.locks.lock_image_pixels,
                                2 => layer.locks.lock_position = !layer.locks.lock_position,
                                4 => layer.locks.lock_all = !layer.locks.lock_all,
                                _ => {}
                            }
                            changed = true;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut fill_pct = (layer.blending.fill_opacity * 100.0).round();
                        if ui
                            .add(
                                egui::DragValue::new(&mut fill_pct)
                                    .range(0.0..=100.0)
                                    .suffix("%"),
                            )
                            .changed()
                        {
                            layer.blending.fill_opacity = (fill_pct / 100.0).clamp(0.0, 1.0);
                            changed = true;
                        }
                        ui.label(egui::RichText::new("Fill:").size(11.0));
                    });
                });

                if changed {
                    tab.doc.revision += 1;
                    tab.dirty = true;
                }
            }
        }

        ui.separator();

        // Layer stack with live 36×24 checkerboard thumbnails + mask thumbnails,
        // Shift/Cmd multi-select, in-place inline rename, right-click contextual menu, & trash can!
        let mut toggle_vis: Option<LayerId> = None;
        let mut toggle_group_expand: Option<LayerId> = None;
        let mut toggle_sf: Option<(LayerId, usize)> = None;
        // (layer_id, edit_mask, shift, cmd_or_ctrl)
        let mut select_req: Option<(LayerId, bool, bool, bool)> = None;
        let mut start_inline_rename: Option<(LayerId, String)> = None;
        let mut commit_inline_rename: Option<(LayerId, String)> = None;
        let mut cancel_inline_rename = false;
        let mut ctx_delete: Option<LayerId> = None;
        let mut ctx_duplicate: Option<LayerId> = None;
        let mut ctx_group_selected = false;
        let mut ctx_convert_so: Option<LayerId> = None;
        let mut ctx_rasterize: Option<LayerId> = None;
        let mut ctx_merge_down = false;
        let mut ctx_merge_visible = false;
        let mut ctx_flatten = false;
        let mut footer_delete_selected = false;
        let mut drag_delete_target: Option<LayerId> = None;
        let mut drag_duplicate_target: Option<LayerId> = None;
        let mut drag_reorder_target: Option<(LayerId, LayerId, bool)> = None;
        let mut row_rects: Vec<(LayerId, egui::Rect)> = Vec::new();
        let pointer_pos = ui.input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos()));
        let pointer_released = ui.input(|i| i.pointer.any_released());
        let pointer_down = ui.input(|i| i.pointer.primary_down());

        let filter_kind = app.vis.layer_filter_kind;
        let search = app.vis.layer_search.to_ascii_lowercase();
        let (mod_shift, mod_cmd) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));

        // Collect collapsed group IDs so their children fold cleanly in the Layers tree.
        let collapsed_groups: std::collections::HashSet<LayerId> = tab
            .doc
            .layers
            .iter()
            .filter(|l| matches!(l.content, LayerContent::Group { .. }) && !l.group_expanded)
            .map(|l| l.id)
            .collect();

        // Pre-compute visual displayed order for contiguous Shift-click range selection.
        let displayed_order: Vec<LayerId> = tab
            .doc
            .layers
            .iter()
            .rev()
            .filter(|layer| {
                if let Some(pid) = layer.parent_id {
                    if collapsed_groups.contains(&pid) {
                        return false;
                    }
                }
                let kind_ok = match filter_kind {
                    LayerFilterKind::All => true,
                    LayerFilterKind::Pixel => matches!(
                        layer.content,
                        LayerContent::Raster(_) | LayerContent::PagedRaster(_)
                    ),
                    LayerFilterKind::Adjustment => {
                        matches!(layer.content, LayerContent::Adjustment(_))
                    }
                    LayerFilterKind::Fill => matches!(
                        layer.content,
                        LayerContent::SolidFill(_) | LayerContent::GradientFill(_)
                    ),
                    LayerFilterKind::Group => matches!(layer.content, LayerContent::Group { .. }),
                };
                kind_ok && (search.is_empty() || layer.name.to_ascii_lowercase().contains(&search))
            })
            .map(|l| l.id)
            .collect();

        let inline_rename_id = tab.inline_rename_layer.as_ref().map(|(id, _, _)| *id);

        for &layer_id in &displayed_order {
            let Some(layer) = tab.doc.layers.iter().find(|l| l.id == layer_id) else {
                continue;
            };
            let is_active = Some(layer.id) == active_id;
            let is_selected = is_active || tab.selected_layer_ids.contains(&layer.id);
            let row_fill = if is_selected {
                StudioTheme::SELECTED
            } else {
                egui::Color32::TRANSPARENT
            };
            let layer_name_owned = layer.name.clone();
            let layer_visible = layer.visible;
            let layer_parent = layer.parent_id;
            let layer_is_group = matches!(layer.content, LayerContent::Group { .. });
            let layer_group_expanded = layer.group_expanded;
            let layer_clipped = layer.clipped;
            let layer_has_vmask = layer.vector_mask_data.is_some();
            let layer_has_fx = layer.styles.as_ref().is_some_and(|s| s.has_any_enabled());
            let layer_locked =
                layer.locks.lock_all || layer.locks.lock_image_pixels || layer.locks.lock_position;
            let layer_can_rasterize = !matches!(
                layer.content,
                LayerContent::Raster(_) | LayerContent::PagedRaster(_) | LayerContent::Group { .. }
            );
            let badge_str = match &layer.content {
                LayerContent::Group { .. } => "[Grp]",
                LayerContent::Adjustment(_) => "[Adj]",
                LayerContent::GradientFill(_) => "[Grad]",
                LayerContent::SolidFill(_) => "[Fill]",
                LayerContent::Text(_) => "[T]",
                LayerContent::VectorShape(_) => "[Vec]",
                LayerContent::SmartObject(so) => {
                    if so.is_linked() {
                        "[SO🔗]"
                    } else {
                        "[SO]"
                    }
                }
                _ => "[Lyr]",
            };
            let smart_filters_snapshot: Vec<(usize, String, bool)> =
                if let LayerContent::SmartObject(so) = &layer.content {
                    so.smart_filters
                        .iter()
                        .enumerate()
                        .map(|(i, sf)| (i, sf.name.clone(), sf.enabled && so.smart_filters_enabled))
                        .collect()
                } else {
                    Vec::new()
                };
            let thumb_id = tab.layer_thumbs.get(&layer_id).map(|t| t.id());
            let mthumb_id = tab.mask_thumbs.get(&layer_id).map(|t| t.id());

            let frame_resp = egui::Frame::NONE
                .fill(row_fill)
                .corner_radius(3.0)
                .inner_margin(egui::Margin::symmetric(3, 2))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let eye = if layer_visible { "👁" } else { "·" };
                        if ui.small_button(eye).clicked() {
                            toggle_vis = Some(layer_id);
                        }
                        if layer_parent.is_some() {
                            ui.add_space(12.0);
                        }
                        if layer_is_group {
                            let arrow = if layer_group_expanded { "▾" } else { "▸" };
                            if ui.small_button(arrow).clicked() {
                                toggle_group_expand = Some(layer_id);
                            }
                        }
                        if layer_clipped {
                            ui.label("↳");
                        }
                        // Live rendered 36×24 thumbnail over checkerboard (click to select, drag to reorder/trash!)
                        if let Some(tid) = thumb_id {
                            let img_resp = ui.add(
                                egui::Image::new(egui::load::SizedTexture::new(
                                    tid,
                                    egui::vec2(36.0, 24.0),
                                ))
                                .sense(egui::Sense::click_and_drag()),
                            );
                            if img_resp.drag_started() && inline_rename_id != Some(layer_id) {
                                app.dragging_layer = Some(layer_id);
                            } else if img_resp.clicked() {
                                select_req = Some((layer_id, false, mod_shift, mod_cmd));
                            }
                        } else {
                            let bresp = ui.add(
                                egui::Button::new(badge_str)
                                    .small()
                                    .sense(egui::Sense::click_and_drag()),
                            );
                            if bresp.drag_started() && inline_rename_id != Some(layer_id) {
                                app.dragging_layer = Some(layer_id);
                            } else if bresp.clicked() {
                                select_req = Some((layer_id, false, mod_shift, mod_cmd));
                            }
                        }
                        // Optional live Mask thumbnail (click to edit mask directly!)
                        if let Some(mtid) = mthumb_id {
                            let mresp = ui.add(
                                egui::Image::new(egui::load::SizedTexture::new(
                                    mtid,
                                    egui::vec2(30.0, 24.0),
                                ))
                                .sense(egui::Sense::click()),
                            );
                            if is_active && tab.editing_mask {
                                ui.painter().rect_stroke(
                                    mresp.rect,
                                    1.0,
                                    egui::Stroke::new(1.5_f32, StudioTheme::ACCENT),
                                    egui::StrokeKind::Outside,
                                );
                            }
                            if mresp.on_hover_text("Click to target Layer Mask").clicked() {
                                select_req = Some((layer_id, true, false, false));
                            }
                        }
                        if layer_has_vmask {
                            ui.label(egui::RichText::new("[VM]").size(9.5).weak());
                        }

                        // In-place inline layer rename when double-clicked directly on the layer name!
                        if inline_rename_id == Some(layer_id) {
                            if let Some((_, ref mut draft_text, ref mut needs_focus)) =
                                tab.inline_rename_layer
                            {
                                let te_id =
                                    ui.make_persistent_id(("inline_layer_rename", layer_id.0));
                                let avail_w = ui.available_width().max(80.0);
                                let out = egui::TextEdit::singleline(draft_text)
                                    .id(te_id)
                                    .desired_width(avail_w)
                                    .show(ui);
                                if *needs_focus {
                                    out.response.request_focus();
                                    let mut state = out.state;
                                    state.cursor.set_char_range(Some(
                                        egui::text::CCursorRange::two(
                                            egui::text::CCursor::new(0),
                                            egui::text::CCursor::new(draft_text.chars().count()),
                                        ),
                                    ));
                                    state.store(ui.ctx(), te_id);
                                    *needs_focus = false;
                                }
                                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                                let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                                if esc {
                                    cancel_inline_rename = true;
                                } else if enter || out.response.lost_focus() {
                                    commit_inline_rename = Some((layer_id, draft_text.clone()));
                                }
                            }
                        } else {
                            // Full remaining-width interactive label area (NO overlapping widget on top!)
                            // Supports: single-click select, Shift/Cmd multi-select, double-click inline rename,
                            // drag-to-trash / drag-to-duplicate / drag-to-reorder, and right-click context menu.
                            let right_icons_w = (if layer_has_fx { 18.0 } else { 0.0 })
                                + (if layer_locked { 18.0 } else { 0.0 });
                            let label_w = (ui.available_width() - right_icons_w).max(48.0);
                            let (lrect, lresp) = ui.allocate_exact_size(
                                egui::vec2(label_w, 24.0),
                                egui::Sense::click_and_drag(),
                            );
                            let name_color = if is_selected {
                                egui::Color32::WHITE
                            } else {
                                ui.visuals().text_color()
                            };
                            ui.painter().with_clip_rect(lrect).text(
                                egui::pos2(lrect.min.x + 2.0, lrect.center().y),
                                egui::Align2::LEFT_CENTER,
                                &layer_name_owned,
                                egui::FontId::proportional(11.5),
                                name_color,
                            );
                            if lresp.drag_started() {
                                app.dragging_layer = Some(layer_id);
                            } else if lresp.double_clicked() {
                                start_inline_rename = Some((layer_id, layer_name_owned.clone()));
                                select_req = Some((layer_id, false, false, false));
                            } else if lresp.clicked() {
                                select_req = Some((layer_id, false, mod_shift, mod_cmd));
                            }
                            lresp.context_menu(|ui| {
                                if ui.button("Rename Layer").clicked() {
                                    start_inline_rename =
                                        Some((layer_id, layer_name_owned.clone()));
                                    select_req = Some((layer_id, false, false, false));
                                    ui.close_menu();
                                }
                                if ui.button("Duplicate Layer").clicked() {
                                    ctx_duplicate = Some(layer_id);
                                    ui.close_menu();
                                }
                                if ui.button("Delete Layer").clicked() {
                                    ctx_delete = Some(layer_id);
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button("Group from Layers").clicked() {
                                    ctx_group_selected = true;
                                    ui.close_menu();
                                }
                                if ui.button("Convert to Smart Object").clicked() {
                                    ctx_convert_so = Some(layer_id);
                                    ui.close_menu();
                                }
                                if layer_can_rasterize && ui.button("Rasterize Layer").clicked() {
                                    ctx_rasterize = Some(layer_id);
                                    ui.close_menu();
                                }
                                if ui.button("Blending Options / Layer Style…").clicked() {
                                    select_req = Some((layer_id, false, false, false));
                                    open_fx = true;
                                    ui.close_menu();
                                }
                                if ui.button("Add Layer Mask").clicked() {
                                    select_req = Some((layer_id, false, false, false));
                                    add_mask = true;
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button("Merge Down").clicked() {
                                    ctx_merge_down = true;
                                    ui.close_menu();
                                }
                                if ui.button("Merge Visible").clicked() {
                                    ctx_merge_visible = true;
                                    ui.close_menu();
                                }
                                if ui.button("Flatten Image").clicked() {
                                    ctx_flatten = true;
                                    ui.close_menu();
                                }
                            });
                        }

                        if layer_has_fx {
                            ui.label(egui::RichText::new("fx").size(10.0).strong());
                        }
                        if layer_locked {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(egui::RichText::new("🔒").size(10.0).weak());
                                },
                            );
                        }
                    });
                });

            row_rects.push((layer_id, frame_resp.response.rect));

            // Collapsible Smart Filter sub-rows directly beneath Smart Object layers!
            for (sf_idx, sf_name, sf_on) in smart_filters_snapshot {
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    let sf_eye = if sf_on { "👁" } else { "·" };
                    if ui.small_button(sf_eye).clicked() {
                        toggle_sf = Some((layer_id, sf_idx));
                    }
                    ui.label(
                        egui::RichText::new(format!("↳ Smart Filter: {sf_name}"))
                            .size(10.5)
                            .weak(),
                    );
                });
            }
        }

        if cancel_inline_rename {
            tab.inline_rename_layer = None;
        } else if let Some((rid, raw_name)) = commit_inline_rename {
            tab.inline_rename_layer = None;
            let trimmed = raw_name.trim().to_string();
            if !trimmed.is_empty() {
                if let Some(l) = tab.doc.layer_mut(rid) {
                    if l.name != trimmed {
                        l.name = trimmed;
                        tab.commit_state("Rename Layer");
                    }
                }
            }
        }
        if let Some((rid, cur)) = start_inline_rename {
            tab.inline_rename_layer = Some((rid, cur, true));
        }

        if let Some(lid) = toggle_vis {
            if let Some(l) = tab.doc.layer_mut(lid) {
                l.visible = !l.visible;
            }
            tab.commit_state("Toggle Visibility");
        }
        if let Some(gid) = toggle_group_expand {
            if let Some(l) = tab.doc.layer_mut(gid) {
                l.group_expanded = !l.group_expanded;
            }
        }
        if let Some((lid, sf_idx)) = toggle_sf {
            if let Some(l) = tab.doc.layer_mut(lid) {
                if let LayerContent::SmartObject(so) = &mut l.content {
                    if let Some(sf) = so.smart_filters.get_mut(sf_idx) {
                        sf.enabled = !sf.enabled;
                    }
                }
            }
            tab.commit_state("Toggle Smart Filter");
        }
        if let Some((lid, edit_mask, shift, cmd)) = select_req {
            if shift {
                tab.select_layer_range(lid, &displayed_order);
            } else if cmd {
                tab.toggle_layer_in_selection(lid);
            } else {
                tab.select_single_layer(lid, edit_mask);
            }
        }

        ui.separator();
        // Pinned Photato Layers Footer Action Bar (supports drag-layer-to-trash & drag-layer-to-+)
        let mut new_layer_rect = egui::Rect::NOTHING;
        let mut trash_rect = egui::Rect::NOTHING;
        ui.horizontal(|ui| {
            if ui
                .small_button("fx")
                .on_hover_text("Add Layer Style / Blending Options")
                .clicked()
            {
                open_fx = true;
            }
            if ui
                .small_button("Mask")
                .on_hover_text("Add Layer Mask")
                .clicked()
            {
                add_mask = true;
            }
            ui.menu_button("Adj", |ui| {
                if ui.button("Solid Color Fill…").clicked() {
                    let col = app.fg_color;
                    let id = tab.doc.alloc_layer_id();
                    let layer = russet_core::Layer::with_id(
                        id,
                        "Color Fill",
                        LayerContent::SolidFill(Pixel::new(
                            col[0] as f32 / 255.0,
                            col[1] as f32 / 255.0,
                            col[2] as f32 / 255.0,
                            1.0,
                        )),
                    );
                    tab.doc.layers.push(layer);
                    tab.select_single_layer(id, false);
                    tab.commit_state("Solid Color Fill Layer");
                    ui.close_menu();
                }
                if ui.button("Gradient Fill…").clicked() {
                    let (fg, bg) = (app.fg_color, app.bg_color);
                    let id = tab.doc.alloc_layer_id();
                    let spec = russet_core::GradientFillSpec {
                        gradient: russet_core::GradientDefinition::two_color(
                            "Foreground to Background",
                            fg,
                            bg,
                        ),
                        ..Default::default()
                    };
                    let layer = russet_core::Layer::with_id(
                        id,
                        "Gradient Fill 1",
                        LayerContent::GradientFill(Box::new(spec)),
                    );
                    tab.doc.layers.push(layer);
                    tab.select_single_layer(id, false);
                    tab.commit_state("Gradient Fill Layer");
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Invert").clicked() {
                    let id = tab
                        .doc
                        .add_adjustment_layer("Invert 1", AdjustmentSpec::Invert, None);
                    tab.select_single_layer(id, false);
                    tab.commit_state("Invert Adj Layer");
                    ui.close_menu();
                }
                if ui.button("Brightness/Contrast").clicked() {
                    let id = tab.doc.add_adjustment_layer(
                        "Brightness/Contrast 1",
                        AdjustmentSpec::BrightnessContrast {
                            brightness: 15.0,
                            contrast: 15.0,
                            legacy: false,
                        },
                        None,
                    );
                    tab.select_single_layer(id, false);
                    tab.commit_state("Brightness/Contrast Adj Layer");
                    ui.close_menu();
                }
                if ui.button("Vibrance").clicked() {
                    let id = tab.doc.add_adjustment_layer(
                        "Vibrance 1",
                        AdjustmentSpec::Vibrance {
                            vibrance: 35.0,
                            saturation: 10.0,
                        },
                        None,
                    );
                    tab.select_single_layer(id, false);
                    tab.commit_state("Vibrance Adj Layer");
                    ui.close_menu();
                }
                if ui.button("Black & White").clicked() {
                    let d = BlackWhiteWeights::default();
                    let id = tab.doc.add_adjustment_layer(
                        "Black & White 1",
                        AdjustmentSpec::BlackWhite {
                            red: d.red,
                            yellow: d.yellow,
                            green: d.green,
                            cyan: d.cyan,
                            blue: d.blue,
                            magenta: d.magenta,
                        },
                        None,
                    );
                    tab.select_single_layer(id, false);
                    tab.commit_state("B&W Adj Layer");
                    ui.close_menu();
                }
            });
            if ui
                .small_button("Grp")
                .on_hover_text("New Group (Shift-click groups selected layers)")
                .clicked()
            {
                if ui.input(|i| i.modifiers.shift) || tab.selected_layer_ids.len() > 1 {
                    ctx_group_selected = true;
                } else {
                    let idx = tab.doc.layers.len() + 1;
                    let id = tab.doc.add_group(format!("Group {idx}"), true, None);
                    tab.select_single_layer(id, false);
                    tab.commit_state("New Group");
                }
            }
            let plus_resp = ui
                .small_button("+")
                .on_hover_text("New Layer (or drag a layer here to duplicate)");
            new_layer_rect = plus_resp.rect;
            if let (Some(_), Some(pos)) = (app.dragging_layer, pointer_pos) {
                if new_layer_rect.expand(4.0).contains(pos) {
                    ui.painter().rect_stroke(
                        new_layer_rect.expand(2.0),
                        3.0,
                        egui::Stroke::new(2.0_f32, StudioTheme::ACCENT),
                        egui::StrokeKind::Outside,
                    );
                }
            }
            if plus_resp.clicked() {
                let s = Surface::new_with_depth(
                    tab.doc.width,
                    tab.doc.height,
                    tab.doc.depth,
                    tab.doc.color_encoding,
                );
                let idx = tab.doc.layers.len() + 1;
                let id = tab.doc.add_raster_layer(format!("Layer {idx}"), s, None);
                tab.select_single_layer(id, false);
                tab.commit_state("New Layer");
            }
            if ui
                .small_button("Dup")
                .on_hover_text("Duplicate Selected Layer(s)")
                .clicked()
            {
                let targets = tab.effective_selected_layer_ids();
                tab.duplicate_layers_list(&targets);
            }
            // Right-aligned Photoshop Trash Can icon button (click OR drag layer here to delete!)
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can_del = !tab.effective_selected_layer_ids().is_empty();
                let (trect, tresp) =
                    ui.allocate_exact_size(egui::vec2(22.0, 20.0), egui::Sense::click());
                trash_rect = trect;
                let drag_hover_trash = app.dragging_layer.is_some()
                    && pointer_pos.is_some_and(|p| trect.expand(6.0).contains(p));
                if drag_hover_trash {
                    ui.painter().rect_filled(
                        trect.expand(2.0),
                        3.0,
                        egui::Color32::from_rgb(200, 52, 52),
                    );
                } else if tresp.hovered() && can_del {
                    ui.painter().rect_filled(trect, 3.0, StudioTheme::SELECTED);
                }
                draw_trash_icon(ui.painter(), trect, can_del || drag_hover_trash);
                let tip = if tab.selected_layer_ids.len() > 1 {
                    format!(
                        "Delete {} Selected Layers (or drag layer here)",
                        tab.selected_layer_ids.len()
                    )
                } else {
                    "Delete Layer (or drag layer here)".into()
                };
                if tresp.on_hover_text(tip).clicked() && can_del {
                    footer_delete_selected = true;
                }
            });
        });

        // Visual feedback and drop resolution for Photoshop-style layer drag-and-drop
        if let Some(drag_id) = app.dragging_layer {
            if let Some(pos) = pointer_pos {
                // Draw horizontal blue drop-insertion line if hovering another layer row
                let mut hovered_reorder: Option<(LayerId, bool)> = None;
                for &(row_id, rect) in &row_rects {
                    if row_id != drag_id && rect.contains(pos) {
                        let place_above = pos.y < rect.center().y;
                        let line_y = if place_above { rect.min.y } else { rect.max.y };
                        ui.painter().line_segment(
                            [
                                egui::pos2(rect.min.x, line_y),
                                egui::pos2(rect.max.x, line_y),
                            ],
                            egui::Stroke::new(2.0_f32, StudioTheme::ACCENT),
                        );
                        hovered_reorder = Some((row_id, place_above));
                        break;
                    }
                }
                // Draw floating ghost pill near cursor so the user sees what is being dragged
                let drag_label = if tab.selected_layer_ids.contains(&drag_id)
                    && tab.selected_layer_ids.len() > 1
                {
                    format!("{} layers", tab.selected_layer_ids.len())
                } else {
                    tab.doc
                        .layer(drag_id)
                        .map(|l| l.name.clone())
                        .unwrap_or_else(|| "Layer".into())
                };
                let pill_text = if trash_rect.expand(6.0).contains(pos) {
                    format!("Delete: {drag_label}")
                } else if new_layer_rect.expand(4.0).contains(pos) {
                    format!("Duplicate: {drag_label}")
                } else {
                    drag_label
                };
                let pill_bg = if trash_rect.expand(6.0).contains(pos) {
                    egui::Color32::from_rgba_unmultiplied(195, 45, 45, 230)
                } else {
                    egui::Color32::from_rgba_unmultiplied(45, 48, 56, 225)
                };
                let overlay = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::new("russet_layer_drag_ghost"),
                ));
                let galley = overlay.layout_no_wrap(
                    pill_text,
                    egui::FontId::proportional(11.0),
                    egui::Color32::WHITE,
                );
                let pill_rect = egui::Rect::from_min_size(
                    pos + egui::vec2(12.0, -10.0),
                    galley.size() + egui::vec2(14.0, 8.0),
                );
                overlay.rect_filled(pill_rect, 4.0, pill_bg);
                overlay.rect_stroke(
                    pill_rect,
                    4.0,
                    egui::Stroke::new(1.0_f32, StudioTheme::ACCENT),
                    egui::StrokeKind::Outside,
                );
                overlay.galley(
                    pill_rect.min + egui::vec2(7.0, 4.0),
                    galley,
                    egui::Color32::WHITE,
                );

                if pointer_released {
                    if trash_rect.expand(6.0).contains(pos) {
                        drag_delete_target = Some(drag_id);
                    } else if new_layer_rect.expand(4.0).contains(pos) {
                        drag_duplicate_target = Some(drag_id);
                    } else if let Some((target_id, place_above)) = hovered_reorder {
                        drag_reorder_target = Some((drag_id, target_id, place_above));
                    }
                    app.dragging_layer = None;
                } else if !pointer_down {
                    app.dragging_layer = None;
                }
            } else if pointer_released || !pointer_down {
                app.dragging_layer = None;
            }
        }

        // Apply batch/contextual layer mutations that don't need outer `app` borrow
        if ctx_group_selected {
            let targets = tab.effective_selected_layer_ids();
            let idx = tab.doc.layers.len() + 1;
            let gid = tab.doc.add_group(format!("Group {idx}"), true, None);
            for tid in targets {
                if tid != gid {
                    if let Some(l) = tab.doc.layer_mut(tid) {
                        l.parent_id = Some(gid);
                    }
                }
            }
            tab.select_single_layer(gid, false);
            tab.commit_state("Group from Layers");
        }
        if let Some(did) = ctx_duplicate {
            if let Some(mut c) = tab.doc.layer(did).cloned() {
                c.id = tab.doc.alloc_layer_id();
                c.name = format!("{} copy", c.name);
                c.is_background = false;
                let nid = c.id;
                tab.doc.layers.push(c);
                tab.select_single_layer(nid, false);
                tab.commit_state("Duplicate Layer");
            }
        }
        if let Some(rid) = ctx_rasterize {
            let (dw, dh, dd, de) = (
                tab.doc.width,
                tab.doc.height,
                tab.doc.depth,
                tab.doc.color_encoding,
            );
            if let Some(l) = tab.doc.layer_mut(rid) {
                let surf = match &l.content {
                    LayerContent::GradientFill(spec) => {
                        Some(russet_imaging::render_gradient_fill(spec, dw, dh, dd, de))
                    }
                    LayerContent::SolidFill(px) => Some(Surface::filled_pixel(dw, dh, dd, de, *px)),
                    LayerContent::Text(td) => {
                        Some(russet_imaging::render_text_layer(td, dw, dh, dd, de))
                    }
                    LayerContent::VectorShape(vs) => {
                        Some(russet_imaging::render_vector_shape(vs, dw, dh, dd, de))
                    }
                    LayerContent::SmartObject(so) => {
                        so.raster_cache.as_ref().map(|arc| (**arc).clone())
                    }
                    _ => None,
                };
                if let Some(s) = surf {
                    l.content = LayerContent::Raster(Arc::new(s));
                    tab.commit_state("Rasterize Layer");
                }
            }
        }
        if let Some(del_target) = drag_delete_target.or(ctx_delete) {
            let targets: std::collections::HashSet<LayerId> =
                if tab.selected_layer_ids.contains(&del_target) && tab.selected_layer_ids.len() > 1
                {
                    tab.selected_layer_ids.clone()
                } else {
                    std::iter::once(del_target).collect()
                };
            tab.delete_layers_set(&targets);
        } else if footer_delete_selected {
            let targets: std::collections::HashSet<LayerId> =
                tab.effective_selected_layer_ids().into_iter().collect();
            tab.delete_layers_set(&targets);
        } else if let Some(dup_target) = drag_duplicate_target {
            let targets = if tab.selected_layer_ids.contains(&dup_target)
                && tab.selected_layer_ids.len() > 1
            {
                tab.effective_selected_layer_ids()
            } else {
                vec![dup_target]
            };
            tab.duplicate_layers_list(&targets);
        } else if let Some((src_id, tgt_id, place_above)) = drag_reorder_target {
            tab.reorder_layer_relative(src_id, tgt_id, place_above);
        }
        if let Some(so_id) = ctx_convert_so {
            tab.select_single_layer(so_id, false);
            do_convert_so = true;
        }
        do_merge_down = ctx_merge_down;
        do_merge_visible = ctx_merge_visible;
        do_flatten = ctx_flatten;
    }

    if do_convert_so {
        app.convert_active_to_smart_object();
    }
    if do_merge_down {
        app.merge_down_active();
    }
    if do_merge_visible {
        app.merge_visible_active();
    }
    if do_flatten {
        app.flatten_active_document();
    }
    if add_mask {
        app.add_layer_mask(false, false);
    }
    if open_fx {
        app.open_layer_style_dialog(false);
    }
}

fn ui_channels_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
        let rows = [
            (ChannelViewMode::Rgb, "RGB (Composite)", 0usize),
            (ChannelViewMode::Red, "Red", 1),
            (ChannelViewMode::Green, "Green", 2),
            (ChannelViewMode::Blue, "Blue", 3),
        ];
        for (mode, label, ti) in rows {
            let active = tab.channel_view == mode;
            ui.horizontal(|ui| {
                let eye = if active || tab.channel_view == ChannelViewMode::Rgb {
                    "👁"
                } else {
                    "·"
                };
                ui.label(eye);
                if let Some(thumbs) = &tab.channel_thumbs {
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(
                        thumbs[ti].id(),
                        egui::vec2(36.0, 24.0),
                    )));
                }
                if ui.selectable_label(active, label).clicked() {
                    tab.channel_view = mode;
                }
            });
        }
        for alpha in &tab.doc.alpha_channels {
            ui.horizontal(|ui| {
                ui.label("👁");
                ui.label(format!("Alpha: {}", alpha.name));
            });
        }
    }
}

fn ui_paths_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    let mut make_sel_pts = None;
    let mut fill_pts = None;
    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
        if tab.paths.is_empty() {
            ui.label(
                egui::RichText::new("No paths yet. Use Pen Tool (P) or click + New Path.")
                    .size(10.5)
                    .weak(),
            );
        }
        for (i, path) in tab.paths.iter().enumerate() {
            let active = tab.active_path == Some(i);
            let tag = if path.closed { "closed" } else { "open" };
            let lbl = format!("{} ({} pts, {tag})", path.name, path.points.len());
            if ui.selectable_label(active, lbl).clicked() {
                tab.active_path = Some(i);
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.small_button("+ Path").clicked() {
                let n = tab.paths.len() + 1;
                tab.paths.push(VectorPath {
                    name: format!("Work Path {n}"),
                    points: Vec::new(),
                    closed: false,
                });
                tab.active_path = Some(tab.paths.len() - 1);
            }
            if ui.small_button("Selection").clicked() {
                if let Some(pi) = tab.active_path {
                    if let Some(p) = tab.paths.get(pi) {
                        if p.points.len() >= 3 {
                            make_sel_pts = Some((tab.doc.width, tab.doc.height, p.points.clone()));
                        }
                    }
                }
            }
            if ui.small_button("Fill").clicked() {
                if let Some(pi) = tab.active_path {
                    if let Some(p) = tab.paths.get(pi) {
                        if p.points.len() >= 3 {
                            fill_pts = Some(p.points.clone());
                        }
                    }
                }
            }
            if ui.small_button("Del").clicked() {
                if let Some(pi) = tab.active_path.take() {
                    if pi < tab.paths.len() {
                        tab.paths.remove(pi);
                    }
                }
            }
        });
    }
    if let Some((w, h, pts)) = make_sel_pts {
        let mask = rasterize_polygon_mask(w, h, &pts);
        if let Some(tab) = app.active_tab_mut() {
            tab.doc.selection = Some(Arc::new(mask));
            app.status_message = "Converted Path to Selection".into();
        }
    }
    if let Some(pts) = fill_pts {
        let fg = app.fg_color;
        app.apply_active_layer_op("Fill Path", move |_, s| {
            if s.depth() == PixelDepth::U8 {
                let mask = rasterize_polygon_mask(s.width(), s.height(), &pts);
                for (idx, &cov) in mask.coverage.iter().enumerate() {
                    if cov > 0 {
                        let p = idx * 4;
                        let b = s.bytes_mut();
                        b[p] = fg[0];
                        b[p + 1] = fg[1];
                        b[p + 2] = fg[2];
                        b[p + 3] = 255;
                    }
                }
            }
        });
    }
}

/// Scanline even-odd polygon rasterizer for Paths, Lasso, and Vector Shapes.
pub fn rasterize_polygon_mask(w: u32, h: u32, pts: &[(f32, f32)]) -> SelectionMask {
    let mut cov = vec![0u8; (w as usize) * (h as usize)];
    if pts.len() < 3 {
        return SelectionMask {
            width: w,
            height: h,
            coverage: cov,
        };
    }
    let min_y = pts
        .iter()
        .map(|p| p.1)
        .fold(f32::INFINITY, f32::min)
        .floor()
        .max(0.0) as u32;
    let max_y = pts
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .min(h as f32) as u32;
    let mut nodes = Vec::with_capacity(pts.len());
    for y in min_y..max_y {
        let fy = y as f32 + 0.5;
        nodes.clear();
        let mut j = pts.len() - 1;
        for i in 0..pts.len() {
            let (xi, yi) = pts[i];
            let (xj, yj) = pts[j];
            if (yi < fy && yj >= fy) || (yj < fy && yi >= fy) {
                nodes.push(xi + (fy - yi) / (yj - yi) * (xj - xi));
            }
            j = i;
        }
        nodes.sort_by(|a, b| a.total_cmp(b));
        let row = (y as usize) * (w as usize);
        for pair in nodes.chunks_exact(2) {
            let x0 = pair[0].ceil().max(0.0) as u32;
            let x1 = pair[1].floor().min(w.saturating_sub(1) as f32) as u32;
            if x0 <= x1 {
                for x in x0..=x1 {
                    cov[row + x as usize] = 255;
                }
            }
        }
    }
    SelectionMask {
        width: w,
        height: h,
        coverage: cov,
    }
}

fn ui_history_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        if ui.small_button("Undo").clicked() {
            app.undo();
        }
        if ui.small_button("Redo").clicked() {
            app.redo();
        }
        if ui.small_button("Snapshot").clicked() {
            if let Some(tab) = app.active_tab_mut() {
                let n = tab.history.snapshots().len() + 1;
                tab.history.create_snapshot(format!("Snapshot {n}"));
                app.status_message = format!("Saved Snapshot {n}");
            }
        }
    });
    ui.separator();
    let mut jump_target = None;
    let mut snap_target = None;
    if let Some(tab) = app.tabs.get(app.active_tab) {
        if !tab.history.snapshots().is_empty() {
            ui.label(egui::RichText::new("Snapshots").size(10.0).weak());
            for (si, snap) in tab.history.snapshots().iter().enumerate() {
                if ui
                    .selectable_label(false, format!("📷 {}", snap.name))
                    .clicked()
                {
                    snap_target = Some(si);
                }
            }
            ui.separator();
        }
        let cur = tab.history.cursor();
        for (idx, entry) in tab.history.entries().iter().enumerate() {
            let text = if idx > cur {
                egui::RichText::new(&entry.label).weak()
            } else {
                egui::RichText::new(&entry.label)
            };
            if ui.selectable_label(idx == cur, text).clicked() {
                jump_target = Some(idx);
            }
        }
    }
    if let Some(si) = snap_target {
        if let Some(tab) = app.active_tab_mut() {
            if let Some(s) = tab.history.snapshots().get(si).cloned() {
                tab.doc = s.document;
                tab.commit_state(format!("Restore {}", s.name));
            }
        }
    }
    if let Some(idx) = jump_target {
        if let Some(tab) = app.active_tab_mut() {
            if let Some(doc) = tab.history.jump_to(idx) {
                tab.doc = doc.clone();
            }
        }
    }
}

fn ui_actions_panel(app: &mut RussetApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let rec_lbl = if app.actions.recording {
            "⏹ Stop"
        } else {
            "● Rec"
        };
        if ui.small_button(rec_lbl).clicked() {
            app.actions.recording = !app.actions.recording;
            if !app.actions.recording && !app.actions.recorded.is_empty() {
                let name = if app.actions.current_name.trim().is_empty() {
                    format!("Action {}", app.actions.saved.len() + 1)
                } else {
                    app.actions.current_name.clone()
                };
                let steps = std::mem::take(&mut app.actions.recorded);
                app.actions.saved.push((name, steps));
            }
        }
        ui.add(
            egui::TextEdit::singleline(&mut app.actions.current_name)
                .desired_width(140.0)
                .hint_text("Action name"),
        );
    });
    ui.separator();
    let mut play_idx = None;
    for (i, (name, steps)) in app.actions.saved.iter().enumerate() {
        ui.horizontal(|ui| {
            if ui.small_button("▶").clicked() {
                play_idx = Some(i);
            }
            ui.label(format!("{name} ({} steps)", steps.len()));
        });
    }
    if let Some(idx) = play_idx {
        let (name, steps) = app.actions.saved[idx].clone();
        let engine = app.engine.clone();
        let t0 = Instant::now();
        if let Some(tab) = app.tabs.get_mut(app.active_tab) {
            for req in &steps {
                let _ = execute_single_mutation(&mut tab.doc, req, &engine);
            }
            tab.commit_state(format!("Action: {name}"));
        }
        app.status_message = format!(
            "Played Action '{name}' ({:.1} ms)",
            t0.elapsed().as_secs_f64() * 1000.0
        );
    }
}

fn ui_brush_settings_drawer(app: &mut RussetApp, ui: &mut egui::Ui) {
    ui.add(egui::Slider::new(&mut app.brush.size, 1.0..=300.0).text("Size px"));
    ui.add(egui::Slider::new(&mut app.brush.hardness, 0.05..=1.0).text("Hardness"));
    ui.add(egui::Slider::new(&mut app.brush.spacing, 0.05..=1.0).text("Spacing"));
    ui.add(egui::Slider::new(&mut app.brush.scattering, 0.0..=1.0).text("Scatter"));
    ui.add(egui::Slider::new(&mut app.brush.opacity, 0.01..=1.0).text("Opacity"));
    ui.add(egui::Slider::new(&mut app.brush.flow, 0.01..=1.0).text("Flow"));
    ui.add(egui::Slider::new(&mut app.brush.smoothing, 0.0..=1.0).text("Smoothing"));
    ui.checkbox(&mut app.brush.airbrush, "Airbrush Build-up");
    ui.separator();
    ui.strong("Deep Brush Dynamics");
    let d = &mut app.brush.dynamics;
    ui.checkbox(&mut d.dual_brush_enabled, "Dual Brush");
    if d.dual_brush_enabled {
        ui.add(egui::Slider::new(&mut d.dual_size_ratio, 0.2..=1.5).text("Dual Ratio"));
    }
    ui.add(egui::Slider::new(&mut d.scatter_amount, 0.0..=4.0).text("Scatter Amt"));
    if d.scatter_amount > 0.01 {
        ui.add(egui::Slider::new(&mut d.scatter_count, 1..=12).text("Count"));
        ui.checkbox(&mut d.scatter_both_axes, "Both Axes");
    }
    ui.checkbox(&mut d.texture_enabled, "Texture Grain");
    if d.texture_enabled {
        ui.add(egui::Slider::new(&mut d.texture_depth, 0.0..=1.0).text("Tex Depth"));
    }
    ui.checkbox(&mut d.wet_edges, "Wet Edges");
    ui.checkbox(&mut d.mixer_enabled, "Mixer Brush Reservoir");
    if d.mixer_enabled {
        ui.add(egui::Slider::new(&mut d.mixer_wet, 0.0..=1.0).text("Wet"));
        ui.add(egui::Slider::new(&mut d.mixer_load, 0.0..=1.0).text("Load"));
        ui.add(egui::Slider::new(&mut d.mixer_mix, 0.0..=1.0).text("Mix"));
        ui.add(egui::Slider::new(&mut d.mixer_flow, 0.05..=1.0).text("Flow"));
    }
    ui.horizontal(|ui| {
        ui.label("Symmetry:");
        egui::ComboBox::from_id_salt("brush_symmetry_mode")
            .selected_text(d.symmetry.label())
            .show_ui(ui, |ui| {
                for m in [
                    russet_core::BrushSymmetryMode::Off,
                    russet_core::BrushSymmetryMode::Vertical,
                    russet_core::BrushSymmetryMode::Horizontal,
                    russet_core::BrushSymmetryMode::DualAxis,
                    russet_core::BrushSymmetryMode::Diagonal,
                    russet_core::BrushSymmetryMode::Radial(6),
                    russet_core::BrushSymmetryMode::Mandala(8),
                ] {
                    ui.selectable_value(&mut d.symmetry, m, m.label());
                }
            });
    });
    ui.separator();
    ui.strong("Brush Presets");
    for (pi, p) in BrushPreset::BUILTINS.iter().enumerate() {
        if ui
            .selectable_label(app.brush.active_preset == pi, p.name)
            .clicked()
        {
            app.brush.active_preset = pi;
            app.brush.size = p.size;
            app.brush.hardness = p.hardness;
            app.brush.opacity = p.opacity;
            app.brush.flow = p.flow;
            app.brush.spacing = p.spacing;
            app.brush.scattering = p.scattering;
        }
    }
}

fn ui_info_drawer(app: &RussetApp, ui: &mut egui::Ui) {
    if let Some((x, y, px)) = app.cursor_info {
        let [r, g, b, a] = px;
        let (c, m, yk, k) = {
            let rf = r as f32 / 255.0;
            let gf = g as f32 / 255.0;
            let bf = b as f32 / 255.0;
            let k = 1.0 - rf.max(gf).max(bf);
            let denom = (1.0 - k).max(1e-4);
            (
                ((1.0 - rf - k) / denom * 100.0).round() as u8,
                ((1.0 - gf - k) / denom * 100.0).round() as u8,
                ((1.0 - bf - k) / denom * 100.0).round() as u8,
                (k * 100.0).round() as u8,
            )
        };
        ui.strong("Cursor Readout");
        ui.label(format!("X: {x} px   Y: {y} px"));
        ui.label(format!("RGB: {r}, {g}, {b}  (A: {a})"));
        ui.label(format!("CMYK: {c}%, {m}%, {yk}%, {k}%"));
        ui.label(format!("Hex: #{r:02X}{g:02X}{b:02X}"));
    } else {
        ui.label(egui::RichText::new("Hover over canvas for live RGB / CMYK / XY readout").weak());
    }
    ui.separator();
    if let Some(tab) = app.tabs.get(app.active_tab) {
        let mb = tab.doc.estimated_byte_size() as f64 / (1024.0 * 1024.0);
        ui.strong("Document");
        ui.label(format!(
            "{} × {} px @ {:.0} ppi",
            tab.doc.width, tab.doc.height, tab.doc.dpi
        ));
        ui.label(format!(
            "Mode: {:?} / {:?}",
            tab.doc.color_mode, tab.doc.depth
        ));
        ui.label(format!(
            "Layers: {}  •  RAM: {mb:.1} MiB",
            tab.doc.layers.len()
        ));
    }
}

fn ui_character_drawer(app: &mut RussetApp, ui: &mut egui::Ui) {
    ui.label("Font Family:");
    egui::ComboBox::from_id_salt("char_font_family")
        .selected_text(&app.type_opts.font_family)
        .show_ui(ui, |ui| {
            for f in [
                "Helvetica Neue",
                "Georgia",
                "Avenir Next",
                "Menlo",
                "Courier New",
            ] {
                ui.selectable_value(&mut app.type_opts.font_family, f.to_string(), f);
            }
        });
    ui.add(egui::Slider::new(&mut app.type_opts.size_pt, 8.0..=240.0).text("Size pt"));
    ui.label("Text:");
    ui.text_edit_multiline(&mut app.type_opts.text);
    if ui.button("Add Type Layer").clicked() {
        let txt = app.type_opts.text.clone();
        let sz = app.type_opts.size_pt;
        app.add_text_layer(&txt, sz);
    }
}

fn ui_layer_comps_drawer(app: &mut RussetApp, ui: &mut egui::Ui) {
    if let Some(tab) = app.tabs.get_mut(app.active_tab) {
        if ui.button("+ New Layer Comp (Persisted)").clicked() {
            let n = tab.doc.layer_comps.len() + 1;
            tab.doc
                .capture_layer_comp(format!("Layer Comp {n}"), "", true, true, true);
            tab.commit_state(format!("Capture Layer Comp {n}"));
        }
        ui.separator();
        let mut apply_id = None;
        let mut del_id = None;
        for comp in &tab.doc.layer_comps {
            let is_act = tab.doc.active_layer_comp_id == Some(comp.id);
            ui.horizontal(|ui| {
                if ui
                    .small_button(if is_act { "●" } else { "Apply" })
                    .clicked()
                {
                    apply_id = Some(comp.id);
                }
                ui.label(&comp.name);
                if ui.small_button("×").clicked() {
                    del_id = Some(comp.id);
                }
            });
        }
        if let Some(cid) = apply_id {
            if tab.doc.apply_layer_comp(cid) {
                tab.commit_state("Apply Layer Comp");
            }
        }
        if let Some(cid) = del_id {
            tab.doc.layer_comps.retain(|c| c.id != cid);
            if tab.doc.active_layer_comp_id == Some(cid) {
                tab.doc.active_layer_comp_id = None;
            }
            tab.commit_state("Delete Layer Comp");
        }
    }
}

#[allow(dead_code)]
fn _pixel_guard(_: &Pixel) {}
