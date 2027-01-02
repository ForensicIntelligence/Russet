#![allow(unused_imports)]
//! UI-agnostic `RussetSession`: single source of truth for document tabs, layers, history,
//! all 65 Photoshop tools, complete Adobe modifier keys, 718 menu commands, live dialog
//! previews, and screen-space overlay geometry across macOS, Windows, and Linux shells.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use russet_core::{
    Artboard, BlendMode, ColorEncoding, Document, GradientDefinition, GradientStyleKind,
    HistoryStack, LayerContent, LayerId, Pixel, PixelDepth, SelectionMask, Surface,
};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{composite_document, paint_gradient_tool, GradientToolStroke};
use russet_io::{open_document, save_document};

use crate::canvas_gizmos::{FreeTransformState, LiquifyLiveState, PenPathState, TypeEditState};
use crate::dialog_spec::{apply_dialog_surface_op, ActiveDialogState, ControlValue, DialogKind};
use crate::interactive_studios::{
    ActionsPanelState, ChannelsPanelState, GradientEditorState, InteractiveCanvasKind,
};
use crate::new_doc::{NewDocCatalog, NewDocDraft, RecentFilesStore};
use crate::overlays::{
    apply_anchored_zoom, build_selection_contour, canvas_to_screen, compute_constrained_rect,
    ellipse_polyline, flood_fill_mask, rasterize_polygon_mask, rgb_to_hsv, sample_averaged_pixel,
    screen_to_canvas, snap_point_45, OverlayFrame, Point2, Rect2, Vec2,
};
use crate::theme::MenuBarPrefs;
use crate::tools::{
    ActiveTool, BrushOptions, CursorBadge, CursorKind, GradientOptions, GradientStyleUi, KeyCode,
    Modifiers, PointerButton, ScreenMode, SelectionCombineMode, SelectionOptions, ShapeOptions,
    TypeOptions,
};

/// Pending Export As / Quick Export request awaiting native OS save destination picker.
use super::*;

impl RussetSession {
    // --- Dialog Lifecycle (Movable Non-Blocking with Live Preview) ---

    pub fn open_settings_category(&mut self, category: usize) -> UpdateHints {
        let mut hints = self.open_dialog(DialogKind::Settings);
        if let Some(dlg) = &mut self.active_dialog {
            let cat = category.min(
                crate::dialog_spec::SETTINGS_CATEGORIES
                    .len()
                    .saturating_sub(1),
            );
            dlg.settings_category = cat;
            dlg.spec.controls = crate::dialog_spec::settings_controls_for_category(cat);
            dlg.values
                .insert("category".into(), ControlValue::Choice(cat));
        }
        hints.sync_dialogs = true;
        hints
    }

    pub fn open_layer_style_dialog(&mut self, enable_effect: Option<&str>) -> UpdateHints {
        let mut hints = self.open_dialog(DialogKind::LayerStyle);
        if let Some(effect_key) = enable_effect {
            let h2 = self.set_dialog_value(effect_key, ControlValue::Bool(true));
            hints.merge(h2);
        }
        hints.sync_dialogs = true;
        hints
    }

    pub fn reset_active_dialog(&mut self) -> UpdateHints {
        if let Some(lq) = self.liquify_live.take() {
            if let Some(tab) = self.tabs.get_mut(lq.tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(lq.layer_id) {
                    layer.content = LayerContent::Raster(Arc::new(lq.orig_surface));
                    tab.doc.revision += 1;
                }
            }
        }
        if let Some(dlg) = &mut self.active_dialog {
            dlg.reset_to_defaults();
        }
        self.refresh_dialog_preview();
        UpdateHints {
            redraw_canvas: true,
            sync_dialogs: true,
            ..Default::default()
        }
    }

    pub fn open_dialog(&mut self, kind: DialogKind) -> UpdateHints {
        if kind == DialogKind::About {
            self.about_open = true;
            return UpdateHints {
                sync_dialogs: true,
                ..Default::default()
            };
        }
        self.cancel_dialog();
        let mut state = ActiveDialogState::open(kind);
        if kind == DialogKind::Settings {
            state.values.insert(
                "engine_mode".into(),
                ControlValue::Choice(match self.engine_mode {
                    russet_core::EngineMode::Photoshop2026Calibrated => 0,
                    russet_core::EngineMode::Native => 1,
                }),
            );
            state.values.insert(
                "show_global_menu".into(),
                ControlValue::Bool(self.menu_prefs.show_global_menu),
            );
            state.values.insert(
                "show_in_app_menu".into(),
                ControlValue::Bool(self.menu_prefs.show_in_app_menu),
            );
            state
                .values
                .insert("scrubby_zoom".into(), ControlValue::Bool(self.scrubby_zoom));
            state
                .values
                .insert("open_as_tabs".into(), ControlValue::Bool(self.open_as_tabs));
            state.values.insert(
                "show_contextual_bar".into(),
                ControlValue::Bool(self.show_contextual_task_bar),
            );
            state.values.insert(
                "quick_export_format".into(),
                ControlValue::Choice(self.menu_prefs.quick_export_format.min(3)),
            );
            state.values.insert(
                "quick_export_quality".into(),
                ControlValue::Int(self.menu_prefs.quick_export_quality as i64),
            );
            state.values.insert(
                "quick_export_srgb".into(),
                ControlValue::Bool(self.menu_prefs.quick_export_srgb),
            );
            state.values.insert(
                "quick_export_metadata".into(),
                ControlValue::Bool(self.menu_prefs.quick_export_metadata),
            );
            state.values.insert(
                "auto_check_updates".into(),
                ControlValue::Bool(self.menu_prefs.auto_check_updates),
            );
            state.values.insert(
                "auto_install_updates".into(),
                ControlValue::Bool(self.menu_prefs.auto_install_updates),
            );
            state.values.insert(
                "include_prereleases".into(),
                ControlValue::Bool(self.menu_prefs.include_prereleases),
            );
        } else if kind == DialogKind::ExportAs {
            state.values.insert(
                "format".into(),
                ControlValue::Choice(self.menu_prefs.quick_export_format.min(4)),
            );
            state.values.insert(
                "quality".into(),
                ControlValue::Float(self.menu_prefs.quick_export_quality as f64),
            );
            state.values.insert(
                "convert_srgb".into(),
                ControlValue::Bool(self.menu_prefs.quick_export_srgb),
            );
        } else if matches!(kind, DialogKind::ImageSize | DialogKind::CanvasSize) {
            if let Some(tab) = self.active_tab_ref() {
                state.orig_doc_dims = (tab.doc.width.max(1), tab.doc.height.max(1));
                state
                    .values
                    .insert("width".into(), ControlValue::Int(tab.doc.width as i64));
                state
                    .values
                    .insert("height".into(), ControlValue::Int(tab.doc.height as i64));
                state.values.insert(
                    "resolution".into(),
                    ControlValue::Int(tab.doc.dpi.round() as i64),
                );
            }
        } else if matches!(kind, DialogKind::Curves | DialogKind::Levels) {
            let tab_idx = self.active_tab;
            if let Some(surf) = self
                .tabs
                .get_mut(tab_idx)
                .and_then(|t| t.ensure_composite_rgba8().cloned())
            {
                state.init_histogram(&surf);
            }
        } else if kind == DialogKind::ColorRange {
            let tab_idx = self.active_tab;
            if let Some(surf) = self
                .tabs
                .get_mut(tab_idx)
                .and_then(|t| t.ensure_composite_rgba8().cloned())
            {
                state.color_range_studio.init_from_surface(&surf);
                state.values.insert(
                    "target_rgb".into(),
                    ControlValue::Rgb(state.color_range_studio.target_rgb),
                );
            }
        } else if kind == DialogKind::Glyphs {
            let fam = self
                .active_tab_ref()
                .and_then(|t| t.doc.active_layer_id.and_then(|id| t.doc.layer(id)))
                .and_then(|l| match &l.content {
                    LayerContent::Text(td) => Some(td.font_family.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| self.type_opts.font_family.clone());
            let (total, glyphs) = russet_imaging::inspect_font_glyphs(&fam, false, false, 0, 24);
            let preview_chars: String = glyphs
                .iter()
                .filter_map(|g| g.codepoint)
                .filter(|c| !c.is_control())
                .take(18)
                .collect();
            state
                .values
                .insert("font_family".into(), ControlValue::Text(fam.clone()));
            state.values.insert(
                "glyph_summary".into(),
                ControlValue::Text(format!("{fam}: {total} glyphs ({preview_chars})")),
            );
        } else if kind == DialogKind::MatchFont {
            let tab_idx = self.active_tab;
            let region = self
                .tabs
                .get(tab_idx)
                .and_then(|t| t.doc.selection.as_ref())
                .and_then(|s| {
                    let sw = s.width as usize;
                    let sh = s.height as usize;
                    let (mut x0, mut y0, mut x1, mut y1) = (sw, sh, 0usize, 0usize);
                    for y in 0..sh {
                        for x in 0..sw {
                            if s.coverage.get(y * sw + x).copied().unwrap_or(0) > 127 {
                                x0 = x0.min(x);
                                y0 = y0.min(y);
                                x1 = x1.max(x);
                                y1 = y1.max(y);
                            }
                        }
                    }
                    if x1 > x0 && y1 > y0 {
                        Some([x0, y0, x1 - x0 + 1, y1 - y0 + 1])
                    } else {
                        None
                    }
                });
            let matches = if let Some(surf) = self
                .tabs
                .get_mut(tab_idx)
                .and_then(|t| t.ensure_composite_rgba8().cloned())
            {
                let fonts = russet_imaging::discover_system_fonts();
                russet_imaging::match_fonts_in_surface(&surf, region, &fonts, 5)
            } else {
                Vec::new()
            };
            let top = matches
                .first()
                .map(|m| m.font_name.clone())
                .unwrap_or_else(|| "Helvetica".to_string());
            let summary = matches
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    format!(
                        "{}. {} ({}, {:.0}%)",
                        i + 1,
                        m.font_name,
                        m.category,
                        m.score
                    )
                })
                .collect::<Vec<_>>()
                .join(" | ");
            state
                .values
                .insert("top_match".into(), ControlValue::Text(top));
            state.values.insert(
                "candidates".into(),
                ControlValue::Text(if summary.is_empty() {
                    "Helvetica (Sans-Serif, 90%)".to_string()
                } else {
                    summary
                }),
            );
        } else if kind == DialogKind::LayerStyle {
            let tab_idx = self.active_tab;
            if let Some(tab) = self.tabs.get(tab_idx) {
                let target_id = tab
                    .doc
                    .active_layer_id
                    .or_else(|| tab.doc.layers.last().map(|l| l.id));
                if let Some(aid) = target_id {
                    if let Some(layer) = tab.doc.layer(aid) {
                        self.layer_style_backup = Some((
                            tab_idx,
                            aid,
                            layer.styles.clone(),
                            layer.blending.clone(),
                            layer.opacity,
                            layer.blend_mode,
                        ));
                        let bm_idx = BlendMode::ALL
                            .iter()
                            .position(|m| *m == layer.blend_mode)
                            .unwrap_or(0);
                        state
                            .values
                            .insert("blend_mode".into(), ControlValue::Choice(bm_idx));
                        state.values.insert(
                            "opacity".into(),
                            ControlValue::Float((layer.opacity * 100.0) as f64),
                        );
                        state.values.insert(
                            "fill_opacity".into(),
                            ControlValue::Float((layer.blending.fill_opacity * 100.0) as f64),
                        );
                        let ko_idx = match layer.blending.knockout {
                            Some(russet_core::LayerKnockout::Shallow) => 1,
                            Some(russet_core::LayerKnockout::Deep) => 2,
                            None => 0,
                        };
                        state
                            .values
                            .insert("knockout".into(), ControlValue::Choice(ko_idx));
                        state.values.insert(
                            "blend_interior".into(),
                            ControlValue::Bool(layer.blending.blend_interior_as_group),
                        );
                        state.values.insert(
                            "blend_clipped".into(),
                            ControlValue::Bool(layer.blending.blend_clipped_as_group),
                        );
                        state.values.insert(
                            "ch_r".into(),
                            ControlValue::Bool(!layer.blending.restricted_channels.keep_red),
                        );
                        state.values.insert(
                            "ch_g".into(),
                            ControlValue::Bool(!layer.blending.restricted_channels.keep_green),
                        );
                        state.values.insert(
                            "ch_b".into(),
                            ControlValue::Bool(!layer.blending.restricted_channels.keep_blue),
                        );
                        if let Some(bif) = layer.blending.blend_if {
                            let band = bif.band(russet_core::BlendIfChannel::Gray);
                            state.values.insert(
                                "bif_this_black".into(),
                                ControlValue::Float(band.this_layer.black_start as f64),
                            );
                            state.values.insert(
                                "bif_this_white".into(),
                                ControlValue::Float(band.this_layer.white_end as f64),
                            );
                            state.values.insert(
                                "bif_under_black".into(),
                                ControlValue::Float(band.underlying_layer.black_start as f64),
                            );
                            state.values.insert(
                                "bif_under_white".into(),
                                ControlValue::Float(band.underlying_layer.white_end as f64),
                            );
                        }
                        if let Some(st) = &layer.styles {
                            state
                                .values
                                .insert("enable_effects".into(), ControlValue::Bool(st.enabled));
                            state.values.insert(
                                "global_light_angle".into(),
                                ControlValue::Float(st.global_light_angle),
                            );
                            state.values.insert(
                                "global_light_alt".into(),
                                ControlValue::Float(st.global_light_altitude),
                            );
                            if let Some(ds) = st.drop_shadow {
                                state
                                    .values
                                    .insert("drop_shadow".into(), ControlValue::Bool(ds.enabled));
                                state.values.insert(
                                    "ds_angle".into(),
                                    ControlValue::Float(ds.angle_degrees),
                                );
                                state
                                    .values
                                    .insert("ds_distance".into(), ControlValue::Float(ds.distance));
                                state.values.insert(
                                    "ds_spread".into(),
                                    ControlValue::Float(ds.spread_percent),
                                );
                                state
                                    .values
                                    .insert("ds_size".into(), ControlValue::Float(ds.size));
                                state.values.insert(
                                    "ds_opacity".into(),
                                    ControlValue::Float((ds.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("ds_color".into(), ControlValue::Rgb(ds.color));
                            }
                            if let Some(ish) = st.inner_shadow {
                                state
                                    .values
                                    .insert("inner_shadow".into(), ControlValue::Bool(ish.enabled));
                                state.values.insert(
                                    "is_distance".into(),
                                    ControlValue::Float(ish.distance),
                                );
                                state.values.insert(
                                    "is_choke".into(),
                                    ControlValue::Float(ish.choke_percent),
                                );
                                state
                                    .values
                                    .insert("is_size".into(), ControlValue::Float(ish.size));
                                state.values.insert(
                                    "is_opacity".into(),
                                    ControlValue::Float((ish.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("is_color".into(), ControlValue::Rgb(ish.color));
                            }
                            if let Some(sk) = &st.stroke {
                                state
                                    .values
                                    .insert("stroke".into(), ControlValue::Bool(sk.enabled));
                                state.values.insert(
                                    "stroke_size".into(),
                                    ControlValue::Int(sk.size as i64),
                                );
                                let sp = match sk.position {
                                    russet_core::StrokePosition::Outside => 0,
                                    russet_core::StrokePosition::Inside => 1,
                                    russet_core::StrokePosition::Center => 2,
                                };
                                state
                                    .values
                                    .insert("stroke_pos".into(), ControlValue::Choice(sp));
                                state.values.insert(
                                    "stroke_opacity".into(),
                                    ControlValue::Float((sk.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("stroke_color".into(), ControlValue::Rgb(sk.color));
                            }
                            if let Some(og) = st.outer_glow {
                                state
                                    .values
                                    .insert("outer_glow".into(), ControlValue::Bool(og.enabled));
                                state
                                    .values
                                    .insert("og_size".into(), ControlValue::Float(og.size));
                                state.values.insert(
                                    "og_spread".into(),
                                    ControlValue::Float(og.spread_percent),
                                );
                                state.values.insert(
                                    "og_opacity".into(),
                                    ControlValue::Float((og.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("og_color".into(), ControlValue::Rgb(og.color));
                            }
                            if let Some(ig) = st.inner_glow {
                                state
                                    .values
                                    .insert("inner_glow".into(), ControlValue::Bool(ig.enabled));
                                state.values.insert(
                                    "ig_source".into(),
                                    ControlValue::Choice(if ig.source_center { 1 } else { 0 }),
                                );
                                state
                                    .values
                                    .insert("ig_size".into(), ControlValue::Float(ig.size));
                                state.values.insert(
                                    "ig_choke".into(),
                                    ControlValue::Float(ig.choke_percent),
                                );
                                state.values.insert(
                                    "ig_opacity".into(),
                                    ControlValue::Float((ig.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("ig_color".into(), ControlValue::Rgb(ig.color));
                            }
                            if let Some(sat) = st.satin {
                                state
                                    .values
                                    .insert("satin".into(), ControlValue::Bool(sat.enabled));
                                state.values.insert(
                                    "satin_angle".into(),
                                    ControlValue::Float(sat.angle_degrees),
                                );
                                state.values.insert(
                                    "satin_distance".into(),
                                    ControlValue::Float(sat.distance),
                                );
                                state
                                    .values
                                    .insert("satin_size".into(), ControlValue::Float(sat.size));
                                state.values.insert(
                                    "satin_opacity".into(),
                                    ControlValue::Float((sat.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("satin_invert".into(), ControlValue::Bool(sat.invert));
                                state
                                    .values
                                    .insert("satin_color".into(), ControlValue::Rgb(sat.color));
                            }
                            if let Some(bv) = st.bevel_emboss {
                                state
                                    .values
                                    .insert("bevel_emboss".into(), ControlValue::Bool(bv.enabled));
                                let bs = match bv.style {
                                    russet_core::BevelStyle::OuterBevel => 0,
                                    russet_core::BevelStyle::InnerBevel => 1,
                                    russet_core::BevelStyle::Emboss => 2,
                                    russet_core::BevelStyle::PillowEmboss => 3,
                                };
                                let bt = match bv.technique {
                                    russet_core::BevelTechnique::Smooth => 0,
                                    russet_core::BevelTechnique::ChiselHard => 1,
                                    russet_core::BevelTechnique::ChiselSoft => 2,
                                };
                                state
                                    .values
                                    .insert("bevel_style".into(), ControlValue::Choice(bs));
                                state
                                    .values
                                    .insert("bevel_tech".into(), ControlValue::Choice(bt));
                                state.values.insert(
                                    "bevel_depth".into(),
                                    ControlValue::Float(bv.depth_percent),
                                );
                                state
                                    .values
                                    .insert("bevel_size".into(), ControlValue::Float(bv.size));
                                state
                                    .values
                                    .insert("bevel_soften".into(), ControlValue::Float(bv.soften));
                            }
                            if let Some(co) = st.color_overlay {
                                state
                                    .values
                                    .insert("color_overlay".into(), ControlValue::Bool(co.enabled));
                                state
                                    .values
                                    .insert("co_color".into(), ControlValue::Rgb(co.color));
                                state.values.insert(
                                    "co_opacity".into(),
                                    ControlValue::Float((co.opacity * 100.0) as f64),
                                );
                            }
                            if let Some(go) = &st.gradient_overlay {
                                state.values.insert(
                                    "gradient_overlay".into(),
                                    ControlValue::Bool(go.enabled),
                                );
                                let gs = match go.style {
                                    russet_core::GradientOverlayKind::Linear => 0,
                                    russet_core::GradientOverlayKind::Radial => 1,
                                    russet_core::GradientOverlayKind::Angle => 2,
                                    russet_core::GradientOverlayKind::Reflected => 3,
                                    russet_core::GradientOverlayKind::Diamond => 4,
                                };
                                state
                                    .values
                                    .insert("go_style".into(), ControlValue::Choice(gs));
                                state.values.insert(
                                    "go_angle".into(),
                                    ControlValue::Float(go.angle_degrees),
                                );
                                state.values.insert(
                                    "go_scale".into(),
                                    ControlValue::Float(go.scale_percent),
                                );
                                state.values.insert(
                                    "go_opacity".into(),
                                    ControlValue::Float((go.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("go_reverse".into(), ControlValue::Bool(go.reverse));
                                if let Some(first) = go.stops.first() {
                                    state.values.insert(
                                        "go_start".into(),
                                        ControlValue::Rgb([first.1[0], first.1[1], first.1[2]]),
                                    );
                                }
                                if let Some(last) = go.stops.last() {
                                    state.values.insert(
                                        "go_end".into(),
                                        ControlValue::Rgb([last.1[0], last.1[1], last.1[2]]),
                                    );
                                }
                            }
                            if let Some(po) = &st.pattern_overlay {
                                state.values.insert(
                                    "pattern_overlay".into(),
                                    ControlValue::Bool(po.enabled),
                                );
                                state.values.insert(
                                    "po_scale".into(),
                                    ControlValue::Float(po.scale_percent),
                                );
                                state.values.insert(
                                    "po_opacity".into(),
                                    ControlValue::Float((po.opacity * 100.0) as f64),
                                );
                            }
                        }
                    }
                }
            }
        } else if matches!(kind, DialogKind::GradientMap | DialogKind::GradientEditor) {
            let mut gs = GradientEditorState::default();
            if kind == DialogKind::GradientEditor {
                if let Some(ref cg) = self.custom_gradient {
                    gs.color_stops = cg.color_stops.iter().map(|s| (s.location, s.rgb)).collect();
                    gs.opacity_stops = cg
                        .opacity_stops
                        .iter()
                        .map(|s| (s.location, s.opacity))
                        .collect();
                    gs.method = cg.method;
                } else {
                    gs.apply_preset(0, self.fg_color, self.bg_color);
                }
            } else {
                gs.apply_preset(4, self.fg_color, self.bg_color);
            }
            let sel_col = gs.selected_color();
            state
                .values
                .insert("stop_rgb".into(), ControlValue::Rgb(sel_col));
            state.gradient_studio = gs;
        }
        self.active_dialog = Some(state);
        self.refresh_dialog_preview();
        UpdateHints {
            redraw_canvas: true,
            sync_dialogs: true,
            ..Default::default()
        }
    }

    pub fn set_dialog_value(&mut self, key: &str, value: ControlValue) -> UpdateHints {
        let fg = self.fg_color;
        let bg = self.bg_color;
        let mut need_sync = false;
        if let Some(dlg) = &mut self.active_dialog {
            dlg.values.insert(key.to_string(), value.clone());
            match dlg.spec.kind {
                DialogKind::Levels => {
                    if key == "channel" {
                        if let ControlValue::Choice(ch) = value {
                            dlg.levels_studio.channel = ch.min(3);
                            let c = dlg.levels_studio.current();
                            dlg.values.insert(
                                "input_black".into(),
                                ControlValue::Int(c.input_black as i64),
                            );
                            dlg.values
                                .insert("gamma".into(), ControlValue::Float(c.gamma as f64));
                            dlg.values.insert(
                                "input_white".into(),
                                ControlValue::Int(c.input_white as i64),
                            );
                            dlg.values.insert(
                                "output_black".into(),
                                ControlValue::Int(c.output_black as i64),
                            );
                            dlg.values.insert(
                                "output_white".into(),
                                ControlValue::Int(c.output_white as i64),
                            );
                            need_sync = true;
                        }
                    } else if key == "auto_levels" {
                        if matches!(value, ControlValue::Bool(true)) {
                            dlg.levels_studio.auto_levels();
                            let c = dlg.levels_studio.current();
                            dlg.values.insert(
                                "input_black".into(),
                                ControlValue::Int(c.input_black as i64),
                            );
                            dlg.values
                                .insert("gamma".into(), ControlValue::Float(c.gamma as f64));
                            dlg.values.insert(
                                "input_white".into(),
                                ControlValue::Int(c.input_white as i64),
                            );
                            dlg.values
                                .insert("auto_levels".into(), ControlValue::Bool(false));
                            need_sync = true;
                        }
                    } else {
                        let ch = dlg.choice("channel", 0);
                        let ib = dlg.int("input_black", 0) as f64;
                        let gm = dlg.float("gamma", 1.0);
                        let iw = dlg.int("input_white", 255) as f64;
                        let ob = dlg.int("output_black", 0) as f64;
                        let ow = dlg.int("output_white", 255) as f64;
                        dlg.levels_studio.sync_from_dialog(ch, ib, gm, iw, ob, ow);
                    }
                }
                DialogKind::Curves => {
                    if key == "channel" {
                        if let ControlValue::Choice(ch) = value {
                            dlg.curves_studio.channel = ch.min(3);
                            dlg.curves_studio.selected_idx = None;
                            need_sync = true;
                        }
                    } else if key == "reset_curve" {
                        if matches!(value, ControlValue::Bool(true)) {
                            dlg.curves_studio.reset_channel();
                            dlg.values
                                .insert("shadow_out".into(), ControlValue::Int(64));
                            dlg.values.insert("mid_out".into(), ControlValue::Int(128));
                            dlg.values
                                .insert("highlight_out".into(), ControlValue::Int(192));
                            dlg.values
                                .insert("reset_curve".into(), ControlValue::Bool(false));
                            need_sync = true;
                        }
                    } else if matches!(key, "shadow_out" | "mid_out" | "highlight_out") {
                        let ch = dlg.choice("channel", 0);
                        let sh = dlg.int("shadow_out", 64) as f64 - 64.0;
                        let mid = dlg.int("mid_out", 128) as f64 - 128.0;
                        let hi = dlg.int("highlight_out", 192) as f64 - 192.0;
                        dlg.curves_studio.sync_from_slider_values(ch, sh, mid, hi);
                    }
                }
                DialogKind::GradientMap | DialogKind::GradientEditor => {
                    if key == "preset" {
                        if let ControlValue::Choice(idx) = value {
                            dlg.gradient_studio.apply_preset(idx, fg, bg);
                            let sc = dlg.gradient_studio.selected_color();
                            dlg.values.insert("stop_rgb".into(), ControlValue::Rgb(sc));
                            need_sync = true;
                        }
                    } else if key == "stop_rgb" {
                        if let ControlValue::Rgb(rgb) = value {
                            dlg.gradient_studio.set_selected_color(rgb);
                        }
                    } else if key == "stop_opacity" {
                        if let ControlValue::Float(v) = value {
                            dlg.gradient_studio.set_selected_opacity(v as f32);
                        }
                    } else if key == "method" {
                        if let ControlValue::Choice(m) = value {
                            dlg.gradient_studio.method = match m {
                                1 => russet_core::GradientInterpolationMethod::Perceptual,
                                2 => russet_core::GradientInterpolationMethod::Linear,
                                _ => russet_core::GradientInterpolationMethod::Classic,
                            };
                        }
                    }
                }
                DialogKind::HueSaturation => {
                    if key == "range" {
                        if let ControlValue::Choice(next_r) = value {
                            let idx = next_r.min(6);
                            let [h, s, l] = dlg.hue_sat_ranges[idx];
                            dlg.values
                                .insert("hue".into(), ControlValue::Float(h as f64));
                            dlg.values
                                .insert("saturation".into(), ControlValue::Float(s as f64));
                            dlg.values
                                .insert("lightness".into(), ControlValue::Float(l as f64));
                            need_sync = true;
                        }
                    } else if matches!(key, "hue" | "saturation" | "lightness") {
                        let r = dlg.choice("range", 0).min(6);
                        dlg.hue_sat_ranges[r] = [
                            dlg.float("hue", 0.0).round() as i32,
                            dlg.float("saturation", 0.0).round() as i32,
                            dlg.float("lightness", 0.0).round() as i32,
                        ];
                    }
                }
                DialogKind::ColorBalance => {
                    if key == "tone" {
                        if let ControlValue::Choice(next_t) = value {
                            let idx = next_t.min(2);
                            let [cr, mg, yb] = dlg.color_bal_tones[idx];
                            dlg.values
                                .insert("cyan_red".into(), ControlValue::Float(cr as f64));
                            dlg.values
                                .insert("magenta_green".into(), ControlValue::Float(mg as f64));
                            dlg.values
                                .insert("yellow_blue".into(), ControlValue::Float(yb as f64));
                            need_sync = true;
                        }
                    } else if matches!(key, "cyan_red" | "magenta_green" | "yellow_blue") {
                        let t = dlg.choice("tone", 1).min(2);
                        dlg.color_bal_tones[t] = [
                            dlg.float("cyan_red", 0.0).round() as i32,
                            dlg.float("magenta_green", 0.0).round() as i32,
                            dlg.float("yellow_blue", 0.0).round() as i32,
                        ];
                    }
                }
                DialogKind::ChannelMixer => {
                    if key == "output_channel" {
                        if let ControlValue::Choice(next_ch) = value {
                            let idx = next_ch.min(2);
                            let row = dlg.channel_mixer_rows[idx];
                            dlg.values.insert("red".into(), ControlValue::Float(row[0]));
                            dlg.values
                                .insert("green".into(), ControlValue::Float(row[1]));
                            dlg.values
                                .insert("blue".into(), ControlValue::Float(row[2]));
                            dlg.values
                                .insert("constant".into(), ControlValue::Float(row[3]));
                            need_sync = true;
                        }
                    } else if key == "monochrome" {
                        if matches!(value, ControlValue::Bool(true)) {
                            dlg.values.insert("red".into(), ControlValue::Float(40.0));
                            dlg.values.insert("green".into(), ControlValue::Float(40.0));
                            dlg.values.insert("blue".into(), ControlValue::Float(20.0));
                            need_sync = true;
                        }
                    } else if matches!(key, "red" | "green" | "blue" | "constant") {
                        let ch = dlg.choice("output_channel", 0).min(2);
                        dlg.channel_mixer_rows[ch] = [
                            dlg.float("red", 100.0),
                            dlg.float("green", 0.0),
                            dlg.float("blue", 0.0),
                            dlg.float("constant", 0.0),
                        ];
                    }
                }
                DialogKind::PhotoFilter => {
                    if key == "preset" {
                        if let ControlValue::Choice(idx) = value {
                            if let Some(&(_, rgb)) =
                                crate::dialog_spec::PHOTO_FILTER_PRESETS.get(idx)
                            {
                                dlg.values.insert("rgb".into(), ControlValue::Rgb(rgb));
                                need_sync = true;
                            }
                        }
                    }
                }
                DialogKind::BrightnessContrast => {
                    if key == "auto_bc" && matches!(value, ControlValue::Bool(true)) {
                        dlg.values
                            .insert("brightness".into(), ControlValue::Float(10.0));
                        dlg.values
                            .insert("contrast".into(), ControlValue::Float(18.0));
                        dlg.values
                            .insert("auto_bc".into(), ControlValue::Bool(false));
                        need_sync = true;
                    }
                }
                DialogKind::ImageSize => {
                    if key == "fit_to" {
                        if let ControlValue::Choice(idx) = value {
                            let (nw, nh) = match idx {
                                1 => (1920, 1080),
                                2 => (3840, 2160),
                                3 => (1024, 1024),
                                4 => (2400, 3000),
                                _ => (dlg.orig_doc_dims.0 as i64, dlg.orig_doc_dims.1 as i64),
                            };
                            dlg.values.insert("width".into(), ControlValue::Int(nw));
                            dlg.values.insert("height".into(), ControlValue::Int(nh));
                            need_sync = true;
                        }
                    } else if dlg.bool("constrain", true) {
                        let (ow, oh) = dlg.orig_doc_dims;
                        if key == "width" && ow > 0 {
                            let nw = dlg.int("width", ow as i64).max(1);
                            let nh = ((nw as f64 * oh as f64) / ow as f64).round().max(1.0) as i64;
                            dlg.values.insert("height".into(), ControlValue::Int(nh));
                            need_sync = true;
                        } else if key == "height" && oh > 0 {
                            let nh = dlg.int("height", oh as i64).max(1);
                            let nw = ((nh as f64 * ow as f64) / oh as f64).round().max(1.0) as i64;
                            dlg.values.insert("width".into(), ControlValue::Int(nw));
                            need_sync = true;
                        }
                    }
                }
                DialogKind::CanvasSize => {
                    if key == "anchor" {
                        if let ControlValue::Choice(a) = value {
                            dlg.anchor_grid_studio.anchor = a.min(8);
                        }
                    }
                }
                DialogKind::ColorRange => {
                    if key == "select_mode" {
                        if let ControlValue::Choice(m) = value {
                            dlg.color_range_studio.select_mode = m;
                        }
                    } else if key == "fuzziness" {
                        if let ControlValue::Float(f) = value {
                            dlg.color_range_studio.fuzziness = f as f32;
                        }
                    } else if key == "target_rgb" {
                        if let ControlValue::Rgb(rgb) = value {
                            dlg.color_range_studio.target_rgb = rgb;
                        }
                    } else if key == "preview_mode" {
                        if let ControlValue::Choice(m) = value {
                            dlg.color_range_studio.preview_image = m == 1;
                        }
                    } else if key == "invert" {
                        if let ControlValue::Bool(inv) = value {
                            dlg.color_range_studio.invert = inv;
                        }
                    }
                }
                DialogKind::KeyboardShortcuts => {
                    need_sync = true;
                }
                DialogKind::Settings => {
                    if key == "category" {
                        if let ControlValue::Choice(cat) = value {
                            let c = cat.min(
                                crate::dialog_spec::SETTINGS_CATEGORIES
                                    .len()
                                    .saturating_sub(1),
                            );
                            dlg.settings_category = c;
                            dlg.spec.controls =
                                crate::dialog_spec::settings_controls_for_category(c);
                            need_sync = true;
                        }
                    }
                }
                DialogKind::WhatsNew
                | DialogKind::WorkflowFlowchart
                | DialogKind::ScriptActionStudio => {}
                DialogKind::Liquify
                    if key == "reset_mesh" && matches!(value, ControlValue::Bool(true)) =>
                {
                    dlg.values
                        .insert("reset_mesh".into(), ControlValue::Bool(false));
                    need_sync = true;
                }
                _ => {}
            }
        }
        // Handle Liquify mesh reset cleanly outside active_dialog borrow
        if key == "reset_mesh"
            && matches!(value, ControlValue::Bool(true))
            && self
                .active_dialog
                .as_ref()
                .is_some_and(|d| d.spec.kind == DialogKind::Liquify)
        {
            if let Some(lq) = self.liquify_live.take() {
                if let Some(tab) = self.tabs.get_mut(lq.tab_idx) {
                    if let Some(layer) = tab.doc.layer_mut(lq.layer_id) {
                        layer.content = LayerContent::Raster(Arc::new(lq.orig_surface));
                        tab.doc.revision += 1;
                    }
                }
            }
        }
        if key == "dont_show_again"
            && self
                .active_dialog
                .as_ref()
                .is_some_and(|d| d.spec.kind == DialogKind::WhatsNew)
        {
            if let ControlValue::Bool(sup) = value {
                self.menu_prefs.suppress_whats_new = sup;
                self.menu_prefs
                    .mark_whats_new_seen(Self::current_build_key());
                self.menu_prefs.save();
            }
        }
        // Auto-apply and persist Settings immediately as controls change so switching categories
        // or closing the window never silently discards user changes.
        let mut settings_menu_changed = false;
        if key != "category"
            && self
                .active_dialog
                .as_ref()
                .is_some_and(|d| d.spec.kind == DialogKind::Settings)
        {
            if let Some(dlg) = self.active_dialog.clone() {
                self.apply_settings_dialog_values(&dlg);
                settings_menu_changed = true;
            }
        }
        self.refresh_dialog_preview();
        UpdateHints {
            redraw_canvas: true,
            sync_dialogs: need_sync,
            sync_menus: settings_menu_changed,
            sync_panels: settings_menu_changed,
            ..Default::default()
        }
    }

    /// Handles pointer events (`phase`: `0=down`, `1=drag`, `2=up`, `3=right_click`) on an
    /// interactive dialog studio canvas (`CurvesGraph`, `LevelsHistogram`, or `GradientBar`).
    pub fn dialog_canvas_pointer(
        &mut self,
        kind: InteractiveCanvasKind,
        phase: u8,
        x: f32,
        y: f32,
        w: u32,
        h: u32,
    ) -> UpdateHints {
        let mut changed = false;
        if let Some(dlg) = &mut self.active_dialog {
            match kind {
                InteractiveCanvasKind::CurvesGraph => match phase {
                    0 => changed = dlg.curves_studio.pointer_down(x, y, w, h),
                    1 => changed = dlg.curves_studio.pointer_drag(x, y, w, h),
                    2 => dlg.curves_studio.pointer_up(),
                    3 => {
                        let _ = dlg.curves_studio.pointer_down(x, y, w, h);
                        changed = dlg.curves_studio.remove_selected_point();
                    }
                    _ => {}
                },
                InteractiveCanvasKind::LevelsHistogram => {
                    match phase {
                        0 => changed = dlg.levels_studio.pointer_down(x, y, w, h),
                        1 => changed = dlg.levels_studio.pointer_drag(x, y, w, h),
                        2 => dlg.levels_studio.pointer_up(),
                        _ => {}
                    }
                    if changed {
                        let c = dlg.levels_studio.current();
                        dlg.values.insert(
                            "input_black".into(),
                            ControlValue::Int(c.input_black as i64),
                        );
                        dlg.values
                            .insert("gamma".into(), ControlValue::Float(c.gamma as f64));
                        dlg.values.insert(
                            "input_white".into(),
                            ControlValue::Int(c.input_white as i64),
                        );
                        dlg.values.insert(
                            "output_black".into(),
                            ControlValue::Int(c.output_black as i64),
                        );
                        dlg.values.insert(
                            "output_white".into(),
                            ControlValue::Int(c.output_white as i64),
                        );
                    }
                }
                InteractiveCanvasKind::GradientBar => {
                    match phase {
                        0 => changed = dlg.gradient_studio.pointer_down(x, y, w, h),
                        1 => changed = dlg.gradient_studio.pointer_drag(x, y, w, h),
                        2 => dlg.gradient_studio.pointer_up(),
                        3 => changed = dlg.gradient_studio.delete_selected_stop(),
                        _ => {}
                    }
                    if changed {
                        let sc = dlg.gradient_studio.selected_color();
                        dlg.values.insert("stop_rgb".into(), ControlValue::Rgb(sc));
                    }
                }
                InteractiveCanvasKind::ColorRangeMatte => {
                    if matches!(phase, 0 | 1) {
                        if let Some(rgb) = dlg.color_range_studio.pointer_pick(x, y, w, h) {
                            dlg.values
                                .insert("target_rgb".into(), ControlValue::Rgb(rgb));
                            dlg.values
                                .insert("select_mode".into(), ControlValue::Choice(0));
                            changed = true;
                        }
                    }
                }
                InteractiveCanvasKind::AnchorGrid3x3 => {
                    if phase == 0 {
                        if let Some(a) = dlg.anchor_grid_studio.pointer_down(x, y, w, h) {
                            dlg.values.insert("anchor".into(), ControlValue::Choice(a));
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            self.refresh_dialog_preview();
        }
        UpdateHints {
            redraw_canvas: changed,
            ..Default::default()
        }
    }

    /// Returns the display RGBA8 surface for `tab_idx`, applying live Channels panel solo/visibility
    /// filtering plus Soft Proofing / Gamut Warning only when active (zero-copy fast path otherwise).
    pub fn ensure_display_rgba8_for_tab(&mut self, tab_idx: usize) -> Option<Cow<'_, Surface>> {
        let channels = self.channels_panel.clone();
        let proof_on = self.proof_colors;
        let proof_mode = self.proof_mode;
        let gamut_on = self.gamut_warning;
        let tab = self.tabs.get_mut(tab_idx)?;
        if channels.is_composite_default() && !proof_on && !gamut_on {
            return tab.ensure_composite_rgba8().map(Cow::Borrowed);
        }
        let doc_snapshot = tab.doc.clone();
        let base = tab.ensure_composite_rgba8()?;
        let mut out = if channels.is_composite_default() {
            base.clone()
        } else {
            channels.filter_display_surface(base, &doc_snapshot)
        };
        if proof_on || gamut_on {
            if proof_mode == russet_imaging::ProofSetupMode::WorkingCmyk && proof_on {
                let src_icc = doc_snapshot
                    .icc_profile
                    .as_ref()
                    .map(|p| p.as_ref().clone())
                    .unwrap_or_else(|| russet_io::WorkingSpace::SRgb.to_icc_bytes());
                let proof_icc = russet_io::build_cmyk_clut_icc(russet_io::PressProfile::SwopV2);
                if let Ok((proofed, _)) = russet_io::soft_proof_surface(
                    &out,
                    &src_icc,
                    &proof_icc,
                    russet_io::SoftProofOptions {
                        gamut_warning: gamut_on,
                        warning_rgb: [142, 142, 142],
                        ..Default::default()
                    },
                ) {
                    out = proofed;
                }
            } else {
                russet_imaging::apply_soft_proof_and_gamut_warning(
                    out.bytes_mut(),
                    proof_on,
                    proof_mode,
                    gamut_on,
                    [142, 142, 142],
                );
            }
        }
        Some(Cow::Owned(out))
    }

    pub fn channels_select_row(&mut self, row: usize) -> UpdateHints {
        let tab_idx = self.active_tab;
        if let Some(tab) = self.tabs.get(tab_idx) {
            self.channels_panel.select_row(row, &tab.doc);
            self.status_message = match row {
                0 => "Channel: RGB Composite".into(),
                1 => "Channel: Red (Solo)".into(),
                2 => "Channel: Green (Solo)".into(),
                3 => "Channel: Blue (Solo)".into(),
                n => format!("Channel: Alpha {}", n - 3),
            };
        }
        UpdateHints {
            redraw_canvas: true,
            sync_panels: true,
            ..Default::default()
        }
    }

    pub fn channels_toggle_eye(&mut self, row: usize) -> UpdateHints {
        let tab_idx = self.active_tab;
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            self.channels_panel.toggle_eye(row, &mut tab.doc);
        }
        UpdateHints {
            redraw_canvas: true,
            sync_panels: true,
            ..Default::default()
        }
    }

    pub fn channels_save_selection(&mut self) -> UpdateHints {
        if let Some(tab) = self.active_tab_mut() {
            let mask = tab
                .doc
                .selection
                .as_deref()
                .cloned()
                .unwrap_or_else(|| SelectionMask::full(tab.doc.width, tab.doc.height));
            let name = format!("Alpha {}", tab.doc.alpha_channels.len() + 1);
            let mut rgba = Vec::with_capacity((mask.width * mask.height * 4) as usize);
            for &v in &mask.coverage {
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
            let surf = Surface::from_rgba8(mask.width, mask.height, rgba).unwrap_or_else(|_| {
                Surface::filled(tab.doc.width, tab.doc.height, [255, 255, 255, 255])
            });
            tab.doc.alpha_channels.push(russet_core::AlphaChannel {
                name: name.clone(),
                is_spot: false,
                color: Pixel::new(1.0, 0.0, 0.0, 1.0),
                opacity: 0.5,
                data: Arc::new(surf),
            });
            tab.commit_state("Save Selection as Channel");
            self.status_message = format!("Saved selection as {name}");
        }
        UpdateHints::all()
    }

    pub fn channels_load_selected_as_selection(&mut self) -> UpdateHints {
        let aidx = self.channels_panel.active_alpha;
        if let Some(tab) = self.active_tab_mut() {
            let idx = aidx.unwrap_or_else(|| tab.doc.alpha_channels.len().saturating_sub(1));
            if let Some(ch) = tab.doc.alpha_channels.get(idx) {
                let name = ch.name.clone();
                let w = ch.data.width();
                let h = ch.data.height();
                let coverage: Vec<u8> = ch.data.bytes().chunks_exact(4).map(|p| p[0]).collect();
                tab.doc.selection = Some(Arc::new(SelectionMask {
                    width: w,
                    height: h,
                    coverage,
                }));
                tab.commit_state("Load Channel as Selection");
                self.status_message = format!("Loaded {name} as selection");
            }
        }
        UpdateHints::all()
    }

    pub fn channels_delete_selected(&mut self) -> UpdateHints {
        let tab_idx = self.active_tab;
        if let Some(aidx) = self.channels_panel.active_alpha {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                if aidx < tab.doc.alpha_channels.len() {
                    let removed = tab.doc.alpha_channels.remove(aidx);
                    self.channels_panel.active_alpha = None;
                    self.channels_panel.visible_alphas.remove(&aidx);
                    tab.commit_state("Delete Alpha Channel");
                    self.status_message = format!("Deleted channel {}", removed.name);
                }
            }
        }
        UpdateHints::all()
    }

    pub fn actions_load_atn_file(&mut self, path: &Path) -> UpdateHints {
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Action Set".into());
        match std::fs::read(path) {
            Ok(bytes) => match self.actions_panel.load_atn_bytes(&bytes, &name) {
                Ok(n) => self.status_message = format!("Loaded {n} actions from {name}"),
                Err(e) => self.status_message = e,
            },
            Err(e) => self.status_message = format!("Failed to read {name}: {e}"),
        }
        UpdateHints {
            sync_panels: true,
            ..Default::default()
        }
    }

    pub fn actions_play_selected(&mut self) -> UpdateHints {
        let tab_idx = self.active_tab;
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            match self.actions_panel.play_selected(&mut tab.doc) {
                Ok(msg) => {
                    tab.commit_state("Play Action");
                    self.status_message = msg;
                }
                Err(e) => {
                    self.status_message = e;
                }
            }
        }
        UpdateHints::all()
    }

    pub fn run_extendscript_source(&mut self, source: &str) -> UpdateHints {
        self.run_extendscript_source_with_path(source, None)
    }

    pub fn run_extendscript_source_with_path(
        &mut self,
        source: &str,
        script_path: Option<PathBuf>,
    ) -> UpdateHints {
        let mut docs: Vec<Document> = self.tabs.iter().map(|t| t.doc.clone()).collect();
        let active_idx = self.active_tab.min(docs.len().saturating_sub(1));
        let mut ctx = russet_scripting::ScriptContext::new(&mut docs, active_idx);
        ctx.fg_rgb = self.fg_color;
        ctx.bg_rgb = self.bg_color;
        ctx.script_path = script_path;
        ctx.host = self.script_host.clone();
        ctx.engine = Some(Arc::clone(&self.engine));
        let rep = russet_scripting::run_extendscript(source, &mut ctx);
        self.fg_color = ctx.fg_rgb;
        self.bg_color = ctx.bg_rgb;
        let final_active = ctx.active_doc_idx;
        let final_len = docs.len();
        if final_len < self.tabs.len() {
            self.tabs.truncate(final_len);
        }
        for (i, d) in docs.into_iter().enumerate() {
            if let Some(tab) = self.tabs.get_mut(i) {
                if tab.doc.revision != d.revision || tab.doc.layers.len() != d.layers.len() {
                    tab.doc = d;
                    tab.commit_state("Run ExtendScript");
                }
            } else {
                let name = d.name.clone();
                let w = d.width;
                let h = d.height;
                let depth = d.depth;
                let new_idx = self.new_document(name, w, h, depth, [255, 255, 255, 255]);
                if let Some(tab) = self.tabs.get_mut(new_idx) {
                    tab.doc = d;
                    tab.commit_state("ExtendScript New Document");
                }
            }
        }
        if !self.tabs.is_empty() {
            self.active_tab = final_active.min(self.tabs.len() - 1);
            self.show_home_screen = false;
        }
        if rep.ok {
            let out_tail = rep
                .stdout
                .last()
                .map(|s| format!(" | {s}"))
                .unwrap_or_default();
            self.status_message = format!(
                "ExtendScript OK ({} actions){out_tail}",
                rep.actions_executed
            );
        } else {
            self.status_message = format!(
                "ExtendScript Error: {}",
                rep.error.unwrap_or_else(|| "unknown error".into())
            );
        }
        UpdateHints::all()
    }

    pub fn run_extendscript_file(&mut self, path: &Path) -> UpdateHints {
        match std::fs::read_to_string(path) {
            Ok(src) => self.run_extendscript_source_with_path(&src, Some(path.to_path_buf())),
            Err(e) => {
                self.status_message = format!("Failed to read script '{}': {e}", path.display());
                UpdateHints::all()
            }
        }
    }

    pub fn load_and_run_plugin_file(&mut self, path: &Path) -> UpdateHints {
        match self.plugin_manager.register_path(path) {
            Ok(meta) => {
                let tab_idx = self.active_tab;
                if let Some(tab) = self.tabs.get_mut(tab_idx) {
                    match self.plugin_manager.run_plugin(&meta, &mut tab.doc) {
                        Ok(rep) => {
                            if rep.ok {
                                tab.commit_state(format!("Plugin: {}", meta.name));
                            }
                            self.status_message = rep.message;
                        }
                        Err(e) => {
                            self.status_message = format!("Plugin error: {e}");
                        }
                    }
                } else {
                    self.status_message = format!(
                        "Registered plugin '{}' ({:?}); open a document to run it",
                        meta.name, meta.kind
                    );
                }
            }
            Err(e) => {
                self.status_message = e;
            }
        }
        UpdateHints::all()
    }

    pub fn set_dialog_preview(&mut self, enabled: bool) -> UpdateHints {
        if let Some(dlg) = &mut self.active_dialog {
            dlg.preview_enabled = enabled;
        }
        self.refresh_dialog_preview();
        UpdateHints {
            redraw_canvas: true,
            ..Default::default()
        }
    }

    fn restore_dialog_backup(&mut self) {
        if let Some((tab_idx, lid, orig)) = self.dialog_backup.take() {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(lid) {
                    layer.content = LayerContent::Raster(Arc::new(orig));
                    tab.doc.revision += 1;
                }
            }
        }
        if let Some((tab_idx, lid, orig_styles, orig_blending, orig_op, orig_bm)) =
            self.layer_style_backup.take()
        {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(lid) {
                    layer.styles = orig_styles;
                    layer.blending = orig_blending;
                    layer.opacity = orig_op;
                    layer.blend_mode = orig_bm;
                    tab.doc.revision += 1;
                }
            }
        }
    }

    fn apply_layer_style_dialog_to_active(&mut self, dlg: &ActiveDialogState) {
        let Some((tab_idx, lid, _, _, _, _)) = self.layer_style_backup.as_ref() else {
            return;
        };
        let tab_idx = *tab_idx;
        let lid = *lid;
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return;
        };
        let Some(layer) = tab.doc.layer_mut(lid) else {
            return;
        };
        let bm = BlendMode::ALL
            .get(dlg.choice("blend_mode", 0))
            .copied()
            .unwrap_or(BlendMode::Normal);
        let op = (dlg.float("opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
        let fill_op = (dlg.float("fill_opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
        layer.blend_mode = bm;
        layer.opacity = op;
        layer.blending.fill_opacity = fill_op;
        layer.blending.knockout = match dlg.choice("knockout", 0) {
            1 => Some(russet_core::LayerKnockout::Shallow),
            2 => Some(russet_core::LayerKnockout::Deep),
            _ => None,
        };
        layer.blending.blend_interior_as_group = dlg.bool("blend_interior", false);
        layer.blending.blend_clipped_as_group = dlg.bool("blend_clipped", true);
        layer.blending.restricted_channels = russet_core::ChannelRestrictions {
            keep_red: !dlg.bool("ch_r", true),
            keep_green: !dlg.bool("ch_g", true),
            keep_blue: !dlg.bool("ch_b", true),
        };
        let tb = dlg.float("bif_this_black", 0.0).clamp(0.0, 255.0) as u8;
        let tw = dlg.float("bif_this_white", 255.0).clamp(tb as f64, 255.0) as u8;
        let ub = dlg.float("bif_under_black", 0.0).clamp(0.0, 255.0) as u8;
        let uw = dlg.float("bif_under_white", 255.0).clamp(ub as f64, 255.0) as u8;
        let band = russet_core::BlendIfBand {
            this_layer: russet_core::BlendIfRange::new(tb, tb, tw, tw),
            underlying_layer: russet_core::BlendIfRange::new(ub, ub, uw, uw),
        };
        if band.is_full() {
            layer.blending.blend_if = None;
        } else {
            let mut bif = layer.blending.blend_if.unwrap_or_default();
            bif.set_band(russet_core::BlendIfChannel::Gray, band);
            layer.blending.blend_if = Some(bif);
        }

        let mut st = layer.styles.clone().unwrap_or_default();
        st.enabled = dlg.bool("enable_effects", true);
        st.fill_opacity = fill_op;
        st.layer_opacity = op;
        st.layer_blend_mode = bm;
        st.blend_interior_as_group = layer.blending.blend_interior_as_group;
        st.global_light_angle = dlg.float("global_light_angle", 120.0);
        st.global_light_altitude = dlg.float("global_light_alt", 30.0);

        let ds_on = dlg.bool("drop_shadow", false);
        if ds_on || st.drop_shadow.is_some() {
            let mut ds = st.drop_shadow.unwrap_or_default();
            ds.enabled = ds_on;
            ds.angle_degrees = dlg.float("ds_angle", st.global_light_angle);
            ds.distance = dlg.float("ds_distance", 8.0);
            ds.spread_percent = dlg.float("ds_spread", 0.0);
            ds.size = dlg.float("ds_size", 10.0);
            ds.opacity = (dlg.float("ds_opacity", 75.0) / 100.0).clamp(0.0, 1.0) as f32;
            ds.color = dlg.rgb("ds_color", [0, 0, 0]);
            st.drop_shadow = Some(ds);
        }
        let is_on = dlg.bool("inner_shadow", false);
        if is_on || st.inner_shadow.is_some() {
            let mut ish = st.inner_shadow.unwrap_or_default();
            ish.enabled = is_on;
            ish.angle_degrees = st.global_light_angle;
            ish.distance = dlg.float("is_distance", 5.0);
            ish.choke_percent = dlg.float("is_choke", 0.0);
            ish.size = dlg.float("is_size", 5.0);
            ish.opacity = (dlg.float("is_opacity", 75.0) / 100.0).clamp(0.0, 1.0) as f32;
            ish.color = dlg.rgb("is_color", [0, 0, 0]);
            st.inner_shadow = Some(ish);
        }
        let sk_on = dlg.bool("stroke", false);
        if sk_on || st.stroke.is_some() {
            let mut sk = st.stroke.clone().unwrap_or_default();
            sk.enabled = sk_on;
            sk.size = dlg.int("stroke_size", 4).clamp(1, 250) as u32;
            sk.position = match dlg.choice("stroke_pos", 0) {
                1 => russet_core::StrokePosition::Inside,
                2 => russet_core::StrokePosition::Center,
                _ => russet_core::StrokePosition::Outside,
            };
            sk.opacity = (dlg.float("stroke_opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
            sk.color = dlg.rgb("stroke_color", [255, 255, 255]);
            st.stroke = Some(sk);
        }
        let og_on = dlg.bool("outer_glow", false);
        if og_on || st.outer_glow.is_some() {
            let mut og = st.outer_glow.unwrap_or_default();
            og.enabled = og_on;
            og.size = dlg.float("og_size", 12.0);
            og.spread_percent = dlg.float("og_spread", 0.0);
            og.opacity = (dlg.float("og_opacity", 75.0) / 100.0).clamp(0.0, 1.0) as f32;
            og.color = dlg.rgb("og_color", [255, 232, 140]);
            st.outer_glow = Some(og);
        }
        let ig_on = dlg.bool("inner_glow", false);
        if ig_on || st.inner_glow.is_some() {
            let mut ig = st.inner_glow.unwrap_or_default();
            ig.enabled = ig_on;
            ig.source_center = dlg.choice("ig_source", 0) == 1;
            ig.size = dlg.float("ig_size", 8.0);
            ig.choke_percent = dlg.float("ig_choke", 0.0);
            ig.opacity = (dlg.float("ig_opacity", 75.0) / 100.0).clamp(0.0, 1.0) as f32;
            ig.color = dlg.rgb("ig_color", [255, 255, 190]);
            st.inner_glow = Some(ig);
        }
        let sat_on = dlg.bool("satin", false);
        if sat_on || st.satin.is_some() {
            let mut sat = st.satin.unwrap_or_default();
            sat.enabled = sat_on;
            sat.angle_degrees = dlg.float("satin_angle", 19.0);
            sat.distance = dlg.float("satin_distance", 11.0);
            sat.size = dlg.float("satin_size", 14.0);
            sat.opacity = (dlg.float("satin_opacity", 50.0) / 100.0).clamp(0.0, 1.0) as f32;
            sat.invert = dlg.bool("satin_invert", true);
            sat.color = dlg.rgb("satin_color", [0, 0, 0]);
            st.satin = Some(sat);
        }
        let bv_on = dlg.bool("bevel_emboss", false);
        if bv_on || st.bevel_emboss.is_some() {
            let mut bv = st.bevel_emboss.unwrap_or_default();
            bv.enabled = bv_on;
            bv.style = match dlg.choice("bevel_style", 1) {
                0 => russet_core::BevelStyle::OuterBevel,
                2 => russet_core::BevelStyle::Emboss,
                3 => russet_core::BevelStyle::PillowEmboss,
                _ => russet_core::BevelStyle::InnerBevel,
            };
            bv.technique = match dlg.choice("bevel_tech", 0) {
                1 => russet_core::BevelTechnique::ChiselHard,
                2 => russet_core::BevelTechnique::ChiselSoft,
                _ => russet_core::BevelTechnique::Smooth,
            };
            bv.depth_percent = dlg.float("bevel_depth", 100.0);
            bv.size = dlg.float("bevel_size", 6.0);
            bv.soften = dlg.float("bevel_soften", 0.0);
            bv.angle_degrees = st.global_light_angle;
            bv.altitude_degrees = st.global_light_altitude;
            st.bevel_emboss = Some(bv);
        }
        let co_on = dlg.bool("color_overlay", false);
        if co_on || st.color_overlay.is_some() {
            let mut co = st.color_overlay.unwrap_or_default();
            co.enabled = co_on;
            co.color = dlg.rgb("co_color", [232, 106, 44]);
            co.opacity = (dlg.float("co_opacity", 50.0) / 100.0).clamp(0.0, 1.0) as f32;
            st.color_overlay = Some(co);
        }
        let go_on = dlg.bool("gradient_overlay", false);
        if go_on || st.gradient_overlay.is_some() {
            let mut go = st.gradient_overlay.clone().unwrap_or_default();
            go.enabled = go_on;
            go.style = match dlg.choice("go_style", 0) {
                1 => russet_core::GradientOverlayKind::Radial,
                2 => russet_core::GradientOverlayKind::Angle,
                3 => russet_core::GradientOverlayKind::Reflected,
                4 => russet_core::GradientOverlayKind::Diamond,
                _ => russet_core::GradientOverlayKind::Linear,
            };
            go.angle_degrees = dlg.float("go_angle", 90.0);
            go.scale_percent = dlg.float("go_scale", 100.0);
            go.opacity = (dlg.float("go_opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
            go.reverse = dlg.bool("go_reverse", false);
            let s_rgb = dlg.rgb("go_start", [0, 0, 0]);
            let e_rgb = dlg.rgb("go_end", [255, 255, 255]);
            go.stops = vec![
                (0.0, [s_rgb[0], s_rgb[1], s_rgb[2], 255]),
                (1.0, [e_rgb[0], e_rgb[1], e_rgb[2], 255]),
            ];
            st.gradient_overlay = Some(go);
        }
        let po_on = dlg.bool("pattern_overlay", false);
        if po_on || st.pattern_overlay.is_some() {
            let mut po = st.pattern_overlay.clone().unwrap_or_default();
            po.enabled = po_on;
            po.scale_percent = dlg.float("po_scale", 100.0);
            po.opacity = (dlg.float("po_opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
            if po.tile.is_none() {
                // Default crisp 16x16 subtle diagonal weave pattern tile so Pattern Overlay renders immediately
                let mut tile = vec![0u8; 16 * 16 * 4];
                for py in 0..16usize {
                    for px in 0..16usize {
                        let v = if ((px + py) % 8) < 4 { 210u8 } else { 145u8 };
                        let i = (py * 16 + px) * 4;
                        tile[i] = v;
                        tile[i + 1] = v;
                        tile[i + 2] = v;
                        tile[i + 3] = 255;
                    }
                }
                po.tile = Surface::from_rgba8(16, 16, tile).ok();
            }
            st.pattern_overlay = Some(po);
        }
        layer.styles = if st.has_any_enabled() { Some(st) } else { None };
        tab.doc.revision += 1;
    }

    fn refresh_dialog_preview(&mut self) {
        let Some(dlg) = self.active_dialog.clone() else {
            return;
        };
        if !dlg.spec.previewable {
            return;
        }
        // Liquify warps interactively on canvas drag; never clobber live warps on slider change.
        if dlg.spec.kind == DialogKind::Liquify {
            return;
        }
        // Layer Style previews non-destructively on Layer::styles / blending / opacity.
        if dlg.spec.kind == DialogKind::LayerStyle {
            if !dlg.preview_enabled {
                if let Some((tab_idx, lid, orig_styles, orig_blending, orig_op, orig_bm)) =
                    self.layer_style_backup.clone()
                {
                    if let Some(tab) = self.tabs.get_mut(tab_idx) {
                        if let Some(layer) = tab.doc.layer_mut(lid) {
                            layer.styles = orig_styles;
                            layer.blending = orig_blending;
                            layer.opacity = orig_op;
                            layer.blend_mode = orig_bm;
                            tab.doc.revision += 1;
                        }
                    }
                }
            } else {
                self.apply_layer_style_dialog_to_active(&dlg);
            }
            return;
        }
        if !dlg.preview_enabled {
            self.restore_dialog_backup();
            return;
        }
        if self.dialog_backup.is_none() {
            let tab_idx = self.active_tab;
            if let Some(tab) = self.tabs.get(tab_idx) {
                let target_id = tab
                    .doc
                    .active_layer_id
                    .or_else(|| tab.doc.layers.last().map(|l| l.id));
                if let Some(aid) = target_id {
                    if let Some(orig) = tab.doc.layer(aid).and_then(|l| l.raster_surface()) {
                        self.dialog_backup = Some((tab_idx, aid, orig.clone()));
                    }
                }
            }
        }
        let Some((tab_idx, aid, orig)) = self.dialog_backup.as_ref() else {
            return;
        };
        let mut working = orig.clone();
        apply_dialog_surface_op(&dlg, &self.engine, &mut working);
        if let Some(tab) = self.tabs.get_mut(*tab_idx) {
            if let Some(layer) = tab.doc.layer_mut(*aid) {
                layer.content = LayerContent::Raster(Arc::new(working));
                tab.doc.revision += 1;
            }
        }
    }

    pub fn commit_dialog(&mut self) -> UpdateHints {
        let had_liquify = self.liquify_live.take().is_some();
        let Some(dlg) = self.active_dialog.take() else {
            return UpdateHints::default();
        };
        if dlg.spec.kind == DialogKind::LayerStyle {
            self.apply_layer_style_dialog_to_active(&dlg);
            self.layer_style_backup = None;
            if let Some(tab) = self.active_tab_mut() {
                tab.commit_state("Layer Style");
            }
            self.status_message = "Applied Layer Style".into();
            return UpdateHints::all();
        }
        if dlg.spec.kind == DialogKind::Calculations {
            let result_mode = dlg.choice("result", 0);
            if result_mode != 2 {
                // Restore original active layer pixels (live preview was temporary) and emit
                // the calculated mask into a New Alpha Channel (0) or Selection (1).
                self.restore_dialog_backup();
                let tab_idx = self.active_tab;
                if let Some(surf) = self
                    .tabs
                    .get_mut(tab_idx)
                    .and_then(|t| t.ensure_composite_rgba8().cloned())
                {
                    let map_ch = |idx: usize| match idx {
                        1 => russet_imaging::CalcChannel::Red,
                        2 => russet_imaging::CalcChannel::Green,
                        3 => russet_imaging::CalcChannel::Blue,
                        4 => russet_imaging::CalcChannel::Alpha,
                        _ => russet_imaging::CalcChannel::Gray,
                    };
                    let bm = match dlg.choice("blend", 0) {
                        1 => BlendMode::Screen,
                        2 => BlendMode::Overlay,
                        3 => BlendMode::SoftLight,
                        4 => BlendMode::HardLight,
                        5 => BlendMode::Darken,
                        6 => BlendMode::Lighten,
                        7 => BlendMode::LinearBurn,
                        8 => BlendMode::LinearDodge,
                        9 => BlendMode::Difference,
                        10 => BlendMode::Normal,
                        _ => BlendMode::Multiply,
                    };
                    let p = russet_imaging::CalculationsParams {
                        source1_channel: map_ch(dlg.choice("ch1", 1)),
                        invert1: dlg.bool("inv1", false),
                        source2_channel: map_ch(dlg.choice("ch2", 2)),
                        invert2: dlg.bool("inv2", false),
                        blend_mode: bm,
                        opacity: (dlg.float("opacity", 100.0) / 100.0) as f32,
                    };
                    let (mask_bytes, calc_surf) = russet_imaging::apply_calculations(&surf, p);
                    if let Some(tab) = self.tabs.get_mut(tab_idx) {
                        if result_mode == 0 {
                            let idx = tab.doc.alpha_channels.len() + 1;
                            tab.doc.alpha_channels.push(russet_core::AlphaChannel {
                                name: format!("Alpha {idx}"),
                                is_spot: false,
                                color: russet_core::Pixel::new(1.0, 0.0, 0.0, 1.0),
                                opacity: 0.5,
                                data: Arc::new(calc_surf),
                            });
                            tab.commit_state("Calculations (New Channel)");
                            self.status_message = format!("Calculations created Alpha {idx}");
                        } else {
                            tab.doc.selection = Some(Arc::new(SelectionMask {
                                width: surf.width(),
                                height: surf.height(),
                                coverage: mask_bytes,
                            }));
                            tab.clear_contour_cache();
                            tab.commit_state("Calculations (Selection)");
                            self.status_message = "Calculations loaded as Selection".into();
                        }
                    }
                }
                return UpdateHints::all();
            }
        }

        if dlg.spec.previewable {
            if had_liquify || dlg.spec.kind == DialogKind::Liquify {
                self.dialog_backup = None;
                if had_liquify {
                    if let Some(tab) = self.active_tab_mut() {
                        tab.commit_state("Liquify");
                    }
                }
            } else if self.dialog_backup.is_none() || !dlg.preview_enabled {
                // Apply fresh on commit when preview was disabled
                self.restore_dialog_backup();
                let engine = self.engine.clone();
                self.apply_active_layer_op(dlg.spec.title, |_, s| {
                    apply_dialog_surface_op(&dlg, &engine, s);
                });
            } else {
                // Preview is already on the active layer; finalize undo state!
                self.dialog_backup = None;
                if let Some(tab) = self.active_tab_mut() {
                    tab.commit_state(dlg.spec.title);
                }
            }
            self.status_message = format!("Applied {}", dlg.spec.title);
            return UpdateHints::all();
        }

        match dlg.spec.kind {
            DialogKind::ColorRange => {
                let tab_idx = self.active_tab;
                if let Some(surf) = self
                    .tabs
                    .get_mut(tab_idx)
                    .and_then(|t| t.ensure_composite_rgba8().cloned())
                {
                    let mask_bytes = dlg.color_range_studio.build_selection_mask(&surf);
                    if let Some(tab) = self.tabs.get_mut(tab_idx) {
                        tab.doc.selection = Some(Arc::new(SelectionMask {
                            width: surf.width(),
                            height: surf.height(),
                            coverage: mask_bytes,
                        }));
                        tab.clear_contour_cache();
                        tab.doc.revision += 1;
                        self.status_message = "Created Color Range selection".into();
                    }
                }
            }
            DialogKind::RotateArbitrary => {
                let deg = dlg.float("angle", 15.0);
                let signed_deg = if dlg.choice("dir", 0) == 1 { -deg } else { deg };
                if signed_deg.abs() > 1e-3 {
                    let rad = signed_deg.to_radians();
                    let cos_a = rad.cos();
                    let sin_a = rad.sin();
                    if let Some(tab) = self.active_tab_mut() {
                        let ow = tab.doc.width as f64;
                        let oh = tab.doc.height as f64;
                        let nw = (ow * cos_a.abs() + oh * sin_a.abs()).ceil().max(1.0) as u32;
                        let nh = (ow * sin_a.abs() + oh * cos_a.abs()).ceil().max(1.0) as u32;
                        let ocx = ow * 0.5;
                        let ocy = oh * 0.5;
                        let ncx = nw as f64 * 0.5;
                        let ncy = nh as f64 * 0.5;
                        // Forward mapping: src (x, y) -> dst (dx, dy) rotated by `rad` about center
                        let tx = ncx - cos_a * ocx + sin_a * ocy;
                        let ty = ncy - sin_a * ocx - cos_a * ocy;
                        let xform = russet_core::AffineTransform {
                            a: cos_a,
                            b: sin_a,
                            c: -sin_a,
                            d: cos_a,
                            tx,
                            ty,
                        };
                        let doc_depth = tab.doc.depth;
                        let doc_enc = tab.doc.color_encoding;
                        for layer in &mut tab.doc.layers {
                            if let LayerContent::Raster(ref s) = layer.content {
                                let rot = russet_imaging::resample_affine(
                                    s, xform, nw, nh, doc_depth, doc_enc,
                                );
                                layer.content = LayerContent::Raster(Arc::new(rot));
                            }
                        }
                        tab.doc.width = nw;
                        tab.doc.height = nh;
                        tab.doc.selection = None;
                        tab.clear_contour_cache();
                        tab.commit_state("Rotate Canvas");
                        self.status_message =
                            format!("Rotated canvas {signed_deg:.1}° ({nw}x{nh})");
                    }
                }
            }
            DialogKind::ImageSize => {
                let nw = dlg.int("width", 1920).clamp(1, 30000) as u32;
                let nh = dlg.int("height", 1080).clamp(1, 30000) as u32;
                let dpi = dlg.int("resolution", 72).clamp(1, 2400) as f32;
                let method = match dlg.choice("resample", 0) {
                    1 => russet_imaging::ResamplingMethod::BicubicSmoother,
                    2 => russet_imaging::ResamplingMethod::BicubicSharper,
                    3 => russet_imaging::ResamplingMethod::Bilinear,
                    4 => russet_imaging::ResamplingMethod::Nearest,
                    _ => russet_imaging::ResamplingMethod::Bicubic,
                };
                let do_resample = dlg.bool("do_resample", true);
                if let Some(tab) = self.active_tab_mut() {
                    tab.doc.dpi = dpi;
                    if do_resample && (nw != tab.doc.width || nh != tab.doc.height) {
                        for layer in &mut tab.doc.layers {
                            if let LayerContent::Raster(ref s) = layer.content {
                                if let Ok(resized) = russet_imaging::resize(s, nw, nh, method) {
                                    layer.content = LayerContent::Raster(Arc::new(resized));
                                }
                            }
                        }
                        tab.doc.width = nw;
                        tab.doc.height = nh;
                        tab.doc.selection = None;
                        tab.clear_contour_cache();
                    }
                    tab.commit_state("Image Size");
                    self.status_message = format!("Resized image to {nw}x{nh} @ {dpi:.0} ppi");
                }
            }
            DialogKind::CanvasSize => {
                let rel = dlg.bool("relative", false);
                let anchor = dlg.choice("anchor", 0);
                let ext = match dlg.choice("extension_color", 0) {
                    1 => [self.bg_color[0], self.bg_color[1], self.bg_color[2], 255],
                    2 => [self.fg_color[0], self.fg_color[1], self.fg_color[2], 255],
                    3 => [255, 255, 255, 255],
                    4 => [0, 0, 0, 255],
                    5 => [128, 128, 128, 255],
                    _ => [0, 0, 0, 0],
                };
                if let Some(tab) = self.active_tab_mut() {
                    let ow = tab.doc.width as i64;
                    let oh = tab.doc.height as i64;
                    let w_in = dlg.int("width", ow);
                    let h_in = dlg.int("height", oh);
                    let nw = (if rel { ow + w_in } else { w_in }).clamp(1, 30000) as u32;
                    let nh = (if rel { oh + h_in } else { h_in }).clamp(1, 30000) as u32;
                    if nw != tab.doc.width || nh != tab.doc.height {
                        let dx = match anchor {
                            1 | 4 | 6 => 0i32,
                            3 | 5 | 8 => nw as i32 - tab.doc.width as i32,
                            _ => (nw as i32 - tab.doc.width as i32) / 2,
                        };
                        let dy = match anchor {
                            1..=3 => 0i32,
                            6..=8 => nh as i32 - tab.doc.height as i32,
                            _ => (nh as i32 - tab.doc.height as i32) / 2,
                        };
                        for layer in &mut tab.doc.layers {
                            if let LayerContent::Raster(ref s) = layer.content {
                                let fill = if layer.is_background {
                                    ext
                                } else {
                                    [0, 0, 0, 0]
                                };
                                let mut out = Surface::filled(nw, nh, fill);
                                let sw = s.width() as i32;
                                let sh = s.height() as i32;
                                for sy in 0..sh {
                                    let ty = sy + dy;
                                    if ty < 0 || ty >= nh as i32 {
                                        continue;
                                    }
                                    for sx in 0..sw {
                                        let tx = sx + dx;
                                        if tx < 0 || tx >= nw as i32 {
                                            continue;
                                        }
                                        out.set_pixel(
                                            tx as u32,
                                            ty as u32,
                                            s.get_pixel(sx as u32, sy as u32),
                                        );
                                    }
                                }
                                layer.content = LayerContent::Raster(Arc::new(out));
                            }
                        }
                        tab.doc.width = nw;
                        tab.doc.height = nh;
                        tab.doc.selection = None;
                        tab.clear_contour_cache();
                        tab.commit_state("Canvas Size");
                        self.status_message = format!("Canvas resized to {nw}x{nh}");
                    }
                }
            }
            DialogKind::GradientEditor => {
                let def = dlg
                    .gradient_studio
                    .to_gradient_definition("Custom Gradient");
                self.grad_opts.method = def.method;
                self.custom_gradient = Some(def);
                self.status_message = "Updated active multi-stop gradient".into();
            }
            DialogKind::ScriptConsole => {
                let preset = dlg.choice("preset", 0);
                let src = match preset {
                    1 => "var l = app.activeDocument.activeLayer.duplicate(); l.name = 'Screen Glow'; l.blendMode = BlendMode.SCREEN; l.opacity = 65; l.applyGaussianBlur(4.0);".to_string(),
                    2 => r##"var d = new ActionDescriptor(); d.putUnitDouble(charIDToTypeID("Rds "), charIDToTypeID("#Pxl"), 3.0); executeAction(charIDToTypeID("GsnB"), d, DialogModes.NO);"##.to_string(),
                    3 => r#"const { action, core } = require("photoshop"); core.executeAsModal(() => { action.batchPlay([{ _obj: "invert" }, { _obj: "desaturate" }], {}); });"#.to_string(),
                    4 => "var d = app.activeDocument; $.writeln(d.name + ' ' + d.width + 'x' + d.height + ' (' + d.layers.length + ' layers)');".to_string(),
                    _ => dlg.text("source", ""),
                };
                return self.run_extendscript_source(&src);
            }
            DialogKind::RenderVideo => {
                let path_str = dlg.text("output_path", "/tmp/russet_render.gif");
                let fmt = dlg.choice("format", 0);
                let fps = dlg.int("fps", 24).clamp(1, 60) as u32;
                let f0 = dlg.int("start_frame", 0).max(0) as usize;
                let f1 = dlg.int("end_frame", 24).max(f0 as i64 + 1) as usize;
                let frame_count = (f1 - f0 + 1).min(240);
                let out_path = std::path::PathBuf::from(&path_str);
                let mut rendered_frames: Vec<Surface> = Vec::with_capacity(frame_count);
                if let Some(tab) = self.active_tab_ref() {
                    let mut scratch_doc = tab.doc.clone();
                    for f in f0..(f0 + frame_count) {
                        for layer in &mut scratch_doc.layers {
                            if let Some(ev) = scratch_doc.video_timeline.evaluate_layer(layer.id, f)
                            {
                                layer.visible = ev.visible;
                                layer.offset_x = ev.offset_x;
                                layer.offset_y = ev.offset_y;
                                layer.opacity = ev.opacity;
                                if let LayerContent::Text(ref mut td) = layer.content {
                                    td.warp.bend = ev.text_warp_bend;
                                }
                            }
                        }
                        if let Ok(comp) = composite_document(&scratch_doc) {
                            rendered_frames.push(comp);
                        }
                    }
                }
                if rendered_frames.is_empty() {
                    self.status_message = "Render Video: no document frames to export".into();
                } else if fmt == 1 {
                    // PNG Image Sequence
                    let dir = if out_path.extension().is_some() {
                        out_path
                            .parent()
                            .unwrap_or_else(|| std::path::Path::new("/tmp"))
                            .join("russet_sequence")
                    } else {
                        out_path.clone()
                    };
                    let _ = std::fs::create_dir_all(&dir);
                    let enc_opts = russet_io::RasterEncodeOptions::default();
                    for (idx, frame) in rendered_frames.iter().enumerate() {
                        let fp = dir.join(format!("frame_{idx:04}.png"));
                        if let Ok(bytes) = russet_io::encode_png(frame, &enc_opts) {
                            let _ = std::fs::write(&fp, bytes);
                        }
                    }
                    self.status_message = format!(
                        "Rendered {} PNG frames to {}",
                        rendered_frames.len(),
                        dir.display()
                    );
                } else if fmt == 2 {
                    // H.264 MP4 via ffmpeg (with automatic PNG sequence export + mux)
                    let tmp_dir = std::env::temp_dir().join("russet_render_mp4_seq");
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                    let _ = std::fs::create_dir_all(&tmp_dir);
                    let enc_opts = russet_io::RasterEncodeOptions::default();
                    for (idx, frame) in rendered_frames.iter().enumerate() {
                        if let Ok(bytes) = russet_io::encode_png(frame, &enc_opts) {
                            let _ =
                                std::fs::write(tmp_dir.join(format!("frame_{idx:04}.png")), bytes);
                        }
                    }
                    let status = std::process::Command::new("ffmpeg")
                        .args([
                            "-y",
                            "-framerate",
                            &fps.to_string(),
                            "-i",
                            tmp_dir.join("frame_%04d.png").to_str().unwrap_or(""),
                            "-c:v",
                            "libx264",
                            "-pix_fmt",
                            "yuv420p",
                            out_path.to_str().unwrap_or("/tmp/russet_render.mp4"),
                        ])
                        .status();
                    match status {
                        Ok(st) if st.success() => {
                            self.status_message = format!(
                                "Rendered {} frames ({fps} fps) to {}",
                                rendered_frames.len(),
                                out_path.display()
                            );
                        }
                        _ => {
                            self.status_message = format!(
                                "Saved {} PNG frames to {} (install ffmpeg for MP4 muxing)",
                                rendered_frames.len(),
                                tmp_dir.display()
                            );
                        }
                    }
                } else {
                    // Animated GIF
                    let delay_ms = (1000 / fps.max(1)).max(20);
                    let frames_with_delay: Vec<(Surface, u32)> =
                        rendered_frames.into_iter().map(|s| (s, delay_ms)).collect();
                    match russet_io::encode_animated_gif(&frames_with_delay, true)
                        .and_then(|b| std::fs::write(&out_path, b).map_err(Into::into))
                    {
                        Ok(()) => {
                            self.status_message = format!(
                                "Rendered {} animated GIF frames ({fps} fps) to {}",
                                frames_with_delay.len(),
                                out_path.display()
                            );
                        }
                        Err(e) => {
                            self.status_message = format!("Render Video GIF failed: {e}");
                        }
                    }
                }
            }
            DialogKind::Glyphs => {
                const GLYPH_PRESETS: &[&str] = &[
                    "©", "®", "™", "°", "±", "½", "¼", "¾", "\u{FB01}", "\u{FB02}", "•", "…", "—",
                    "–", "€", "£", "¥", "§", "¶", "∞", "★", "→",
                ];
                let custom = dlg.text("custom_glyph", "").trim().to_string();
                let glyph_str = if !custom.is_empty() {
                    if let Some(hex) = custom
                        .strip_prefix("U+")
                        .or_else(|| custom.strip_prefix("u+"))
                    {
                        u32::from_str_radix(hex, 16)
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string())
                            .unwrap_or(custom)
                    } else {
                        custom
                    }
                } else {
                    let idx = dlg.choice("preset_glyph", 0);
                    GLYPH_PRESETS.get(idx).copied().unwrap_or("©").to_string()
                };
                let fam = dlg.text("font_family", &self.type_opts.font_family);
                let fg = self.fg_color;
                let default_size = self.type_opts.size_pt.max(36.0);
                if let Some(tab) = self.active_tab_mut() {
                    let aid = tab.doc.active_layer_id;
                    let mut inserted = false;
                    if let Some(l) = aid.and_then(|id| tab.doc.layer_mut(id)) {
                        if let LayerContent::Text(ref mut td) = l.content {
                            td.text.push_str(&glyph_str);
                            if !fam.is_empty() {
                                td.font_family = fam.clone();
                            }
                            inserted = true;
                        }
                    }
                    if !inserted {
                        let w = tab.doc.width as f32;
                        let h = tab.doc.height as f32;
                        let td = russet_core::TextLayerData::new(
                            glyph_str.clone(),
                            if fam.is_empty() { "Helvetica" } else { &fam },
                            default_size,
                            russet_core::Pixel::new(
                                fg[0] as f32 / 255.0,
                                fg[1] as f32 / 255.0,
                                fg[2] as f32 / 255.0,
                                1.0,
                            ),
                            [w * 0.25, h * 0.45],
                        );
                        let lid = tab
                            .doc
                            .add_text_layer(format!("Glyph {glyph_str}"), td, None);
                        tab.selected_layers.clear();
                        tab.selected_layers.insert(lid);
                    }
                    tab.commit_state("Insert Glyph");
                }
                self.status_message = format!("Inserted glyph '{glyph_str}'");
            }
            DialogKind::MatchFont => {
                let rank = dlg.choice("pick_rank", 0);
                let cand = dlg.text("candidates", "");
                let picked = cand
                    .split(" | ")
                    .nth(rank)
                    .and_then(|entry| {
                        let after_num = entry.split_once(". ").map(|(_, r)| r).unwrap_or(entry);
                        after_num.split(" (").next()
                    })
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| dlg.text("top_match", "Helvetica"));
                self.type_opts.font_family = picked.clone();
                if dlg.bool("apply_to_layer", true) {
                    if let Some(tab) = self.active_tab_mut() {
                        let aid = tab.doc.active_layer_id;
                        if let Some(l) = aid.and_then(|id| tab.doc.layer_mut(id)) {
                            if let LayerContent::Text(ref mut td) = l.content {
                                td.font_family = picked.clone();
                                tab.commit_state(format!("Match Font: {picked}"));
                            }
                        }
                    }
                }
                self.status_message = format!("Matched font applied: {picked}");
            }
            DialogKind::PluginManager => {
                let act = dlg.choice("action", 0);
                let path_str = dlg.text("plugin_path", "").trim().to_string();
                if act == 1 {
                    for dir in russet_scripting::PluginManager::default_plugin_dirs() {
                        self.plugin_manager.scan_directory(&dir);
                    }
                    self.status_message = format!(
                        "Plugin folders scanned: {} plugins registered",
                        self.plugin_manager.plugins.len()
                    );
                } else if !path_str.is_empty() {
                    let p = std::path::PathBuf::from(&path_str);
                    match self.plugin_manager.register_path(&p) {
                        Ok(meta) => {
                            let pm = self.plugin_manager.clone();
                            if let Some(tab) = self.active_tab_mut() {
                                match pm.run_plugin(&meta, &mut tab.doc) {
                                    Ok(rep) => {
                                        tab.commit_state(format!("Plugin: {}", rep.plugin_name));
                                        self.status_message = rep.message;
                                    }
                                    Err(e) => {
                                        self.status_message = format!("Plugin error: {e}");
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            self.status_message = format!("Plugin load error: {e}");
                        }
                    }
                } else {
                    self.status_message =
                        "Enter a .8bf, .plugin, UXP folder/manifest.json, or .jsx path, or choose Rescan.".into();
                }
            }
            DialogKind::RenameLayer => {
                let new_name = dlg.text("name", "").trim().to_string();
                if !new_name.is_empty() {
                    if let Some(id) = self.active_tab_ref().and_then(|t| t.doc.active_layer_id) {
                        self.rename_layer(id, new_name);
                    }
                }
            }
            DialogKind::NewDocument => {
                let name = dlg.text("name", "Untitled-1");
                let w = dlg.int("width", 1920).clamp(1, 30000) as u32;
                let h = dlg.int("height", 1080).clamp(1, 30000) as u32;
                let depth = match dlg.choice("depth", 0) {
                    1 => PixelDepth::U16,
                    2 => PixelDepth::F32,
                    _ => PixelDepth::U8,
                };
                let bg = match dlg.choice("background", 0) {
                    1 => [255, 255, 255, 255],
                    2 => [0, 0, 0, 255],
                    3 => [self.bg_color[0], self.bg_color[1], self.bg_color[2], 255],
                    4 => {
                        let c = dlg.rgb("custom_bg", [40, 40, 40]);
                        [c[0], c[1], c[2], 255]
                    }
                    _ => [0, 0, 0, 0],
                };
                self.new_document(name, w, h, depth, bg);
            }
            DialogKind::Fill => {
                let rgb = match dlg.choice("contents", 0) {
                    1 => self.bg_color,
                    2 => [128, 128, 128],
                    3 => [255, 255, 255],
                    4 => [0, 0, 0],
                    _ => self.fg_color,
                };
                let preserve = dlg.bool("preserve_alpha", false);
                let opacity = (dlg.float("opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
                let sel = self.active_tab_ref().and_then(|t| t.doc.selection.clone());
                self.apply_active_layer_op("Fill", move |_, s| {
                    russet_imaging::atn_geometry::fill_surface(
                        s,
                        rgb,
                        None,
                        sel.as_deref(),
                        opacity,
                        BlendMode::Normal,
                        preserve,
                    );
                });
            }
            DialogKind::Stroke => {
                let width = dlg.int("width", 4).clamp(1, 250) as u32;
                let rgb = dlg.rgb("color", self.fg_color);
                let loc = match dlg.choice("location", 1) {
                    0 => "inside",
                    2 => "outside",
                    _ => "center",
                };
                let opacity = (dlg.float("opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
                let sel = self.active_tab_ref().and_then(|t| t.doc.selection.clone());
                self.apply_active_layer_op("Stroke", move |_, s| {
                    let mask = sel
                        .as_deref()
                        .cloned()
                        .unwrap_or_else(|| SelectionMask::full(s.width(), s.height()));
                    russet_imaging::atn_geometry::stroke_selection_surface(
                        s,
                        &mask,
                        width,
                        loc,
                        rgb,
                        BlendMode::Normal,
                        opacity,
                        false,
                    );
                });
            }
            DialogKind::ExportAs => {
                let fmt_idx = dlg.choice("format", self.menu_prefs.quick_export_format.min(7));
                let ext = match fmt_idx {
                    1 => "jpg",
                    2 => "webp",
                    3 => "tiff",
                    4 => "psd",
                    5 | 6 => "pdf",
                    7 => "dng",
                    _ => "png",
                };
                let quality = dlg
                    .float("quality", self.menu_prefs.quick_export_quality as f64)
                    .round()
                    .clamp(1.0, 100.0) as u8;
                let scale_pct = dlg.float("scale", 100.0).clamp(10.0, 400.0) as f32;
                let convert_srgb = dlg.bool("convert_srgb", self.menu_prefs.quick_export_srgb);
                if fmt_idx <= 3 {
                    self.menu_prefs.quick_export_format = fmt_idx;
                }
                self.menu_prefs.quick_export_quality = quality;
                self.menu_prefs.quick_export_srgb = convert_srgb;
                self.menu_prefs.save();
                let pdf_x_standard = match fmt_idx {
                    5 => Some(russet_io::PdfXStandard::PdfX1a2001),
                    6 => Some(russet_io::PdfXStandard::PdfX4),
                    _ => None,
                };
                self.pending_export_request = Some(PendingExportRequest {
                    format_ext: ext.to_string(),
                    quality,
                    scale_pct,
                    convert_srgb,
                    pdf_x_standard,
                });
            }
            DialogKind::Settings => {
                self.apply_settings_dialog_values(&dlg);
            }
            DialogKind::WorkflowFlowchart => {
                let _ = self.run_flowchart_on_active();
            }
            DialogKind::ScriptActionStudio => {
                let _ = self.script_studio_run_selected();
            }
            DialogKind::WhatsNew => {
                self.menu_prefs.suppress_whats_new =
                    dlg.bool("dont_show_again", self.menu_prefs.suppress_whats_new);
                self.menu_prefs
                    .mark_whats_new_seen(Self::current_build_key());
                self.menu_prefs.save();
            }
            _ => {
                self.status_message = format!("Applied {}", dlg.spec.title);
            }
        }
        UpdateHints::all()
    }

    /// Current build key (`"<version>-1112"`) used to auto-show What's New after fresh install or update.
    pub fn current_build_key() -> &'static str {
        concat!(env!("CARGO_PKG_VERSION"), "-1112")
    }

    /// Applies and persists all Settings dialog values to live session state and disk.
    fn apply_settings_dialog_values(&mut self, dlg: &ActiveDialogState) {
        let mode = if dlg.choice("engine_mode", 0) == 1 {
            russet_core::EngineMode::Native
        } else {
            russet_core::EngineMode::Photoshop2026Calibrated
        };
        self.set_engine_mode(mode);
        let g = dlg.bool("show_global_menu", self.menu_prefs.show_global_menu);
        let a = dlg.bool("show_in_app_menu", self.menu_prefs.show_in_app_menu);
        self.menu_prefs.show_global_menu = g;
        self.menu_prefs.show_in_app_menu = a;
        self.scrubby_zoom = dlg.bool("scrubby_zoom", self.scrubby_zoom);
        self.open_as_tabs = dlg.bool("open_as_tabs", self.open_as_tabs);
        self.menu_prefs.open_as_tabs = self.open_as_tabs;
        self.menu_prefs.quick_export_format = dlg
            .choice("quick_export_format", self.menu_prefs.quick_export_format)
            .min(3);
        self.menu_prefs.quick_export_quality = dlg
            .int(
                "quick_export_quality",
                self.menu_prefs.quick_export_quality as i64,
            )
            .clamp(1, 100) as u8;
        self.menu_prefs.quick_export_srgb =
            dlg.bool("quick_export_srgb", self.menu_prefs.quick_export_srgb);
        self.menu_prefs.quick_export_metadata = dlg.bool(
            "quick_export_metadata",
            self.menu_prefs.quick_export_metadata,
        );
        self.menu_prefs.auto_check_updates =
            dlg.bool("auto_check_updates", self.menu_prefs.auto_check_updates);
        self.menu_prefs.auto_install_updates =
            dlg.bool("auto_install_updates", self.menu_prefs.auto_install_updates);
        self.menu_prefs.include_prereleases =
            dlg.bool("include_prereleases", self.menu_prefs.include_prereleases);
        self.menu_prefs.enforce_invariant();
        self.menu_prefs.save();
        self.show_contextual_task_bar =
            dlg.bool("show_contextual_bar", self.show_contextual_task_bar);
        if dlg.bool("install_birefnet", false) {
            self.status_message = "Installing BiRefNet-Lite (MIT) model in background…".to_string();
            std::thread::spawn(|| {
                let _ = russet_ai::install_birefnet_model();
            });
        }
        if dlg.bool("install_lensfun", false) {
            self.status_message =
                "Downloading Open Lensfun camera & lens optics database in background…".to_string();
            std::thread::spawn(|| {
                let _ = russet_ai::install_lensfun_database();
            });
        }
        if dlg.bool("install_raw_neural", false) {
            self.status_message =
                "Installing NAFNet (MIT) + Swin2SR 2x (Apache-2.0) RAW Enhance models in background…"
                    .to_string();
            std::thread::spawn(|| {
                let _ = russet_ai::install_neural_raw_enhance_models();
            });
        }
    }

    /// Commits the active Crop rectangle (or active Selection bounding box for `Image > Crop`)
    /// using `russet_imaging::crop_document`, recording a single undoable history state.
    pub fn commit_active_crop(&mut self) -> bool {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return false;
        };
        let bounds = if let Some([cx, cy, cw, ch]) = tab.crop_rect.take() {
            Some((cx as i32, cy as i32, (cx + cw) as i32, (cy + ch) as i32))
        } else if let Some(sel) = tab.doc.selection.as_ref() {
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (u32::MAX, u32::MAX, 0u32, 0u32);
            for y in 0..sel.height {
                let row = (y as usize) * (sel.width as usize);
                for x in 0..sel.width {
                    if sel.coverage[row + x as usize] > 0 {
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x + 1);
                        max_y = max_y.max(y + 1);
                    }
                }
            }
            if min_x < max_x && min_y < max_y {
                Some((min_x as i32, min_y as i32, max_x as i32, max_y as i32))
            } else {
                None
            }
        } else {
            None
        };
        let Some((left, top, right, bottom)) = bounds else {
            self.status_message = "Drag on the canvas with the Crop Tool first".to_string();
            return false;
        };
        if self.crop_angle_deg.abs() >= 0.05 {
            russet_imaging::atn_geometry::rotate_document(&mut tab.doc, self.crop_angle_deg as f64);
            self.crop_angle_deg = 0.0;
        }
        russet_imaging::atn_geometry::crop_document(&mut tab.doc, left, top, right, bottom);
        let (nw, nh) = (tab.doc.width, tab.doc.height);
        tab.pan = Vec2::ZERO;
        tab.dirty = true;
        tab.commit_state("Crop");
        self.status_message = format!("Cropped image to {nw}×{nh} px");
        true
    }

    /// Snaps or initializes `crop_rect` to match the chosen aspect ratio preset cleanly.
    pub fn set_crop_aspect_preset(&mut self, preset: CropAspectPreset) {
        self.crop_aspect = preset;
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let (dw, dh) = (tab.doc.width, tab.doc.height);
        if let Some(ratio) = preset.ratio(dw, dh) {
            let doc_ratio = (dw as f32) / (dh.max(1) as f32);
            let (cw, ch) = if doc_ratio > ratio {
                let h = dh;
                let w = ((h as f32) * ratio).round().clamp(1.0, dw as f32) as u32;
                (w, h)
            } else {
                let w = dw;
                let h = ((w as f32) / ratio).round().clamp(1.0, dh as f32) as u32;
                (w, h)
            };
            let cx = (dw.saturating_sub(cw)) / 2;
            let cy = (dh.saturating_sub(ch)) / 2;
            tab.crop_rect = Some([cx, cy, cw.max(1), ch.max(1)]);
        }
    }

    /// Updates live tablet / Apple Pencil stylus pressure, tilt, and barrel rotation.
    pub fn set_stylus_dynamics(
        &mut self,
        pressure: f32,
        tilt_x: f32,
        tilt_y: f32,
        rotation_deg: f32,
    ) {
        self.stylus_pressure = if pressure > 0.001 {
            pressure.clamp(0.02, 1.0)
        } else {
            1.0
        };
        self.stylus_tilt = (tilt_x.clamp(-1.0, 1.0), tilt_y.clamp(-1.0, 1.0));
        self.stylus_rotation_deg = rotation_deg.rem_euclid(360.0);
    }

    pub fn cancel_dialog(&mut self) -> UpdateHints {
        if let Some(lq) = self.liquify_live.take() {
            if let Some(tab) = self.tabs.get_mut(lq.tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(lq.layer_id) {
                    layer.content = LayerContent::Raster(Arc::new(lq.orig_surface));
                    tab.doc.revision += 1;
                }
            }
        }
        if self.active_dialog.take().is_some() {
            self.restore_dialog_backup();
            return UpdateHints {
                redraw_canvas: true,
                sync_dialogs: true,
                ..Default::default()
            };
        }
        UpdateHints::default()
    }

    // --- Complete 732-Command Dispatcher (delegates to commands.rs, ZERO Unhandled) ---

    pub fn execute_command(&mut self, id: &str) -> (CommandOutcome, UpdateHints) {
        if id == "russet.menu.toggle_global" {
            let next = !self.menu_prefs.show_global_menu;
            if self.menu_prefs.set_global(next) {
                self.menu_prefs.save();
            } else {
                self.status_message = "At least one menu bar must remain active".into();
            }
            return (
                CommandOutcome::MenuBarChanged,
                UpdateHints {
                    sync_menus: true,
                    ..Default::default()
                },
            );
        }
        if id == "russet.menu.toggle_in_app" {
            let next = !self.menu_prefs.show_in_app_menu;
            if self.menu_prefs.set_in_app(next) {
                self.menu_prefs.save();
            } else {
                self.status_message = "At least one menu bar must remain active".into();
            }
            return (
                CommandOutcome::MenuBarChanged,
                UpdateHints {
                    sync_menus: true,
                    ..Default::default()
                },
            );
        }
        let (outcome, hints) = crate::commands::dispatch_command(self, id);
        if outcome == CommandOutcome::OpenAbout {
            self.about_open = true;
        }
        (outcome, hints)
    }
}
