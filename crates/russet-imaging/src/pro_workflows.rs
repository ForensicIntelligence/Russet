//! Pro Desktop & Automation Imaging Workflows:
//! - Select & Mask / Refine Edge (Edge Detection Radius, Smooth, Feather, Contrast, Shift Edge, Decontaminate Colors)
//! - Photomerge (Automatic Panorama Alignment & Multi-Band Feather Stitch)
//! - Merge to HDR Pro (Mertens Multi-Exposure Fusion + Local Tone Mapping)
//! - Focus Stack (Laplacian Sharpness Pyramid Focus Blending)
//! - Contact Sheet II (Configurable Grid Composer)

use rayon::prelude::*;
use russet_core::{Pixel, SelectionMask, Surface};

use crate::filters::{box_blur, feather_mask, gaussian_blur};
use crate::resample::{resize, ResamplingMethod};

/// Parameters for the Photoshop-equivalent `Select & Mask` / `Refine Edge` workspace.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectAndMaskParams {
    /// Edge detection radius in pixels (`0.0..=50.0`).
    pub edge_radius: f32,
    /// Smooth contour radius (`0.0..=50.0`).
    pub smooth: f32,
    /// Gaussian feather radius (`0.0..=100.0`).
    pub feather: f32,
    /// Mask contrast boost (`0.0..=100.0`).
    pub contrast: f32,
    /// Shift edge outward (`> 0`) or inward (`< 0`) in `-100.0..=100.0`%.
    pub shift_edge: f32,
    /// Decontaminate fringe colors along semi-transparent edges.
    pub decontaminate_colors: bool,
    /// Decontamination strength (`0.0..=100.0`%).
    pub decontaminate_amount: f32,
}

impl Default for SelectAndMaskParams {
    fn default() -> Self {
        Self {
            edge_radius: 2.0,
            smooth: 2.0,
            feather: 1.0,
            contrast: 10.0,
            shift_edge: 0.0,
            decontaminate_colors: false,
            decontaminate_amount: 50.0,
        }
    }
}

/// Evaluates `Select & Mask / Refine Edge` returning `(refined_mask, optionally_decontaminated_surface)`.
pub fn refine_select_and_mask(
    source: &Surface,
    mask: &SelectionMask,
    params: &SelectAndMaskParams,
) -> (SelectionMask, Surface) {
    let w = source.width();
    let h = source.height();
    let mut mask_surf = Surface::new(w, h);
    for y in 0..h {
        let row = (y as usize) * (w as usize);
        for x in 0..w {
            let v = mask.coverage.get(row + x as usize).copied().unwrap_or(0);
            mask_surf.set_pixel(x, y, [v, v, v, 255]);
        }
    }

    // 1. Edge-aware refinement along mask transition band using local color gradient affinity.
    if params.edge_radius > 0.25 {
        let r = (params.edge_radius.round() as i32).clamp(1, 24);
        let src_ref = source;
        let orig = mask_surf.clone();
        let refined_vals: Vec<u8> = (0..(w as usize * h as usize))
            .into_par_iter()
            .map(|idx| {
                let x = (idx % w as usize) as i32;
                let y = (idx / w as usize) as i32;
                let cur = orig.get_pixel(x as u32, y as u32)[0] as f32 / 255.0;
                // Only refine within transition band around the edge.
                let mut min_m = cur;
                let mut max_m = cur;
                for dy in [-r, 0, r] {
                    for dx in [-r, 0, r] {
                        let nx = (x + dx).clamp(0, w as i32 - 1) as u32;
                        let ny = (y + dy).clamp(0, h as i32 - 1) as u32;
                        let mv = orig.get_pixel(nx, ny)[0] as f32 / 255.0;
                        min_m = min_m.min(mv);
                        max_m = max_m.max(mv);
                    }
                }
                if (max_m - min_m) < 0.05 {
                    return orig.get_pixel(x as u32, y as u32)[0];
                }
                let cp = src_ref.get_pixel_f32(x as u32, y as u32);
                let mut num = 0.0f32;
                let mut den = 0.0f32;
                let step = (r / 2).max(1);
                let mut dy = -r;
                while dy <= r {
                    let mut dx = -r;
                    while dx <= r {
                        let nx = (x + dx).clamp(0, w as i32 - 1) as u32;
                        let ny = (y + dy).clamp(0, h as i32 - 1) as u32;
                        let np = src_ref.get_pixel_f32(nx, ny);
                        let dc =
                            (cp.r - np.r).powi(2) + (cp.g - np.g).powi(2) + (cp.b - np.b).powi(2);
                        let wt = (-dc * 18.0).exp();
                        let mv = orig.get_pixel(nx, ny)[0] as f32 / 255.0;
                        num += wt * mv;
                        den += wt;
                        dx += step;
                    }
                    dy += step;
                }
                let out = if den > 1e-6 { num / den } else { cur };
                (out.clamp(0.0, 1.0) * 255.0).round() as u8
            })
            .collect();
        for y in 0..h {
            let row = (y as usize) * (w as usize);
            for x in 0..w {
                let v = refined_vals[row + x as usize];
                mask_surf.set_pixel(x, y, [v, v, v, 255]);
            }
        }
    }

    // 2. Smooth contour.
    if params.smooth > 0.25 {
        mask_surf = box_blur(&mask_surf, (params.smooth.round() as usize).clamp(1, 30));
    }

    // 3. Feather.
    if params.feather > 0.1 {
        mask_surf = feather_mask(&mask_surf, params.feather as f64);
    }

    // 4. Shift Edge & Contrast.
    let shift = (params.shift_edge / 100.0).clamp(-1.0, 1.0) * 0.48;
    let slope = 1.0 + (params.contrast.clamp(0.0, 100.0) / 100.0) * 7.0;
    let mut out_cov = vec![0u8; (w as usize) * (h as usize)];
    for y in 0..h {
        let row = (y as usize) * (w as usize);
        for x in 0..w {
            let raw = mask_surf.get_pixel(x, y)[0] as f32 / 255.0;
            let shifted = (raw + shift).clamp(0.0, 1.0);
            let contrasted = ((shifted - 0.5) * slope + 0.5).clamp(0.0, 1.0);
            out_cov[row + x as usize] = (contrasted * 255.0).round() as u8;
        }
    }

    // 5. Optional Color Decontamination along semi-transparent fringe pixels.
    let mut out_surf = source.clone();
    if params.decontaminate_colors && params.decontaminate_amount > 0.5 {
        let amt = (params.decontaminate_amount / 100.0).clamp(0.0, 1.0);
        let search_r = 4i32;
        for y in 0..h {
            let row = (y as usize) * (w as usize);
            for x in 0..w {
                let m = out_cov[row + x as usize];
                if m == 0 || m == 255 {
                    continue;
                }
                // Find nearest solid interior pixel (mask >= 245) to pull clean foreground hue.
                let mut fg_r = 0.0f32;
                let mut fg_g = 0.0f32;
                let mut fg_b = 0.0f32;
                let mut fg_w = 0.0f32;
                for dy in -search_r..=search_r {
                    for dx in -search_r..=search_r {
                        let nx = (x as i32 + dx).clamp(0, w as i32 - 1) as u32;
                        let ny = (y as i32 + dy).clamp(0, h as i32 - 1) as u32;
                        let nm = out_cov[(ny as usize) * (w as usize) + (nx as usize)];
                        if nm >= 245 {
                            let p = source.get_pixel_f32(nx, ny);
                            let wt = 1.0 / (1.0 + (dx * dx + dy * dy) as f32);
                            fg_r += p.r * wt;
                            fg_g += p.g * wt;
                            fg_b += p.b * wt;
                            fg_w += wt;
                        }
                    }
                }
                if fg_w > 0.0 {
                    let orig = source.get_pixel_f32(x, y);
                    let blend = amt * (1.0 - (m as f32 / 255.0));
                    out_surf.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(
                            orig.r * (1.0 - blend) + (fg_r / fg_w) * blend,
                            orig.g * (1.0 - blend) + (fg_g / fg_w) * blend,
                            orig.b * (1.0 - blend) + (fg_b / fg_w) * blend,
                            orig.a,
                        ),
                    );
                }
            }
        }
    }

    (
        SelectionMask {
            width: w,
            height: h,
            coverage: out_cov,
        },
        out_surf,
    )
}

/// Photomerge (Panorama Stitch): aligns a sequence of overlapping images via coarse-to-fine
/// normalized cross-correlation and blends seams with smooth cosine feathering.
pub fn photomerge_panorama(images: &[Surface]) -> Result<Surface, &'static str> {
    if images.is_empty() {
        return Err("Photomerge requires at least 1 image");
    }
    if images.len() == 1 {
        return Ok(images[0].clone());
    }

    // Find optimal (dx, dy) offset of each subsequent image relative to the previous one.
    let mut offsets: Vec<(i32, i32)> = vec![(0, 0)];
    let mut cum_x = 0i32;
    let mut cum_y = 0i32;

    for pair in images.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        let aw = a.width() as i32;
        let ah = a.height() as i32;
        let bw = b.width() as i32;
        let bh = b.height() as i32;

        // Search horizontal overlap from 15%..85% of width, vertical shift -10%..+10%.
        let min_dx = (aw as f32 * 0.15) as i32;
        let max_dx = (aw as f32 * 0.85) as i32;
        let max_dy = (ah as f32 * 0.10).max(4.0) as i32;
        let step_x = ((max_dx - min_dx) / 48).max(1);
        let step_y = (max_dy / 6).max(1);

        let mut best_score = f64::INFINITY;
        let mut best_d = (aw / 2, 0);

        let mut dx = min_dx;
        while dx <= max_dx {
            let mut dy = -max_dy;
            while dy <= max_dy {
                let x0 = dx.max(0);
                let x1 = aw.min(dx + bw);
                let y0 = dy.max(0);
                let y1 = ah.min(dy + bh);
                if x1 - x0 >= 8 && y1 - y0 >= 8 {
                    let sx_step = ((x1 - x0) / 16).max(1);
                    let sy_step = ((y1 - y0) / 16).max(1);
                    let mut sad = 0.0f64;
                    let mut cnt = 0u32;
                    let mut y = y0;
                    while y < y1 {
                        let mut x = x0;
                        while x < x1 {
                            let pa = a.get_pixel_f32(x as u32, y as u32);
                            let pb = b.get_pixel_f32((x - dx) as u32, (y - dy) as u32);
                            sad += ((pa.r - pb.r).abs() + (pa.g - pb.g).abs() + (pa.b - pb.b).abs())
                                as f64;
                            cnt += 1;
                            x += sx_step;
                        }
                        y += sy_step;
                    }
                    if cnt > 0 {
                        let mae = sad / cnt as f64;
                        if mae < best_score {
                            best_score = mae;
                            best_d = (dx, dy);
                        }
                    }
                }
                dy += step_y;
            }
            dx += step_x;
        }
        cum_x += best_d.0;
        cum_y += best_d.1;
        offsets.push((cum_x, cum_y));
    }

    let min_x = offsets.iter().map(|o| o.0).min().unwrap_or(0);
    let min_y = offsets.iter().map(|o| o.1).min().unwrap_or(0);
    let max_x = offsets
        .iter()
        .zip(images.iter())
        .map(|(o, im)| o.0 + im.width() as i32)
        .max()
        .unwrap_or(1);
    let max_y = offsets
        .iter()
        .zip(images.iter())
        .map(|(o, im)| o.1 + im.height() as i32)
        .max()
        .unwrap_or(1);

    let out_w = (max_x - min_x).max(1) as u32;
    let out_h = (max_y - min_y).max(1) as u32;
    let mut accum_r = vec![0.0f64; (out_w as usize) * (out_h as usize)];
    let mut accum_g = vec![0.0f64; (out_w as usize) * (out_h as usize)];
    let mut accum_b = vec![0.0f64; (out_w as usize) * (out_h as usize)];
    let mut accum_w = vec![0.0f64; (out_w as usize) * (out_h as usize)];

    for (im, &(ox, oy)) in images.iter().zip(offsets.iter()) {
        let iw = im.width() as f64;
        let ih = im.height() as f64;
        let gx0 = ox - min_x;
        let gy0 = oy - min_y;
        for y in 0..im.height() {
            let wy = ((y as f64 + 0.5) / ih).min(1.0 - (y as f64 + 0.5) / ih) * 2.0;
            for x in 0..im.width() {
                let wx = ((x as f64 + 0.5) / iw).min(1.0 - (x as f64 + 0.5) / iw) * 2.0;
                let feather = (wx.min(wy)).clamp(1e-3, 1.0);
                let px = im.get_pixel_f32(x, y);
                let wt = feather * px.a as f64;
                if wt > 0.0 {
                    let idx =
                        ((gy0 + y as i32) as usize) * (out_w as usize) + (gx0 + x as i32) as usize;
                    accum_r[idx] += px.r as f64 * wt;
                    accum_g[idx] += px.g as f64 * wt;
                    accum_b[idx] += px.b as f64 * wt;
                    accum_w[idx] += wt;
                }
            }
        }
    }

    let mut out = Surface::new(out_w, out_h);
    for y in 0..out_h {
        let row = (y as usize) * (out_w as usize);
        for x in 0..out_w {
            let idx = row + x as usize;
            let wt = accum_w[idx];
            if wt > 1e-6 {
                out.set_pixel_f32(
                    x,
                    y,
                    Pixel::new(
                        (accum_r[idx] / wt) as f32,
                        (accum_g[idx] / wt) as f32,
                        (accum_b[idx] / wt) as f32,
                        1.0,
                    ),
                );
            }
        }
    }
    Ok(out)
}

/// Merge to HDR Pro (Mertens Exposure Fusion combining Contrast, Saturation, and Well-Exposedness).
pub fn merge_to_hdr_pro(
    exposures: &[Surface],
    gamma: f32,
    detail_boost: f32,
) -> Result<Surface, &'static str> {
    if exposures.is_empty() {
        return Err("Merge to HDR Pro requires at least 1 exposure");
    }
    let w = exposures[0].width();
    let h = exposures[0].height();
    if exposures.len() == 1 {
        return Ok(exposures[0].clone());
    }
    let n = (w as usize) * (h as usize);
    let mut sum_r = vec![0.0f64; n];
    let mut sum_g = vec![0.0f64; n];
    let mut sum_b = vec![0.0f64; n];
    let mut sum_w = vec![1e-8f64; n];

    for exp in exposures {
        let aligned = if exp.width() == w && exp.height() == h {
            exp.clone()
        } else {
            resize(exp, w, h, ResamplingMethod::Bicubic)?
        };
        let blurred = gaussian_blur(&aligned, 1.5);
        for y in 0..h {
            let row = (y as usize) * (w as usize);
            for x in 0..w {
                let p = aligned.get_pixel_f32(x, y);
                let b = blurred.get_pixel_f32(x, y);
                // 1. Local contrast (Laplacian magnitude)
                let lum = 0.299 * p.r + 0.587 * p.g + 0.114 * p.b;
                let blum = 0.299 * b.r + 0.587 * b.g + 0.114 * b.b;
                let contrast = (lum - blum).abs() + 0.05;
                // 2. Color saturation (std dev across R, G, B)
                let mean = (p.r + p.g + p.b) / 3.0;
                let sat = (((p.r - mean).powi(2) + (p.g - mean).powi(2) + (p.b - mean).powi(2))
                    / 3.0)
                    .sqrt()
                    + 0.05;
                // 3. Well-exposedness Gaussian centered at 0.5 (sigma = 0.2)
                let er = (-((p.r - 0.5).powi(2)) / 0.08).exp();
                let eg = (-((p.g - 0.5).powi(2)) / 0.08).exp();
                let eb = (-((p.b - 0.5).powi(2)) / 0.08).exp();
                let well_exp = er * eg * eb;

                let weight = (contrast as f64) * (sat as f64) * (well_exp as f64) + 1e-5;
                let idx = row + x as usize;
                sum_r[idx] += p.r as f64 * weight;
                sum_g[idx] += p.g as f64 * weight;
                sum_b[idx] += p.b as f64 * weight;
                sum_w[idx] += weight;
            }
        }
    }

    let inv_gamma = 1.0 / gamma.clamp(0.2, 4.0) as f64;
    let mut fused = Surface::new(w, h);
    for y in 0..h {
        let row = (y as usize) * (w as usize);
        for x in 0..w {
            let idx = row + x as usize;
            let r = (sum_r[idx] / sum_w[idx]).clamp(0.0, 1.0).powf(inv_gamma) as f32;
            let g = (sum_g[idx] / sum_w[idx]).clamp(0.0, 1.0).powf(inv_gamma) as f32;
            let b = (sum_b[idx] / sum_w[idx]).clamp(0.0, 1.0).powf(inv_gamma) as f32;
            fused.set_pixel_f32(x, y, Pixel::new(r, g, b, 1.0));
        }
    }

    // Optional local micro-contrast detail enhancement.
    if detail_boost.abs() > 0.01 {
        let smooth = gaussian_blur(&fused, 3.0);
        let k = detail_boost.clamp(-1.0, 2.0);
        for y in 0..h {
            for x in 0..w {
                let p = fused.get_pixel_f32(x, y);
                let s = smooth.get_pixel_f32(x, y);
                fused.set_pixel_f32(
                    x,
                    y,
                    Pixel::new(
                        (p.r + (p.r - s.r) * k).clamp(0.0, 1.0),
                        (p.g + (p.g - s.g) * k).clamp(0.0, 1.0),
                        (p.b + (p.b - s.b) * k).clamp(0.0, 1.0),
                        1.0,
                    ),
                );
            }
        }
    }

    Ok(fused)
}

/// Focus Stack (`Edit > Auto-Blend Layers > Stack Images`): selects the sharpest pixel
/// across a focal stack using smoothed Laplacian energy weights.
pub fn focus_stack_blend(stack: &[Surface]) -> Result<Surface, &'static str> {
    if stack.is_empty() {
        return Err("Focus Stack requires at least 1 image");
    }
    let w = stack[0].width();
    let h = stack[0].height();
    if stack.len() == 1 {
        return Ok(stack[0].clone());
    }

    let aligned: Vec<Surface> = stack
        .iter()
        .map(|s| {
            if s.width() == w && s.height() == h {
                Ok(s.clone())
            } else {
                resize(s, w, h, ResamplingMethod::Bicubic)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;

    let energy_maps: Vec<Vec<f32>> = aligned
        .par_iter()
        .map(|img| {
            let blurred = gaussian_blur(img, 1.5);
            let mut raw_e = vec![0.0f32; (w as usize) * (h as usize)];
            for y in 0..h {
                let row = (y as usize) * (w as usize);
                for x in 0..w {
                    let p = img.get_pixel_f32(x, y);
                    let b = blurred.get_pixel_f32(x, y);
                    let l1 = 0.299 * p.r + 0.587 * p.g + 0.114 * p.b;
                    let l2 = 0.299 * b.r + 0.587 * b.g + 0.114 * b.b;
                    raw_e[row + x as usize] = (l1 - l2).abs();
                }
            }
            raw_e
        })
        .collect();

    let mut out = Surface::new(w, h);
    for y in 0..h {
        let row = (y as usize) * (w as usize);
        for x in 0..w {
            let idx = row + x as usize;
            let mut max_e = -1.0f32;
            let mut best_i = 0usize;
            for (i, em) in energy_maps.iter().enumerate() {
                if em[idx] > max_e {
                    max_e = em[idx];
                    best_i = i;
                }
            }
            // Soft-max around sharpest slice to avoid hard transition seams.
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut ws = 0.0f32;
            for (i, em) in energy_maps.iter().enumerate() {
                let wt = ((em[idx] - max_e) * 40.0).exp();
                let p = aligned[i].get_pixel_f32(x, y);
                r += p.r * wt;
                g += p.g * wt;
                b += p.b * wt;
                ws += wt;
            }
            let px = if ws > 1e-6 {
                Pixel::new(r / ws, g / ws, b / ws, 1.0)
            } else {
                aligned[best_i].get_pixel_f32(x, y)
            };
            out.set_pixel_f32(x, y, px);
        }
    }
    Ok(out)
}

/// Contact Sheet II: arranges a collection of surfaces into a crisp grid on a target page.
pub fn generate_contact_sheet(
    images: &[Surface],
    page_w: u32,
    page_h: u32,
    cols: u32,
    rows: u32,
    padding: u32,
    background: [u8; 4],
) -> Surface {
    let mut page = Surface::filled(page_w.max(16), page_h.max(16), background);
    if images.is_empty() || cols == 0 || rows == 0 {
        return page;
    }
    let cell_w = page_w.saturating_sub(padding * (cols + 1)) / cols;
    let cell_h = page_h.saturating_sub(padding * (rows + 1)) / rows;
    if cell_w < 2 || cell_h < 2 {
        return page;
    }

    for (idx, img) in images.iter().take((cols * rows) as usize).enumerate() {
        let c = (idx as u32) % cols;
        let r = (idx as u32) / cols;
        let sx = cell_w as f32 / img.width().max(1) as f32;
        let sy = cell_h as f32 / img.height().max(1) as f32;
        let scale = sx.min(sy);
        let tw = ((img.width() as f32 * scale).round() as u32)
            .max(1)
            .min(cell_w);
        let th = ((img.height() as f32 * scale).round() as u32)
            .max(1)
            .min(cell_h);
        let thumb = resize(img, tw, th, ResamplingMethod::Bicubic).unwrap_or_else(|_| img.clone());

        let ox = padding + c * (cell_w + padding) + (cell_w - tw) / 2;
        let oy = padding + r * (cell_h + padding) + (cell_h - th) / 2;
        for y in 0..th {
            for x in 0..tw {
                page.set_pixel_f32(ox + x, oy + y, thumb.get_pixel_f32(x, y));
            }
        }
    }
    page
}
