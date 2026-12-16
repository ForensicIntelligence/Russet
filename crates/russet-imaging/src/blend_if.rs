//! Photoshop 2026 (27.2.0) calibrated `Blend If` evaluator for RGB8, RGB16, linear RGB32F HDR,
//! and native CMYK / Lab / Grayscale planes.
//!
//! Ported bit-for-bit from Photato Build 1089's `Phase2CompositingEngine.integerBlendIfCoverage`
//! and `evaluateBlendIf`.

use russet_core::{
    linear_to_srgb, ps_working_from_f32, ps_working_luma_int, BlendIfChannel, BlendIfRange,
    BlendIfSettings, Pixel, PixelDepth,
};

/// Evaluates a continuous split-feather Photoshop `Blend If` ramp (`0.0..=1.0`) for a sample in `0..=255`.
#[inline]
pub fn blend_if_factor_continuous(value_255: f64, range: BlendIfRange) -> f32 {
    let b0 = range.black_start as f64;
    let b1 = range.black_end as f64;
    let w0 = range.white_start as f64;
    let w1 = range.white_end as f64;

    let low = if value_255 <= b0 {
        if b0 == 0.0 && b1 == 0.0 {
            1.0
        } else {
            0.0
        }
    } else if value_255 >= b1 {
        1.0
    } else {
        (value_255 - b0) / (b1 - b0).max(1e-6)
    };

    let high = if value_255 >= w1 {
        if w0 == 255.0 && w1 == 255.0 {
            1.0
        } else {
            0.0
        }
    } else if value_255 <= w0 {
        1.0
    } else {
        (w1 - value_255) / (w1 - w0).max(1e-6)
    };

    low.min(high).clamp(0.0, 1.0) as f32
}

/// Evaluates RGB/Gray/HDR `Blend If` visibility across `this_layer` and `underlying_layer`.
pub fn evaluate_blend_if_continuous(
    settings: &BlendIfSettings,
    source: Pixel,
    backdrop: Pixel,
    linear_hdr: bool,
) -> f32 {
    if settings.is_default() {
        return 1.0;
    }
    let encode = |p: Pixel| -> Pixel {
        if linear_hdr {
            Pixel::new(
                linear_to_srgb(p.r.clamp(0.0, 1.0)),
                linear_to_srgb(p.g.clamp(0.0, 1.0)),
                linear_to_srgb(p.b.clamp(0.0, 1.0)),
                p.a,
            )
        } else {
            p
        }
    };
    let s = encode(source);
    let b = encode(backdrop);

    let s_gray = (0.3 * s.r as f64 + 0.59 * s.g as f64 + 0.11 * s.b as f64) * 255.0;
    let b_gray = (0.3 * b.r as f64 + 0.59 * b.g as f64 + 0.11 * b.b as f64) * 255.0;

    let checks = [
        (BlendIfChannel::Gray, s_gray, b_gray),
        (BlendIfChannel::Red, s.r as f64 * 255.0, b.r as f64 * 255.0),
        (
            BlendIfChannel::Green,
            s.g as f64 * 255.0,
            b.g as f64 * 255.0,
        ),
        (BlendIfChannel::Blue, s.b as f64 * 255.0, b.b as f64 * 255.0),
    ];

    let mut factor = 1.0f32;
    for (ch, sv, bv) in checks {
        let band = settings.band(ch);
        if band.is_full() {
            continue;
        }
        factor = factor.min(blend_if_factor_continuous(sv, band.this_layer));
        factor = factor.min(blend_if_factor_continuous(bv, band.underlying_layer));
        if factor <= 0.0 {
            return 0.0;
        }
    }
    factor
}

/// Evaluates `Blend If` directly on CMYK, Lab, or Grayscale native channel slices (`0.0..=1.0`).
pub fn evaluate_native_mode_blend_if(
    channel_index: usize,
    this_range: BlendIfRange,
    underlying_range: BlendIfRange,
    source_components: &[f32],
    backdrop_components: &[f32],
) -> f32 {
    if channel_index >= source_components.len() || channel_index >= backdrop_components.len() {
        return 1.0;
    }
    let sv = source_components[channel_index] as f64 * 255.0;
    let bv = backdrop_components[channel_index] as f64 * 255.0;
    blend_if_factor_continuous(sv, this_range).min(blend_if_factor_continuous(bv, underlying_range))
}

/// Photoshop 27.2.0 inclusive integer `Blend If` coverage (`0..=maximum`, `has_rules`).
/// Matches Photato Build 1089's `Phase2CompositingEngine.integerBlendIfCoverage` bit-for-bit.
pub fn integer_blend_if_coverage(
    pixel: Pixel,
    settings: &BlendIfSettings,
    use_underlying: bool,
    depth: PixelDepth,
) -> (i32, bool) {
    let m = depth.working_max();
    let half = m / 2;
    let r = ps_working_from_f32(pixel.r, depth);
    let g = ps_working_from_f32(pixel.g, depth);
    let b = ps_working_from_f32(pixel.b, depth);

    let mut cov = m;
    let mut has_rules = false;
    for ch in BlendIfChannel::ALL {
        let band = settings.band(ch);
        let range = if use_underlying {
            band.underlying_layer
        } else {
            band.this_layer
        };
        if range.is_full() {
            continue;
        }
        has_rules = true;
        let v = match ch {
            BlendIfChannel::Gray => ps_working_luma_int(r, g, b),
            BlendIfChannel::Red => r,
            BlendIfChannel::Green => g,
            BlendIfChannel::Blue => b,
        };
        let b0 = (range.black_start as i32 * m + 127) / 255;
        let b1 = (range.black_end as i32 * m + 127) / 255;
        let w0 = (range.white_start as i32 * m + 127) / 255;
        let w1 = (range.white_end as i32 * m + 127) / 255;
        let rule_cov = if v < b0 || v > w1 {
            0
        } else if v < b1 {
            (v - b0 + 1) * m / (b1 - b0 + 1)
        } else if v > w0 {
            (w1 - v + 1) * m / (w1 - w0 + 1)
        } else {
            m
        };
        cov = (cov * rule_cov + half) / m;
        if cov == 0 {
            return (0, true);
        }
    }
    (cov, has_rules)
}
