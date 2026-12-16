# Russet — Photato on Rust

**Cross-platform (Linux, Windows & macOS) Rust port of [Photato](https://github.com/ForensicIntelligence/Photato).**

> **Yes, Russet as in the potato — Photato on Rust.**

[Photato](https://github.com/ForensicIntelligence/Photato) was built macOS-first in native Swift + Apple Metal to reach Photoshop 2026 (`27.2.0`) command, workflow, and pixel-level parity as quickly as possible. As of **Photato Build `1087`**:

- **410 / 415 (`98.8%`)** deterministic live **Adobe Photoshop 2026 (`27.2.0`)** pixel-oracle parity across adjustments, filters, distortions, blend modes, layer styles, and compositing
- **39.6× – 114.2×** GPU compute speedups on 6.0 MP images (19 embedded Metal shaders)
- **Dual local HTTP APIs** built in: **353 interactive `/v1/*` commands** + drop-in **Adobe Photoshop API `/v2/*`** routes (zero cloud fees)
- **Browser Web Studios** for both Photato `/v1` and Adobe `/v2` driving the native desktop canvas live
- **Intelligent Offline Workflow Guide** with live `Show Me` UI highlighting and automatic editor step verification
- **OpenRouter, OpenUncensored & Custom OpenAI-Compatible Cloud AI** integration (`Generate Image`, `Prompt to Edit`, and selection-masked non-destructive `Generative Fill`)

**Russet** brings that entire verified engine, dual API server, Web Studio compatibility, Workflow Guide, AI provider stack, and Photoshop-calibrated imaging math to **Linux, Windows, and macOS** in pure Rust.

---

## Status: Active Port Kickoff

Russet is in **Phase 0 / Foundation** — the workspace architecture, core `Surface` pixel buffer, Photoshop `27.2.0`-calibrated reference kernels (`Invert`, 6-channel `Black & White`, and multi-layer integer compositing for `Normal`, `Multiply`, `Screen`, `Overlay`, `Darken`, `Lighten`), live **universal cross-vendor GPU compute engine** (`wgpu` + WGSL compute shaders with bit-exact GPU-vs-CPU parity verified on real hardware), and dual `/v1` + `/v2` API contract crates are live and compiling with cross-platform CI (`Linux`, `Windows`, `macOS`).

Every ported adjustment, filter, distortion, blend mode, and codec in Russet will be validated against the **same live Photoshop `27.2.0` + Photato pixel-oracle test fixtures** so parity stays locked at `99%+` (and bit-for-bit exact where deterministic).

---

## Universal GPU Acceleration

Unlike macOS-only Metal engines, **Russet (`russet-gpu`) targets every modern GPU vendor and OS** out of the box via a single Photoshop `27.2.0`-calibrated WGSL compute shader pipeline (`wgpu`), with optional vendor-native runtime hooks and a deterministic CPU fallback for headless servers and CI:

| GPU Vendor / Platform | Primary Hardware Backend (Zero SDK Install) | Optional Native Compute Runtime / Feature Flag |
|---|---|---|
| **Apple Silicon & Intel Macs** (M1–M4, Radeon/Intel) | **Metal** (`wgpu::Backends::METAL`) | — (Metal is native) |
| **NVIDIA** (RTX / GeForce / Quadro / Jetson) | **Vulkan** (Linux/Windows) · **DirectX 12** (Windows) | **NVIDIA CUDA** (`--features cuda`, runtime `libcuda`/`nvcuda.dll` probe) |
| **AMD** (Radeon RX / Pro / Instinct) | **Vulkan** (Linux/Windows) · **DirectX 12** (Windows) | **AMD ROCm / HIP** (`--features rocm`, runtime `libamdhip64`/`amdhip64.dll` probe) |
| **Intel** (Arc / Xe / Iris / UHD) | **Vulkan** (Linux/Windows) · **DirectX 12** (Windows) | **Intel oneAPI Level Zero** (`--features intel-level-zero`, runtime `libze_loader`/`ze_loader.dll` probe) |
| **Qualcomm Adreno / ARM Mali / Legacy** | **Vulkan** · **DirectX 12** · **OpenGL / GLES** · **WebGPU** | **OpenCL** (`--features opencl`, runtime probe) |
| **Headless Servers / CI / No GPU** | **Deterministic CPU Reference** (`CpuBackend`, `--no-default-features`) | Always available, bit-exact with GPU shaders (`MAXERR == 0`) |

- **Automatic hardware selection:** `ComputeEngine::auto_detect()` picks the highest-performance hardware GPU (filtering out software rasterizers like `llvmpipe`/`SwiftShader`/`WARP`) and falls back to `CpuBackend` only on headless systems.
- **Explicit backend override:** Callers can select `BackendPreference::PreferMetal`, `PreferVulkan`, `PreferDx12`, `PreferGl`, or `CpuOnly`.
- **Gigapixel-safe 2D dispatch:** Compute shaders dispatch in 2D workgroup grids so 24 MP – 100 MP+ images never exceed the hardware `65,535` workgroups-per-dimension limit.
- **Bit-exact GPU-vs-CPU tests:** Every WGSL compute shader is tested against `CpuBackend` for `MAXERR == 0` parity.

---

## Architecture & Workspace Crates

| Crate | Responsibility | Reference Upstream |
|---|---|---|
| [`russet-core`](crates/russet-core) | Tiled RGBA8/16/32F `Surface`, document model, layer stack, masks, history/undo, revisions, color management | `PhotoCraftCore` |
| [`russet-imaging`](crates/russet-imaging) | Photoshop `27.2.0`-calibrated adjustments, filters, distortions, blend modes, layer styles, brush & selection engines | `PhotoCraftImaging` |
| [`russet-gpu`](crates/russet-gpu) | Universal cross-vendor GPU compute engine (**Metal / Vulkan / DirectX 12 / OpenGL / WebGPU** via `wgpu` WGSL shaders + optional **CUDA / ROCm-HIP / Intel Level Zero / OpenCL** hooks + deterministic CPU fallback) | `MetalComputeEngine` |
| [`russet-api`](crates/russet-api) | Local HTTP server implementing Photato's 353 `/v1/*` commands, Adobe Photoshop API `/v2/*` jobs, and Web Studio protocol | `PhotatoAutomationAPI` |
| [`russet-app`](crates/russet-app) | Cross-platform desktop shell (Photoshop-identical Essentials workspace, Workflow Guide, OpenRouter / OpenUncensored AI) | `PhotoCraftApp` |

---

## Port Roadmap

- [x] **Milestone 0 — Workspace, Universal GPU & Oracle Foundation:** 5-crate Rust workspace, CI across Linux/Windows/macOS, core `Surface` buffer, live `wgpu` universal GPU compute engine (Metal / Vulkan / DX12 / OpenGL + CUDA/ROCm/Intel Level Zero/OpenCL runtime probes + CPU fallback), bit-exact GPU-vs-CPU parity tests
- [ ] **Milestone 1 — Core Document, Compositing & PSD/Image Codecs:** Full layer stack, 27 Photoshop blend modes, masks, clipping, PSD/PSB/PNG/JPEG/TIFF/WebP codecs, Undo/History
- [ ] **Milestone 2 — Calibrated Adjustments, Filters & Universal GPU Shaders:** Port all 19 GPU compute pipelines (Gaussian Blur, High Pass, Unsharp Mask, Surface Blur, 3-Pass Motion Blur, Spherize, Mosaic, Vibrance, Black & White, Photo Filter, etc.) to `russet-gpu` WGSL (`Metal` / `Vulkan` / `DX12` across Apple, NVIDIA, AMD, Intel, Qualcomm) with optional native CUDA/ROCm/Level Zero fast paths and CPU fallback
- [ ] **Milestone 3 — Dual Local HTTP APIs (`/v1` + `/v2/*`) & Web Studio Compatibility:** Full compatibility with Photato's `web-studio` (`/v1` & Adobe `/v2`) and automation clients
- [ ] **Milestone 4 — Cross-Platform Desktop UI, Workflow Guide & Cloud AI:** Native Linux/Windows/macOS desktop workspace, offline Workflow Guide, OpenRouter / OpenUncensored / Custom OpenAI-compatible AI providers
- [ ] **Milestone 5 — Full 415-Case Pixel-Oracle Verification:** Automated cross-platform parity verification against Photato Build `1087` & Photoshop `27.2.0`

---

## Quick Start

Requires Rust `1.80+` (`rustup` or system toolchain).

```bash
git clone https://github.com/ForensicIntelligence/Russet.git
cd Russet
cargo test --workspace
cargo run -p russet-app
```

---

## License

Dual-licensed under **MIT OR Apache-2.0**, matching Photato:
- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

*Russet and Photato are independent open-source projects and are not affiliated with or endorsed by Adobe.*
