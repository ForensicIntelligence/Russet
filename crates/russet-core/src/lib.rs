//! Core document model, multi-depth/tiled `Surface`, all 27 Photoshop blend modes,
//! `Blend If`, `Knockout`, and RAM-scaled Undo history for Russet (Photato on Rust).

pub mod atn;
pub mod blend_options;
pub mod color;
pub mod comps_timeline;
pub mod document;
pub mod gradient;
pub mod history;
pub mod layer_styles;
pub mod smart_object;
pub mod surface;
pub mod text;
pub mod vector;

pub use atn::{
    AtnAction, AtnActionSet, AtnParseError, AtnStep, PsDescriptor, PsReference, PsValue,
};
pub use blend_options::{
    BlendIfBand, BlendIfChannel, BlendIfRange, BlendIfSettings, ChannelRestrictions,
    LayerBlendingOptions, LayerKnockout, MaskProperties,
};
pub use color::{
    linear_to_srgb, ps_normalized_from_working, ps_opacity_working, ps_u16_from_working,
    ps_working_from_f32, ps_working_from_u16, ps_working_luma_f32, ps_working_luma_f32_exact,
    ps_working_luma_int, srgb_to_linear, unit, BlendMode, ColorEncoding, ColorMode, EngineMode,
    Pixel, PixelDepth,
};
pub use comps_timeline::{
    AnimationFrame, BrushDynamicsSpec, BrushSymmetryMode, EvaluatedLayerTrack, KeyframeEasing,
    LayerComp, LayerCompEntry, LayerKeyframe, TimelineAudioTrack, VideoLayerTrack, VideoTimeline,
    VideoTransition, VideoTransitionKind,
};
pub use document::{
    AdjustmentSpec, AlphaChannel, Artboard, Document, Guide, Layer, LayerContent, LayerId,
    LayerLocks, SelectionMask,
};
pub use gradient::{
    GradientColorStop, GradientDefinition, GradientFillSpec, GradientInterpolationMethod,
    GradientOpacityStop, GradientStyleKind, NoiseColorModel, NoiseGradientSpec,
};
pub use history::{
    recommended_history_byte_limit, HistoryEntry, HistorySnapshot, HistoryStack,
    HISTORY_SCRATCH_CHUNK_BYTES, MAX_AUTO_HISTORY_BYTES, MIN_AUTO_HISTORY_BYTES,
};
pub use layer_styles::{
    BevelEmbossStyle, BevelStyle, BevelTechnique, ColorOverlayStyle, DropShadowStyle,
    GradientOverlayKind, GradientOverlayStyle, InnerGlowStyle, InnerShadowStyle, LayerStyleSpec,
    OuterGlowStyle, PatternOverlayStyle, SatinStyle, StrokePosition, StrokeStyle,
};
pub use smart_object::{AffineTransform, SmartFilterEntry, SmartObjectData, SmartObjectSource};
pub use surface::{
    NativeChannelPlanes, PagedSurface, PixelStorage, Surface, TileCoord, MAX_CANVAS_DIMENSION,
    MAX_DENSE_PIXELS, TILE_SIZE,
};
pub use text::{
    OpenTypeFeatures, TextAlignment, TextLayerData, TextWarp, TextWarpStyle, TypeLanguageOptions,
};
pub use vector::{
    BezierKnot, PathBooleanOp, StrokeAlign, StrokeCap, StrokeJoin, SubPath, VectorFill,
    VectorMaskData, VectorPath, VectorShapeData, VectorStroke,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_round_trip_all_depths() {
        let mut s8 = Surface::filled(4, 3, [10, 20, 30, 255]);
        assert_eq!(s8.pixel_count(), 12);
        assert_eq!(s8.get_pixel(2, 1), [10, 20, 30, 255]);
        s8.set_pixel(2, 1, [200, 150, 100, 255]);
        assert_eq!(s8.get_pixel(2, 1), [200, 150, 100, 255]);

        let s16 = s8.converted(PixelDepth::U16, ColorEncoding::SRgb);
        assert_eq!(s16.depth(), PixelDepth::U16);
        assert_eq!(s16.get_pixel(2, 1), [200, 150, 100, 255]);

        let s32 = s16.converted(PixelDepth::F32, ColorEncoding::LinearRgb);
        assert_eq!(s32.depth(), PixelDepth::F32);
        let back8 = s32.converted(PixelDepth::U8, ColorEncoding::SRgb);
        assert_eq!(back8.get_pixel(2, 1), [200, 150, 100, 255]);
    }

    #[test]
    fn paged_surface_handles_300k_sparse_canvas_with_single_tile() {
        let mut huge = PagedSurface::new(
            300_000,
            300_000,
            PixelDepth::U8,
            ColorEncoding::SRgb,
            Pixel::WHITE,
        )
        .unwrap();
        assert_eq!(huge.resident_tile_count(), 0);
        assert_eq!(huge.get_pixel_f32(299_999, 299_999), Pixel::WHITE);

        huge.set_pixel_f32(10, 20, Pixel::new(1.0, 0.0, 0.0, 1.0));
        huge.set_pixel_f32(299_999, 299_999, Pixel::new(0.0, 0.0, 1.0, 1.0));
        assert_eq!(huge.resident_tile_count(), 2);
        assert_eq!(huge.get_pixel_f32(10, 20), Pixel::new(1.0, 0.0, 0.0, 1.0));
        assert_eq!(
            huge.get_pixel_f32(299_999, 299_999),
            Pixel::new(0.0, 0.0, 1.0, 1.0)
        );
        // Copy-on-write clone shares Arc tiles until mutated
        let mut cloned = huge.clone();
        cloned.set_pixel_f32(10, 20, Pixel::BLACK);
        assert_eq!(huge.get_pixel_f32(10, 20), Pixel::new(1.0, 0.0, 0.0, 1.0));
        assert_eq!(cloned.get_pixel_f32(10, 20), Pixel::BLACK);
    }

    #[test]
    fn blend_mode_27_psd_keys_round_trip() {
        assert_eq!(BlendMode::ALL.len(), 27);
        for (idx, mode) in BlendMode::ALL.into_iter().enumerate() {
            assert_eq!(mode as u32, idx as u32);
            assert_eq!(BlendMode::from_u32(idx as u32), Some(mode));
            assert_eq!(BlendMode::from_psd_key(mode.psd_key()), Some(mode));
        }
    }

    #[test]
    fn history_arc_deduplication_and_undo_redo() {
        let mut doc = Document::new("Test", 64, 64);
        let bg = doc.add_background_layer(Surface::filled(64, 64, [255, 255, 255, 255]));
        let mut history = HistoryStack::with_limits("Open", doc.clone(), 50, 256 * 1024);
        let base_bytes = history.deduplicated_resident_bytes();
        assert_eq!(base_bytes, 64 * 64 * 4);

        // Mutating only layer metadata shares the exact same Arc<Surface> (0 extra pixel bytes!)
        doc.layer_mut(bg).unwrap().opacity = 0.5;
        doc.revision += 1;
        history.push("Opacity 50%", doc.clone());
        assert_eq!(history.deduplicated_resident_bytes(), base_bytes);
        assert_eq!(history.len(), 2);

        // Mutating pixels allocates a new copy-on-write Surface
        doc.layer_mut(bg)
            .unwrap()
            .raster_surface_mut()
            .unwrap()
            .set_pixel(0, 0, [0, 0, 0, 255]);
        doc.revision += 1;
        history.push("Paint Pixel", doc);
        assert_eq!(history.deduplicated_resident_bytes(), base_bytes * 2);

        assert_eq!(
            history
                .undo()
                .unwrap()
                .layer(bg)
                .unwrap()
                .raster_surface()
                .unwrap()
                .get_pixel(0, 0),
            [255, 255, 255, 255]
        );
        assert_eq!(
            history
                .redo()
                .unwrap()
                .layer(bg)
                .unwrap()
                .raster_surface()
                .unwrap()
                .get_pixel(0, 0),
            [0, 0, 0, 255]
        );
    }

    #[test]
    fn ps_working_grid_u16_round_trip_bounds() {
        assert_eq!(ps_working_from_u16(0), 0);
        assert_eq!(ps_working_from_u16(65_535), 32_768);
        assert_eq!(ps_u16_from_working(0), 0);
        assert_eq!(ps_u16_from_working(32_768), 65_535);
        assert_eq!(ps_working_luma_int(255, 255, 255), 255);
        assert_eq!(ps_working_luma_int(32_768, 32_768, 32_768), 32_768);
    }
}
