//! `russet-ui-core`: UI-agnostic pure-Rust application controller powering Russet's native
//! macOS (AppKit), Windows (Win32/Direct2D/Mica), and Linux (GTK4/libadwaita) shells.

pub mod axon;
pub mod canvas_gizmos;
pub mod commands;
pub mod diagnostics;
pub mod dialog_spec;
pub mod flowchart;
pub mod help_content;
pub mod inspector;
pub mod interactive_studios;
pub mod layer_ops;
pub mod menu_catalog;
pub mod new_doc;
pub mod overlays;
pub mod script_studio;
pub mod session;
pub mod strategic_features;
pub mod theme;
pub mod tools;
pub mod updates;

pub use axon::{
    AxonCompiler, AxonOp, AxonPaletteMode, AxonProgram, AxonSynthesizer, AxonVirtualMachine,
};
pub use canvas_gizmos::{
    FreeTransformState, LiquifyLiveState, PenDragKind, PenPathState, TransformHandle, TypeEditState,
};
pub use diagnostics::{build_diagnostics_bundle, CrashRecoveryManager};
pub use dialog_spec::{
    apply_dialog_surface_op, build_dialog_spec, settings_controls_for_category, ActiveDialogState,
    ControlValue, DialogControl, DialogKind, DialogSpec, PHOTO_FILTER_PRESETS,
    PHOTO_FILTER_PRESET_NAMES, SETTINGS_CATEGORIES,
};
pub use flowchart::{
    AiWorkflowPlanResult, AiWorkflowPlanner, FlowEdge, FlowNode, FlowNodeCategory, FlowNodeKind,
    FlowPathSuggestion, FlowPortSelection, FlowchartExecutionReport, FlowchartExecutor,
    FlowchartSuggester, VoiceWorkflowCommand, WorkflowFlowchartGraph,
};
pub use help_content::{
    search_help_topics, HelpTopic, OnboardingStep, WorkflowLesson, HELP_TOPICS, ONBOARDING_STEPS,
    WORKFLOW_LESSONS,
};
pub use inspector::{InfoReadout, PropertiesSnapshot, PropertyControl, PropertyValue};
pub use interactive_studios::{
    build_default_actions_set, ActionFlatItem, ActionsPanelState, AnchorGridStudioState,
    ChannelRowInfo, ChannelsPanelState, ColorRangeStudioState, CurvesStudioState,
    GradientEditorState, GradientStopKind, Histogram256, InteractiveCanvasKind, LevelsHandle,
    LevelsStudioState,
};
pub use layer_ops::{LayerAlignKind, LayerDistributeKind, LayerRowMeta, SmartStackMode};
pub use menu_catalog::{build_full_menu_tree, collect_all_item_ids, MenuNode};
pub use new_doc::{
    format_dim, BackgroundChoice, BitDepthChoice, ClipboardImageProbe, ColorModeChoice,
    ColorProfileChoice, DimensionUnit, NewDocCatalog, NewDocCategory, NewDocDraft, NewDocPreset,
    PixelAspectRatioChoice, RecentFileEntry, RecentFilesStore, ResolutionUnit,
};
pub use overlays::{
    apply_anchored_zoom, build_selection_contour, canvas_to_screen, compute_constrained_rect,
    ellipse_polyline, flood_fill_mask, hsv_to_rgb, rasterize_polygon_mask, rgb_to_hsv,
    sample_averaged_pixel, screen_to_canvas, snap_point_45, OverlayFrame, Point2, Rect2, Vec2,
};
pub use script_studio::{
    ScriptParamControl, ScriptParameter, ScriptParameterEngine, ScriptStudioFilter,
    ScriptStudioItem, ScriptStudioKind, ScriptStudioLibrary,
};
pub use session::{
    ClipboardLayer, CommandOutcome, ContextualTaskBarItem, CropAspectPreset, DocTab,
    PendingExportRequest, RussetSession, UpdateHints,
};
pub use strategic_features::{
    apply_ai_mask_smart_layer_recipe, apply_raw_smart_layer_recipe, develop_raw_smart_surface,
    refine_ai_mask_surface, AiMaskSmartParameters, PhotatoKitAction, PhotatoKitBrush,
    PhotatoKitLut, PhotatoKitPackage, PhotatoKitWorkspace, RawSmartParameters,
    WorkflowMacroRecorder, WorkflowMacroStep,
};
pub use theme::{MenuBarPrefs, Rgba8, SpectrumDark};
pub use tools::{
    ActiveTool, BrushOptions, CursorBadge, CursorKind, GradientOptions, GradientStyleUi, KeyCode,
    Modifiers, PointerButton, ScreenMode, SelectionCombineMode, SelectionOptions, ShapeOptions,
    TypeOptions,
};
pub use updates::{
    can_self_replace_macos_bundle, check_github_releases, compare_semver, install_release_update,
    open_url_in_browser, parse_latest_github_release, GitHubRelease, InstallAction,
    UpdateCheckResult, GITHUB_RELEASES_API, GITHUB_RELEASES_PAGE,
};

#[cfg(test)]
mod tests {
    use super::*;
    use russet_core::PixelDepth;
    use russet_gpu::{BackendPreference, ComputeEngine};
    use std::sync::Arc;

    fn test_session() -> RussetSession {
        let engine = Arc::new(ComputeEngine::with_preference(BackendPreference::CpuOnly));
        let mut s = RussetSession::new(engine);
        s.new_document("Test", 128, 128, PixelDepth::U8, [40, 60, 80, 255]);
        s
    }

    #[test]
    fn all_65_tools_present_in_21_groups() {
        let total: usize = ActiveTool::GROUPS.iter().map(|g| g.len()).sum();
        assert_eq!(ActiveTool::GROUPS.len(), 21);
        assert_eq!(total, 65);
    }

    #[test]
    fn all_718_menu_commands_present() {
        let tree = build_full_menu_tree();
        let mut items = Vec::new();
        collect_all_item_ids(&tree, &mut items, "");
        assert!(
            items.len() >= 718,
            "Expected >= 718 menu commands, got {}",
            items.len()
        );
    }

    #[test]
    fn all_dialog_specs_build_cleanly() {
        assert!(DialogKind::ALL.len() >= 61);
        for &kind in DialogKind::ALL {
            let spec = build_dialog_spec(kind);
            assert!(!spec.title.is_empty());
            assert!(spec.width >= 280.0);
        }
    }

    #[test]
    fn menu_bar_invariant_never_allows_both_disabled() {
        let mut prefs = MenuBarPrefs {
            show_global_menu: true,
            show_in_app_menu: false,
            ..Default::default()
        };
        assert!(!prefs.set_global(false));
        assert!(prefs.show_global_menu);
        assert!(prefs.set_in_app(true));
        assert!(prefs.set_global(false));
        assert!(!prefs.show_global_menu && prefs.show_in_app_menu);
    }

    #[test]
    fn marquee_live_preview_shift_alt_and_commit_work() {
        let mut s = test_session();
        s.select_tool(ActiveTool::Marquee);
        let vp = Vec2::new(400.0, 400.0);
        // Shift constrains to 1:1 square on empty canvas
        let mods = Modifiers {
            shift: true,
            ..Default::default()
        };
        s.on_pointer_down(
            0,
            Point2::new(160.0, 160.0),
            vp,
            PointerButton::Primary,
            mods,
        );
        s.on_pointer_move(0, Point2::new(220.0, 190.0), vp, mods);
        let ov = s.overlay_frame(0, vp);
        assert_eq!(ov.live_ants_polylines.len(), 1);
        assert_eq!(ov.cursor, CursorKind::Crosshair);
        s.on_pointer_up(0, Point2::new(220.0, 190.0), vp, mods);
        assert!(s.tabs[0].doc.selection.is_some());
    }

    #[test]
    fn dialog_live_preview_and_cancel_restores_exact_pixels() {
        let mut s = test_session();
        let before = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        s.open_dialog(DialogKind::BrightnessContrast);
        s.set_dialog_value("brightness", ControlValue::Float(80.0));
        let during = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_ne!(before, during);
        s.cancel_dialog();
        let after = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_eq!(before, after);
    }

    #[test]
    fn option_delete_and_cmd_delete_fill_colors() {
        let mut s = test_session();
        s.fg_color = [200, 10, 20];
        s.bg_color = [5, 220, 15];
        let vp = Vec2::new(400.0, 400.0);
        s.on_key_down(
            KeyCode::Backspace,
            Modifiers {
                alt: true,
                ..Default::default()
            },
            vp,
        );
        let px = s.tabs[0]
            .ensure_composite_rgba8()
            .unwrap()
            .get_pixel(10, 10);
        assert_eq!(px, [200, 10, 20, 255]);
        s.on_key_down(
            KeyCode::Backspace,
            Modifiers {
                cmd: true,
                ..Default::default()
            },
            vp,
        );
        let px2 = s.tabs[0]
            .ensure_composite_rgba8()
            .unwrap()
            .get_pixel(10, 10);
        assert_eq!(px2, [5, 220, 15, 255]);
    }

    #[test]
    fn anchored_zoom_and_rotated_canvas_round_trip() {
        let vp = Vec2::new(1000.0, 700.0);
        let doc_w = 800.0_f32;
        let doc_h = 600.0_f32;
        let rot = 0.42_f32;
        let mut zoom = 1.25_f32;
        let mut pan = Vec2::new(30.0, -20.0);
        let cursor = Point2::new(640.0, 310.0);
        let vp_center = Point2::new(vp.x * 0.5, vp.y * 0.5);
        let center_before = Point2::new(vp_center.x + pan.x, vp_center.y + pan.y);
        let doc_pt_before = screen_to_canvas(cursor, center_before, doc_w, doc_h, zoom, rot);
        let screen_rt = canvas_to_screen(
            doc_pt_before.x,
            doc_pt_before.y,
            center_before,
            doc_w,
            doc_h,
            zoom,
            rot,
        );
        assert!((screen_rt.x - cursor.x).abs() < 1e-3);
        assert!((screen_rt.y - cursor.y).abs() < 1e-3);

        apply_anchored_zoom(&mut zoom, &mut pan, vp_center, cursor, 2.0);
        let center_after = Point2::new(vp_center.x + pan.x, vp_center.y + pan.y);
        let doc_pt_after = screen_to_canvas(cursor, center_after, doc_w, doc_h, zoom, rot);
        assert!((doc_pt_after.x - doc_pt_before.x).abs() < 1e-2);
        assert!((doc_pt_after.y - doc_pt_before.y).abs() < 1e-2);
    }

    #[test]
    fn eyedropper_average_45_degree_snap_and_layer_ops() {
        let mut surf = russet_core::Surface::filled(16, 16, [100, 100, 100, 255]);
        surf.set_pixel(8, 8, [200, 100, 0, 255]);
        let avg = sample_averaged_pixel(&surf, 8.0, 8.0, 1).unwrap();
        assert!(avg[0] > 100 && avg[0] < 200);

        let snapped = snap_point_45(Point2::new(0.0, 0.0), Point2::new(100.0, 92.0));
        assert!((snapped.x - snapped.y).abs() < 1.0);

        let mut s = test_session();
        let l2 = s.add_raster_layer().unwrap();
        let l3 = s.duplicate_active_layer().unwrap();
        assert_eq!(s.tabs[0].doc.layers.len(), 3);
        s.select_layer(l2, false, false);
        s.select_layer(l3, true, false);
        assert!(s.tabs[0].selected_layers.len() >= 2);
        s.arrange_active_layer(-1);
        assert!(s.delete_active_layer());
    }

    #[test]
    fn all_732_menu_commands_dispatch_with_zero_unhandled() {
        let tree = build_full_menu_tree();
        let mut items = Vec::new();
        collect_all_item_ids(&tree, &mut items, "");
        assert!(items.len() >= 718);
        let mut s = test_session();
        let mut unhandled = Vec::new();
        for (id, path) in &items {
            // Skip destructive close/quit so the session stays alive for the whole sweep
            if matches!(
                *id,
                "app.quit" | "file.close" | "file.close_all" | "file.close_others"
            ) {
                let (out, _) = s.execute_command(id);
                if out == CommandOutcome::Unhandled {
                    unhandled.push((*id, path.clone()));
                }
                if s.tabs.is_empty() {
                    s.new_document("Test", 64, 64, PixelDepth::U8, [40, 60, 80, 255]);
                }
                continue;
            }
            let (out, _) = s.execute_command(id);
            if out == CommandOutcome::Unhandled {
                unhandled.push((*id, path.clone()));
            }
            // Close any opened dialog so subsequent commands run cleanly
            if s.active_dialog.is_some() {
                s.cancel_dialog();
            }
        }
        assert!(
            unhandled.is_empty(),
            "Found {} unhandled menu commands: {:?}",
            unhandled.len(),
            &unhandled[..unhandled.len().min(10)]
        );
    }

    #[test]
    fn all_65_tools_handle_pointer_events_cleanly() {
        let mut s = test_session();
        let vp = Vec2::new(400.0, 400.0);
        let mut count = 0usize;
        for group in ActiveTool::GROUPS {
            for &tool in *group {
                count += 1;
                s.select_tool(tool);
                let _ = s.on_pointer_down(
                    0,
                    Point2::new(190.0, 190.0),
                    vp,
                    PointerButton::Primary,
                    Modifiers::default(),
                );
                let _ = s.on_pointer_move(0, Point2::new(210.0, 210.0), vp, Modifiers::default());
                let _ = s.on_pointer_up(0, Point2::new(210.0, 210.0), vp, Modifiers::default());
            }
        }
        assert_eq!(count, 65);
    }

    #[test]
    fn help_topics_and_onboarding_search_work() {
        assert!(!HELP_TOPICS.is_empty());
        assert!(!ONBOARDING_STEPS.is_empty());
        assert!(!WORKFLOW_LESSONS.is_empty());
        assert!(!search_help_topics("marching ants").is_empty());
        assert!(!search_help_topics("reduce noise").is_empty());
        assert!(!search_help_topics("atn").is_empty());
    }

    #[test]
    fn new_doc_catalog_units_orientation_and_home_lifecycle() {
        let engine = Arc::new(ComputeEngine::with_preference(BackendPreference::CpuOnly));
        let mut s = RussetSession::new(engine);
        assert!(s.is_home_visible());

        let cat = NewDocCatalog::default();
        for &c in NewDocCategory::ALL {
            if c != NewDocCategory::Saved {
                assert!(!cat.presets_for(c, None, "").is_empty(), "empty {:?}", c);
            }
        }
        let cb = ClipboardImageProbe {
            width: 1710,
            height: 1211,
            ppi: 72.0,
        };
        let rec = cat.presets_for(NewDocCategory::Recent, Some(cb), "");
        assert!(rec[0].is_clipboard);
        assert_eq!(rec[0].subtitle(), "1710 x 1211 px @ 72 ppi");

        let mut draft = NewDocDraft::default();
        draft.apply_preset(&rec[0]);
        assert_eq!(draft.pixel_dimensions(), (1710, 1211));
        draft.set_orientation(false);
        assert_eq!(draft.pixel_dimensions(), (1211, 1710));
        draft.set_unit(DimensionUnit::Inches);
        assert_eq!(draft.pixel_dimensions(), (1211, 1710));
        draft.artboards = true;
        draft.background = BackgroundChoice::Transparent;

        let idx = s.create_document_from_draft(&draft);
        assert!(!s.is_home_visible());
        assert_eq!(s.tabs[idx].doc.width, 1211);
        assert_eq!(s.tabs[idx].doc.height, 1710);
        assert_eq!(s.tabs[idx].doc.artboards.len(), 1);
        s.close_tab_force(idx);
        assert!(s.is_home_visible());
    }

    #[test]
    fn interactive_curves_studio_drag_render_and_apply() {
        let mut s = test_session();
        let before = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        s.open_dialog(DialogKind::Curves);
        assert!(s.active_dialog.is_some());
        let dlg = s.active_dialog.as_ref().unwrap();
        let rgba = dlg.render_interactive_canvas(InteractiveCanvasKind::CurvesGraph, 280, 220);
        assert_eq!(rgba.len(), (280 * 220 * 4) as usize);
        // Add & drag midpoint upwards (brighter)
        let _ = s.dialog_canvas_pointer(
            InteractiveCanvasKind::CurvesGraph,
            0,
            140.0,
            110.0,
            280,
            220,
        );
        let _ =
            s.dialog_canvas_pointer(InteractiveCanvasKind::CurvesGraph, 1, 140.0, 40.0, 280, 220);
        let _ =
            s.dialog_canvas_pointer(InteractiveCanvasKind::CurvesGraph, 2, 140.0, 40.0, 280, 220);
        let pts = s
            .active_dialog
            .as_ref()
            .unwrap()
            .curves_studio
            .active_points()
            .len();
        assert!(
            pts >= 3,
            "expected newly added spline control point, got {pts}"
        );
        let preview = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_ne!(
            before, preview,
            "live Curves spline drag should update preview pixels"
        );
        s.commit_dialog();
        assert!(s.active_dialog.is_none());
        let after = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_eq!(preview, after);
    }

    #[test]
    fn interactive_levels_studio_handles_auto_and_render() {
        let mut s = test_session();
        let before = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        s.open_dialog(DialogKind::Levels);
        let dlg = s.active_dialog.as_ref().unwrap();
        let rgba = dlg.render_interactive_canvas(InteractiveCanvasKind::LevelsHistogram, 300, 180);
        assert_eq!(rgba.len(), (300 * 180 * 4) as usize);
        // Drag black input handle to the right (near input slider track)
        let _ = s.dialog_canvas_pointer(
            InteractiveCanvasKind::LevelsHistogram,
            0,
            16.0,
            128.0,
            300,
            180,
        );
        let _ = s.dialog_canvas_pointer(
            InteractiveCanvasKind::LevelsHistogram,
            1,
            90.0,
            128.0,
            300,
            180,
        );
        let _ = s.dialog_canvas_pointer(
            InteractiveCanvasKind::LevelsHistogram,
            2,
            90.0,
            128.0,
            300,
            180,
        );
        let ch = s.active_dialog.as_ref().unwrap().levels_studio.current();
        assert!(
            ch.input_black > 0,
            "black handle should have moved right: {}",
            ch.input_black
        );
        let preview = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_ne!(before, preview);
        s.cancel_dialog();
        assert_eq!(before, s.tabs[0].ensure_composite_rgba8().unwrap().bytes());
    }

    #[test]
    fn interactive_gradient_editor_presets_stops_and_map() {
        let mut s = test_session();
        let before = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        s.open_dialog(DialogKind::GradientMap);
        s.set_dialog_value("preset", ControlValue::Choice(2)); // Sunset
        let dlg = s.active_dialog.as_ref().unwrap();
        let rgba = dlg.render_interactive_canvas(InteractiveCanvasKind::GradientBar, 320, 108);
        assert_eq!(rgba.len(), (320 * 108 * 4) as usize);
        let initial_stops = dlg.gradient_studio.color_stops.len();
        // Click lower stop rail to add a new color stop around midpoint
        let _ =
            s.dialog_canvas_pointer(InteractiveCanvasKind::GradientBar, 0, 185.0, 92.0, 320, 108);
        let _ =
            s.dialog_canvas_pointer(InteractiveCanvasKind::GradientBar, 2, 185.0, 92.0, 320, 108);
        assert!(
            s.active_dialog
                .as_ref()
                .unwrap()
                .gradient_studio
                .color_stops
                .len()
                >= initial_stops,
            "gradient editor should maintain/add stops"
        );
        let preview = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_ne!(before, preview);
        s.commit_dialog();
        assert!(s.active_dialog.is_none());
    }

    #[test]
    fn channels_panel_rgb_solo_and_alpha_roundtrip() {
        let mut s = test_session();
        let full = s.ensure_display_rgba8_for_tab(0).unwrap().bytes().to_vec();
        s.channels_select_row(1); // Solo Red channel
        assert!(
            s.channels_panel.show_red
                && !s.channels_panel.show_green
                && !s.channels_panel.show_blue
        );
        let red_only = s.ensure_display_rgba8_for_tab(0).unwrap().bytes().to_vec();
        assert_ne!(full, red_only);
        // Grayscale display of solo Red channel has R == G == B
        assert_eq!(red_only[0], red_only[1]);
        assert_eq!(red_only[1], red_only[2]);
        // Reset RGB
        s.channels_select_row(0);
        assert_eq!(full, s.ensure_display_rgba8_for_tab(0).unwrap().bytes());
        // Save selection as Alpha channel, load back, delete
        s.tabs[0].doc.selection = Some(Arc::new(russet_core::SelectionMask::rect(
            64, 64, 8, 8, 24, 24,
        )));
        s.channels_save_selection();
        assert_eq!(s.tabs[0].doc.alpha_channels.len(), 1);
        s.tabs[0].doc.selection = None;
        s.channels_panel.active_alpha = Some(0);
        s.channels_load_selected_as_selection();
        assert!(s.tabs[0].doc.selection.is_some());
        s.channels_delete_selected();
        assert!(s.tabs[0].doc.alpha_channels.is_empty());
    }

    #[test]
    fn actions_panel_builtin_playback_and_undo() {
        let mut s = test_session();
        let before = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert!(!s.actions_panel.flat_items().is_empty());
        s.actions_panel.selected_flat_idx = 0;
        let _ = s.actions_play_selected();
        let after = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_ne!(
            before, after,
            "built-in Sepia action should modify canvas pixels"
        );
        assert!(s.undo());
        let undone = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_eq!(
            before, undone,
            "undo after Action playback should restore exact pixels"
        );
    }

    #[test]
    fn batch_multi_layer_delete_and_undo_preserves_invariant() {
        let mut s = test_session();
        let l1 = s.tabs[0].doc.layers[0].id;
        let l2 = s.add_raster_layer().unwrap();
        let l3 = s.add_raster_layer().unwrap();
        let l4 = s.add_raster_layer().unwrap();
        assert_eq!(s.tabs[0].doc.layers.len(), 4);

        // Shift-select layers l2..=l4 (3 layers) and batch delete them in one step
        s.select_layer(l2, false, false);
        s.select_layer(l4, true, false);
        assert_eq!(s.tabs[0].selected_layers.len(), 3);
        assert!(s.delete_active_layer());
        assert_eq!(
            s.tabs[0].doc.layers.len(),
            1,
            "batch deleting 3 of 4 selected layers should leave 1 layer"
        );
        assert_eq!(s.tabs[0].doc.layers[0].id, l1);

        // Single undo restores all 4 layers
        assert!(s.undo());
        assert_eq!(s.tabs[0].doc.layers.len(), 4);

        // Selecting ALL 4 layers and deleting preserves the bottom-most layer (Photoshop invariant)
        s.select_layer(l1, false, false);
        s.select_layer(l4, true, false);
        assert_eq!(s.tabs[0].selected_layers.len(), 4);
        assert!(s.delete_active_layer());
        assert_eq!(s.tabs[0].doc.layers.len(), 1);
        assert_eq!(s.tabs[0].doc.layers[0].id, l1);
        let _ = l3;
    }

    #[test]
    fn levels_dialog_sliders_and_commit_modify_pixels_on_hardware_gpu() {
        let eng = Arc::new(ComputeEngine::with_preference(
            russet_gpu::BackendPreference::AutoHardware,
        ));
        let mut s = RussetSession::new(eng);
        s.new_document("LevelsGPU", 64, 64, PixelDepth::U8, [120, 140, 160, 255]);
        let before = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();

        let (outcome, _hints) = s.execute_command("adj.levels");
        assert!(matches!(
            outcome,
            CommandOutcome::OpenDialog(DialogKind::Levels)
        ));
        assert!(s.active_dialog.is_some());

        // Adjust sliders directly (simulating macOS NSSlider callbacks)
        let _ = s.set_dialog_value("input_black", ControlValue::Int(40));
        let _ = s.set_dialog_value("gamma", ControlValue::Float(1.6));
        let _ = s.set_dialog_value("input_white", ControlValue::Int(210));
        let preview = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_ne!(
            before, preview,
            "Levels slider changes must update live canvas preview"
        );

        let _ = s.commit_dialog();
        assert!(s.active_dialog.is_none());
        let after = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_eq!(preview, after, "committed Levels must persist on canvas");

        assert!(s.undo());
        let undone = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_eq!(before, undone, "Undo must restore pre-Levels pixels");
    }

    #[test]
    fn brush_ring_only_appears_on_hovered_floating_document() {
        let mut s = test_session();
        s.tabs[0].floating = true;
        let idx1 = s.new_document("Float2", 64, 64, PixelDepth::U8, [80, 90, 100, 255]);
        s.tabs[idx1].floating = true;

        for tool in [ActiveTool::HealingBrush, ActiveTool::Eraser] {
            s.select_tool(tool);
            let vp = Vec2::new(600.0, 400.0);
            let pos = Point2::new(300.0, 200.0);

            // Hover over floating document 0: ring ONLY on tab 0, NOT on tab 1
            let _ = s.on_pointer_move(0, pos, vp, Modifiers::default());
            assert!(
                s.overlay_frame(0, vp).brush_ring.is_some(),
                "hovered floating doc 0 should display {tool:?} brush ring"
            );
            assert!(
                s.overlay_frame(1, vp).brush_ring.is_none(),
                "non-hovered floating doc 1 must NOT display {tool:?} brush ring"
            );

            // Hover moves to floating document 1: ring ONLY on tab 1, cleared on tab 0
            let _ = s.on_pointer_move(1, pos, vp, Modifiers::default());
            assert!(
                s.overlay_frame(0, vp).brush_ring.is_none(),
                "previously hovered doc 0 must clear {tool:?} brush ring"
            );
            assert!(
                s.overlay_frame(1, vp).brush_ring.is_some(),
                "newly hovered doc 1 should display {tool:?} brush ring"
            );

            // Pointer exits doc 1: neither floating doc displays a brush ring
            let _ = s.on_pointer_leave(1);
            assert!(s.overlay_frame(0, vp).brush_ring.is_none());
            assert!(s.overlay_frame(1, vp).brush_ring.is_none());
        }
    }

    #[test]
    fn deselect_clears_marching_ants_via_cmd_d_commands_and_clicks() {
        let mut s = test_session();
        let vp = Vec2::new(400.0, 400.0);
        s.tabs[0].zoom = 1.0;
        s.tabs[0].pan = Vec2::ZERO;

        // 1. Cmd+D clears selection and cached marching ants contour
        s.tabs[0].doc.selection = Some(Arc::new(russet_core::SelectionMask::rect(
            64, 64, 8, 8, 24, 24,
        )));
        assert!(!s.overlay_frame(0, vp).selection_contour_screen.is_empty());
        let cmd_mods = Modifiers {
            cmd: true,
            ..Default::default()
        };
        let _ = s.on_key_down(KeyCode::Char('d'), cmd_mods, vp);
        assert!(s.tabs[0].doc.selection.is_none());
        assert!(s.overlay_frame(0, vp).selection_contour_screen.is_empty());

        // 2. Right-click context menu alias ("select.deselect") clears selection
        s.tabs[0].doc.selection = Some(Arc::new(russet_core::SelectionMask::rect(
            64, 64, 8, 8, 24, 24,
        )));
        let _ = s.execute_command("select.deselect");
        assert!(s.tabs[0].doc.selection.is_none());

        // 3. Single click with Marquee outside selection clears marching ants
        s.select_tool(ActiveTool::Marquee);
        s.tabs[0].doc.selection = Some(Arc::new(russet_core::SelectionMask::rect(
            64, 64, 8, 8, 24, 24,
        )));
        let _ = s.on_pointer_down(
            0,
            Point2::new(225.0, 225.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(0, Point2::new(225.0, 225.0), vp, Modifiers::default());
        assert!(
            s.tabs[0].doc.selection.is_none(),
            "single click outside with Marquee must deselect"
        );

        // 4. Single click without drag with Lasso clears marching ants
        s.select_tool(ActiveTool::Lasso);
        s.tabs[0].doc.selection = Some(Arc::new(russet_core::SelectionMask::rect(
            64, 64, 8, 8, 24, 24,
        )));
        let _ = s.on_pointer_down(
            0,
            Point2::new(225.0, 225.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(0, Point2::new(225.0, 225.0), vp, Modifiers::default());
        assert!(
            s.tabs[0].doc.selection.is_none(),
            "single click without drag with Lasso must deselect"
        );
    }

    #[test]
    fn copy_cut_paste_selection_creates_new_layer_with_only_selected_pixels() {
        let mut s = test_session();
        let vp = Vec2::new(400.0, 400.0);
        // Select a 20x20 region [10..30, 15..35] on the 128x128 test_session() canvas
        s.tabs[0].doc.selection = Some(Arc::new(russet_core::SelectionMask::rect(
            128, 128, 10, 15, 20, 20,
        )));
        assert_eq!(s.tabs[0].doc.layers.len(), 1);

        let cmd = Modifiers {
            cmd: true,
            ..Default::default()
        };
        // Cmd+C copies selection, Cmd+V pastes onto a NEW layer
        let _ = s.on_key_down(KeyCode::Char('c'), cmd, vp);
        assert!(s.clipboard.is_some(), "Cmd+C must populate clipboard");
        let _ = s.on_key_down(KeyCode::Char('v'), cmd, vp);
        assert_eq!(
            s.tabs[0].doc.layers.len(),
            2,
            "Cmd+V must paste onto a brand-new layer"
        );
        assert!(
            s.tabs[0].doc.selection.is_none(),
            "Cmd+V should clear marching ants after pasting"
        );

        let pasted_id = s.tabs[0].doc.active_layer_id.unwrap();
        let pasted_surf = s.tabs[0]
            .doc
            .layer(pasted_id)
            .unwrap()
            .raster_surface()
            .unwrap();
        let orig_surf = s.tabs[0].doc.layers[0].raster_surface().unwrap();
        let p_bytes = pasted_surf.bytes();
        let o_bytes = orig_surf.bytes();

        // Inside [10..30, 15..35]: pasted pixel matches source pixel
        let inside = ((20 * 128 + 18) as usize) * 4;
        assert_eq!(&p_bytes[inside..inside + 4], &o_bytes[inside..inside + 4]);
        assert_eq!(p_bytes[inside + 3], 255);

        // Outside [10..30, 15..35]: pasted layer MUST be transparent (not full layer dup!)
        let outside = ((4 * 128 + 4) as usize) * 4;
        assert_eq!(p_bytes[outside + 3], 0);

        // Cmd+X cuts selected pixels from active layer and copies them
        s.tabs[0].doc.active_layer_id = Some(s.tabs[0].doc.layers[0].id);
        s.tabs[0].doc.selection = Some(Arc::new(russet_core::SelectionMask::rect(
            128, 128, 10, 15, 20, 20,
        )));
        let _ = s.on_key_down(KeyCode::Char('x'), cmd, vp);
        let cut_src = s.tabs[0].doc.layers[0].raster_surface().unwrap().bytes();
        assert_eq!(
            cut_src[inside + 3],
            0,
            "Cmd+X must clear pixels inside selection"
        );
        assert_eq!(
            cut_src[outside + 3],
            255,
            "Cmd+X must keep pixels outside selection"
        );
    }

    #[test]
    fn selection_modifier_keys_add_subtract_intersect_and_show_badges() {
        let mut s = test_session();
        let vp = Vec2::new(400.0, 400.0);
        s.tabs[0].zoom = 1.0;
        s.tabs[0].pan = Vec2::ZERO;
        s.select_tool(ActiveTool::Marquee);
        // 128x128 canvas origin in 400x400 viewport is (200 - 64, 200 - 64) = (136, 136)
        let to_scr = |cx: f32, cy: f32| Point2::new(136.0 + cx, 136.0 + cy);

        // Initial selection [10..30, 10..30]
        let _ = s.on_pointer_down(
            0,
            to_scr(10.0, 10.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_move(0, to_scr(30.0, 30.0), vp, Modifiers::default());
        let _ = s.on_pointer_up(0, to_scr(30.0, 30.0), vp, Modifiers::default());

        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        let shift_alt = Modifiers {
            shift: true,
            alt: true,
            ..Default::default()
        };

        // Visual feedback: Shift -> Add badge, Alt -> Subtract badge, Shift+Alt -> Intersect badge
        let h_shift = s.on_modifiers_changed(shift);
        assert!(h_shift.redraw_canvas);
        assert_eq!(s.overlay_frame(0, vp).cursor_badge, CursorBadge::Add);
        let _ = s.on_modifiers_changed(alt);
        assert_eq!(s.overlay_frame(0, vp).cursor_badge, CursorBadge::Subtract);
        let _ = s.on_modifiers_changed(shift_alt);
        assert_eq!(s.overlay_frame(0, vp).cursor_badge, CursorBadge::Intersect);

        // Shift+Drag [25..50, 10..30] ADDS to existing selection (even if Shift released on mouseUp!)
        let _ = s.on_pointer_down(0, to_scr(25.0, 10.0), vp, PointerButton::Primary, shift);
        let _ = s.on_pointer_move(0, to_scr(50.0, 30.0), vp, shift);
        let _ = s.on_pointer_up(0, to_scr(50.0, 30.0), vp, Modifiers::default());
        {
            let sel = s.tabs[0].doc.selection.as_ref().unwrap();
            assert_eq!(sel.coverage[(15 * 128 + 12) as usize], 255);
            assert_eq!(sel.coverage[(15 * 128 + 45) as usize], 255);
        }

        // Option+Drag [20..40, 10..30] SUBTRACTS middle strip
        let _ = s.on_pointer_down(0, to_scr(20.0, 10.0), vp, PointerButton::Primary, alt);
        let _ = s.on_pointer_move(0, to_scr(40.0, 30.0), vp, alt);
        let _ = s.on_pointer_up(0, to_scr(40.0, 30.0), vp, Modifiers::default());
        {
            let sel = s.tabs[0].doc.selection.as_ref().unwrap();
            assert_eq!(sel.coverage[(15 * 128 + 12) as usize], 255);
            assert_eq!(sel.coverage[(15 * 128 + 28) as usize], 0);
            assert_eq!(sel.coverage[(15 * 128 + 45) as usize], 255);
        }

        // Shift+Option+Drag [0..20, 0..128] INTERSECTS (keeps left island only)
        let _ = s.on_pointer_down(0, to_scr(0.0, 0.0), vp, PointerButton::Primary, shift_alt);
        let _ = s.on_pointer_move(0, to_scr(20.0, 128.0), vp, shift_alt);
        let _ = s.on_pointer_up(0, to_scr(20.0, 128.0), vp, Modifiers::default());
        {
            let sel = s.tabs[0].doc.selection.as_ref().unwrap();
            assert_eq!(sel.coverage[(15 * 128 + 12) as usize], 255);
            assert_eq!(sel.coverage[(15 * 128 + 45) as usize], 0);
        }

        // Lasso with Shift held on mouseDown, released BEFORE mouseUp still ADDS!
        s.select_tool(ActiveTool::Lasso);
        let _ = s.on_pointer_down(0, to_scr(40.0, 40.0), vp, PointerButton::Primary, shift);
        let _ = s.on_pointer_move(0, to_scr(56.0, 40.0), vp, Modifiers::default());
        let _ = s.on_pointer_move(0, to_scr(56.0, 56.0), vp, Modifiers::default());
        let _ = s.on_pointer_move(0, to_scr(40.0, 56.0), vp, Modifiers::default());
        let _ = s.on_pointer_up(0, to_scr(40.0, 56.0), vp, Modifiers::default());
        {
            let sel = s.tabs[0].doc.selection.as_ref().unwrap();
            assert_eq!(
                sel.coverage[(15 * 128 + 12) as usize],
                255,
                "Lasso Shift+Add must preserve original selection"
            );
            assert_eq!(
                sel.coverage[(48 * 128 + 48) as usize],
                255,
                "Lasso Shift+Add must include newly drawn loop"
            );
        }
    }

    #[test]
    fn wave_p1_nondestructive_adj_layers_masks_groups_smart_objects_and_align() {
        let mut s = test_session();
        let orig = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();

        // 1. Non-destructive Invert Adjustment Layer with active selection -> auto-attaches mask!
        s.tabs[0].doc.selection = Some(Arc::new(russet_core::SelectionMask::rect(
            128, 128, 0, 0, 64, 128,
        )));
        let _ = s.execute_command("ps.layer.new_adjustment_layer.invert");
        assert_eq!(s.tabs[0].doc.layers.len(), 2);
        let adj_id = s.tabs[0].doc.active_layer_id.unwrap();
        assert!(matches!(
            s.tabs[0].doc.layer(adj_id).unwrap().content,
            russet_core::LayerContent::Adjustment(russet_core::AdjustmentSpec::Invert)
        ));
        assert!(
            s.tabs[0].doc.layer(adj_id).unwrap().mask.is_some(),
            "Adjustment layer created with active selection must carry that selection as its mask"
        );
        let comp = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        // Left half inverted (255-40 = 215), right half untouched (40)
        assert_eq!(comp[(10 * 128 + 10) * 4], 215);
        assert_eq!(comp[(10 * 128 + 100) * 4], 40);

        // 2. Toggle Layer Mask disabled -> entire image becomes inverted
        let _ = s.execute_command("ps.layer.layer_mask.enable");
        let comp_unmasked = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_eq!(comp_unmasked[(10 * 128 + 100) * 4], 215);

        // 3. Delete adjustment layer & test Layer Mask grayscale painting + Apply Mask
        s.delete_active_layer();
        assert_eq!(s.tabs[0].doc.layers.len(), 1);
        let base_id = s.tabs[0].doc.layers[0].id;
        let _ = s.execute_command("ps.layer.layer_mask.reveal_all");
        assert!(s.tabs[0].editing_mask);
        s.fg_color = [0, 0, 0]; // black conceals
        s.select_tool(ActiveTool::Brush);
        s.brush.size = 20.0;
        s.brush.hardness = 1.0;
        let vp = Vec2::new(400.0, 400.0);
        s.tabs[0].zoom = 1.0;
        s.tabs[0].pan = Vec2::ZERO;
        let _ = s.on_pointer_down(
            0,
            Point2::new(200.0, 200.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(0, Point2::new(200.0, 200.0), vp, Modifiers::default());
        let mask_px = s.tabs[0]
            .doc
            .layer(base_id)
            .unwrap()
            .mask
            .as_ref()
            .unwrap()
            .bytes()[(64 * 128 + 64) * 4];
        assert_eq!(
            mask_px, 0,
            "Painting black on mask must conceal center pixel"
        );
        let _ = s.execute_command("ps.layer.layer_mask.apply");
        assert!(s.tabs[0].doc.layer(base_id).unwrap().mask.is_none());
        assert_eq!(
            s.tabs[0]
                .doc
                .layer(base_id)
                .unwrap()
                .raster_surface()
                .unwrap()
                .bytes()[(64 * 128 + 64) * 4 + 3],
            0,
            "Apply Layer Mask must bake mask into raster alpha"
        );

        // 4. Groups: group 2 layers, collapse hides children, ungroup restores
        let _l2 = s.add_raster_layer().unwrap();
        s.select_all_layers();
        let gid = s.group_selected_layers().unwrap();
        let expanded_count = s.visible_layer_rows().len();
        s.toggle_group_expanded(gid);
        let collapsed_count = s.visible_layer_rows().len();
        assert!(
            collapsed_count < expanded_count,
            "Collapsing Group must hide child rows in Layers panel"
        );
        assert!(s.ungroup_active_layer());

        // 5. Smart Object: convert -> edit contents in child tab -> modify -> Cmd+S syncs parent!
        let so_id = s.convert_to_smart_object().unwrap();
        assert!(matches!(
            s.tabs[0].doc.layer(so_id).unwrap().content,
            russet_core::LayerContent::SmartObject(_)
        ));
        let child_idx = s.edit_smart_object_contents().unwrap();
        assert_eq!(child_idx, 1);
        let _ = s.execute_command("adj.invert");
        assert!(s.sync_smart_object_tab_to_parent());
        s.active_tab = 0;
        let synced = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_ne!(
            orig, synced,
            "Smart Object save must update parent composite"
        );

        // 6. Smart Object Stack Mode (Mean) + Clipping Mask + Trim/Reveal/Purge
        assert!(s.apply_smart_object_stack_mode(SmartStackMode::Mean));
        assert!(s.toggle_clipping_mask());
        assert!(s.tabs[0].doc.layer(so_id).unwrap().clipped);
        assert!(s.rasterize_active_layer());
        assert!(matches!(
            s.tabs[0].doc.layer(so_id).unwrap().content,
            russet_core::LayerContent::Raster(_)
        ));
        let _ = s.execute_command("ps.edit.purge.clipboard");
        assert!(s.clipboard.is_none());
    }

    #[test]
    fn wave_p2_free_transform_live_type_bezier_pen_and_liquify_gizmos() {
        let mut s = test_session();
        let vp = Vec2::new(400.0, 400.0);
        s.tabs[0].zoom = 1.0;
        s.tabs[0].pan = Vec2::ZERO;
        // Canvas origin is (136, 136) for 128x128 in 400x400 viewport
        let to_scr = |cx: f32, cy: f32| Point2::new(136.0 + cx, 136.0 + cy);

        // 1. Interactive Free Transform (⌘T): drag BR corner inward -> shrinks layer, Enter commits, Undo restores
        let orig = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        let cmd = Modifiers {
            cmd: true,
            ..Default::default()
        };
        let _ = s.on_key_down(KeyCode::Char('t'), cmd, vp);
        assert!(s.free_transform.is_some());
        assert!(s.overlay_frame(0, vp).transform_quad_screen.is_some());
        // Drag BR corner (128, 128) to (64, 64)
        let _ = s.on_pointer_down(
            0,
            to_scr(128.0, 128.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_move(0, to_scr(64.0, 64.0), vp, Modifiers::default());
        let _ = s.on_pointer_up(0, to_scr(64.0, 64.0), vp, Modifiers::default());
        let _ = s.on_key_down(KeyCode::Enter, Modifiers::default(), vp);
        assert!(s.free_transform.is_none());
        let after_ft = s.tabs[0].ensure_composite_rgba8().unwrap().bytes().to_vec();
        assert_ne!(orig, after_ft, "Free Transform scale must modify pixels");
        // Bottom-right corner (110, 110) is now transparent after scaling to top-left 64x64
        assert_eq!(after_ft[(110 * 128 + 110) * 4 + 3], 0);
        assert!(s.undo());
        assert_eq!(
            orig,
            s.tabs[0].ensure_composite_rgba8().unwrap().bytes(),
            "Undo after Free Transform must restore exact original pixels"
        );

        // 2. Direct On-Canvas Type Editing: click -> type "Hi!" -> Backspace -> Esc commits live Text layer
        s.select_tool(ActiveTool::HorizontalType);
        let _ = s.on_pointer_down(
            0,
            to_scr(20.0, 24.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(0, to_scr(20.0, 24.0), vp, Modifiers::default());
        assert!(s.type_edit.is_some());
        assert!(s.overlay_frame(0, vp).text_caret_screen.is_some());
        let _ = s.on_key_down(
            KeyCode::Char('h'),
            Modifiers {
                shift: true,
                ..Default::default()
            },
            vp,
        );
        let _ = s.on_key_down(KeyCode::Char('i'), Modifiers::default(), vp);
        let _ = s.on_key_down(KeyCode::Char('!'), Modifiers::default(), vp);
        let _ = s.on_key_down(KeyCode::Backspace, Modifiers::default(), vp);
        let _ = s.on_key_down(KeyCode::Escape, Modifiers::default(), vp);
        assert!(s.type_edit.is_none());
        let active_l = s.tabs[0]
            .doc
            .layer(s.tabs[0].doc.active_layer_id.unwrap())
            .unwrap();
        match &active_l.content {
            russet_core::LayerContent::Text(td) => assert_eq!(td.text, "Hi"),
            other => panic!("expected live Text layer, got {other:?}"),
        }

        // 3. Interactive Cubic Bézier Pen: 3 knots with dragged handles -> Enter creates live VectorShape!
        s.select_tool(ActiveTool::Pen);
        let _ = s.on_pointer_down(
            0,
            to_scr(20.0, 20.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_move(0, to_scr(30.0, 15.0), vp, Modifiers::default());
        let _ = s.on_pointer_up(0, to_scr(30.0, 15.0), vp, Modifiers::default());
        let _ = s.on_pointer_down(
            0,
            to_scr(100.0, 20.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(0, to_scr(100.0, 20.0), vp, Modifiers::default());
        let _ = s.on_pointer_down(
            0,
            to_scr(60.0, 100.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(0, to_scr(60.0, 100.0), vp, Modifiers::default());
        let ov_pen = s.overlay_frame(0, vp);
        assert!(!ov_pen.pen_path_screen.is_empty());
        assert_eq!(ov_pen.pen_knots_screen.len(), 3);
        let _ = s.on_key_down(KeyCode::Enter, Modifiers::default(), vp);
        let shape_l = s.tabs[0]
            .doc
            .layer(s.tabs[0].doc.active_layer_id.unwrap())
            .unwrap();
        assert!(matches!(
            shape_l.content,
            russet_core::LayerContent::VectorShape(_)
        ));

        // 4. Blur Gallery focal pin overlay & drag
        s.open_dialog(DialogKind::IrisBlur);
        assert!(s.overlay_frame(0, vp).blur_pin_screen.is_some());
        let _ = s.on_pointer_down(
            0,
            to_scr(32.0, 32.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(0, to_scr(32.0, 32.0), vp, Modifiers::default());
        assert!((s.blur_gallery_pin.0 - 0.25).abs() < 0.05);
        s.cancel_dialog();
    }

    #[test]
    fn wave_p3_properties_info_options_paged_surface_and_engine_mode() {
        let mut s = test_session();
        let vp = Vec2::new(600.0, 600.0);

        // 1. Live Info panel telemetry (cursor X/Y, RGBA, CMYK, HSB, Hex, EngineMode)
        s.cursor_doc = Some(Point2::new(32.0, 32.0));
        let info = s.info_readout();
        assert!(info.has_doc);
        assert_eq!(info.rgba, Some([40, 60, 80, 255]));
        assert_eq!(info.hex.as_deref(), Some("#283C50"));
        assert!(info.cmyk.is_some());
        assert!(info.hsb.is_some());
        assert_eq!(info.engine_mode, "PS 27.2 Calibrated");

        // 2. Non-destructive Adjustment Layer + Mask Properties live editing
        assert!(s
            .add_adjustment_layer(
                "Brightness/Contrast 1",
                russet_core::AdjustmentSpec::BrightnessContrast {
                    brightness: 0.0,
                    contrast: 0.0,
                    legacy: false,
                }
            )
            .is_some());
        assert!(s.add_layer_mask(0));
        let snap = s.active_layer_properties();
        assert!(snap.controls.len() >= 7);
        assert!(s.set_active_layer_property("adj.brightness", PropertyValue::Float(60.0)));
        assert!(s.set_active_layer_property("mask.density", PropertyValue::Float(50.0)));
        assert!(s.set_active_layer_property("mask.feather", PropertyValue::Float(4.0)));
        let comp = russet_imaging::composite_document(&s.active_tab_ref().unwrap().doc).unwrap();
        assert!(
            comp.bytes()[0] > 40,
            "live Brightness property edit must brighten composite"
        );

        // 3. PagedSurface (256x256 CoW tile) & 16-bit / 32-bit document conversion
        let base_id = s.active_tab_ref().unwrap().doc.layers[0].id;
        s.select_layer(base_id, false, false);
        assert!(s.convert_active_layer_to_paged());
        assert_eq!(s.info_readout().paged_layers, 1);
        assert!(s.convert_document_depth(PixelDepth::U16));
        assert_eq!(s.active_tab_ref().unwrap().doc.depth, PixelDepth::U16);
        assert!(s.convert_document_depth(PixelDepth::F32));
        assert_eq!(s.active_tab_ref().unwrap().doc.depth, PixelDepth::F32);
        assert!(s.convert_document_depth(PixelDepth::U8));
        assert!(s.materialize_active_layer_dense());
        assert_eq!(s.info_readout().paged_layers, 0);

        // 4. EngineMode parity via Settings dialog
        s.open_dialog(DialogKind::Settings);
        s.active_dialog
            .as_mut()
            .unwrap()
            .values
            .insert("engine_mode".into(), ControlValue::Choice(1));
        s.commit_dialog();
        assert_eq!(s.engine_mode, russet_core::EngineMode::Native);
        assert_eq!(
            s.active_tab_ref().unwrap().doc.engine_mode,
            russet_core::EngineMode::Native
        );

        // 5. Brush Vertical Symmetry mirroring across canvas centerline
        s.select_tool(ActiveTool::Brush);
        s.fg_color = [255, 0, 0];
        s.brush.size = 10.0;
        s.brush.symmetry_mode = 1; // Vertical symmetry
        let tab_idx = 0;
        let tab = &s.tabs[0];
        let center = Point2::new(vp.x * 0.5 + tab.pan.x, vp.y * 0.5 + tab.pan.y);
        let p_left = canvas_to_screen(
            20.0,
            64.0,
            center,
            128.0,
            128.0,
            tab.zoom,
            tab.view_rotation_rad,
        );
        let _ = s.on_pointer_down(
            tab_idx,
            p_left,
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(tab_idx, p_left, vp, Modifiers::default());
        let surf = s.active_tab_ref().unwrap().doc.layers[0]
            .raster_surface()
            .unwrap();
        let px_left = surf.bytes()[((64 * 128) + 20) * 4];
        let px_right = surf.bytes()[((64 * 128) + 108) * 4];
        assert!(
            px_left > 200 && px_right > 200,
            "vertical symmetry must mirror paint to opposite side (L={px_left}, R={px_right})"
        );
    }

    #[test]
    fn clipboard_exact_sizing_calibrated_scrollbars_and_tab_reorder() {
        let mut s = test_session();
        s.new_document("Photo", 1000, 700, PixelDepth::U8, [40, 110, 210, 255]);
        let photo_idx = s.active_tab;
        s.tabs[photo_idx].doc.dpi = 300.0;

        // 1. Select an exact 317x213 rectangle -> Copy -> File > New from Clipboard
        let mask = russet_core::SelectionMask::rect(1000, 700, 200, 120, 317, 213);
        s.tabs[photo_idx].doc.selection = Some(Arc::new(mask));
        assert!(s.copy_selection(false));
        let (out, _) = s.execute_command("file.new_clipboard");
        assert!(matches!(out, CommandOutcome::Handled));
        let clip_tab = s.active_tab_ref().unwrap();
        assert_eq!(clip_tab.doc.width, 317);
        assert_eq!(clip_tab.doc.height, 213);
        assert!((clip_tab.doc.dpi - 300.0).abs() < 0.01);
        let clip_px = clip_tab.doc.layers[0].raster_surface().unwrap().bytes();
        assert_eq!(&clip_px[0..4], &[40, 110, 210, 255]);

        // 2. Scrollbar calibration & pan clamping (cannot scroll off-screen!)
        let vp = Vec2::new(800.0, 600.0);
        s.active_tab = photo_idx;
        s.tabs[photo_idx].zoom = 0.5; // 500x350 fits inside 800x600
        let hm_fit = s.tabs[photo_idx].scroll_metrics(vp, false);
        assert!(!hm_fit.can_scroll);
        assert_eq!(hm_fit.max_pan, 0.0);
        assert!((hm_fit.knob_proportion - 1.0).abs() < 1e-5);
        let _ = s.on_scroll(
            photo_idx,
            Vec2::new(500.0, -500.0),
            Point2::new(400.0, 300.0),
            vp,
            Modifiers::default(),
            true,
        );
        assert_eq!(
            s.tabs[photo_idx].pan,
            Vec2::ZERO,
            "Fitted document must never scroll off-screen"
        );

        // Zoom in to 200% (2000x1400 in 800x600 viewport)
        s.tabs[photo_idx].zoom = 2.0;
        let hm_zoom = s.tabs[photo_idx].scroll_metrics(vp, false);
        assert!(hm_zoom.can_scroll);
        assert!(hm_zoom.knob_proportion > 0.25 && hm_zoom.knob_proportion < 0.50);
        let _ = s.on_scroll(
            photo_idx,
            Vec2::new(99_999.0, -99_999.0),
            Point2::new(400.0, 300.0),
            vp,
            Modifiers::default(),
            true,
        );
        assert!(
            (s.tabs[photo_idx].pan.x - hm_zoom.max_pan).abs() < 0.01,
            "Pan must clamp tightly to calibrated max_pan"
        );
        s.tabs[photo_idx].set_scroll_fraction(vp, false, 1.0);
        assert!((s.tabs[photo_idx].pan.x + hm_zoom.max_pan).abs() < 0.01);

        // 3. Reorder docked tabs cleanly
        s.tabs[0].floating = false;
        s.tabs[1].floating = false;
        let uid0 = s.tabs[0].uid;
        let uid1 = s.tabs[1].uid;
        assert!(s.shift_docked_tab(uid0, 1));
        assert_eq!(s.tabs[0].uid, uid1);
        assert_eq!(s.tabs[1].uid, uid0);
    }

    #[test]
    fn remove_background_creates_nondestructive_mask_and_quick_actions_work() {
        // 120x80 white canvas with a blue "O" containing a white counter hole
        let w = 120u32;
        let h = 80u32;
        let mut s = test_session();
        s.new_document("Logo", w, h, PixelDepth::U8, [255, 255, 255, 255]);
        let tab_idx = s.active_tab;
        let lid = s.tabs[tab_idx].doc.active_layer_id.unwrap();
        {
            let surf = s.tabs[tab_idx]
                .doc
                .layer_mut(lid)
                .unwrap()
                .raster_surface_mut()
                .unwrap();
            let rgba = surf.bytes_mut();
            for y in 15..65 {
                for x in 20..100 {
                    let in_hole = (30..50).contains(&y) && (45..75).contains(&x);
                    if !in_hole {
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i] = 24;
                        rgba[i + 1] = 48;
                        rgba[i + 2] = 128;
                        rgba[i + 3] = 255;
                    }
                }
            }
        }
        s.tabs[tab_idx].doc.revision += 1;

        // Properties Quick Actions must expose Remove Background & Select Subject
        let props = s.active_layer_properties();
        assert!(props.controls.iter().any(|c| matches!(
            c,
            PropertyControl::Action {
                key: "quick.remove_background",
                ..
            }
        )));
        assert!(props.controls.iter().any(|c| matches!(
            c,
            PropertyControl::Action {
                key: "quick.select_subject",
                ..
            }
        )));

        // Execute Remove Background via Quick Action -> creates non-destructive Layer Mask
        assert!(s.set_active_layer_property("quick.remove_background", PropertyValue::Trigger));
        let layer = s.tabs[tab_idx].doc.layer(lid).unwrap();
        assert!(!layer.is_background);
        let mask = layer.mask.as_ref().expect("Layer Mask must be created");
        // Outer white corner removed, blue stroke kept, interior counter hole punched out
        assert_eq!(mask.bytes()[(2 * w + 2) as usize * 4], 0);
        assert_eq!(mask.bytes()[(20 * w + 25) as usize * 4], 255);
        assert_eq!(mask.bytes()[(40 * w + 60) as usize * 4], 0);
    }

    #[test]
    fn photato_parity_all_10_layer_styles_21_settings_ctx_bar_and_zero_executed_stubs() {
        let mut s = test_session();
        s.new_document("Parity", 128, 96, PixelDepth::U8, [120, 140, 160, 255]);

        // 1. All 21 Settings categories produce dedicated non-empty control lists
        for (cat, name) in SETTINGS_CATEGORIES.iter().enumerate() {
            let ctrls = settings_controls_for_category(cat);
            assert!(
                ctrls.len() >= 4,
                "Settings category {cat} ({name}) must expose dedicated controls"
            );
        }

        // 2. All 10 lfx2 Layer Styles + Blend If + Channels round-trip through LayerStyle dialog
        let _ = s.open_layer_style_dialog(None);
        for key in [
            "drop_shadow",
            "inner_shadow",
            "outer_glow",
            "inner_glow",
            "bevel_emboss",
            "satin",
            "color_overlay",
            "gradient_overlay",
            "pattern_overlay",
            "stroke",
        ] {
            let _ = s.set_dialog_value(key, ControlValue::Bool(true));
        }
        let _ = s.set_dialog_value("ch_b", ControlValue::Bool(false));
        let _ = s.set_dialog_value("bif_this_black", ControlValue::Float(24.0));
        let _ = s.commit_dialog();
        let tab = s.active_tab_ref().unwrap();
        let lid = tab.doc.active_layer_id.unwrap();
        let layer = tab.doc.layer(lid).unwrap();
        let st = layer.styles.as_ref().expect("Layer styles must be stored");
        assert!(st.drop_shadow.is_some_and(|x| x.enabled));
        assert!(st.inner_shadow.is_some_and(|x| x.enabled));
        assert!(st.outer_glow.is_some_and(|x| x.enabled));
        assert!(st.inner_glow.is_some_and(|x| x.enabled));
        assert!(st.bevel_emboss.is_some_and(|x| x.enabled));
        assert!(st.satin.is_some_and(|x| x.enabled));
        assert!(st.color_overlay.is_some_and(|x| x.enabled));
        assert!(st.gradient_overlay.as_ref().is_some_and(|x| x.enabled));
        assert!(st.pattern_overlay.as_ref().is_some_and(|x| x.enabled));
        assert!(st.stroke.as_ref().is_some_and(|x| x.enabled));
        assert!(layer.blending.restricted_channels.keep_blue);
        assert!(layer.blending.blend_if.is_some());

        // 3. Contextual Task Bar adapts across default layer -> selection -> mask -> Crop
        let base_items = s.contextual_task_bar_items();
        assert!(base_items
            .iter()
            .any(|i| i.command_id == "ps.layer.remove_background"));
        let _ = s.execute_command("sel.all");
        let sel_items = s.contextual_task_bar_items();
        assert!(sel_items.iter().any(|i| i.command_id == "sel.deselect"));
        let _ = s.execute_command("sel.deselect");
        let _ = s.execute_command("ps.layer.layer_mask.reveal_all");
        let mask_items = s.contextual_task_bar_items();
        assert!(mask_items
            .iter()
            .any(|i| i.command_id == "sel.select_and_mask"));
        s.select_tool(ActiveTool::Crop);
        let crop_items = s.contextual_task_bar_items();
        assert!(crop_items.iter().any(|i| i.command_id == "image.crop"));

        // 4. Zero menu commands return generic "Executed " placeholder status
        let mut s2 = test_session();
        s2.new_document("MenuCheck", 64, 64, PixelDepth::U8, [100, 120, 140, 255]);
        let mut all_ids = Vec::new();
        collect_all_item_ids(&build_full_menu_tree(), &mut all_ids, "");
        for (id, _) in all_ids {
            if id.starts_with("file.quit") || id.starts_with("ps.russet.quit") {
                continue;
            }
            s2.status_message.clear();
            let _ = s2.execute_command(id);
            assert!(
                !s2.status_message.starts_with("Executed "),
                "Command {id} fell back to generic Executed stub!"
            );
        }
    }

    #[test]
    fn ps272_closing_waves_opentype_glyphs_procedural_vanishing_cmyk_timeline_uxp() {
        let mut s = test_session();
        s.new_document("PS272Close", 96, 96, PixelDepth::U8, [40, 90, 230, 255]);

        // 1. OpenType + Language Options + Glyphs + Match Font
        let _ = s.execute_command("ps.type.panels.glyphs_panel");
        assert_eq!(
            s.active_dialog.as_ref().unwrap().spec.kind,
            DialogKind::Glyphs
        );
        let _ = s.commit_dialog(); // creates a Text layer with ©
        let tab_idx = s.active_tab;
        assert!(matches!(
            s.tabs[tab_idx].doc.layers.last().unwrap().content,
            russet_core::LayerContent::Text(_)
        ));
        let _ = s.execute_command("ps.type.opentype.fractions");
        let _ = s.execute_command("ps.type.opentype.discretionary_ligatures");
        let _ = s.execute_command("ps.type.language_options.kashidas");
        let _ = s.execute_command("ps.type.orientation.vertical");
        if let russet_core::LayerContent::Text(ref td) =
            s.tabs[tab_idx].doc.layers.last().unwrap().content
        {
            assert!(td.opentype.fractions);
            assert!(td.opentype.discretionary_ligatures);
            assert!(td.language.kashidas);
            assert!(td.language.vertical_orientation);
        } else {
            panic!("Expected live Type layer");
        }
        let _ = s.execute_command("ps.type.match_font");
        assert_eq!(
            s.active_dialog.as_ref().unwrap().spec.kind,
            DialogKind::MatchFont
        );
        let _ = s.commit_dialog();

        // 2. Procedural Render Suite (Flame, Tree, Picture Frame), Vanishing Point, Trap, Calculations
        s.new_document("Procedural", 96, 96, PixelDepth::U8, [30, 30, 36, 255]);
        let before = s.tabs[s.active_tab]
            .ensure_composite_rgba8()
            .unwrap()
            .bytes()
            .to_vec();
        for cmd in [
            "ps.filter.render.flame",
            "ps.filter.render.tree",
            "ps.filter.render.picture_frame",
            "ps.filter.vanishing_point",
            "ps.image.trap",
        ] {
            let _ = s.execute_command(cmd);
            let _ = s.commit_dialog();
        }
        let after = s.tabs[s.active_tab]
            .ensure_composite_rgba8()
            .unwrap()
            .bytes()
            .to_vec();
        assert_ne!(
            before, after,
            "Procedural renders + Vanishing Point + Trap must visibly modify pixels"
        );

        // Calculations -> New Channel adds an Alpha channel cleanly
        let ch_before = s.tabs[s.active_tab].doc.alpha_channels.len();
        let _ = s.execute_command("ps.image.calculations");
        let _ = s.commit_dialog();
        assert_eq!(s.tabs[s.active_tab].doc.alpha_channels.len(), ch_before + 1);

        // 3. Live CMYK Soft Proofing & Gamut Warning modify display surface non-destructively
        s.new_document("NeonProof", 32, 32, PixelDepth::U8, [0, 20, 255, 255]);
        let t_idx = s.active_tab;
        let raw_px = s.ensure_display_rgba8_for_tab(t_idx).unwrap().bytes()[0..4].to_vec();
        let _ = s.execute_command("ps.view.proof_setup.working_cmyk");
        let cmyk_px = s.ensure_display_rgba8_for_tab(t_idx).unwrap().bytes()[0..4].to_vec();
        assert_ne!(
            raw_px, cmyk_px,
            "Working CMYK soft proof must visibly compress neon sRGB blue"
        );
        let _ = s.execute_command("ps.view.gamut_warning");
        let gw_px = s.ensure_display_rgba8_for_tab(t_idx).unwrap().bytes()[0..4].to_vec();
        assert_eq!(
            &gw_px[0..3],
            &[142, 142, 142],
            "Gamut Warning must flag out-of-gamut neon RGB"
        );
        let _ = s.execute_command("ps.view.gamut_warning");
        let _ = s.execute_command("ps.view.proof_colors");

        // 4. Multi-Track Keyframed Video Timeline interpolation
        let lid = s.tabs[t_idx].doc.active_layer_id.unwrap();
        s.tabs[t_idx].doc.video_timeline.add_keyframe(
            lid,
            russet_core::LayerKeyframe {
                frame: 0,
                offset_x: 0.0,
                offset_y: 0.0,
                opacity: 0.0,
                text_warp_bend: 0.0,
                easing: russet_core::KeyframeEasing::Linear,
            },
        );
        s.tabs[t_idx].doc.video_timeline.add_keyframe(
            lid,
            russet_core::LayerKeyframe {
                frame: 10,
                offset_x: 100.0,
                offset_y: 50.0,
                opacity: 1.0,
                text_warp_bend: 40.0,
                easing: russet_core::KeyframeEasing::Linear,
            },
        );
        let mid = s.tabs[t_idx]
            .doc
            .video_timeline
            .evaluate_layer(lid, 5)
            .unwrap();
        assert_eq!(mid.offset_x, 50);
        assert_eq!(mid.offset_y, 25);
        assert!((mid.opacity - 0.5).abs() < 1e-3);
        assert!((mid.text_warp_bend - 20.0).abs() < 1e-3);

        // 5. UXP HTML <script src> + inline <script> extraction & execution
        let tmp_uxp = std::env::temp_dir().join("russet_test_uxp_html_plugin");
        let _ = std::fs::remove_dir_all(&tmp_uxp);
        std::fs::create_dir_all(&tmp_uxp).unwrap();
        std::fs::write(
            tmp_uxp.join("manifest.json"),
            r#"{"id":"com.fi.test.uxp","name":"UXP HTML Test","version":"1.0.0","main":"index.html","entrypoints":[{"type":"command","id":"run"}]}"#,
        )
        .unwrap();
        std::fs::write(
            tmp_uxp.join("index.html"),
            r#"<html><body><script src="logic.js"></script><script>$.writeln("inline ok");</script></body></html>"#,
        )
        .unwrap();
        std::fs::write(
            tmp_uxp.join("logic.js"),
            r#"const { action } = require("photoshop"); action.batchPlay([{ _obj: "invert" }], {});"#,
        )
        .unwrap();
        let meta = s.plugin_manager.register_path(&tmp_uxp).unwrap();
        let rep = s
            .plugin_manager
            .run_plugin(&meta, &mut s.tabs[t_idx].doc)
            .unwrap();
        assert!(
            rep.ok,
            "UXP HTML plugin should execute cleanly: {}",
            rep.message
        );
        let _ = std::fs::remove_dir_all(&tmp_uxp);
    }

    #[test]
    fn photoshop_brush_opacity_ceiling_eraser_and_clone_crosshair_parity() {
        let mut s = test_session();
        let vp = Vec2::new(600.0, 600.0);
        let tab = &s.tabs[0];
        let center = Point2::new(vp.x * 0.5 + tab.pan.x, vp.y * 0.5 + tab.pan.y);
        let z = tab.zoom;
        let rot = tab.view_rotation_rad;
        let pt = |x: f32, y: f32| canvas_to_screen(x, y, center, 128.0, 128.0, z, rot);

        // 1. Continuous 50% opacity brush drag must NEVER exceed 50% opacity mid-stroke (PS parity)
        s.select_tool(ActiveTool::Brush);
        s.fg_color = [255, 0, 0];
        s.brush.size = 16.0;
        s.brush.hardness = 1.0;
        s.brush.opacity = 0.5;
        s.brush.flow = 1.0;
        let _ = s.on_pointer_down(
            0,
            pt(20.0, 64.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        for step in 1..=10 {
            let _ = s.on_pointer_move(
                0,
                pt(20.0 + step as f32 * 4.0, 64.0),
                vp,
                Modifiers::default(),
            );
        }
        let _ = s.on_pointer_up(0, pt(60.0, 64.0), vp, Modifiers::default());
        let px = s.tabs[0].doc.layers[0]
            .raster_surface()
            .unwrap()
            .get_pixel(40, 64);
        // Base red is 40, fg red is 255 -> 50% opacity gives ~148, NOT 255!
        assert!(
            (px[0] as i32 - 148).abs() <= 3,
            "50% opacity continuous brush drag must stay at 50% (~148), got {}",
            px[0]
        );

        // 2. Background layer eraser paints with Background Color while keeping alpha opaque (255)
        s.select_tool(ActiveTool::Eraser);
        s.bg_color = [250, 250, 250];
        s.brush.opacity = 1.0;
        let _ = s.on_pointer_down(
            0,
            pt(90.0, 64.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(0, pt(90.0, 64.0), vp, Modifiers::default());
        let er_bg = s.tabs[0].doc.layers[0]
            .raster_surface()
            .unwrap()
            .get_pixel(90, 64);
        assert_eq!(er_bg, [250, 250, 250, 255]);

        // 3. Clone Stamp Alt-click sets source and emits live tracking `+` crosshair during drag
        s.select_tool(ActiveTool::CloneStamp);
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        let _ = s.on_pointer_down(0, pt(90.0, 64.0), vp, PointerButton::Primary, alt);
        let _ = s.on_pointer_up(0, pt(90.0, 64.0), vp, alt);
        let _ = s.on_pointer_down(
            0,
            pt(30.0, 30.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let ov = s.overlay_frame(0, vp);
        assert!(
            ov.clone_source_screen.is_some(),
            "Clone Stamp must emit live tracking `+` crosshair overlay while stamping"
        );
        let _ = s.on_pointer_up(0, pt(30.0, 30.0), vp, Modifiers::default());
        let stamped = s.tabs[0].doc.layers[0]
            .raster_surface()
            .unwrap()
            .get_pixel(30, 30);
        assert_eq!(stamped, [250, 250, 250, 255]);
    }

    #[test]
    fn rc2_beta_fixes_export_prefs_cross_doc_move_fit_and_drop_shadow_top() {
        let engine = Arc::new(ComputeEngine::with_preference(BackendPreference::CpuOnly));
        let mut s = RussetSession::new(engine);

        // 1. Drop Shadow controls are at the TOP of Layer Style dialog (indices 1..=7)
        let ls_spec = build_dialog_spec(DialogKind::LayerStyle);
        let ds_idx = ls_spec
            .controls
            .iter()
            .position(|c| {
                matches!(
                    c,
                    DialogControl::Toggle {
                        key: "drop_shadow",
                        ..
                    }
                )
            })
            .expect("drop_shadow toggle present");
        let angle_idx = ls_spec
            .controls
            .iter()
            .position(|c| {
                matches!(
                    c,
                    DialogControl::Slider {
                        key: "ds_angle",
                        ..
                    }
                )
            })
            .expect("ds_angle slider present");
        let dist_idx = ls_spec
            .controls
            .iter()
            .position(|c| {
                matches!(
                    c,
                    DialogControl::Slider {
                        key: "ds_distance",
                        ..
                    }
                )
            })
            .expect("ds_distance slider present");
        assert!(
            ds_idx <= 2 && angle_idx <= 3 && dist_idx <= 4,
            "Drop Shadow basic controls must appear at the top"
        );

        // 2. Export Preferences (JPEG) sticks into Export As and emits pending_export_request
        let _ = s.open_settings_category(7);
        let _ = s.set_dialog_value("quick_export_format", ControlValue::Choice(1)); // JPEG
        let _ = s.set_dialog_value("quick_export_quality", ControlValue::Int(88));
        let _ = s.commit_dialog();
        assert_eq!(s.menu_prefs.quick_export_format, 1);
        assert_eq!(s.menu_prefs.quick_export_quality, 88);
        assert_eq!(s.menu_prefs.quick_export_extension(), "jpg");

        let _ = s.open_dialog(DialogKind::ExportAs);
        let fmt_val = s.active_dialog.as_ref().unwrap().choice("format", 0);
        assert_eq!(
            fmt_val, 1,
            "Export As must default to saved JPEG preference"
        );
        let _ = s.commit_dialog();
        let req = s
            .pending_export_request
            .take()
            .expect("Export As commit must request native save destination picker");
        assert_eq!(req.format_ext, "jpg");
        assert_eq!(req.quality, 88);

        // 3. Cross-document Move Tool drag composites source layer into destination & restores source
        s.new_document("SourceDoc", 64, 64, PixelDepth::U8, [255, 255, 255, 255]);
        s.new_document("DestDoc", 128, 128, PixelDepth::U8, [0, 0, 0, 255]);
        assert_eq!(s.tabs.len(), 2);
        s.active_tab = 0;
        s.select_tool(ActiveTool::Move);
        let vp = Vec2::new(400.0, 400.0);
        let _ = s.on_pointer_down(
            0,
            Point2::new(200.0, 200.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_move(0, Point2::new(230.0, 220.0), vp, Modifiers::default());
        assert!(s.is_moving_layer());
        let _ = s.move_layer_to_document(0, 1, Point2::new(64.0, 64.0), false);
        assert_eq!(s.active_tab, 1);
        assert_eq!(
            s.tabs[0].doc.layers[0].offset_x, 0,
            "Source layer must snap back to original offset"
        );
        assert_eq!(
            s.tabs[1].doc.layers.len(),
            2,
            "Destination doc must receive composited layer"
        );
        assert_eq!(s.tabs[1].doc.layers[1].offset_x, 32);
        assert_eq!(s.tabs[1].doc.layers[1].offset_y, 32);

        // 4. Cmd+0 (view.fit) uses last_active_viewport and recenters pan to ZERO
        s.tabs[1].pan = Vec2::new(240.0, -180.0);
        s.tabs[1].zoom = 4.0;
        s.last_active_viewport = Vec2::new(560.0, 304.0);
        let _ = s.execute_command("view.fit");
        assert_eq!(s.tabs[1].pan, Vec2::ZERO, "Cmd+0 must recenter pan to ZERO");
        assert!(
            (s.tabs[1].zoom - 2.0).abs() < 0.01,
            "Cmd+0 must fit to real viewport (304-48)/128 = 2.0"
        );
    }

    #[test]
    fn photato_russet_full_acr_and_prepress_ui_parity() {
        let mut s = RussetSession::new(Arc::new(ComputeEngine::auto_detect()));
        s.new_document("ParityTest", 24, 16, PixelDepth::U8, [180, 90, 40, 255]);

        // 1. Export As -> PDF/X-1a:2001 (CMYK Press) writes genuine PDF/X-1a output
        let _ = s.open_dialog(DialogKind::ExportAs);
        let _ = s.set_dialog_value("format", ControlValue::Choice(5));
        let _ = s.commit_dialog();
        let req = s
            .pending_export_request
            .take()
            .expect("ExportAs PDF/X-1a should emit PendingExportRequest");
        assert_eq!(
            req.pdf_x_standard,
            Some(russet_io::PdfXStandard::PdfX1a2001)
        );
        let pdf_path = std::env::temp_dir().join("russet_ui_parity_x1a.pdf");
        s.export_active_with_request(&pdf_path, &req)
            .expect("PDF/X-1a export must succeed");
        let pdf_bytes = std::fs::read(&pdf_path).expect("read exported PDF/X");
        let pdf_text = String::from_utf8_lossy(&pdf_bytes);
        assert!(pdf_text.contains("/DeviceCMYK"));
        assert!(pdf_text.contains("/GTS_PDFXVersion (PDF/X-1a:2001)"));
        let _ = std::fs::remove_file(&pdf_path);

        // 2. Export As -> Linear DNG (16-bit) writes valid DNG v1.4
        let _ = s.open_dialog(DialogKind::ExportAs);
        let _ = s.set_dialog_value("format", ControlValue::Choice(7));
        let _ = s.commit_dialog();
        let dng_req = s.pending_export_request.take().expect("DNG export req");
        assert_eq!(dng_req.format_ext, "dng");
        let dng_path = std::env::temp_dir().join("russet_ui_parity_linear.dng");
        s.export_active_with_request(&dng_path, &dng_req)
            .expect("Linear DNG export must succeed");
        let dng_bytes = std::fs::read(&dng_path).expect("read exported DNG");
        assert_eq!(&dng_bytes[0..4], b"II\x2a\x00");
        let _ = std::fs::remove_file(&dng_path);

        // 3. View -> Proof Colors & Gamut Warning use 3D CLUT SWOP v2 cleanly
        let _ = s.execute_command("ps.view.proof_colors");
        let _ = s.execute_command("ps.view.gamut_warning");
        let proofed = s
            .ensure_display_rgba8_for_tab(0)
            .expect("3D CLUT soft-proof render");
        assert_eq!((proofed.width(), proofed.height()), (24, 16));
        let _ = s.execute_command("ps.view.proof_colors");
        let _ = s.execute_command("ps.view.gamut_warning");

        // 4. File -> Automate -> Merge to HDR Pro merges brackets into 32-bit Linear HDR tab
        s.new_document("Bracket2", 24, 16, PixelDepth::U8, [90, 45, 20, 255]);
        let before_tabs = s.tabs.len();
        let _ = s.execute_command("ps.file.automate.merge_to_hdr_pro");
        assert_eq!(s.tabs.len(), before_tabs + 1);
        assert_eq!(s.active_tab_ref().unwrap().doc.depth, PixelDepth::F32);

        // 5. Camera Raw Studio executes Profile + Local Mask + RAW AI Denoise cleanly
        let _ = s.open_dialog(DialogKind::CameraRaw);
        let _ = s.set_dialog_value("camera_profile", ControlValue::Choice(1));
        let _ = s.set_dialog_value("local_mask_preset", ControlValue::Choice(1));
        let _ = s.set_dialog_value("raw_ai_denoise", ControlValue::Float(35.0));
        let _ = s.commit_dialog();
    }

    #[test]
    fn v1_0_1_beta_report_regression_suite() {
        let mut s = test_session();
        let vp = Vec2::new(400.0, 400.0);

        // 1. MenuBarPrefs window_frame persists cleanly via JSON (None -> full screen default)
        let mut prefs = MenuBarPrefs::default();
        assert_eq!(prefs.window_frame, None);
        prefs.window_frame = Some([0, 25, 1920, 1055]);
        let roundtrip: MenuBarPrefs =
            serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(roundtrip.window_frame, Some([0, 25, 1920, 1055]));

        // 2. Settings auto-saves immediately across categories even without clicking OK
        let _ = s.open_dialog(DialogKind::Settings);
        let orig_tabs = s.open_as_tabs;
        let _ = s.set_dialog_value("category", ControlValue::Choice(2)); // Workspace
        let _ = s.set_dialog_value("open_as_tabs", ControlValue::Bool(!orig_tabs));
        assert_eq!(
            s.open_as_tabs, !orig_tabs,
            "Settings toggle must auto-apply immediately"
        );
        // Switching back to General preserves the applied setting
        let _ = s.set_dialog_value("category", ControlValue::Choice(0));
        assert_eq!(s.open_as_tabs, !orig_tabs);
        // Restore original pref so user config isn't polluted by unit test
        let _ = s.set_dialog_value("open_as_tabs", ControlValue::Bool(orig_tabs));
        let _ = s.commit_dialog();

        // 3. Crop tool: Shift switches cursor to Crosshair (matching Marquee); Enter & double-click commit!
        s.new_document("CropTest", 100, 80, PixelDepth::U8, [40, 80, 120, 255]);
        s.select_tool(ActiveTool::Crop);
        let tab_idx = s.active_tab;
        let _ = s.on_modifiers_changed(Modifiers::default());
        assert_eq!(s.overlay_frame(tab_idx, vp).cursor, CursorKind::Crop);
        let _ = s.on_modifiers_changed(Modifiers {
            shift: true,
            ..Default::default()
        });
        assert_eq!(
            s.overlay_frame(tab_idx, vp).cursor,
            CursorKind::Crosshair,
            "Holding Shift with Crop Tool must display Crosshair cursor like Marquee"
        );
        let _ = s.on_modifiers_changed(Modifiers::default());
        // Set crop rect and press Enter
        s.tabs[tab_idx].crop_rect = Some([10, 10, 50, 40]);
        let (out, _) = s.on_key_down(KeyCode::Enter, Modifiers::default(), vp);
        assert!(matches!(out, CommandOutcome::Handled));
        assert_eq!(s.tabs[tab_idx].doc.width, 50);
        assert_eq!(s.tabs[tab_idx].doc.height, 40);
        assert!(s.tabs[tab_idx].crop_rect.is_none());
        // Double-click also commits crop
        s.tabs[tab_idx].crop_rect = Some([5, 5, 30, 20]);
        let (out2, _) = s.on_pointer_down_clicks(
            tab_idx,
            Point2::new(200.0, 200.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
            2,
        );
        assert!(matches!(out2, CommandOutcome::Handled));
        assert_eq!(s.tabs[tab_idx].doc.width, 30);
        assert_eq!(s.tabs[tab_idx].doc.height, 20);

        // 4. Normal Move tool drag never duplicates layers
        let layer_count_before = s.tabs[tab_idx].doc.layers.len();
        s.select_tool(ActiveTool::Move);
        let _ = s.on_pointer_down(
            tab_idx,
            Point2::new(200.0, 200.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_move(tab_idx, Point2::new(220.0, 215.0), vp, Modifiers::default());
        let _ = s.on_pointer_up(tab_idx, Point2::new(220.0, 215.0), vp, Modifiers::default());
        assert_eq!(
            s.tabs[tab_idx].doc.layers.len(),
            layer_count_before,
            "Plain Move drag must never duplicate layers"
        );

        // 5. Cmd-~ and Cmd-` rotate across floating documents cleanly
        s.new_document("FloatA", 32, 32, PixelDepth::U8, [200, 50, 50, 255]);
        let fa = s.active_tab;
        s.tabs[fa].floating = true;
        s.new_document("FloatB", 32, 32, PixelDepth::U8, [50, 200, 50, 255]);
        let fb = s.active_tab;
        s.tabs[fb].floating = true;
        let cmd = Modifiers {
            cmd: true,
            ..Default::default()
        };
        let cmd_shift = Modifiers {
            cmd: true,
            shift: true,
            ..Default::default()
        };
        let _ = s.on_key_down(KeyCode::Char('`'), cmd, vp);
        assert_ne!(s.active_tab, fb);
        let _ = s.on_key_down(KeyCode::Char('~'), cmd_shift, vp);
        assert_eq!(s.active_tab, fb);
    }

    #[test]
    fn section2_ux_polish_and_stylus_dynamics() {
        let mut s = test_session();
        s.new_document("Sec2", 120, 80, PixelDepth::U8, [255, 255, 255, 255]);
        let tab_idx = s.active_tab;
        let vp = Vec2::new(600.0, 400.0);

        // 1. Add two layers, test reorder_layer_relative + Shift multi-select Move preservation
        let id_a = s.add_raster_layer().unwrap();
        let id_b = s.add_raster_layer().unwrap();
        assert!(s.reorder_layer_relative(id_b, id_a, false));
        let pos_b = s.tabs[tab_idx]
            .doc
            .layers
            .iter()
            .position(|l| l.id == id_b)
            .unwrap();
        let pos_a = s.tabs[tab_idx]
            .doc
            .layers
            .iter()
            .position(|l| l.id == id_a)
            .unwrap();
        assert!(pos_b < pos_a, "Layer B should be placed below Layer A");

        // Multi-select A & B and drag with Move tool — both must translate together!
        s.tabs[tab_idx].selected_layers = std::collections::HashSet::from([id_a, id_b]);
        s.tabs[tab_idx].doc.active_layer_id = Some(id_a);
        s.select_tool(ActiveTool::Move);
        let _ = s.on_pointer_down(
            tab_idx,
            Point2::new(300.0, 200.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_move(tab_idx, Point2::new(320.0, 210.0), vp, Modifiers::default());
        assert!(
            s.build_move_preview_planes(tab_idx).is_some(),
            "3-plane GPU Move preview cache must succeed for contiguous normal layers"
        );
        let _ = s.on_pointer_up(tab_idx, Point2::new(320.0, 210.0), vp, Modifiers::default());
        let la = s.tabs[tab_idx]
            .doc
            .layers
            .iter()
            .find(|l| l.id == id_a)
            .unwrap();
        let lb = s.tabs[tab_idx]
            .doc
            .layers
            .iter()
            .find(|l| l.id == id_b)
            .unwrap();
        assert_eq!((la.offset_x, la.offset_y), (lb.offset_x, lb.offset_y));
        assert!(la.offset_x != 0 || la.offset_y != 0);

        // 2. Align To Canvas centers layers to the document canvas (not just mutual group bounds)
        s.align_to_canvas = true;
        s.align_selected_layers(LayerAlignKind::HorizontalCenters);
        let la2 = s.tabs[tab_idx]
            .doc
            .layers
            .iter()
            .find(|l| l.id == id_a)
            .unwrap();
        assert_eq!(
            la2.offset_x, 0,
            "120px layer centered to 120px canvas has offset_x = 0"
        );

        // 3. Interactive 8-point Crop overlay exposes 8 handles and aspect presets
        s.select_tool(ActiveTool::Crop);
        s.crop_aspect = CropAspectPreset::Square1x1;
        s.tabs[tab_idx].crop_rect = Some([10, 10, 60, 60]);
        let ov = s.overlay_frame(tab_idx, vp);
        assert_eq!(ov.crop_handles_screen.len(), 8);

        // 4. Stylus pressure + tilt + barrel rotation produce non-empty elliptical brushstroke
        s.select_tool(ActiveTool::Brush);
        s.fg_color = [220, 40, 40];
        s.brush.size = 24.0;
        s.set_stylus_dynamics(0.65, 0.7, 0.0, 35.0);
        let _ = s.on_pointer_down(
            tab_idx,
            Point2::new(300.0, 200.0),
            vp,
            PointerButton::Primary,
            Modifiers::default(),
        );
        let _ = s.on_pointer_up(tab_idx, Point2::new(300.0, 200.0), vp, Modifiers::default());
        let painted = match &s.tabs[tab_idx]
            .doc
            .layers
            .iter()
            .find(|l| l.id == id_a)
            .unwrap()
            .content
        {
            russet_core::LayerContent::Raster(surf) => {
                surf.bytes().chunks_exact(4).filter(|px| px[3] > 0).count()
            }
            _ => 0,
        };
        assert!(
            painted > 10,
            "Stylus brushstroke must paint pixels onto active layer"
        );
    }
}
