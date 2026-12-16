//! Advanced layer blending options: Photoshop `Blend If`, Shallow/Deep `Knockout`,
//! `Fill Opacity`, RGB channel restrictions, and pixel/vector mask properties.

use crate::color::{BlendMode, PixelDepth};

/// Channel selector for Photoshop `Blend If` ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlendIfChannel {
    Gray,
    Red,
    Green,
    Blue,
}

impl BlendIfChannel {
    pub const ALL: [Self; 4] = [Self::Gray, Self::Red, Self::Green, Self::Blue];
}

/// The two split halves of the black and white `Blend If` sliders in the PSD `0..=255` domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlendIfRange {
    pub black_start: u8,
    pub black_end: u8,
    pub white_start: u8,
    pub white_end: u8,
}

impl Default for BlendIfRange {
    fn default() -> Self {
        Self::FULL
    }
}

impl BlendIfRange {
    pub const FULL: Self = Self {
        black_start: 0,
        black_end: 0,
        white_start: 255,
        white_end: 255,
    };

    pub const fn new(black_start: u8, black_end: u8, white_start: u8, white_end: u8) -> Self {
        Self {
            black_start,
            black_end,
            white_start,
            white_end,
        }
    }

    pub const fn is_full(self) -> bool {
        self.black_start == 0
            && self.black_end == 0
            && self.white_start == 255
            && self.white_end == 255
    }

    pub fn validate(self) -> Result<(), &'static str> {
        if self.black_start <= self.black_end
            && self.black_end <= self.white_start
            && self.white_start <= self.white_end
        {
            Ok(())
        } else {
            Err("Blend If range endpoints must be in ascending order")
        }
    }
}

/// Pair of `This Layer` and `Underlying Layer` ranges for one Blend If channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BlendIfBand {
    pub this_layer: BlendIfRange,
    pub underlying_layer: BlendIfRange,
}

impl BlendIfBand {
    pub const FULL: Self = Self {
        this_layer: BlendIfRange::FULL,
        underlying_layer: BlendIfRange::FULL,
    };

    pub const fn is_full(self) -> bool {
        self.this_layer.is_full() && self.underlying_layer.is_full()
    }
}

/// Per-layer Photoshop `Blend If` settings across Gray, Red, Green, and Blue channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BlendIfSettings {
    pub gray: Option<BlendIfBand>,
    pub red: Option<BlendIfBand>,
    pub green: Option<BlendIfBand>,
    pub blue: Option<BlendIfBand>,
}

impl BlendIfSettings {
    pub const fn band(&self, channel: BlendIfChannel) -> BlendIfBand {
        let opt = match channel {
            BlendIfChannel::Gray => self.gray,
            BlendIfChannel::Red => self.red,
            BlendIfChannel::Green => self.green,
            BlendIfChannel::Blue => self.blue,
        };
        match opt {
            Some(b) => b,
            None => BlendIfBand::FULL,
        }
    }

    pub fn set_band(&mut self, channel: BlendIfChannel, band: BlendIfBand) {
        let stored = if band.is_full() { None } else { Some(band) };
        match channel {
            BlendIfChannel::Gray => self.gray = stored,
            BlendIfChannel::Red => self.red = stored,
            BlendIfChannel::Green => self.green = stored,
            BlendIfChannel::Blue => self.blue = stored,
        }
    }

    pub fn is_default(&self) -> bool {
        BlendIfChannel::ALL
            .into_iter()
            .all(|ch| self.band(ch).is_full())
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        for ch in BlendIfChannel::ALL {
            let band = self.band(ch);
            band.this_layer.validate()?;
            band.underlying_layer.validate()?;
        }
        Ok(())
    }
}

/// Photoshop Knockout boundary (`Shallow`: group base; `Deep`: Background or transparency).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayerKnockout {
    Shallow,
    Deep,
}

impl LayerKnockout {
    pub const fn psd_value(self) -> u8 {
        match self {
            Self::Shallow => 1,
            Self::Deep => 2,
        }
    }

    pub const fn from_psd_value(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Shallow),
            2 => Some(Self::Deep),
            _ => None,
        }
    }

    /// Qualified Knockout blend modes per bit depth matching Photato Build 1089.
    pub fn supported_blend_modes(depth: PixelDepth) -> &'static [BlendMode] {
        match depth {
            PixelDepth::U8 => &[
                BlendMode::Normal,
                BlendMode::Darken,
                BlendMode::Multiply,
                BlendMode::ColorBurn,
                BlendMode::LinearBurn,
                BlendMode::DarkerColor,
                BlendMode::Lighten,
                BlendMode::Screen,
                BlendMode::ColorDodge,
                BlendMode::LinearDodge,
                BlendMode::LighterColor,
                BlendMode::Overlay,
                BlendMode::HardLight,
                BlendMode::Difference,
                BlendMode::Exclusion,
                BlendMode::Subtract,
                BlendMode::Divide,
            ],
            PixelDepth::U16 => &[
                BlendMode::Normal,
                BlendMode::Darken,
                BlendMode::Multiply,
                BlendMode::ColorBurn,
                BlendMode::LinearBurn,
                BlendMode::DarkerColor,
                BlendMode::Lighten,
                BlendMode::Screen,
                BlendMode::ColorDodge,
                BlendMode::LinearDodge,
                BlendMode::LighterColor,
                BlendMode::Overlay,
                BlendMode::HardLight,
                BlendMode::VividLight,
                BlendMode::LinearLight,
                BlendMode::PinLight,
                BlendMode::Difference,
                BlendMode::Subtract,
                BlendMode::Divide,
            ],
            PixelDepth::F32 => &[
                BlendMode::Normal,
                BlendMode::Darken,
                BlendMode::Multiply,
                BlendMode::DarkerColor,
                BlendMode::Lighten,
                BlendMode::LinearDodge,
                BlendMode::LighterColor,
                BlendMode::Difference,
                BlendMode::Subtract,
            ],
        }
    }
}

/// Per-channel RGB write restrictions (`R`, `G`, `B` checkboxes in Photoshop Blending Options).
/// When a channel bit is `true`, that channel is **kept from backdrop** (restricted from writing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ChannelRestrictions {
    pub keep_red: bool,
    pub keep_green: bool,
    pub keep_blue: bool,
}

impl ChannelRestrictions {
    pub const NONE: Self = Self {
        keep_red: false,
        keep_green: false,
        keep_blue: false,
    };

    #[inline]
    pub const fn is_restricted(self) -> bool {
        self.keep_red || self.keep_green || self.keep_blue
    }
}

/// Mask evaluation parameters matching Photoshop Properties panel (`Density`, `Feather`, `Invert`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaskProperties {
    pub enabled: bool,
    pub inverted: bool,
    /// `0.0..=1.0` (`1.0` = full mask strength, `0.0` = mask transparent/bypassed).
    pub density: f32,
    /// Gaussian feather radius in pixels (`>= 0.0`).
    pub feather: f32,
}

impl Default for MaskProperties {
    fn default() -> Self {
        Self {
            enabled: true,
            inverted: false,
            density: 1.0,
            feather: 0.0,
        }
    }
}

/// Advanced blending options attached to any layer.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerBlendingOptions {
    /// Fill Opacity (`0.0..=1.0`), distinct from overall Layer Opacity for Knockout and Layer Styles.
    pub fill_opacity: f32,
    /// Optional Shallow or Deep Knockout boundary.
    pub knockout: Option<LayerKnockout>,
    /// Optional `Blend If` split-slider settings.
    pub blend_if: Option<BlendIfSettings>,
    /// Optional RGB channel write restrictions.
    pub restricted_channels: ChannelRestrictions,
    /// PSD `infx` tag: Blend Interior Effects as Group.
    pub blend_interior_as_group: bool,
    /// PSD `clbl` tag: Blend Clipped Layers as Group.
    pub blend_clipped_as_group: bool,
}

impl Default for LayerBlendingOptions {
    fn default() -> Self {
        Self {
            fill_opacity: 1.0,
            knockout: None,
            blend_if: None,
            restricted_channels: ChannelRestrictions::NONE,
            blend_interior_as_group: false,
            blend_clipped_as_group: true,
        }
    }
}
