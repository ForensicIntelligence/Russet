//! Geometry, selection, mask, fill, canvas, crop, align, affine/perspective transform,
//! and 4×4 bicubic Bézier `ObAr` mesh warp primitives for Russet's Photoshop `.atn` engine.

use std::sync::Arc;

use rayon::prelude::*;
use russet_core::{
    BlendMode, ColorEncoding, Document, Layer, LayerContent, LayerId, Pixel, PixelDepth,
    SelectionMask, Surface, VectorPath,
};

use crate::atn_descriptors::scale_layer_styles;
use crate::blend::blend_integer_rgb;
use crate::filters::feather_mask;
use crate::resample::{resize, ResamplingMethod};
use crate::vector_engine::rasterize_path_coverage;
use crate::warp::{perspective_transform, solve_homography};

/// Boolean mode for combining two `SelectionMask` instances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionCombineOp {
    Replace,
    Add,
    Subtract,
    Intersect,
}

/// Rasterizes a `VectorPath` into an antialiased `SelectionMask` with optional Gaussian feather.
pub fn rasterize_path_to_selection(
    path: &VectorPath,
    width: u32,
    height: u32,
    feather_px: f64,
) -> SelectionMask {
    let cov_f32 = rasterize_path_coverage(path, width, height, true);
    let mut coverage: Vec<u8> = cov_f32
        .into_iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8)
        .collect();
    if feather_px > 0.05 {
        coverage = feather_coverage(&coverage, width, height, feather_px);
    }
    SelectionMask {
        width,
        height,
        coverage,
    }
}

/// Applies calibrated Photoshop Gaussian mask feathering to a raw `u8` coverage buffer.
pub fn feather_coverage(cov: &[u8], width: u32, height: u32, radius: f64) -> Vec<u8> {
    if radius <= 0.05 || width == 0 || height == 0 {
        return cov.to_vec();
    }
    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    for (i, &c) in cov.iter().enumerate() {
        let o = i * 4;
        rgba[o] = c;
        rgba[o + 1] = c;
        rgba[o + 2] = c;
        rgba[o + 3] = 255;
    }
    if let Ok(surf) = Surface::from_rgba8(width, height, rgba) {
        let feathered = feather_mask(&surf, radius);
        let bytes = feathered.bytes();
        return (0..(width as usize) * (height as usize))
            .map(|i| bytes[i * 4])
            .collect();
    }
    cov.to_vec()
}

/// Combines `incoming` into `current` using `op`.
pub fn combine_selections(
    current: Option<&SelectionMask>,
    incoming: SelectionMask,
    op: SelectionCombineOp,
) -> Option<SelectionMask> {
    let w = incoming.width;
    let h = incoming.height;
    let n = (w as usize) * (h as usize);
    let out = match (current, op) {
        (_, SelectionCombineOp::Replace) | (None, SelectionCombineOp::Add) => incoming.coverage,
        (None, SelectionCombineOp::Subtract) | (None, SelectionCombineOp::Intersect) => {
            vec![0u8; n]
        }
        (Some(cur), SelectionCombineOp::Add) => (0..n)
            .map(|i| {
                cur.coverage
                    .get(i)
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(incoming.coverage[i])
            })
            .collect(),
        (Some(cur), SelectionCombineOp::Subtract) => (0..n)
            .map(|i| {
                cur.coverage
                    .get(i)
                    .copied()
                    .unwrap_or(0)
                    .saturating_sub(incoming.coverage[i])
            })
            .collect(),
        (Some(cur), SelectionCombineOp::Intersect) => (0..n)
            .map(|i| {
                let a = cur.coverage.get(i).copied().unwrap_or(0) as u32;
                let b = incoming.coverage[i] as u32;
                ((a * b + 127) / 255) as u8
            })
            .collect(),
    };
    if out.iter().all(|&v| v == 0) {
        None
    } else {
        Some(SelectionMask {
            width: w,
            height: h,
            coverage: out,
        })
    }
}

/// Inverts a selection mask (`255 - c`).
pub fn invert_selection(sel: &SelectionMask) -> SelectionMask {
    SelectionMask {
        width: sel.width,
        height: sel.height,
        coverage: sel.coverage.iter().map(|&c| 255 - c).collect(),
    }
}

/// Expands (dilates, `radius > 0`) or contracts (erodes, `radius < 0`) a selection mask using
/// Photoshop 27.2.0's calibrated `(radius + 0.5)` circular Euclidean disc kernel.
pub fn expand_selection(sel: &SelectionMask, radius: f64) -> SelectionMask {
    let contract = radius < 0.0;
    let abs_r = radius.abs();
    let r = abs_r.round() as i32;
    if r == 0 {
        return sel.clone();
    }
    let w = sel.width as i32;
    let h = sel.height as i32;
    let r2 = (abs_r + 0.5) * (abs_r + 0.5);
    let mut offsets = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            if ((dx * dx + dy * dy) as f64) <= r2 {
                offsets.push((dx, dy));
            }
        }
    }
    let src = &sel.coverage;
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(sel.width as usize)
        .enumerate()
        .for_each(|(yu, row)| {
            let y = yu as i32;
            for x in 0..w {
                if contract {
                    let mut mn = 255u8;
                    for &(dx, dy) in &offsets {
                        let sx = (x + dx).clamp(0, w - 1);
                        let sy = (y + dy).clamp(0, h - 1);
                        let v = src[(sy * w + sx) as usize];
                        if v < mn {
                            mn = v;
                            if mn == 0 {
                                break;
                            }
                        }
                    }
                    row[x as usize] = mn;
                } else {
                    let mut mx = 0u8;
                    for &(dx, dy) in &offsets {
                        let sx = (x + dx).clamp(0, w - 1);
                        let sy = (y + dy).clamp(0, h - 1);
                        let v = src[(sy * w + sx) as usize];
                        if v > mx {
                            mx = v;
                            if mx == 255 {
                                break;
                            }
                        }
                    }
                    row[x as usize] = mx;
                }
            }
        });
    SelectionMask {
        width: sel.width,
        height: sel.height,
        coverage: dst,
    }
}

/// Photoshop 27.2.0 calibrated `Select > Modify > Border`:
/// 4-connected L1 distance outside and 8-connected L-infinity distance inside,
/// with linear falloff `max(0, 255 - d * ceil(255 / amount))`.
pub fn border_selection(sel: &SelectionMask, amount: usize) -> SelectionMask {
    let w = sel.width as usize;
    let h = sel.height as usize;
    let n = w * h;
    if amount == 0 || n == 0 {
        return SelectionMask {
            width: sel.width,
            height: sel.height,
            coverage: vec![0u8; n],
        };
    }
    let inf = amount + 2;
    let mut dist_out = vec![inf; n];
    let mut dist_in = vec![inf; n];
    let mut q_out = Vec::with_capacity(n);
    let mut q_in = Vec::with_capacity(n);
    for i in 0..n {
        if sel.coverage[i] >= 128 {
            dist_out[i] = 0;
            q_out.push(i);
        } else {
            dist_in[i] = 0;
            q_in.push(i);
        }
    }
    let mut head = 0usize;
    while head < q_out.len() {
        let cur = q_out[head];
        head += 1;
        let nd = dist_out[cur] + 1;
        if nd > amount {
            continue;
        }
        let cx = cur % w;
        let cy = cur / w;
        if cx > 0 && dist_out[cur - 1] > nd {
            dist_out[cur - 1] = nd;
            q_out.push(cur - 1);
        }
        if cx + 1 < w && dist_out[cur + 1] > nd {
            dist_out[cur + 1] = nd;
            q_out.push(cur + 1);
        }
        if cy > 0 && dist_out[cur - w] > nd {
            dist_out[cur - w] = nd;
            q_out.push(cur - w);
        }
        if cy + 1 < h && dist_out[cur + w] > nd {
            dist_out[cur + w] = nd;
            q_out.push(cur + w);
        }
    }
    head = 0;
    while head < q_in.len() {
        let cur = q_in[head];
        head += 1;
        let nd = dist_in[cur] + 1;
        if nd > amount {
            continue;
        }
        let cx = (cur % w) as isize;
        let cy = (cur / w) as isize;
        for dy in -1isize..=1 {
            let ny = cy + dy;
            if ny < 0 || ny >= h as isize {
                continue;
            }
            for dx in -1isize..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = cx + dx;
                if nx < 0 || nx >= w as isize {
                    continue;
                }
                let ni = ny as usize * w + nx as usize;
                if dist_in[ni] > nd {
                    dist_in[ni] = nd;
                    q_in.push(ni);
                }
            }
        }
    }
    let step = 255usize.div_ceil(amount);
    let mut out = vec![0u8; n];
    for i in 0..n {
        let d = if sel.coverage[i] >= 128 {
            dist_in[i]
        } else {
            dist_out[i]
        };
        if d >= 1 && d <= amount {
            out[i] = 255usize.saturating_sub((d - 1) * step) as u8;
        }
    }
    SelectionMask {
        width: sel.width,
        height: sel.height,
        coverage: out,
    }
}

/// Builds a selection mask from a surface's alpha channel.
pub fn selection_from_alpha(
    surface: &Surface,
    canvas_w: u32,
    canvas_h: u32,
    ox: i32,
    oy: i32,
) -> SelectionMask {
    let mut coverage = vec![0u8; (canvas_w as usize) * (canvas_h as usize)];
    let u8_surf = if surface.depth() == PixelDepth::U8 {
        None
    } else {
        Some(surface.converted(PixelDepth::U8, ColorEncoding::SRgb))
    };
    let s = u8_surf.as_ref().unwrap_or(surface);
    let bytes = s.bytes();
    let sw = s.width() as i32;
    let sh = s.height() as i32;
    for y in 0..canvas_h as i32 {
        let sy = y - oy;
        if sy < 0 || sy >= sh {
            continue;
        }
        for x in 0..canvas_w as i32 {
            let sx = x - ox;
            if sx < 0 || sx >= sw {
                continue;
            }
            coverage[(y as usize) * (canvas_w as usize) + (x as usize)] =
                bytes[((sy * sw + sx) as usize) * 4 + 3];
        }
    }
    SelectionMask {
        width: canvas_w,
        height: canvas_h,
        coverage,
    }
}

/// Builds a selection mask from a grayscale mask/channel surface (red channel = coverage).
pub fn selection_from_channel_surface(
    surface: &Surface,
    canvas_w: u32,
    canvas_h: u32,
) -> SelectionMask {
    let mut coverage = vec![0u8; (canvas_w as usize) * (canvas_h as usize)];
    let u8_surf = if surface.depth() == PixelDepth::U8 {
        None
    } else {
        Some(surface.converted(PixelDepth::U8, ColorEncoding::SRgb))
    };
    let s = u8_surf.as_ref().unwrap_or(surface);
    let bytes = s.bytes();
    let sw = s.width().min(canvas_w) as usize;
    let sh = s.height().min(canvas_h) as usize;
    let s_stride = s.width() as usize;
    let c_stride = canvas_w as usize;
    for y in 0..sh {
        for x in 0..sw {
            coverage[y * c_stride + x] = bytes[(y * s_stride + x) * 4];
        }
    }
    SelectionMask {
        width: canvas_w,
        height: canvas_h,
        coverage,
    }
}

/// Converts a `SelectionMask` into a grayscale RGBA8 mask `Surface`.
pub fn selection_to_mask_surface(sel: &SelectionMask, invert: bool) -> Surface {
    let n = (sel.width as usize) * (sel.height as usize);
    let mut rgba = vec![255u8; n * 4];
    for (i, &c) in sel.coverage.iter().enumerate() {
        let v = if invert { 255 - c } else { c };
        let o = i * 4;
        rgba[o] = v;
        rgba[o + 1] = v;
        rgba[o + 2] = v;
        rgba[o + 3] = 255;
    }
    Surface::from_rgba8(sel.width, sel.height, rgba)
        .unwrap_or_else(|_| Surface::filled(sel.width, sel.height, [255, 255, 255, 255]))
}

/// Computes the tight bounding box `(x0, y0, x1, y1)` of non-zero coverage in `sel`.
pub fn selection_bounds(sel: &SelectionMask) -> Option<(u32, u32, u32, u32)> {
    let w = sel.width as usize;
    let h = sel.height as usize;
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut any = false;
    for y in 0..h {
        let row = &sel.coverage[y * w..(y + 1) * w];
        for (x, &v) in row.iter().enumerate() {
            if v > 0 {
                any = true;
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }
    if any {
        Some((
            min_x as u32,
            min_y as u32,
            (max_x + 1) as u32,
            (max_y + 1) as u32,
        ))
    } else {
        None
    }
}

/// Computes the tight non-transparent bounding box `(x0, y0, x1, y1)` of an RGBA8 surface.
pub fn surface_alpha_bounds(surface: &Surface) -> Option<(u32, u32, u32, u32)> {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let u8_surf = if surface.depth() == PixelDepth::U8 {
        None
    } else {
        Some(surface.converted(PixelDepth::U8, ColorEncoding::SRgb))
    };
    let s = u8_surf.as_ref().unwrap_or(surface);
    let bytes = s.bytes();
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut any = false;
    for y in 0..h {
        for x in 0..w {
            if bytes[(y * w + x) * 4 + 3] > 0 {
                any = true;
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }
    if any {
        Some((
            min_x as u32,
            min_y as u32,
            (max_x + 1) as u32,
            (max_y + 1) as u32,
        ))
    } else {
        None
    }
}

/// Contiguous flood-fill Magic Wand selection from seed `(sx, sy)` with tolerance `tol`.
pub fn magic_wand_select(
    surface: &Surface,
    sx: i32,
    sy: i32,
    tol: u8,
    contiguous: bool,
) -> SelectionMask {
    let w = surface.width();
    let h = surface.height();
    let mut coverage = vec![0u8; (w as usize) * (h as usize)];
    if w == 0 || h == 0 {
        return SelectionMask {
            width: w,
            height: h,
            coverage,
        };
    }
    let u8_surf = if surface.depth() == PixelDepth::U8 {
        None
    } else {
        Some(surface.converted(PixelDepth::U8, ColorEncoding::SRgb))
    };
    let s = u8_surf.as_ref().unwrap_or(surface);
    let bytes = s.bytes();
    let sx = sx.clamp(0, w as i32 - 1) as usize;
    let sy = sy.clamp(0, h as i32 - 1) as usize;
    let o0 = (sy * (w as usize) + sx) * 4;
    let target = [bytes[o0], bytes[o0 + 1], bytes[o0 + 2], bytes[o0 + 3]];

    let matches = |idx: usize| -> bool {
        let o = idx * 4;
        bytes[o].abs_diff(target[0]) <= tol
            && bytes[o + 1].abs_diff(target[1]) <= tol
            && bytes[o + 2].abs_diff(target[2]) <= tol
            && bytes[o + 3].abs_diff(target[3]) <= tol
    };

    if !contiguous {
        for (i, slot) in coverage
            .iter_mut()
            .enumerate()
            .take((w as usize) * (h as usize))
        {
            if matches(i) {
                *slot = 255;
            }
        }
    } else {
        let mut stack = vec![(sx, sy)];
        let w_us = w as usize;
        let h_us = h as usize;
        while let Some((x, y)) = stack.pop() {
            let idx = y * w_us + x;
            if coverage[idx] != 0 || !matches(idx) {
                continue;
            }
            coverage[idx] = 255;
            if x > 0 {
                stack.push((x - 1, y));
            }
            if x + 1 < w_us {
                stack.push((x + 1, y));
            }
            if y > 0 {
                stack.push((x, y - 1));
            }
            if y + 1 < h_us {
                stack.push((x, y + 1));
            }
        }
    }

    SelectionMask {
        width: w,
        height: h,
        coverage,
    }
}

/// Fills a `Surface` with a solid RGBA8 color or tiled pattern, respecting selection, blend mode,
/// opacity (`0.0..=1.0`), and preserve transparency.
pub fn fill_surface(
    surface: &mut Surface,
    color: [u8; 3],
    pattern: Option<&Surface>,
    selection: Option<&SelectionMask>,
    opacity: f32,
    blend_mode: BlendMode,
    preserve_transparency: bool,
) {
    let op = opacity.clamp(0.0, 1.0);
    if op <= 0.0 || surface.width() == 0 || surface.height() == 0 {
        return;
    }
    if surface.depth() == PixelDepth::U16 {
        let w = surface.width() as usize;
        let op15 = russet_core::ps_opacity_working(op, PixelDepth::U16);
        let sr15 = ((color[0] as i32) * 32_768 + 127) / 255;
        let sg15 = ((color[1] as i32) * 32_768 + 127) / 255;
        let sb15 = ((color[2] as i32) * 32_768 + 127) / 255;
        let sel_cov = selection.map(|s| s.coverage.as_slice());
        let stride = w * 4;
        let to15 = |v: u16| -> i32 { ((v as i32) * 32_768 + 32_767) / 65_535 };
        let from15 = |v: i32| -> u16 { ((v.clamp(0, 32_768) * 65_535 + 16_384) / 32_768) as u16 };
        surface
            .u16_slice_mut()
            .unwrap()
            .par_chunks_exact_mut(stride)
            .enumerate()
            .for_each(|(y, row)| {
                for x in 0..w {
                    let scov =
                        sel_cov.map_or(255i32, |c| c.get(y * w + x).copied().unwrap_or(0) as i32);
                    if scov <= 0 {
                        continue;
                    }
                    let o = x * 4;
                    let da = to15(row[o + 3]);
                    if preserve_transparency && da == 0 {
                        continue;
                    }
                    let sa = if scov == 255 {
                        op15
                    } else {
                        ((op15 as i64 * ((scov as i64 * 32_768 + 127) / 255) + 16_384) / 32_768)
                            as i32
                    };
                    if sa <= 0 {
                        continue;
                    }
                    if blend_mode == BlendMode::Normal && sa == 32_768 && !preserve_transparency {
                        row[o] = from15(sr15);
                        row[o + 1] = from15(sg15);
                        row[o + 2] = from15(sb15);
                        row[o + 3] = 65_535;
                    } else {
                        let dr = to15(row[o]);
                        let dg = to15(row[o + 1]);
                        let db = to15(row[o + 2]);
                        let bl = if da > 0 {
                            blend_integer_rgb(blend_mode, (dr, dg, db), (sr15, sg15, sb15), 32_768)
                        } else {
                            (sr15, sg15, sb15)
                        };
                        let inv = 32_768 - sa;
                        let nr = ((bl.0 as i64 * sa as i64 + dr as i64 * inv as i64 + 16_384)
                            / 32_768) as i32;
                        let ng = ((bl.1 as i64 * sa as i64 + dg as i64 * inv as i64 + 16_384)
                            / 32_768) as i32;
                        let nb = ((bl.2 as i64 * sa as i64 + db as i64 * inv as i64 + 16_384)
                            / 32_768) as i32;
                        row[o] = from15(nr);
                        row[o + 1] = from15(ng);
                        row[o + 2] = from15(nb);
                        if !preserve_transparency {
                            let na = sa + ((da as i64 * inv as i64 + 16_384) / 32_768) as i32;
                            row[o + 3] = from15(na);
                        }
                    }
                }
            });
        return;
    }
    if surface.depth() != PixelDepth::U8 {
        let mut u8_s = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        fill_surface(
            &mut u8_s,
            color,
            pattern,
            selection,
            opacity,
            blend_mode,
            preserve_transparency,
        );
        *surface = u8_s.converted(surface.depth(), surface.color_encoding());
        return;
    }
    let w = surface.width() as usize;
    let op_byte = (op as f64 * 255.0 + 0.5).floor().clamp(0.0, 255.0) as i32;
    let pat_u8 = pattern.map(|p| {
        if p.depth() == PixelDepth::U8 {
            p.clone()
        } else {
            p.converted(PixelDepth::U8, ColorEncoding::SRgb)
        }
    });
    let stride = w * 4;
    let sel_cov = selection.map(|s| s.coverage.as_slice());

    surface
        .bytes_mut()
        .par_chunks_exact_mut(stride)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..w {
                let scov =
                    sel_cov.map_or(255i32, |c| c.get(y * w + x).copied().unwrap_or(0) as i32);
                if scov <= 0 {
                    continue;
                }
                let o = x * 4;
                let da = row[o + 3] as i32;
                if preserve_transparency && da == 0 {
                    continue;
                }
                let (sr, sg, sb, pat_a) = if let Some(ref p) = pat_u8 {
                    let pw = p.width().max(1) as usize;
                    let ph = p.height().max(1) as usize;
                    let po = ((y % ph) * pw + (x % pw)) * 4;
                    let pb = p.bytes();
                    (
                        pb[po] as i32,
                        pb[po + 1] as i32,
                        pb[po + 2] as i32,
                        pb[po + 3] as i32,
                    )
                } else {
                    (color[0] as i32, color[1] as i32, color[2] as i32, 255i32)
                };
                let sa = (((pat_a * op_byte + 127) / 255) * scov + 127) / 255;
                if sa <= 0 {
                    continue;
                }
                if blend_mode == BlendMode::Normal && sa == 255 && !preserve_transparency {
                    row[o] = sr as u8;
                    row[o + 1] = sg as u8;
                    row[o + 2] = sb as u8;
                    row[o + 3] = 255;
                } else if preserve_transparency {
                    let bl = blend_integer_rgb(
                        blend_mode,
                        (row[o] as i32, row[o + 1] as i32, row[o + 2] as i32),
                        (sr, sg, sb),
                        255,
                    );
                    let inv = 255 - sa;
                    row[o] = ((bl.0 * sa + row[o] as i32 * inv + 127) / 255) as u8;
                    row[o + 1] = ((bl.1 * sa + row[o + 1] as i32 * inv + 127) / 255) as u8;
                    row[o + 2] = ((bl.2 * sa + row[o + 2] as i32 * inv + 127) / 255) as u8;
                } else {
                    let bl = if da > 0 {
                        blend_integer_rgb(
                            blend_mode,
                            (row[o] as i32, row[o + 1] as i32, row[o + 2] as i32),
                            (sr, sg, sb),
                            255,
                        )
                    } else {
                        (sr, sg, sb)
                    };
                    let da_rem = (da * (255 - sa) + 127) / 255;
                    let out_a = sa + da_rem;
                    if out_a > 0 {
                        // Porter-Duff over with blend mode on overlap:
                        // C_out * a_out = a_s*(1-a_d)*C_s + a_s*a_d*B(C_d, C_s) + (1-a_s)*a_d*C_d
                        let sa_only = (sa * (255 - da) + 127) / 255;
                        let sa_both = sa - sa_only;
                        let mix = |sc: i32, bc: i32, dc: i32| -> u8 {
                            let num = sa_only * sc + sa_both * bc + da_rem * dc;
                            ((num + out_a / 2) / out_a).clamp(0, 255) as u8
                        };
                        row[o] = mix(sr, bl.0, row[o] as i32);
                        row[o + 1] = mix(sg, bl.1, row[o + 1] as i32);
                        row[o + 2] = mix(sb, bl.2, row[o + 2] as i32);
                        row[o + 3] = out_a.clamp(0, 255) as u8;
                    }
                }
            }
        });
}

/// Computes Photoshop's calibrated selection-stroke morphological extremum using the exact
/// Euclidean boundary-to-pixel-center stroke disc:
/// `(max(0, |dx| - 0.5))^2 + (max(0, |dy| - 0.5))^2 <= radius^2`.
fn stroke_extremum_u8(src: &[u8], w: usize, h: usize, radius: i32, maximum: bool) -> Vec<u8> {
    if radius <= 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let r2 = (radius as f64) * (radius as f64);
    let mut spans: Vec<(i32, i32)> = Vec::with_capacity((2 * radius + 1) as usize);
    for dy in -radius..=radius {
        let ey = (dy.abs() as f64 - 0.5).max(0.0);
        let rem = r2 - ey * ey;
        let half = if rem >= 0.0 {
            ((rem.sqrt() + 0.5).floor() as i32).min(radius)
        } else {
            0
        };
        spans.push((dy, half));
    }
    let wi = w as i32;
    let hi = h as i32;
    let mut out = vec![0u8; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let yi = y as i32;
            for (x, dst) in row.iter_mut().enumerate() {
                let xi = x as i32;
                let mut acc: u8 = if maximum { 0 } else { 255 };
                for &(dy, half) in &spans {
                    let sy = yi + dy;
                    if sy < 0 || sy >= hi {
                        if !maximum {
                            acc = 0;
                            break;
                        }
                        continue;
                    }
                    let row_off = (sy as usize) * w;
                    let x0 = xi - half;
                    let x1 = xi + half;
                    if !maximum && (x0 < 0 || x1 >= wi) {
                        acc = 0;
                        break;
                    }
                    let cx0 = x0.max(0) as usize;
                    let cx1 = x1.min(wi - 1) as usize;
                    if maximum {
                        for sx in cx0..=cx1 {
                            let v = src[row_off + sx];
                            if v > acc {
                                acc = v;
                                if acc == 255 {
                                    break;
                                }
                            }
                        }
                        if acc == 255 {
                            break;
                        }
                    } else {
                        for sx in cx0..=cx1 {
                            let v = src[row_off + sx];
                            if v < acc {
                                acc = v;
                                if acc == 0 {
                                    break;
                                }
                            }
                        }
                        if acc == 0 {
                            break;
                        }
                    }
                }
                *dst = acc;
            }
        });
    out
}

/// Generates a Photoshop-calibrated selection stroke coverage mask (`"inside"`, `"center"`, or `"outside"`).
pub fn stroke_selection_mask(sel: &SelectionMask, width: u32, location: &str) -> SelectionMask {
    let w = sel.width as usize;
    let h = sel.height as usize;
    let wi = (width.min(250)) as i32;
    if w == 0 || h == 0 || wi <= 0 {
        return SelectionMask {
            width: sel.width,
            height: sel.height,
            coverage: vec![0u8; w * h],
        };
    }
    let src = &sel.coverage;
    let sub = |a: &[u8], b: &[u8]| -> Vec<u8> {
        a.iter()
            .zip(b.iter())
            .map(|(&x, &y)| x.saturating_sub(y))
            .collect()
    };
    let coverage = match location.to_ascii_lowercase().as_str() {
        "inside" => {
            let eroded = stroke_extremum_u8(src, w, h, wi, false);
            sub(src, &eroded)
        }
        "outside" => {
            let dilated = stroke_extremum_u8(src, w, h, wi, true);
            sub(&dilated, src)
        }
        _ => {
            // Center: matches Photoshop's half-width average for odd widths, exact band for even widths.
            let lower = wi / 2;
            let upper = (wi + 1) / 2;
            let band_lo = sub(
                &stroke_extremum_u8(src, w, h, lower, true),
                &stroke_extremum_u8(src, w, h, lower, false),
            );
            if upper == lower {
                band_lo
            } else {
                let band_hi = sub(
                    &stroke_extremum_u8(src, w, h, upper, true),
                    &stroke_extremum_u8(src, w, h, upper, false),
                );
                band_lo
                    .iter()
                    .zip(band_hi.iter())
                    .map(|(&a, &b)| (a as u16 + b as u16).div_ceil(2) as u8)
                    .collect()
            }
        }
    };
    SelectionMask {
        width: sel.width,
        height: sel.height,
        coverage,
    }
}

/// Strokes a selection outline on a `Surface` using Photoshop's exact boundary-distance stroke disc,
/// calibrated integer compositing, blend mode, opacity, and preserve-transparency rules.
#[allow(clippy::too_many_arguments)]
pub fn stroke_selection_surface(
    surface: &mut Surface,
    selection: &SelectionMask,
    width: u32,
    location: &str,
    color: [u8; 3],
    blend_mode: BlendMode,
    opacity: f32,
    preserve_transparency: bool,
) {
    let mask = stroke_selection_mask(selection, width, location);
    fill_surface(
        surface,
        color,
        None,
        Some(&mask),
        opacity,
        blend_mode,
        preserve_transparency,
    );
}

/// Clears selected pixels of a `Surface` to transparent (or solid background color if `is_bg`).
pub fn clear_surface_selection(
    surface: &mut Surface,
    selection: Option<&SelectionMask>,
    bg_color: Option<[u8; 3]>,
) {
    if surface.depth() != PixelDepth::U8 {
        let mut u8_s = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        clear_surface_selection(&mut u8_s, selection, bg_color);
        *surface = u8_s.converted(surface.depth(), surface.color_encoding());
        return;
    }
    let w = surface.width() as usize;
    let stride = w * 4;
    let sel_cov = selection.map(|s| s.coverage.as_slice());
    surface
        .bytes_mut()
        .par_chunks_exact_mut(stride)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..w {
                let c = sel_cov.map_or(255i32, |s| s.get(y * w + x).copied().unwrap_or(0) as i32);
                if c <= 0 {
                    continue;
                }
                let o = x * 4;
                if let Some(bg) = bg_color {
                    let inv = 255 - c;
                    row[o] = ((bg[0] as i32 * c + row[o] as i32 * inv + 127) / 255) as u8;
                    row[o + 1] = ((bg[1] as i32 * c + row[o + 1] as i32 * inv + 127) / 255) as u8;
                    row[o + 2] = ((bg[2] as i32 * c + row[o + 2] as i32 * inv + 127) / 255) as u8;
                    row[o + 3] = 255;
                } else {
                    let keep = 255 - c;
                    row[o + 3] = ((row[o + 3] as i32 * keep + 127) / 255) as u8;
                    if row[o + 3] == 0 {
                        row[o] = 0;
                        row[o + 1] = 0;
                        row[o + 2] = 0;
                    }
                }
            }
        });
}

/// Copies pixels masked by `selection` from `surface` into a new canvas-sized `Surface`.
pub fn copy_surface_selection(surface: &Surface, selection: Option<&SelectionMask>) -> Surface {
    let mut out = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    if let Some(sel) = selection {
        let w = out.width() as usize;
        let bytes = out.bytes_mut();
        for (i, &c) in sel.coverage.iter().enumerate() {
            let o = i * 4;
            if o + 3 >= bytes.len() {
                break;
            }
            let na = ((bytes[o + 3] as i32 * c as i32 + 127) / 255) as u8;
            bytes[o + 3] = na;
            if na == 0 {
                bytes[o] = 0;
                bytes[o + 1] = 0;
                bytes[o + 2] = 0;
            }
        }
        let _ = w;
    }
    out
}

/// Applies an arbitrary raster filter respecting an optional `SelectionMask`.
pub fn apply_filter_masked<F>(surface: &Surface, selection: Option<&SelectionMask>, f: F) -> Surface
where
    F: FnOnce(&Surface) -> Surface,
{
    let filtered = f(surface);
    let Some(sel) = selection else {
        return filtered;
    };
    let s0 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let s1 = if filtered.depth() == PixelDepth::U8 {
        filtered
    } else {
        filtered.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let b0 = s0.bytes();
    let b1 = s1.bytes();
    let mut out = b0.to_vec();
    for (i, &c) in sel.coverage.iter().enumerate() {
        let o = i * 4;
        if o + 3 >= out.len() {
            break;
        }
        let ci = c as i32;
        let inv = 255 - ci;
        for ch in 0..4 {
            out[o + ch] = ((b1[o + ch] as i32 * ci + b0[o + ch] as i32 * inv + 127) / 255) as u8;
        }
    }
    let res = Surface::from_rgba8(surface.width(), surface.height(), out)
        .unwrap_or_else(|_| surface.clone());
    if surface.depth() == PixelDepth::U8 {
        res
    } else {
        res.converted(surface.depth(), surface.color_encoding())
    }
}

/// Full Photoshop Free Transform / Skew / Perspective / 4×4 Bicubic Warp specification.
#[derive(Debug, Clone)]
pub struct TransformSpec {
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub dx: f64,
    pub dy: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub angle_deg: f64,
    pub skew_x_deg: f64,
    pub skew_y_deg: f64,
    /// Optional 4 destination quad corners `[TL, TR, BR, BL]` in canvas pixels (Perspective/Distort).
    pub perspective_quad: Option<[(f64, f64); 4]>,
    /// Optional 16 control points (`4×4` bicubic Bézier warp mesh from `ObAr`) in canvas pixels.
    pub warp_mesh_16: Option<[(f64, f64); 16]>,
}

/// Bilinearly samples premultiplied RGBA8 from `bytes` at `(sx, sy)`.
#[inline]
fn sample_bilinear_rgba8(bytes: &[u8], w: i32, h: i32, sx: f64, sy: f64) -> [u8; 4] {
    if sx < -0.5 || sy < -0.5 || sx >= w as f64 - 0.5 || sy >= h as f64 - 0.5 {
        return [0, 0, 0, 0];
    }
    let x0 = sx.floor() as i32;
    let y0 = sy.floor() as i32;
    let fx = sx - x0 as f64;
    let fy = sy - y0 as f64;
    let fetch = |x: i32, y: i32| -> [f64; 4] {
        if x < 0 || y < 0 || x >= w || y >= h {
            return [0.0; 4];
        }
        let o = ((y * w + x) as usize) * 4;
        let a = bytes[o + 3] as f64;
        [
            bytes[o] as f64 * a,
            bytes[o + 1] as f64 * a,
            bytes[o + 2] as f64 * a,
            a,
        ]
    };
    let p00 = fetch(x0, y0);
    let p10 = fetch(x0 + 1, y0);
    let p01 = fetch(x0, y0 + 1);
    let p11 = fetch(x0 + 1, y0 + 1);
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;
    let a = p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11;
    if a <= 0.5 {
        return [0, 0, 0, 0];
    }
    let r = (p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11) / a;
    let g = (p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11) / a;
    let b = (p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11) / a;
    [
        r.round().clamp(0.0, 255.0) as u8,
        g.round().clamp(0.0, 255.0) as u8,
        b.round().clamp(0.0, 255.0) as u8,
        a.round().clamp(0.0, 255.0) as u8,
    ]
}

/// Evaluates a 4×4 bicubic Bézier surface `P(u, v)` for `(u, v) in [0, 1]^2`.
#[inline]
fn eval_bicubic_patch(ctrl: &[(f64, f64); 16], u: f64, v: f64) -> (f64, f64) {
    let bu = [
        (1.0 - u).powi(3),
        3.0 * u * (1.0 - u).powi(2),
        3.0 * u * u * (1.0 - u),
        u * u * u,
    ];
    let bv = [
        (1.0 - v).powi(3),
        3.0 * v * (1.0 - v).powi(2),
        3.0 * v * v * (1.0 - v),
        v * v * v,
    ];
    let mut x = 0.0;
    let mut y = 0.0;
    for r in 0..4 {
        for c in 0..4 {
            let wt = bv[r] * bu[c];
            let p = ctrl[r * 4 + c];
            x += wt * p.0;
            y += wt * p.1;
        }
    }
    (x, y)
}

/// Applies a Photoshop `TransformSpec` (affine + skew + perspective + 4×4 bicubic Bézier warp)
/// to a canvas-sized `Surface`.
pub fn transform_surface(surface: &Surface, spec: &TransformSpec) -> Surface {
    let w = surface.width();
    let h = surface.height();
    if w == 0 || h == 0 {
        return surface.clone();
    }
    let u8_in = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };

    // Optional 4×4 bicubic mesh warp (`ObAr` custom warp from BARS and TILES / HAND FAN / OUT of BOUNDS)
    if let Some(ctrl) = spec.warp_mesh_16 {
        let src_bounds = surface_alpha_bounds(&u8_in).unwrap_or((0, 0, w, h));
        let bx0 = src_bounds.0 as f64;
        let by0 = src_bounds.1 as f64;
        let bw = (src_bounds.2 - src_bounds.0).max(1) as f64;
        let bh = (src_bounds.3 - src_bounds.1).max(1) as f64;
        let out_u8 = warp_surface_bicubic_mesh(&u8_in, &ctrl, bx0, by0, bw, bh);
        return if surface.depth() == PixelDepth::U8 {
            out_u8
        } else {
            out_u8.converted(surface.depth(), surface.color_encoding())
        };
    }

    // Optional 4-corner perspective homography
    if let Some(dst_quad) = spec.perspective_quad {
        let src_bounds = surface_alpha_bounds(&u8_in).unwrap_or((0, 0, w, h));
        let bx0 = src_bounds.0 as f64;
        let by0 = src_bounds.1 as f64;
        let bx1 = src_bounds.2 as f64;
        let by1 = src_bounds.3 as f64;
        let src_quad = [(bx0, by0), (bx1, by0), (bx1, by1), (bx0, by1)];
        let out_u8 = if let Some(h_inv) = solve_homography(dst_quad, src_quad) {
            let src = u8_in.bytes();
            let mut dst = vec![0u8; src.len()];
            let wi = w as i32;
            let hi = h as i32;
            dst.par_chunks_exact_mut((w as usize) * 4)
                .enumerate()
                .for_each(|(yu, row)| {
                    let y = yu as f64 + 0.5;
                    for xu in 0..(w as usize) {
                        let x = xu as f64 + 0.5;
                        let denom = h_inv[6] * x + h_inv[7] * y + h_inv[8];
                        if denom.abs() > 1e-9 {
                            let sx = (h_inv[0] * x + h_inv[1] * y + h_inv[2]) / denom - 0.5;
                            let sy = (h_inv[3] * x + h_inv[4] * y + h_inv[5]) / denom - 0.5;
                            if sx >= bx0 - 0.5
                                && sx <= bx1 - 0.5
                                && sy >= by0 - 0.5
                                && sy <= by1 - 0.5
                            {
                                let px = sample_bilinear_rgba8(src, wi, hi, sx, sy);
                                let o = xu * 4;
                                row[o..o + 4].copy_from_slice(&px);
                            }
                        }
                    }
                });
            Surface::from_rgba8(w, h, dst).unwrap_or_else(|_| u8_in.clone())
        } else {
            perspective_transform(&u8_in, dst_quad)
        };
        return if surface.depth() == PixelDepth::U8 {
            out_u8
        } else {
            out_u8.converted(surface.depth(), surface.color_encoding())
        };
    }

    // Standard affine transform: translate(-anchor) -> scale -> skew -> rotate -> translate(anchor + offset)
    let sx = if spec.scale_x.abs() < 1e-5 {
        1e-5
    } else {
        spec.scale_x
    };
    let sy = if spec.scale_y.abs() < 1e-5 {
        1e-5
    } else {
        spec.scale_y
    };
    let rad = spec.angle_deg.to_radians();
    let cos_a = rad.cos();
    let sin_a = rad.sin();
    let kx = spec.skew_x_deg.to_radians().tan();
    let ky = spec.skew_y_deg.to_radians().tan();

    // Forward linear matrix M = R * Skew * Scale
    // Skew * Scale = [[sx, ky? no: x' = sx*x + tan(skew_x)*sy*y, y' = tan(skew_y)*sx*x + sy*y]]
    let m00 = sx;
    let m01 = kx * sy;
    let m10 = ky * sx;
    let m11 = sy;

    let a00 = cos_a * m00 - sin_a * m10;
    let a01 = cos_a * m01 - sin_a * m11;
    let a10 = sin_a * m00 + cos_a * m10;
    let a11 = sin_a * m01 + cos_a * m11;
    let det = a00 * a11 - a01 * a10;
    if det.abs() < 1e-12 {
        return surface.clone();
    }
    let inv00 = a11 / det;
    let inv01 = -a01 / det;
    let inv10 = -a10 / det;
    let inv11 = a00 / det;

    let ax = spec.anchor_x;
    let ay = spec.anchor_y;
    let tx = ax + spec.dx;
    let ty = ay + spec.dy;
    let wi = w as i32;
    let hi = h as i32;
    let src = u8_in.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut((w as usize) * 4)
        .enumerate()
        .for_each(|(yu, row)| {
            let y = yu as f64 + 0.5 - ty;
            for xu in 0..(w as usize) {
                let x = xu as f64 + 0.5 - tx;
                let lx = inv00 * x + inv01 * y + ax - 0.5;
                let ly = inv10 * x + inv11 * y + ay - 0.5;
                let px = sample_bilinear_rgba8(src, wi, hi, lx, ly);
                let o = xu * 4;
                row[o..o + 4].copy_from_slice(&px);
            }
        });
    let out_u8 = Surface::from_rgba8(w, h, dst).unwrap_or(u8_in);
    if surface.depth() == PixelDepth::U8 {
        out_u8
    } else {
        out_u8.converted(surface.depth(), surface.color_encoding())
    }
}

/// Rasterizes a 4×4 bicubic Bézier warp mesh by subdividing into a fine quad grid and
/// solving inverse homographies per sub-quad (fast, hole-free, smooth, handles folds cleanly).
fn warp_surface_bicubic_mesh(
    u8_in: &Surface,
    ctrl: &[(f64, f64); 16],
    bx0: f64,
    by0: f64,
    bw: f64,
    bh: f64,
) -> Surface {
    let w = u8_in.width();
    let h = u8_in.height();
    let src = u8_in.bytes();
    let mut dst = vec![0u8; src.len()];
    let wi = w as i32;
    let hi = h as i32;
    let grid = 24usize;
    let mut pts = vec![(0.0f64, 0.0f64); (grid + 1) * (grid + 1)];
    for gy in 0..=grid {
        let v = gy as f64 / grid as f64;
        for gx in 0..=grid {
            let u = gx as f64 / grid as f64;
            pts[gy * (grid + 1) + gx] = eval_bicubic_patch(ctrl, u, v);
        }
    }

    for gy in 0..grid {
        let v0 = gy as f64 / grid as f64;
        let v1 = (gy + 1) as f64 / grid as f64;
        for gx in 0..grid {
            let u0 = gx as f64 / grid as f64;
            let u1 = (gx + 1) as f64 / grid as f64;
            let d00 = pts[gy * (grid + 1) + gx];
            let d10 = pts[gy * (grid + 1) + gx + 1];
            let d11 = pts[(gy + 1) * (grid + 1) + gx + 1];
            let d01 = pts[(gy + 1) * (grid + 1) + gx];

            let s00 = (bx0 + u0 * bw, by0 + v0 * bh);
            let s10 = (bx0 + u1 * bw, by0 + v0 * bh);
            let s11 = (bx0 + u1 * bw, by0 + v1 * bh);
            let s01 = (bx0 + u0 * bw, by0 + v1 * bh);

            let min_x = d00.0.min(d10.0).min(d11.0).min(d01.0).floor().max(0.0) as i32;
            let max_x = d00
                .0
                .max(d10.0)
                .max(d11.0)
                .max(d01.0)
                .ceil()
                .min((w as f64) - 1.0) as i32;
            let min_y = d00.1.min(d10.1).min(d11.1).min(d01.1).floor().max(0.0) as i32;
            let max_y = d00
                .1
                .max(d10.1)
                .max(d11.1)
                .max(d01.1)
                .ceil()
                .min((h as f64) - 1.0) as i32;
            if min_x > max_x || min_y > max_y {
                continue;
            }
            // Rasterize as 2 triangles (d00,d10,d11) and (d00,d11,d01) with exact barycentric coords
            for (p0, p1, p2, q0, q1, q2) in [
                (d00, d10, d11, s00, s10, s11),
                (d00, d11, d01, s00, s11, s01),
            ] {
                let area = (p1.0 - p0.0) * (p2.1 - p0.1) - (p2.0 - p0.0) * (p1.1 - p0.1);
                if area.abs() < 1e-6 {
                    continue;
                }
                let inv_area = 1.0 / area;
                for y in min_y..=max_y {
                    let py = y as f64 + 0.5;
                    for x in min_x..=max_x {
                        let px = x as f64 + 0.5;
                        let w0 = ((p1.0 - px) * (p2.1 - py) - (p2.0 - px) * (p1.1 - py)) * inv_area;
                        let w1 = ((p2.0 - px) * (p0.1 - py) - (p0.0 - px) * (p2.1 - py)) * inv_area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                            let sx = w0 * q0.0 + w1 * q1.0 + w2 * q2.0 - 0.5;
                            let sy = w0 * q0.1 + w1 * q1.1 + w2 * q2.1 - 0.5;
                            let px_rgba = sample_bilinear_rgba8(src, wi, hi, sx, sy);
                            if px_rgba[3] > 0 {
                                let o = ((y as usize) * (w as usize) + (x as usize)) * 4;
                                dst[o..o + 4].copy_from_slice(&px_rgba);
                            }
                        }
                    }
                }
            }
        }
    }
    Surface::from_rgba8(w, h, dst).unwrap_or_else(|_| u8_in.clone())
}

/// Applies a `TransformSpec` to a `SelectionMask`.
pub fn transform_selection(sel: &SelectionMask, spec: &TransformSpec) -> SelectionMask {
    let as_surf = selection_to_mask_surface(sel, false);
    // Use coverage as alpha so out-of-bounds pixels become 0
    let mut rgba = vec![255u8; sel.coverage.len() * 4];
    for (i, &c) in sel.coverage.iter().enumerate() {
        rgba[i * 4 + 3] = c;
    }
    let _ = as_surf;
    let alpha_surf = Surface::from_rgba8(sel.width, sel.height, rgba)
        .unwrap_or_else(|_| Surface::new(sel.width, sel.height));
    let xformed = transform_surface(&alpha_surf, spec);
    let bytes = xformed.bytes();
    let coverage = (0..sel.coverage.len()).map(|i| bytes[i * 4 + 3]).collect();
    SelectionMask {
        width: sel.width,
        height: sel.height,
        coverage,
    }
}

/// Translates a `SelectionMask` by `(dx, dy)` pixels.
pub fn offset_selection(sel: &SelectionMask, dx: i32, dy: i32) -> SelectionMask {
    let w = sel.width as i32;
    let h = sel.height as i32;
    let mut dst = vec![0u8; sel.coverage.len()];
    for y in 0..h {
        let sy = y - dy;
        if sy < 0 || sy >= h {
            continue;
        }
        for x in 0..w {
            let sx = x - dx;
            if sx < 0 || sx >= w {
                continue;
            }
            dst[(y * w + x) as usize] = sel.coverage[(sy * w + sx) as usize];
        }
    }
    SelectionMask {
        width: sel.width,
        height: sel.height,
        coverage: dst,
    }
}

/// Resizes the canvas of `doc` around `(h_anchor, v_anchor)` (`0.0` = left/top, `0.5` = center, `1.0` = right/bottom).
pub fn resize_canvas(
    doc: &mut Document,
    new_w: u32,
    new_h: u32,
    h_anchor: f64,
    v_anchor: f64,
    bg_fill: [u8; 3],
) {
    let new_w = new_w.max(1);
    let new_h = new_h.max(1);
    let dx = (((new_w as i64) - (doc.width as i64)) as f64 * h_anchor).round() as i32;
    let dy = (((new_h as i64) - (doc.height as i64)) as f64 * v_anchor).round() as i32;

    for layer in &mut doc.layers {
        let is_bg = layer.is_background;
        if let LayerContent::Raster(ref mut arc_s) = layer.content {
            let fill = if is_bg {
                [bg_fill[0], bg_fill[1], bg_fill[2], 255]
            } else {
                [0, 0, 0, 0]
            };
            let reframed = reframe_surface(
                arc_s,
                new_w,
                new_h,
                dx + layer.offset_x,
                dy + layer.offset_y,
                fill,
            );
            *arc_s = Arc::new(reframed);
            layer.offset_x = 0;
            layer.offset_y = 0;
        } else {
            layer.offset_x += dx;
            layer.offset_y += dy;
        }
        if let Some(ref mut mask) = layer.mask {
            let reframed_m = reframe_surface(mask, new_w, new_h, dx, dy, [255, 255, 255, 255]);
            *mask = Arc::new(reframed_m);
        }
    }
    if let Some(ref sel) = doc.selection {
        doc.selection = Some(Arc::new(reframe_selection(sel, new_w, new_h, dx, dy)));
    }
    doc.width = new_w;
    doc.height = new_h;
    doc.revision += 1;
}

/// Resizes the entire document image (`Image Size`) using Photoshop Bicubic resampling.
pub fn resize_document_image(
    doc: &mut Document,
    new_w: u32,
    new_h: u32,
    new_dpi: Option<f32>,
    scale_styles: bool,
) {
    let new_w = new_w.max(1);
    let new_h = new_h.max(1);
    let sx = new_w as f64 / doc.width.max(1) as f64;
    let sy = new_h as f64 / doc.height.max(1) as f64;
    let style_scale = ((sx + sy) * 0.5) * 100.0;

    for layer in &mut doc.layers {
        if let LayerContent::Raster(ref mut arc_s) = layer.content {
            let full = reframe_surface(
                arc_s,
                doc.width,
                doc.height,
                layer.offset_x,
                layer.offset_y,
                [0, 0, 0, 0],
            );
            let scaled = resize(&full, new_w, new_h, ResamplingMethod::Bicubic)
                .unwrap_or_else(|_| full.clone());
            *arc_s = Arc::new(scaled);
            layer.offset_x = 0;
            layer.offset_y = 0;
        } else {
            layer.offset_x = (layer.offset_x as f64 * sx).round() as i32;
            layer.offset_y = (layer.offset_y as f64 * sy).round() as i32;
        }
        if let Some(ref mut mask) = layer.mask {
            let scaled_m = resize(mask, new_w, new_h, ResamplingMethod::Bicubic)
                .unwrap_or_else(|_| (**mask).clone());
            *mask = Arc::new(scaled_m);
        }
        if scale_styles && (style_scale - 100.0).abs() > 0.1 {
            if let Some(ref mut st) = layer.styles {
                scale_layer_styles(st, style_scale);
            }
        }
        if let LayerContent::Text(ref mut td) = layer.content {
            td.position[0] = (td.position[0] as f64 * sx) as f32;
            td.position[1] = (td.position[1] as f64 * sy) as f32;
            td.font_size_pt = (td.font_size_pt as f64 * sy) as f32;
        }
    }
    doc.width = new_w;
    doc.height = new_h;
    if let Some(dpi) = new_dpi {
        doc.dpi = dpi.max(1.0);
    }
    doc.selection = None;
    doc.revision += 1;
}

/// Crops `doc` to `[left, top, right, bottom)` in canvas pixel coordinates.
pub fn crop_document(doc: &mut Document, left: i32, top: i32, right: i32, bottom: i32) {
    let new_w = (right - left).max(1) as u32;
    let new_h = (bottom - top).max(1) as u32;
    for layer in &mut doc.layers {
        let fill = if layer.is_background {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 0]
        };
        if let LayerContent::Raster(ref mut arc_s) = layer.content {
            let cropped = reframe_surface(
                arc_s,
                new_w,
                new_h,
                layer.offset_x - left,
                layer.offset_y - top,
                fill,
            );
            *arc_s = Arc::new(cropped);
            layer.offset_x = 0;
            layer.offset_y = 0;
        } else {
            layer.offset_x -= left;
            layer.offset_y -= top;
        }
        if let Some(ref mut mask) = layer.mask {
            let cropped_m = reframe_surface(mask, new_w, new_h, -left, -top, [255, 255, 255, 255]);
            *mask = Arc::new(cropped_m);
        }
    }
    doc.width = new_w;
    doc.height = new_h;
    doc.selection = None;
    doc.revision += 1;
}

/// Rotates an entire `Document` by `angle_deg` (`90`, `-90`, `180`, or arbitrary degrees).
pub fn rotate_document(doc: &mut Document, angle_deg: f64) {
    let norm = angle_deg.rem_euclid(360.0);
    let is_90 = (norm - 90.0).abs() < 0.01;
    let is_270 = (norm - 270.0).abs() < 0.01;
    let is_180 = (norm - 180.0).abs() < 0.01;

    if is_90 || is_270 || is_180 {
        let old_w = doc.width;
        let old_h = doc.height;
        let (new_w, new_h) = if is_180 {
            (old_w, old_h)
        } else {
            (old_h, old_w)
        };
        let rot_surf = |s: &Surface| -> Surface {
            let u8_s = if s.depth() == PixelDepth::U8 {
                s.clone()
            } else {
                s.converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            let full = reframe_surface(&u8_s, old_w, old_h, 0, 0, [0, 0, 0, 0]);
            let src = full.bytes();
            let mut dst = vec![0u8; (new_w as usize) * (new_h as usize) * 4];
            for y in 0..old_h as usize {
                for x in 0..old_w as usize {
                    let (nx, ny) = if is_90 {
                        // 90° CW: (x, y) -> (old_h - 1 - y, x)
                        (old_h as usize - 1 - y, x)
                    } else if is_270 {
                        // 90° CCW (-90°): (x, y) -> (y, old_w - 1 - x)
                        (y, old_w as usize - 1 - x)
                    } else {
                        (old_w as usize - 1 - x, old_h as usize - 1 - y)
                    };
                    let so = (y * old_w as usize + x) * 4;
                    let doff = (ny * new_w as usize + nx) * 4;
                    dst[doff..doff + 4].copy_from_slice(&src[so..so + 4]);
                }
            }
            let out = Surface::from_rgba8(new_w, new_h, dst)
                .unwrap_or_else(|_| Surface::new(new_w, new_h));
            if s.depth() == PixelDepth::U8 {
                out
            } else {
                out.converted(s.depth(), s.color_encoding())
            }
        };
        for layer in &mut doc.layers {
            if let LayerContent::Raster(ref mut arc_s) = layer.content {
                let placed = reframe_surface(
                    arc_s,
                    old_w,
                    old_h,
                    layer.offset_x,
                    layer.offset_y,
                    [0, 0, 0, 0],
                );
                *arc_s = Arc::new(rot_surf(&placed));
                layer.offset_x = 0;
                layer.offset_y = 0;
            }
            if let Some(ref mut mask) = layer.mask {
                *mask = Arc::new(rot_surf(mask));
            }
        }
        doc.width = new_w;
        doc.height = new_h;
        doc.selection = None;
        doc.revision += 1;
    } else {
        // Arbitrary canvas rotation around center
        let spec = TransformSpec {
            anchor_x: doc.width as f64 * 0.5,
            anchor_y: doc.height as f64 * 0.5,
            dx: 0.0,
            dy: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            angle_deg,
            skew_x_deg: 0.0,
            skew_y_deg: 0.0,
            perspective_quad: None,
            warp_mesh_16: None,
        };
        for layer in &mut doc.layers {
            if let LayerContent::Raster(ref mut arc_s) = layer.content {
                *arc_s = Arc::new(transform_surface(arc_s, &spec));
            }
            if let Some(ref mut mask) = layer.mask {
                *mask = Arc::new(transform_surface(mask, &spec));
            }
        }
        doc.revision += 1;
    }
}

/// Flips a `Surface` horizontally or vertically.
pub fn flip_surface(s: &Surface, horizontal: bool) -> Surface {
    let w = s.width() as usize;
    let h = s.height() as usize;
    if s.depth() == PixelDepth::U16 {
        let src = s.u16_slice().unwrap();
        let mut out =
            Surface::new_with_depth(s.width(), s.height(), PixelDepth::U16, s.color_encoding());
        let dst = out.u16_slice_mut().unwrap();
        for y in 0..h {
            let ny = if horizontal { y } else { h - 1 - y };
            for x in 0..w {
                let nx = if horizontal { w - 1 - x } else { x };
                let so = (y * w + x) * 4;
                let doff = (ny * w + nx) * 4;
                dst[doff..doff + 4].copy_from_slice(&src[so..so + 4]);
            }
        }
        return out;
    }
    if s.depth() == PixelDepth::F32 {
        let mut out =
            Surface::new_with_depth(s.width(), s.height(), PixelDepth::F32, s.color_encoding());
        for y in 0..h {
            let ny = if horizontal { y } else { h - 1 - y };
            for x in 0..w {
                let nx = if horizontal { w - 1 - x } else { x };
                out.set_pixel_f32(nx as u32, ny as u32, s.get_pixel_f32(x as u32, y as u32));
            }
        }
        return out;
    }
    let src = s.bytes();
    let mut dst = vec![0u8; src.len()];
    for y in 0..h {
        let ny = if horizontal { y } else { h - 1 - y };
        for x in 0..w {
            let nx = if horizontal { w - 1 - x } else { x };
            let so = (y * w + x) * 4;
            let doff = (ny * w + nx) * 4;
            dst[doff..doff + 4].copy_from_slice(&src[so..so + 4]);
        }
    }
    Surface::from_rgba8(s.width(), s.height(), dst).unwrap_or_else(|_| s.clone())
}

/// Flips the entire `Document` horizontally or vertically.
pub fn flip_document(doc: &mut Document, horizontal: bool) {
    let w = doc.width;
    let h = doc.height;
    for layer in &mut doc.layers {
        if let LayerContent::Raster(ref mut arc_s) = layer.content {
            let placed = reframe_surface(arc_s, w, h, layer.offset_x, layer.offset_y, [0, 0, 0, 0]);
            *arc_s = Arc::new(flip_surface(&placed, horizontal));
            layer.offset_x = 0;
            layer.offset_y = 0;
        }
        if let Some(ref mut mask) = layer.mask {
            *mask = Arc::new(flip_surface(mask, horizontal));
        }
    }
    doc.revision += 1;
}

/// Aligns `target_ids` to either the active selection bounds or the canvas bounds (or each other).
pub fn align_layers(doc: &mut Document, target_ids: &[LayerId], align_key: &str) {
    let ref_bounds = doc
        .selection
        .as_ref()
        .and_then(|s| selection_bounds(s))
        .unwrap_or((0, 0, doc.width, doc.height));
    let (rx0, ry0, rx1, ry1) = (
        ref_bounds.0 as i32,
        ref_bounds.1 as i32,
        ref_bounds.2 as i32,
        ref_bounds.3 as i32,
    );
    let rcx = (rx0 + rx1) / 2;
    let rcy = (ry0 + ry1) / 2;

    let w = doc.width;
    let h = doc.height;
    for &lid in target_ids {
        let Some(layer) = doc.layer_mut(lid) else {
            continue;
        };
        let Some(surf) = layer.raster_surface() else {
            continue;
        };
        let Some((lx0, ly0, lx1, ly1)) = surface_alpha_bounds(surf) else {
            continue;
        };
        let bx0 = lx0 as i32 + layer.offset_x;
        let by0 = ly0 as i32 + layer.offset_y;
        let bx1 = lx1 as i32 + layer.offset_x;
        let by1 = ly1 as i32 + layer.offset_y;
        let (dx, dy) = match align_key {
            "AdLf" => (rx0 - bx0, 0),
            "AdRg" => (rx1 - bx1, 0),
            "AdCH" => (rcx - (bx0 + bx1) / 2, 0),
            "AdTp" => (0, ry0 - by0),
            "AdBt" => (0, ry1 - by1),
            "AdCV" => (0, rcy - (by0 + by1) / 2),
            _ => (0, 0),
        };
        if dx != 0 || dy != 0 {
            if let LayerContent::Raster(ref mut arc_s) = layer.content {
                *arc_s = Arc::new(reframe_surface(
                    arc_s,
                    w,
                    h,
                    layer.offset_x + dx,
                    layer.offset_y + dy,
                    [0, 0, 0, 0],
                ));
                layer.offset_x = 0;
                layer.offset_y = 0;
            }
        }
    }
    doc.revision += 1;
}

/// Reframes `src` onto a `new_w × new_h` canvas at offset `(ox, oy)` filling uncovered pixels with `bg`.
pub fn reframe_surface(
    src: &Surface,
    new_w: u32,
    new_h: u32,
    ox: i32,
    oy: i32,
    bg: [u8; 4],
) -> Surface {
    if src.width() == new_w && src.height() == new_h && ox == 0 && oy == 0 {
        return src.clone();
    }
    if src.depth() == PixelDepth::U16 {
        let sw = src.width() as i32;
        let sh = src.height() as i32;
        let nw = new_w as i32;
        let nh = new_h as i32;
        let mut out = Surface::new_with_depth(new_w, new_h, PixelDepth::U16, src.color_encoding());
        let sb = src.u16_slice().unwrap();
        let dst = out.u16_slice_mut().unwrap();
        if bg != [0, 0, 0, 0] {
            let bg16 = [
                (bg[0] as u16) * 257,
                (bg[1] as u16) * 257,
                (bg[2] as u16) * 257,
                (bg[3] as u16) * 257,
            ];
            for px in dst.chunks_exact_mut(4) {
                px.copy_from_slice(&bg16);
            }
        }
        let y0 = 0.max(oy);
        let y1 = nh.min(oy + sh);
        let x0 = 0.max(ox);
        let x1 = nw.min(ox + sw);
        for y in y0..y1 {
            let sy = (y - oy) as usize;
            let dy = y as usize;
            for x in x0..x1 {
                let sx = (x - ox) as usize;
                let dx = x as usize;
                let so = (sy * sw as usize + sx) * 4;
                let doff = (dy * nw as usize + dx) * 4;
                dst[doff..doff + 4].copy_from_slice(&sb[so..so + 4]);
            }
        }
        return out;
    }
    let u8_s = if src.depth() == PixelDepth::U8 {
        src.clone()
    } else {
        src.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let sw = u8_s.width() as i32;
    let sh = u8_s.height() as i32;
    let nw = new_w as i32;
    let nh = new_h as i32;
    let mut dst = vec![0u8; (new_w as usize) * (new_h as usize) * 4];
    if bg != [0, 0, 0, 0] {
        for px in dst.chunks_exact_mut(4) {
            px.copy_from_slice(&bg);
        }
    }
    let sb = u8_s.bytes();
    let y0 = 0.max(oy);
    let y1 = nh.min(oy + sh);
    let x0 = 0.max(ox);
    let x1 = nw.min(ox + sw);
    for y in y0..y1 {
        let sy = (y - oy) as usize;
        let dy = y as usize;
        for x in x0..x1 {
            let sx = (x - ox) as usize;
            let dx = x as usize;
            let so = (sy * sw as usize + sx) * 4;
            let doff = (dy * nw as usize + dx) * 4;
            dst[doff..doff + 4].copy_from_slice(&sb[so..so + 4]);
        }
    }
    let out = Surface::from_rgba8(new_w, new_h, dst).unwrap_or_else(|_| Surface::new(new_w, new_h));
    if src.depth() == PixelDepth::U8 {
        out
    } else {
        out.converted(src.depth(), src.color_encoding())
    }
}

fn reframe_selection(
    sel: &SelectionMask,
    new_w: u32,
    new_h: u32,
    ox: i32,
    oy: i32,
) -> SelectionMask {
    let sw = sel.width as i32;
    let sh = sel.height as i32;
    let nw = new_w as i32;
    let nh = new_h as i32;
    let mut dst = vec![0u8; (new_w as usize) * (new_h as usize)];
    let y0 = 0.max(oy);
    let y1 = nh.min(oy + sh);
    let x0 = 0.max(ox);
    let x1 = nw.min(ox + sw);
    for y in y0..y1 {
        let sy = (y - oy) as usize;
        let dy = y as usize;
        for x in x0..x1 {
            let sx = (x - ox) as usize;
            let dx = x as usize;
            dst[dy * nw as usize + dx] = sel.coverage[sy * sw as usize + sx];
        }
    }
    SelectionMask {
        width: new_w,
        height: new_h,
        coverage: dst,
    }
}

/// Rasterizes a single `Layer` (including SolidFill, GradientFill, Text, VectorShape, SmartObject)
/// onto a canvas-sized RGBA8 `Surface` so destructive operations can operate on it.
pub fn rasterize_single_layer(doc: &Document, layer: &Layer) -> Surface {
    let mut tmp = Document::new_with_format(
        "tmp",
        doc.width,
        doc.height,
        doc.color_mode,
        doc.depth,
        doc.color_encoding,
    );
    let mut l = layer.clone();
    l.parent_id = None;
    l.visible = true;
    l.opacity = 1.0;
    l.blend_mode = BlendMode::Normal;
    l.clipped = false;
    l.styles = None;
    l.mask = None;
    l.vector_mask = None;
    l.vector_mask_data = None;
    tmp.layers.push(l);
    crate::compositor::composite_document(&tmp).unwrap_or_else(|_| {
        Surface::new_with_depth(doc.width, doc.height, doc.depth, doc.color_encoding)
    })
}

/// Ensures `layer` has a canvas-sized `LayerContent::Raster`, rasterizing non-raster layers in place.
pub fn ensure_layer_raster(doc: &mut Document, layer_id: LayerId) {
    let needs = doc.layer(layer_id).is_some_and(|l| {
        !matches!(l.content, LayerContent::Raster(_))
            || l.offset_x != 0
            || l.offset_y != 0
            || l.raster_surface()
                .is_some_and(|s| s.width() != doc.width || s.height() != doc.height)
    });
    if !needs {
        return;
    }
    let Some(layer_clone) = doc.layer(layer_id).cloned() else {
        return;
    };
    let surf = if let LayerContent::Raster(ref s) = layer_clone.content {
        reframe_surface(
            s,
            doc.width,
            doc.height,
            layer_clone.offset_x,
            layer_clone.offset_y,
            if layer_clone.is_background {
                [255, 255, 255, 255]
            } else {
                [0, 0, 0, 0]
            },
        )
    } else {
        rasterize_single_layer(doc, &layer_clone)
    };
    if let Some(l) = doc.layer_mut(layer_id) {
        l.content = LayerContent::Raster(Arc::new(surf));
        l.offset_x = 0;
        l.offset_y = 0;
    }
}

/// Renders a single layer (or subset of layers) with full styles/masks into a single merged `Surface`.
pub fn composite_layer_subset(doc: &Document, layer_ids: &[LayerId]) -> Surface {
    let mut tmp = Document::new_with_format(
        "merge",
        doc.width,
        doc.height,
        doc.color_mode,
        doc.depth,
        doc.color_encoding,
    );
    for l in &doc.layers {
        if layer_ids.contains(&l.id) {
            let mut copy = l.clone();
            if copy.parent_id.is_some_and(|p| !layer_ids.contains(&p)) {
                copy.parent_id = None;
            }
            tmp.layers.push(copy);
        }
    }
    crate::compositor::composite_document(&tmp).unwrap_or_else(|_| {
        Surface::new_with_depth(doc.width, doc.height, doc.depth, doc.color_encoding)
    })
}

/// Helper to create a `Pixel` from `[u8; 3]`.
#[inline]
pub fn pixel_rgb(rgb: [u8; 3]) -> Pixel {
    Pixel::from_rgba8([rgb[0], rgb[1], rgb[2], 255])
}
