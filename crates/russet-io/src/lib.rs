//! Complete File Format Interchange & ICC Color Management for Russet (`Photato on Rust`).
//!
//! Supported formats (100% pure Rust, zero C/C++ build dependencies):
//! - **Adobe Photoshop PSD (v1) & PSB (v2 Large Document):** Layered read/write across 8/16/32-bit
//!   RGB, Grayscale, CMYK, and Lab; Raw, PackBits, ZIP, and ZIP-with-Prediction compression; nested
//!   Pass-Through/Isolated groups, masks, clipping, Blend If, Knockout, Fill Opacity, locks, DPI,
//!   Guides, ICC profiles, Solid Fill, Adjustment layers, and merged composite previews.
//! - **Native `.photato` / `.russet` Archive:** Bit-for-bit lossless ZIP container preserving 100%
//!   of the `Document` graph + embedded preview & ICC profile.
//! - **Standard, Print & HDR Rasters:** `PNG` (8/16-bit + `iCCP` + `pHYs` DPI), `JPEG`, `TIFF`
//!   (8/16/32-bit RGB, Grayscale & CMYK), `WebP`, `OpenEXR` (32-bit float linear HDR preserving
//!   negative & `> 1.0` highlights), `BMP`, `GIF`, and `PDF 1.4` export.
//! - **ICC Color Management:** v2/v4 profile parser/validator/generator + Bradford D50 working-space
//!   conversions (`sRGB`, `Display P3`, `Adobe RGB 1998`, `ProPhoto RGB`, `Linear sRGB`, `Gray 2.2`,
//!   `Dot Gain 20%`, `SWOP CMYK v2`).
//! - **Photoshop Presets:** `.aco` & `.ase` swatch interchange.

pub mod dcp_profile;
pub mod dng_writer;
pub mod error;
pub mod icc;
pub mod luts;
pub mod photato;
pub mod photato_swift;
pub mod presets;
pub mod psd;
pub mod psd_tags;
pub mod raster;
pub mod xmp_sidecar;

use std::fs;
use std::path::Path;
use std::sync::Arc;

use russet_core::{Document, Surface};

pub use dcp_profile::{
    apply_dcp_profile, parse_dcp_profile, BuiltinCameraProfile, DngCameraProfile,
};
pub use dng_writer::encode_linear_dng;
pub use xmp_sidecar::{
    parse_camera_raw_xmp, write_camera_raw_xmp, CameraRawXmpSidecar, XmpLocalMaskGroup,
    XmpMaskCombine, XmpMaskComponent, XmpMaskKind,
};
pub use error::{IoError, IoResult};
pub use icc::{
    build_cmyk_clut_icc, build_icc_v2_profile, convert_surface_icc_bytes, convert_surface_profile,
    identify_working_space, parse_icc_profile, simulate_cmyk_overprint, soft_proof_surface,
    validate_working_rgb_icc, ParsedIccProfile, PressProfile, RenderingIntent, SoftProofOptions,
    WorkingSpace,
};
pub use luts::{
    apply_color_lut, encode_cube_lut, parse_3dl_lut, parse_cube_lut, parse_lut_auto, ColorLut,
};
pub use photato::{decode_photato, encode_photato, PHOTATO_ARCHIVE_VERSION};
pub use photato_swift::{decode_swift_photato, is_swift_photato_archive};
pub use presets::{
    decode_abr, decode_aco, decode_ase, decode_grd, decode_pat, encode_abr, encode_aco, encode_ase,
    encode_grd, encode_pat, BrushPreset, ColorSwatch, GradientPreset, GradientStop, PatternPreset,
};
pub use psd::{
    decode_psd, encode_psd, packbits_decode_row, packbits_encode_row, PsdCompression, PsdVersion,
    PsdWriteOptions,
};
pub use raster::{
    blend_video_transition, decode_camera_raw, decode_exr, decode_heif_or_avif, decode_jxl,
    decode_png, decode_raw_linear_f32, decode_standard, decode_tiff, decode_video_frames,
    encode_animated_gif, encode_exr, encode_heif_or_avif, encode_jpeg, encode_pdf, encode_pdf_x,
    encode_png, encode_raster, encode_tiff, encode_video_frames,
    encode_video_with_transitions_and_audio, encode_webp, DecodedRaster, ImageFormat,
    PdfXExportOptions, PdfXStandard, RasterEncodeOptions,
};

/// Opens any supported document or raster file from disk into a `Document`.
/// Automatically loads and applies an adjacent `.xmp` Camera Raw sidecar when opening RAW files.
pub fn open_document(path: impl AsRef<Path>) -> IoResult<Document> {
    let path = path.as_ref();
    let bytes = fs::read(path)?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled");
    let mut doc = open_document_bytes(&bytes, name, Some(path))?;
    if ImageFormat::detect(&bytes, Some(path)) == Some(ImageFormat::CameraRaw) {
        let xmp_path = path.with_extension("xmp");
        if let Ok(xmp_xml) = fs::read_to_string(&xmp_path) {
            if let Ok(sidecar) = parse_camera_raw_xmp(&xmp_xml) {
                if let Some(layer) = doc.layers.first_mut() {
                    if let Some(surf) = layer.raster_surface() {
                        let developed = russet_imaging::camera_raw::develop_camera_raw(
                            surf,
                            &sidecar.params,
                        );
                        layer.content = russet_core::LayerContent::Raster(Arc::new(developed));
                    }
                }
            }
        }
    }
    Ok(doc)
}

/// Opens any supported document or raster format from in-memory bytes into a `Document`.
pub fn open_document_bytes(
    bytes: &[u8],
    name: impl Into<String>,
    path_hint: Option<&Path>,
) -> IoResult<Document> {
    let fmt = ImageFormat::detect(bytes, path_hint)
        .ok_or_else(|| IoError::Unsupported("unrecognized image or document format".into()))?;
    match fmt {
        ImageFormat::Photato => decode_photato(bytes),
        ImageFormat::Psd | ImageFormat::Psb => decode_psd(bytes, name),
        ImageFormat::Video => {
            let frames = decode_video_frames(bytes, 60)?;
            let first = &frames[0];
            let mut doc = Document::new(name, first.width(), first.height());
            for (i, frame) in frames.into_iter().enumerate() {
                let id = doc.add_raster_layer(format!("Frame {}", i + 1), frame, None);
                if i == 0 {
                    doc.active_layer_id = Some(id);
                }
            }
            Ok(doc)
        }
        raster_fmt => {
            let decoded = decode_standard(bytes, raster_fmt)?;
            let s = decoded.surface;
            let mut doc = Document::new_with_format(
                name,
                s.width(),
                s.height(),
                s.color_mode(),
                s.depth(),
                s.color_encoding(),
            );
            doc.dpi = decoded.dpi;
            doc.icc_profile = decoded.icc_profile.map(Arc::new);
            doc.add_background_layer(s);
            Ok(doc)
        }
    }
}

/// Saves a `Document` to disk, selecting format automatically from the file extension.
pub fn save_document(doc: &Document, path: impl AsRef<Path>) -> IoResult<()> {
    let path = path.as_ref();
    let fmt = ImageFormat::from_path(path).ok_or_else(|| {
        IoError::Unsupported(format!(
            "unsupported output file extension: {}",
            path.display()
        ))
    })?;
    let bytes = save_document_bytes(doc, fmt)?;
    fs::write(path, bytes)?;
    Ok(())
}

/// Serializes a `Document` to bytes in the requested `ImageFormat`.
pub fn save_document_bytes(doc: &Document, fmt: ImageFormat) -> IoResult<Vec<u8>> {
    match fmt {
        ImageFormat::Photato => encode_photato(doc),
        ImageFormat::Psd => encode_psd(
            doc,
            PsdWriteOptions {
                version: PsdVersion::Psd,
                compression: PsdCompression::PackBits,
            },
        ),
        ImageFormat::Psb => encode_psd(
            doc,
            PsdWriteOptions {
                version: PsdVersion::Psb,
                compression: PsdCompression::PackBits,
            },
        ),
        ImageFormat::Video => {
            let mut frames = Vec::new();
            for l in &doc.layers {
                if l.visible {
                    if let Some(s) = l.raster_surface() {
                        frames.push(s.clone());
                    }
                }
            }
            if frames.is_empty() {
                let flat = russet_imaging::composite_document(doc)
                    .map_err(|e| IoError::InvalidFormat(e.into()))?;
                frames.push(flat);
            }
            encode_video_frames(&frames, 24, "mp4")
        }
        raster_fmt => {
            let flat = russet_imaging::composite_document(doc)
                .map_err(|e| IoError::InvalidFormat(e.into()))?;
            encode_raster(
                &flat,
                raster_fmt,
                &RasterEncodeOptions {
                    dpi: doc.dpi,
                    icc_profile: doc.icc_profile.as_ref().map(|v| v.as_ref().clone()),
                    ..Default::default()
                },
            )
        }
    }
}

/// Convenience helper: decodes a flat image file into a single `Surface`.
pub fn open_surface(path: impl AsRef<Path>) -> IoResult<Surface> {
    let doc = open_document(path)?;
    russet_imaging::composite_document(&doc).map_err(|e| IoError::InvalidFormat(e.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use russet_core::{
        AdjustmentSpec, Artboard, BlendIfBand, BlendIfChannel, BlendIfRange, BlendIfSettings,
        BlendMode, ColorEncoding, ColorMode, Guide, LayerContent, LayerKnockout,
        NativeChannelPlanes, Pixel, PixelDepth, SelectionMask,
    };

    fn rich_test_document() -> Document {
        let mut doc = Document::new("MasterComp", 32, 24);
        doc.dpi = 300.0;
        doc.guides = vec![Guide::Horizontal(12.0), Guide::Vertical(16.5)];
        doc.icc_profile = Some(Arc::new(WorkingSpace::DisplayP3.to_icc_bytes()));
        let ab_id = doc.alloc_layer_id();
        doc.artboards.push(Artboard {
            id: ab_id,
            name: "Artboard 1".into(),
            x: 0,
            y: 0,
            width: 32,
            height: 24,
            background: Pixel::WHITE,
        });
        doc.selection = Some(Arc::new(SelectionMask::rect(32, 24, 4, 4, 12, 10)));

        let mut bg = Surface::new(32, 24);
        for y in 0..24u32 {
            for x in 0..32u32 {
                bg.set_pixel(
                    x,
                    y,
                    [(x * 8) as u8, (y * 10) as u8, ((x + y) * 4) as u8, 255],
                );
            }
        }
        doc.add_background_layer(bg);

        let grp = doc.add_group("Lighting FX", true, None);
        let child_id = doc.add_raster_layer(
            "Glow Layer ✨",
            Surface::filled(16, 12, [240, 120, 40, 200]),
            Some(grp),
        );
        {
            let l = doc.layer_mut(child_id).unwrap();
            l.blend_mode = BlendMode::HardLight;
            l.opacity = 0.75;
            l.offset_x = 5;
            l.offset_y = 3;
            l.clipped = true;
            l.blending.fill_opacity = 0.5;
            l.blending.knockout = Some(LayerKnockout::Shallow);
            let mut bif = BlendIfSettings::default();
            bif.set_band(
                BlendIfChannel::Gray,
                BlendIfBand {
                    this_layer: BlendIfRange::new(20, 40, 210, 240),
                    underlying_layer: BlendIfRange::FULL,
                },
            );
            l.blending.blend_if = Some(bif);
            l.mask = Some(Arc::new(Surface::filled(16, 12, [180, 180, 180, 255])));
            l.mask_properties.inverted = true;
        }
        doc.add_adjustment_layer(
            "Vibrance Boost",
            AdjustmentSpec::Vibrance {
                vibrance: 35.0,
                saturation: 12.0,
            },
            Some(grp),
        );
        doc
    }

    #[test]
    fn photato_archive_round_trip_is_bit_exact() {
        let doc = rich_test_document();
        let bytes = encode_photato(&doc).expect("encode .photato");
        assert_eq!(
            ImageFormat::detect(&bytes, None),
            Some(ImageFormat::Photato)
        );
        let restored = decode_photato(&bytes).expect("decode .photato");

        assert_eq!(restored.name, doc.name);
        assert_eq!((restored.width, restored.height), (doc.width, doc.height));
        assert_eq!(restored.dpi, doc.dpi);
        assert_eq!(restored.guides, doc.guides);
        assert_eq!(restored.artboards, doc.artboards);
        assert_eq!(restored.selection, doc.selection);
        assert_eq!(restored.icc_profile, doc.icc_profile);
        assert_eq!(restored.layers, doc.layers);
    }

    #[test]
    fn psd_and_psb_layered_round_trip_all_compressions_and_depths() {
        let doc = rich_test_document();

        // Test PSD v1 (PackBits & ZIP + Prediction) and PSB v2 (64-bit offsets)
        for (ver, comp) in [
            (PsdVersion::Psd, PsdCompression::PackBits),
            (PsdVersion::Psd, PsdCompression::ZipPrediction),
            (PsdVersion::Psb, PsdCompression::PackBits),
            (PsdVersion::Psb, PsdCompression::Zip),
        ] {
            let bytes = encode_psd(
                &doc,
                PsdWriteOptions {
                    version: ver,
                    compression: comp,
                },
            )
            .expect("encode PSD/PSB");
            let expected_fmt = match ver {
                PsdVersion::Psd => ImageFormat::Psd,
                PsdVersion::Psb => ImageFormat::Psb,
            };
            assert_eq!(ImageFormat::detect(&bytes, None), Some(expected_fmt));
            let decoded = decode_psd(&bytes, "MasterComp").expect("decode PSD/PSB");

            assert_eq!((decoded.width, decoded.height), (32, 24));
            assert!((decoded.dpi - 300.0).abs() < 0.01);
            assert_eq!(decoded.guides.len(), 2);
            assert!(decoded.icc_profile.is_some());
            assert_eq!(decoded.layers.len(), doc.layers.len());

            // Verify nested Unicode layer, Blend Mode, Offset, Clipping, Fill Opacity, Knockout, Blend If, Mask!
            let glow = decoded
                .layers
                .iter()
                .find(|l| l.name == "Glow Layer ✨")
                .expect("Unicode luni layer name preserved");
            assert!(glow.parent_id.is_some(), "nested group parent restored");
            assert_eq!(glow.blend_mode, BlendMode::HardLight);
            assert_eq!((glow.offset_x, glow.offset_y), (5, 3));
            assert!(glow.clipped);
            assert_eq!(glow.blending.knockout, Some(LayerKnockout::Shallow));
            assert!(glow.blending.blend_if.is_some());
            assert!(glow.mask.is_some());
            assert!(glow.mask_properties.inverted);
            assert_eq!(
                glow.raster_surface().unwrap().get_pixel(0, 0),
                [240, 120, 40, 200]
            );

            // Verify Adjustment layer restored inside group
            let vib = decoded
                .layers
                .iter()
                .find(|l| l.name == "Vibrance Boost")
                .expect("Vibrance adjustment layer preserved");
            assert_eq!(
                vib.content,
                LayerContent::Adjustment(AdjustmentSpec::Vibrance {
                    vibrance: 35.0,
                    saturation: 12.0,
                })
            );
        }

        // Verify RGB16 (bit-exact u16) and RGB32F HDR (preserving negative & > 1.0!) PSD round-trip
        let mut doc16 = Document::new_with_format(
            "U16",
            4,
            4,
            ColorMode::Rgb,
            PixelDepth::U16,
            ColorEncoding::SRgb,
        );
        let s16 = Surface::from_rgba16(4, 4, [12345, 54321, 32768, 65535].repeat(16)).unwrap();
        doc16.add_background_layer(s16.clone());
        let b16 = encode_psd(
            &doc16,
            PsdWriteOptions {
                version: PsdVersion::Psd,
                compression: PsdCompression::ZipPrediction,
            },
        )
        .unwrap();
        let d16 = decode_psd(&b16, "U16").unwrap();
        assert_eq!(d16.layers[0].raster_surface().unwrap(), &s16);

        let mut doc32 = Document::new_with_format(
            "HDR32",
            4,
            2,
            ColorMode::Rgb,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
        );
        let s32 = Surface::filled_pixel(
            4,
            2,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(-0.25, 1.75, 4.5, 1.0),
        );
        doc32.add_background_layer(s32.clone());
        let b32 = encode_psd(
            &doc32,
            PsdWriteOptions {
                version: PsdVersion::Psb,
                compression: PsdCompression::ZipPrediction,
            },
        )
        .unwrap();
        let d32 = decode_psd(&b32, "HDR32").unwrap();
        assert_eq!(d32.layers[0].raster_surface().unwrap(), &s32);

        // Verify CMYK & Lab PSD round-trip
        let mut cmyk_doc = Document::new_with_format(
            "PrintCMYK",
            4,
            4,
            ColorMode::Cmyk,
            PixelDepth::U8,
            ColorEncoding::SRgb,
        );
        let mut cmyk_surf = Surface::filled(4, 4, [64, 128, 200, 255]);
        cmyk_surf
            .set_native_planes(NativeChannelPlanes {
                mode: ColorMode::Cmyk,
                channels: 4,
                data: [0.2f32, 0.4, 0.6, 0.1].repeat(16),
            })
            .unwrap();
        cmyk_doc.add_background_layer(cmyk_surf);
        let bcmyk = encode_psd(&cmyk_doc, PsdWriteOptions::default()).unwrap();
        let dcmyk = decode_psd(&bcmyk, "PrintCMYK").unwrap();
        assert_eq!(dcmyk.color_mode, ColorMode::Cmyk);
        let c0 = dcmyk.layers[0]
            .raster_surface()
            .unwrap()
            .native_planes()
            .unwrap()
            .data[0];
        assert!((c0 - 0.2).abs() < 0.01);
    }

    #[test]
    fn raster_formats_png16_jpeg_tiff_webp_exr_pdf_round_trip() {
        // 1. PNG 16-bit lossless + iCCP ICC profile + 300 DPI pHYs
        let s16 = Surface::from_rgba16(8, 6, [1000, 32768, 60000, 65535].repeat(48)).unwrap();
        let p3_icc = WorkingSpace::DisplayP3.to_icc_bytes();
        let png_bytes = encode_png(
            &s16,
            &RasterEncodeOptions {
                dpi: 300.0,
                icc_profile: Some(p3_icc.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let dec_png = decode_png(&png_bytes).unwrap();
        assert_eq!(dec_png.surface, s16);
        assert!((dec_png.dpi - 300.0).abs() < 0.5);
        assert_eq!(dec_png.icc_profile.as_deref(), Some(p3_icc.as_slice()));

        // 2. OpenEXR 32-bit float HDR preserves negative and > 1.0 highlights bit-for-bit!
        let hdr = Surface::filled_pixel(
            8,
            8,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(-0.5, 2.25, 10.0, 1.0),
        );
        let exr_bytes = encode_exr(&hdr).unwrap();
        assert_eq!(
            ImageFormat::detect(&exr_bytes, None),
            Some(ImageFormat::OpenExr)
        );
        let dec_exr = decode_exr(&exr_bytes).unwrap();
        let px = dec_exr.surface.get_pixel_f32(3, 3);
        assert!((px.r - (-0.5)).abs() < 1e-6);
        assert!((px.g - 2.25).abs() < 1e-6);
        assert!((px.b - 10.0).abs() < 1e-6);

        // 3. TIFF 8-bit, 16-bit, and 32-bit float round-trip
        let s8 = Surface::filled(8, 6, [120, 45, 210, 255]);
        assert_eq!(decode_tiff(&encode_tiff(&s8).unwrap()).unwrap().surface, s8);
        assert_eq!(
            decode_tiff(&encode_tiff(&s16).unwrap()).unwrap().surface,
            s16
        );
        assert_eq!(
            decode_tiff(&encode_tiff(&hdr).unwrap()).unwrap().surface,
            hdr
        );

        // 4. WebP lossless bit-exact round-trip
        let webp_bytes = encode_webp(&s8).unwrap();
        assert_eq!(
            ImageFormat::detect(&webp_bytes, None),
            Some(ImageFormat::WebP)
        );
        assert_eq!(
            decode_standard(&webp_bytes, ImageFormat::WebP)
                .unwrap()
                .surface,
            s8
        );

        // 5. JPEG encode + decode
        let jpg_bytes = encode_jpeg(&s8, 95).unwrap();
        assert_eq!(
            ImageFormat::detect(&jpg_bytes, None),
            Some(ImageFormat::Jpeg)
        );
        let dec_jpg = decode_standard(&jpg_bytes, ImageFormat::Jpeg).unwrap();
        assert_eq!((dec_jpg.surface.width(), dec_jpg.surface.height()), (8, 6));

        // 6. PDF 1.4 single-page export
        let pdf_bytes = encode_pdf(&s8, 300.0).unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
        assert!(pdf_bytes.ends_with(b"%%EOF\n"));
    }

    #[test]
    fn icc_profiles_validation_and_working_space_conversion() {
        for space in [
            WorkingSpace::SRgb,
            WorkingSpace::DisplayP3,
            WorkingSpace::AdobeRgb1998,
            WorkingSpace::ProPhotoRgb,
            WorkingSpace::LinearSrgb,
            WorkingSpace::GrayGamma22,
            WorkingSpace::DotGain20,
            WorkingSpace::SwopCmykV2,
        ] {
            let icc = space.to_icc_bytes();
            let parsed = parse_icc_profile(&icc, None).expect("built-in ICC must validate");
            assert_eq!(parsed.version_major, 2);
            assert_eq!(identify_working_space(&icc), Some(space));
        }

        // Linear sRGB passes RGB32 linear check; gamma sRGB is rejected for linear-only check
        let lin_icc = WorkingSpace::LinearSrgb.to_icc_bytes();
        assert!(validate_working_rgb_icc(&lin_icc, true).is_ok());
        let srgb_icc = WorkingSpace::SRgb.to_icc_bytes();
        assert!(validate_working_rgb_icc(&srgb_icc, false).is_ok());
        assert!(validate_working_rgb_icc(&srgb_icc, true).is_err());

        // sRGB -> Display P3 -> sRGB round-trip preserves pure mid-tone accurately
        let s = Surface::filled(4, 4, [180, 90, 60, 255]);
        let p3 = convert_surface_profile(
            &s,
            WorkingSpace::SRgb,
            WorkingSpace::DisplayP3,
            RenderingIntent::RelativeColorimetric,
        );
        let back = convert_surface_profile(
            &p3,
            WorkingSpace::DisplayP3,
            WorkingSpace::SRgb,
            RenderingIntent::RelativeColorimetric,
        );
        for c in 0..3 {
            let diff = (s.get_pixel(0, 0)[c] as i32 - back.get_pixel(0, 0)[c] as i32).abs();
            assert!(
                diff <= 1,
                "sRGB->P3->sRGB round-trip channel {c} diff={diff}"
            );
        }
    }

    #[test]
    fn photoshop_aco_and_ase_swatch_presets_round_trip() {
        let swatches = vec![
            ColorSwatch {
                name: "Photato Gold".into(),
                rgb: [236, 138, 0],
            },
            ColorSwatch {
                name: "Russet Crimson".into(),
                rgb: [176, 42, 34],
            },
            ColorSwatch {
                name: "Deep Slate".into(),
                rgb: [30, 34, 42],
            },
        ];
        assert_eq!(
            decode_aco(&encode_aco(&swatches).unwrap()).unwrap(),
            swatches
        );
        assert_eq!(decode_ase(&encode_ase(&swatches)).unwrap(), swatches);
    }

    #[test]
    fn adobe_abr_grd_pat_and_cube_3dl_luts_round_trip() {
        // 1. ABR brushes (computed + sampled tip)
        let brushes = vec![
            BrushPreset {
                name: "Round Brush 1".into(),
                diameter: 42.0,
                hardness: 0.75,
                spacing: 0.25,
                tip_mask: None,
            },
            BrushPreset {
                name: "Sampled Brush 2".into(),
                diameter: 4.0,
                hardness: 1.0,
                spacing: 0.15,
                tip_mask: Some((4, 4, vec![255; 16])),
            },
        ];
        let dec_abr = decode_abr(&encode_abr(&brushes).unwrap()).unwrap();
        assert_eq!(dec_abr.len(), 2);
        assert!((dec_abr[0].diameter - 42.0).abs() < 0.01);
        assert_eq!(dec_abr[1].tip_mask.as_ref().unwrap().0, 4);

        // 2. GRD gradients (8BGR v3)
        let grads = vec![GradientPreset {
            name: "Russet Sunset".into(),
            stops: vec![
                GradientStop {
                    position: 0.0,
                    midpoint: 0.5,
                    rgb: [245, 92, 36],
                },
                GradientStop {
                    position: 1.0,
                    midpoint: 0.5,
                    rgb: [252, 210, 88],
                },
            ],
        }];
        let dec_grd = decode_grd(&encode_grd(&grads).unwrap()).unwrap();
        assert_eq!(dec_grd.len(), 1);
        assert_eq!(dec_grd[0].name, "Russet Sunset");
        assert_eq!(dec_grd[0].stops[0].rgb, [245, 92, 36]);
        assert_eq!(dec_grd[0].stops[1].rgb, [252, 210, 88]);

        // 3. PAT patterns (8BPT v1)
        let pats = vec![PatternPreset {
            name: "Checker Tile".into(),
            id: "pat-01".into(),
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ],
        }];
        let dec_pat = decode_pat(&encode_pat(&pats).unwrap()).unwrap();
        assert_eq!(dec_pat, pats);

        // 4. .cube 3D LUT + .3dl LUT + tetrahedral evaluation (invert LUT)
        let cube_txt = "\
TITLE \"Invert 2x2x2\"
LUT_3D_SIZE 2
1.0 1.0 1.0
0.0 1.0 1.0
1.0 0.0 1.0
0.0 0.0 1.0
1.0 1.0 0.0
0.0 1.0 0.0
1.0 0.0 0.0
0.0 0.0 0.0
";
        let lut = parse_cube_lut(cube_txt).unwrap();
        assert_eq!(lut.title(), "Invert 2x2x2");
        let re_encoded = encode_cube_lut(&lut).unwrap();
        let lut2 = parse_lut_auto(&re_encoded, "test").unwrap();
        let mut s = Surface::filled(4, 4, [60, 120, 200, 255]);
        apply_color_lut(&mut s, &lut2, 1.0);
        assert_eq!(s.get_pixel(0, 0), [195, 135, 55, 255]);

        let dl_txt = "\
0 1023
0 0 0
0 0 1023
0 1023 0
0 1023 1023
1023 0 0
1023 0 1023
1023 1023 0
1023 1023 1023
";
        let id_lut = parse_3dl_lut(dl_txt, "Identity").unwrap();
        let mut s2 = Surface::filled(2, 2, [40, 140, 220, 255]);
        apply_color_lut(&mut s2, &id_lut, 1.0);
        assert_eq!(s2.get_pixel(0, 0), [40, 140, 220, 255]);
    }

    #[test]
    fn swift_photato_chunked_bplist_and_extra_rasters_decode() {
        // Extra rasters: BMP, GIF, TGA, QOI
        let base = Surface::filled(8, 8, [180, 90, 45, 255]);
        for fmt in [
            ImageFormat::Bmp,
            ImageFormat::Gif,
            ImageFormat::Tga,
            ImageFormat::Qoi,
        ] {
            let enc = encode_raster(&base, fmt, &RasterEncodeOptions::default()).unwrap();
            let dec = decode_standard(&enc, fmt).unwrap();
            assert_eq!(dec.surface.width(), 8);
            assert_eq!(dec.surface.height(), 8);
        }

        // Construct a genuine Swift Photato v11 `PHOTATO\0` chunked binary-plist archive
        use sha2::{Digest, Sha256};
        let mut doc_dict = plist::Dictionary::new();
        doc_dict.insert("name".into(), plist::Value::String("SwiftPhoto".into()));
        doc_dict.insert("width".into(), plist::Value::Integer(4u64.into()));
        doc_dict.insert("height".into(), plist::Value::Integer(4u64.into()));
        doc_dict.insert("dpi".into(), plist::Value::Real(300.0));
        let mut layer_dict = plist::Dictionary::new();
        layer_dict.insert("name".into(), plist::Value::String("Portrait".into()));
        layer_dict.insert("visible".into(), plist::Value::Boolean(true));
        layer_dict.insert("opacity".into(), plist::Value::Real(0.85));
        layer_dict.insert("blendMode".into(), plist::Value::String("softLight".into()));
        layer_dict.insert(
            "rgba8".into(),
            plist::Value::Data([200u8, 100, 50, 255].repeat(16)),
        );
        doc_dict.insert(
            "layers".into(),
            plist::Value::Array(vec![plist::Value::Dictionary(layer_dict)]),
        );
        let mut env = plist::Dictionary::new();
        env.insert(
            "magic".into(),
            plist::Value::String("PhotatoChunked".into()),
        );
        env.insert("version".into(), plist::Value::Integer(11u64.into()));
        env.insert("document".into(), plist::Value::Dictionary(doc_dict));

        let mut manifest = Vec::new();
        plist::to_writer_binary(&mut manifest, &plist::Value::Dictionary(env)).unwrap();
        let sha = Sha256::digest(&manifest);

        let mut archive = Vec::new();
        archive.extend_from_slice(b"PHOTATO\0");
        archive.extend_from_slice(&11u32.to_le_bytes());
        archive.extend_from_slice(&0u32.to_le_bytes());
        let off = archive.len() as u64;
        archive.extend_from_slice(&manifest);
        archive.extend_from_slice(b"PHTEND11");
        archive.extend_from_slice(&off.to_le_bytes());
        archive.extend_from_slice(&(manifest.len() as u64).to_le_bytes());
        archive.extend_from_slice(&sha);

        assert!(is_swift_photato_archive(&archive));
        assert_eq!(
            ImageFormat::detect(&archive, None),
            Some(ImageFormat::Photato)
        );
        let opened = open_document_bytes(&archive, "fallback", None).unwrap();
        assert_eq!(opened.name, "SwiftPhoto");
        assert_eq!(opened.width, 4);
        assert_eq!(opened.height, 4);
        assert!((opened.dpi - 300.0).abs() < 0.01);
        assert_eq!(opened.layers.len(), 1);
        assert_eq!(opened.layers[0].name, "Portrait");
        assert_eq!(opened.layers[0].blend_mode, BlendMode::SoftLight);
    }

    #[test]
    fn pdf_x1a_and_pdf_x4_prepress_and_video_transitions() {
        let s_red = Surface::filled(16, 12, [220, 60, 40, 255]);
        let s_blue = Surface::filled(16, 12, [40, 80, 220, 255]);

        let x1a = encode_pdf_x(
            &s_red,
            &PdfXExportOptions {
                standard: PdfXStandard::PdfX1a2001,
                dpi: 300.0,
                bleed_mm: 3.0,
                press_profile: PressProfile::SwopV2,
                ..Default::default()
            },
        )
        .unwrap();
        let x1a_str = String::from_utf8_lossy(&x1a);
        assert!(x1a_str.starts_with("%PDF-1.4"));
        assert!(x1a_str.contains("/ColorSpace /DeviceCMYK"));
        assert!(x1a_str.contains("/S /GTS_PDFX"));
        assert!(x1a_str.contains("/GTS_PDFXVersion (PDF/X-1a:2001)"));
        assert!(x1a_str.contains("/TrimBox"));
        assert!(x1a_str.contains("/BleedBox"));
        assert!(x1a_str.contains("/Trapped /False"));
        assert!(x1a_str.ends_with("%%EOF\n"));

        let x4 = encode_pdf_x(
            &s_red,
            &PdfXExportOptions {
                standard: PdfXStandard::PdfX4,
                dpi: 300.0,
                bleed_mm: 3.0,
                press_profile: PressProfile::Fogra39,
                ..Default::default()
            },
        )
        .unwrap();
        let x4_str = String::from_utf8_lossy(&x4);
        assert!(x4_str.starts_with("%PDF-1.6"));
        assert!(x4_str.contains("/GTS_PDFXVersion (PDF/X-4)"));
        assert!(x4_str.contains("/OutputConditionIdentifier (FOGRA39)"));

        // Verify crossfade & fade-to-black transitions
        let mid_cf = blend_video_transition(
            &s_red,
            &s_blue,
            russet_core::VideoTransitionKind::CrossFade,
            0.5,
        )
        .unwrap();
        assert_eq!(mid_cf.bytes()[0], 130);
        assert_eq!(mid_cf.bytes()[2], 130);

        let mid_blk = blend_video_transition(
            &s_red,
            &s_blue,
            russet_core::VideoTransitionKind::FadeWithBlack,
            0.5,
        )
        .unwrap();
        assert_eq!(&mid_blk.bytes()[0..3], &[0, 0, 0]);
    }
}
