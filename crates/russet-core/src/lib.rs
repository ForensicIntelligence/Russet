//! Core document model and RGBA8 pixel surface for Russet (Photato on Rust).

/// Photato/Russet calibration mode matching `X-Photato-Engine-Mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineMode {
    Photoshop2026Calibrated,
    Native,
}

/// Straight-alpha RGBA8 pixel surface (row-major, 4 bytes per pixel).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Surface {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Surface {
    /// Creates a transparent RGBA8 surface of `width x height` pixels.
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .expect("surface dimensions overflow");
        Self {
            width,
            height,
            data: vec![0u8; len],
        }
    }

    /// Creates a surface from an existing RGBA8 buffer.
    pub fn from_rgba8(width: u32, height: u32, data: Vec<u8>) -> Result<Self, &'static str> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or("surface dimensions overflow")?;
        if data.len() != expected {
            return Err("buffer length does not match width * height * 4");
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    /// Creates a solid-color RGBA8 surface.
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let mut s = Self::new(width, height);
        for px in s.data.chunks_exact_mut(4) {
            px.copy_from_slice(&rgba);
        }
        s
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub fn pixel_count(&self) -> usize {
        (self.width as usize) * (self.height as usize)
    }

    #[inline]
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    #[inline]
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    #[inline]
    pub fn get_pixel(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(x < self.width && y < self.height, "pixel out of bounds");
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        [
            self.data[idx],
            self.data[idx + 1],
            self.data[idx + 2],
            self.data[idx + 3],
        ]
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        assert!(x < self.width && y < self.height, "pixel out of bounds");
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        self.data[idx..idx + 4].copy_from_slice(&rgba);
    }
}

/// Photoshop-compatible blend modes (foundation subset expanding to all 27).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendMode {
    Normal,
    Multiply,
    Screen,
    Overlay,
}

/// Minimal raster layer descriptor for Russet's document stack.
#[derive(Debug, Clone)]
pub struct Layer {
    pub name: String,
    pub visible: bool,
    pub opacity: f32,
    pub blend_mode: BlendMode,
    pub surface: Surface,
}

impl Layer {
    pub fn new(name: impl Into<String>, surface: Surface) -> Self {
        Self {
            name: name.into(),
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            surface,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_round_trip() {
        let mut s = Surface::filled(4, 3, [10, 20, 30, 255]);
        assert_eq!(s.pixel_count(), 12);
        assert_eq!(s.get_pixel(2, 1), [10, 20, 30, 255]);
        s.set_pixel(2, 1, [200, 150, 100, 255]);
        assert_eq!(s.get_pixel(2, 1), [200, 150, 100, 255]);
    }
}
