//! Full non-destructive Smart Object & Smart Filter evaluation engine.
//!
//! Renders embedded multi-layer documents, pristine raster sources, or linked files, applies
//! lossless bicubic `AffineTransform` mapping from the original source, and runs every enabled
//! `SmartFilterEntry` sequentially with its blend mode, opacity, and optional `filter_mask`.

use rayon::prelude::*;
use russet_core::{
    AffineTransform, BlendMode, ColorEncoding, Pixel, PixelDepth, SmartFilterEntry,
    SmartObjectData, SmartObjectSource, Surface,
};

use crate::adjustments::{
    brightness_contrast, desaturate, exposure, hue_saturation, vibrance, HueSaturationParams,
};
use crate::blend::{blend_integer_pixel, blend_linear_hdr_pixel};
use crate::compositor::composite_document;
use crate::distort::{
    pinch, radial_blur_zoom, ripple, spherize, twirl, zigzag, RippleSize, SphereMode, ZigZagStyle,
};
use crate::filters::{
    box_blur, dust_and_scratches, emboss, find_edges, gaussian_blur, high_pass, median, mosaic,
    motion_blur, solarize, surface_blur, unsharp_mask,
};
use crate::filters_detail::{smart_blur, SmartBlurMode, SmartBlurQuality};
use crate::filters_pixelate::{color_halftone, crystallize};
use crate::filters_stylize::{oil_paint, OilPaintParams};
use crate::invert_rgba8;

/// Bicubic Catmull-Rom kernel weight.
#[inline]
fn catmull_rom(x: f64) -> f64 {
    let a = x.abs();
    if a < 1.0 {
        1.5 * a * a * a - 2.5 * a * a + 1.0
    } else if a < 2.0 {
        -0.5 * a * a * a + 2.5 * a * a - 4.0 * a + 2.0
    } else {
        0.0
    }
}

/// Samples a `Surface` with Catmull-Rom bicubic interpolation at floating-point `(sx, sy)`.
fn sample_bicubic(src: &Surface, sx: f64, sy: f64) -> Pixel {
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    if sx < -0.5 || sy < -0.5 || sx >= sw as f64 + 0.5 || sy >= sh as f64 + 0.5 {
        return Pixel::CLEAR;
    }
    let ix = sx.floor() as i32;
    let iy = sy.floor() as i32;
    let fx = sx - ix as f64;
    let fy = sy - iy as f64;

    let mut r = 0.0f64;
    let mut g = 0.0f64;
    let mut b = 0.0f64;
    let mut a = 0.0f64;
    let mut w_sum = 0.0f64;

    for dy in -1..=2 {
        let wy = catmull_rom(fy - dy as f64);
        let py = (iy + dy).clamp(0, sh - 1) as u32;
        for dx in -1..=2 {
            let wx = catmull_rom(fx - dx as f64);
            let w = wx * wy;
            let px = (ix + dx).clamp(0, sw - 1) as u32;
            let p = src.get_pixel_f32(px, py);
            let pa = p.a as f64;
            r += p.r as f64 * pa * w;
            g += p.g as f64 * pa * w;
            b += p.b as f64 * pa * w;
            a += pa * w;
            w_sum += w;
        }
    }
    if w_sum.abs() < 1e-9 || a <= 1e-6 {
        return Pixel::CLEAR;
    }
    let out_a = (a / w_sum).clamp(0.0, 1.0);
    if out_a <= 1e-6 {
        return Pixel::CLEAR;
    }
    let out_r = (r / a).clamp(0.0, 1.0);
    let out_g = (g / a).clamp(0.0, 1.0);
    let out_b = (b / a).clamp(0.0, 1.0);
    Pixel::new(out_r as f32, out_g as f32, out_b as f32, out_a as f32)
}

/// Resamples `src` through `transform` onto a `dst_w × dst_h` surface using bicubic filtering.
pub fn resample_affine(
    src: &Surface,
    transform: AffineTransform,
    dst_w: u32,
    dst_h: u32,
    depth: PixelDepth,
    encoding: ColorEncoding,
) -> Surface {
    if transform.is_identity() && src.width() == dst_w && src.height() == dst_h {
        return if src.depth() == depth && src.color_encoding() == encoding {
            src.clone()
        } else {
            src.converted(depth, encoding)
        };
    }

    let Some(inv) = transform.invert() else {
        return Surface::new_with_depth(dst_w, dst_h, depth, encoding);
    };

    if src.depth() == PixelDepth::U8 && depth == PixelDepth::U8 && src.color_encoding() == encoding
    {
        // Fast direct packed RGBA8 -> RGBA8 parallel row Catmull-Rom bicubic transform:
        // eliminates 16MB Vec<Pixel>, 16 get_pixel_f32 calls/pixel, and single-threaded set_pixel_f32.
        let sw = src.width() as i32;
        let sh = src.height() as i32;
        let swu = src.width() as usize;
        let dw = dst_w as usize;
        let dh = dst_h as usize;
        let src_bytes = src.bytes();
        // Exact u8 -> f32 -> f64 table so arithmetic matches get_pixel_f32 bit-for-bit!
        let mut u8_f64 = [0.0f64; 256];
        for (v, slot) in u8_f64.iter_mut().enumerate() {
            *slot = (v as f32 / 255.0) as f64;
        }
        let mut dst = vec![0u8; dw * dh * 4];
        dst.par_chunks_exact_mut(dw * 4)
            .enumerate()
            .for_each(|(y, drow)| {
                let yf = y as f64 + 0.5;
                let max_sx = sw as f64 + 0.5;
                let max_sy = sh as f64 + 0.5;
                for x in 0..dw {
                    let xf = x as f64 + 0.5;
                    let (raw_sx, raw_sy) = inv.apply(xf, yf);
                    let sx = raw_sx - 0.5;
                    let sy = raw_sy - 0.5;
                    if sx < -0.5 || sy < -0.5 || sx >= max_sx || sy >= max_sy {
                        continue;
                    }
                    let ix = sx.floor() as i32;
                    let iy = sy.floor() as i32;
                    let fx = sx - ix as f64;
                    let fy = sy - iy as f64;
                    let wx = [
                        catmull_rom(fx + 1.0),
                        catmull_rom(fx),
                        catmull_rom(fx - 1.0),
                        catmull_rom(fx - 2.0),
                    ];
                    let px_idx = [
                        (ix - 1).clamp(0, sw - 1) as usize * 4,
                        ix.clamp(0, sw - 1) as usize * 4,
                        (ix + 1).clamp(0, sw - 1) as usize * 4,
                        (ix + 2).clamp(0, sw - 1) as usize * 4,
                    ];
                    let mut r = 0.0f64;
                    let mut g = 0.0f64;
                    let mut b = 0.0f64;
                    let mut a = 0.0f64;
                    let mut w_sum = 0.0f64;
                    for dy_i in 0..4usize {
                        let dy = dy_i as i32 - 1;
                        let wy = catmull_rom(fy - dy as f64);
                        let py = (iy + dy).clamp(0, sh - 1) as usize;
                        let srow = &src_bytes[py * swu * 4..(py + 1) * swu * 4];
                        for dx_i in 0..4usize {
                            let w = wx[dx_i] * wy;
                            let o = px_idx[dx_i];
                            let pa = u8_f64[srow[o + 3] as usize];
                            r += u8_f64[srow[o] as usize] * pa * w;
                            g += u8_f64[srow[o + 1] as usize] * pa * w;
                            b += u8_f64[srow[o + 2] as usize] * pa * w;
                            a += pa * w;
                            w_sum += w;
                        }
                    }
                    if w_sum.abs() < 1e-9 || a <= 1e-6 {
                        continue;
                    }
                    let out_a = (a / w_sum).clamp(0.0, 1.0);
                    if out_a <= 1e-6 {
                        continue;
                    }
                    let out_r = (r / a).clamp(0.0, 1.0) as f32;
                    let out_g = (g / a).clamp(0.0, 1.0) as f32;
                    let out_b = (b / a).clamp(0.0, 1.0) as f32;
                    let out_af = out_a as f32;
                    let d = x * 4;
                    drow[d] = (out_r * 255.0).round() as u8;
                    drow[d + 1] = (out_g * 255.0).round() as u8;
                    drow[d + 2] = (out_b * 255.0).round() as u8;
                    drow[d + 3] = (out_af * 255.0).round() as u8;
                }
            });
        return Surface::from_rgba8(dst_w, dst_h, dst)
            .unwrap_or_else(|_| Surface::new_with_depth(dst_w, dst_h, depth, encoding));
    }

    let mut out = Surface::new_with_depth(dst_w, dst_h, depth, encoding);
    let w_usize = dst_w as usize;
    let pixels: Vec<Pixel> = (0..(dst_w as usize * dst_h as usize))
        .into_par_iter()
        .map(|idx| {
            let x = (idx % w_usize) as f64 + 0.5;
            let y = (idx / w_usize) as f64 + 0.5;
            let (sx, sy) = inv.apply(x, y);
            sample_bicubic(src, sx - 0.5, sy - 0.5)
        })
        .collect();

    for y in 0..dst_h {
        let row = (y as usize) * w_usize;
        for x in 0..dst_w {
            out.set_pixel_f32(x, y, pixels[row + x as usize]);
        }
    }
    out
}

/// Resolves the raw untransformed source surface of a `SmartObjectData`.
pub fn resolve_smart_object_source(
    so: &SmartObjectData,
    depth: PixelDepth,
    encoding: ColorEncoding,
) -> Surface {
    let raw = match &so.source {
        SmartObjectSource::EmbeddedDocument(child_doc) => {
            let mut eval_doc = (**child_doc).clone();
            if let Some(comp_name) = &so.active_layer_comp {
                eval_doc.apply_layer_comp_by_name(comp_name);
            }
            composite_document(&eval_doc).unwrap_or_else(|_| {
                Surface::new_with_depth(
                    so.original_width.max(1),
                    so.original_height.max(1),
                    depth,
                    encoding,
                )
            })
        }
        SmartObjectSource::RasterSource(s) => (**s).clone(),
        SmartObjectSource::EmbeddedBytes {
            fallback_surface, ..
        } => fallback_surface
            .as_ref()
            .or(so.raster_cache.as_ref())
            .map(|s| (**s).clone())
            .unwrap_or_else(|| {
                Surface::new_with_depth(
                    so.original_width.max(1),
                    so.original_height.max(1),
                    depth,
                    encoding,
                )
            }),
        SmartObjectSource::LinkedFile { cached_surface, .. } => cached_surface
            .as_ref()
            .or(so.raster_cache.as_ref())
            .map(|s| (**s).clone())
            .unwrap_or_else(|| {
                Surface::new_with_depth(
                    so.original_width.max(1),
                    so.original_height.max(1),
                    depth,
                    encoding,
                )
            }),
    };
    if raw.depth() == depth && raw.color_encoding() == encoding {
        raw
    } else {
        raw.converted(depth, encoding)
    }
}

/// Evaluates a single `SmartFilterEntry` onto `input` using its JSON parameters.
pub fn execute_smart_filter(input: &Surface, entry: &SmartFilterEntry) -> Surface {
    let v: serde_json::Value =
        serde_json::from_str(&entry.params_json).unwrap_or(serde_json::Value::Null);
    let f = |key: &str, def: f64| v.get(key).and_then(|x| x.as_f64()).unwrap_or(def);
    let b = |key: &str, def: bool| v.get(key).and_then(|x| x.as_bool()).unwrap_or(def);

    match entry.command.as_str() {
        "gaussian_blur" => gaussian_blur(input, f("radius", 3.0)),
        "box_blur" => box_blur(input, f("radius", 3.0).round().max(1.0) as usize),
        "motion_blur" => motion_blur(input, f("angle", 0.0), f("distance", 10.0).max(1.0)),
        "surface_blur" => surface_blur(
            input,
            f("radius", 5.0).round().max(1.0) as usize,
            f("threshold", 15.0).round().clamp(1.0, 255.0) as u8,
        ),
        "smart_blur" => smart_blur(
            input,
            f("radius", 3.0),
            f("threshold", 25.0),
            SmartBlurQuality::High,
            SmartBlurMode::Normal,
        ),
        "unsharp_mask" => unsharp_mask(
            input,
            f("amount", 100.0),
            f("radius", 1.5),
            f("threshold", 0.0).round().clamp(0.0, 255.0) as i32,
        ),
        "high_pass" => high_pass(input, f("radius", 4.0)),
        "median" => median(input, f("radius", 2.0).round().max(1.0) as usize),
        "dust_and_scratches" => dust_and_scratches(
            input,
            f("radius", 2.0).round().max(1.0) as usize,
            f("threshold", 0.0).round().clamp(0.0, 255.0) as u8,
        ),
        "emboss" => emboss(
            input,
            f("angle", 135.0),
            f("height", 3.0).round().clamp(1.0, 100.0) as i32,
            f("amount", 100.0).round() as i32,
        ),
        "find_edges" => find_edges(input),
        "solarize" => solarize(input),
        "oil_paint" => oil_paint(
            input,
            OilPaintParams {
                stylization: f("stylization", 4.0),
                cleanliness: f("cleanliness", 2.0),
                scale: f("scale", 0.1),
                bristle_detail: f("bristle", 0.0),
                lighting: b("lighting", false),
                angle: f("angle", -60.0),
                shine: f("shine", 0.0),
            },
        ),
        "color_halftone" => color_halftone(
            input,
            f("radius", 4.0).clamp(4.0, 127.0),
            [f("angle0", 108.0), f("angle1", 162.0), f("angle2", 90.0)],
        ),
        "crystallize" => crystallize(
            input,
            f("cell_size", 10.0).max(3.0) as f32,
            f("seed", 42.0) as u32,
        ),
        "mosaic" => mosaic(input, f("cell_size", 8.0).round().max(2.0) as usize),
        "twirl" => twirl(input, f("angle", 50.0)),
        "spherize" => spherize(input, f("amount", 50.0), SphereMode::Normal),
        "pinch" => pinch(input, f("amount", 50.0)),
        "ripple" => ripple(input, f("amount", 100.0), RippleSize::Medium),
        "zigzag" => zigzag(
            input,
            f("amount", 20.0),
            f("ridges", 5.0).max(1.0),
            ZigZagStyle::PondRipples,
        ),
        "radial_blur" => radial_blur_zoom(input, f("amount", 10.0), f("cx", 0.5), f("cy", 0.5)),
        "invert" => {
            let mut s = input.clone();
            if s.depth() == PixelDepth::U8 {
                invert_rgba8(&mut s);
            }
            s
        }
        "desaturate" => desaturate(input),
        "brightness_contrast" => brightness_contrast(
            input,
            f("brightness", 0.0).round() as i32,
            f("contrast", 0.0).round() as i32,
            b("legacy", false),
        ),
        "exposure" => exposure(
            input,
            f("exposure", 0.0) as f32,
            f("offset", 0.0) as f32,
            f("gamma", 1.0) as f32,
        ),
        "vibrance" => vibrance(input, f("vibrance", 0.0), f("saturation", 0.0)),
        "hue_saturation" => {
            let mut p = HueSaturationParams::default();
            p.master.hue = f("hue", 0.0).round() as i32;
            p.master.saturation = f("saturation", 0.0).round() as i32;
            p.master.lightness = f("lightness", 0.0).round() as i32;
            p.colorize = b("colorize", false);
            hue_saturation(input, &p)
        }
        _ => input.clone(),
    }
}

/// Blends `filtered` over `base` according to the Smart Filter's blend mode, opacity, and optional mask.
fn blend_smart_filter_result(
    base: &Surface,
    filtered: &Surface,
    entry: &SmartFilterEntry,
    filter_mask: Option<&Surface>,
) -> Surface {
    if entry.blend_mode == BlendMode::Normal && entry.opacity >= 1.0 && filter_mask.is_none() {
        return filtered.clone();
    }
    let w = base.width().min(filtered.width());
    let h = base.height().min(filtered.height());
    let depth = base.depth();
    let op_work = russet_core::ps_opacity_working(entry.opacity, depth);
    let mut out = base.clone();

    for y in 0..h {
        for x in 0..w {
            let mcov = filter_mask
                .filter(|m| x < m.width() && y < m.height())
                .map_or(1.0, |m| m.get_pixel_f32(x, y).r.clamp(0.0, 1.0));
            if mcov <= 0.0 {
                continue;
            }
            let bp = base.get_pixel_f32(x, y);
            let fp = filtered.get_pixel_f32(x, y);
            let blended = if depth == PixelDepth::F32 {
                blend_linear_hdr_pixel(
                    bp,
                    Pixel::new(fp.r, fp.g, fp.b, fp.a * mcov),
                    entry.opacity,
                    entry.blend_mode,
                )
            } else {
                blend_integer_pixel(
                    bp,
                    Pixel::new(fp.r, fp.g, fp.b, fp.a * mcov),
                    entry.blend_mode,
                    op_work,
                    depth,
                )
            };
            out.set_pixel_f32(x, y, blended);
        }
    }
    out
}

/// Full non-destructive Smart Object rendering pipeline:
/// 1. Resolve pristine source (recursively compositing nested `EmbeddedDocument` if present)
/// 2. Apply `AffineTransform` via lossless bicubic resampling onto canvas `(width × height)`
/// 3. Execute every enabled `SmartFilterEntry` sequentially with its blend mode, opacity, and `filter_mask`
pub fn render_smart_object(
    so: &SmartObjectData,
    canvas_w: u32,
    canvas_h: u32,
    depth: PixelDepth,
    encoding: ColorEncoding,
) -> Surface {
    let raw = resolve_smart_object_source(so, depth, encoding);
    let mut current = resample_affine(&raw, so.transform, canvas_w, canvas_h, depth, encoding);

    if so.smart_filters_enabled && !so.smart_filters.is_empty() {
        let mask_ref = if so.filter_mask_enabled {
            so.filter_mask.as_deref()
        } else {
            None
        };
        for entry in &so.smart_filters {
            if !entry.enabled {
                continue;
            }
            let filtered = execute_smart_filter(&current, entry);
            current = blend_smart_filter_result(&current, &filtered, entry, mask_ref);
        }
    }

    current
}
