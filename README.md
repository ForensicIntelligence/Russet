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

Russet is in **Phase 0 / Foundation** — the workspace architecture, core `Surface` pixel buffer, Photoshop `27.2.0`-calibrated reference kernels (`Invert`, 6-channel `Black & White`, fixed-point `Overlay`), cross-platform GPU compute backend traits, and dual `/v1` + `/v2` API contract crates are live and compiling with cross-platform CI (`Linux`, `Windows`, `macOS`).

Every ported adjustment, filter, distortion, blend mode, and codec in Russet will be validated against the **same live Photoshop `27.2.0` + Photato Build `1087` pixel-oracle test fixtures** so parity stays locked at `99%+` (and bit-for-bit exact where deterministic).

---

## Architecture & Workspace Crates

| Crate | Responsibility | Reference Upstream |
|---|---|---|
| [`russet-core`](crates/russet-core) | Tiled RGBA8/16/32F `Surface`, document model, layer stack, masks, history/undo, revisions, color management | `PhotoCraftCore` |
| [`russet-imaging`](crates/russet-imaging) | Photoshop `27.2.0`-calibrated adjustments, filters, distortions, blend modes, layer styles, brush & selection engines | `PhotoCraftImaging` |
| [`russet-gpu`](crates/russet-gpu) | Cross-platform GPU compute kernels targeting **Vulkan / DirectX 12 / Metal** (`wgpu`) matching Photato's 19 MSL shaders | `MetalComputeEngine` |
| [`russet-api`](crates/russet-api) | Local HTTP server implementing Photato's 353 `/v1/*` commands, Adobe Photoshop API `/v2/*` jobs, and Web Studio protocol | `PhotatoAutomationAPI` |
| [`russet-app`](crates/russet-app) | Cross-platform desktop shell (Photoshop-identical Essentials workspace, Workflow Guide, OpenRouter / OpenUncensored AI) | `PhotoCraftApp` |

---

## Port Roadmap

- [x] **Milestone 0 — Workspace & Oracle Foundation:** 5-crate Rust workspace, CI across Linux/Windows/macOS, core `Surface` buffer, initial calibrated PS `27.2.0` kernels & unit tests
- [ ] **Milestone 1 — Core Document, Compositing & PSD/Image Codecs:** Full layer stack, 27 Photoshop blend modes, masks, clipping, PSD/PSB/PNG/JPEG/TIFF/WebP codecs, Undo/History
- [ ] **Milestone 2 — Calibrated Adjustments, Filters & `wgpu` Compute Shaders:** Port all 19 GPU compute pipelines (Gaussian Blur, High Pass, Unsharp Mask, Surface Blur, 3-Pass Motion Blur, Spherize, Mosaic, Vibrance, Black & White, Photo Filter, etc.) to WGSL (`Vulkan` / `DX12` / `Metal`) with `rayon` CPU fallback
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
