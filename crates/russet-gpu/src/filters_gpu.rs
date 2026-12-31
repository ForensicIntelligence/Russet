//! Multi-pass universal WGSL compute pipelines for Russet's 19 filter, toning, blur,
//! motion blur, bilateral surface blur, mosaic, and geometric distortion shaders.
//!
//! All multi-pass chains (Gaussian Blur, Unsharp Mask, High Pass, 3-Pass Keys-Shear
//! Motion Blur, 2-Pass Mosaic) stay 100% GPU-resident inside a single `wgpu::CommandEncoder`
//! submit with zero intermediate CPU readbacks.

use bytemuck::{Pod, Zeroable};
use russet_core::{ColorEncoding, PixelDepth, Surface};
use russet_imaging::{gaussian_box_widths, gaussian_half_kernel, SphereMode};
use std::collections::HashMap;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};

use crate::GpuBatchOp;

/// Optional 32 KB Workgroup-SRAM Perreault-Hebert Median shader (`1 <= r <= 40`).
/// Compiled only when `device.limits().max_compute_workgroup_storage_size >= 31_000`
/// (true on modern NVIDIA, AMD, Intel, and Apple GPUs; 16 KB baseline GPUs automatically
/// use `median_sram_u8_16k` inside `filter_shaders.wgsl`).
const MEDIAN_32K_WGSL: &str = r#"
struct FilterUniform {
    i0: i32, i1: i32, i2: i32, i3: i32,
    i4: i32, i5: i32, i6: i32, i7: i32,
    fp0: f32, fp1: f32, fp2: f32, fp3: f32,
    fp4: f32, fp5: f32, fp6: f32, fp7: f32,
    fp8: f32, fp9: f32, fp10: f32, fp11: f32,
    fp12: f32, fp13: f32, fp14: f32, fp15: f32,
    fp16: f32, fp17: f32, fp18: f32, fp19: f32,
    fp20: f32, fp21: f32, fp22: f32, fp23: f32,
};

@group(0) @binding(0) var<storage, read_write> buf_dst: array<u32>;
@group(0) @binding(1) var<storage, read> buf_src: array<u32>;
@group(0) @binding(2) var<storage, read> aux_f32: array<f32>;
@group(0) @binding(3) var<storage, read> aux_i32: array<i32>;
@group(0) @binding(4) var<uniform> params: FilterUniform;

fn unpack_u8_4u(px: u32) -> vec4<u32> {
    return vec4<u32>(px & 255u, (px >> 8u) & 255u, (px >> 16u) & 255u, (px >> 24u) & 255u);
}

fn find_bin16_u32(v0: vec4<u32>, v1: vec4<u32>, v2: vec4<u32>, v3: vec4<u32>, tgt: u32) -> vec2<u32> {
    var a = 0u;
    var n = a + v0.x; if (n > tgt) { return vec2<u32>(0u, a); } a = n;
    n = a + v0.y; if (n > tgt) { return vec2<u32>(1u, a); } a = n;
    n = a + v0.z; if (n > tgt) { return vec2<u32>(2u, a); } a = n;
    n = a + v0.w; if (n > tgt) { return vec2<u32>(3u, a); } a = n;
    n = a + v1.x; if (n > tgt) { return vec2<u32>(4u, a); } a = n;
    n = a + v1.y; if (n > tgt) { return vec2<u32>(5u, a); } a = n;
    n = a + v1.z; if (n > tgt) { return vec2<u32>(6u, a); } a = n;
    n = a + v1.w; if (n > tgt) { return vec2<u32>(7u, a); } a = n;
    n = a + v2.x; if (n > tgt) { return vec2<u32>(8u, a); } a = n;
    n = a + v2.y; if (n > tgt) { return vec2<u32>(9u, a); } a = n;
    n = a + v2.z; if (n > tgt) { return vec2<u32>(10u, a); } a = n;
    n = a + v2.w; if (n > tgt) { return vec2<u32>(11u, a); } a = n;
    n = a + v3.x; if (n > tgt) { return vec2<u32>(12u, a); } a = n;
    n = a + v3.y; if (n > tgt) { return vec2<u32>(13u, a); } a = n;
    n = a + v3.z; if (n > tgt) { return vec2<u32>(14u, a); } a = n;
    return vec2<u32>(15u, a);
}

var<workgroup> col_coarse_32k: array<u32, 448>;  // 112 cols * 4 u32 = 1,792 B
var<workgroup> col_fine_32k: array<u32, 7168>;   // 16 * 112 cols * 4 u32 = 28,672 B (Total 30,464 B < 32 KB)

@compute @workgroup_size(128)
fn median_sram_u8_32k(
    @builtin(workgroup_id) wgid: vec3<u32>,
    @builtin(local_invocation_index) tid_u: u32,
) {
    let tid = i32(tid_u);
    let w = params.i0;
    let h = params.i1;
    let r = params.i2;
    let w_strip = params.i3;
    let tile_h = params.i4;
    let mid_rank = u32(params.i5);
    let y_start = params.i6;
    let y_end = params.i7;

    let col_w = w_strip + 2 * r;
    let win_w = 2 * r + 1;
    let x0 = i32(wgid.x) * w_strip;
    let y0 = y_start + i32(wgid.y) * tile_h;
    let y1 = min(y_end, y0 + tile_h);
    let valid_tile = (x0 < w) && (y0 < y_end);

    let sx = clamp(x0 - r + tid, 0, w - 1);
    let out_x = x0 + tid;
    let active_col = valid_tile && (tid < col_w);
    let active_out = valid_tile && (tid < w_strip) && (out_x < w);

    for (var ch = 0u; ch < 3u; ch = ch + 1u) {
        let ch_shift = ch * 8u;
        if (active_col) {
            let c_base = u32(tid) * 4u;
            col_coarse_32k[c_base] = 0u;
            col_coarse_32k[c_base + 1u] = 0u;
            col_coarse_32k[c_base + 2u] = 0u;
            col_coarse_32k[c_base + 3u] = 0u;
            for (var b = 0u; b < 16u; b = b + 1u) {
                let f_base = (b * u32(col_w) + u32(tid)) * 4u;
                col_fine_32k[f_base] = 0u;
                col_fine_32k[f_base + 1u] = 0u;
                col_fine_32k[f_base + 2u] = 0u;
                col_fine_32k[f_base + 3u] = 0u;
            }
        }
        workgroupBarrier();

        if (active_col) {
            let c_base = u32(tid) * 4u;
            for (var dy = -r; dy <= r; dy = dy + 1) {
                let sy = clamp(y0 + dy, 0, h - 1);
                let v = (buf_src[u32(sy * w + sx)] >> ch_shift) & 255u;
                let b = v >> 4u;
                let lo = v & 15u;
                col_coarse_32k[c_base + (b >> 2u)] += 1u << ((b & 3u) * 8u);
                let f_base = (b * u32(col_w) + u32(tid)) * 4u;
                col_fine_32k[f_base + (lo >> 2u)] += 1u << ((lo & 3u) * 8u);
            }
        }
        workgroupBarrier();

        for (var y = y0; y < y1; y = y + 1) {
            if (y > y0 && active_col) {
                let out_y = clamp(y - 1 - r, 0, h - 1);
                let in_y = clamp(y + r, 0, h - 1);
                if (out_y != in_y) {
                    let ov = (buf_src[u32(out_y * w + sx)] >> ch_shift) & 255u;
                    let iv = (buf_src[u32(in_y * w + sx)] >> ch_shift) & 255u;
                    if (ov != iv) {
                        let c_base = u32(tid) * 4u;
                        let ob = ov >> 4u;
                        let olo = ov & 15u;
                        let ib = iv >> 4u;
                        let ilo = iv & 15u;
                        col_coarse_32k[c_base + (ob >> 2u)] -= 1u << ((ob & 3u) * 8u);
                        let of_base = (ob * u32(col_w) + u32(tid)) * 4u;
                        col_fine_32k[of_base + (olo >> 2u)] -= 1u << ((olo & 3u) * 8u);
                        col_coarse_32k[c_base + (ib >> 2u)] += 1u << ((ib & 3u) * 8u);
                        let if_base = (ib * u32(col_w) + u32(tid)) * 4u;
                        col_fine_32k[if_base + (ilo >> 2u)] += 1u << ((ilo & 3u) * 8u);
                    }
                }
            }
            workgroupBarrier();

            if (active_out) {
                var c0 = vec4<u32>(0u); var c1 = vec4<u32>(0u);
                var c2 = vec4<u32>(0u); var c3 = vec4<u32>(0u);
                var base_c = u32(tid) * 4u;
                for (var k = 0; k < win_w; k = k + 1) {
                    c0 += unpack_u8_4u(col_coarse_32k[base_c]);
                    c1 += unpack_u8_4u(col_coarse_32k[base_c + 1u]);
                    c2 += unpack_u8_4u(col_coarse_32k[base_c + 2u]);
                    c3 += unpack_u8_4u(col_coarse_32k[base_c + 3u]);
                    base_c += 4u;
                }
                let ba = find_bin16_u32(c0, c1, c2, c3, mid_rank);
                let bucket = ba.x;
                let rem = mid_rank - ba.y;

                var f0 = vec4<u32>(0u); var f1 = vec4<u32>(0u);
                var f2 = vec4<u32>(0u); var f3 = vec4<u32>(0u);
                var base_f = (bucket * u32(col_w) + u32(tid)) * 4u;
                for (var k = 0; k < win_w; k = k + 1) {
                    f0 += unpack_u8_4u(col_fine_32k[base_f]);
                    f1 += unpack_u8_4u(col_fine_32k[base_f + 1u]);
                    f2 += unpack_u8_4u(col_fine_32k[base_f + 2u]);
                    f3 += unpack_u8_4u(col_fine_32k[base_f + 3u]);
                    base_f += 4u;
                }
                let off = find_bin16_u32(f0, f1, f2, f3, rem).x;
                let med = (bucket << 4u) | off;
                let dst_idx = u32(y * w + out_x);
                if (ch == 0u) {
                    buf_dst[dst_idx] = (buf_src[dst_idx] & 0xFF000000u) | med;
                } else {
                    buf_dst[dst_idx] = buf_dst[dst_idx] | (med << ch_shift);
                }
            }
            workgroupBarrier();
        }
    }
}
"#;

/// Reusable high-water-mark VRAM-resident buffer pool with 1-slot `Arc::ptr_eq` VRAM source cache,
/// persistent mapped staging ring (`MAP_WRITE | COPY_SRC` upload and `COPY_DST | MAP_READ` readback),
/// and uniform ring buffer so multi-op batches and filters on Windows DX12 / Linux Vulkan perform
/// zero per-op PCIe round-trips and zero per-call driver allocations after warmup.
#[derive(Default)]
struct GpuScratchPool {
    /// 1-slot immutable VRAM source cache (`Arc::ptr_eq` hit -> zero PCIe upload, pure VRAM DMA blit).
    src_cache: Option<(Arc<Surface>, u64, wgpu::Buffer)>,
    /// VRAM-resident ping-pong RGBA8 image buffers for multi-op batching.
    img_0: Option<(u64, wgpu::Buffer)>,
    img_1: Option<(u64, wgpu::Buffer)>,
    /// Reusable high-water-mark VRAM scratch buffers (`orig`, `buf_a`, `buf_b`).
    orig: Option<(u64, wgpu::Buffer)>,
    buf_a: Option<(u64, wgpu::Buffer)>,
    buf_b: Option<(u64, wgpu::Buffer)>,
    /// Persistent pinned host-to-VRAM upload staging buffer (`MAP_WRITE | COPY_SRC`).
    /// On Windows/Linux ReBAR/SAM GPUs and unified APUs (Ryzen AI, Core Ultra, Steam Deck),
    /// Vulkan/DX12 drivers map this directly in host-visible device memory.
    upload_staging: Option<(u64, wgpu::Buffer)>,
    /// Persistent mapped VRAM-to-host readback staging buffer (`COPY_DST | MAP_READ`).
    readback: Option<(u64, wgpu::Buffer)>,
    /// Single reusable `UNIFORM | COPY_DST` ring packing all `FilterUniform` blocks for a batch.
    uniform_ring: Option<(u64, wgpu::Buffer)>,
    /// Reusable VRAM buffers for Linear-RAW F32 pipelines (RCD Demosaic, Denoise, 2x Super Res).
    raw_a: Option<(u64, wgpu::Buffer)>,
    raw_b: Option<(u64, wgpu::Buffer)>,
    raw_cfa: Option<(u64, wgpu::Buffer)>,
    raw_clip: Option<(u64, wgpu::Buffer)>,
}

impl GpuScratchPool {
    fn ensure_buf<'a>(
        slot: &'a mut Option<(u64, wgpu::Buffer)>,
        device: &wgpu::Device,
        label: &str,
        needed: u64,
        usage: wgpu::BufferUsages,
    ) -> &'a wgpu::Buffer {
        let aligned = (needed.max(64) + 255) & !255;
        let need_alloc = match slot {
            Some((cap, _)) => *cap < aligned,
            None => true,
        };
        if need_alloc {
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: aligned,
                usage,
                mapped_at_creation: false,
            });
            *slot = Some((aligned, buf));
        }
        &slot.as_ref().expect("scratch buffer allocated").1
    }

    fn upload_pinned(
        slot: &mut Option<(u64, wgpu::Buffer)>,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        dst_vram: &wgpu::Buffer,
        data: &[u8],
    ) {
        if data.is_empty() {
            return;
        }
        let byte_len = data.len() as u64;
        let staging = Self::ensure_buf(
            slot,
            device,
            "russet_pinned_upload_staging",
            byte_len,
            wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
        );
        let slice = staging.slice(0..byte_len);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Write, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::Maintain::Wait);
        if matches!(rx.recv(), Ok(Ok(()))) {
            {
                let mut view = slice.get_mapped_range_mut();
                view.copy_from_slice(data);
            }
            staging.unmap();
            encoder.copy_buffer_to_buffer(staging, 0, dst_vram, 0, byte_len);
        }
    }

    fn ensure_all<'a>(
        &'a mut self,
        device: &wgpu::Device,
        orig_bytes: u64,
        work_bytes: u64,
        readback_bytes: u64,
    ) -> (
        &'a wgpu::Buffer,
        &'a wgpu::Buffer,
        &'a wgpu::Buffer,
        &'a wgpu::Buffer,
    ) {
        let orig = Self::ensure_buf(
            &mut self.orig,
            device,
            "russet_scratch_orig",
            orig_bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let buf_a = Self::ensure_buf(
            &mut self.buf_a,
            device,
            "russet_scratch_a",
            work_bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let buf_b = Self::ensure_buf(
            &mut self.buf_b,
            device,
            "russet_scratch_b",
            work_bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let readback = Self::ensure_buf(
            &mut self.readback,
            device,
            "russet_scratch_readback",
            readback_bytes,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        (orig, buf_a, buf_b, readback)
    }

    fn ensure_readback<'a>(&'a mut self, device: &wgpu::Device, needed: u64) -> &'a wgpu::Buffer {
        Self::ensure_buf(
            &mut self.readback,
            device,
            "russet_scratch_readback",
            needed,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        )
    }

    fn ensure_orig_and_readback<'a>(
        &'a mut self,
        device: &wgpu::Device,
        orig_bytes: u64,
        readback_bytes: u64,
    ) -> (&'a wgpu::Buffer, &'a wgpu::Buffer) {
        let orig = Self::ensure_buf(
            &mut self.orig,
            device,
            "russet_scratch_orig",
            orig_bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let readback = Self::ensure_buf(
            &mut self.readback,
            device,
            "russet_scratch_readback",
            readback_bytes,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        (orig, readback)
    }
}

/// Matches `struct FilterUniform` in `filter_shaders.wgsl` (128 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct FilterUniform {
    pub i: [i32; 8],
    pub f: [f32; 24],
}

pub(crate) struct FilterPipelines {
    layout: wgpu::BindGroupLayout,
    dummy_u32: wgpu::Buffer,
    dummy_f32: wgpu::Buffer,
    dummy_i32: wgpu::Buffer,
    ace_srgb_buf: wgpu::Buffer,
    lut_rgb8: wgpu::ComputePipeline,
    vibrance_rgb8: wgpu::ComputePipeline,
    photo_filter_rgb8: wgpu::ComputePipeline,
    pad_u8_to_i32: wgpu::ComputePipeline,
    box_h_i32: wgpu::ComputePipeline,
    box_v_i32_div: wgpu::ComputePipeline,
    fir_h_i32: wgpu::ComputePipeline,
    fir_v_i32: wgpu::ComputePipeline,
    i32_to_u8: wgpu::ComputePipeline,
    unsharp_combine_u8: wgpu::ComputePipeline,
    highpass_combine_u8: wgpu::ComputePipeline,
    motion_blur_box_h_i32: wgpu::ComputePipeline,
    motion_blur_v_shear_i32: wgpu::ComputePipeline,
    surface_blur_u8: wgpu::ComputePipeline,
    mosaic_avg_u8: wgpu::ComputePipeline,
    mosaic_fill_u8: wgpu::ComputePipeline,
    twirl_u8: wgpu::ComputePipeline,
    spherize_u8: wgpu::ComputePipeline,
    pinch_u8: wgpu::ComputePipeline,
    // Compact 4 B/px (u32) + 8 B/px (u16x2) Blur & Motion Blur pipelines
    pad_u8_to_u8: wgpu::ComputePipeline,
    transpose_u8_out: wgpu::ComputePipeline,
    box_h_u8_to_u16: wgpu::ComputePipeline,
    box_v_u16_div_to_u8: wgpu::ComputePipeline,
    fir_h_u8: wgpu::ComputePipeline,
    fir_v_u8: wgpu::ComputePipeline,
    unsharp_combine_u8_compact: wgpu::ComputePipeline,
    highpass_combine_u8_compact: wgpu::ComputePipeline,
    motion_blur_box_h_u8: wgpu::ComputePipeline,
    motion_blur_v_shear_u8: wgpu::ComputePipeline,
    // Workgroup-SRAM Perreault-Hebert Median (16 KB universal + optional 32 KB fast path)
    median_sram_u8_16k: wgpu::ComputePipeline,
    median_sram_u8_32k: Option<wgpu::ComputePipeline>,
    // Additional VRAM-resident batch ops
    hue_sat_master_rgb8: wgpu::ComputePipeline,
    convolve3x3_cross_u8: wgpu::ComputePipeline,
    invert_rgb8: wgpu::ComputePipeline,
    desaturate_rgb8: wgpu::ComputePipeline,
    // Linear 32-bit Float RAW Demosaic + Enhance pipelines
    raw_rcd_green_f32: wgpu::ComputePipeline,
    raw_rcd_chroma_f32: wgpu::ComputePipeline,
    raw_enhance_denoise_step_f32: wgpu::ComputePipeline,
    raw_enhance_superres_2x_f32: wgpu::ComputePipeline,
    uniform_align: u64,
    max_storage_binding: u64,
    scratch: Mutex<GpuScratchPool>,
}

/// Builds the exact Adobe ACE sRGB 256-entry `s2l_u8` + 4,097-entry `l2s` float32 table
/// (4,353 `f32` values) matching `russet_imaging::adjustments::ace_srgb_tables()`.
fn build_ace_srgb_f32_table() -> Vec<f32> {
    let s2l_analytic = |u: f64| -> f64 {
        if u <= 0.04045 {
            u / 12.92
        } else {
            ((u + 0.055) / 1.055).powf(2.4)
        }
    };
    let mut trc = [0.0f64; 1024];
    for (i, slot) in trc.iter_mut().enumerate() {
        let u = (i as f64) / 1023.0;
        *slot = (s2l_analytic(u) * 65_535.0 + 0.5).floor() / 65_535.0;
    }
    let s2l_eval = |u: f64| -> f64 {
        if u <= 0.0 {
            return 0.0;
        }
        if u >= 1.0 {
            return 1.0;
        }
        let pos = u * 1023.0;
        let idx = pos.floor() as usize;
        if idx >= 1023 {
            return trc[1023];
        }
        let frac = pos - (idx as f64);
        trc[idx] * (1.0 - frac) + trc[idx + 1] * frac
    };
    let mut out = Vec::with_capacity(256 + 4097);
    for ir in 0..256usize {
        out.push(s2l_eval((((ir * 32_768 + 127) / 255) as f64) / 32_768.0) as f32);
    }
    for k in 0..4097usize {
        let y = (k as f64) / 4096.0;
        let val = if y <= trc[0] {
            0.0
        } else if y >= trc[1023] {
            1.0
        } else {
            let mut lo = 0usize;
            let mut hi = 1023usize;
            while lo + 1 < hi {
                let mid = (lo + hi) >> 1;
                if trc[mid] <= y {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let y0 = trc[lo];
            let y1 = trc[lo + 1];
            let frac = if y1 > y0 { (y - y0) / (y1 - y0) } else { 0.0 };
            ((lo as f64) + frac) / 1023.0
        };
        out.push(val as f32);
    }
    out
}

fn create_buffer_with_data(
    device: &wgpu::Device,
    label: &str,
    usage: wgpu::BufferUsages,
    data: &[u8],
) -> wgpu::Buffer {
    let size = (data.len().max(4) as u64 + 3) & !3;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: true,
    });
    {
        let mut view = buf.slice(..).get_mapped_range_mut();
        view[..data.len()].copy_from_slice(data);
    }
    buf.unmap();
    buf
}

fn create_uniform_buf(device: &wgpu::Device, u: &FilterUniform) -> wgpu::Buffer {
    create_buffer_with_data(
        device,
        "russet_filter_uniform",
        wgpu::BufferUsages::UNIFORM,
        bytemuck::bytes_of(u),
    )
}

fn dispatch_1d_dims(count: u32) -> (u32, u32) {
    let total = count.div_ceil(256).max(1);
    let gx = total.min(65_535);
    let gy = total.div_ceil(gx);
    (gx, gy)
}

fn dispatch_2d_dims(w: u32, h: u32) -> (u32, u32) {
    (w.div_ceil(16).max(1), h.div_ceil(16).max(1))
}

impl FilterPipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Russet Calibrated Filter WGSL Shaders"),
            source: wgpu::ShaderSource::Wgsl(include_str!("filter_shaders.wgsl").into()),
        });

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Russet Filter BindGroupLayout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Russet Filter PipelineLayout"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });

        let make = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        };

        let ace_tbl = build_ace_srgb_f32_table();
        let ace_srgb_buf = create_buffer_with_data(
            device,
            "russet_ace_srgb_lut",
            wgpu::BufferUsages::STORAGE,
            bytemuck::cast_slice(&ace_tbl),
        );
        let dummy_u32 = create_buffer_with_data(
            device,
            "russet_dummy_u32",
            wgpu::BufferUsages::STORAGE,
            &[0u8; 4],
        );
        let dummy_f32 = create_buffer_with_data(
            device,
            "russet_dummy_f32",
            wgpu::BufferUsages::STORAGE,
            &[0u8; 4],
        );
        let dummy_i32 = create_buffer_with_data(
            device,
            "russet_dummy_i32",
            wgpu::BufferUsages::STORAGE,
            &[0u8; 4],
        );

        let limits = device.limits();
        let median_sram_u8_32k = if limits.max_compute_workgroup_storage_size >= 31_000 {
            let m32_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Russet 32KB Workgroup-SRAM Median WGSL"),
                source: wgpu::ShaderSource::Wgsl(MEDIAN_32K_WGSL.into()),
            });
            Some(
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("median_sram_u8_32k"),
                    layout: Some(&pipeline_layout),
                    module: &m32_shader,
                    entry_point: Some("median_sram_u8_32k"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    cache: None,
                }),
            )
        } else {
            None
        };

        Self {
            lut_rgb8: make("lut_rgb8"),
            vibrance_rgb8: make("vibrance_rgb8"),
            photo_filter_rgb8: make("photo_filter_rgb8"),
            pad_u8_to_i32: make("pad_u8_to_i32"),
            box_h_i32: make("box_h_i32"),
            box_v_i32_div: make("box_v_i32_div"),
            fir_h_i32: make("fir_h_i32"),
            fir_v_i32: make("fir_v_i32"),
            i32_to_u8: make("i32_to_u8"),
            unsharp_combine_u8: make("unsharp_combine_u8"),
            highpass_combine_u8: make("highpass_combine_u8"),
            motion_blur_box_h_i32: make("motion_blur_box_h_i32"),
            motion_blur_v_shear_i32: make("motion_blur_v_shear_i32"),
            surface_blur_u8: make("surface_blur_u8"),
            mosaic_avg_u8: make("mosaic_avg_u8"),
            mosaic_fill_u8: make("mosaic_fill_u8"),
            twirl_u8: make("twirl_u8"),
            spherize_u8: make("spherize_u8"),
            pinch_u8: make("pinch_u8"),
            pad_u8_to_u8: make("pad_u8_to_u8"),
            transpose_u8_out: make("transpose_u8_out"),
            box_h_u8_to_u16: make("box_h_u8_to_u16"),
            box_v_u16_div_to_u8: make("box_v_u16_div_to_u8"),
            fir_h_u8: make("fir_h_u8"),
            fir_v_u8: make("fir_v_u8"),
            unsharp_combine_u8_compact: make("unsharp_combine_u8_compact"),
            highpass_combine_u8_compact: make("highpass_combine_u8_compact"),
            motion_blur_box_h_u8: make("motion_blur_box_h_u8"),
            motion_blur_v_shear_u8: make("motion_blur_v_shear_u8"),
            median_sram_u8_16k: make("median_sram_u8_16k"),
            median_sram_u8_32k,
            hue_sat_master_rgb8: make("hue_sat_master_rgb8"),
            convolve3x3_cross_u8: make("convolve3x3_cross_u8"),
            invert_rgb8: make("invert_rgb8"),
            desaturate_rgb8: make("desaturate_rgb8"),
            raw_rcd_green_f32: make("raw_rcd_green_f32"),
            raw_rcd_chroma_f32: make("raw_rcd_chroma_f32"),
            raw_enhance_denoise_step_f32: make("raw_enhance_denoise_step_f32"),
            raw_enhance_superres_2x_f32: make("raw_enhance_superres_2x_f32"),
            uniform_align: (limits.min_uniform_buffer_offset_alignment as u64).max(128),
            max_storage_binding: limits.max_storage_buffer_binding_size as u64,
            layout,
            dummy_u32,
            dummy_f32,
            dummy_i32,
            ace_srgb_buf,
            scratch: Mutex::new(GpuScratchPool::default()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn bind_at(
        &self,
        device: &wgpu::Device,
        dst: &wgpu::Buffer,
        src: &wgpu::Buffer,
        aux_f32: &wgpu::Buffer,
        aux_i32: &wgpu::Buffer,
        uniform: &wgpu::Buffer,
        uniform_offset: u64,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("russet_filter_bg"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: dst.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: src.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: aux_f32.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: aux_i32.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: uniform,
                        offset: uniform_offset,
                        size: NonZeroU64::new(std::mem::size_of::<FilterUniform>() as u64),
                    }),
                },
            ],
        })
    }

    fn bind(
        &self,
        device: &wgpu::Device,
        dst: &wgpu::Buffer,
        src: &wgpu::Buffer,
        aux_f32: &wgpu::Buffer,
        aux_i32: &wgpu::Buffer,
        uniform: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        self.bind_at(device, dst, src, aux_f32, aux_i32, uniform, 0)
    }

    pub(crate) fn max_median_radius(&self) -> usize {
        if self.median_sram_u8_32k.is_some() {
            40
        } else {
            24
        }
    }

    /// Returns `true` when this `wgpu` backend (Windows DX12, Linux Vulkan, or Metal) can execute
    /// `op` inside a VRAM-resident single-`CommandEncoder` batch with zero intermediate readbacks.
    pub(crate) fn supports_batch_op(&self, op: &GpuBatchOp) -> bool {
        match *op {
            GpuBatchOp::GaussianBlur(r) | GpuBatchOp::UnsharpMask { radius: r, .. } => r <= 120.0,
            GpuBatchOp::HighPass(r) => r > 0.05 && r <= 120.0,
            GpuBatchOp::Median(r) => r <= self.max_median_radius(),
            _ => true,
        }
    }

    fn submit_and_readback_into(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut encoder: wgpu::CommandEncoder,
        out_buf: &wgpu::Buffer,
        readback: &wgpu::Buffer,
        surface: &mut Surface,
    ) {
        let byte_len = surface.bytes().len() as u64;
        encoder.copy_buffer_to_buffer(out_buf, 0, readback, 0, byte_len);
        queue.submit(Some(encoder.finish()));

        let slice = readback.slice(0..byte_len);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::Maintain::Wait);
        if matches!(rx.recv(), Ok(Ok(()))) {
            let mapped = slice.get_mapped_range();
            surface.bytes_mut().copy_from_slice(&mapped);
            drop(mapped);
            readback.unmap();
        }
    }

    fn submit_and_readback(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: wgpu::CommandEncoder,
        out_buf: &wgpu::Buffer,
        surface: &mut Surface,
    ) {
        let byte_len = surface.bytes().len() as u64;
        let mut pool = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let readback = pool.ensure_readback(device, byte_len);
        Self::submit_and_readback_into(device, queue, encoder, out_buf, readback, surface);
    }

    /// 1. 3-Channel RGB8 LUT (`Levels`, `Curves`, `Color Balance`, `Brightness/Contrast`).
    pub(crate) fn apply_lut_rgb8(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        r_lut: &[u8; 256],
        g_lut: &[u8; 256],
        b_lut: &[u8; 256],
    ) {
        if surface.depth() != PixelDepth::U8 || surface.bytes().is_empty() {
            *surface = russet_imaging::apply_lut_rgb8(surface, r_lut, g_lut, b_lut);
            return;
        }
        let count = surface.width() * surface.height();
        let mut lut_i32 = Vec::with_capacity(768);
        lut_i32.extend(r_lut.iter().map(|&v| v as i32));
        lut_i32.extend(g_lut.iter().map(|&v| v as i32));
        lut_i32.extend(b_lut.iter().map(|&v| v as i32));

        let byte_len = surface.bytes().len() as u64;
        let mut pool = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let (dst_buf, readback) = pool.ensure_orig_and_readback(device, byte_len, byte_len);
        queue.write_buffer(dst_buf, 0, surface.bytes());
        let aux_i32 = create_buffer_with_data(
            device,
            "russet_lut_i32",
            wgpu::BufferUsages::STORAGE,
            bytemuck::cast_slice(&lut_i32),
        );
        let mut u = FilterUniform::zeroed();
        u.i[0] = count as i32;
        let u_buf = create_uniform_buf(device, &u);
        let bg = self.bind(
            device,
            dst_buf,
            &self.dummy_u32,
            &self.dummy_f32,
            &aux_i32,
            &u_buf,
        );

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_lut_enc"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.lut_rgb8);
            pass.set_bind_group(0, &bg, &[]);
            let (gx, gy) = dispatch_1d_dims(count);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        Self::submit_and_readback_into(device, queue, encoder, dst_buf, readback, surface);
    }

    /// 2. Calibrated Vibrance & Saturation (cached ACE sRGB LUTs).
    pub(crate) fn vibrance(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        vibrance_val: f64,
        saturation_val: f64,
    ) {
        if vibrance_val.abs() <= 1e-6 && saturation_val.abs() <= 1e-6 {
            return;
        }
        if surface.depth() != PixelDepth::U8 || surface.bytes().is_empty() {
            *surface = russet_imaging::vibrance(surface, vibrance_val, saturation_val);
            return;
        }
        let count = surface.width() * surface.height();
        let dst_buf = create_buffer_with_data(
            device,
            "russet_vib_dst",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            surface.bytes(),
        );
        let mut u = FilterUniform::zeroed();
        u.i[0] = count as i32;
        u.i[1] = i32::from(saturation_val.abs() > 1e-6);
        u.f[0] = (vibrance_val / 100.0) as f32;
        u.f[1] = (1.0 + saturation_val / 100.0) as f32;
        let u_buf = create_uniform_buf(device, &u);
        let bg = self.bind(
            device,
            &dst_buf,
            &self.dummy_u32,
            &self.ace_srgb_buf,
            &self.dummy_i32,
            &u_buf,
        );

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_vib_enc"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.vibrance_rgb8);
            pass.set_bind_group(0, &bg, &[]);
            let (gx, gy) = dispatch_1d_dims(count);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        self.submit_and_readback(device, queue, encoder, &dst_buf, surface);
    }

    /// 3. Calibrated Photo Filter (Adobe ACE Bradford D50 `XYZ_D50` + Preserve Luminosity).
    pub(crate) fn photo_filter(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        filter_rgb8: [u8; 3],
        density: f64,
        preserve_luminosity: bool,
    ) {
        if density <= 0.0 {
            return;
        }
        if surface.depth() != PixelDepth::U8 || surface.bytes().is_empty() {
            *surface =
                russet_imaging::photo_filter(surface, filter_rgb8, density, preserve_luminosity);
            return;
        }
        let ace = build_ace_srgb_f32_table();
        let (n00, n01, n02) = (0.4522297747414071, 0.3994106618463036, 0.1483565755977618);
        let (n10, n11, n12) = (0.2224845402294774, 0.7169050786084573, 0.0606103811620652);
        let (n20, n21, n22) = (0.0168748895899827, 0.1176707525805057, 0.8654478170699992);
        let f_scale = 1.0 - 1.5e-6;
        let det = n00 * (n11 * n22 - n12 * n21) - n01 * (n10 * n22 - n12 * n20)
            + n02 * (n10 * n21 - n11 * n20);

        let (fc00, fc01, fc02) = (0.4521445, 0.3994850, 0.1483361);
        let (fc10, fc11, fc12) = (0.2224331, 0.7169050, 0.0605985);
        let (fc20, fc21, fc22) = (0.0168733, 0.1176834, 0.8653892);
        let fr = ace[filter_rgb8[0] as usize] as f64;
        let fg = ace[filter_rgb8[1] as usize] as f64;
        let fb = ace[filter_rgb8[2] as usize] as f64;
        let tf_x = fc00 * fr + fc01 * fg + fc02 * fb;
        let tf_y = fc10 * fr + fc11 * fg + fc12 * fb;
        let tf_z = fc20 * fr + fc21 * fg + fc22 * fb;
        let d = density.clamp(0.0, 100.0) / 100.0;
        let sc_x = (((1.0 - d) + d * tf_x) * 32_768.0 + 0.5).floor() / 32_768.0;
        let sc_y = (((1.0 - d) + d * tf_y) * 32_768.0 + 0.5).floor() / 32_768.0;
        let sc_z = (((1.0 - d) + d * tf_z) * 32_768.0 + 0.5).floor() / 32_768.0;

        let count = surface.width() * surface.height();
        let dst_buf = create_buffer_with_data(
            device,
            "russet_pf_dst",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            surface.bytes(),
        );
        let mut u = FilterUniform::zeroed();
        u.i[0] = count as i32;
        u.i[1] = i32::from(preserve_luminosity);
        u.f[0] = (n00 * f_scale) as f32;
        u.f[1] = (n01 * f_scale) as f32;
        u.f[2] = (n02 * f_scale) as f32;
        u.f[3] = n10 as f32;
        u.f[4] = n11 as f32;
        u.f[5] = n12 as f32;
        u.f[6] = (n20 * f_scale) as f32;
        u.f[7] = (n21 * f_scale) as f32;
        u.f[8] = (n22 * f_scale) as f32;
        u.f[9] = sc_x as f32;
        u.f[10] = sc_y as f32;
        u.f[11] = sc_z as f32;
        u.f[12] = ((n11 * n22 - n12 * n21) / det) as f32;
        u.f[13] = ((n02 * n21 - n01 * n22) / det) as f32;
        u.f[14] = ((n01 * n12 - n02 * n11) / det) as f32;
        u.f[15] = ((n12 * n20 - n10 * n22) / det) as f32;
        u.f[16] = ((n00 * n22 - n02 * n20) / det) as f32;
        u.f[17] = ((n02 * n10 - n00 * n12) / det) as f32;
        u.f[18] = ((n10 * n21 - n11 * n20) / det) as f32;
        u.f[19] = ((n01 * n20 - n00 * n21) / det) as f32;
        u.f[20] = ((n00 * n11 - n01 * n10) / det) as f32;
        let u_buf = create_uniform_buf(device, &u);
        let bg = self.bind(
            device,
            &dst_buf,
            &self.dummy_u32,
            &self.ace_srgb_buf,
            &self.dummy_i32,
            &u_buf,
        );

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_pf_enc"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.photo_filter_rgb8);
            pass.set_bind_group(0, &bg, &[]);
            let (gx, gy) = dispatch_1d_dims(count);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        self.submit_and_readback(device, queue, encoder, &dst_buf, surface);
    }

    /// Shared single-CommandEncoder Gaussian Blur core that finishes with either:
    /// - `CombineMode::Blur` (`i32_to_u8`)
    /// - `CombineMode::Unsharp { scale, threshold }` (`unsharp_combine_u8`)
    /// - `CombineMode::HighPass` (`highpass_combine_u8`)
    fn gaussian_chain(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        radius: f64,
        mode: GaussianCombine,
    ) -> bool {
        if surface.depth() != PixelDepth::U8 || surface.width() == 0 || surface.height() == 0 {
            return false;
        }
        if radius <= 120.0 {
            let op = match mode {
                GaussianCombine::Blur => GpuBatchOp::GaussianBlur(radius),
                GaussianCombine::Unsharp { scale, threshold } => GpuBatchOp::UnsharpMask {
                    amount: scale * 100.0,
                    radius,
                    threshold,
                },
                GaussianCombine::HighPass => GpuBatchOp::HighPass(radius),
            };
            if self.run_single_op_in_place(device, queue, surface, op) {
                return true;
            }
        }
        let w = surface.width() as usize;
        let h = surface.height() as usize;
        let count = (w * h) as u32;
        let max_binding = device.limits().max_storage_buffer_binding_size as u64;
        let orig_bytes = surface.bytes().len() as u64;

        let (work_bytes, box_widths) = if radius <= 2.0 {
            ((w * h * 16) as u64, None)
        } else {
            let widths = if radius <= 40.0 {
                gaussian_box_widths(radius)
            } else {
                let bw = ((2.0 * radius).round() as usize) | 1;
                vec![bw, bw, bw]
            };
            let pad: usize = widths.iter().map(|&bw| bw / 2).sum();
            let cur_w = w + 2 * pad;
            let cur_h = h + 2 * pad;
            (
                (cur_w * cur_h * 16) as u64,
                Some((widths, pad, cur_w, cur_h)),
            )
        };
        if work_bytes > max_binding || orig_bytes > max_binding {
            return false;
        }

        let mut pool = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let (orig_buf, buf_a, buf_b, readback) =
            pool.ensure_all(device, orig_bytes, work_bytes, orig_bytes);
        queue.write_buffer(orig_buf, 0, surface.bytes());

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_gauss_chain_enc"),
        });

        let (_keep_alive_k, _keep_bgs, _keep_us) =
            if let Some((widths, pad, mut cur_w, mut cur_h)) = box_widths {
                let mut bgs = Vec::with_capacity(1 + widths.len() * 2);
                let mut us = Vec::with_capacity(1 + widths.len() * 2);

                let mut u_pad = FilterUniform::zeroed();
                u_pad.i[0] = w as i32;
                u_pad.i[1] = h as i32;
                u_pad.i[2] = pad as i32;
                u_pad.i[3] = cur_w as i32;
                u_pad.i[4] = cur_h as i32;
                u_pad.i[5] = 0;
                let ub_pad = create_uniform_buf(device, &u_pad);
                let bg_pad = self.bind(
                    device,
                    buf_a,
                    orig_buf,
                    &self.dummy_f32,
                    &self.dummy_i32,
                    &ub_pad,
                );
                us.push(ub_pad);
                bgs.push(bg_pad);

                let mut dispatches = Vec::with_capacity(1 + widths.len() * 2);
                dispatches.push((0usize, dispatch_2d_dims(cur_w as u32, cur_h as u32)));

                const BOX_CHUNK: usize = 256;
                for &bw in &widths {
                    let next_w = cur_w - (bw - 1);
                    let mut uh = FilterUniform::zeroed();
                    uh.i[0] = cur_w as i32;
                    uh.i[1] = next_w as i32;
                    uh.i[2] = cur_h as i32;
                    uh.i[3] = bw as i32;
                    uh.i[4] = BOX_CHUNK as i32;
                    let ub_h = create_uniform_buf(device, &uh);
                    let bg_h = self.bind(
                        device,
                        buf_b,
                        buf_a,
                        &self.dummy_f32,
                        &self.dummy_i32,
                        &ub_h,
                    );
                    us.push(ub_h);
                    bgs.push(bg_h);
                    dispatches.push((
                        1usize,
                        (next_w.div_ceil(BOX_CHUNK) as u32, cur_h.div_ceil(64) as u32),
                    ));

                    let next_h = cur_h - (bw - 1);
                    let denom = (bw * bw) as i32;
                    let mut uv = FilterUniform::zeroed();
                    uv.i[0] = next_w as i32;
                    uv.i[1] = cur_h as i32;
                    uv.i[2] = next_h as i32;
                    uv.i[3] = bw as i32;
                    uv.i[4] = denom;
                    uv.i[5] = denom / 2;
                    uv.i[6] = BOX_CHUNK as i32;
                    let ub_v = create_uniform_buf(device, &uv);
                    let bg_v = self.bind(
                        device,
                        buf_a,
                        buf_b,
                        &self.dummy_f32,
                        &self.dummy_i32,
                        &ub_v,
                    );
                    us.push(ub_v);
                    bgs.push(bg_v);
                    dispatches.push((
                        2usize,
                        (
                            next_w.div_ceil(64) as u32,
                            next_h.div_ceil(BOX_CHUNK) as u32,
                        ),
                    ));

                    cur_w = next_w;
                    cur_h = next_h;
                }

                {
                    let mut pass =
                        encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
                    for (idx, &(kind, (gx, gy))) in dispatches.iter().enumerate() {
                        match kind {
                            0 => pass.set_pipeline(&self.pad_u8_to_i32),
                            1 => pass.set_pipeline(&self.box_h_i32),
                            _ => pass.set_pipeline(&self.box_v_i32_div),
                        }
                        pass.set_bind_group(0, &bgs[idx], &[]);
                        pass.dispatch_workgroups(gx, gy, 1);
                    }
                }
                (None, bgs, us)
            } else {
                let (half, sum) = gaussian_half_kernel(radius);
                let rad = half.len() - 1;
                let mut full = vec![0i32; 2 * rad + 1];
                for i in 0..=rad {
                    full[rad + i] = half[i];
                    full[rad - i] = half[i];
                }
                let k_buf = create_buffer_with_data(
                    device,
                    "russet_fir_kernel",
                    wgpu::BufferUsages::STORAGE,
                    bytemuck::cast_slice(&full),
                );

                let mut u_pad = FilterUniform::zeroed();
                u_pad.i[0] = w as i32;
                u_pad.i[1] = h as i32;
                u_pad.i[2] = 0;
                u_pad.i[3] = w as i32;
                u_pad.i[4] = h as i32;
                u_pad.i[5] = 0;
                let ub_pad = create_uniform_buf(device, &u_pad);
                let bg_pad = self.bind(
                    device,
                    buf_a,
                    orig_buf,
                    &self.dummy_f32,
                    &self.dummy_i32,
                    &ub_pad,
                );

                let mut u_fir = FilterUniform::zeroed();
                u_fir.i[0] = w as i32;
                u_fir.i[1] = h as i32;
                u_fir.i[2] = rad as i32;
                u_fir.i[3] = sum;
                u_fir.i[4] = sum / 2;
                let ub_fir = create_uniform_buf(device, &u_fir);
                let bg_h = self.bind(device, buf_b, buf_a, &self.dummy_f32, &k_buf, &ub_fir);
                let bg_v = self.bind(device, buf_a, buf_b, &self.dummy_f32, &k_buf, &ub_fir);

                let (gx, gy) = dispatch_2d_dims(w as u32, h as u32);
                {
                    let mut pass =
                        encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
                    pass.set_pipeline(&self.pad_u8_to_i32);
                    pass.set_bind_group(0, &bg_pad, &[]);
                    pass.dispatch_workgroups(gx, gy, 1);

                    pass.set_pipeline(&self.fir_h_i32);
                    pass.set_bind_group(0, &bg_h, &[]);
                    pass.dispatch_workgroups(gx, gy, 1);

                    pass.set_pipeline(&self.fir_v_i32);
                    pass.set_bind_group(0, &bg_v, &[]);
                    pass.dispatch_workgroups(gx, gy, 1);
                }
                (Some(k_buf), vec![bg_pad, bg_h, bg_v], vec![ub_pad, ub_fir])
            };

        let mut u_fin = FilterUniform::zeroed();
        let (fin_pipeline, fin_dims) = match mode {
            GaussianCombine::Blur => {
                u_fin.i[0] = w as i32;
                u_fin.i[1] = h as i32;
                u_fin.i[2] = 0;
                (&self.i32_to_u8, dispatch_2d_dims(w as u32, h as u32))
            }
            GaussianCombine::Unsharp { scale, threshold } => {
                u_fin.i[0] = count as i32;
                u_fin.i[1] = threshold as i32;
                u_fin.f[0] = scale as f32;
                (&self.unsharp_combine_u8, dispatch_1d_dims(count))
            }
            GaussianCombine::HighPass => {
                u_fin.i[0] = count as i32;
                (&self.highpass_combine_u8, dispatch_1d_dims(count))
            }
        };
        let ub_fin = create_uniform_buf(device, &u_fin);
        let bg_fin = self.bind(
            device,
            orig_buf,
            buf_a,
            &self.dummy_f32,
            &self.dummy_i32,
            &ub_fin,
        );
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(fin_pipeline);
            pass.set_bind_group(0, &bg_fin, &[]);
            pass.dispatch_workgroups(fin_dims.0, fin_dims.1, 1);
        }

        Self::submit_and_readback_into(device, queue, encoder, orig_buf, readback, surface);
        true
    }

    /// 4. Calibrated Gaussian Blur (256-sum 1D FIR for `r <= 2.0`, odd-box passes for `r > 2.0`).
    pub(crate) fn gaussian_blur(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        radius: f64,
    ) {
        if radius <= 0.05 || surface.width() == 0 || surface.height() == 0 {
            return;
        }
        if !self.gaussian_chain(device, queue, surface, radius, GaussianCombine::Blur) {
            *surface = russet_imaging::gaussian_blur(surface, radius);
        }
    }

    /// 5. Fused GPU Unsharp Mask (`amount` %, `radius` px, `threshold` 0..255).
    pub(crate) fn unsharp_mask(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        amount_percent: f64,
        radius: f64,
        threshold: u8,
    ) {
        if amount_percent <= 0.0 || radius <= 0.05 || surface.width() == 0 || surface.height() == 0
        {
            return;
        }
        let mode = GaussianCombine::Unsharp {
            scale: amount_percent / 100.0,
            threshold,
        };
        if !self.gaussian_chain(device, queue, surface, radius, mode) {
            *surface =
                russet_imaging::unsharp_mask(surface, amount_percent, radius, threshold as i32);
        }
    }

    /// 6. Fused GPU High Pass (`128 + orig - gaussian_blur(orig, radius)`).
    pub(crate) fn high_pass(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        radius: f64,
    ) {
        if surface.width() == 0 || surface.height() == 0 {
            return;
        }
        if radius <= 0.05 {
            *surface = russet_imaging::high_pass(surface, radius);
            return;
        }
        if !self.gaussian_chain(device, queue, surface, radius, GaussianCombine::HighPass) {
            *surface = russet_imaging::high_pass(surface, radius);
        }
    }

    /// 7. Calibrated 3-Pass Motion Blur (128-Phase Keys `a = -0.75` Shear + Box + Inverse Shear).
    pub(crate) fn motion_blur(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        angle: f64,
        distance: f64,
    ) {
        let dist = (distance.round() as i32).max(0);
        if dist == 0 || surface.width() == 0 || surface.height() == 0 {
            return;
        }
        if surface.depth() != PixelDepth::U8 {
            *surface = russet_imaging::motion_blur(surface, angle, distance);
            return;
        }
        if self.run_single_op_in_place(
            device,
            queue,
            surface,
            GpuBatchOp::MotionBlur { angle, distance },
        ) {
            return;
        }

        let mut norm_angle = angle % 180.0;
        if norm_angle > 90.0 {
            norm_angle -= 180.0;
        }
        if norm_angle <= -90.0 {
            norm_angle += 180.0;
        }
        let transpose = norm_angle.abs() > 45.0;
        let theta = if transpose {
            if norm_angle > 0.0 {
                90.0 - norm_angle
            } else {
                -90.0 - norm_angle
            }
        } else {
            norm_angle
        };
        let rad = theta.to_radians();
        let dx_total = (dist as f64 * rad.cos()).round_ties_even() as i32;
        let dy_total = (dist as f64 * rad.sin()).round_ties_even() as i32;
        let slope = if dx_total > 0 {
            (dy_total as f64) / (dx_total as f64)
        } else {
            0.0
        };

        let w0 = surface.width() as usize;
        let h0 = surface.height() as usize;
        let w = if transpose { h0 } else { w0 };
        let h = if transpose { w0 } else { h0 };

        let taps = (dx_total + 1).max(1);
        let left = (taps - 1) / 2;
        let right = (taps - 1) - left;
        let bias = ((taps - 2) / 2).max(0);

        let is_oblique = slope.abs() >= 1e-6;
        let pad_y = if is_oblique {
            (slope.abs() * w as f64).ceil() as usize + 4
        } else {
            0
        };
        let hs = h + 2 * pad_y;
        let max_bytes = (w * hs * 16) as u64;
        if max_bytes > device.limits().max_storage_buffer_binding_size as u64 {
            *surface = russet_imaging::motion_blur(surface, angle, distance);
            return;
        }

        let orig_bytes = surface.bytes().len() as u64;
        let mut pool = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let (orig_buf, buf_a, buf_b, readback) =
            pool.ensure_all(device, orig_bytes, max_bytes, orig_bytes);
        queue.write_buffer(orig_buf, 0, surface.bytes());

        let mut u_pad = FilterUniform::zeroed();
        u_pad.i[0] = w as i32;
        u_pad.i[1] = h as i32;
        u_pad.i[2] = 0;
        u_pad.i[3] = w as i32;
        u_pad.i[4] = h as i32;
        u_pad.i[5] = i32::from(transpose);
        let ub_pad = create_uniform_buf(device, &u_pad);
        let bg_pad = self.bind(
            device,
            buf_a,
            orig_buf,
            &self.dummy_f32,
            &self.dummy_i32,
            &ub_pad,
        );

        let mut u_pack = FilterUniform::zeroed();
        u_pack.i[0] = w as i32;
        u_pack.i[1] = h as i32;
        u_pack.i[2] = i32::from(transpose);
        let ub_pack = create_uniform_buf(device, &u_pack);

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_mb_enc"),
        });

        const MB_BOX_CHUNK: usize = 256;
        if !is_oblique {
            let mut u_box = FilterUniform::zeroed();
            u_box.i[0] = w as i32;
            u_box.i[1] = h as i32;
            u_box.i[2] = left;
            u_box.i[3] = right;
            u_box.i[4] = taps;
            u_box.i[5] = bias;
            u_box.i[6] = MB_BOX_CHUNK as i32;
            let ub_box = create_uniform_buf(device, &u_box);
            let bg_box = self.bind(
                device,
                buf_b,
                buf_a,
                &self.dummy_f32,
                &self.dummy_i32,
                &ub_box,
            );
            let bg_pack = self.bind(
                device,
                orig_buf,
                buf_b,
                &self.dummy_f32,
                &self.dummy_i32,
                &ub_pack,
            );
            let (gx, gy) = dispatch_2d_dims(w as u32, h as u32);
            let (mb_gx, mb_gy) = (w.div_ceil(MB_BOX_CHUNK) as u32, h.div_ceil(64) as u32);
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
                pass.set_pipeline(&self.pad_u8_to_i32);
                pass.set_bind_group(0, &bg_pad, &[]);
                pass.dispatch_workgroups(gx, gy, 1);

                pass.set_pipeline(&self.motion_blur_box_h_i32);
                pass.set_bind_group(0, &bg_box, &[]);
                pass.dispatch_workgroups(mb_gx, mb_gy, 1);

                pass.set_pipeline(&self.i32_to_u8);
                pass.set_bind_group(0, &bg_pack, &[]);
                pass.dispatch_workgroups(gx, gy, 1);
            }
        } else {
            let shifts: Vec<f32> = (0..w)
                .map(|x| ((((x as f64) + 0.5) * slope * 256.0).round() / 256.0) as f32)
                .collect();
            let shifts_buf = create_buffer_with_data(
                device,
                "russet_mb_shifts",
                wgpu::BufferUsages::STORAGE,
                bytemuck::cast_slice(&shifts),
            );

            let mut u_sh1 = FilterUniform::zeroed();
            u_sh1.i[0] = w as i32;
            u_sh1.i[1] = h as i32;
            u_sh1.i[2] = hs as i32;
            u_sh1.i[3] = pad_y as i32;
            u_sh1.i[4] = 255;
            u_sh1.f[0] = -1.0;
            let ub_sh1 = create_uniform_buf(device, &u_sh1);
            let bg_sh1 = self.bind(device, buf_b, buf_a, &shifts_buf, &self.dummy_i32, &ub_sh1);

            let mut u_box = FilterUniform::zeroed();
            u_box.i[0] = w as i32;
            u_box.i[1] = hs as i32;
            u_box.i[2] = left;
            u_box.i[3] = right;
            u_box.i[4] = taps;
            u_box.i[5] = bias;
            u_box.i[6] = MB_BOX_CHUNK as i32;
            let ub_box = create_uniform_buf(device, &u_box);
            let bg_box = self.bind(
                device,
                buf_a,
                buf_b,
                &self.dummy_f32,
                &self.dummy_i32,
                &ub_box,
            );

            let mut u_sh2 = FilterUniform::zeroed();
            u_sh2.i[0] = w as i32;
            u_sh2.i[1] = hs as i32;
            u_sh2.i[2] = h as i32;
            u_sh2.i[3] = pad_y as i32;
            u_sh2.i[4] = 255;
            u_sh2.f[0] = 1.0;
            let ub_sh2 = create_uniform_buf(device, &u_sh2);
            let bg_sh2 = self.bind(device, buf_b, buf_a, &shifts_buf, &self.dummy_i32, &ub_sh2);

            let bg_pack = self.bind(
                device,
                orig_buf,
                buf_b,
                &self.dummy_f32,
                &self.dummy_i32,
                &ub_pack,
            );

            let (gx, gy) = dispatch_2d_dims(w as u32, h as u32);
            let (gx_s, gy_s) = dispatch_2d_dims(w as u32, hs as u32);
            let (mb_gx, mb_gy) = (w.div_ceil(MB_BOX_CHUNK) as u32, hs.div_ceil(64) as u32);
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
                pass.set_pipeline(&self.pad_u8_to_i32);
                pass.set_bind_group(0, &bg_pad, &[]);
                pass.dispatch_workgroups(gx, gy, 1);

                pass.set_pipeline(&self.motion_blur_v_shear_i32);
                pass.set_bind_group(0, &bg_sh1, &[]);
                pass.dispatch_workgroups(gx_s, gy_s, 1);

                pass.set_pipeline(&self.motion_blur_box_h_i32);
                pass.set_bind_group(0, &bg_box, &[]);
                pass.dispatch_workgroups(mb_gx, mb_gy, 1);

                pass.set_pipeline(&self.motion_blur_v_shear_i32);
                pass.set_bind_group(0, &bg_sh2, &[]);
                pass.dispatch_workgroups(gx, gy, 1);

                pass.set_pipeline(&self.i32_to_u8);
                pass.set_bind_group(0, &bg_pack, &[]);
                pass.dispatch_workgroups(gx, gy, 1);
            }
        }

        Self::submit_and_readback_into(device, queue, encoder, orig_buf, readback, surface);
    }

    /// 8. Bilateral Surface Blur (`radius` px, `threshold` 1..=255).
    pub(crate) fn surface_blur(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        radius: usize,
        threshold: u8,
    ) {
        if radius == 0 || surface.width() == 0 || surface.height() == 0 {
            return;
        }
        if surface.depth() != PixelDepth::U8 {
            *surface = russet_imaging::surface_blur(surface, radius, threshold);
            return;
        }
        let w = surface.width();
        let h = surface.height();
        let src_buf = create_buffer_with_data(
            device,
            "russet_sb_src",
            wgpu::BufferUsages::STORAGE,
            surface.bytes(),
        );
        let dst_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("russet_sb_dst"),
            size: surface.bytes().len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let mut u = FilterUniform::zeroed();
        u.i[0] = w as i32;
        u.i[1] = h as i32;
        u.i[2] = radius as i32;
        u.i[3] = threshold.max(1) as i32;
        let ub = create_uniform_buf(device, &u);
        let bg = self.bind(
            device,
            &dst_buf,
            &src_buf,
            &self.dummy_f32,
            &self.dummy_i32,
            &ub,
        );

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_sb_enc"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.surface_blur_u8);
            pass.set_bind_group(0, &bg, &[]);
            let (gx, gy) = dispatch_2d_dims(w, h);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        self.submit_and_readback(device, queue, encoder, &dst_buf, surface);
    }

    /// 9. 2-Pass Pixelate: Mosaic (`mosaic_avg_u8` -> `mosaic_fill_u8` in one GPU submit).
    pub(crate) fn mosaic(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        cell_size: usize,
    ) {
        if cell_size <= 1 || surface.width() == 0 || surface.height() == 0 {
            return;
        }
        if surface.depth() != PixelDepth::U8 {
            *surface = russet_imaging::mosaic(surface, cell_size);
            return;
        }
        let w = surface.width();
        let h = surface.height();
        let cell = cell_size as u32;
        let cols = w.div_ceil(cell);
        let rows = h.div_ceil(cell);

        let io_buf = create_buffer_with_data(
            device,
            "russet_mosaic_io",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            surface.bytes(),
        );
        let cells_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("russet_mosaic_cells"),
            size: ((cols * rows * 4) as u64).max(4),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let mut u = FilterUniform::zeroed();
        u.i[0] = w as i32;
        u.i[1] = h as i32;
        u.i[2] = cell as i32;
        u.i[3] = cols as i32;
        u.i[4] = rows as i32;
        let ub = create_uniform_buf(device, &u);
        let bg_avg = self.bind(
            device,
            &cells_buf,
            &io_buf,
            &self.dummy_f32,
            &self.dummy_i32,
            &ub,
        );
        let bg_fill = self.bind(
            device,
            &io_buf,
            &cells_buf,
            &self.dummy_f32,
            &self.dummy_i32,
            &ub,
        );

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_mosaic_enc"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.mosaic_avg_u8);
            pass.set_bind_group(0, &bg_avg, &[]);
            let (cgx, cgy) = dispatch_2d_dims(cols, rows);
            pass.dispatch_workgroups(cgx, cgy, 1);

            pass.set_pipeline(&self.mosaic_fill_u8);
            pass.set_bind_group(0, &bg_fill, &[]);
            let (gx, gy) = dispatch_2d_dims(w, h);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        self.submit_and_readback(device, queue, encoder, &io_buf, surface);
    }

    /// 10. Geometric Distort: Twirl (16.8 bilinear + 128-entry trig LUT).
    pub(crate) fn twirl(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        angle: f64,
    ) {
        if surface.width() == 0 || surface.height() == 0 {
            return;
        }
        if surface.depth() != PixelDepth::U8 {
            *surface = russet_imaging::twirl(surface, angle);
            return;
        }
        let mut trig = [0.0f32; 256];
        for idx in 0..128usize {
            let t = (128.0 - idx as f64) / 128.0;
            let th = -(angle * t * t) / 57.0;
            let (s, c) = th.sin_cos();
            trig[idx * 2] = c as f32;
            trig[idx * 2 + 1] = s as f32;
        }
        let trig_buf = create_buffer_with_data(
            device,
            "russet_twirl_trig",
            wgpu::BufferUsages::STORAGE,
            bytemuck::cast_slice(&trig),
        );
        self.dispatch_distort(
            device,
            queue,
            surface,
            &self.twirl_u8,
            &trig_buf,
            FilterUniform {
                i: [
                    surface.width() as i32,
                    surface.height() as i32,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
                f: [0.0; 24],
            },
        );
    }

    /// 11. Geometric Distort: Spherize (`Normal`, `HorizontalOnly`, `VerticalOnly`).
    pub(crate) fn spherize(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        amount: f64,
        mode: SphereMode,
    ) {
        if surface.width() == 0 || surface.height() == 0 {
            return;
        }
        if surface.depth() != PixelDepth::U8 {
            *surface = russet_imaging::spherize(surface, amount, mode);
            return;
        }
        let mode_i = match mode {
            SphereMode::Normal => 0,
            SphereMode::HorizontalOnly => 1,
            SphereMode::VerticalOnly => 2,
        };
        let mut u = FilterUniform::zeroed();
        u.i[0] = surface.width() as i32;
        u.i[1] = surface.height() as i32;
        u.i[2] = mode_i;
        u.f[0] = (amount / 100.0) as f32;
        self.dispatch_distort(
            device,
            queue,
            surface,
            &self.spherize_u8,
            &self.dummy_f32,
            u,
        );
    }

    /// 12. Geometric Distort: Pinch (`amount` in `-100..=100`).
    pub(crate) fn pinch(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        amount: f64,
    ) {
        if surface.width() == 0 || surface.height() == 0 {
            return;
        }
        if surface.depth() != PixelDepth::U8 {
            *surface = russet_imaging::pinch(surface, amount);
            return;
        }
        let mut u = FilterUniform::zeroed();
        u.i[0] = surface.width() as i32;
        u.i[1] = surface.height() as i32;
        u.f[0] = (amount / 128.0) as f32;
        self.dispatch_distort(device, queue, surface, &self.pinch_u8, &self.dummy_f32, u);
    }

    fn dispatch_distort(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        pipeline: &wgpu::ComputePipeline,
        aux_f32: &wgpu::Buffer,
        u: FilterUniform,
    ) {
        let w = surface.width();
        let h = surface.height();
        let src_buf = create_buffer_with_data(
            device,
            "russet_distort_src",
            wgpu::BufferUsages::STORAGE,
            surface.bytes(),
        );
        let dst_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("russet_distort_dst"),
            size: surface.bytes().len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let ub = create_uniform_buf(device, &u);
        let bg = self.bind(device, &dst_buf, &src_buf, aux_f32, &self.dummy_i32, &ub);

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_distort_enc"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bg, &[]);
            let (gx, gy) = dispatch_2d_dims(w, h);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        self.submit_and_readback(device, queue, encoder, &dst_buf, surface);
    }

    /// Runs one `GpuBatchOp` in place on `surface` using the compact 4 B/px + 8 B/px VRAM path
    /// and persistent pinned staging upload (no `Arc<Surface>` clone needed).
    pub(crate) fn run_single_op_in_place(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        op: GpuBatchOp,
    ) -> bool {
        if surface.depth() != PixelDepth::U8
            || surface.width() == 0
            || surface.height() == 0
            || !self.supports_batch_op(&op)
        {
            return false;
        }
        let w = surface.width();
        let h = surface.height();
        let ops = [op];
        if let Some(out) = self.execute_ops_vram(
            device,
            queue,
            BatchSource::Bytes(surface.bytes()),
            w,
            h,
            &ops,
            true,
        ) {
            *surface = out;
            true
        } else {
            false
        }
    }

    fn required_batch_scratch(w: usize, h: usize, ops: &[GpuBatchOp]) -> u64 {
        let mut max_work = (w * h * 8) as u64;
        for op in ops {
            match *op {
                GpuBatchOp::GaussianBlur(r)
                | GpuBatchOp::UnsharpMask { radius: r, .. }
                | GpuBatchOp::HighPass(r) => {
                    if r > 2.0 {
                        let widths = if r <= 40.0 {
                            gaussian_box_widths(r)
                        } else {
                            let bw = ((2.0 * r).round() as usize) | 1;
                            vec![bw, bw, bw]
                        };
                        let pad: usize = widths.iter().map(|&bw| bw / 2).sum();
                        let cur_w = w + 2 * pad;
                        let cur_h = h + 2 * pad;
                        // Compact 4 B/px (u32) + 8 B/px (u16x2) work buffers
                        max_work = max_work.max((cur_w * cur_h * 8) as u64);
                    }
                }
                GpuBatchOp::MotionBlur { angle, distance } => {
                    let dist = distance.round().max(0.0) as i32;
                    if dist > 0 {
                        let (_, _, slope, transpose) = motion_blur_geometry(angle, dist);
                        let mw = if transpose { h } else { w };
                        let mh = if transpose { w } else { h };
                        let pad_y = if slope.abs() >= 1e-6 {
                            (slope.abs() * mw as f64).ceil() as usize + 4
                        } else {
                            0
                        };
                        let hs = mh + 2 * pad_y;
                        max_work = max_work.max((mw * hs * 4) as u64);
                    }
                }
                _ => {}
            }
        }
        max_work
    }

    /// Executes an ordered sequence of GPU operations on `src` entirely inside VRAM using ONE
    /// `wgpu::CommandEncoder` submit on Windows DirectX 12, Linux Vulkan, or Metal:
    /// - 1-slot `Arc::ptr_eq` VRAM source cache (zero PCIe upload on hit, VRAM-to-VRAM DMA blit)
    /// - Persistent pinned host-to-VRAM staging upload on cache miss (ReBAR/APU friendly)
    /// - Single uniform-ring upload for the entire batch
    /// - Deduplicated auxiliary buffers (LUTs, FIR kernels, motion-blur shifts)
    /// - Compact 4 B/px + 8 B/px blur/motion-blur and on-chip workgroup-SRAM Perreault-Hebert Median
    /// - Single optional readback at the end (`writeback == true`)
    pub(crate) fn execute_batch(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        src: &Arc<Surface>,
        ops: &[GpuBatchOp],
        writeback: bool,
    ) -> Option<Surface> {
        if src.depth() != PixelDepth::U8 || src.width() == 0 || src.height() == 0 || ops.is_empty()
        {
            return None;
        }
        self.execute_ops_vram(
            device,
            queue,
            BatchSource::CachedArc(src),
            src.width(),
            src.height(),
            ops,
            writeback,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_ops_vram(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        source: BatchSource<'_>,
        width: u32,
        height: u32,
        ops: &[GpuBatchOp],
        writeback: bool,
    ) -> Option<Surface> {
        if width == 0 || height == 0 || ops.is_empty() {
            return None;
        }
        if !ops.iter().all(|op| self.supports_batch_op(op)) {
            return None;
        }
        let w = width as usize;
        let h = height as usize;
        let img_bytes = (w * h * 4) as u64;
        let work_bytes = Self::required_batch_scratch(w, h, ops);
        if img_bytes > self.max_storage_binding || work_bytes > self.max_storage_binding {
            return None;
        }

        #[derive(Clone, Copy)]
        enum BufSlot {
            Img0,
            Img1,
            WorkA,
            WorkB,
            DummyU32,
        }
        #[derive(Clone, Copy)]
        enum AuxSlot {
            Dummy,
            F32(usize),
            I32(usize),
        }
        struct DispatchStep {
            pipeline_idx: usize,
            dst: BufSlot,
            src: BufSlot,
            aux_f32: AuxSlot,
            aux_i32: AuxSlot,
            uniform_idx: usize,
            gx: u32,
            gy: u32,
        }

        // Pipeline table indices for compact batch dispatch
        const P_PAD_U8: usize = 0;
        const P_TRANSPOSE_U8: usize = 1;
        const P_BOX_H_U16: usize = 2;
        const P_BOX_V_U8: usize = 3;
        const P_FIR_H_U8: usize = 4;
        const P_FIR_V_U8: usize = 5;
        const P_USM_COMPACT: usize = 6;
        const P_HP_COMPACT: usize = 7;
        const P_MB_BOX_U8: usize = 8;
        const P_MB_SHEAR_U8: usize = 9;
        const P_MEDIAN_16K: usize = 10;
        const P_MEDIAN_32K: usize = 11;
        const P_LUT_RGB8: usize = 12;
        const P_HUESAT: usize = 13;
        const P_CONV3X3: usize = 14;
        const P_INVERT: usize = 15;
        const P_DESAT: usize = 16;

        let mut uniforms: Vec<FilterUniform> = Vec::with_capacity(ops.len() * 4);
        let mut steps: Vec<DispatchStep> = Vec::with_capacity(ops.len() * 4);
        let mut aux_f32_bufs: Vec<wgpu::Buffer> = Vec::new();
        let mut aux_f32_dedup: HashMap<Vec<u8>, usize> = HashMap::new();
        let mut aux_i32_bufs: Vec<wgpu::Buffer> = Vec::new();
        let mut aux_i32_dedup: HashMap<Vec<u8>, usize> = HashMap::new();

        let intern_f32 = |data: &[f32],
                          bufs: &mut Vec<wgpu::Buffer>,
                          map: &mut HashMap<Vec<u8>, usize>|
         -> AuxSlot {
            let bytes = bytemuck::cast_slice::<f32, u8>(data);
            if let Some(&idx) = map.get(bytes) {
                return AuxSlot::F32(idx);
            }
            let idx = bufs.len();
            bufs.push(create_buffer_with_data(
                device,
                "russet_batch_aux_f32",
                wgpu::BufferUsages::STORAGE,
                bytes,
            ));
            map.insert(bytes.to_vec(), idx);
            AuxSlot::F32(idx)
        };
        let intern_i32 = |data: &[i32],
                          bufs: &mut Vec<wgpu::Buffer>,
                          map: &mut HashMap<Vec<u8>, usize>|
         -> AuxSlot {
            let bytes = bytemuck::cast_slice::<i32, u8>(data);
            if let Some(&idx) = map.get(bytes) {
                return AuxSlot::I32(idx);
            }
            let idx = bufs.len();
            bufs.push(create_buffer_with_data(
                device,
                "russet_batch_aux_i32",
                wgpu::BufferUsages::STORAGE,
                bytes,
            ));
            map.insert(bytes.to_vec(), idx);
            AuxSlot::I32(idx)
        };

        let push_step = |uniforms: &mut Vec<FilterUniform>,
                         steps: &mut Vec<DispatchStep>,
                         pipeline_idx: usize,
                         dst: BufSlot,
                         src_s: BufSlot,
                         aux_f32: AuxSlot,
                         aux_i32: AuxSlot,
                         u: FilterUniform,
                         gx: u32,
                         gy: u32| {
            let uniform_idx = uniforms.len();
            uniforms.push(u);
            steps.push(DispatchStep {
                pipeline_idx,
                dst,
                src: src_s,
                aux_f32,
                aux_i32,
                uniform_idx,
                gx,
                gy,
            });
        };

        let count = (w * h) as u32;
        let mut cur_is_0 = true;

        for op in ops {
            let (cur_slot, alt_slot) = if cur_is_0 {
                (BufSlot::Img0, BufSlot::Img1)
            } else {
                (BufSlot::Img1, BufSlot::Img0)
            };

            match *op {
                GpuBatchOp::GaussianBlur(radius)
                | GpuBatchOp::UnsharpMask { radius, .. }
                | GpuBatchOp::HighPass(radius) => {
                    let combine = match *op {
                        GpuBatchOp::GaussianBlur(_) => {
                            if radius <= 0.05 {
                                continue;
                            }
                            GaussianCombine::Blur
                        }
                        GpuBatchOp::UnsharpMask {
                            amount, threshold, ..
                        } => {
                            if amount <= 0.0 || radius <= 0.05 {
                                continue;
                            }
                            GaussianCombine::Unsharp {
                                scale: amount / 100.0,
                                threshold,
                            }
                        }
                        GpuBatchOp::HighPass(_) => GaussianCombine::HighPass,
                        _ => unreachable!(),
                    };

                    let blur_dst = if radius <= 2.0 {
                        let (half, sum) = gaussian_half_kernel(radius);
                        let rad = half.len() - 1;
                        let mut full = vec![0i32; 2 * rad + 1];
                        for i in 0..=rad {
                            full[rad + i] = half[i];
                            full[rad - i] = half[i];
                        }
                        let k_slot = intern_i32(&full, &mut aux_i32_bufs, &mut aux_i32_dedup);
                        let mut u_fir = FilterUniform::zeroed();
                        u_fir.i[0] = w as i32;
                        u_fir.i[1] = h as i32;
                        u_fir.i[2] = rad as i32;
                        u_fir.i[3] = sum;
                        u_fir.i[4] = sum / 2;
                        let (gx, gy) = dispatch_2d_dims(w as u32, h as u32);
                        push_step(
                            &mut uniforms,
                            &mut steps,
                            P_FIR_H_U8,
                            BufSlot::WorkA,
                            cur_slot,
                            AuxSlot::Dummy,
                            k_slot,
                            u_fir,
                            gx,
                            gy,
                        );
                        let v_dst = if matches!(combine, GaussianCombine::Blur) {
                            cur_slot
                        } else {
                            BufSlot::WorkB
                        };
                        push_step(
                            &mut uniforms,
                            &mut steps,
                            P_FIR_V_U8,
                            v_dst,
                            BufSlot::WorkA,
                            AuxSlot::Dummy,
                            k_slot,
                            u_fir,
                            gx,
                            gy,
                        );
                        v_dst
                    } else {
                        let widths = if radius <= 40.0 {
                            gaussian_box_widths(radius)
                        } else {
                            let bw = ((2.0 * radius).round() as usize) | 1;
                            vec![bw, bw, bw]
                        };
                        let pad: usize = widths.iter().map(|&bw| bw / 2).sum();
                        let mut cur_w = w + 2 * pad;
                        let mut cur_h = h + 2 * pad;

                        let mut u_pad = FilterUniform::zeroed();
                        u_pad.i[0] = w as i32;
                        u_pad.i[1] = h as i32;
                        u_pad.i[2] = pad as i32;
                        u_pad.i[3] = cur_w as i32;
                        u_pad.i[4] = cur_h as i32;
                        let (pgx, pgy) = dispatch_2d_dims(cur_w as u32, cur_h as u32);
                        push_step(
                            &mut uniforms,
                            &mut steps,
                            P_PAD_U8,
                            BufSlot::WorkA,
                            cur_slot,
                            AuxSlot::Dummy,
                            AuxSlot::Dummy,
                            u_pad,
                            pgx,
                            pgy,
                        );

                        const BOX_CHUNK: usize = 256;
                        let num_w = widths.len();
                        let mut final_dst = BufSlot::WorkA;
                        for (wi, &bw) in widths.iter().enumerate() {
                            let next_w = cur_w - (bw - 1);
                            let mut uh = FilterUniform::zeroed();
                            uh.i[0] = cur_w as i32;
                            uh.i[1] = next_w as i32;
                            uh.i[2] = cur_h as i32;
                            uh.i[3] = bw as i32;
                            uh.i[4] = BOX_CHUNK as i32;
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_BOX_H_U16,
                                BufSlot::WorkB,
                                BufSlot::WorkA,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                uh,
                                next_w.div_ceil(BOX_CHUNK) as u32,
                                cur_h.div_ceil(64) as u32,
                            );

                            let next_h = cur_h - (bw - 1);
                            let denom = (bw * bw) as i32;
                            let mut uv = FilterUniform::zeroed();
                            uv.i[0] = next_w as i32;
                            uv.i[1] = cur_h as i32;
                            uv.i[2] = next_h as i32;
                            uv.i[3] = bw as i32;
                            uv.i[4] = denom;
                            uv.i[5] = denom / 2;
                            uv.i[6] = BOX_CHUNK as i32;
                            let is_last = wi + 1 == num_w;
                            let v_dst = if is_last && matches!(combine, GaussianCombine::Blur) {
                                cur_slot
                            } else {
                                BufSlot::WorkA
                            };
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_BOX_V_U8,
                                v_dst,
                                BufSlot::WorkB,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                uv,
                                next_w.div_ceil(64) as u32,
                                next_h.div_ceil(BOX_CHUNK) as u32,
                            );
                            final_dst = v_dst;
                            cur_w = next_w;
                            cur_h = next_h;
                        }
                        final_dst
                    };

                    match combine {
                        GaussianCombine::Blur => {}
                        GaussianCombine::Unsharp { scale, threshold } => {
                            let mut uf = FilterUniform::zeroed();
                            uf.i[0] = count as i32;
                            uf.i[1] = threshold as i32;
                            uf.f[0] = scale as f32;
                            let (gx, gy) = dispatch_1d_dims(count);
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_USM_COMPACT,
                                cur_slot,
                                blur_dst,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                uf,
                                gx,
                                gy,
                            );
                        }
                        GaussianCombine::HighPass => {
                            let mut uf = FilterUniform::zeroed();
                            uf.i[0] = count as i32;
                            let (gx, gy) = dispatch_1d_dims(count);
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_HP_COMPACT,
                                cur_slot,
                                blur_dst,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                uf,
                                gx,
                                gy,
                            );
                        }
                    }
                }
                GpuBatchOp::MotionBlur { angle, distance } => {
                    let dist = (distance.round() as i32).max(0);
                    if dist == 0 {
                        continue;
                    }
                    let (dx_total, _, slope, transpose) = motion_blur_geometry(angle, dist);
                    let mw = if transpose { h } else { w };
                    let mh = if transpose { w } else { h };
                    let taps = (dx_total + 1).max(1);
                    let left = (taps - 1) / 2;
                    let right = (taps - 1) - left;
                    let bias = ((taps - 2) / 2).max(0);
                    let is_oblique = slope.abs() >= 1e-6;
                    const MB_BOX_CHUNK: usize = 256;

                    if !is_oblique {
                        if !transpose {
                            let mut u_box = FilterUniform::zeroed();
                            u_box.i[0] = mw as i32;
                            u_box.i[1] = mh as i32;
                            u_box.i[2] = left;
                            u_box.i[3] = right;
                            u_box.i[4] = taps;
                            u_box.i[5] = bias;
                            u_box.i[6] = MB_BOX_CHUNK as i32;
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_MB_BOX_U8,
                                alt_slot,
                                cur_slot,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                u_box,
                                mw.div_ceil(MB_BOX_CHUNK) as u32,
                                mh.div_ceil(64) as u32,
                            );
                            cur_is_0 = !cur_is_0;
                        } else {
                            let mut u_pad = FilterUniform::zeroed();
                            u_pad.i[0] = mw as i32;
                            u_pad.i[1] = mh as i32;
                            u_pad.i[3] = mw as i32;
                            u_pad.i[4] = mh as i32;
                            u_pad.i[5] = 1;
                            let (gx, gy) = dispatch_2d_dims(mw as u32, mh as u32);
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_PAD_U8,
                                BufSlot::WorkA,
                                cur_slot,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                u_pad,
                                gx,
                                gy,
                            );
                            let mut u_box = FilterUniform::zeroed();
                            u_box.i[0] = mw as i32;
                            u_box.i[1] = mh as i32;
                            u_box.i[2] = left;
                            u_box.i[3] = right;
                            u_box.i[4] = taps;
                            u_box.i[5] = bias;
                            u_box.i[6] = MB_BOX_CHUNK as i32;
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_MB_BOX_U8,
                                BufSlot::WorkB,
                                BufSlot::WorkA,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                u_box,
                                mw.div_ceil(MB_BOX_CHUNK) as u32,
                                mh.div_ceil(64) as u32,
                            );
                            let mut u_tr = FilterUniform::zeroed();
                            u_tr.i[0] = mw as i32;
                            u_tr.i[1] = mh as i32;
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_TRANSPOSE_U8,
                                cur_slot,
                                BufSlot::WorkB,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                u_tr,
                                gx,
                                gy,
                            );
                        }
                    } else {
                        let pad_y = (slope.abs() * mw as f64).ceil() as usize + 4;
                        let hs = mh + 2 * pad_y;
                        let shifts: Vec<f32> = (0..mw)
                            .map(|x| ((((x as f64) + 0.5) * slope * 256.0).round() / 256.0) as f32)
                            .collect();
                        let shifts_slot =
                            intern_f32(&shifts, &mut aux_f32_bufs, &mut aux_f32_dedup);
                        let (gx, gy) = dispatch_2d_dims(mw as u32, mh as u32);
                        let (gxs, gys) = dispatch_2d_dims(mw as u32, hs as u32);

                        let sh1_src = if transpose {
                            let mut u_pad = FilterUniform::zeroed();
                            u_pad.i[0] = mw as i32;
                            u_pad.i[1] = mh as i32;
                            u_pad.i[3] = mw as i32;
                            u_pad.i[4] = mh as i32;
                            u_pad.i[5] = 1;
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_PAD_U8,
                                BufSlot::WorkA,
                                cur_slot,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                u_pad,
                                gx,
                                gy,
                            );
                            BufSlot::WorkA
                        } else {
                            cur_slot
                        };

                        let mut u_sh1 = FilterUniform::zeroed();
                        u_sh1.i[0] = mw as i32;
                        u_sh1.i[1] = mh as i32;
                        u_sh1.i[2] = hs as i32;
                        u_sh1.i[3] = pad_y as i32;
                        u_sh1.i[4] = 255;
                        u_sh1.f[0] = -1.0;
                        push_step(
                            &mut uniforms,
                            &mut steps,
                            P_MB_SHEAR_U8,
                            BufSlot::WorkB,
                            sh1_src,
                            shifts_slot,
                            AuxSlot::Dummy,
                            u_sh1,
                            gxs,
                            gys,
                        );

                        let mut u_box = FilterUniform::zeroed();
                        u_box.i[0] = mw as i32;
                        u_box.i[1] = hs as i32;
                        u_box.i[2] = left;
                        u_box.i[3] = right;
                        u_box.i[4] = taps;
                        u_box.i[5] = bias;
                        u_box.i[6] = MB_BOX_CHUNK as i32;
                        push_step(
                            &mut uniforms,
                            &mut steps,
                            P_MB_BOX_U8,
                            BufSlot::WorkA,
                            BufSlot::WorkB,
                            AuxSlot::Dummy,
                            AuxSlot::Dummy,
                            u_box,
                            mw.div_ceil(MB_BOX_CHUNK) as u32,
                            hs.div_ceil(64) as u32,
                        );

                        let mut u_sh2 = FilterUniform::zeroed();
                        u_sh2.i[0] = mw as i32;
                        u_sh2.i[1] = hs as i32;
                        u_sh2.i[2] = mh as i32;
                        u_sh2.i[3] = pad_y as i32;
                        u_sh2.i[4] = 255;
                        u_sh2.f[0] = 1.0;
                        if !transpose {
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_MB_SHEAR_U8,
                                cur_slot,
                                BufSlot::WorkA,
                                shifts_slot,
                                AuxSlot::Dummy,
                                u_sh2,
                                gx,
                                gy,
                            );
                        } else {
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_MB_SHEAR_U8,
                                BufSlot::WorkB,
                                BufSlot::WorkA,
                                shifts_slot,
                                AuxSlot::Dummy,
                                u_sh2,
                                gx,
                                gy,
                            );
                            let mut u_tr = FilterUniform::zeroed();
                            u_tr.i[0] = mw as i32;
                            u_tr.i[1] = mh as i32;
                            push_step(
                                &mut uniforms,
                                &mut steps,
                                P_TRANSPOSE_U8,
                                cur_slot,
                                BufSlot::WorkB,
                                AuxSlot::Dummy,
                                AuxSlot::Dummy,
                                u_tr,
                                gx,
                                gy,
                            );
                        }
                    }
                }
                GpuBatchOp::Median(radius) => {
                    if radius == 0 {
                        continue;
                    }
                    let (use_32k, w_strip) = self.median_tile_config(radius)?;
                    let tile_h = 64usize;
                    let win = 2 * radius + 1;
                    let mut um = FilterUniform::zeroed();
                    um.i[0] = w as i32;
                    um.i[1] = h as i32;
                    um.i[2] = radius as i32;
                    um.i[3] = w_strip as i32;
                    um.i[4] = tile_h as i32;
                    um.i[5] = ((win * win) / 2) as i32;
                    um.i[6] = 0;
                    um.i[7] = h as i32;
                    push_step(
                        &mut uniforms,
                        &mut steps,
                        if use_32k { P_MEDIAN_32K } else { P_MEDIAN_16K },
                        alt_slot,
                        cur_slot,
                        AuxSlot::Dummy,
                        AuxSlot::Dummy,
                        um,
                        w.div_ceil(w_strip) as u32,
                        h.div_ceil(tile_h) as u32,
                    );
                    cur_is_0 = !cur_is_0;
                }
                GpuBatchOp::LutRgb8 {
                    ref r,
                    ref g,
                    ref b,
                } => {
                    let mut lut_i32 = Vec::with_capacity(768);
                    lut_i32.extend(r.iter().map(|&v| v as i32));
                    lut_i32.extend(g.iter().map(|&v| v as i32));
                    lut_i32.extend(b.iter().map(|&v| v as i32));
                    let lut_slot = intern_i32(&lut_i32, &mut aux_i32_bufs, &mut aux_i32_dedup);
                    let mut ul = FilterUniform::zeroed();
                    ul.i[0] = count as i32;
                    let (gx, gy) = dispatch_1d_dims(count);
                    push_step(
                        &mut uniforms,
                        &mut steps,
                        P_LUT_RGB8,
                        cur_slot,
                        BufSlot::DummyU32,
                        AuxSlot::Dummy,
                        lut_slot,
                        ul,
                        gx,
                        gy,
                    );
                }
                GpuBatchOp::HueSatMaster { hue, sat, light } => {
                    let h_shift = ((hue as f64) * 1530.0 / 360.0).round() as i32;
                    let h_shift_mod = h_shift.rem_euclid(1530);
                    let s_byte_pos = (sat.abs() * 255) / 100;
                    let s_byte_neg = ((sat.abs() as f64) * 255.0 / 100.0).round() as i32;
                    let l_scale = if light < 0 {
                        (255.0 * (1.0 + light as f64 / 100.0)).round() as i32
                    } else {
                        (255.0 * light as f64 / 100.0).round() as i32
                    };
                    let mut uhs = FilterUniform::zeroed();
                    uhs.i[0] = count as i32;
                    uhs.i[1] = h_shift_mod;
                    uhs.i[2] = sat;
                    uhs.i[3] = s_byte_pos;
                    uhs.i[4] = s_byte_neg;
                    uhs.i[5] = light;
                    uhs.i[6] = l_scale;
                    let (gx, gy) = dispatch_1d_dims(count);
                    push_step(
                        &mut uniforms,
                        &mut steps,
                        P_HUESAT,
                        cur_slot,
                        BufSlot::DummyU32,
                        AuxSlot::Dummy,
                        AuxSlot::Dummy,
                        uhs,
                        gx,
                        gy,
                    );
                }
                GpuBatchOp::Sharpen3x3 | GpuBatchOp::SharpenMore3x3 => {
                    let is_more = matches!(*op, GpuBatchOp::SharpenMore3x3);
                    let mut uc = FilterUniform::zeroed();
                    uc.i[0] = w as i32;
                    uc.i[1] = h as i32;
                    uc.i[2] = if is_more { 12 } else { 8 };
                    uc.i[3] = -1;
                    uc.i[4] = if is_more { -1 } else { 0 };
                    uc.i[5] = 2;
                    uc.i[6] = 2;
                    let (gx, gy) = dispatch_2d_dims(w as u32, h as u32);
                    push_step(
                        &mut uniforms,
                        &mut steps,
                        P_CONV3X3,
                        alt_slot,
                        cur_slot,
                        AuxSlot::Dummy,
                        AuxSlot::Dummy,
                        uc,
                        gx,
                        gy,
                    );
                    cur_is_0 = !cur_is_0;
                }
                GpuBatchOp::Invert => {
                    let mut ui = FilterUniform::zeroed();
                    ui.i[0] = count as i32;
                    let (gx, gy) = dispatch_1d_dims(count);
                    push_step(
                        &mut uniforms,
                        &mut steps,
                        P_INVERT,
                        cur_slot,
                        BufSlot::DummyU32,
                        AuxSlot::Dummy,
                        AuxSlot::Dummy,
                        ui,
                        gx,
                        gy,
                    );
                }
                GpuBatchOp::Desaturate => {
                    let mut ud = FilterUniform::zeroed();
                    ud.i[0] = count as i32;
                    let (gx, gy) = dispatch_1d_dims(count);
                    push_step(
                        &mut uniforms,
                        &mut steps,
                        P_DESAT,
                        cur_slot,
                        BufSlot::DummyU32,
                        AuxSlot::Dummy,
                        AuxSlot::Dummy,
                        ud,
                        gx,
                        gy,
                    );
                }
            }
        }

        // Pack all uniforms for the entire batch into ONE aligned byte vector
        let u_stride = self.uniform_align as usize;
        let u_size = std::mem::size_of::<FilterUniform>();
        let uniform_bytes = (uniforms.len().max(1) * u_stride) as u64;
        let mut uniform_blob = vec![0u8; uniform_bytes as usize];
        for (i, u) in uniforms.iter().enumerate() {
            let off = i * u_stride;
            uniform_blob[off..off + u_size].copy_from_slice(bytemuck::bytes_of(u));
        }

        let mut pool_guard = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let pool = &mut *pool_guard;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_vram_batch_enc"),
        });

        // Ensure VRAM ping-pong, scratch, uniform ring, and readback buffers
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.img_0,
            device,
            "russet_vram_img_0",
            img_bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.img_1,
            device,
            "russet_vram_img_1",
            img_bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.buf_a,
            device,
            "russet_scratch_a",
            work_bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.buf_b,
            device,
            "russet_scratch_b",
            work_bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.uniform_ring,
            device,
            "russet_batch_uniform_ring",
            uniform_bytes,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        if writeback {
            let _ = GpuScratchPool::ensure_buf(
                &mut pool.readback,
                device,
                "russet_scratch_readback",
                img_bytes,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            );
        }

        // 1. Source upload / 1-slot Arc::ptr_eq VRAM source cache (zero PCIe upload on hit!)
        match source {
            BatchSource::CachedArc(src) => {
                let cache_hit =
                    pool.src_cache
                        .as_ref()
                        .is_some_and(|(cached_arc, cached_len, _)| {
                            Arc::ptr_eq(cached_arc, src) && *cached_len == img_bytes
                        });
                if !cache_hit {
                    let aligned = (img_bytes.max(64) + 255) & !255;
                    let buf = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("russet_vram_src_cache"),
                        size: aligned,
                        usage: wgpu::BufferUsages::STORAGE
                            | wgpu::BufferUsages::COPY_SRC
                            | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    GpuScratchPool::upload_pinned(
                        &mut pool.upload_staging,
                        device,
                        &mut encoder,
                        &buf,
                        src.bytes(),
                    );
                    pool.src_cache = Some((Arc::clone(src), img_bytes, buf));
                }
                let src_cache_buf = &pool.src_cache.as_ref().unwrap().2;
                let img_0_ref = &pool.img_0.as_ref().unwrap().1;
                // 2. VRAM-to-VRAM DMA blit from cached source -> img_0 (zero PCIe traffic!)
                encoder.copy_buffer_to_buffer(src_cache_buf, 0, img_0_ref, 0, img_bytes);
            }
            BatchSource::Bytes(raw) => {
                let img_0_ref = &pool.img_0.as_ref().unwrap().1;
                GpuScratchPool::upload_pinned(
                    &mut pool.upload_staging,
                    device,
                    &mut encoder,
                    img_0_ref,
                    raw,
                );
            }
        }

        let img_0 = &pool.img_0.as_ref().unwrap().1;
        let img_1 = &pool.img_1.as_ref().unwrap().1;
        let work_a = &pool.buf_a.as_ref().unwrap().1;
        let work_b = &pool.buf_b.as_ref().unwrap().1;
        let uniform_ring = &pool.uniform_ring.as_ref().unwrap().1;

        queue.write_buffer(uniform_ring, 0, &uniform_blob);

        let resolve_buf = |slot: BufSlot| -> &wgpu::Buffer {
            match slot {
                BufSlot::Img0 => img_0,
                BufSlot::Img1 => img_1,
                BufSlot::WorkA => work_a,
                BufSlot::WorkB => work_b,
                BufSlot::DummyU32 => &self.dummy_u32,
            }
        };

        let mut bind_groups = Vec::with_capacity(steps.len());
        for st in &steps {
            let af = match st.aux_f32 {
                AuxSlot::Dummy => &self.dummy_f32,
                AuxSlot::F32(i) => &aux_f32_bufs[i],
                AuxSlot::I32(_) => &self.dummy_f32,
            };
            let ai = match st.aux_i32 {
                AuxSlot::Dummy => &self.dummy_i32,
                AuxSlot::I32(i) => &aux_i32_bufs[i],
                AuxSlot::F32(_) => &self.dummy_i32,
            };
            bind_groups.push(self.bind_at(
                device,
                resolve_buf(st.dst),
                resolve_buf(st.src),
                af,
                ai,
                uniform_ring,
                (st.uniform_idx as u64) * self.uniform_align,
            ));
        }

        // 3. Encode ALL operations back-to-back inside ONE single ComputePass!
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("russet_vram_batch_pass"),
                timestamp_writes: None,
            });
            for (i, st) in steps.iter().enumerate() {
                let pipe = match st.pipeline_idx {
                    P_PAD_U8 => &self.pad_u8_to_u8,
                    P_TRANSPOSE_U8 => &self.transpose_u8_out,
                    P_BOX_H_U16 => &self.box_h_u8_to_u16,
                    P_BOX_V_U8 => &self.box_v_u16_div_to_u8,
                    P_FIR_H_U8 => &self.fir_h_u8,
                    P_FIR_V_U8 => &self.fir_v_u8,
                    P_USM_COMPACT => &self.unsharp_combine_u8_compact,
                    P_HP_COMPACT => &self.highpass_combine_u8_compact,
                    P_MB_BOX_U8 => &self.motion_blur_box_h_u8,
                    P_MB_SHEAR_U8 => &self.motion_blur_v_shear_u8,
                    P_MEDIAN_16K => &self.median_sram_u8_16k,
                    P_MEDIAN_32K => self
                        .median_sram_u8_32k
                        .as_ref()
                        .unwrap_or(&self.median_sram_u8_16k),
                    P_LUT_RGB8 => &self.lut_rgb8,
                    P_HUESAT => &self.hue_sat_master_rgb8,
                    P_CONV3X3 => &self.convolve3x3_cross_u8,
                    P_INVERT => &self.invert_rgb8,
                    _ => &self.desaturate_rgb8,
                };
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, &bind_groups[i], &[]);
                pass.dispatch_workgroups(st.gx, st.gy, 1);
            }
        }

        let final_buf = if cur_is_0 { img_0 } else { img_1 };
        if !writeback {
            queue.submit(Some(encoder.finish()));
            device.poll(wgpu::Maintain::Wait);
            return None;
        }

        let readback = &pool.readback.as_ref().unwrap().1;
        encoder.copy_buffer_to_buffer(final_buf, 0, readback, 0, img_bytes);
        queue.submit(Some(encoder.finish()));

        let slice = readback.slice(0..img_bytes);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::Maintain::Wait);
        if matches!(rx.recv(), Ok(Ok(()))) {
            let mapped = slice.get_mapped_range();
            let mut out = vec![0u8; img_bytes as usize];
            out.copy_from_slice(&mapped);
            drop(mapped);
            readback.unmap();
            Surface::from_rgba8(width, height, out).ok()
        } else {
            None
        }
    }

    fn median_tile_config(&self, radius: usize) -> Option<(bool, usize)> {
        if radius == 0 || radius > self.max_median_radius() {
            return None;
        }
        if self.median_sram_u8_32k.is_some() {
            let max_strip = if radius <= 24 { 64 } else { 32 };
            let w_strip = 112usize.saturating_sub(2 * radius).min(max_strip);
            if w_strip > 0 {
                return Some((true, w_strip));
            }
        }
        let w_strip = 56usize.saturating_sub(2 * radius).min(32);
        if w_strip > 0 {
            Some((false, w_strip))
        } else {
            None
        }
    }

    /// On-chip Workgroup-SRAM `O(1)` Perreault-Hebert Median (`1 <= r <= 40` on 32 KB GPUs,
    /// `1 <= r <= 24` on 16 KB baseline GPUs; 0-bit exact vs CPU).
    pub(crate) fn median(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        radius: usize,
    ) -> bool {
        if radius == 0 || surface.width() == 0 || surface.height() == 0 {
            return true;
        }
        if surface.depth() != PixelDepth::U8 {
            return false;
        }
        let Some((use_32k, w_strip)) = self.median_tile_config(radius) else {
            return false;
        };
        let byte_len = surface.bytes().len() as u64;
        if byte_len > self.max_storage_binding {
            return false;
        }
        let w = surface.width() as usize;
        let h = surface.height() as usize;
        let tile_h = 64usize;
        let win = 2 * radius + 1;

        let mut um = FilterUniform::zeroed();
        um.i[0] = w as i32;
        um.i[1] = h as i32;
        um.i[2] = radius as i32;
        um.i[3] = w_strip as i32;
        um.i[4] = tile_h as i32;
        um.i[5] = ((win * win) / 2) as i32;
        um.i[6] = 0;
        um.i[7] = h as i32;
        let ub = create_uniform_buf(device, &um);

        let mut pool_guard = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let pool = &mut *pool_guard;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_median_sram_enc"),
        });
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.img_0,
            device,
            "russet_vram_img_0",
            byte_len,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.img_1,
            device,
            "russet_vram_img_1",
            byte_len,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.readback,
            device,
            "russet_scratch_readback",
            byte_len,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        let src_vram = &pool.img_0.as_ref().unwrap().1;
        let dst_vram = &pool.img_1.as_ref().unwrap().1;
        let readback = &pool.readback.as_ref().unwrap().1;

        GpuScratchPool::upload_pinned(
            &mut pool.upload_staging,
            device,
            &mut encoder,
            src_vram,
            surface.bytes(),
        );
        let bg = self.bind(
            device,
            dst_vram,
            src_vram,
            &self.dummy_f32,
            &self.dummy_i32,
            &ub,
        );
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            let pipe = if use_32k {
                self.median_sram_u8_32k
                    .as_ref()
                    .unwrap_or(&self.median_sram_u8_16k)
            } else {
                &self.median_sram_u8_16k
            };
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(w.div_ceil(w_strip) as u32, h.div_ceil(tile_h) as u32, 1);
        }
        Self::submit_and_readback_into(device, queue, encoder, dst_vram, readback, surface);
        true
    }

    /// Test helper: explicitly exercises the 16 KB universal Workgroup-SRAM Median kernel
    /// (`median_sram_u8_16k`, `1 <= r <= 24`) even on 32 KB+ GPUs.
    #[cfg(test)]
    pub(crate) fn median_16k_for_test(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &mut Surface,
        radius: usize,
    ) -> bool {
        let w_strip = 56usize.saturating_sub(2 * radius).min(32);
        if radius == 0 || w_strip == 0 || surface.depth() != PixelDepth::U8 {
            return false;
        }
        let byte_len = surface.bytes().len() as u64;
        let w = surface.width() as usize;
        let h = surface.height() as usize;
        let tile_h = 64usize;
        let win = 2 * radius + 1;
        let mut um = FilterUniform::zeroed();
        um.i[0] = w as i32;
        um.i[1] = h as i32;
        um.i[2] = radius as i32;
        um.i[3] = w_strip as i32;
        um.i[4] = tile_h as i32;
        um.i[5] = ((win * win) / 2) as i32;
        um.i[6] = 0;
        um.i[7] = h as i32;
        let ub = create_uniform_buf(device, &um);

        let mut pool_guard = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let pool = &mut *pool_guard;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_median_16k_test_enc"),
        });
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.img_0,
            device,
            "russet_vram_img_0",
            byte_len,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.img_1,
            device,
            "russet_vram_img_1",
            byte_len,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.readback,
            device,
            "russet_scratch_readback",
            byte_len,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        let src_vram = &pool.img_0.as_ref().unwrap().1;
        let dst_vram = &pool.img_1.as_ref().unwrap().1;
        let readback = &pool.readback.as_ref().unwrap().1;
        GpuScratchPool::upload_pinned(
            &mut pool.upload_staging,
            device,
            &mut encoder,
            src_vram,
            surface.bytes(),
        );
        let bg = self.bind(
            device,
            dst_vram,
            src_vram,
            &self.dummy_f32,
            &self.dummy_i32,
            &ub,
        );
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.median_sram_u8_16k);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(w.div_ceil(w_strip) as u32, h.div_ceil(tile_h) as u32, 1);
        }
        Self::submit_and_readback_into(device, queue, encoder, dst_vram, readback, surface);
        true
    }

    /// Cross-platform WGSL Linear 32-bit Float Bayer RCD Demosaicing and Chromatic Highlight
    /// Reconstruction (runs on Windows DX12, Linux Vulkan, and Metal in ONE `CommandEncoder`).
    pub(crate) fn demosaic_rcd_f32(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        plane: &russet_imaging::raw_demosaic::RawSensorPlane,
    ) -> Option<Surface> {
        use russet_imaging::raw_demosaic::CfaPattern;
        let pat = match plane.cfa {
            CfaPattern::Rggb => 0i32,
            CfaPattern::Bggr => 1i32,
            CfaPattern::Grbg => 2i32,
            CfaPattern::Gbrg => 3i32,
            CfaPattern::XTrans(_) => return None,
        };
        let w = plane.width as usize;
        let h = plane.height as usize;
        let n = w * h;
        if w == 0 || h == 0 || plane.data.len() < n {
            return None;
        }
        let cfa_bytes = (n * std::mem::size_of::<f32>()) as u64;
        let dst_bytes = (n * 4 * std::mem::size_of::<f32>()) as u64;
        if dst_bytes > self.max_storage_binding {
            return None;
        }

        let wb_min = plane.wb_multipliers[0]
            .min(plane.wb_multipliers[1])
            .min(plane.wb_multipliers[2])
            .max(1e-5);
        let wb = [
            plane.wb_multipliers[0] / wb_min,
            plane.wb_multipliers[1] / wb_min,
            plane.wb_multipliers[2] / wb_min,
        ];

        let mut cfa_norm = vec![0.0f32; n];
        let mut clipped_bits = vec![0i32; n.div_ceil(32).max(1)];
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let idx = row + x;
                let ch = plane.cfa.color_at(x, y);
                let phase = match ch {
                    0 => 0,
                    1 => {
                        if (y & 1) == 0 {
                            1
                        } else {
                            2
                        }
                    }
                    _ => 3,
                };
                let bl = plane.black_level[phase];
                let wl = plane.white_level[phase].max(bl + 1.0);
                let lin = ((plane.data[idx] - bl) / (wl - bl)).max(0.0);
                if lin >= 0.985 {
                    clipped_bits[idx >> 5] |= 1i32 << (idx & 31);
                }
                cfa_norm[idx] = lin * wb[ch];
            }
        }

        let clip_bytes = (clipped_bits.len() * std::mem::size_of::<i32>()) as u64;
        let mut u = FilterUniform::zeroed();
        u.i[0] = w as i32;
        u.i[1] = h as i32;
        u.i[2] = pat;
        let ub = create_uniform_buf(device, &u);

        let mut pool = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.raw_cfa,
            device,
            "russet_raw_cfa",
            cfa_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.raw_a,
            device,
            "russet_raw_green",
            cfa_bytes,
            wgpu::BufferUsages::STORAGE,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.raw_clip,
            device,
            "russet_raw_clip_bits",
            clip_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.raw_b,
            device,
            "russet_raw_dst_f32",
            dst_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.readback,
            device,
            "russet_scratch_readback",
            dst_bytes,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );

        let cfa_buf = &pool.raw_cfa.as_ref().unwrap().1;
        let green_buf = &pool.raw_a.as_ref().unwrap().1;
        let clip_buf = &pool.raw_clip.as_ref().unwrap().1;
        let dst_buf = &pool.raw_b.as_ref().unwrap().1;
        let readback = &pool.readback.as_ref().unwrap().1;

        queue.write_buffer(cfa_buf, 0, bytemuck::cast_slice(&cfa_norm));
        queue.write_buffer(clip_buf, 0, bytemuck::cast_slice(&clipped_bits));

        let bg_green = self.bind(
            device,
            green_buf,
            &self.dummy_u32,
            cfa_buf,
            &self.dummy_i32,
            &ub,
        );
        let bg_chroma = self.bind(device, dst_buf, green_buf, cfa_buf, clip_buf, &ub);

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_raw_rcd_enc"),
        });
        let (gx, gy) = dispatch_2d_dims(plane.width, plane.height);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.raw_rcd_green_f32);
            pass.set_bind_group(0, &bg_green, &[]);
            pass.dispatch_workgroups(gx, gy, 1);

            pass.set_pipeline(&self.raw_rcd_chroma_f32);
            pass.set_bind_group(0, &bg_chroma, &[]);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        encoder.copy_buffer_to_buffer(dst_buf, 0, readback, 0, dst_bytes);
        queue.submit(Some(encoder.finish()));

        let slice = readback.slice(0..dst_bytes);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::Maintain::Wait);
        if matches!(rx.recv(), Ok(Ok(()))) {
            let mapped = slice.get_mapped_range();
            let mut out = vec![0.0f32; n * 4];
            bytemuck::cast_slice_mut::<f32, u8>(&mut out).copy_from_slice(&mapped);
            drop(mapped);
            readback.unmap();
            Surface::from_rgba32f(plane.width, plane.height, out, ColorEncoding::LinearRgb).ok()
        } else {
            None
        }
    }

    /// Cross-platform WGSL 3-Scale Ping-Pong Linear-RAW A-Trous Wavelet Denoiser
    /// (single `wgpu::CommandEncoder` submit, zero intermediate CPU readbacks).
    pub(crate) fn enhance_raw_denoise_f32(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &Surface,
        opts: &russet_imaging::raw_enhance::RawEnhanceOptions,
    ) -> Option<Surface> {
        let w = surface.width() as usize;
        let h = surface.height() as usize;
        if w == 0 || h == 0 {
            return None;
        }
        let lin = surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb);
        let src = lin.f32_slice()?;
        if opts.denoise_amount <= 0.1 && opts.color_denoise <= 0.1 {
            return Some(lin);
        }
        let n4 = w * h * 4;
        let bytes = (n4 * std::mem::size_of::<f32>()) as u64;
        if bytes > self.max_storage_binding {
            return None;
        }

        let luma_sigma = (opts.denoise_amount / 100.0).clamp(0.0, 1.0)
            * (0.14 - 0.06 * (opts.detail_preservation / 100.0).clamp(0.0, 1.0));
        let chroma_sigma = (opts.color_denoise / 100.0).clamp(0.0, 1.0) * 0.18;

        let mut u_bufs = Vec::with_capacity(3);
        for scale in 0..3 {
            let step = 1i32 << scale;
            let scale_att = 1.0 / (1.0 + scale as f32 * 0.55);
            let sig_y = (luma_sigma * scale_att).max(1e-5);
            let sig_c = (chroma_sigma * (1.0 + scale as f32 * 0.35)).max(1e-5);
            let mut u = FilterUniform::zeroed();
            u.i[0] = w as i32;
            u.i[1] = h as i32;
            u.i[2] = step;
            u.i[3] = i32::from(opts.denoise_amount > 0.1);
            u.i[4] = i32::from(opts.color_denoise > 0.1);
            u.f[0] = 1.0 / (2.0 * sig_y * sig_y);
            u.f[1] = 1.0 / (2.0 * sig_c * sig_c);
            u_bufs.push(create_uniform_buf(device, &u));
        }

        let mut pool_guard = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let pool = &mut *pool_guard;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_raw_denoise_enc"),
        });
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.raw_a,
            device,
            "russet_raw_denoise_a",
            bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.raw_b,
            device,
            "russet_raw_denoise_b",
            bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.readback,
            device,
            "russet_scratch_readback",
            bytes,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        let buf_a = &pool.raw_a.as_ref().unwrap().1;
        let buf_b = &pool.raw_b.as_ref().unwrap().1;
        let readback = &pool.readback.as_ref().unwrap().1;

        GpuScratchPool::upload_pinned(
            &mut pool.upload_staging,
            device,
            &mut encoder,
            buf_a,
            bytemuck::cast_slice(src),
        );

        let bg0 = self.bind(
            device,
            buf_b,
            buf_a,
            &self.dummy_f32,
            &self.dummy_i32,
            &u_bufs[0],
        );
        let bg1 = self.bind(
            device,
            buf_a,
            buf_b,
            &self.dummy_f32,
            &self.dummy_i32,
            &u_bufs[1],
        );
        let bg2 = self.bind(
            device,
            buf_b,
            buf_a,
            &self.dummy_f32,
            &self.dummy_i32,
            &u_bufs[2],
        );
        let (gx, gy) = dispatch_2d_dims(surface.width(), surface.height());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.raw_enhance_denoise_step_f32);
            pass.set_bind_group(0, &bg0, &[]);
            pass.dispatch_workgroups(gx, gy, 1);
            pass.set_bind_group(0, &bg1, &[]);
            pass.dispatch_workgroups(gx, gy, 1);
            pass.set_bind_group(0, &bg2, &[]);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        encoder.copy_buffer_to_buffer(buf_b, 0, readback, 0, bytes);
        queue.submit(Some(encoder.finish()));

        let slice = readback.slice(0..bytes);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::Maintain::Wait);
        if matches!(rx.recv(), Ok(Ok(()))) {
            let mapped = slice.get_mapped_range();
            let mut out = vec![0.0f32; n4];
            bytemuck::cast_slice_mut::<f32, u8>(&mut out).copy_from_slice(&mapped);
            drop(mapped);
            readback.unmap();
            Surface::from_rgba32f(
                surface.width(),
                surface.height(),
                out,
                ColorEncoding::LinearRgb,
            )
            .ok()
        } else {
            None
        }
    }

    /// 16. Cross-platform WGSL Linear-RAW Directional 2x Super Resolution (`2W x 2H`).
    pub(crate) fn enhance_raw_superres_2x_f32(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface: &Surface,
        detail_preservation: f32,
    ) -> Option<Surface> {
        let sw = surface.width() as usize;
        let sh = surface.height() as usize;
        if sw == 0 || sh == 0 {
            return None;
        }
        let lin = surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb);
        let src = lin.f32_slice()?;
        let dw = sw * 2;
        let dh = sh * 2;
        let src_bytes = (sw * sh * 4 * std::mem::size_of::<f32>()) as u64;
        let dst_bytes = (dw * dh * 4 * std::mem::size_of::<f32>()) as u64;
        if dst_bytes > self.max_storage_binding {
            return None;
        }
        let boost = (detail_preservation / 100.0).clamp(0.0, 1.0) * 0.28;
        let mut u = FilterUniform::zeroed();
        u.i[0] = sw as i32;
        u.i[1] = sh as i32;
        u.i[2] = dw as i32;
        u.i[3] = dh as i32;
        u.f[0] = boost;
        let ub = create_uniform_buf(device, &u);

        let mut pool_guard = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        let pool = &mut *pool_guard;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("russet_raw_sr2x_enc"),
        });
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.raw_a,
            device,
            "russet_raw_sr_src",
            src_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.raw_b,
            device,
            "russet_raw_sr_dst",
            dst_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let _ = GpuScratchPool::ensure_buf(
            &mut pool.readback,
            device,
            "russet_scratch_readback",
            dst_bytes,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        let src_buf = &pool.raw_a.as_ref().unwrap().1;
        let dst_buf = &pool.raw_b.as_ref().unwrap().1;
        let readback = &pool.readback.as_ref().unwrap().1;

        GpuScratchPool::upload_pinned(
            &mut pool.upload_staging,
            device,
            &mut encoder,
            src_buf,
            bytemuck::cast_slice(src),
        );

        let bg = self.bind(
            device,
            dst_buf,
            src_buf,
            &self.dummy_f32,
            &self.dummy_i32,
            &ub,
        );
        let (gx, gy) = dispatch_2d_dims(dw as u32, dh as u32);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&self.raw_enhance_superres_2x_f32);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        encoder.copy_buffer_to_buffer(dst_buf, 0, readback, 0, dst_bytes);
        queue.submit(Some(encoder.finish()));

        let slice = readback.slice(0..dst_bytes);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::Maintain::Wait);
        if matches!(rx.recv(), Ok(Ok(()))) {
            let mapped = slice.get_mapped_range();
            let mut out = vec![0.0f32; dw * dh * 4];
            bytemuck::cast_slice_mut::<f32, u8>(&mut out).copy_from_slice(&mapped);
            drop(mapped);
            readback.unmap();
            Surface::from_rgba32f(dw as u32, dh as u32, out, ColorEncoding::LinearRgb).ok()
        } else {
            None
        }
    }
}

fn motion_blur_geometry(angle: f64, dist: i32) -> (i32, i32, f64, bool) {
    let mut norm_angle = angle % 180.0;
    if norm_angle > 90.0 {
        norm_angle -= 180.0;
    }
    if norm_angle <= -90.0 {
        norm_angle += 180.0;
    }
    let transpose = norm_angle.abs() > 45.0;
    let theta = if transpose {
        if norm_angle > 0.0 {
            90.0 - norm_angle
        } else {
            -90.0 - norm_angle
        }
    } else {
        norm_angle
    };
    let rad = theta.to_radians();
    let dx_total = (dist as f64 * rad.cos()).round_ties_even() as i32;
    let dy_total = (dist as f64 * rad.sin()).round_ties_even() as i32;
    let slope = if dx_total > 0 {
        (dy_total as f64) / (dx_total as f64)
    } else {
        0.0
    };
    (dx_total, dy_total, slope, transpose)
}

enum BatchSource<'a> {
    CachedArc(&'a Arc<Surface>),
    Bytes(&'a [u8]),
}

enum GaussianCombine {
    Blur,
    Unsharp { scale: f64, threshold: u8 },
    HighPass,
}
