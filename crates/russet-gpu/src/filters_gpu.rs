//! Multi-pass universal WGSL compute pipelines for Russet's 19 filter, toning, blur,
//! motion blur, bilateral surface blur, mosaic, and geometric distortion shaders.
//!
//! All multi-pass chains (Gaussian Blur, Unsharp Mask, High Pass, 3-Pass Keys-Shear
//! Motion Blur, 2-Pass Mosaic) stay 100% GPU-resident inside a single `wgpu::CommandEncoder`
//! submit with zero intermediate CPU readbacks.

use bytemuck::{Pod, Zeroable};
use russet_core::{PixelDepth, Surface};
use russet_imaging::{gaussian_box_widths, gaussian_half_kernel, SphereMode};
use std::sync::Mutex;

/// Reusable high-water-mark GPU scratch buffers so repeated filter calls
/// (Gaussian blur, Unsharp Mask, High Pass, Motion Blur, LUTs) perform zero
/// 48 MB - 715 MB Metal buffer allocations after the first pass.
#[derive(Default)]
struct GpuScratchPool {
    orig: Option<(u64, wgpu::Buffer)>,
    buf_a: Option<(u64, wgpu::Buffer)>,
    buf_b: Option<(u64, wgpu::Buffer)>,
    readback: Option<(u64, wgpu::Buffer)>,
}

impl GpuScratchPool {
    fn ensure_buf<'a>(
        slot: &'a mut Option<(u64, wgpu::Buffer)>,
        device: &wgpu::Device,
        label: &str,
        needed: u64,
        usage: wgpu::BufferUsages,
    ) -> &'a wgpu::Buffer {
        let aligned = (needed.max(4) + 3) & !3;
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
            wgpu::BufferUsages::STORAGE,
        );
        let buf_b = Self::ensure_buf(
            &mut self.buf_b,
            device,
            "russet_scratch_b",
            work_bytes,
            wgpu::BufferUsages::STORAGE,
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
            layout,
            dummy_u32,
            dummy_f32,
            dummy_i32,
            ace_srgb_buf,
            scratch: Mutex::new(GpuScratchPool::default()),
        }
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
                    resource: uniform.as_entire_binding(),
                },
            ],
        })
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
}

enum GaussianCombine {
    Blur,
    Unsharp { scale: f64, threshold: u8 },
    HighPass,
}
