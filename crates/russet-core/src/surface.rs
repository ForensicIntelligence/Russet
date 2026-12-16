//! Multi-depth, multi-mode dense `Surface` and copy-on-write sparse `PagedSurface` (`256×256` tiles).
//!
//! - `Surface` keeps packed `RGBA8` as a zero-copy fast path (`bytes()` / `bytes_mut()`) while also
//!   natively supporting `U16` (`0..=65535` stored / `0..=32768` Photoshop working grid), `F32` HDR,
//!   and native color modes (`Rgb`, `Grayscale`, `Cmyk`, `Lab`).
//! - `PagedSurface` stores `256×256` tiles behind `Arc<TileData>` for copy-on-write Undo history and
//!   sparse gigapixel canvases up to Photoshop's `300,000 × 300,000` maximum dimension.

use std::collections::HashMap;
use std::sync::Arc;

use rayon::prelude::*;

use crate::color::{
    linear_to_srgb, srgb_to_linear, unit, ColorEncoding, ColorMode, Pixel, PixelDepth,
};

/// Maximum canvas dimension matching Adobe Photoshop PSB (`300,000 px`).
pub const MAX_CANVAS_DIMENSION: u32 = 300_000;

/// Maximum dense single-buffer pixel count (`256 MP`) before requiring `PagedSurface`.
pub const MAX_DENSE_PIXELS: usize = 256 * 1024 * 1024;

/// Tile edge length in pixels for `PagedSurface`.
pub const TILE_SIZE: u32 = 256;

/// Backing storage for dense pixel surfaces.
#[derive(Debug, Clone, PartialEq)]
pub enum PixelStorage {
    /// Packed straight-alpha RGBA8 (`width * height * 4` bytes).
    Rgba8(Vec<u8>),
    /// Packed straight-alpha RGBA16 (`width * height * 4` `u16`s, stored in `0..=65535`).
    Rgba16(Vec<u16>),
    /// Packed straight-alpha RGBA32F (`width * height * 4` `f32`s, unclamped for linear HDR).
    Rgba32F(Vec<f32>),
}

/// Optional native non-RGB process plane storage (`Grayscale`, `CMYK`, `Lab`) in `0.0..=1.0` per channel.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeChannelPlanes {
    pub mode: ColorMode,
    pub channels: usize,
    /// Interleaved `width * height * channels` samples (`0.0..=1.0`).
    pub data: Vec<f32>,
}

/// Dense multi-depth pixel surface (straight-alpha RGBA working buffer + optional native color planes).
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    width: u32,
    height: u32,
    depth: PixelDepth,
    color_mode: ColorMode,
    color_encoding: ColorEncoding,
    storage: PixelStorage,
    native_planes: Option<NativeChannelPlanes>,
}

impl Surface {
    /// Creates a transparent `RGBA8` surface of `width x height` pixels.
    pub fn new(width: u32, height: u32) -> Self {
        Self::new_with_depth(width, height, PixelDepth::U8, ColorEncoding::SRgb)
    }

    /// Creates a transparent surface at the requested bit depth and color encoding.
    pub fn new_with_depth(
        width: u32,
        height: u32,
        depth: PixelDepth,
        color_encoding: ColorEncoding,
    ) -> Self {
        let pixels = (width as usize)
            .checked_mul(height as usize)
            .expect("surface dimensions overflow");
        assert!(
            pixels <= MAX_DENSE_PIXELS,
            "surface exceeds MAX_DENSE_PIXELS; use PagedSurface"
        );
        let samples = pixels.checked_mul(4).expect("sample count overflow");
        let storage = match depth {
            PixelDepth::U8 => PixelStorage::Rgba8(vec![0u8; samples]),
            PixelDepth::U16 => PixelStorage::Rgba16(vec![0u16; samples]),
            PixelDepth::F32 => PixelStorage::Rgba32F(vec![0.0f32; samples]),
        };
        Self {
            width,
            height,
            depth,
            color_mode: ColorMode::Rgb,
            color_encoding,
            storage,
            native_planes: None,
        }
    }

    /// Creates an `RGBA8` surface from an existing byte buffer.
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
            depth: PixelDepth::U8,
            color_mode: ColorMode::Rgb,
            color_encoding: ColorEncoding::SRgb,
            storage: PixelStorage::Rgba8(data),
            native_planes: None,
        })
    }

    /// Creates an `RGBA16` surface (`0..=65535` stored per channel).
    pub fn from_rgba16(width: u32, height: u32, data: Vec<u16>) -> Result<Self, &'static str> {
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
            depth: PixelDepth::U16,
            color_mode: ColorMode::Rgb,
            color_encoding: ColorEncoding::SRgb,
            storage: PixelStorage::Rgba16(data),
            native_planes: None,
        })
    }

    /// Creates an `RGBA32F` surface (defaults to `LinearRgb` HDR encoding).
    pub fn from_rgba32f(
        width: u32,
        height: u32,
        data: Vec<f32>,
        color_encoding: ColorEncoding,
    ) -> Result<Self, &'static str> {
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
            depth: PixelDepth::F32,
            color_mode: ColorMode::Rgb,
            color_encoding,
            storage: PixelStorage::Rgba32F(data),
            native_planes: None,
        })
    }

    /// Creates a solid-color `RGBA8` surface.
    pub fn filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let mut s = Self::new(width, height);
        for px in s.bytes_mut().chunks_exact_mut(4) {
            px.copy_from_slice(&rgba);
        }
        s
    }

    /// Creates a solid-color surface at any depth.
    pub fn filled_pixel(
        width: u32,
        height: u32,
        depth: PixelDepth,
        color_encoding: ColorEncoding,
        pixel: Pixel,
    ) -> Self {
        let mut s = Self::new_with_depth(width, height, depth, color_encoding);
        match &mut s.storage {
            PixelStorage::Rgba8(buf) => {
                let p = pixel.to_rgba8();
                for chunk in buf.chunks_exact_mut(4) {
                    chunk.copy_from_slice(&p);
                }
            }
            PixelStorage::Rgba16(buf) => {
                let p = pixel.to_rgba16();
                for chunk in buf.chunks_exact_mut(4) {
                    chunk.copy_from_slice(&p);
                }
            }
            PixelStorage::Rgba32F(buf) => {
                let p = [pixel.r, pixel.g, pixel.b, pixel.a];
                for chunk in buf.chunks_exact_mut(4) {
                    chunk.copy_from_slice(&p);
                }
            }
        }
        s
    }

    #[inline]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub const fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub const fn depth(&self) -> PixelDepth {
        self.depth
    }

    #[inline]
    pub const fn color_mode(&self) -> ColorMode {
        self.color_mode
    }

    #[inline]
    pub const fn color_encoding(&self) -> ColorEncoding {
        self.color_encoding
    }

    #[inline]
    pub const fn pixel_count(&self) -> usize {
        (self.width as usize) * (self.height as usize)
    }

    /// Estimated RAM footprint in bytes (used by the RAM-scaled Undo history budget).
    pub fn byte_size(&self) -> usize {
        let primary = match &self.storage {
            PixelStorage::Rgba8(v) => v.len(),
            PixelStorage::Rgba16(v) => v.len() * 2,
            PixelStorage::Rgba32F(v) => v.len() * 4,
        };
        let planes = self
            .native_planes
            .as_ref()
            .map_or(0, |p| p.data.len() * std::mem::size_of::<f32>());
        primary + planes
    }

    /// Attaches native Grayscale / CMYK / Lab planes alongside the display RGBA buffer.
    pub fn set_native_planes(&mut self, planes: NativeChannelPlanes) -> Result<(), &'static str> {
        let expected = self.pixel_count() * planes.channels;
        if planes.data.len() != expected || planes.channels != planes.mode.color_channels() {
            return Err("native channel plane dimensions mismatch");
        }
        self.color_mode = planes.mode;
        self.native_planes = Some(planes);
        Ok(())
    }

    #[inline]
    pub fn native_planes(&self) -> Option<&NativeChannelPlanes> {
        self.native_planes.as_ref()
    }

    #[inline]
    pub fn storage(&self) -> &PixelStorage {
        &self.storage
    }

    #[inline]
    pub fn storage_mut(&mut self) -> &mut PixelStorage {
        &mut self.storage
    }

    /// Zero-copy RGBA8 byte slice (panics if surface depth is not `U8`).
    #[inline]
    pub fn bytes(&self) -> &[u8] {
        match &self.storage {
            PixelStorage::Rgba8(v) => v,
            _ => panic!("bytes() requires PixelDepth::U8 surface; use to_rgba8_vec() or storage()"),
        }
    }

    /// Zero-copy mutable RGBA8 byte slice (panics if surface depth is not `U8`).
    #[inline]
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        match &mut self.storage {
            PixelStorage::Rgba8(v) => v,
            _ => panic!("bytes_mut() requires PixelDepth::U8 surface"),
        }
    }

    /// Zero-copy RGBA16 slice if depth is `U16`.
    #[inline]
    pub fn u16_slice(&self) -> Option<&[u16]> {
        match &self.storage {
            PixelStorage::Rgba16(v) => Some(v),
            _ => None,
        }
    }

    /// Zero-copy mutable RGBA16 slice if depth is `U16`.
    #[inline]
    pub fn u16_slice_mut(&mut self) -> Option<&mut [u16]> {
        match &mut self.storage {
            PixelStorage::Rgba16(v) => Some(v),
            _ => None,
        }
    }

    /// Zero-copy RGBA32F slice if depth is `F32`.
    #[inline]
    pub fn f32_slice(&self) -> Option<&[f32]> {
        match &self.storage {
            PixelStorage::Rgba32F(v) => Some(v),
            _ => None,
        }
    }

    /// Zero-copy mutable RGBA32F slice if depth is `F32`.
    #[inline]
    pub fn f32_slice_mut(&mut self) -> Option<&mut [f32]> {
        match &mut self.storage {
            PixelStorage::Rgba32F(v) => Some(v),
            _ => None,
        }
    }

    /// Reads an `RGBA8` pixel at `(x, y)` (converts on the fly if depth is `U16`/`F32`).
    #[inline]
    pub fn get_pixel(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(x < self.width && y < self.height, "pixel out of bounds");
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        match &self.storage {
            PixelStorage::Rgba8(v) => [v[idx], v[idx + 1], v[idx + 2], v[idx + 3]],
            PixelStorage::Rgba16(_) | PixelStorage::Rgba32F(_) => {
                self.get_pixel_f32(x, y).to_rgba8()
            }
        }
    }

    /// Writes an `RGBA8` pixel at `(x, y)`.
    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        assert!(x < self.width && y < self.height, "pixel out of bounds");
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        match &mut self.storage {
            PixelStorage::Rgba8(v) => v[idx..idx + 4].copy_from_slice(&rgba),
            PixelStorage::Rgba16(_) | PixelStorage::Rgba32F(_) => {
                self.set_pixel_f32(x, y, Pixel::from_rgba8(rgba));
            }
        }
    }

    /// Reads a normalized `Pixel` at `(x, y)` in the surface's stored encoding.
    #[inline]
    pub fn get_pixel_f32(&self, x: u32, y: u32) -> Pixel {
        assert!(x < self.width && y < self.height, "pixel out of bounds");
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        match &self.storage {
            PixelStorage::Rgba8(v) => {
                Pixel::from_rgba8([v[idx], v[idx + 1], v[idx + 2], v[idx + 3]])
            }
            PixelStorage::Rgba16(v) => {
                Pixel::from_rgba16([v[idx], v[idx + 1], v[idx + 2], v[idx + 3]])
            }
            PixelStorage::Rgba32F(v) => Pixel::new(v[idx], v[idx + 1], v[idx + 2], v[idx + 3]),
        }
    }

    /// Writes a `Pixel` at `(x, y)` in the surface's stored encoding.
    #[inline]
    pub fn set_pixel_f32(&mut self, x: u32, y: u32, p: Pixel) {
        assert!(x < self.width && y < self.height, "pixel out of bounds");
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        match &mut self.storage {
            PixelStorage::Rgba8(v) => v[idx..idx + 4].copy_from_slice(&p.to_rgba8()),
            PixelStorage::Rgba16(v) => v[idx..idx + 4].copy_from_slice(&p.to_rgba16()),
            PixelStorage::Rgba32F(v) => v[idx..idx + 4].copy_from_slice(&[p.r, p.g, p.b, p.a]),
        }
    }

    /// Returns `true` if every pixel in the surface has full opacity (`alpha == 1.0`).
    pub fn is_opaque(&self) -> bool {
        match &self.storage {
            PixelStorage::Rgba8(v) => v.chunks_exact(4).all(|px| px[3] == 255),
            PixelStorage::Rgba16(v) => v.chunks_exact(4).all(|px| px[3] == 65_535),
            PixelStorage::Rgba32F(v) => v.chunks_exact(4).all(|px| px[3] >= 1.0),
        }
    }

    /// Converts the surface in parallel (`rayon`) to the target bit depth and color encoding.
    pub fn converted(&self, target_depth: PixelDepth, target_encoding: ColorEncoding) -> Self {
        if self.depth == target_depth && self.color_encoding == target_encoding {
            return self.clone();
        }
        let n = self.pixel_count();
        let convert_transfer = |r: f32, g: f32, b: f32| -> (f32, f32, f32) {
            match (self.color_encoding, target_encoding) {
                (ColorEncoding::SRgb, ColorEncoding::LinearRgb) => {
                    (srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b))
                }
                (ColorEncoding::LinearRgb, ColorEncoding::SRgb) => {
                    (linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b))
                }
                _ => (r, g, b),
            }
        };

        let read_px = |i: usize| -> Pixel {
            let idx = i * 4;
            let p = match &self.storage {
                PixelStorage::Rgba8(v) => {
                    Pixel::from_rgba8([v[idx], v[idx + 1], v[idx + 2], v[idx + 3]])
                }
                PixelStorage::Rgba16(v) => {
                    Pixel::from_rgba16([v[idx], v[idx + 1], v[idx + 2], v[idx + 3]])
                }
                PixelStorage::Rgba32F(v) => Pixel::new(v[idx], v[idx + 1], v[idx + 2], v[idx + 3]),
            };
            let (r, g, b) = convert_transfer(p.r, p.g, p.b);
            Pixel::new(r, g, b, p.a)
        };

        let storage = match target_depth {
            PixelDepth::U8 => {
                let mut out = vec![0u8; n * 4];
                out.par_chunks_exact_mut(4)
                    .enumerate()
                    .for_each(|(i, dst)| {
                        dst.copy_from_slice(&read_px(i).to_rgba8());
                    });
                PixelStorage::Rgba8(out)
            }
            PixelDepth::U16 => {
                let mut out = vec![0u16; n * 4];
                out.par_chunks_exact_mut(4)
                    .enumerate()
                    .for_each(|(i, dst)| {
                        dst.copy_from_slice(&read_px(i).to_rgba16());
                    });
                PixelStorage::Rgba16(out)
            }
            PixelDepth::F32 => {
                let mut out = vec![0.0f32; n * 4];
                out.par_chunks_exact_mut(4)
                    .enumerate()
                    .for_each(|(i, dst)| {
                        let p = read_px(i);
                        dst.copy_from_slice(&[p.r, p.g, p.b, p.a]);
                    });
                PixelStorage::Rgba32F(out)
            }
        };

        Self {
            width: self.width,
            height: self.height,
            depth: target_depth,
            color_mode: self.color_mode,
            color_encoding: target_encoding,
            storage,
            native_planes: self.native_planes.clone(),
        }
    }

    /// Extracts a packed `RGBA8` vector (zero-allocation clone for `U8`, parallel conversion otherwise).
    pub fn to_rgba8_vec(&self) -> Vec<u8> {
        match &self.storage {
            PixelStorage::Rgba8(v) => v.clone(),
            _ => match self.converted(PixelDepth::U8, ColorEncoding::SRgb).storage {
                PixelStorage::Rgba8(v) => v,
                _ => unreachable!(),
            },
        }
    }
}

/// Coordinates of a `256×256` tile in a `PagedSurface`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileCoord {
    pub tx: u32,
    pub ty: u32,
}

/// Copy-on-write sparse tiled surface supporting canvases up to `300,000 × 300,000` pixels.
/// Unallocated tiles implicitly evaluate to `default_pixel` at zero memory cost.
#[derive(Debug, Clone, PartialEq)]
pub struct PagedSurface {
    width: u32,
    height: u32,
    depth: PixelDepth,
    color_encoding: ColorEncoding,
    default_pixel: Pixel,
    tiles: HashMap<TileCoord, Arc<Surface>>,
}

impl PagedSurface {
    /// Creates an empty sparse tiled canvas up to `300,000 × 300,000` pixels.
    pub fn new(
        width: u32,
        height: u32,
        depth: PixelDepth,
        color_encoding: ColorEncoding,
        default_pixel: Pixel,
    ) -> Result<Self, &'static str> {
        if width == 0
            || height == 0
            || width > MAX_CANVAS_DIMENSION
            || height > MAX_CANVAS_DIMENSION
        {
            return Err("canvas dimensions out of supported 1..=300000 range");
        }
        Ok(Self {
            width,
            height,
            depth,
            color_encoding,
            default_pixel,
            tiles: HashMap::new(),
        })
    }

    #[inline]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub const fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub const fn depth(&self) -> PixelDepth {
        self.depth
    }

    #[inline]
    pub const fn color_encoding(&self) -> ColorEncoding {
        self.color_encoding
    }

    #[inline]
    pub const fn default_pixel(&self) -> Pixel {
        self.default_pixel
    }

    /// Number of explicitly materialized `256×256` tiles currently stored in memory.
    #[inline]
    pub fn resident_tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// Total memory footprint of resident tiles in bytes.
    pub fn byte_size(&self) -> usize {
        self.tiles.values().map(|t| t.byte_size()).sum()
    }

    #[inline]
    fn tile_dimensions(&self, coord: TileCoord) -> (u32, u32) {
        let x0 = coord.tx * TILE_SIZE;
        let y0 = coord.ty * TILE_SIZE;
        let tw = TILE_SIZE.min(self.width.saturating_sub(x0));
        let th = TILE_SIZE.min(self.height.saturating_sub(y0));
        (tw, th)
    }

    /// Reads any pixel across the sparse canvas (`O(1)` hash lookup; returns `default_pixel` for implicit tiles).
    pub fn get_pixel_f32(&self, x: u32, y: u32) -> Pixel {
        assert!(
            x < self.width && y < self.height,
            "paged pixel out of bounds"
        );
        let coord = TileCoord {
            tx: x / TILE_SIZE,
            ty: y / TILE_SIZE,
        };
        match self.tiles.get(&coord) {
            Some(tile) => tile.get_pixel_f32(x % TILE_SIZE, y % TILE_SIZE),
            None => self.default_pixel,
        }
    }

    /// Writes a pixel using copy-on-write (`Arc::make_mut`), materializing only the touched `256×256` tile.
    pub fn set_pixel_f32(&mut self, x: u32, y: u32, pixel: Pixel) {
        assert!(
            x < self.width && y < self.height,
            "paged pixel out of bounds"
        );
        let coord = TileCoord {
            tx: x / TILE_SIZE,
            ty: y / TILE_SIZE,
        };
        let (tw, th) = self.tile_dimensions(coord);
        let depth = self.depth;
        let enc = self.color_encoding;
        let fill = self.default_pixel;
        let tile = self
            .tiles
            .entry(coord)
            .or_insert_with(|| Arc::new(Surface::filled_pixel(tw, th, depth, enc, fill)));
        Arc::make_mut(tile).set_pixel_f32(x % TILE_SIZE, y % TILE_SIZE, pixel);
    }

    /// Returns a dense cropped `Surface` for the given canvas sub-rectangle (`w x h` at `(rx, ry)`).
    pub fn extract_region(
        &self,
        rx: u32,
        ry: u32,
        rw: u32,
        rh: u32,
    ) -> Result<Surface, &'static str> {
        if rx.saturating_add(rw) > self.width || ry.saturating_add(rh) > self.height {
            return Err("extract_region exceeds PagedSurface bounds");
        }
        let mut out =
            Surface::filled_pixel(rw, rh, self.depth, self.color_encoding, self.default_pixel);
        let tx0 = rx / TILE_SIZE;
        let ty0 = ry / TILE_SIZE;
        let tx1 = (rx + rw).saturating_sub(1) / TILE_SIZE;
        let ty1 = (ry + rh).saturating_sub(1) / TILE_SIZE;
        if rw == 0 || rh == 0 {
            return Ok(out);
        }
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                let coord = TileCoord { tx, ty };
                let Some(tile) = self.tiles.get(&coord) else {
                    continue;
                };
                let tile_x0 = tx * TILE_SIZE;
                let tile_y0 = ty * TILE_SIZE;
                let x_start = rx.max(tile_x0);
                let y_start = ry.max(tile_y0);
                let x_end = (rx + rw).min(tile_x0 + tile.width());
                let y_end = (ry + rh).min(tile_y0 + tile.height());
                for y in y_start..y_end {
                    for x in x_start..x_end {
                        let p = tile.get_pixel_f32(x - tile_x0, y - tile_y0);
                        out.set_pixel_f32(x - rx, y - ry, p);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Converts a dense `Surface` into a `PagedSurface` (eliding tiles that match `default_pixel`).
    pub fn from_dense(surface: &Surface, default_pixel: Pixel) -> Result<Self, &'static str> {
        let mut paged = Self::new(
            surface.width(),
            surface.height(),
            surface.depth(),
            surface.color_encoding(),
            default_pixel,
        )?;
        let tiles_x = surface.width().div_ceil(TILE_SIZE);
        let tiles_y = surface.height().div_ceil(TILE_SIZE);
        for ty in 0..tiles_y {
            for tx in 0..tiles_x {
                let x0 = tx * TILE_SIZE;
                let y0 = ty * TILE_SIZE;
                let tw = TILE_SIZE.min(surface.width() - x0);
                let th = TILE_SIZE.min(surface.height() - y0);
                let mut any_diff = false;
                let mut tile =
                    Surface::new_with_depth(tw, th, surface.depth(), surface.color_encoding());
                for y in 0..th {
                    for x in 0..tw {
                        let p = surface.get_pixel_f32(x0 + x, y0 + y);
                        if !p.has_same_bits(default_pixel) {
                            any_diff = true;
                        }
                        tile.set_pixel_f32(x, y, p);
                    }
                }
                if any_diff {
                    paged.tiles.insert(TileCoord { tx, ty }, Arc::new(tile));
                }
            }
        }
        Ok(paged)
    }

    /// Materializes the full `PagedSurface` into a dense `Surface` (fails if larger than `MAX_DENSE_PIXELS`).
    pub fn to_dense(&self) -> Result<Surface, &'static str> {
        let pixels = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or("surface dimensions overflow")?;
        if pixels > MAX_DENSE_PIXELS {
            return Err("PagedSurface too large for dense materialization");
        }
        self.extract_region(0, 0, self.width, self.height)
    }
}

/// Ensures floating-point unit clamping helper stays reachable for callers converting buffers.
#[inline]
pub fn clamp_unit(v: f32) -> f32 {
    unit(v)
}
