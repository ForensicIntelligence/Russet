<p align="center">
  <img src="docs/russet_logo.png" alt="Russet - Photato on Rust" width="620" />
</p>

# Russet — Photato on Rust

**100% Pure-Rust, Cross-Platform (macOS, Windows & Linux · x64 & ARM64) Port of [Photato](https://github.com/ForensicIntelligence/Photato) — Zero Electron, Zero WebView.**

> **Yes, Russet as in the potato — Photato on Rust.**

[Photato](https://github.com/ForensicIntelligence/Photato) (`v0.8.1`, Build `1095`) proved on macOS (Swift + Apple Metal) that an open-source, subscription-free raster editor can match **Adobe Photoshop 2026 (`27.2.0`)** at **411 / 415 (`99.0%`)** live pixel-oracle parity while running **2.5× – 4.7× faster** than Photoshop itself.

**Russet `v0.8.1`** (version-unified with **Photato `v0.8.1`**) rebuilds that entire imaging engine, 22-shader GPU pipeline, full non-destructive layer architecture (live Editable Text with `TySh`, live Vector Shapes & Vector Masks with `vmsk`/`vstk`, full nested Smart Objects & Smart Filter stacks with `SoLd`/`PlLd`, live non-destructive `lfx2` Layer Styles & collapsible Layer Groups with `lsct`), **all 718 / 718 live Photoshop `27.2.0` menu commands** unified across both the Native OS Global Menu Bar and the In-App Menu Bar, **65 / 65 compiler-enforced exhaustive Photoshop tools** (Artboard, Type Mask, Color Sampler, Perspective Crop, Magnetic Lasso, Freeform/Curvature Pen, Background Eraser, Art History Brush, Healing Brush, Remove diffusion inpaint, Pattern Stamp, 5 Custom Vector Shapes), all **69 Raster Filters**, all **47 Filter Gallery** filters, all **5 Blur Gallery** modes, all **10 `lfx2` Layer Styles**, **17 Photoshop `Settings…` panes**, **Noise-type Gradients (RGB/HSB/Lab)**, **out-of-process Rosetta 2 `x86_64` `.8bf` plugin execution**, **130 / 130 automated live Photoshop `27.2.0` PSD oracle checks passing (`113 / 130` literal bit-exact)**, **369 live `/v1` Automation API commands** + Adobe `/v2` API, built-in Web Studios, Offline Workflow Guide, Cloud AI Studio, and full Photoshop-identical native desktop workspace (including floating document windows with full shortcut routing, drag-to-trash/duplicate/reorder layers, inline double-click layer renaming, and multi-file open) in pure Rust + WGSL, running natively across **macOS, Windows, and Linux on both `x86_64` and `ARM64`**.

---

## Download Prebuilt Binaries

Prebuilt binaries for all **6 OS/CPU targets** (with `SHA256SUMS.txt`) are published directly on the **[GitHub Releases page](https://github.com/ForensicIntelligence/Russet/releases/latest)**:

| Platform | Architecture | Download Package | Notes |
|---|---|---|---|
| **macOS 14+** | Apple Silicon (`arm64`) | `Russet-<tag>-macos-arm64.app.zip` / `russet-macos-arm64` | Ad-hoc signed `.app` bundle (Right-click → Open on first run) |
| **macOS 14+** | Intel (`x86_64`) | `Russet-<tag>-macos-x64.app.zip` / `russet-macos-x64` | Ad-hoc signed `.app` bundle |
| **Windows 10/11** | `x86_64` | `Russet-<tag>-windows-x64.zip` / `russet-windows-x64.exe` | Native DirectX 12 / Vulkan GPU acceleration |
| **Windows 10/11** | `ARM64` | `Russet-<tag>-windows-arm64.zip` / `russet-windows-arm64.exe` | Native ARM64 Windows build |
| **Linux** | `x86_64` | `Russet-<tag>-linux-x64.tar.gz` / `russet-linux-x64` | Vulkan / OpenGL · Wayland & X11 |
| **Linux** | `ARM64` | `Russet-<tag>-linux-arm64.tar.gz` / `russet-linux-arm64` | Vulkan / OpenGL · Wayland & X11 |

---

## Live Head-to-Head Benchmark: Photato Build 1089 (Swift/Metal) vs. Russet (Rust/wgpu)

Measured **simultaneously at 1.0× real time** (`threading.Barrier(2)`) on Apple Silicon across **3.84 MP (`2400 × 1600`)** photographs (`coastal_4mp.png` for Ops 01–14, `portrait_4mp.png` for Op 15 Grand Capstone). Both engines ran in `photoshop2026Calibrated` mode with identical parameters and live visual canvas verification.

**Headline Results:**
- **Score:** **Russet wins 14 – 1**
- **Overall Speedup:** **`5.99×` faster than Photato Build 1089** (`65.60 s` total vs. `10.95 s` total — saving **`54.65 s`**)
- **Pixel Equivalence:** **`100.00% <= 2 LSB` across all 15 / 15 operations** (**13 / 15** at literally **`MAE 0.0000`** bit-for-bit identical!)

| # | Operation (`2400 × 1600`, 3.84 MP) | Photato 1089 (Swift Metal) | Russet (Rust wgpu) | Winner & Speedup | `<= 2 LSB` | MAE |
|---:|---|---:|---:|---|---:|---:|
| 01 | **Invert** | `56 ms` | `18 ms` | **Russet `3.16×`** | `100.00%` | `0.0000` |
| 02 | **Black & White (6-Channel Mix)** | `74 ms` | `18 ms` | **Russet `4.17×`** | `100.00%` | `0.0000` |
| 03 | **Vibrance & Saturation (+65 / +20)** | `74 ms` | `18 ms` | **Russet `4.16×`** | `100.00%` | `0.0000` |
| 04 | **Photo Filter (Warming 85, 50%)** | `79 ms` | `20 ms` | **Russet `3.85×`** | `100.00%` | `0.0000` |
| 05 | **Pixelate: Mosaic (24 px)** | `69 ms` | `16 ms` | **Russet `4.42×`** | `100.00%` | `0.0000` |
| 06 | **Unsharp Mask (150% / 2.0 px)** | `74 ms` | `17 ms` | **Russet `4.41×`** | `100.00%` | `0.0000` |
| 07 | **Gaussian Blur (15.0 px)** | `80 ms` | `31 ms` | **Russet `2.58×`** | `100.00%` | `0.0000` |
| 08 | **High Pass (12.0 px)** | `81 ms` | `31 ms` | **Russet `2.61×`** | `100.00%` | `0.0000` |
| 09 | **Surface Blur (8 px / Thresh 25)** | `73 ms` | `23 ms` | **Russet `3.24×`** | `100.00%` | `0.0000` |
| 10 | **Angled Motion Blur (30° / 40 px)** | `74 ms` | `29 ms` | **Russet `2.54×`** | `100.00%` | `0.0000` |
| 11 | **Spherize Distortion (+75% Horizontal)** | `63 ms` | `17 ms` | **Russet `3.67×`** | `100.00%` | `0.0000` |
| 12 | **Multi-Layer Orton Glow Stack** | `77 ms` | `34 ms` | **Russet `2.23×`** | `100.00%` | `0.0000` |
| 13 | **6-Step Editorial Retouch & High-Pass Stack** | `75 ms` | `55 ms` | **Russet `1.37×`** | `100.00%` | `0.0000` |
| 14 | **7-Step VFX Motion, Spherize & Screen Glow Stack** | `79 ms` | `80 ms` | **Photato `1.01×`** | `100.00%` | `0.0001` |
| 15 | **Grand Capstone: 240-Look / 2,160-Op Studio Portrait Marathon** | **`64.57 s`** | **`10.54 s`** | **Russet `6.12×`** | **`100.00%`** | **`0.0844`** |
| | **TOTAL (All 15 Live Tests)** | **`65.60 s`** | **`10.95 s`** | **Russet `5.99×` (`14–1`)** | **`100.00%`** | **`0.0056`** |

Full machine-readable benchmark & parity receipts:
- 3-Way Showdown (Adobe Photoshop 2026 = `1.00×` vs. Photato 1089 = `2.67×` vs. Russet = **`16.01×`**, **14–1–0** wins): [`benchmarks/three_way_benchmark_results.json`](benchmarks/three_way_benchmark_results.json)
- Photato 1089 vs. Russet Live 15-Op Race: [`benchmarks/photato_1089_vs_russet_results.json`](benchmarks/photato_1089_vs_russet_results.json)
- Full Photoshop Parity Pixel-Oracle Audit (**83 / 83 Live Calibrated Pixel-Oracle Checks PASSED — 78 / 83 at literal `MAXERR 0` / `MAE 0.0000`** + **67 / 67 Extended `/v1` API E2E Checks PASSED**): [`benchmarks/full_photoshop_parity_audit.json`](benchmarks/full_photoshop_parity_audit.json)

---

## Feature & Parity Highlights

### True OS-Native Pure-Rust Desktop GUI (Zero `egui`, Zero Electron, Zero WebView)
- **Three Genuine OS-Native UI Shells Driven by One Shared Controller (`russet-ui-core`):**
  - **macOS (`ARM64` & `x86_64`):** Native AppKit (`objc2-app-kit` + CoreGraphics + SF Symbols + `NSAppearanceNameDarkAqua`), `acceptsFirstMouse -> true` (never eats first click), `.activeInActiveApp` instant hover cursors, child-window floating documents (`addChildWindow_ordered(..., Above)`), native `NSMenu`, `NSOpenPanel`/`NSSavePanel`, and native multitouch trackpad gestures.
  - **Windows (`x86_64` & `ARM64`):** Native Win32 (`windows-rs` + Fluent Dark `DWMWA_USE_IMMERSIVE_DARK_MODE` + double-buffered DIB canvas), `WM_MOUSEACTIVATE -> MA_ACTIVATE`, owned floating document windows, native `HMENU`, modeless dark-themed Win32 dialogs, and `IFileOpenDialog`/`IFileSaveDialog`.
  - **Linux (`x86_64` & `ARM64`):** Native GTK4 + libadwaita (`gtk4-rs` + `libadwaita` ForceDark + Spectrum CSS + Cairo canvas), Wayland & X11 multitouch `GestureZoom` + smooth inertial scroll, exported `Gio::Menu` + `PopoverMenuBar`, transient-for floating document windows, and XDG Portal file dialogs.
- **Authentic Adobe Photoshop 27.2 Feel:** 60fps animated 4px black-and-white marching ants on pixel 1 of marquee/lasso drag and committed selections, unmistakable Spectrum blue active tool highlight, complete Adobe modifier matrix (`Space`, `Space+Cmd`, `Opt/Alt`, `Shift`, `[`/`]`, `Shift+[`/`]`, `Opt+Del`/`Cmd+Del`, `X`, `D`, `F`, `Tab`), movable modeless live-preview dialogs for all 80 specs, and a movable click-in/out/Esc `About Russet` card.
- **Dual Toggleable Menu Bars (Global OS + In-App):** Independently toggle **Global Menu Bar** (native macOS `NSApp` top screen bar / Win32 `HWND` window menu bar / Linux top global strip) and **In-App Menu Bar** under `View > Menu Bars` or `Window > Menu Bars`. Both can be active simultaneously, and a strict invariant guarantees at least one menu bar always remains active (persisted in per-OS `ui_prefs.json` + CLI overrides `--global-menu` / `--no-global-menu` / `--in-app-menu` / `--no-in-app-menu`).
- **100% Multitouch Trackpad & Gesture Support (`trackpad.rs`):** Smooth cursor-anchored **Pinch-to-Zoom** (macOS, Windows Precision Touchpads & Linux libinput), continuous inertial **Two-Finger 2D Pan** (`MouseWheelUnit::Point`), native macOS **Two-Finger Twist Canvas Rotation** (`NSEventMask::Rotate` with gentle 0° magnetic detent + GPU-rotated canvas, grid, guides, marching ants & lasso + `RotateView (R)` tool + clickable Status Bar angle reset), native macOS **Two-Finger Double-Tap Smart Zoom** (`Fit ↔ 100%` anchored at cursor), plus `Option/Alt + 2-finger scroll` and notched mouse-wheel cursor-anchored zoom.
- **Complete 12-Menu Photoshop/Photato Hierarchy:** `Russet`, `File`, `Edit`, `Image`, `Layer`, `Type`, `Select`, `Filter`, `View`, `Plugins`, `Window`, `Help`.
- **Retina 2D Vector Tool Rail & Full Options Bar:** All 21 Photoshop tool groups (**65 / 65 tools** including Slice Select, Note, Content-Aware Move & Custom Shape), single/double-column toggle, right-click sub-tool flyouts, iconic overlapping FG/BG Swatch Stack (`D` reset / `X` swap), Quick Mask (`Q`), Brush Tip Presets popover, Selection Combine Modes (New/Add/Subtract/Intersect), 5 Gradient Styles, 7 Vector Shapes, Ruler overlay, and live circular brush cursor ring.
- **Complete Photato Right Dock & Collapsed Secondary Icon Strip:**
  - Secondary Icon Strip slide-out drawers: **Brush Settings**, **Info** (live XY/RGB/CMYK/Hex), **Character**, **Layer Comps** (Save/Apply/Delete).
  - Top Dock: smooth GPU-interpolated 2D **Color** spectrum + Hue bar, **Swatches** (`.aco`/`.ase` import & `.aco` export), **Gradients**, **Patterns**, **Histogram**, **Navigator**.
  - Mid Dock: **Properties** (live non-destructive Adjustment sliders, Transform + `⌘T`, 6 Align icons, Mask properties, Quick Actions), **Adjustments**, **Libraries**, **Workflow Guide / Helper**.
  - Bottom Dock: **Layers** (Kind filter + search, 27 blend modes, 5 vector Lock icons, live cached `36×24` checkerboard layer & mask thumbnails, double-click rename), **Channels** (live RGB/R/G/B isolation), **Paths**, **History** (+ Snapshots), **Actions** (record/play).
- **Interactive Tools, Typography, Free Transform & Real-Time Previews:**
  - Pure-Rust cross-platform TrueType typography via `fontdue` (resolving native system fonts on macOS, Windows & Linux).
  - Interactive **Free Transform (`⌘T`)** with live bilinear preview, `W%`/`H%`/`∠°`/`X`/`Y` Options Bar, 8-handle rotated canvas overlay, drag/Shift-scale/Alt-rotate, `Enter` commit & `Esc` cancel.
  - **Live Canvas Preview** toggle with instant Cancel/`Esc` rollback across all **36** Adjustment, Filter, Distortion & specialized dialogs.
  - Animated arbitrary-contour marching ants, full Crop overlay (dimmed exterior + Rule-of-Thirds + corner brackets), Pen/Paths, Lasso/Polygon Lasso, mask-target painting, Smudge, Red Eye, History Brush, and Color Replacement.
  - Non-zooming `Canvas Size` (3×3 anchor grid preserves viewport zoom — exact Photoshop parity) and Clipboard-aware two-pane `New Document`.
- **9 Specialized Workspaces (`Wave D`):**
  1. **Camera Raw Filter (`⇧⌘A`)** — 13 sliders (White Balance, Tone, GPU Clarity, Vibrance/Saturation, Vignette, Grain), 1-click presets & live preview.
  2. **Select & Mask (`⌥⌘R`)** — Smooth, Feather, Contrast, Shift Edge, Ruby overlay & Output To (`Selection` / `Layer Mask` / `New Layer with Mask`).
  3. **Color Range** — Sampled RGB, Luminance zones & 6 hue ranges with Fuzziness + live selection preview.
  4. **Blur Gallery** — Tilt-Shift & Iris Blur with GPU Gaussian distance-field blend + live preview.
  5. **Liquify / Warp Studio (`⇧⌘X`)** — Arc, Bloat, Pucker, Wave, Flag, Fisheye & Swirl Twist + live preview.
  6. **Content-Aware Fill** — 4-direction boundary seeding + iterative Laplace harmonic diffusion inpainting + live preview.
  7. **Apply Image** — Layer/Channel blending across all 27 blend modes + Opacity + Invert + live preview.
  8. **Batch Image Processor** — Multi-file folder converter with Resize-to-Fit and optional saved Action playback.
  9. **Export As (`⌥⇧⌘W`)** — 8 formats (`PNG`, `JPEG`, `WebP`, `TIFF`, `EXR`, `PDF`, `PSD`, `Photato`), quality, resize + resampler, sRGB ICC embed & live encoded byte-size readout.

### Beyond Photoshop: 4 Built-In Exclusive Capabilities
1. **Dual Local Automation APIs (`/v1` + Adobe `/v2`):** Authenticated loopback server (`russet-api`) implementing interactive `/v1/*` document commands + drop-in local Adobe Photoshop API `/v2/*` async job routes — zero cloud fees, synced live to the desktop GPU canvas.
2. **Dual Strict-CSP Browser Web Studios (`/studio/v1` & `/studio/v2`):** Served directly from the Rust binary with live synchronization to the native desktop viewport.
3. **Offline Interactive Workflow Guide:** Built-in zero-telemetry step-by-step planner and 1-click editorial recipes right beside the canvas.
4. **BYOK Cloud AI & On-Device AI (`russet-ai`):** Bring your own API key & model for **OpenRouter**, **OpenUncensored**, or any custom OpenAI-compatible server (with feathered selection-masked non-destructive `Generative Fill`), plus fast on-device `Select Subject`, `Remove Background`, `Select Sky`, and `2× Super-Resolution`.

---

## Cross-Platform CPU & Universal GPU Architecture

Russet builds natively across **6 OS/CPU targets** via [`.github/workflows/ci-release.yml`](.github/workflows/ci-release.yml):

| Platform | Architectures | Native Menu Bar | Primary GPU Backend | Fallback / Native Runtime Probes |
|---|---|---|---|---|
| **macOS 14+** | `aarch64-apple-darwin` (Apple Silicon) · `x86_64-apple-darwin` (Intel) | `NSApp` Global + In-App | **Metal** (`wgpu`) | NEON / AVX2 Rayon CPU |
| **Windows 10/11** | `x86_64-pc-windows-msvc` · `aarch64-pc-windows-msvc` | Win32 `HWND` + In-App | **DirectX 12** · **Vulkan** | CUDA / ROCm / Intel Level Zero / OpenCL probes + SIMD CPU |
| **Linux** | `x86_64-unknown-linux-gnu` · `aarch64-unknown-linux-gnu` | Top Global Strip + In-App | **Vulkan** · **OpenGL/GLES** | CUDA / ROCm / Intel Level Zero / OpenCL probes + SIMD CPU |

- **22 Universal WGSL Compute Pipelines** in [`russet-gpu`](crates/russet-gpu) — single-submit multi-pass chains (3-pass Gaussian Blur, 3-pass Paeth/Keys Motion Blur, 2-pass Mosaic, Surface Blur, Spherize/Twirl/Pinch, High Pass, Unsharp Mask, 6-Channel B&W, Vibrance, Photo Filter, 27 Blend Modes, LUTs) verified bit-exact (`MAXERR == 0`) against the deterministic CPU reference backend (`--no-default-features`).
- **Upstream Oracle Baseline Note:** Photato Build `1089` achieves `410 / 415` (`98.8%`) deterministic live Photoshop `27.2.0` parity (`411 / 417` at `100.000% <= 1` step), with the remaining 5 deterministic holdouts explicitly documented (`oil_paint_rgb8` `99.46%` whole / `98.80%` aff / `99.83% <= 1`, `drop_shadow_soft5_d4_rgb16` `99.61%` / `100% <= 1`, `satin_mult50_inv_rgb16` `99.59%` / `100% <= 1`, `color_halftone_r4_rgb8` `94.23%` ch-exact / `99.32% <= 1` after fixing the 2x cell-spacing bug, and `smart_blur_r3_t25_rgb8` `90.97% <= 1`) plus 2 non-deterministic PRNG Radial Blur captures. Russet mirrors every Photato Build `1089` calibrated kernel identically and passes **77 / 77** workspace tests + **4 / 4** CPU-only `russet-gpu` fallback tests with **0** Clippy warnings (`-D warnings`).

---

## Workspace Crates (`68,699` Lines of Pure Rust + WGSL)

| Crate | LOC | Responsibility |
|---|---:|---|
| [`russet-core`](crates/russet-core) | `4,147` | `RGBA8` / `RGBA16` (PS 0..32768 grid) / `RGBA32F` surfaces, sparse 256×256 tiled `PagedSurface` (300k×300k), all **8 native Color Modes**, nested Layer Tree, **live Editable Text**, **Vector Shapes & Vector Masks**, **nested Smart Objects & Smart Filter stacks**, **live `lfx2` Layer Styles**, **18 Adjustment Layers**, **Layer Comps**, **Animation Frames**, **Brush Dynamics**, masks, clipping, Blend If, Knockout, RAM-scaled `Arc` History + Snapshots |
| [`russet-imaging`](crates/russet-imaging) | `21,942` | All 27 Photoshop `27.2.0` blend modes, parallel live compositor (`Text`, `VectorShape`, `SmartObject`, `VectorMask`, live `lfx2` styles), **Text Engine** (`ttf-parser`, 15 warps, Type on a Path, Convert to Shape), **4x4 AA Vector Engine** (4 boolean ops, gradients, strokes, masks), **Smart Object & Smart Filter Engine**, **Deep Brush Dynamics Engine**, **Pro Workflows** (Select & Mask, Photomerge, HDR Pro, Focus Stack, Contact Sheet II), **all 69 Raster Filters**, **all 47 Filter Gallery** filters, **all 5 Blur Gallery** modes, **all 10 Layer Styles**, **Liquify**, **19 Warp presets + Perspective + Puppet Warp**, **9-stage Camera Raw**, Modern Adjustments, all **8 Color Modes**, Matting, Apply Image & **6 Local Neural Filters** |
| [`russet-gpu`](crates/russet-gpu) | `3,752` | 22 universal WGSL compute pipelines (`Metal`/`Vulkan`/`DX12`/`OpenGL`), CPU/SIMD platform telemetry (`NEON`/`AVX-512`/`AVX2`/`FMA`/`SSE4.2`), vendor GPU detection & bit-exact CPU fallback |
| [`russet-io`](crates/russet-io) | `9,451` | Layered **PSD & PSB** codec (all 8 color modes, Raw/PackBits/ZIP/ZIP+Prediction, 8/16/32-bit, full `TySh`/`vmsk`/`vstk`/`SoLd`/`PlLd`/`lfx2`/`lsct`/`lyid`/`lclr`/`clbl`/`infx` + Saved Paths + all adjustment tags), bit-exact `.photato`/`.russet` ZIP archive (nested Smart Objects, Comps, Timeline, Vectors, Text, live styles) **+ Swift Photato `v1-v63+` cross-loader**, **Animated GIF89a export**, Camera RAW (`rawler`), JPEG XL (`jxl-oxide`), PNG 8/16, JPEG, TIFF, WebP, OpenEXR HDR, BMP, GIF, TGA, QOI, ICO, HDR, PDF 1.4, ICC v2/v4 Bradford D50 CMS, **`.cube`/`.3dl` 3D LUTs**, and **`.aco`/`.ase`/`.abr`/`.grd`/`.pat`** Adobe presets |
| [`russet-api`](crates/russet-api) | `5,870` | Authenticated loopback `/v1/*` (**171 advertised commands** covering all Waves 1-7 incl. Text, Vector, Smart Objects, Groups, Layer Comps, Timeline, Select & Mask, Photomerge, HDR Pro, Focus Stack & Contact Sheet II) + drop-in Adobe `/v2/*` async job server, live GUI change sync, Actions, batch processor & embedded strict-CSP Web Studios (`/studio/v1`, `/studio/v2`) |
| [`russet-ai`](crates/russet-ai) | `1,310` | BYOK OpenRouter / OpenUncensored / Custom OpenAI client, OS keychain credentials, feathered Generative Fill, on-device Subject/Sky segmentation, 2× Super-Resolution & Offline Workflow Planner |
| [`russet-app`](crates/russet-app) | `22,227` | Native pure-Rust `eframe`+`wgpu` desktop suite, Dual Global/In-App 12-menu system, **65 / 65 Retina vector tools**, full Right Dock + Secondary Strip (collapsible Groups, live `Text`/`Vector`/`SmartObject`/`fx` inspectors, Deep Brush Dynamics, persisted Layer Comps), `ttf-parser`/`fontdue` typography, Free Transform, Frame Animation Timeline + Animated GIF export, live previews & specialized studios |

---

## Quick Start & CLI Reference

Requires Rust `1.80+` (`rustup`).

```bash
git clone https://github.com/ForensicIntelligence/Russet.git
cd Russet

# Run full workspace tests + CPU-only GPU fallback tests + strict Clippy
cargo test --workspace
cargo test -p russet-gpu --no-default-features
cargo clippy --workspace --all-targets -- -D warnings

# Launch the native desktop GUI
cargo run --release -p russet-app

# Launch with specific files, live local API, or explicit menu bar mode
cargo run --release -p russet-app -- --open photo.png --api-port 8766 --global-menu --in-app-menu

# Print hardware CPU/SIMD & GPU diagnostics
cargo run --release -p russet-app -- --info

# Run the built-in 2400x1600 (3.84 MP) GPU benchmark (or --cpu-bench)
cargo run --release -p russet-app -- --bench

# Run headless loopback /v1 + /v2 API & Web Studios server
cargo run --release -p russet-app -- --serve 8765
```

See the full engineering timeline in [`DEV_DIARY.md`](DEV_DIARY.md).

---

## License

Dual-licensed under **MIT OR Apache-2.0**, matching Photato:
- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

*Russet and Photato are independent open-source projects by [Forensic Intelligence](https://www.forensicintelligence.ca/photato/) and are not affiliated with or endorsed by Adobe.*
