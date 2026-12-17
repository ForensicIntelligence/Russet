//! Full non-destructive Smart Objects & Smart Filters data model (`LayerContent::SmartObject`),
//! matching Photoshop `SoLd` / `PlLd` / `lnk2` / `LnkE` and Smart Filter stacks.

use std::sync::Arc;

use crate::color::BlendMode;
use crate::document::Document;
use crate::surface::Surface;

/// 2D affine transform matrix `[a c tx; b d ty; 0 0 1]` preserving zero generation loss across
/// repeated non-destructive Smart Object Free Transforms.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AffineTransform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Default for AffineTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl AffineTransform {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub fn is_identity(&self) -> bool {
        (self.a - 1.0).abs() < 1e-6
            && self.b.abs() < 1e-6
            && self.c.abs() < 1e-6
            && (self.d - 1.0).abs() < 1e-6
            && self.tx.abs() < 1e-6
            && self.ty.abs() < 1e-6
    }

    pub fn translate(tx: f64, ty: f64) -> Self {
        Self {
            tx,
            ty,
            ..Self::IDENTITY
        }
    }

    pub fn scale(sx: f64, sy: f64) -> Self {
        Self {
            a: sx,
            d: sy,
            ..Self::IDENTITY
        }
    }

    pub fn rotate_deg(deg: f64) -> Self {
        let r = deg.to_radians();
        let (sin, cos) = r.sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Composes `self ∘ rhs` (applies `rhs` first, then `self`).
    pub fn concat(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            tx: self.a * rhs.tx + self.c * rhs.ty + self.tx,
            ty: self.b * rhs.tx + self.d * rhs.ty + self.ty,
        }
    }

    /// Maps point `(x, y)` forward through the transform.
    #[inline]
    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.tx,
            self.b * x + self.d * y + self.ty,
        )
    }

    /// Computes the inverse affine transform if non-singular.
    pub fn invert(self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let a = self.d * inv;
        let b = -self.b * inv;
        let c = -self.c * inv;
        let d = self.a * inv;
        let tx = -(a * self.tx + c * self.ty);
        let ty = -(b * self.tx + d * self.ty);
        Some(Self { a, b, c, d, tx, ty })
    }

    /// Returns the 4 transformed corners of rectangle `(0, 0)-(w, h)` (used by PSD `SoLd` warp quad).
    pub fn transformed_quad(self, w: f64, h: f64) -> [(f64, f64); 4] {
        [
            self.apply(0.0, 0.0),
            self.apply(w, 0.0),
            self.apply(w, h),
            self.apply(0.0, h),
        ]
    }
}

/// One non-destructive Smart Filter entry in a Smart Object's filter stack.
#[derive(Debug, Clone, PartialEq)]
pub struct SmartFilterEntry {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    /// Canonical filter command key (e.g. `"gaussian_blur"`, `"unsharp_mask"`, `"motion_blur"`, `"oil_paint"`).
    pub command: String,
    /// JSON object of filter parameters so any filter can be re-opened and re-edited live.
    pub params_json: String,
    pub blend_mode: BlendMode,
    pub opacity: f32,
}

impl SmartFilterEntry {
    pub fn new(
        id: u64,
        name: impl Into<String>,
        command: impl Into<String>,
        params_json: impl Into<String>,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            enabled: true,
            command: command.into(),
            params_json: params_json.into(),
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
        }
    }
}

/// Backing payload of a Smart Object.
#[derive(Debug, Clone, PartialEq)]
pub enum SmartObjectSource {
    /// Real nested multi-layer Russet `Document` (opened in its own tab via `Edit Contents`).
    EmbeddedDocument(Box<Document>),
    /// Pristine raster source surface (preserved untouched across transforms & Smart Filters).
    RasterSource(Arc<Surface>),
    /// Embedded original file bytes (PSD/PNG/JPEG/TIFF/PDF) kept lossless for `Export Contents` & PSD `LnkE`.
    EmbeddedBytes {
        format: String,
        bytes: Arc<Vec<u8>>,
        fallback_surface: Option<Arc<Surface>>,
    },
    /// External linked file reference (`Place Linked…`, `Relink…`, `Update Modified Content`).
    LinkedFile {
        path: String,
        last_modified_unix: u64,
        cached_surface: Option<Arc<Surface>>,
    },
}

/// Complete non-destructive Smart Object payload (`LayerContent::SmartObject`).
#[derive(Debug, Clone, PartialEq)]
pub struct SmartObjectData {
    pub source_name: String,
    pub source: SmartObjectSource,
    pub original_width: u32,
    pub original_height: u32,
    pub transform: AffineTransform,
    pub smart_filters: Vec<SmartFilterEntry>,
    pub smart_filters_enabled: bool,
    /// Optional Smart Filter mask (red channel = filter coverage).
    pub filter_mask: Option<Arc<Surface>>,
    pub filter_mask_enabled: bool,
    /// Optional Layer Comp name to activate inside an `EmbeddedDocument`.
    pub active_layer_comp: Option<String>,
    /// Optional cached rasterization of the raw source (before transform & Smart Filters).
    pub raster_cache: Option<Arc<Surface>>,
    next_filter_id: u64,
}

impl SmartObjectData {
    /// Wraps a pristine raster surface into a Smart Object.
    pub fn from_surface(name: impl Into<String>, surface: Surface) -> Self {
        let w = surface.width();
        let h = surface.height();
        let arc = Arc::new(surface);
        Self {
            source_name: name.into(),
            source: SmartObjectSource::RasterSource(arc.clone()),
            original_width: w,
            original_height: h,
            transform: AffineTransform::IDENTITY,
            smart_filters: Vec::new(),
            smart_filters_enabled: true,
            filter_mask: None,
            filter_mask_enabled: true,
            active_layer_comp: None,
            raster_cache: Some(arc),
            next_filter_id: 1,
        }
    }

    /// Wraps a nested multi-layer `Document` into a Smart Object.
    pub fn from_document(
        name: impl Into<String>,
        doc: Document,
        rendered: Option<Surface>,
    ) -> Self {
        let w = doc.width;
        let h = doc.height;
        Self {
            source_name: name.into(),
            source: SmartObjectSource::EmbeddedDocument(Box::new(doc)),
            original_width: w,
            original_height: h,
            transform: AffineTransform::IDENTITY,
            smart_filters: Vec::new(),
            smart_filters_enabled: true,
            filter_mask: None,
            filter_mask_enabled: true,
            active_layer_comp: None,
            raster_cache: rendered.map(Arc::new),
            next_filter_id: 1,
        }
    }

    /// Creates a Linked Smart Object referencing an external file path.
    pub fn from_linked_file(
        name: impl Into<String>,
        path: impl Into<String>,
        last_modified_unix: u64,
        surface: Surface,
    ) -> Self {
        let w = surface.width();
        let h = surface.height();
        let arc = Arc::new(surface);
        Self {
            source_name: name.into(),
            source: SmartObjectSource::LinkedFile {
                path: path.into(),
                last_modified_unix,
                cached_surface: Some(arc.clone()),
            },
            original_width: w,
            original_height: h,
            transform: AffineTransform::IDENTITY,
            smart_filters: Vec::new(),
            smart_filters_enabled: true,
            filter_mask: None,
            filter_mask_enabled: true,
            active_layer_comp: None,
            raster_cache: Some(arc),
            next_filter_id: 1,
        }
    }

    /// Appends a new Smart Filter to the stack and returns its allocated ID.
    pub fn add_smart_filter(
        &mut self,
        name: impl Into<String>,
        command: impl Into<String>,
        params_json: impl Into<String>,
    ) -> u64 {
        let id = self.next_filter_id;
        self.next_filter_id = self.next_filter_id.saturating_add(1);
        self.smart_filters
            .push(SmartFilterEntry::new(id, name, command, params_json));
        id
    }

    pub fn sync_next_filter_id(&mut self) {
        let max_id = self.smart_filters.iter().map(|f| f.id).max().unwrap_or(0);
        self.next_filter_id = max_id.saturating_add(1).max(1);
    }

    pub fn is_linked(&self) -> bool {
        matches!(self.source, SmartObjectSource::LinkedFile { .. })
    }

    pub fn linked_path(&self) -> Option<&str> {
        match &self.source {
            SmartObjectSource::LinkedFile { path, .. } => Some(path.as_str()),
            _ => None,
        }
    }

    /// Checks whether a linked external file has a newer modification timestamp on disk.
    pub fn is_link_modified(&self) -> bool {
        if let SmartObjectSource::LinkedFile {
            path,
            last_modified_unix,
            ..
        } = &self.source
        {
            if let Ok(meta) = std::fs::metadata(path) {
                if let Ok(mod_time) = meta.modified() {
                    let unix = mod_time
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    return unix > *last_modified_unix;
                }
            }
        }
        false
    }

    pub fn byte_size(&self) -> usize {
        let cache = self.raster_cache.as_ref().map_or(0, |s| s.byte_size());
        let fmask = self.filter_mask.as_ref().map_or(0, |s| s.byte_size());
        let src = match &self.source {
            SmartObjectSource::EmbeddedDocument(d) => d.estimated_byte_size(),
            SmartObjectSource::RasterSource(s) => s.byte_size(),
            SmartObjectSource::EmbeddedBytes {
                bytes,
                fallback_surface,
                ..
            } => bytes.len() + fallback_surface.as_ref().map_or(0, |s| s.byte_size()),
            SmartObjectSource::LinkedFile { cached_surface, .. } => {
                cached_surface.as_ref().map_or(0, |s| s.byte_size())
            }
        };
        cache.max(src) + fmask + 256
    }
}
