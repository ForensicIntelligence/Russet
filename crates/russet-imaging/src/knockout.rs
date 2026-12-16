//! Photoshop 2026 (27.2.0) calibrated Shallow & Deep Knockout renderer for RGB8, RGB16, and linear RGB32F.
//!
//! Ported bit-for-bit from Photato Build 1089's `LayerKnockoutRenderer.swift`
//! (verified exact across 392 Photoshop Knockout reference composites in Step 1014).

use russet_core::{
    ps_normalized_from_working, ps_opacity_working, ps_working_from_f32, ps_working_luma_f32_exact,
    ps_working_luma_int, unit, BlendMode, LayerKnockout, Pixel, PixelDepth, Surface,
};

use crate::blend::{attenuate_pass_through, integer_normal_composite};

/// Enclosing Knockout boundary state for root, Pass-Through, and isolated Normal groups.
#[derive(Debug, Clone)]
pub struct KnockoutScope<'a> {
    pub deep: Option<&'a Surface>,
    pub shallow: Option<&'a Surface>,
    pub deep_opaque: bool,
    pub shallow_opaque: bool,
    pub backdrop_opaque: bool,
    pub starts_empty: bool,
}

impl<'a> KnockoutScope<'a> {
    pub const ISOLATED: Self = Self {
        deep: None,
        shallow: None,
        deep_opaque: false,
        shallow_opaque: false,
        backdrop_opaque: false,
        starts_empty: true,
    };

    pub fn root(background: Option<&'a Surface>) -> Self {
        let opaque = background.is_some();
        Self {
            deep: background,
            shallow: background,
            deep_opaque: opaque,
            shallow_opaque: opaque,
            backdrop_opaque: false,
            starts_empty: true,
        }
    }

    pub fn entering(&self, backdrop: &'a Surface, opaque: bool, empty: bool) -> Self {
        Self {
            deep: self.deep,
            shallow: Some(backdrop),
            deep_opaque: self.deep_opaque,
            shallow_opaque: opaque,
            backdrop_opaque: opaque,
            starts_empty: empty,
        }
    }

    pub fn target(&self, mode: LayerKnockout) -> (Option<&'a Surface>, bool) {
        match mode {
            LayerKnockout::Shallow => (self.shallow, self.shallow_opaque),
            LayerKnockout::Deep => (self.deep, self.deep_opaque),
        }
    }
}

/// Photoshop working-grid Knockout blend helper where Fill Opacity modulates blend inputs directly
/// for Color Burn, Linear Burn, Color Dodge, Linear Dodge, Vivid Light, Linear Light, and RGB8 Difference.
struct IntegerKnockoutBlend {
    depth: PixelDepth,
    fill: i32,
}

impl IntegerKnockoutBlend {
    #[inline]
    fn maximum(&self) -> i32 {
        self.depth.working_max()
    }

    #[inline]
    fn rounded(&self, numerator: i32) -> i32 {
        let m = self.maximum();
        (numerator + m / 2) / m
    }

    #[inline]
    fn mixed(&self, first: i32, second: i32, weight: i32) -> i32 {
        let m = self.maximum();
        self.rounded(first * (m - weight) + second * weight)
    }

    fn burned(&self, background: i32, amount: i32) -> i32 {
        let m = self.maximum();
        let divisor = m - amount;
        if divisor <= 0 {
            return if background == m { m } else { 0 };
        }
        if self.depth == PixelDepth::U16 {
            let numerator = (background - amount) * m;
            return ((numerator + divisor / 2) / divisor).max(0);
        }
        let complement = ((m - background) * m + divisor / 2) / divisor;
        m - complement.min(m)
    }

    fn dodged(&self, background: i32, amount: i32, ties_up: bool) -> i32 {
        let m = self.maximum();
        let divisor = m - amount;
        if divisor <= 0 {
            return m;
        }
        let bias = (divisor - if ties_up { 0 } else { 1 }) / 2;
        ((background * m + bias) / divisor).min(m)
    }

    fn opaque(&self, mode: BlendMode, b: i32, s: i32) -> Result<i32, &'static str> {
        let m = self.maximum();
        let midpoint = (m + 1) / 2;
        let blended = match mode {
            BlendMode::Darken => b.min(s),
            BlendMode::Multiply => self.rounded(b * s),
            BlendMode::ColorBurn => return Ok(self.burned(b, self.rounded((m - s) * self.fill))),
            BlendMode::LinearBurn => return Ok((b - self.rounded((m - s) * self.fill)).max(0)),
            BlendMode::Lighten => b.max(s),
            BlendMode::Screen => m - self.rounded((m - b) * (m - s)),
            BlendMode::ColorDodge => return Ok(self.dodged(b, self.rounded(s * self.fill), true)),
            BlendMode::LinearDodge => return Ok((b + self.rounded(s * self.fill)).min(m)),
            BlendMode::Overlay => {
                if b * 2 <= m {
                    self.rounded(2 * b * s)
                } else {
                    m - self.rounded(2 * (m - b) * (m - s))
                }
            }
            BlendMode::HardLight => {
                if s < midpoint {
                    self.rounded(2 * b * s)
                } else {
                    self.mixed(b, m, 2 * (s - midpoint))
                }
            }
            BlendMode::VividLight if self.depth == PixelDepth::U16 => {
                if s < midpoint {
                    return Ok(self.burned(b, self.rounded((m - 2 * s) * self.fill)));
                }
                return Ok(self.dodged(b, self.rounded(2 * (s - midpoint) * self.fill), false));
            }
            BlendMode::LinearLight if self.depth == PixelDepth::U16 => {
                if s < midpoint {
                    return Ok((b - self.rounded((m - 2 * s) * self.fill)).max(0));
                }
                return Ok((b + self.rounded(2 * (s - midpoint) * self.fill)).min(m));
            }
            BlendMode::PinLight if self.depth == PixelDepth::U16 => {
                if s < midpoint {
                    b.min(2 * s)
                } else {
                    b.max(2 * (s - midpoint))
                }
            }
            BlendMode::Difference if self.depth == PixelDepth::U8 => {
                return Ok((b - self.rounded(s * self.fill)).abs());
            }
            BlendMode::Difference => (b - s).abs(),
            BlendMode::Exclusion if self.depth == PixelDepth::U8 => b + s - 2 * self.rounded(b * s),
            BlendMode::Subtract => (b - s).max(0),
            BlendMode::Divide => {
                if s == 0 {
                    if b == 0 {
                        0
                    } else {
                        m
                    }
                } else {
                    ((b * m + s / 2) / s).min(m)
                }
            }
            _ => return Err("Unsupported integer Knockout blend mode"),
        };
        Ok(self.mixed(b, blended, self.fill))
    }
}

/// Photoshop-expanded opacity byte rounding for linear RGB32F Knockout.
#[inline]
fn rgb32_expanded_opacity(opacity: f32, opaque: bool) -> f32 {
    let byte = (unit(opacity) * 255.0).round();
    if opaque && byte == 255.0 {
        1.0
    } else {
        byte * (1.0f32 / 255.0)
    }
}

fn paint_integer_knockout(
    target: Pixel,
    source: Pixel,
    blend_mode: BlendMode,
    fill: i32,
    depth: PixelDepth,
) -> Result<Pixel, &'static str> {
    if blend_mode == BlendMode::Normal || target.a <= 0.0 || fill <= 0 {
        return Ok(integer_normal_composite(target, source, fill, depth));
    }
    let blend = IntegerKnockoutBlend { depth, fill };
    let m = blend.maximum();
    let target_alpha = ps_working_from_f32(target.a, depth);
    let overlap = blend.rounded(target_alpha * fill);
    let source_only = fill - overlap;
    let alpha = target_alpha + source_only;
    if alpha <= 0 {
        return Ok(Pixel::TRANSPARENT_WHITE);
    }
    let uncovered_weight = ((source_only * m + alpha / 2) / alpha).min(m);
    let b = [
        ps_working_from_f32(target.r, depth),
        ps_working_from_f32(target.g, depth),
        ps_working_from_f32(target.b, depth),
    ];
    let s = [
        ps_working_from_f32(source.r, depth),
        ps_working_from_f32(source.g, depth),
        ps_working_from_f32(source.b, depth),
    ];
    let opaque = if blend_mode == BlendMode::DarkerColor || blend_mode == BlendMode::LighterColor {
        let base_l = ps_working_luma_int(b[0], b[1], b[2]);
        let top_l = ps_working_luma_int(s[0], s[1], s[2]);
        let source_wins = if blend_mode == BlendMode::DarkerColor {
            top_l < base_l
        } else {
            top_l > base_l
        };
        if source_wins {
            [
                blend.mixed(b[0], s[0], fill),
                blend.mixed(b[1], s[1], fill),
                blend.mixed(b[2], s[2], fill),
            ]
        } else {
            b
        }
    } else {
        [
            blend.opaque(blend_mode, b[0], s[0])?,
            blend.opaque(blend_mode, b[1], s[1])?,
            blend.opaque(blend_mode, b[2], s[2])?,
        ]
    };

    let ch = |covered: i32, uncovered: i32| -> f32 {
        ps_normalized_from_working(blend.mixed(covered, uncovered, uncovered_weight), depth)
    };
    Ok(Pixel::new(
        ch(opaque[0], s[0]),
        ch(opaque[1], s[1]),
        ch(opaque[2], s[2]),
        ps_normalized_from_working(alpha, depth),
    ))
}

fn paint_float_knockout(
    target: Pixel,
    source: Pixel,
    blend_mode: BlendMode,
    fill: f32,
    target_opaque: bool,
    has_revealed_color: bool,
) -> Result<Pixel, &'static str> {
    let coverage = rgb32_expanded_opacity(fill, target_opaque);
    if coverage <= 0.0 {
        return Ok(target);
    }
    if target.a == 0.0 && !has_revealed_color {
        return Ok(Pixel::new(source.r, source.g, source.b, coverage));
    }
    if blend_mode == BlendMode::Normal {
        if target_opaque {
            let keep = 1.0 - coverage;
            return Ok(Pixel::new(
                source.r.mul_add(coverage, target.r * keep),
                source.g.mul_add(coverage, target.g * keep),
                source.b.mul_add(coverage, target.b * keep),
                1.0,
            ));
        }
        let alpha = (target.a + coverage).mul_add(1.0, -target.a * coverage);
        if alpha <= 0.0 {
            return Ok(Pixel::TRANSPARENT_WHITE);
        }
        let ratio = unit(coverage / alpha);
        return Ok(Pixel::new(
            (source.r - target.r).mul_add(ratio, target.r),
            (source.g - target.g).mul_add(ratio, target.g),
            (source.b - target.b).mul_add(ratio, target.b),
            alpha,
        ));
    }

    let opaque_fill = rgb32_expanded_opacity(fill, true);
    let alpha = if target_opaque {
        1.0
    } else {
        (target.a + coverage).mul_add(1.0, -target.a * coverage)
    };
    let uncovered_weight = if fill == 1.0 {
        1.0 - target.a
    } else {
        unit((alpha - target.a) / alpha)
    };

    if blend_mode == BlendMode::DarkerColor || blend_mode == BlendMode::LighterColor {
        let base_l = ps_working_luma_f32_exact(target);
        let top_l = ps_working_luma_f32_exact(source);
        let source_wins = if blend_mode == BlendMode::DarkerColor {
            top_l < base_l
        } else {
            top_l > base_l
        };
        let whole_fill = rgb32_expanded_opacity(fill, false);
        let wc = |b: f32, s: f32| -> f32 {
            let opq = if source_wins {
                b + (s - b) * whole_fill
            } else {
                b
            };
            (s - opq).mul_add(uncovered_weight, opq)
        };
        return Ok(Pixel::new(
            wc(target.r, source.r),
            wc(target.g, source.g),
            wc(target.b, source.b),
            alpha,
        ));
    }

    let ch = |b: f32, s: f32| -> Result<f32, &'static str> {
        let opq = match blend_mode {
            BlendMode::Darken => b.min(s).mul_add(opaque_fill, b * (1.0 - opaque_fill)),
            BlendMode::Multiply => b * s.mul_add(opaque_fill, 1.0 - opaque_fill),
            BlendMode::Lighten => b.max(s).mul_add(opaque_fill, b * (1.0 - opaque_fill)),
            BlendMode::LinearDodge => s.mul_add(opaque_fill, b),
            BlendMode::Difference => (b - s).abs().mul_add(opaque_fill, b * (1.0 - opaque_fill)),
            BlendMode::Subtract => (b - s).mul_add(opaque_fill, b * (1.0 - opaque_fill)),
            _ => return Err("Unsupported RGB32 Knockout blend mode"),
        };
        Ok((s - opq).mul_add(uncovered_weight, opq))
    };

    Ok(Pixel::new(
        ch(target.r, source.r)?,
        ch(target.g, source.g)?,
        ch(target.b, source.b)?,
        alpha,
    ))
}

/// Evaluates one pixel of Photoshop Shallow or Deep Knockout at `depth` (`U8`, `U16`, or linear `F32`).
#[allow(clippy::too_many_arguments)]
pub fn composite_knockout_pixel(
    before: Pixel,
    source: Pixel,
    revealed: Option<Pixel>,
    blend_mode: BlendMode,
    opacity: f32,
    fill: f32,
    target_opaque: bool,
    depth: PixelDepth,
) -> Result<Option<Pixel>, &'static str> {
    if source.a <= 0.0 || opacity <= 0.0 {
        return Ok(None);
    }
    let target = revealed.unwrap_or(Pixel::TRANSPARENT_WHITE);
    if depth == PixelDepth::F32 {
        let weight = unit(source.a) * rgb32_expanded_opacity(opacity, false);
        let painted = paint_float_knockout(
            target,
            source,
            blend_mode,
            fill,
            target_opaque,
            revealed.is_some(),
        )?;
        let (right, alpha) = if fill == 1.0 && blend_mode != BlendMode::Normal && !target_opaque {
            (weight, (before.a + weight).mul_add(1.0, -before.a * weight))
        } else {
            let r = painted.a * weight;
            (r, before.a.mul_add(1.0 - weight, r))
        };
        if alpha <= 0.0 {
            return Ok(Some(Pixel::TRANSPARENT_WHITE));
        }
        let result = if weight == 1.0 && fill > 0.0 && fill < 1.0 {
            painted
        } else {
            let ratio = unit(right / alpha);
            Pixel::new(
                (painted.r - before.r).mul_add(ratio, before.r),
                (painted.g - before.g).mul_add(ratio, before.g),
                (painted.b - before.b).mul_add(ratio, before.b),
                alpha,
            )
        };
        if !result.is_finite() {
            return Err("Knockout blend exceeds floating-point range");
        }
        return Ok(Some(result));
    }

    let m = depth.working_max();
    let half = m / 2;
    let op_work = ps_opacity_working(opacity, depth);
    let weight = (ps_working_from_f32(source.a, depth) * op_work + half) / m;
    let fill_work = ps_opacity_working(fill, depth);
    let painted = paint_integer_knockout(target, source, blend_mode, fill_work, depth)?;
    if depth == PixelDepth::U16 && blend_mode != BlendMode::Normal && fill_work == 32_768 {
        return Ok(Some(integer_normal_composite(
            before, painted, weight, depth,
        )));
    }
    Ok(Some(attenuate_pass_through(before, painted, weight, depth)))
}
