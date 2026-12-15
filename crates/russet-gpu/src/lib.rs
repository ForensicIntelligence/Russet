//! Cross-platform GPU compute backend trait for Russet.
//!
//! Targets Vulkan (Linux/Windows), DirectX 12 (Windows), and Metal (macOS) via WGSL shaders,
//! porting Photato Build 1086/1087's 19 Metal compute shaders with a guaranteed CPU fallback.

use russet_core::Surface;
use russet_imaging::{black_white_6ch_rgba8, invert_rgba8, BlackWhiteWeights};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    CpuReference,
    WgpuVulkan,
    WgpuDx12,
    WgpuMetal,
}

/// Unified compute backend interface shared by GPU (`wgpu`) and CPU (`rayon`) pipelines.
pub trait ComputeBackend {
    fn kind(&self) -> BackendKind;
    fn invert(&self, surface: &mut Surface);
    fn black_white(&self, surface: &mut Surface, weights: BlackWhiteWeights);
}

/// Deterministic CPU reference backend (always available on every platform and CI runner).
#[derive(Debug, Default, Clone, Copy)]
pub struct CpuBackend;

impl ComputeBackend for CpuBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::CpuReference
    }

    fn invert(&self, surface: &mut Surface) {
        invert_rgba8(surface);
    }

    fn black_white(&self, surface: &mut Surface, weights: BlackWhiteWeights) {
        black_white_6ch_rgba8(surface, weights);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_backend_dispatches_invert() {
        let backend = CpuBackend;
        assert_eq!(backend.kind(), BackendKind::CpuReference);
        let mut s = Surface::filled(2, 2, [10, 20, 30, 255]);
        backend.invert(&mut s);
        assert_eq!(s.get_pixel(0, 0), [245, 235, 225, 255]);
    }
}
