//! Complete Photoshop 2026 Warp, Free Transform (Affine & Projective Homography),
//! Puppet Warp, Perspective Warp, and Vanishing Point projection engine ported from
//! Photato Build 1089 (`Warp.swift`, `PuppetWarp.swift`, `PerspectiveWarp.swift`, `PhotoshopCalibratedWave9.swift`).

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};
use std::f64::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarpStyle {
    None,
    Arc,
    ArcLower,
    ArcUpper,
    Arch,
    Bulge,
    ShellLower,
    ShellUpper,
    Flag,
    Wave,
    Fish,
    Rise,
    Fisheye,
    Inflate,
    Squeeze,
    Twist,
    Cylinder,
}

impl WarpStyle {
    pub fn from_name(name: &str) -> Option<Self> {
        let key: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match key.as_str() {
            "none" => Some(Self::None),
            "arc" => Some(Self::Arc),
            "arclower" => Some(Self::ArcLower),
            "arcupper" => Some(Self::ArcUpper),
            "arch" => Some(Self::Arch),
            "bulge" => Some(Self::Bulge),
            "shelllower" => Some(Self::ShellLower),
            "shellupper" => Some(Self::ShellUpper),
            "flag" => Some(Self::Flag),
            "wave" => Some(Self::Wave),
            "fish" => Some(Self::Fish),
            "rise" => Some(Self::Rise),
            "fisheye" => Some(Self::Fisheye),
            "inflate" => Some(Self::Inflate),
            "squeeze" => Some(Self::Squeeze),
            "twist" => Some(Self::Twist),
            "cylinder" => Some(Self::Cylinder),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct WarpParams {
    pub style: WarpStyle,
    pub bend: f64,                  // -100..=100
    pub horizontal_distortion: f64, // -100..=100
    pub vertical_distortion: f64,   // -100..=100
    pub vertical: bool,
}

impl Default for WarpParams {
    fn default() -> Self {
        Self {
            style: WarpStyle::Arc,
            bend: 50.0,
            horizontal_distortion: 0.0,
            vertical_distortion: 0.0,
            vertical: false,
        }
    }
}

/// Evaluates forward warp destination `(dx, dy)` for source coordinate `(x, y)`.
pub fn eval_warp_forward(p: WarpParams, x: f64, y: f64, w: f64, h: f64) -> (f64, f64) {
    if p.style == WarpStyle::None {
        return (x, y);
    }
    let hu = (if p.vertical { h } else { w }) * 0.5;
    let hv = (if p.vertical { w } else { h }) * 0.5;
    let aspect = hu / hv.max(1e-6);
    let u = (if p.vertical { y } else { x }) / hu - 1.0;
    let v = (if p.vertical { x } else { y }) / hv - 1.0;
    let b = p.bend / 100.0;
    let bell = (1.0 - u * u).max(0.0);
    let mut q = u;
    let mut r = v;
    let arc_fn = || -> (f64, f64) {
        if b.abs() < 1e-6 {
            return (u, v);
        }
        let theta = b * PI * 0.5;
        let rad = aspect / theta;
        (
            (rad - v) * (u * theta).sin() / aspect,
            rad - (rad - v) * (u * theta).cos(),
        )
    };
    match p.style {
        WarpStyle::None => {}
        WarpStyle::Arc => (q, r) = arc_fn(),
        WarpStyle::ArcLower | WarpStyle::ArcUpper => {
            let (a, c) = arc_fn();
            let k = if p.style == WarpStyle::ArcLower {
                (v + 1.0) * 0.5
            } else {
                (1.0 - v) * 0.5
            }
            .clamp(0.0, 1.0);
            q = u + (a - u) * k;
            r = v + (c - v) * k;
        }
        WarpStyle::Arch => {
            let tan_b = (b * PI * 0.25).tan();
            q = u + 0.5 * tan_b * tan_b * bell * u;
            r = v - aspect * tan_b * bell;
        }
        WarpStyle::Bulge => r = v * (1.0 + b * bell),
        WarpStyle::ShellLower => r = v + b * bell * (v + 1.0) * 0.5,
        WarpStyle::ShellUpper => r = v - b * bell * (1.0 - v) * 0.5,
        WarpStyle::Flag => r = v - b * 0.5 * (PI * u).sin(),
        WarpStyle::Wave => r = v - b * 0.5 * (PI * u + v * PI * 0.5).sin(),
        WarpStyle::Fish => r = v * (1.0 + b * 0.6 * (1.0 - u) * bell.sqrt()) - b * 0.35 * bell,
        WarpStyle::Rise => r = v - b * 0.5 * (PI * 0.5 * u).sin(),
        WarpStyle::Fisheye => {
            let k = 1.0 + b * (1.0 - (u * u + v * v).min(1.0));
            q = u * k;
            r = v * k;
        }
        WarpStyle::Inflate => {
            q = u * (1.0 + b * 0.5 * (1.0 - v * v).max(0.0));
            r = v * (1.0 + b * 0.5 * bell);
        }
        WarpStyle::Squeeze => {
            q = u * (1.0 + b * 0.5 * (1.0 - v * v).max(0.0));
            r = v * (1.0 - b * 0.5 * bell);
        }
        WarpStyle::Twist => {
            let rad = u.hypot(v);
            if rad < 1.0 {
                let a = b * PI * 0.5 * (1.0 - rad).powi(2);
                let xx = u * aspect;
                q = (xx * a.cos() - v * a.sin()) / aspect;
                r = xx * a.sin() + v * a.cos();
            }
        }
        WarpStyle::Cylinder => {
            let theta = u * PI * 0.45 * b.abs().max(0.25);
            q = theta.sin() / (PI * 0.45 * b.abs().max(0.25)).sin().max(1e-4);
            r = v * (1.0 + 0.15 * b * (1.0 - theta.cos()));
        }
    }
    r *= (1.0 + p.horizontal_distortion / 100.0 * q).max(0.05);
    q *= (1.0 + p.vertical_distortion / 100.0 * r).max(0.05);
    if p.vertical {
        ((r + 1.0) * hv, (q + 1.0) * hu)
    } else {
        ((q + 1.0) * hu, (r + 1.0) * hv)
    }
}

#[inline]
fn keys_cubic(t: f64) -> [f64; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        -0.5 * t + t2 - 0.5 * t3,
        1.0 - 2.5 * t2 + 1.5 * t3,
        0.5 * t + 2.0 * t2 - 1.5 * t3,
        -0.5 * t2 + 0.5 * t3,
    ]
}

fn sample_bicubic_transparent(src: &[u8], w: usize, h: usize, sx: f64, sy: f64) -> [u8; 4] {
    if sx < -0.5 || sy < -0.5 || sx > w as f64 - 0.5 || sy > h as f64 - 0.5 {
        return [0, 0, 0, 0];
    }
    let fx = sx - 0.5;
    let fy = sy - 0.5;
    let ix = fx.floor() as i32;
    let iy = fy.floor() as i32;
    let wx = keys_cubic(fx - ix as f64);
    let wy = keys_cubic(fy - iy as f64);
    let mut sum = [0.0f64; 4];
    for (j, &wyj) in wy.iter().enumerate() {
        let yy = iy - 1 + j as i32;
        for (i, &wxi) in wx.iter().enumerate() {
            let xx = ix - 1 + i as i32;
            if xx < 0 || yy < 0 || xx >= w as i32 || yy >= h as i32 {
                continue;
            }
            let si = (yy as usize * w + xx as usize) * 4;
            let wt = wxi * wyj;
            let a = src[si + 3] as f64 / 255.0;
            sum[0] += (src[si] as f64 / 255.0) * a * wt;
            sum[1] += (src[si + 1] as f64 / 255.0) * a * wt;
            sum[2] += (src[si + 2] as f64 / 255.0) * a * wt;
            sum[3] += a * wt;
        }
    }
    let a = sum[3].clamp(0.0, 1.0);
    if a <= 1e-6 {
        return [0, 0, 0, 0];
    }
    [
        ((sum[0] / a).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8,
        ((sum[1] / a).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8,
        ((sum[2] / a).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8,
        (a * 255.0 + 0.5).floor() as u8,
    ]
}

/// Renders any of the 19 Photoshop Warp presets via damped Newton inversion + Keys bicubic resampling.
pub fn warp_surface(surface: &Surface, params: WarpParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || params.style == WarpStyle::None {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return warp_surface(&u8_in, params).converted(surface.depth(), surface.color_encoding());
    }
    let wf = w as f64;
    let hf = h as f64;
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let ty = y as f64 + 0.5;
            for x in 0..w {
                let tx = x as f64 + 0.5;
                // Newton-Raphson inversion of forward warp
                let mut sx = tx;
                let mut sy = ty;
                let eps = 0.25;
                for _ in 0..6 {
                    let (fx, fy) = eval_warp_forward(params, sx, sy, wf, hf);
                    let ex = fx - tx;
                    let ey = fy - ty;
                    if ex * ex + ey * ey < 1e-4 {
                        break;
                    }
                    let (fx_dx, fy_dx) = eval_warp_forward(params, sx + eps, sy, wf, hf);
                    let (fx_dy, fy_dy) = eval_warp_forward(params, sx, sy + eps, wf, hf);
                    let j00 = (fx_dx - fx) / eps;
                    let j10 = (fy_dx - fy) / eps;
                    let j01 = (fx_dy - fx) / eps;
                    let j11 = (fy_dy - fy) / eps;
                    let det = j00 * j11 - j01 * j10;
                    if det.abs() < 1e-8 {
                        break;
                    }
                    let dx = (j11 * ex - j01 * ey) / det;
                    let dy = (-j10 * ex + j00 * ey) / det;
                    sx -= dx.clamp(-wf * 0.5, wf * 0.5);
                    sy -= dy.clamp(-hf * 0.5, hf * 0.5);
                }
                let px = sample_bicubic_transparent(src, w, h, sx, sy);
                let o = x * 4;
                out_row[o..o + 4].copy_from_slice(&px);
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

/// Solves a 3×3 projective homography mapping 4 source corners to 4 destination corners.
/// Used for Free Transform Perspective/Distort, Perspective Warp, and Vanishing Point planes.
pub fn solve_homography(src_pts: [(f64, f64); 4], dst_pts: [(f64, f64); 4]) -> Option<[f64; 9]> {
    let mut a = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = src_pts[i];
        let (u, v) = dst_pts[i];
        a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    // Gaussian elimination with partial pivoting
    for col in 0..8 {
        let mut pivot = col;
        for row in (col + 1)..8 {
            if a[row][col].abs() > a[pivot][col].abs() {
                pivot = row;
            }
        }
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        let div = a[col][col];
        for v in a[col].iter_mut().skip(col) {
            *v /= div;
        }
        for row in 0..8 {
            if row == col {
                continue;
            }
            let f = a[row][col];
            if f.abs() < 1e-15 {
                continue;
            }
            let pivot_row = a[col];
            for (dst_val, &piv_val) in a[row].iter_mut().zip(pivot_row.iter()).skip(col) {
                *dst_val -= f * piv_val;
            }
        }
    }
    Some([
        a[0][8], a[1][8], a[2][8], a[3][8], a[4][8], a[5][8], a[6][8], a[7][8], 1.0,
    ])
}

/// Projective Free Transform / Perspective Warp / Skew / Distort mapping image quad `[(0,0),(w,0),(w,h),(0,h)]`
/// to arbitrary 4 destination corners `dst_quad`.
pub fn perspective_transform(surface: &Surface, dst_quad: [(f64, f64); 4]) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return perspective_transform(&u8_in, dst_quad)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src_quad = [
        (0.0, 0.0),
        (w as f64, 0.0),
        (w as f64, h as f64),
        (0.0, h as f64),
    ];
    // Inverse homography: destination pixel -> source pixel
    let Some(h_inv) = solve_homography(dst_quad, src_quad) else {
        return surface.clone();
    };
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let yf = y as f64 + 0.5;
            for x in 0..w {
                let xf = x as f64 + 0.5;
                let denom = h_inv[6] * xf + h_inv[7] * yf + h_inv[8];
                let o = x * 4;
                if denom.abs() < 1e-8 {
                    out_row[o..o + 4].fill(0);
                    continue;
                }
                let sx = (h_inv[0] * xf + h_inv[1] * yf + h_inv[2]) / denom;
                let sy = (h_inv[3] * xf + h_inv[4] * yf + h_inv[5]) / denom;
                let px = sample_bicubic_transparent(src, w, h, sx, sy);
                out_row[o..o + 4].copy_from_slice(&px);
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

/// Puppet Warp pin: `(source_x, source_y)` deformed to `(target_x, target_y)` in pixels.
#[derive(Debug, Clone, Copy)]
pub struct PuppetPin {
    pub src_x: f64,
    pub src_y: f64,
    pub dst_x: f64,
    pub dst_y: f64,
    pub rotation_deg: f64,
}

/// Multi-pin Puppet Warp using smooth Shepard/MLS inverse-distance displacement field.
pub fn puppet_warp(surface: &Surface, pins: &[PuppetPin]) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || pins.is_empty() {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return puppet_warp(&u8_in, pins).converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let py = y as f64 + 0.5;
            for x in 0..w {
                let px = x as f64 + 0.5;
                let mut w_sum = 0.0;
                let mut sx_acc = 0.0;
                let mut sy_acc = 0.0;
                for pin in pins {
                    let dx = px - pin.dst_x;
                    let dy = py - pin.dst_y;
                    let d2 = dx * dx + dy * dy + 16.0;
                    let wt = 1.0 / (d2 * d2.sqrt());
                    let ang = -pin.rotation_deg.to_radians();
                    let rx = dx * ang.cos() - dy * ang.sin();
                    let ry = dx * ang.sin() + dy * ang.cos();
                    sx_acc += wt * (pin.src_x + rx);
                    sy_acc += wt * (pin.src_y + ry);
                    w_sum += wt;
                }
                let sx = sx_acc / w_sum;
                let sy = sy_acc / w_sum;
                let out = sample_bicubic_transparent(src, w, h, sx, sy);
                let o = x * 4;
                out_row[o..o + 4].copy_from_slice(&out);
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}
