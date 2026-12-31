//! Universal cross-vendor GPU compute engine for Russet.
//!
//! Supported GPU acceleration paths:
//! - **Apple Silicon & Intel Macs:** Native **Metal** (via `wgpu` WGSL compute shaders)
//! - **NVIDIA GPUs (RTX / GeForce / Quadro):** **Vulkan** (Linux/Windows), **DirectX 12** (Windows),
//!   plus optional native **CUDA** runtime probe (`--features cuda`)
//! - **AMD GPUs (Radeon RX / Instinct):** **Vulkan** (Linux/Windows), **DirectX 12** (Windows),
//!   plus optional native **ROCm/HIP** runtime probe (`--features rocm`)
//! - **Intel GPUs (Arc / Xe / Iris / UHD):** **Vulkan** (Linux/Windows), **DirectX 12** (Windows),
//!   plus optional native **Intel Level Zero / oneAPI** runtime probe (`--features intel-level-zero`)
//! - **Qualcomm Adreno / ARM Mali / OpenGL / WebGPU:** via `wgpu` Vulkan / DX12 / GL
//! - **Guaranteed CPU fallback:** Deterministic Photoshop 27.2.0-calibrated CPU reference (`CpuBackend`)
//!   whenever running headless without a hardware GPU (e.g. CI runners).

#[cfg(feature = "wgpu-backend")]
mod filters_gpu;
#[cfg(target_os = "macos")]
mod metal_apple;

use std::path::Path;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use russet_core::Surface;
use russet_imaging::{
    apply_lut_rgb8, black_white_6ch_rgba8, blend_rgba8, gaussian_blur, high_pass, invert_rgba8,
    mosaic, motion_blur, photo_filter, pinch, spherize, surface_blur, twirl, unsharp_mask,
    vibrance, BlackWhiteWeights, BlendMode, SphereMode,
};

/// Single pixel-processing operation that can be chained back-to-back inside ONE GPU
/// command buffer (`ComputeEngine::execute_batch`) with zero intermediate CPU readbacks.
#[derive(Debug, Clone)]
pub enum GpuBatchOp {
    GaussianBlur(f64),
    UnsharpMask {
        amount: f64,
        radius: f64,
        threshold: u8,
    },
    HighPass(f64),
    MotionBlur {
        angle: f64,
        distance: f64,
    },
    Median(usize),
    LutRgb8 {
        r: Box<[u8; 256]>,
        g: Box<[u8; 256]>,
        b: Box<[u8; 256]>,
    },
    HueSatMaster {
        hue: i32,
        sat: i32,
        light: i32,
    },
    Sharpen3x3,
    SharpenMore3x3,
    Invert,
    Desaturate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    WgpuMetal,
    WgpuVulkan,
    WgpuDx12,
    WgpuGl,
    Cuda,
    RocmHip,
    IntelLevelZero,
    OpenCl,
    CpuReference,
}

impl BackendKind {
    pub fn is_gpu(self) -> bool {
        !matches!(self, Self::CpuReference)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::WgpuMetal => "Metal (wgpu)",
            Self::WgpuVulkan => "Vulkan (wgpu)",
            Self::WgpuDx12 => "DirectX 12 (wgpu)",
            Self::WgpuGl => "OpenGL/GLES (wgpu)",
            Self::Cuda => "NVIDIA CUDA",
            Self::RocmHip => "AMD ROCm/HIP",
            Self::IntelLevelZero => "Intel oneAPI Level Zero",
            Self::OpenCl => "OpenCL",
            Self::CpuReference => "CPU Reference",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
    Apple,
    Nvidia,
    Amd,
    Intel,
    Qualcomm,
    Arm,
    Software,
    Other(u32),
}

impl GpuVendor {
    pub fn from_pci_id(vendor_id: u32, name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        match vendor_id {
            0x106B => Self::Apple,
            0x10DE => Self::Nvidia,
            0x1002 | 0x1022 => Self::Amd,
            0x8086 => Self::Intel,
            0x5143 => Self::Qualcomm,
            0x13B5 => Self::Arm,
            0x10005 => Self::Software,
            _ if lower.contains("apple") => Self::Apple,
            _ if lower.contains("nvidia") => Self::Nvidia,
            _ if lower.contains("amd") || lower.contains("radeon") => Self::Amd,
            _ if lower.contains("intel") || lower.contains("arc") => Self::Intel,
            _ if lower.contains("qualcomm") || lower.contains("adreno") => Self::Qualcomm,
            _ if lower.contains("mali") || lower.contains("immortalis") => Self::Arm,
            _ if lower.contains("llvmpipe")
                || lower.contains("swiftshader")
                || lower.contains("warp") =>
            {
                Self::Software
            }
            other => Self::Other(other),
        }
    }
}

#[derive(Debug, Clone)]
pub struct GpuAdapterInfo {
    pub name: String,
    pub vendor: GpuVendor,
    pub backend: BackendKind,
    pub is_hardware: bool,
    pub driver: String,
}

/// Optional vendor-native compute runtime availability detected at runtime.
#[derive(Debug, Clone, Copy, Default)]
pub struct NativeRuntimeSupport {
    pub cuda_driver_present: bool,
    pub rocm_hip_present: bool,
    pub intel_level_zero_present: bool,
    pub opencl_present: bool,
}

impl NativeRuntimeSupport {
    /// Non-invasive filesystem probe for installed native GPU compute runtimes across OSes.
    pub fn probe() -> Self {
        let any_exists = |paths: &[&str]| paths.iter().any(|p| Path::new(p).exists());
        Self {
            cuda_driver_present: any_exists(&[
                "/usr/lib/x86_64-linux-gnu/libcuda.so.1",
                "/usr/lib/aarch64-linux-gnu/libcuda.so.1",
                "/usr/lib64/libcuda.so.1",
                "/usr/lib/libcuda.so.1",
                "C:\\Windows\\System32\\nvcuda.dll",
            ]),
            rocm_hip_present: any_exists(&[
                "/opt/rocm/lib/libamdhip64.so",
                "/usr/lib/x86_64-linux-gnu/libamdhip64.so",
                "/usr/lib/aarch64-linux-gnu/libamdhip64.so",
                "/usr/lib64/libamdhip64.so",
                "C:\\Windows\\System32\\amdhip64.dll",
            ]),
            intel_level_zero_present: any_exists(&[
                "/usr/lib/x86_64-linux-gnu/libze_loader.so.1",
                "/usr/lib/aarch64-linux-gnu/libze_loader.so.1",
                "/usr/lib64/libze_loader.so.1",
                "/usr/lib/libze_loader.so.1",
                "C:\\Windows\\System32\\ze_loader.dll",
            ]),
            opencl_present: any_exists(&[
                "/usr/lib/x86_64-linux-gnu/libOpenCL.so.1",
                "/usr/lib/aarch64-linux-gnu/libOpenCL.so.1",
                "/usr/lib64/libOpenCL.so.1",
                "/System/Library/Frameworks/OpenCL.framework",
                "C:\\Windows\\System32\\OpenCL.dll",
            ]),
        }
    }
}

/// Detected host CPU architecture, OS, logical core count, and SIMD instruction sets
/// across x86_64 and ARM64 on macOS, Windows, and Linux.
#[derive(Debug, Clone)]
pub struct CpuPlatformInfo {
    pub arch: &'static str,
    pub os: &'static str,
    pub logical_cores: usize,
    pub simd_features: String,
}

impl CpuPlatformInfo {
    pub fn detect() -> Self {
        let logical_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        let simd_features = Self::detect_simd();
        Self {
            arch: std::env::consts::ARCH,
            os: std::env::consts::OS,
            logical_cores,
            simd_features,
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "{} / {} ({} logical cores, SIMD: {})",
            self.arch, self.os, self.logical_cores, self.simd_features
        )
    }

    fn detect_simd() -> String {
        #[cfg(target_arch = "x86_64")]
        {
            let mut feats = Vec::new();
            if std::arch::is_x86_feature_detected!("avx512f") {
                feats.push("AVX-512");
            }
            if std::arch::is_x86_feature_detected!("avx2") {
                feats.push("AVX2");
            }
            if std::arch::is_x86_feature_detected!("fma") {
                feats.push("FMA");
            }
            if std::arch::is_x86_feature_detected!("sse4.2") {
                feats.push("SSE4.2");
            }
            if feats.is_empty() {
                feats.push("SSE2");
            }
            feats.join(" + ")
        }
        #[cfg(target_arch = "aarch64")]
        {
            "NEON (ASIMD 128-bit)".to_string()
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        {
            "Portable Scalar/Auto-Vectorized".to_string()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendPreference {
    /// Automatically pick the fastest available hardware GPU (Metal / Vulkan / DX12 / GL),
    /// falling back to CPU only if no hardware GPU exists.
    AutoHardware,
    /// Prefer Apple Metal (macOS / iOS), falling back to auto hardware or CPU if unavailable.
    PreferMetal,
    /// Prefer Vulkan (NVIDIA / AMD / Intel / Qualcomm / ARM on Linux, Windows, Android).
    PreferVulkan,
    /// Prefer DirectX 12 (NVIDIA / AMD / Intel / Qualcomm on Windows).
    PreferDx12,
    /// Prefer OpenGL / GLES fallback GPU backend.
    PreferGl,
    /// Force deterministic CPU reference execution.
    CpuOnly,
}

/// Unified compute backend interface shared by GPU (`wgpu` / native) and CPU pipelines.
pub trait ComputeBackend {
    fn kind(&self) -> BackendKind;
    fn device_name(&self) -> &str;
    fn invert(&self, surface: &mut Surface);
    fn black_white(&self, surface: &mut Surface, weights: BlackWhiteWeights);
    fn blend(&self, dst: &mut Surface, src: &Surface, mode: BlendMode, opacity: f32);
    fn apply_lut_rgb8(
        &self,
        surface: &mut Surface,
        r_lut: &[u8; 256],
        g_lut: &[u8; 256],
        b_lut: &[u8; 256],
    );
    fn vibrance(&self, surface: &mut Surface, vibrance_val: f64, saturation_val: f64);
    fn photo_filter(
        &self,
        surface: &mut Surface,
        filter_rgb8: [u8; 3],
        density: f64,
        preserve_luminosity: bool,
    );
    fn gaussian_blur(&self, surface: &mut Surface, radius: f64);
    fn unsharp_mask(&self, surface: &mut Surface, amount_percent: f64, radius: f64, threshold: u8);
    fn high_pass(&self, surface: &mut Surface, radius: f64);
    fn motion_blur(&self, surface: &mut Surface, angle: f64, distance: f64);
    fn surface_blur(&self, surface: &mut Surface, radius: usize, threshold: u8);
    fn mosaic(&self, surface: &mut Surface, cell_size: usize);
    fn twirl(&self, surface: &mut Surface, angle: f64);
    fn spherize(&self, surface: &mut Surface, amount: f64, mode: SphereMode);
    fn pinch(&self, surface: &mut Surface, amount: f64);
}

/// Deterministic CPU reference backend (always available on every platform and CI runner).
#[derive(Debug, Default, Clone, Copy)]
pub struct CpuBackend;

impl ComputeBackend for CpuBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::CpuReference
    }

    fn device_name(&self) -> &str {
        "CPU Reference (Photoshop 27.2.0 Calibrated)"
    }

    fn invert(&self, surface: &mut Surface) {
        invert_rgba8(surface);
    }

    fn black_white(&self, surface: &mut Surface, weights: BlackWhiteWeights) {
        black_white_6ch_rgba8(surface, weights);
    }

    fn blend(&self, dst: &mut Surface, src: &Surface, mode: BlendMode, opacity: f32) {
        blend_rgba8(dst, src, mode, opacity);
    }

    fn apply_lut_rgb8(
        &self,
        surface: &mut Surface,
        r_lut: &[u8; 256],
        g_lut: &[u8; 256],
        b_lut: &[u8; 256],
    ) {
        *surface = apply_lut_rgb8(surface, r_lut, g_lut, b_lut);
    }

    fn vibrance(&self, surface: &mut Surface, vibrance_val: f64, saturation_val: f64) {
        *surface = vibrance(surface, vibrance_val, saturation_val);
    }

    fn photo_filter(
        &self,
        surface: &mut Surface,
        filter_rgb8: [u8; 3],
        density: f64,
        preserve_luminosity: bool,
    ) {
        *surface = photo_filter(surface, filter_rgb8, density, preserve_luminosity);
    }

    fn gaussian_blur(&self, surface: &mut Surface, radius: f64) {
        *surface = gaussian_blur(surface, radius);
    }

    fn unsharp_mask(&self, surface: &mut Surface, amount_percent: f64, radius: f64, threshold: u8) {
        *surface = unsharp_mask(surface, amount_percent, radius, threshold as i32);
    }

    fn high_pass(&self, surface: &mut Surface, radius: f64) {
        *surface = high_pass(surface, radius);
    }

    fn motion_blur(&self, surface: &mut Surface, angle: f64, distance: f64) {
        *surface = motion_blur(surface, angle, distance);
    }

    fn surface_blur(&self, surface: &mut Surface, radius: usize, threshold: u8) {
        *surface = surface_blur(surface, radius, threshold);
    }

    fn mosaic(&self, surface: &mut Surface, cell_size: usize) {
        *surface = mosaic(surface, cell_size);
    }

    fn twirl(&self, surface: &mut Surface, angle: f64) {
        *surface = twirl(surface, angle);
    }

    fn spherize(&self, surface: &mut Surface, amount: f64, mode: SphereMode) {
        *surface = spherize(surface, amount, mode);
    }

    fn pinch(&self, surface: &mut Surface, amount: f64) {
        *surface = pinch(surface, amount);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PixelMetaUniform {
    count: u32,
    p0: u32,
    p1: u32,
    p2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct BlackWhiteUniform {
    count: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
    wr: f32,
    wy: f32,
    wg: f32,
    wc: f32,
    wb: f32,
    wm: f32,
    _pad3: f32,
    _pad4: f32,
}

#[cfg(feature = "wgpu-backend")]
pub struct WgpuBackend {
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_info: GpuAdapterInfo,
    bind_group_layout: wgpu::BindGroupLayout,
    invert_pipeline: wgpu::ComputePipeline,
    bw_pipeline: wgpu::ComputePipeline,
    blend_pipeline: wgpu::ComputePipeline,
    filters: filters_gpu::FilterPipelines,
    #[cfg(target_os = "macos")]
    apple_metal: Option<metal_apple::AppleMetalEngine>,
}

#[cfg(feature = "wgpu-backend")]
impl WgpuBackend {
    fn map_wgpu_backend(b: wgpu::Backend) -> BackendKind {
        match b {
            wgpu::Backend::Metal => BackendKind::WgpuMetal,
            wgpu::Backend::Vulkan => BackendKind::WgpuVulkan,
            wgpu::Backend::Dx12 => BackendKind::WgpuDx12,
            wgpu::Backend::Gl => BackendKind::WgpuGl,
            _ => BackendKind::WgpuVulkan,
        }
    }

    fn info_from_adapter(info: &wgpu::AdapterInfo) -> GpuAdapterInfo {
        let vendor = GpuVendor::from_pci_id(info.vendor, &info.name);
        let is_hardware = !matches!(info.device_type, wgpu::DeviceType::Cpu)
            && !matches!(vendor, GpuVendor::Software);
        GpuAdapterInfo {
            name: info.name.clone(),
            vendor,
            backend: Self::map_wgpu_backend(info.backend),
            is_hardware,
            driver: format!("{} {}", info.driver, info.driver_info)
                .trim()
                .to_string(),
        }
    }

    /// Enumerates all GPU adapters visible across Metal, Vulkan, DirectX 12, and OpenGL.
    pub fn enumerate_adapters() -> Vec<GpuAdapterInfo> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        instance
            .enumerate_adapters(wgpu::Backends::all())
            .into_iter()
            .map(|a| Self::info_from_adapter(&a.get_info()))
            .collect()
    }

    /// Initializes the highest-performance hardware GPU adapter available on this machine.
    /// Returns `None` on headless systems without a hardware GPU (so callers cleanly fall back to CPU).
    pub fn try_new_hardware() -> Option<Self> {
        Self::try_new_with_backends(wgpu::Backends::all())
    }

    /// Initializes a hardware GPU adapter restricted to the requested `wgpu::Backends` mask.
    pub fn try_new_with_backends(backends: wgpu::Backends) -> Option<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
        }))?;

        let adapter_info = Self::info_from_adapter(&adapter.get_info());
        if !adapter_info.is_hardware {
            return None;
        }

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("Russet Universal GPU Device"),
                required_features: wgpu::Features::empty(),
                required_limits: adapter.limits(),
                memory_hints: wgpu::MemoryHints::Performance,
            },
            None,
        ))
        .ok()?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Russet Calibrated WGSL Shaders"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders.wgsl").into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Russet Compute BindGroupLayout"),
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
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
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
            label: Some("Russet Compute PipelineLayout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });

        let make_pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        };

        let filters = filters_gpu::FilterPipelines::new(&device);
        #[cfg(target_os = "macos")]
        let apple_metal = metal_apple::AppleMetalEngine::try_new();

        Some(Self {
            invert_pipeline: make_pipeline("invert_rgba8"),
            bw_pipeline: make_pipeline("black_white_6ch_rgba8"),
            blend_pipeline: make_pipeline("blend_rgba8"),
            filters,
            #[cfg(target_os = "macos")]
            apple_metal,
            device,
            queue,
            adapter_info,
            bind_group_layout,
        })
    }

    pub fn adapter_info(&self) -> &GpuAdapterInfo {
        &self.adapter_info
    }

    fn dispatch_rgba8(
        &self,
        pipeline: &wgpu::ComputePipeline,
        dst: &mut Surface,
        src_opt: Option<&Surface>,
        meta: PixelMetaUniform,
        bw: BlackWhiteUniform,
    ) {
        let byte_len = dst.bytes().len() as u64;
        if byte_len == 0 {
            return;
        }
        let dst_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("russet_dst"),
            size: byte_len,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&dst_buf, 0, dst.bytes());

        let src_bytes: &[u8] = match src_opt {
            Some(s) => s.bytes(),
            None => &[0u8; 4],
        };
        let src_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("russet_src"),
            size: (src_bytes.len().max(4)) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&src_buf, 0, src_bytes);

        let meta_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("russet_meta"),
            size: std::mem::size_of::<PixelMetaUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&meta_buf, 0, bytemuck::bytes_of(&meta));

        let bw_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("russet_bw"),
            size: std::mem::size_of::<BlackWhiteUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&bw_buf, 0, bytemuck::bytes_of(&bw));

        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("russet_readback"),
            size: byte_len,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("russet_bg"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: dst_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: src_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: meta_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: bw_buf.as_entire_binding(),
                },
            ],
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("russet_compute_enc"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("russet_compute_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            let total_groups = meta.count.div_ceil(256).max(1);
            let gx = total_groups.min(65_535);
            let gy = total_groups.div_ceil(gx);
            pass.dispatch_workgroups(gx, gy, 1);
        }
        encoder.copy_buffer_to_buffer(&dst_buf, 0, &readback, 0, byte_len);
        self.queue.submit(Some(encoder.finish()));

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        if matches!(rx.recv(), Ok(Ok(()))) {
            let mapped = slice.get_mapped_range();
            dst.bytes_mut().copy_from_slice(&mapped);
            drop(mapped);
            readback.unmap();
        }
    }
}

#[cfg(feature = "wgpu-backend")]
impl ComputeBackend for WgpuBackend {
    fn kind(&self) -> BackendKind {
        self.adapter_info.backend
    }

    fn device_name(&self) -> &str {
        &self.adapter_info.name
    }

    fn invert(&self, surface: &mut Surface) {
        let count = surface.width() * surface.height();
        self.dispatch_rgba8(
            &self.invert_pipeline,
            surface,
            None,
            PixelMetaUniform {
                count,
                p0: 0,
                p1: 0,
                p2: 0,
            },
            BlackWhiteUniform::zeroed(),
        );
    }

    fn black_white(&self, surface: &mut Surface, w: BlackWhiteWeights) {
        let count = surface.width() * surface.height();
        self.dispatch_rgba8(
            &self.bw_pipeline,
            surface,
            None,
            PixelMetaUniform {
                count,
                p0: 0,
                p1: 0,
                p2: 0,
            },
            BlackWhiteUniform {
                count,
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
                wr: w.red * 0.01,
                wy: w.yellow * 0.01,
                wg: w.green * 0.01,
                wc: w.cyan * 0.01,
                wb: w.blue * 0.01,
                wm: w.magenta * 0.01,
                _pad3: 0.0,
                _pad4: 0.0,
            },
        );
    }

    fn blend(&self, dst: &mut Surface, src: &Surface, mode: BlendMode, opacity: f32) {
        assert_eq!(dst.width(), src.width(), "blend width mismatch");
        assert_eq!(dst.height(), src.height(), "blend height mismatch");
        let op_work =
            (((opacity.clamp(0.0, 1.0) as f64) * 255.0 + 0.5 + 1e-5).floor() as u32).min(255);
        if op_work == 0 {
            return;
        }
        let count = dst.width() * dst.height();
        self.dispatch_rgba8(
            &self.blend_pipeline,
            dst,
            Some(src),
            PixelMetaUniform {
                count,
                p0: mode as u32,
                p1: op_work,
                p2: dst.width(),
            },
            BlackWhiteUniform::zeroed(),
        );
    }

    fn apply_lut_rgb8(
        &self,
        surface: &mut Surface,
        r_lut: &[u8; 256],
        g_lut: &[u8; 256],
        b_lut: &[u8; 256],
    ) {
        #[cfg(target_os = "macos")]
        if let Some(ref mtl) = self.apple_metal {
            if mtl.run_single_in_place(
                surface,
                GpuBatchOp::LutRgb8 {
                    r: Box::new(*r_lut),
                    g: Box::new(*g_lut),
                    b: Box::new(*b_lut),
                },
            ) {
                return;
            }
        }
        self.filters
            .apply_lut_rgb8(&self.device, &self.queue, surface, r_lut, g_lut, b_lut);
    }

    fn vibrance(&self, surface: &mut Surface, vibrance_val: f64, saturation_val: f64) {
        self.filters.vibrance(
            &self.device,
            &self.queue,
            surface,
            vibrance_val,
            saturation_val,
        );
    }

    fn photo_filter(
        &self,
        surface: &mut Surface,
        filter_rgb8: [u8; 3],
        density: f64,
        preserve_luminosity: bool,
    ) {
        self.filters.photo_filter(
            &self.device,
            &self.queue,
            surface,
            filter_rgb8,
            density,
            preserve_luminosity,
        );
    }

    fn gaussian_blur(&self, surface: &mut Surface, radius: f64) {
        #[cfg(target_os = "macos")]
        if let Some(ref mtl) = self.apple_metal {
            if mtl.run_single_in_place(surface, GpuBatchOp::GaussianBlur(radius)) {
                return;
            }
        }
        self.filters
            .gaussian_blur(&self.device, &self.queue, surface, radius);
    }

    fn unsharp_mask(&self, surface: &mut Surface, amount_percent: f64, radius: f64, threshold: u8) {
        #[cfg(target_os = "macos")]
        if let Some(ref mtl) = self.apple_metal {
            if mtl.run_single_in_place(
                surface,
                GpuBatchOp::UnsharpMask {
                    amount: amount_percent,
                    radius,
                    threshold,
                },
            ) {
                return;
            }
        }
        self.filters.unsharp_mask(
            &self.device,
            &self.queue,
            surface,
            amount_percent,
            radius,
            threshold,
        );
    }

    fn high_pass(&self, surface: &mut Surface, radius: f64) {
        #[cfg(target_os = "macos")]
        if let Some(ref mtl) = self.apple_metal {
            if mtl.run_single_in_place(surface, GpuBatchOp::HighPass(radius)) {
                return;
            }
        }
        self.filters
            .high_pass(&self.device, &self.queue, surface, radius);
    }

    fn motion_blur(&self, surface: &mut Surface, angle: f64, distance: f64) {
        #[cfg(target_os = "macos")]
        if let Some(ref mtl) = self.apple_metal {
            if mtl.run_single_in_place(surface, GpuBatchOp::MotionBlur { angle, distance }) {
                return;
            }
        }
        self.filters
            .motion_blur(&self.device, &self.queue, surface, angle, distance);
    }

    fn surface_blur(&self, surface: &mut Surface, radius: usize, threshold: u8) {
        self.filters
            .surface_blur(&self.device, &self.queue, surface, radius, threshold);
    }

    fn mosaic(&self, surface: &mut Surface, cell_size: usize) {
        self.filters
            .mosaic(&self.device, &self.queue, surface, cell_size);
    }

    fn twirl(&self, surface: &mut Surface, angle: f64) {
        self.filters
            .twirl(&self.device, &self.queue, surface, angle);
    }

    fn spherize(&self, surface: &mut Surface, amount: f64, mode: SphereMode) {
        self.filters
            .spherize(&self.device, &self.queue, surface, amount, mode);
    }

    fn pinch(&self, surface: &mut Surface, amount: f64) {
        self.filters
            .pinch(&self.device, &self.queue, surface, amount);
    }
}

/// Runtime compute dispatcher that automatically selects the fastest hardware GPU
/// (Metal / Vulkan / DirectX 12 / OpenGL) and falls back seamlessly to `CpuBackend` if headless.
pub enum ComputeEngine {
    #[cfg(feature = "wgpu-backend")]
    Wgpu(Box<WgpuBackend>),
    Cpu(CpuBackend),
}

#[cfg(target_os = "macos")]
static GLOBAL_METAL_RAW: std::sync::OnceLock<Option<metal_apple::AppleMetalEngine>> =
    std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
fn ensure_metal_raw_hooks_registered() {
    if GLOBAL_METAL_RAW
        .get_or_init(metal_apple::AppleMetalEngine::try_new)
        .is_some()
    {
        russet_imaging::raw_demosaic::register_gpu_demosaic_hook(|plane| {
            GLOBAL_METAL_RAW
                .get()
                .and_then(|o| o.as_ref())
                .and_then(|m| m.demosaic_rcd_f32(plane))
        });
        russet_imaging::raw_enhance::register_gpu_raw_enhance_hooks(
            |surf, opts| {
                GLOBAL_METAL_RAW
                    .get()
                    .and_then(|o| o.as_ref())
                    .and_then(|m| m.enhance_raw_denoise_f32(surf, opts))
            },
            |surf, detail| {
                GLOBAL_METAL_RAW
                    .get()
                    .and_then(|o| o.as_ref())
                    .and_then(|m| m.enhance_raw_superres_2x_f32(surf, detail))
            },
        );
    }
}

impl ComputeEngine {
    /// Auto-detects the best hardware GPU on this machine (Metal / Vulkan / DX12 / GL),
    /// falling back to `CpuBackend` if no hardware GPU is available.
    pub fn auto_detect() -> Self {
        Self::with_preference(BackendPreference::AutoHardware)
    }

    pub fn with_preference(pref: BackendPreference) -> Self {
        #[cfg(target_os = "macos")]
        if !matches!(pref, BackendPreference::CpuOnly) {
            ensure_metal_raw_hooks_registered();
        }
        match pref {
            BackendPreference::CpuOnly => Self::Cpu(CpuBackend),
            BackendPreference::AutoHardware => {
                #[cfg(feature = "wgpu-backend")]
                if let Some(gpu) = WgpuBackend::try_new_hardware() {
                    return Self::Wgpu(Box::new(gpu));
                }
                Self::Cpu(CpuBackend)
            }
            BackendPreference::PreferMetal => {
                #[cfg(feature = "wgpu-backend")]
                if let Some(gpu) = WgpuBackend::try_new_with_backends(wgpu::Backends::METAL)
                    .or_else(WgpuBackend::try_new_hardware)
                {
                    return Self::Wgpu(Box::new(gpu));
                }
                Self::Cpu(CpuBackend)
            }
            BackendPreference::PreferVulkan => {
                #[cfg(feature = "wgpu-backend")]
                if let Some(gpu) = WgpuBackend::try_new_with_backends(wgpu::Backends::VULKAN)
                    .or_else(WgpuBackend::try_new_hardware)
                {
                    return Self::Wgpu(Box::new(gpu));
                }
                Self::Cpu(CpuBackend)
            }
            BackendPreference::PreferDx12 => {
                #[cfg(feature = "wgpu-backend")]
                if let Some(gpu) = WgpuBackend::try_new_with_backends(wgpu::Backends::DX12)
                    .or_else(WgpuBackend::try_new_hardware)
                {
                    return Self::Wgpu(Box::new(gpu));
                }
                Self::Cpu(CpuBackend)
            }
            BackendPreference::PreferGl => {
                #[cfg(feature = "wgpu-backend")]
                if let Some(gpu) = WgpuBackend::try_new_with_backends(wgpu::Backends::GL)
                    .or_else(WgpuBackend::try_new_hardware)
                {
                    return Self::Wgpu(Box::new(gpu));
                }
                Self::Cpu(CpuBackend)
            }
        }
    }

    pub fn enumerate_adapters() -> Vec<GpuAdapterInfo> {
        #[cfg(feature = "wgpu-backend")]
        {
            WgpuBackend::enumerate_adapters()
        }
        #[cfg(not(feature = "wgpu-backend"))]
        {
            Vec::new()
        }
    }

    pub fn native_runtime_support() -> NativeRuntimeSupport {
        NativeRuntimeSupport::probe()
    }

    /// Returns `true` when this engine has a GPU-resident single-command-buffer batching path
    /// available for `op` (Apple Silicon Metal UMA on macOS, or VRAM-resident `wgpu` DirectX 12 /
    /// Vulkan / Metal on Windows, Linux, and macOS).
    pub fn supports_gpu_batch_op(&self, op: &GpuBatchOp) -> bool {
        #[cfg(feature = "wgpu-backend")]
        if let Self::Wgpu(g) = self {
            #[cfg(target_os = "macos")]
            if g.apple_metal.is_some() {
                return metal_apple::AppleMetalEngine::supports_batch_op(op);
            }
            return g.filters.supports_batch_op(op);
        }
        let _ = op;
        false
    }

    /// Executes an ordered batch of GPU operations on `src` inside ONE single GPU command buffer
    /// (with zero intermediate CPU readbacks):
    /// - Apple Silicon macOS: native `MTLCommandBuffer` + `StorageModeShared` UMA
    /// - Windows DX12 / Linux Vulkan / universal `wgpu`: VRAM-resident `wgpu::CommandEncoder` +
    ///   `Arc::ptr_eq` VRAM source cache + persistent pinned staging ring
    ///
    /// Always waits for full GPU completion; when `writeback == true`, returns the resulting `Surface`.
    pub fn execute_batch(
        &self,
        src: &Arc<Surface>,
        ops: &[GpuBatchOp],
        writeback: bool,
    ) -> Option<Surface> {
        #[cfg(feature = "wgpu-backend")]
        if let Self::Wgpu(g) = self {
            #[cfg(target_os = "macos")]
            if let Some(ref mtl) = g.apple_metal {
                return mtl.execute_batch(src, ops, writeback);
            }
            return g
                .filters
                .execute_batch(&g.device, &g.queue, src, ops, writeback);
        }
        let _ = (src, ops, writeback);
        None
    }

    /// GPU-accelerated Linear 32-bit Float Bayer RCD Demosaicing + Chromatic Highlight Recovery
    /// on Apple Silicon Metal (UMA) or Windows DX12 / Linux Vulkan (`wgpu` WGSL), falling back
    /// transparently to `rayon` CPU.
    pub fn demosaic_raw_f32(
        &self,
        plane: &russet_imaging::raw_demosaic::RawSensorPlane,
    ) -> Surface {
        #[cfg(feature = "wgpu-backend")]
        if let Self::Wgpu(g) = self {
            #[cfg(target_os = "macos")]
            if let Some(ref mtl) = g.apple_metal {
                if let Some(s) = mtl.demosaic_rcd_f32(plane) {
                    return s;
                }
            }
            if let Some(s) = g.filters.demosaic_rcd_f32(&g.device, &g.queue, plane) {
                return s;
            }
        }
        russet_imaging::raw_demosaic::demosaic_rcd_f32(plane)
    }

    /// GPU-accelerated Linear-RAW 3-scale à-trous wavelet Denoise (single command buffer ping-pong
    /// on Apple Silicon Metal UMA or Windows DX12 / Linux Vulkan VRAM), falling back transparently
    /// to `rayon` CPU.
    pub fn enhance_raw_denoise_f32(
        &self,
        surface: &Surface,
        opts: &russet_imaging::raw_enhance::RawEnhanceOptions,
    ) -> Surface {
        #[cfg(feature = "wgpu-backend")]
        if let Self::Wgpu(g) = self {
            #[cfg(target_os = "macos")]
            if let Some(ref mtl) = g.apple_metal {
                if let Some(s) = mtl.enhance_raw_denoise_f32(surface, opts) {
                    return s;
                }
            }
            if let Some(s) = g
                .filters
                .enhance_raw_denoise_f32(&g.device, &g.queue, surface, opts)
            {
                return s;
            }
        }
        russet_imaging::raw_enhance::enhance_raw_denoise_f32(surface, opts)
    }

    /// GPU-accelerated Linear-RAW Directional 2x Super Resolution (`2W x 2H`) on Apple Silicon
    /// Metal or Windows DX12 / Linux Vulkan (`wgpu` WGSL), falling back transparently to `rayon` CPU.
    pub fn enhance_raw_superres_2x_f32(
        &self,
        surface: &Surface,
        detail_preservation: f32,
    ) -> Surface {
        #[cfg(feature = "wgpu-backend")]
        if let Self::Wgpu(g) = self {
            #[cfg(target_os = "macos")]
            if let Some(ref mtl) = g.apple_metal {
                if let Some(s) = mtl.enhance_raw_superres_2x_f32(surface, detail_preservation) {
                    return s;
                }
            }
            if let Some(s) = g.filters.enhance_raw_superres_2x_f32(
                &g.device,
                &g.queue,
                surface,
                detail_preservation,
            ) {
                return s;
            }
        }
        russet_imaging::raw_enhance::enhance_raw_super_resolution_2x_f32(
            surface,
            detail_preservation,
        )
    }

    /// GPU-accelerated Median filter via on-chip workgroup/threadgroup SRAM (`1 <= r <= 40` on
    /// Apple Silicon Metal and 32 KB DX12/Vulkan GPUs; `1 <= r <= 24` on 16 KB baseline GPUs),
    /// falling back transparently to the SIMD/Rayon CPU Perreault-Hebert median.
    pub fn median(&self, surface: &mut Surface, radius: usize) {
        #[cfg(feature = "wgpu-backend")]
        if let Self::Wgpu(g) = self {
            #[cfg(target_os = "macos")]
            if let Some(ref mtl) = g.apple_metal {
                if mtl.run_single_in_place(surface, GpuBatchOp::Median(radius)) {
                    return;
                }
            }
            if g.filters.median(&g.device, &g.queue, surface, radius) {
                return;
            }
        }
        *surface = russet_imaging::median(surface, radius);
    }
}

impl ComputeBackend for ComputeEngine {
    fn kind(&self) -> BackendKind {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.kind(),
            Self::Cpu(c) => c.kind(),
        }
    }

    fn device_name(&self) -> &str {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.device_name(),
            Self::Cpu(c) => c.device_name(),
        }
    }

    fn invert(&self, surface: &mut Surface) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.invert(surface),
            Self::Cpu(c) => c.invert(surface),
        }
    }

    fn black_white(&self, surface: &mut Surface, weights: BlackWhiteWeights) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.black_white(surface, weights),
            Self::Cpu(c) => c.black_white(surface, weights),
        }
    }

    fn blend(&self, dst: &mut Surface, src: &Surface, mode: BlendMode, opacity: f32) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.blend(dst, src, mode, opacity),
            Self::Cpu(c) => c.blend(dst, src, mode, opacity),
        }
    }

    fn apply_lut_rgb8(
        &self,
        surface: &mut Surface,
        r_lut: &[u8; 256],
        g_lut: &[u8; 256],
        b_lut: &[u8; 256],
    ) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.apply_lut_rgb8(surface, r_lut, g_lut, b_lut),
            Self::Cpu(c) => c.apply_lut_rgb8(surface, r_lut, g_lut, b_lut),
        }
    }

    fn vibrance(&self, surface: &mut Surface, vibrance_val: f64, saturation_val: f64) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.vibrance(surface, vibrance_val, saturation_val),
            Self::Cpu(c) => c.vibrance(surface, vibrance_val, saturation_val),
        }
    }

    fn photo_filter(
        &self,
        surface: &mut Surface,
        filter_rgb8: [u8; 3],
        density: f64,
        preserve_luminosity: bool,
    ) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.photo_filter(surface, filter_rgb8, density, preserve_luminosity),
            Self::Cpu(c) => c.photo_filter(surface, filter_rgb8, density, preserve_luminosity),
        }
    }

    fn gaussian_blur(&self, surface: &mut Surface, radius: f64) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.gaussian_blur(surface, radius),
            Self::Cpu(c) => c.gaussian_blur(surface, radius),
        }
    }

    fn unsharp_mask(&self, surface: &mut Surface, amount_percent: f64, radius: f64, threshold: u8) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.unsharp_mask(surface, amount_percent, radius, threshold),
            Self::Cpu(c) => c.unsharp_mask(surface, amount_percent, radius, threshold),
        }
    }

    fn high_pass(&self, surface: &mut Surface, radius: f64) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.high_pass(surface, radius),
            Self::Cpu(c) => c.high_pass(surface, radius),
        }
    }

    fn motion_blur(&self, surface: &mut Surface, angle: f64, distance: f64) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.motion_blur(surface, angle, distance),
            Self::Cpu(c) => c.motion_blur(surface, angle, distance),
        }
    }

    fn surface_blur(&self, surface: &mut Surface, radius: usize, threshold: u8) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.surface_blur(surface, radius, threshold),
            Self::Cpu(c) => c.surface_blur(surface, radius, threshold),
        }
    }

    fn mosaic(&self, surface: &mut Surface, cell_size: usize) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.mosaic(surface, cell_size),
            Self::Cpu(c) => c.mosaic(surface, cell_size),
        }
    }

    fn twirl(&self, surface: &mut Surface, angle: f64) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.twirl(surface, angle),
            Self::Cpu(c) => c.twirl(surface, angle),
        }
    }

    fn spherize(&self, surface: &mut Surface, amount: f64, mode: SphereMode) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.spherize(surface, amount, mode),
            Self::Cpu(c) => c.spherize(surface, amount, mode),
        }
    }

    fn pinch(&self, surface: &mut Surface, amount: f64) {
        match self {
            #[cfg(feature = "wgpu-backend")]
            Self::Wgpu(g) => g.pinch(surface, amount),
            Self::Cpu(c) => c.pinch(surface, amount),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_pattern(w: u32, h: u32) -> Surface {
        let mut bytes = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                bytes.push(((x * 37 + y * 13) % 256) as u8);
                bytes.push(((x * 11 + y * 53) % 256) as u8);
                bytes.push(((x * 71 + y * 29) % 256) as u8);
                bytes.push(if (x + y) % 7 == 0 { 180 } else { 255 });
            }
        }
        Surface::from_rgba8(w, h, bytes).unwrap()
    }

    #[test]
    fn cpu_backend_dispatches_invert_and_blend() {
        let backend = CpuBackend;
        assert_eq!(backend.kind(), BackendKind::CpuReference);
        let mut s = Surface::filled(2, 2, [10, 20, 30, 255]);
        backend.invert(&mut s);
        assert_eq!(s.get_pixel(0, 0), [245, 235, 225, 255]);
    }

    #[test]
    fn cpu_only_preference_always_selects_cpu_reference() {
        let engine = ComputeEngine::with_preference(BackendPreference::CpuOnly);
        assert_eq!(engine.kind(), BackendKind::CpuReference);
        assert!(!engine.kind().is_gpu());
    }

    #[test]
    fn auto_detect_engine_matches_cpu_bit_exact() {
        let engine = ComputeEngine::auto_detect();
        let cpu = CpuBackend;

        // 1. Invert bit-exact GPU vs CPU across 512x256 (512 workgroups)
        let base = test_pattern(512, 256);
        let mut gpu_inv = base.clone();
        let mut cpu_inv = base.clone();
        engine.invert(&mut gpu_inv);
        cpu.invert(&mut cpu_inv);
        assert_eq!(
            gpu_inv,
            cpu_inv,
            "invert GPU/CPU parity on {:?}",
            engine.kind()
        );

        // 2. Black & White 6-channel bit-exact GPU vs CPU
        let mut gpu_bw = base.clone();
        let mut cpu_bw = base.clone();
        let weights = BlackWhiteWeights::default();
        engine.black_white(&mut gpu_bw, weights);
        cpu.black_white(&mut cpu_bw, weights);
        assert_eq!(
            gpu_bw,
            cpu_bw,
            "black_white GPU/CPU parity on {:?}",
            engine.kind()
        );

        // 3. Exhaustive GPU vs CPU bit-exact parity across ALL 27 Photoshop 27.2.0 blend modes!
        let src = test_pattern(256, 128);
        let dst_base = test_pattern(256, 128);
        for mode in BlendMode::ALL {
            let mut gpu_b = dst_base.clone();
            let mut cpu_b = dst_base.clone();
            engine.blend(&mut gpu_b, &src, mode, 0.65);
            cpu.blend(&mut cpu_b, &src, mode, 0.65);
            assert_eq!(
                gpu_b,
                cpu_b,
                "blend {:?} GPU/CPU parity on {:?}",
                mode,
                engine.kind()
            );
        }

        // 4. Live Adobe Photoshop 27.2.0 exact oracle anchors on hardware GPU
        let mut ps_bg = Surface::new(2, 1);
        ps_bg.set_pixel(0, 0, [4, 0, 4, 255]);
        ps_bg.set_pixel(1, 0, [215, 0, 215, 255]);
        let mut ps_fg = Surface::new(2, 1);
        ps_fg.set_pixel(0, 0, [81, 117, 251, 255]);
        ps_fg.set_pixel(1, 0, [194, 117, 40, 255]);

        let mut sl = ps_bg.clone();
        engine.blend(&mut sl, &ps_fg, BlendMode::SoftLight, 0.70);
        assert_eq!(sl.get_pixel(0, 0), [3, 0, 12, 255]);

        let mut col = ps_bg.clone();
        engine.blend(&mut col, &ps_fg, BlendMode::Color, 0.70);
        assert_eq!(col.get_pixel(0, 0), [2, 1, 8, 255]);

        let mut lum = ps_bg.clone();
        engine.blend(&mut lum, &ps_fg, BlendMode::Luminosity, 0.70);
        assert_eq!(lum.get_pixel(1, 0), [243, 34, 243, 255]);

        let mut hm = ps_bg.clone();
        engine.blend(&mut hm, &ps_fg, BlendMode::HardMix, 0.70);
        assert_eq!(hm.get_pixel(0, 0)[2], 1);
    }

    fn max_abs_diff_and_exact_pct(a: &Surface, b: &Surface) -> (i32, f64) {
        assert_eq!(a.bytes().len(), b.bytes().len());
        let mut max_err = 0i32;
        let mut exact = 0usize;
        for (&x, &y) in a.bytes().iter().zip(b.bytes().iter()) {
            let d = (x as i32 - y as i32).abs();
            if d == 0 {
                exact += 1;
            }
            if d > max_err {
                max_err = d;
            }
        }
        let pct = (exact as f64) * 100.0 / (a.bytes().len().max(1) as f64);
        (max_err, pct)
    }

    #[test]
    fn all_19_filter_shaders_gpu_vs_cpu_parity() {
        let engine = ComputeEngine::auto_detect();
        let cpu = CpuBackend;
        let base = test_pattern(192, 128);

        // 1. LUT RGB8 — bit-exact (MAXERR == 0)
        let mut r_lut = [0u8; 256];
        let mut g_lut = [0u8; 256];
        let mut b_lut = [0u8; 256];
        for i in 0..256usize {
            r_lut[i] = ((i * 220) / 255).min(255) as u8;
            g_lut[i] = (i as u8).saturating_add(15);
            b_lut[i] = (255 - i) as u8;
        }
        let (mut g, mut c) = (base.clone(), base.clone());
        engine.apply_lut_rgb8(&mut g, &r_lut, &g_lut, &b_lut);
        cpu.apply_lut_rgb8(&mut c, &r_lut, &g_lut, &b_lut);
        assert_eq!(g, c, "lut_rgb8 GPU/CPU bit-exact");

        // 2. Vibrance (+40 / +20 and -35 / 0) — f32 vs f64 <= 1 LSB, >= 99.5% exact
        for (v, s) in [(40.0, 20.0), (-35.0, 0.0)] {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.vibrance(&mut g, v, s);
            cpu.vibrance(&mut c, v, s);
            let (max_e, pct) = max_abs_diff_and_exact_pct(&g, &c);
            assert!(
                max_e <= 1 && pct >= 99.5,
                "vibrance({v},{s}) max_err={max_e} exact={pct:.3}%"
            );
        }

        // 3. Photo Filter (Warming 85, preserve_luminosity true & false) — <= 1 LSB, >= 99.5% exact
        for pres in [true, false] {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.photo_filter(&mut g, [236, 138, 0], 25.0, pres);
            cpu.photo_filter(&mut c, [236, 138, 0], 25.0, pres);
            let (max_e, pct) = max_abs_diff_and_exact_pct(&g, &c);
            assert!(
                max_e <= 1 && pct >= 99.5,
                "photo_filter(pres={pres}) max_err={max_e} exact={pct:.3}%"
            );
        }

        // 4. Gaussian Blur (FIR r=1.5 AND odd-box r=6.0) — bit-exact (MAXERR == 0)!
        for r in [1.5, 6.0] {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.gaussian_blur(&mut g, r);
            cpu.gaussian_blur(&mut c, r);
            assert_eq!(g, c, "gaussian_blur(r={r}) GPU/CPU bit-exact");
        }

        // 5. Fused Unsharp Mask (FIR r=1.5 and odd-box r=4.0) — <= 1 LSB, >= 99.9% exact
        for r in [1.5, 4.0] {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.unsharp_mask(&mut g, 150.0, r, 4);
            cpu.unsharp_mask(&mut c, 150.0, r, 4);
            let (max_e, pct) = max_abs_diff_and_exact_pct(&g, &c);
            assert!(
                max_e <= 1 && pct >= 99.9,
                "unsharp_mask(r={r}) max_err={max_e} exact={pct:.3}%"
            );
        }

        // 6. Fused High Pass (r=1.5 and r=8.0) — bit-exact (MAXERR == 0)!
        for r in [1.5, 8.0] {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.high_pass(&mut g, r);
            cpu.high_pass(&mut c, r);
            assert_eq!(g, c, "high_pass(r={r}) GPU/CPU bit-exact");
        }

        // 7. Motion Blur (0° horizontal exact, 90° transposed exact, 30° oblique 3-pass Keys shear)
        for (ang, dist, exact_req) in [(0.0, 20.0, true), (90.0, 16.0, true), (30.0, 24.0, false)] {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.motion_blur(&mut g, ang, dist);
            cpu.motion_blur(&mut c, ang, dist);
            if exact_req {
                assert_eq!(g, c, "motion_blur({ang}°, {dist}px) bit-exact");
            } else {
                let (max_e, pct) = max_abs_diff_and_exact_pct(&g, &c);
                assert!(
                    max_e <= 1 && pct >= 99.5,
                    "motion_blur({ang}°, {dist}px) max_err={max_e} exact={pct:.3}%"
                );
            }
        }

        // 8. Surface Blur (bilateral) — <= 1 LSB, >= 99.5% exact
        {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.surface_blur(&mut g, 4, 25);
            cpu.surface_blur(&mut c, 4, 25);
            let (max_e, pct) = max_abs_diff_and_exact_pct(&g, &c);
            assert!(
                max_e <= 1 && pct >= 99.5,
                "surface_blur max_err={max_e} exact={pct:.3}%"
            );
        }

        // 9. Mosaic (2-pass GPU avg+fill) — bit-exact (MAXERR == 0)!
        {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.mosaic(&mut g, 12);
            cpu.mosaic(&mut c, 12);
            assert_eq!(g, c, "mosaic GPU/CPU bit-exact");
        }

        // 10. Twirl, Spherize (Normal / Horiz / Vert), Pinch — <= 1 LSB, >= 99.0% exact
        {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.twirl(&mut g, 90.0);
            cpu.twirl(&mut c, 90.0);
            let (max_e, pct) = max_abs_diff_and_exact_pct(&g, &c);
            assert!(
                max_e <= 1 && pct >= 99.0,
                "twirl max_err={max_e} exact={pct:.3}%"
            );
        }
        for mode in [
            SphereMode::Normal,
            SphereMode::HorizontalOnly,
            SphereMode::VerticalOnly,
        ] {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.spherize(&mut g, 75.0, mode);
            cpu.spherize(&mut c, 75.0, mode);
            let (max_e, pct) = max_abs_diff_and_exact_pct(&g, &c);
            assert!(
                max_e <= 1 && pct >= 99.0,
                "spherize({mode:?}) max_err={max_e} exact={pct:.3}%"
            );
        }
        {
            let (mut g, mut c) = (base.clone(), base.clone());
            engine.pinch(&mut g, 50.0);
            cpu.pinch(&mut c, 50.0);
            let (max_e, pct) = max_abs_diff_and_exact_pct(&g, &c);
            assert!(
                max_e <= 1 && pct >= 99.0,
                "pinch max_err={max_e} exact={pct:.3}%"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn apple_metal_native_sram_median_and_batched_chain_0bit_parity() {
        let engine = ComputeEngine::auto_detect();
        if !engine.supports_gpu_batch_op(&GpuBatchOp::Median(12)) {
            if std::env::var_os("CI").is_some() {
                eprintln!("Skipping Apple Metal SRAM test on headless CI runner without Metal GPU");
                return;
            }
            panic!("Apple Metal SRAM Median/Batch must be active on local macOS hardware");
        }

        let mut base = Surface::new(197, 143);
        for y in 0..143u32 {
            for x in 0..197u32 {
                let r = ((x * 7 + y * 13 + (x ^ y)) % 256) as u8;
                let g = ((x * 11 + y * 5 + 37) % 256) as u8;
                let b = ((x * 3 + y * 17 + 113) % 256) as u8;
                let a = if (x + y) % 9 == 0 { 180 } else { 255 };
                let idx = ((y * 197 + x) * 4) as usize;
                let bytes = base.bytes_mut();
                bytes[idx] = r;
                bytes[idx + 1] = g;
                bytes[idx + 2] = b;
                bytes[idx + 3] = a;
            }
        }

        // 1. 32 KB threadgroup-SRAM GPU Median across both W_STRIP=64 (r<=24) and W_STRIP=32 (r>24)
        for &r in &[1usize, 4, 6, 12, 24, 28] {
            let mut g = base.clone();
            engine.median(&mut g, r);
            let c = russet_imaging::median(&base, r);
            assert_eq!(g, c, "Apple Metal SRAM Median r={r} must be 0-bit exact");
        }

        // 2. Full multi-op GPU-resident batch (one MTLCommandBuffer, zero CPU readbacks in between!)
        let arc_base = Arc::new(base.clone());
        let (r_l, g_l, b_l) = russet_imaging::levels_luts_rgb8(russet_imaging::LevelsParams {
            rgb: russet_imaging::LevelsChannel {
                input_black: 6,
                input_white: 249,
                gamma: 1.03,
                output_black: 0,
                output_white: 255,
            },
            ..Default::default()
        });
        let bc_l = russet_imaging::brightness_contrast_lut_rgb8(4, 6);
        let ops = vec![
            GpuBatchOp::GaussianBlur(8.0),
            GpuBatchOp::UnsharpMask {
                amount: 120.0,
                radius: 2.0,
                threshold: 0,
            },
            GpuBatchOp::Sharpen3x3,
            GpuBatchOp::Median(6),
            GpuBatchOp::SharpenMore3x3,
            GpuBatchOp::LutRgb8 {
                r: Box::new(r_l),
                g: Box::new(g_l),
                b: Box::new(b_l),
            },
            GpuBatchOp::LutRgb8 {
                r: Box::new(bc_l),
                g: Box::new(bc_l),
                b: Box::new(bc_l),
            },
            GpuBatchOp::HueSatMaster {
                hue: 4,
                sat: 12,
                light: -3,
            },
            GpuBatchOp::Invert,
            GpuBatchOp::Desaturate,
            GpuBatchOp::HighPass(4.0),
            GpuBatchOp::MotionBlur {
                angle: 30.0,
                distance: 14.0,
            },
            GpuBatchOp::MotionBlur {
                angle: 75.0,
                distance: 12.0,
            },
        ];
        let gpu_out = engine
            .execute_batch(&arc_base, &ops, true)
            .expect("Apple Metal batch executed");

        // Compare against exact CPU chain
        let mut cpu_out = russet_imaging::gaussian_blur(&base, 8.0);
        cpu_out = russet_imaging::unsharp_mask(&cpu_out, 120.0, 2.0, 0);
        cpu_out = russet_imaging::sharpen_3x3(&cpu_out);
        cpu_out = russet_imaging::median(&cpu_out, 6);
        cpu_out = russet_imaging::sharpen_more_3x3(&cpu_out);
        cpu_out = russet_imaging::apply_lut_rgb8(&cpu_out, &r_l, &g_l, &b_l);
        cpu_out = russet_imaging::apply_lut_rgb8(&cpu_out, &bc_l, &bc_l, &bc_l);
        let mut hs = russet_imaging::HueSaturationParams::default();
        hs.master.hue = 4;
        hs.master.saturation = 12;
        hs.master.lightness = -3;
        cpu_out = russet_imaging::hue_saturation(&cpu_out, &hs);
        russet_imaging::invert_rgba8(&mut cpu_out);
        cpu_out = russet_imaging::desaturate(&cpu_out);
        cpu_out = russet_imaging::high_pass(&cpu_out, 4.0);
        cpu_out = russet_imaging::motion_blur(&cpu_out, 30.0, 14.0);
        cpu_out = russet_imaging::motion_blur(&cpu_out, 75.0, 12.0);

        let (max_e, pct) = max_abs_diff_and_exact_pct(&gpu_out, &cpu_out);
        assert!(
            max_e <= 1 && pct >= 99.8,
            "13-op Apple Metal batch max_err={max_e} exact={pct:.3}%"
        );
    }

    #[test]
    fn metal_gpu_raw_demosaic_and_enhance_match_cpu_f32() {
        use russet_imaging::raw_demosaic::{CfaPattern, RawSensorPlane};
        use russet_imaging::raw_enhance::RawEnhanceOptions;

        let engine = ComputeEngine::auto_detect();
        let w = 256u32;
        let h = 192u32;
        let mut raw = vec![0.0f32; (w * h) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let ch = CfaPattern::Rggb.color_at(x, y);
                let base = ((x as f32 / w as f32) * 0.7 + (y as f32 / h as f32) * 0.25) * 14000.0;
                let ch_off = match ch {
                    0 => 900.0,
                    1 => 450.0,
                    _ => 200.0,
                };
                raw[y * w as usize + x] = 512.0 + base + ch_off + (((x * 17 + y * 31) % 97) as f32);
            }
        }
        let plane = RawSensorPlane {
            width: w,
            height: h,
            cfa: CfaPattern::Rggb,
            black_level: [512.0; 4],
            white_level: [16383.0; 4],
            wb_multipliers: [1.85, 1.0, 1.45],
            data: raw,
        };
        let gpu_dem = engine.demosaic_raw_f32(&plane);
        let cpu_dem = russet_imaging::raw_demosaic::demosaic_rcd_f32_cpu(&plane);
        let max_dem_err = gpu_dem
            .f32_slice()
            .unwrap()
            .iter()
            .zip(cpu_dem.f32_slice().unwrap().iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_dem_err < 1e-4,
            "GPU Metal Bayer RCD demosaic must match CPU F32 (<1e-4), got {max_dem_err}"
        );

        let opts = RawEnhanceOptions {
            denoise_amount: 55.0,
            color_denoise: 45.0,
            super_resolution_2x: false,
            detail_preservation: 60.0,
        };
        let gpu_dn = engine.enhance_raw_denoise_f32(&gpu_dem, &opts);
        let cpu_dn = russet_imaging::raw_enhance::enhance_raw_denoise_f32_cpu(&cpu_dem, &opts);
        let max_dn_err = gpu_dn
            .f32_slice()
            .unwrap()
            .iter()
            .zip(cpu_dn.f32_slice().unwrap().iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_dn_err < 2e-3,
            "GPU Metal Linear-RAW Enhance Denoise must match CPU F32 (<2e-3), got {max_dn_err}"
        );

        let gpu_sr = engine.enhance_raw_superres_2x_f32(&gpu_dem, 60.0);
        let cpu_sr =
            russet_imaging::raw_enhance::enhance_raw_super_resolution_2x_f32_cpu(&cpu_dem, 60.0);
        assert_eq!(gpu_sr.width(), w * 2);
        assert_eq!(gpu_sr.height(), h * 2);
        let max_sr_err = gpu_sr
            .f32_slice()
            .unwrap()
            .iter()
            .zip(cpu_sr.f32_slice().unwrap().iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_sr_err < 1e-3,
            "GPU Metal Linear-RAW 2x Super-Res must match CPU F32 (<1e-3), got {max_sr_err}"
        );
    }

    #[cfg(feature = "wgpu-backend")]
    #[test]
    fn wgpu_vram_resident_batch_sram_median_and_raw_parity() {
        use russet_imaging::raw_demosaic::{CfaPattern, RawSensorPlane};
        use russet_imaging::raw_enhance::RawEnhanceOptions;

        let Some(gpu) = WgpuBackend::try_new_hardware() else {
            // Headless CI VMs without a hardware GPU skip cleanly.
            return;
        };

        let mut base = Surface::new(197, 143);
        for y in 0..143u32 {
            for x in 0..197u32 {
                let r = ((x * 7 + y * 13 + (x ^ y)) % 256) as u8;
                let g = ((x * 11 + y * 5 + 37) % 256) as u8;
                let b = ((x * 3 + y * 17 + 113) % 256) as u8;
                let a = if (x + y) % 9 == 0 { 180 } else { 255 };
                let idx = ((y * 197 + x) * 4) as usize;
                let bytes = base.bytes_mut();
                bytes[idx] = r;
                bytes[idx + 1] = g;
                bytes[idx + 2] = b;
                bytes[idx + 3] = a;
            }
        }

        // 1. Cross-platform WGSL Workgroup-SRAM Median (both 16 KB baseline & 32 KB fast path, 0-bit exact!)
        let max_r = gpu.filters.max_median_radius();
        for &r in &[1usize, 4, 6, 12, 24, 28] {
            if r > max_r {
                continue;
            }
            let mut g = base.clone();
            assert!(
                gpu.filters.median(&gpu.device, &gpu.queue, &mut g, r),
                "wgpu SRAM median r={r} should succeed"
            );
            let c = russet_imaging::median(&base, r);
            assert_eq!(g, c, "wgpu WGSL SRAM Median r={r} must be 0-bit exact");
            if r <= 24 {
                let mut g16 = base.clone();
                assert!(
                    gpu.filters
                        .median_16k_for_test(&gpu.device, &gpu.queue, &mut g16, r),
                    "wgpu 16KB SRAM median r={r} should succeed"
                );
                assert_eq!(
                    g16, c,
                    "wgpu 16KB WGSL SRAM Median r={r} must be 0-bit exact"
                );
            }
        }

        // 2. Full 13-op VRAM-resident batch (ONE wgpu::CommandEncoder submit + Arc::ptr_eq VRAM cache!)
        let arc_base = Arc::new(base.clone());
        let (r_l, g_l, b_l) = russet_imaging::levels_luts_rgb8(russet_imaging::LevelsParams {
            rgb: russet_imaging::LevelsChannel {
                input_black: 6,
                input_white: 249,
                gamma: 1.03,
                output_black: 0,
                output_white: 255,
            },
            ..Default::default()
        });
        let ops = vec![
            GpuBatchOp::LutRgb8 {
                r: Box::new(r_l),
                g: Box::new(g_l),
                b: Box::new(b_l),
            },
            GpuBatchOp::HueSatMaster {
                hue: 6,
                sat: 12,
                light: 2,
            },
            GpuBatchOp::Invert,
            GpuBatchOp::Desaturate,
            GpuBatchOp::Sharpen3x3,
            GpuBatchOp::SharpenMore3x3,
            GpuBatchOp::GaussianBlur(1.5),
            GpuBatchOp::GaussianBlur(12.0),
            GpuBatchOp::UnsharpMask {
                amount: 110.0,
                radius: 2.5,
                threshold: 2,
            },
            GpuBatchOp::HighPass(4.0),
            GpuBatchOp::Median(6),
            GpuBatchOp::MotionBlur {
                angle: 30.0,
                distance: 14.0,
            },
            GpuBatchOp::MotionBlur {
                angle: 75.0,
                distance: 12.0,
            },
        ];

        // First call: cache miss -> pinned staging upload into VRAM cache + single CommandEncoder submit
        let gpu_out_miss = gpu
            .filters
            .execute_batch(&gpu.device, &gpu.queue, &arc_base, &ops, true)
            .expect("wgpu VRAM batch (cache miss) should succeed");
        // Second call: Arc::ptr_eq VRAM cache hit -> pure VRAM-to-VRAM DMA blit, zero PCIe upload!
        let gpu_out_hit = gpu
            .filters
            .execute_batch(&gpu.device, &gpu.queue, &arc_base, &ops, true)
            .expect("wgpu VRAM batch (cache hit) should succeed");
        assert_eq!(
            gpu_out_miss, gpu_out_hit,
            "VRAM cache hit must be 0-bit identical to cache miss"
        );
        // writeback == false must also complete cleanly without returning a surface
        assert!(gpu
            .filters
            .execute_batch(&gpu.device, &gpu.queue, &arc_base, &ops, false)
            .is_none());

        let mut cpu_out = russet_imaging::apply_lut_rgb8(&base, &r_l, &g_l, &b_l);
        let mut hs = russet_imaging::HueSaturationParams::default();
        hs.master.hue = 6;
        hs.master.saturation = 12;
        hs.master.lightness = 2;
        cpu_out = russet_imaging::hue_saturation(&cpu_out, &hs);
        russet_imaging::invert_rgba8(&mut cpu_out);
        cpu_out = russet_imaging::desaturate(&cpu_out);
        cpu_out = russet_imaging::sharpen_3x3(&cpu_out);
        cpu_out = russet_imaging::sharpen_more_3x3(&cpu_out);
        cpu_out = russet_imaging::gaussian_blur(&cpu_out, 1.5);
        cpu_out = russet_imaging::gaussian_blur(&cpu_out, 12.0);
        cpu_out = russet_imaging::unsharp_mask(&cpu_out, 110.0, 2.5, 2);
        cpu_out = russet_imaging::high_pass(&cpu_out, 4.0);
        cpu_out = russet_imaging::median(&cpu_out, 6);
        cpu_out = russet_imaging::motion_blur(&cpu_out, 30.0, 14.0);
        cpu_out = russet_imaging::motion_blur(&cpu_out, 75.0, 12.0);

        let (max_e, pct) = max_abs_diff_and_exact_pct(&gpu_out_hit, &cpu_out);
        assert!(
            max_e <= 1 && pct >= 99.8,
            "13-op wgpu VRAM batch max_err={max_e} exact={pct:.3}%"
        );

        // 3. Cross-platform WGSL Linear-RAW RCD Demosaic + 3-Scale Denoise + 2x Super-Res
        let w = 160u32;
        let h = 120u32;
        let mut raw = vec![0.0f32; (w * h) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let ch = CfaPattern::Rggb.color_at(x, y);
                let base_v = ((x as f32 / w as f32) * 0.7 + (y as f32 / h as f32) * 0.25) * 14000.0;
                let ch_off = match ch {
                    0 => 900.0,
                    1 => 450.0,
                    _ => 200.0,
                };
                raw[y * w as usize + x] =
                    512.0 + base_v + ch_off + (((x * 17 + y * 31) % 97) as f32);
            }
        }
        let plane = RawSensorPlane {
            width: w,
            height: h,
            cfa: CfaPattern::Rggb,
            black_level: [512.0; 4],
            white_level: [16383.0; 4],
            wb_multipliers: [1.85, 1.0, 1.45],
            data: raw,
        };
        let gpu_dem = gpu
            .filters
            .demosaic_rcd_f32(&gpu.device, &gpu.queue, &plane)
            .expect("wgpu WGSL RAW RCD demosaic should succeed");
        let cpu_dem = russet_imaging::raw_demosaic::demosaic_rcd_f32_cpu(&plane);
        let max_dem_err = gpu_dem
            .f32_slice()
            .unwrap()
            .iter()
            .zip(cpu_dem.f32_slice().unwrap().iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_dem_err < 1e-4,
            "wgpu WGSL Bayer RCD demosaic must match CPU F32 (<1e-4), got {max_dem_err}"
        );

        let opts = RawEnhanceOptions {
            denoise_amount: 55.0,
            color_denoise: 45.0,
            super_resolution_2x: false,
            detail_preservation: 60.0,
        };
        let gpu_dn = gpu
            .filters
            .enhance_raw_denoise_f32(&gpu.device, &gpu.queue, &gpu_dem, &opts)
            .expect("wgpu WGSL RAW denoise should succeed");
        let cpu_dn = russet_imaging::raw_enhance::enhance_raw_denoise_f32_cpu(&cpu_dem, &opts);
        let max_dn_err = gpu_dn
            .f32_slice()
            .unwrap()
            .iter()
            .zip(cpu_dn.f32_slice().unwrap().iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_dn_err < 2e-3,
            "wgpu WGSL Linear-RAW Denoise must match CPU F32 (<2e-3), got {max_dn_err}"
        );

        let gpu_sr = gpu
            .filters
            .enhance_raw_superres_2x_f32(&gpu.device, &gpu.queue, &gpu_dem, 60.0)
            .expect("wgpu WGSL RAW 2x Super-Res should succeed");
        let cpu_sr =
            russet_imaging::raw_enhance::enhance_raw_super_resolution_2x_f32_cpu(&cpu_dem, 60.0);
        let max_sr_err = gpu_sr
            .f32_slice()
            .unwrap()
            .iter()
            .zip(cpu_sr.f32_slice().unwrap().iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_sr_err < 1e-3,
            "wgpu WGSL Linear-RAW 2x Super-Res must match CPU F32 (<1e-3), got {max_sr_err}"
        );
    }
}
