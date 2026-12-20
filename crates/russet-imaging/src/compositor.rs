//! Full Photoshop 2026 (27.2.0)-calibrated document compositor for Russet.
//!
//! Supports:
//! - Zero-copy bottom-layer fast path and parallel `rayon` packed-RGBA8 fast path
//! - Multi-depth `RGB8`, `RGB16` (`0..=32768` working grid), and linear `RGB32F` HDR compositing
//! - All 27 Photoshop blend modes, Fill Opacity, `Blend If`, Shallow/Deep `Knockout`, and RGB channel restrictions
//! - Nested Isolated (`Normal`) and `Pass Through` groups (including 2-step Normal group opacity)
//! - Clipping Mask stacks (preserving base alpha)
//! - Pixel Masks (`Density`, `Invert`) & Vector Masks
//! - Built-in calibrated Adjustment layers (`Invert`, `Black & White`)

use russet_core::{
    ps_normalized_from_working, ps_opacity_working, ps_working_from_f32, unit, AdjustmentSpec,
    BlendIfSettings, BlendMode, ColorEncoding, Document, Layer, LayerContent, LayerId, Pixel,
    PixelDepth, Surface,
};

use crate::blend::{
    attenuate_pass_through, blend_integer_pixel, blend_linear_hdr_pixel, blend_rgba8_with_options,
    integer_normal_composite,
};
use crate::blend_if::{evaluate_blend_if_continuous, integer_blend_if_coverage};
use crate::knockout::{composite_knockout_pixel, KnockoutScope};
use crate::{black_white_6ch_rgba8, invert_rgba8, BlackWhiteWeights};

/// Composites an entire `Document` tree into a flattened `Surface` at the document's depth & encoding.
pub fn composite_document(doc: &Document) -> Result<Surface, &'static str> {
    if doc.width == 0 || doc.height == 0 {
        return Err("document dimensions must be non-zero");
    }
    let mut canvas = Surface::new_with_depth(doc.width, doc.height, doc.depth, doc.color_encoding);
    let bg_surface = doc
        .layers
        .iter()
        .find(|l| l.is_background && l.visible)
        .and_then(|l| l.raster_surface());
    let scope = KnockoutScope::root(bg_surface);
    composite_layer_list(doc, None, &mut canvas, true, &scope)?;
    Ok(canvas)
}

/// Applies a calibrated layer adjustment onto a copy of `source`.
fn apply_adjustment(spec: &AdjustmentSpec, source: &Surface) -> Surface {
    let mut out = source.clone();
    match spec {
        AdjustmentSpec::Invert => {
            if out.depth() == PixelDepth::U8 {
                invert_rgba8(&mut out);
            } else {
                for y in 0..out.height() {
                    for x in 0..out.width() {
                        let p = out.get_pixel_f32(x, y);
                        out.set_pixel_f32(x, y, Pixel::new(1.0 - p.r, 1.0 - p.g, 1.0 - p.b, p.a));
                    }
                }
            }
        }
        AdjustmentSpec::BlackWhite {
            red,
            yellow,
            green,
            cyan,
            blue,
            magenta,
        } => {
            let weights = BlackWhiteWeights {
                red: *red,
                yellow: *yellow,
                green: *green,
                cyan: *cyan,
                blue: *blue,
                magenta: *magenta,
            };
            if out.depth() == PixelDepth::U8 {
                black_white_6ch_rgba8(&mut out, weights);
            } else {
                return crate::adjustments::black_and_white_calibrated(
                    source,
                    [
                        weights.red.round() as i32,
                        weights.yellow.round() as i32,
                        weights.green.round() as i32,
                        weights.cyan.round() as i32,
                        weights.blue.round() as i32,
                        weights.magenta.round() as i32,
                    ],
                    None,
                );
            }
        }
        AdjustmentSpec::Posterize { levels } => {
            let count = (*levels).clamp(2, 255) as f32;
            let depth = out.depth();
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = out.get_pixel_f32(x, y);
                    let q = |v: f32| -> f32 {
                        if depth == PixelDepth::F32 {
                            return ((unit(v) * count).floor().min(count - 1.0)) / (count - 1.0);
                        }
                        let quantum: f32 = if depth == PixelDepth::U8 {
                            255.0
                        } else {
                            32_768.0
                        };
                        let x_q = (unit(v) * quantum).round();
                        let extent = if depth == PixelDepth::U8 {
                            quantum + 1.0
                        } else {
                            quantum
                        };
                        let bin = (x_q * count / extent).floor().min(count - 1.0);
                        (bin * quantum / (count - 1.0)).floor() / quantum
                    };
                    out.set_pixel_f32(x, y, Pixel::new(q(p.r), q(p.g), q(p.b), p.a));
                }
            }
        }
        AdjustmentSpec::Threshold { level } => {
            let depth = out.depth();
            let lvl = *level as f32;
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = out.get_pixel_f32(x, y);
                    let gray = (0.3 * p.r + 0.59 * p.g + 0.11 * p.b) * 255.0;
                    let cmp = if depth == PixelDepth::U8 {
                        gray.round_ties_even()
                    } else {
                        gray
                    };
                    let v = if cmp >= lvl { 1.0 } else { 0.0 };
                    out.set_pixel_f32(x, y, Pixel::new(v, v, v, p.a));
                }
            }
        }
        AdjustmentSpec::BrightnessContrast {
            brightness,
            contrast,
            legacy,
        } => {
            return crate::adjustments::brightness_contrast(
                source,
                brightness.round() as i32,
                contrast.round() as i32,
                *legacy,
            );
        }
        AdjustmentSpec::Exposure {
            exposure,
            offset,
            gamma,
        } => {
            return crate::adjustments::exposure(source, *exposure, *offset, *gamma);
        }
        AdjustmentSpec::Vibrance {
            vibrance,
            saturation,
        } => {
            return crate::adjustments::vibrance(source, *vibrance as f64, *saturation as f64);
        }
        AdjustmentSpec::PhotoFilter {
            rgb,
            density,
            preserve_luminosity,
        } => {
            let rgb8 = [
                (unit(rgb[0]) * 255.0).round() as u8,
                (unit(rgb[1]) * 255.0).round() as u8,
                (unit(rgb[2]) * 255.0).round() as u8,
            ];
            return crate::adjustments::photo_filter(
                source,
                rgb8,
                *density as f64,
                *preserve_luminosity,
            );
        }
        AdjustmentSpec::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        } => {
            let ch = crate::adjustments::LevelsChannel {
                input_black: in_black.round().clamp(0.0, 255.0) as u8,
                input_white: in_white.round().clamp(0.0, 255.0) as u8,
                gamma: *gamma,
                output_black: out_black.round().clamp(0.0, 255.0) as u8,
                output_white: out_white.round().clamp(0.0, 255.0) as u8,
            };
            return crate::adjustments::levels(
                source,
                crate::adjustments::LevelsParams {
                    rgb: ch,
                    red: crate::adjustments::LevelsChannel::default(),
                    green: crate::adjustments::LevelsChannel::default(),
                    blue: crate::adjustments::LevelsChannel::default(),
                },
            );
        }
        AdjustmentSpec::Curves { points } => {
            let pts: Vec<crate::adjustments::CurvePoint> = points
                .iter()
                .map(|&(x, y)| crate::adjustments::CurvePoint {
                    input: x.round().clamp(0.0, 255.0) as u8,
                    output: y.round().clamp(0.0, 255.0) as u8,
                })
                .collect();
            return crate::adjustments::curves(
                source,
                &crate::adjustments::CurvesParams {
                    rgb: crate::adjustments::CurveChannel { points: pts },
                    red: crate::adjustments::CurveChannel::default(),
                    green: crate::adjustments::CurveChannel::default(),
                    blue: crate::adjustments::CurveChannel::default(),
                },
            );
        }
        AdjustmentSpec::CurvesMulti {
            rgb,
            red,
            green,
            blue,
        } => {
            let to_ch = |pts: &[(f32, f32)]| -> crate::adjustments::CurveChannel {
                if pts.len() < 2 {
                    crate::adjustments::CurveChannel::default()
                } else {
                    crate::adjustments::CurveChannel {
                        points: pts
                            .iter()
                            .map(|&(x, y)| crate::adjustments::CurvePoint {
                                input: x.round().clamp(0.0, 255.0) as u8,
                                output: y.round().clamp(0.0, 255.0) as u8,
                            })
                            .collect(),
                    }
                }
            };
            return crate::adjustments::curves(
                source,
                &crate::adjustments::CurvesParams {
                    rgb: to_ch(rgb),
                    red: to_ch(red),
                    green: to_ch(green),
                    blue: to_ch(blue),
                },
            );
        }
        AdjustmentSpec::SelectiveColor {
            adjustments,
            relative,
        } => {
            return crate::adjustments::selective_color(source, *adjustments, *relative);
        }
        AdjustmentSpec::HueSaturation {
            hue,
            saturation,
            lightness,
            colorize,
        } => {
            let vals = crate::adjustments::HueSatValues {
                hue: hue.round() as i32,
                saturation: saturation.round() as i32,
                lightness: lightness.round() as i32,
            };
            return crate::adjustments::hue_saturation(
                source,
                &crate::adjustments::HueSaturationParams {
                    master: vals,
                    colorize: *colorize,
                    colorization: vals,
                    ranges: Vec::new(),
                },
            );
        }
        AdjustmentSpec::ColorBalance {
            shadows,
            midtones,
            highlights,
            preserve_luminosity,
        } => {
            return crate::adjustments::color_balance(
                source,
                crate::adjustments::ColorBalanceParams {
                    shadows: crate::adjustments::ColorBalanceTriplet {
                        cyan_red: shadows[0].round() as i32,
                        magenta_green: shadows[1].round() as i32,
                        yellow_blue: shadows[2].round() as i32,
                    },
                    midtones: crate::adjustments::ColorBalanceTriplet {
                        cyan_red: midtones[0].round() as i32,
                        magenta_green: midtones[1].round() as i32,
                        yellow_blue: midtones[2].round() as i32,
                    },
                    highlights: crate::adjustments::ColorBalanceTriplet {
                        cyan_red: highlights[0].round() as i32,
                        magenta_green: highlights[1].round() as i32,
                        yellow_blue: highlights[2].round() as i32,
                    },
                    preserve_luminosity: *preserve_luminosity,
                },
            );
        }
        AdjustmentSpec::ChannelMixer {
            red,
            green,
            blue,
            monochrome,
        } => {
            let mix = |a: [f32; 4]| [a[0] as f64, a[1] as f64, a[2] as f64, a[3] as f64];
            return crate::adjustments::channel_mixer(
                source,
                [mix(*red), mix(*green), mix(*blue)],
                *monochrome,
            );
        }
        AdjustmentSpec::GradientMap { stops, reverse } => {
            let gs: Vec<crate::adjustments::GradientStop> = stops
                .iter()
                .map(|&(pos, rgb)| crate::adjustments::GradientStop { location: pos, rgb })
                .collect();
            return crate::adjustments::gradient_map(source, &gs, *reverse);
        }
        AdjustmentSpec::ModernColorVibrance {
            temperature,
            tint,
            vibrance,
            saturation,
        } => {
            return crate::modern_adjustments::modern_color_vibrance(
                source,
                *temperature,
                *tint,
                *vibrance,
                *saturation,
            );
        }
        AdjustmentSpec::ModernLight {
            exposure,
            contrast,
            highlights,
            shadows,
            whites,
            blacks,
        } => {
            return crate::modern_adjustments::modern_light(
                source,
                *exposure,
                *contrast,
                *highlights,
                *shadows,
                *whites,
                *blacks,
            );
        }
        AdjustmentSpec::ModernClarityDehaze { clarity, dehaze } => {
            return crate::modern_adjustments::modern_clarity_dehaze(source, *clarity, *dehaze);
        }
        AdjustmentSpec::ModernGrain {
            amount,
            size,
            roughness,
            seed,
        } => {
            return crate::modern_adjustments::modern_grain(
                source, *amount, *size, *roughness, *seed,
            );
        }
        AdjustmentSpec::ColorLookup {
            size,
            domain_min,
            domain_max,
            table,
            ..
        } => {
            let n = *size;
            if n < 2 || table.len() < n * n * n {
                return source.clone();
            }
            let max_i = (n - 1) as f64;
            let eval_lut = |r_in: f64, g_in: f64, b_in: f64| -> (f64, f64, f64) {
                let rx = ((r_in - domain_min[0] as f64)
                    / ((domain_max[0] - domain_min[0]) as f64).max(1e-6))
                .clamp(0.0, 1.0)
                    * max_i;
                let gx = ((g_in - domain_min[1] as f64)
                    / ((domain_max[1] - domain_min[1]) as f64).max(1e-6))
                .clamp(0.0, 1.0)
                    * max_i;
                let bx = ((b_in - domain_min[2] as f64)
                    / ((domain_max[2] - domain_min[2]) as f64).max(1e-6))
                .clamp(0.0, 1.0)
                    * max_i;
                let r0 = (rx.floor() as usize).min(n - 2);
                let g0 = (gx.floor() as usize).min(n - 2);
                let b0 = (bx.floor() as usize).min(n - 2);
                let r1 = r0 + 1;
                let g1 = g0 + 1;
                let b1 = b0 + 1;
                let dr = rx - r0 as f64;
                let dg = gx - g0 as f64;
                let db = bx - b0 as f64;
                let at = |r: usize, g: usize, b: usize| -> [f64; 3] {
                    let e = table[(b * n + g) * n + r];
                    [e[0] as f64, e[1] as f64, e[2] as f64]
                };
                let c000 = at(r0, g0, b0);
                let c111 = at(r1, g1, b1);
                let (c_a, c_b, wa, wb, wc) = if dr >= dg {
                    if dg >= db {
                        (at(r1, g0, b0), at(r1, g1, b0), dr - dg, dg - db, db)
                    } else if dr >= db {
                        (at(r1, g0, b0), at(r1, g0, b1), dr - db, db - dg, dg)
                    } else {
                        (at(r0, g0, b1), at(r1, g0, b1), db - dr, dr - dg, dg)
                    }
                } else if db > dg {
                    (at(r0, g0, b1), at(r0, g1, b1), db - dg, dg - dr, dr)
                } else if db > dr {
                    (at(r0, g1, b0), at(r0, g1, b1), dg - db, db - dr, dr)
                } else {
                    (at(r0, g1, b0), at(r1, g1, b0), dg - dr, dr - db, db)
                };
                let w0 = 1.0 - wa - wb - wc;
                (
                    (c000[0] * w0 + c_a[0] * wa + c_b[0] * wb + c111[0] * wc).clamp(0.0, 1.0),
                    (c000[1] * w0 + c_a[1] * wa + c_b[1] * wb + c111[1] * wc).clamp(0.0, 1.0),
                    (c000[2] * w0 + c_a[2] * wa + c_b[2] * wb + c111[2] * wc).clamp(0.0, 1.0),
                )
            };
            let mut dst = source.clone();
            match source.depth() {
                PixelDepth::U8 => {
                    for px in dst.bytes_mut().chunks_exact_mut(4) {
                        let (r, g, b) = eval_lut(
                            px[0] as f64 / 255.0,
                            px[1] as f64 / 255.0,
                            px[2] as f64 / 255.0,
                        );
                        px[0] = (r * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
                        px[1] = (g * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
                        px[2] = (b * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
                    }
                }
                PixelDepth::U16 => {
                    for px in dst.u16_slice_mut().unwrap().chunks_exact_mut(4) {
                        let r15 = ((px[0] as i32) * 32_768 + 32_767) / 65_535;
                        let g15 = ((px[1] as i32) * 32_768 + 32_767) / 65_535;
                        let b15 = ((px[2] as i32) * 32_768 + 32_767) / 65_535;
                        let (r, g, b) = eval_lut(
                            r15 as f64 / 32_768.0,
                            g15 as f64 / 32_768.0,
                            b15 as f64 / 32_768.0,
                        );
                        let ro = (r * 32_768.0 + 0.5).floor().clamp(0.0, 32_768.0) as i32;
                        let go = (g * 32_768.0 + 0.5).floor().clamp(0.0, 32_768.0) as i32;
                        let bo = (b * 32_768.0 + 0.5).floor().clamp(0.0, 32_768.0) as i32;
                        px[0] = ((ro * 65_535 + 16_384) / 32_768) as u16;
                        px[1] = ((go * 65_535 + 16_384) / 32_768) as u16;
                        px[2] = ((bo * 65_535 + 16_384) / 32_768) as u16;
                    }
                }
                PixelDepth::F32 => {
                    for y in 0..dst.height() {
                        for x in 0..dst.width() {
                            let p = source.get_pixel_f32(x, y);
                            let (r, g, b) = eval_lut(p.r as f64, p.g as f64, p.b as f64);
                            dst.set_pixel_f32(x, y, Pixel::new(r as f32, g as f32, b as f32, p.a));
                        }
                    }
                }
            }
            return dst;
        }
    }
    out
}

/// Evaluates effective mask coverage (`0.0..=1.0`) for a layer at `(x, y)` applying `Density` and `Invert`.
fn sample_layer_mask(layer: &Layer, x: u32, y: u32, canvas_w: u32, depth: PixelDepth) -> f32 {
    let mut cov = 1.0f32;
    if let Some(mask) = &layer.mask {
        if layer.mask_properties.enabled {
            let raw = if x < mask.width() && y < mask.height() {
                mask.get_pixel_f32(x, y).r
            } else {
                0.0
            };
            let v = if layer.mask_properties.inverted {
                1.0 - unit(raw)
            } else {
                unit(raw)
            };
            let density = unit(layer.mask_properties.density);
            cov = if density >= 1.0 {
                v
            } else if density <= 0.0 {
                1.0
            } else if depth == PixelDepth::F32 {
                let d_byte = (density * 255.0).round();
                1.0 - (d_byte * (1.0 / 255.0)) * (1.0 - v)
            } else {
                let m = depth.working_max();
                let half = m / 2;
                let d_work = ps_opacity_working(density, depth);
                let mw = ps_working_from_f32(v, depth);
                let eff = m - ((m - mw) * d_work + half) / m;
                ps_normalized_from_working(eff, depth)
            };
        }
    }
    if let Some(vm) = &layer.vector_mask {
        let idx = (y as usize) * (canvas_w as usize) + (x as usize);
        if let Some(&v) = vm.get(idx) {
            let v = unit(v);
            let density = layer
                .vector_mask_data
                .as_ref()
                .map_or(1.0, |d| unit(d.density));
            let vm_cov = if density >= 1.0 {
                v
            } else if depth == PixelDepth::F32 {
                let d_byte = (density * 255.0).round();
                1.0 - (d_byte * (1.0 / 255.0)) * (1.0 - v)
            } else {
                let m = depth.working_max();
                let half = m / 2;
                let d_work = ps_opacity_working(density, depth);
                let mw = ps_working_from_f32(v, depth);
                let eff = m - ((m - mw) * d_work + half) / m;
                ps_normalized_from_working(eff, depth)
            };
            cov *= vm_cov;
        }
    }
    cov
}

/// Shifts a rendered canvas-sized surface by `(offset_x, offset_y)`.
fn apply_layer_offset(src: Surface, offset_x: i32, offset_y: i32) -> Surface {
    if offset_x == 0 && offset_y == 0 {
        return src;
    }
    let w = src.width();
    let h = src.height();
    let mut placed = Surface::new_with_depth(w, h, src.depth(), src.color_encoding());
    for y in 0..h {
        let sy = y as i32 - offset_y;
        if sy < 0 || sy >= h as i32 {
            continue;
        }
        for x in 0..w {
            let sx = x as i32 - offset_x;
            if sx < 0 || sx >= w as i32 {
                continue;
            }
            placed.set_pixel_f32(x, y, src.get_pixel_f32(sx as u32, sy as u32));
        }
    }
    placed
}

/// Renders a single leaf layer (raster, paged raster, solid fill, text, vector shape, smart object)
/// aligned to the document canvas.
fn render_leaf_surface(doc: &Document, layer: &Layer) -> Result<Surface, &'static str> {
    let w = doc.width;
    let h = doc.height;
    let depth = doc.depth;
    let enc = doc.color_encoding;
    let live_vmask = if layer.vector_mask.is_some() {
        None
    } else {
        layer
            .vector_mask_data
            .as_ref()
            .filter(|vm| vm.enabled)
            .map(|vm| crate::vector_engine::rasterize_vector_mask(vm, w, h))
    };
    let has_mask = (layer.mask.is_some() && layer.mask_properties.enabled)
        || layer.vector_mask.is_some()
        || live_vmask.is_some();

    let mut out = match &layer.content {
        LayerContent::Raster(surf) => {
            if surf.width() == w
                && surf.height() == h
                && surf.depth() == depth
                && surf.color_encoding() == enc
                && layer.offset_x == 0
                && layer.offset_y == 0
                && !has_mask
            {
                return Ok((**surf).clone());
            }
            let src = if surf.depth() == depth && surf.color_encoding() == enc {
                surf.as_ref().clone()
            } else {
                surf.converted(depth, enc)
            };
            if src.width() == w && src.height() == h && layer.offset_x == 0 && layer.offset_y == 0 {
                src
            } else {
                let mut placed = Surface::new_with_depth(w, h, depth, enc);
                for y in 0..h {
                    let sy = y as i32 - layer.offset_y;
                    if sy < 0 || sy >= src.height() as i32 {
                        continue;
                    }
                    for x in 0..w {
                        let sx = x as i32 - layer.offset_x;
                        if sx < 0 || sx >= src.width() as i32 {
                            continue;
                        }
                        placed.set_pixel_f32(x, y, src.get_pixel_f32(sx as u32, sy as u32));
                    }
                }
                placed
            }
        }
        LayerContent::PagedRaster(paged) => {
            let dense = paged.to_dense()?;
            if dense.depth() == depth && dense.color_encoding() == enc {
                dense
            } else {
                dense.converted(depth, enc)
            }
        }
        LayerContent::SolidFill(px) => Surface::filled_pixel(w, h, depth, enc, *px),
        LayerContent::GradientFill(spec) => {
            crate::gradients::render_gradient_fill(spec, w, h, depth, enc)
        }
        LayerContent::VectorShape(shape) => {
            if let Some(cached) = &layer.psd_raster_cache {
                if cached.width() == w
                    && cached.height() == h
                    && cached.depth() == depth
                    && cached.color_encoding() == enc
                {
                    (**cached).clone()
                } else {
                    cached.converted(depth, enc)
                }
            } else {
                let rendered = crate::vector_engine::render_vector_shape(shape, w, h, depth, enc);
                apply_layer_offset(rendered, layer.offset_x, layer.offset_y)
            }
        }
        LayerContent::Text(text) => {
            if let Some(cached) = &layer.psd_raster_cache {
                if cached.width() == w
                    && cached.height() == h
                    && cached.depth() == depth
                    && cached.color_encoding() == enc
                {
                    (**cached).clone()
                } else {
                    cached.converted(depth, enc)
                }
            } else {
                let rendered = crate::text_engine::render_text_layer(text, w, h, depth, enc);
                apply_layer_offset(rendered, layer.offset_x, layer.offset_y)
            }
        }
        LayerContent::SmartObject(so) => {
            let rendered = crate::smart_object_engine::render_smart_object(so, w, h, depth, enc);
            apply_layer_offset(rendered, layer.offset_x, layer.offset_y)
        }
        LayerContent::Adjustment(_) | LayerContent::Group { .. } => {
            Surface::new_with_depth(w, h, depth, enc)
        }
    };

    if has_mask {
        let feathered_mask: Option<Surface> =
            if layer.mask_properties.enabled && layer.mask_properties.feather > 0.0 {
                layer.mask.as_ref().map(|m| {
                    let promoted = if depth == PixelDepth::U16 && m.depth() == PixelDepth::U8 {
                        m.converted(PixelDepth::U16, ColorEncoding::SRgb)
                    } else {
                        (**m).clone()
                    };
                    crate::filters::feather_mask(&promoted, layer.mask_properties.feather as f64)
                })
            } else {
                None
            };
        let mut layer_with_mask;
        let sample_layer = if let Some(fm) = feathered_mask {
            layer_with_mask = layer.clone();
            layer_with_mask.mask = Some(std::sync::Arc::new(fm));
            &layer_with_mask
        } else {
            layer
        };
        for y in 0..h {
            let row = (y as usize) * (w as usize);
            for x in 0..w {
                let mut mask_cov = sample_layer_mask(sample_layer, x, y, w, depth);
                if let Some(ref vm) = live_vmask {
                    if let Some(&v) = vm.get(row + x as usize) {
                        mask_cov *= unit(v);
                    }
                }
                let sp = out.get_pixel_f32(x, y);
                let new_a = if depth == PixelDepth::F32 {
                    unit(sp.a) * mask_cov
                } else {
                    let m = depth.working_max();
                    let sa = ps_working_from_f32(sp.a, depth);
                    let ma = ps_working_from_f32(mask_cov, depth);
                    ps_normalized_from_working((sa * ma + m / 2) / m, depth)
                };
                out.set_pixel_f32(x, y, Pixel::new(sp.r, sp.g, sp.b, new_a));
            }
        }
    }

    Ok(out)
}

/// Composites a single source surface onto `target` respecting all 27 blend modes, Fill Opacity,
/// `Blend If`, Shallow/Deep `Knockout`, channel restrictions, and 2-step Normal group opacity.
#[allow(clippy::too_many_arguments)]
fn composite_layer_onto(
    target: &mut Surface,
    source: &Surface,
    layer: &Layer,
    is_group: bool,
    target_is_clear: bool,
    scope: &KnockoutScope<'_>,
) -> Result<(), &'static str> {
    let w = target.width();
    let h = target.height();
    let depth = target.depth();
    let linear = depth == PixelDepth::F32 && target.color_encoding() == ColorEncoding::LinearRgb;
    let op = unit(layer.opacity);
    let fill = unit(layer.blending.fill_opacity);
    let bif = layer.blending.blend_if.unwrap_or_default();
    let has_bif = !bif.is_default();
    let knockout = layer.blending.knockout;
    let restr = layer.blending.restricted_channels;
    let is_group_two_step = is_group && layer.blend_mode == BlendMode::Normal && op < 1.0;

    // Fast zero-copy path for opaque/full-opacity bottom layer over clear canvas.
    if target_is_clear
        && !is_group_two_step
        && op >= 1.0
        && fill >= 1.0
        && !has_bif
        && knockout.is_none()
        && !restr.is_restricted()
    {
        *target = source.clone();
        return Ok(());
    }

    // Photoshop 27.2.0 default "Blend Text Colors Using Gamma: 1.45" for Type Layers in Normal mode.
    if matches!(layer.content, LayerContent::Text(_))
        && layer.blend_mode == BlendMode::Normal
        && depth != PixelDepth::F32
        && !has_bif
        && knockout.is_none()
        && !restr.is_restricted()
    {
        let eff_op = (op * fill).clamp(0.0, 1.0);
        let s2l = |u: f64| -> f64 {
            if u <= 0.04045 {
                u / 12.92
            } else {
                ((u + 0.055) / 1.055).powf(2.4)
            }
        };
        let l2s = |u: f64| -> f64 {
            if u <= 0.0031308 {
                u * 12.92
            } else {
                1.055 * u.max(0.0).powf(1.0 / 2.4) - 0.055
            }
        };
        for y in 0..h {
            for x in 0..w {
                let sp = source.get_pixel_f32(x, y);
                let sa = (sp.a * eff_op).clamp(0.0, 1.0) as f64;
                if sa <= 0.0 {
                    continue;
                }
                if sa >= 1.0 {
                    target.set_pixel_f32(x, y, Pixel::new(sp.r, sp.g, sp.b, 1.0));
                    continue;
                }
                let bg = target.get_pixel_f32(x, y);
                let ba = bg.a.clamp(0.0, 1.0) as f64;
                let out_a = sa + ba * (1.0 - sa);
                if out_a <= 0.0 {
                    continue;
                }
                let blend_ch = |bg_c: f32, fg_c: f32| -> f32 {
                    let cb = s2l(bg_c.clamp(0.0, 1.0) as f64).powf(1.0 / 1.45);
                    let cf = s2l(fg_c.clamp(0.0, 1.0) as f64).powf(1.0 / 1.45);
                    let mix = (cf * sa + cb * ba * (1.0 - sa)) / out_a;
                    l2s(mix.max(0.0).powf(1.45)).clamp(0.0, 1.0) as f32
                };
                target.set_pixel_f32(
                    x,
                    y,
                    Pixel::new(
                        blend_ch(bg.r, sp.r),
                        blend_ch(bg.g, sp.g),
                        blend_ch(bg.b, sp.b),
                        out_a.clamp(0.0, 1.0) as f32,
                    ),
                );
            }
        }
        return Ok(());
    }

    // Fast parallel packed-RGBA8 path (Build 1089 40x compositor).
    if depth == PixelDepth::U8
        && !is_group_two_step
        && fill >= 1.0
        && !has_bif
        && knockout.is_none()
    {
        blend_rgba8_with_options(
            target,
            source,
            layer.blend_mode,
            op,
            (restr.keep_red, restr.keep_green, restr.keep_blue),
        );
        return Ok(());
    }

    // Knockout path (Shallow / Deep across U8, U16, linear F32).
    if let Some(ko_mode) = knockout {
        let (ko_surf, ko_opaque) = scope.target(ko_mode);
        for y in 0..h {
            for x in 0..w {
                let sp = source.get_pixel_f32(x, y);
                if sp.a <= 0.0 {
                    continue;
                }
                let bg = target.get_pixel_f32(x, y);
                let revealed = ko_surf.map(|s| s.get_pixel_f32(x, y));
                if let Some(mut out_px) = composite_knockout_pixel(
                    bg,
                    sp,
                    revealed,
                    layer.blend_mode,
                    op,
                    fill,
                    ko_opaque,
                    depth,
                )? {
                    if restr.is_restricted() {
                        out_px = Pixel::new(
                            if restr.keep_red { bg.r } else { out_px.r },
                            if restr.keep_green { bg.g } else { out_px.g },
                            if restr.keep_blue { bg.b } else { out_px.b },
                            out_px.a,
                        );
                    }
                    target.set_pixel_f32(x, y, out_px);
                }
            }
        }
        return Ok(());
    }

    // Exact integer working-grid path for RGB8 & RGB16 with Fill Opacity, Blend If, and 2-step Group opacity.
    if depth != PixelDepth::F32 {
        let m = depth.working_max();
        let half = m / 2;
        let op_work = ps_opacity_working(op, depth);
        let fill_work = ps_opacity_working(fill, depth);

        for y in 0..h {
            for x in 0..w {
                let sp = source.get_pixel_f32(x, y);
                let s_alpha = ps_working_from_f32(sp.a, depth);
                if s_alpha <= 0 {
                    continue;
                }
                let bg = target.get_pixel_f32(x, y);

                let mut out_px = if is_group_two_step && bg.a >= 1.0 && !has_bif && fill_work == m {
                    let over_full = blend_integer_pixel(bg, sp, BlendMode::Normal, m, depth);
                    blend_integer_pixel(
                        bg,
                        Pixel::new(over_full.r, over_full.g, over_full.b, 1.0),
                        BlendMode::Normal,
                        op_work,
                        depth,
                    )
                } else {
                    let filled = (s_alpha * fill_work + half) / m;
                    if !has_bif {
                        let eff_op = (filled * op_work + half) / m;
                        if eff_op <= 0 {
                            continue;
                        }
                        blend_integer_pixel(
                            bg,
                            Pixel::new(sp.r, sp.g, sp.b, 1.0),
                            layer.blend_mode,
                            eff_op,
                            depth,
                        )
                    } else {
                        composite_integer_blend_if_pixel(
                            bg,
                            sp,
                            filled,
                            op_work,
                            layer.blend_mode,
                            &bif,
                            depth,
                        )
                    }
                };

                if restr.is_restricted() {
                    out_px = Pixel::new(
                        if restr.keep_red { bg.r } else { out_px.r },
                        if restr.keep_green { bg.g } else { out_px.g },
                        if restr.keep_blue { bg.b } else { out_px.b },
                        out_px.a,
                    );
                }
                target.set_pixel_f32(x, y, out_px);
            }
        }
        return Ok(());
    }

    // Linear / sRGB Float32 HDR path.
    let op_eff = (ps_opacity_working(op, PixelDepth::U8) as f32) / 255.0;
    let fill_eff = (ps_opacity_working(fill, PixelDepth::U8) as f32) / 255.0;
    for y in 0..h {
        for x in 0..w {
            let sp = source.get_pixel_f32(x, y);
            if sp.a <= 1e-6 {
                continue;
            }
            let bg = target.get_pixel_f32(x, y);
            let bif_factor = if has_bif {
                evaluate_blend_if_continuous(&bif, sp, bg, linear)
            } else {
                1.0
            };
            if bif_factor <= 1e-6 {
                continue;
            }
            let eff_opacity = sp.a * op_eff * fill_eff * bif_factor;
            if eff_opacity <= 1e-6 {
                continue;
            }
            let mut out_px = blend_linear_hdr_pixel(
                bg,
                Pixel::new(sp.r, sp.g, sp.b, 1.0),
                eff_opacity,
                layer.blend_mode,
            );
            if restr.is_restricted() {
                out_px = Pixel::new(
                    if restr.keep_red { bg.r } else { out_px.r },
                    if restr.keep_green { bg.g } else { out_px.g },
                    if restr.keep_blue { bg.b } else { out_px.b },
                    out_px.a,
                );
            }
            target.set_pixel_f32(x, y, out_px);
        }
    }
    Ok(())
}

/// Exact Photoshop 27.2.0 integer two-stage `Blend If` pixel blend (matches `Phase2CompositingEngine` L908–934).
#[inline]
fn composite_integer_blend_if_pixel(
    bg: Pixel,
    sp: Pixel,
    filled: i32,
    op_work: i32,
    mode: BlendMode,
    bif: &BlendIfSettings,
    depth: PixelDepth,
) -> Pixel {
    let m = depth.working_max();
    let half = m / 2;
    let (src_weight, has_fg) = integer_blend_if_coverage(sp, bif, false, depth);
    let bg_alpha = ps_working_from_f32(bg.a, depth);
    let (dst_weight, has_bg) = if bg_alpha == 0 {
        (m, false)
    } else {
        integer_blend_if_coverage(bg, bif, true, depth)
    };
    let src_gated = (filled * src_weight + half) / m;
    if src_gated <= 0 {
        return bg;
    }

    if mode == BlendMode::Normal && has_fg && has_bg {
        let weight = op_work - (((op_work * (m - dst_weight) + half) / m) * bg_alpha + half) / m;
        if weight <= 0 {
            return bg;
        }
        let inter = integer_normal_composite(bg, sp, src_gated, depth);
        attenuate_pass_through(bg, inter, weight, depth)
    } else {
        let alpha = (src_gated * op_work + half) / m;
        if bg_alpha == m && has_bg && dst_weight != m {
            if alpha <= 0 || dst_weight <= 0 {
                return bg;
            }
            let inter =
                blend_integer_pixel(bg, Pixel::new(sp.r, sp.g, sp.b, 1.0), mode, alpha, depth);
            integer_normal_composite(bg, inter, dst_weight, depth)
        } else {
            let vis = alpha - (((alpha * (m - dst_weight) + half) / m) * bg_alpha + half) / m;
            if vis <= 0 {
                return bg;
            }
            blend_integer_pixel(bg, Pixel::new(sp.r, sp.g, sp.b, 1.0), mode, vis, depth)
        }
    }
}

/// Blends an adjusted surface onto `target` honoring mask coverage, opacity, and blend mode.
fn blend_adjusted_onto(
    target: &mut Surface,
    adjusted: &Surface,
    layer: &Layer,
    preserve_base_alpha: bool,
) {
    let w = target.width();
    let h = target.height();
    let depth = target.depth();
    let live_vmask = if layer.vector_mask.is_some() {
        None
    } else {
        layer
            .vector_mask_data
            .as_ref()
            .filter(|vm| vm.enabled)
            .map(|vm| crate::vector_engine::rasterize_vector_mask(vm, w, h))
    };
    let has_mask = (layer.mask.is_some() && layer.mask_properties.enabled)
        || layer.vector_mask.is_some()
        || live_vmask.is_some();

    if !preserve_base_alpha
        && !has_mask
        && layer.blend_mode == BlendMode::Normal
        && layer.opacity >= 1.0
    {
        *target = adjusted.clone();
        return;
    }

    let op_work = ps_opacity_working(layer.opacity, depth);
    for y in 0..h {
        let row = (y as usize) * (w as usize);
        for x in 0..w {
            let dp = target.get_pixel_f32(x, y);
            if preserve_base_alpha && dp.a <= 0.0 {
                continue;
            }
            let mask_alpha = if has_mask {
                let mut m = sample_layer_mask(layer, x, y, w, depth);
                if let Some(ref vm) = live_vmask {
                    if let Some(&v) = vm.get(row + x as usize) {
                        m *= unit(v);
                    }
                }
                m
            } else {
                1.0
            };
            if mask_alpha <= 0.0 {
                continue;
            }
            let ap = adjusted.get_pixel_f32(x, y);
            let out = if depth == PixelDepth::F32 {
                blend_linear_hdr_pixel(
                    Pixel::new(dp.r, dp.g, dp.b, 1.0),
                    Pixel::new(ap.r, ap.g, ap.b, mask_alpha),
                    layer.opacity,
                    layer.blend_mode,
                )
            } else {
                blend_integer_pixel(
                    Pixel::new(dp.r, dp.g, dp.b, 1.0),
                    Pixel::new(ap.r, ap.g, ap.b, mask_alpha),
                    layer.blend_mode,
                    op_work,
                    depth,
                )
            };
            target.set_pixel_f32(x, y, Pixel::new(out.r, out.g, out.b, dp.a));
        }
    }
}

/// Recursively composites all children of `parent_id` into `target`.
fn composite_layer_list(
    doc: &Document,
    parent_id: Option<LayerId>,
    target: &mut Surface,
    initial_clear: bool,
    scope: &KnockoutScope<'_>,
) -> Result<(), &'static str> {
    let list = doc.children_of(parent_id);
    let mut target_is_clear = initial_clear;
    let w = doc.width;
    let h = doc.height;
    let depth = doc.depth;

    let mut i = 0;
    while i < list.len() {
        let base = list[i];
        if !base.visible || base.clipped {
            i += 1;
            continue;
        }
        let mut clipped_children: Vec<&Layer> = Vec::new();
        let mut j = i + 1;
        while j < list.len() && list[j].clipped {
            if list[j].visible {
                clipped_children.push(list[j]);
            }
            j += 1;
        }
        i = j;

        if let LayerContent::Adjustment(spec) = &base.content {
            let adjusted = apply_adjustment(spec, target);
            blend_adjusted_onto(target, &adjusted, base, false);
            target_is_clear = false;
            continue;
        }

        if let LayerContent::Group { pass_through: true } = base.content {
            let before_snapshot = target.clone();
            let sub_scope = scope.entering(
                &before_snapshot,
                before_snapshot.is_opaque(),
                target_is_clear,
            );
            composite_layer_list(doc, Some(base.id), target, target_is_clear, &sub_scope)?;
            if base.opacity < 1.0 && depth != PixelDepth::F32 {
                let op_work = ps_opacity_working(base.opacity, depth);
                for y in 0..h {
                    for x in 0..w {
                        let before_px = before_snapshot.get_pixel_f32(x, y);
                        let after_px = target.get_pixel_f32(x, y);
                        target.set_pixel_f32(
                            x,
                            y,
                            attenuate_pass_through(before_px, after_px, op_work, depth),
                        );
                    }
                }
            }
            target_is_clear = false;
            continue;
        }

        let is_group = matches!(base.content, LayerContent::Group { .. });
        let mut layer_surf = if is_group {
            let mut sub_canvas = Surface::new_with_depth(w, h, depth, doc.color_encoding);
            let isolated = KnockoutScope::ISOLATED;
            composite_layer_list(doc, Some(base.id), &mut sub_canvas, true, &isolated)?;
            sub_canvas
        } else {
            render_leaf_surface(doc, base)?
        };

        // Composite clipped layers directly into `layer_surf` while preserving `layer_surf`'s alpha.
        for child in clipped_children {
            if let LayerContent::Adjustment(spec) = &child.content {
                let adjusted = apply_adjustment(spec, &layer_surf);
                blend_adjusted_onto(&mut layer_surf, &adjusted, child, true);
                continue;
            }
            let child_surf = render_leaf_surface(doc, child)?;
            let op_work = ps_opacity_working(child.opacity, depth);
            for y in 0..h {
                for x in 0..w {
                    let bp = layer_surf.get_pixel_f32(x, y);
                    if bp.a <= 0.0 {
                        continue;
                    }
                    let cp = child_surf.get_pixel_f32(x, y);
                    if cp.a <= 0.0 {
                        continue;
                    }
                    let blended = if depth == PixelDepth::F32 {
                        blend_linear_hdr_pixel(
                            Pixel::new(bp.r, bp.g, bp.b, 1.0),
                            cp,
                            child.opacity,
                            child.blend_mode,
                        )
                    } else {
                        blend_integer_pixel(
                            Pixel::new(bp.r, bp.g, bp.b, 1.0),
                            cp,
                            child.blend_mode,
                            op_work,
                            depth,
                        )
                    };
                    layer_surf.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(blended.r, blended.g, blended.b, bp.a),
                    );
                }
            }
        }

        if let Some(styles) = &base.styles {
            if styles.has_any_enabled() {
                let mut eff = styles.clone();
                eff.layer_opacity = base.opacity;
                eff.fill_opacity = base.blending.fill_opacity;
                eff.layer_blend_mode = base.blend_mode;
                eff.blend_interior_as_group = base.blending.blend_interior_as_group;
                *target = crate::layer_styles::render_layer_style(&layer_surf, target, &eff);
                target_is_clear = false;
                continue;
            }
        }

        composite_layer_onto(target, &layer_surf, base, is_group, target_is_clear, scope)?;
        target_is_clear = false;
    }

    Ok(())
}
