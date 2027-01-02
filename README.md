<!-- Seamless editorial bento grid linking directly to the interactive parallax GitHub Pages site. Keep tags touching so GitHub renders zero gaps. -->
<p align="center"
><a href="https://forensicintelligence.github.io/Russet/"><img align="top" src="assets/readme/russet-hero.webp" width="100%" alt="Russet v1.0.0: Photoshop precision, forged in Rust, 11.85x faster. Open interactive parallax webpage."></a
><a href="https://forensicintelligence.github.io/Russet/"><img align="top" src="assets/readme/russet-nav-site.webp" width="25%" alt="Interactive Parallax Showcase"></a
><a href="https://github.com/ForensicIntelligence/Russet/releases/latest"><img align="top" src="assets/readme/russet-nav-releases.webp" width="25%" alt="Download v1.0.0 Binaries"></a
><a href="DEV_DIARY.md"><img align="top" src="assets/readme/russet-nav-diary.webp" width="25%" alt="Developer Diary"></a
><a href="https://forensicintelligence.github.io/Photato/"><img align="top" src="assets/readme/russet-nav-companion.webp" width="25%" alt="Photato Native Swift Sister Engine"></a
><a href="https://forensicintelligence.github.io/Russet/#accuracy"><img align="top" src="assets/readme/russet-stat-accuracy.webp" width="33.333%" alt="420 / 420 Live Photoshop 27.2.0 PSD Oracles Passing"></a
><a href="https://forensicintelligence.github.io/Russet/#performance"><img align="top" src="assets/readme/russet-stat-speed.webp" width="33.333%" alt="11.85x Faster than Photoshop 27.2.0 on 12.2 MP Benchmark"></a
><a href="https://forensicintelligence.github.io/Russet/#capabilities"><img align="top" src="assets/readme/russet-stat-coverage.webp" width="33.333%" alt="65 Tools, 732 Dispatched Commands, Full Camera Raw Studio and PDF/X"></a
><a href="https://forensicintelligence.github.io/Russet/#documentary"><img align="top" src="assets/readme/russet-documentary.webp" width="100%" alt="Watch the 12m 19s HD Live 3-Way Benchmark and Developer Documentary with Closed Captions"></a
><a href="https://forensicintelligence.github.io/Russet/#performance"><img align="top" src="assets/readme/russet-benchmark.webp" width="100%" alt="3-Way 12.2 MP Live ExtendScript Benchmark: Photoshop 218.713s, Photato 24.852s (8.80x), Russet 18.456s (11.85x)"></a
><a href="https://forensicintelligence.github.io/Russet/#capabilities"><img align="top" src="assets/readme/russet-card-acr.webp" width="50%" alt="Full Clean-Room Camera Raw Studio with RCD/X-Trans, DCP/LCP, Masks, HDR, Panorama, and 2x Super-Res"></a
><a href="https://forensicintelligence.github.io/Russet/#capabilities"><img align="top" src="assets/readme/russet-card-prepress.webp" width="50%" alt="Commercial 3D CLUT CMYK PDF/X-1a/X-4 Prepress, OpenType BiDi, and .jsx/.atn/.8bf"></a
><a href="https://forensicintelligence.github.io/Russet/#beyond"><img align="top" src="assets/readme/russet-card-unique-api.webp" width="50%" alt="Offline Interactive Workflow Guide and Dual Local Automation APIs (/v1 + Adobe /v2)"></a
><a href="https://forensicintelligence.github.io/Russet/#beyond"><img align="top" src="assets/readme/russet-card-unique-ai.webp" width="50%" alt="On-Device AI, BYOK Cloud AI, and Toggle-able GitHub Releases Auto-Updater"></a
><a href="https://forensicintelligence.github.io/Photato/"><img align="top" src="assets/readme/russet-companion.webp" width="100%" alt="Also available as Photato: Native Swift + Apple Silicon Metal sister engine"></a
></p>

# Russet - Photato on Rust

**100% Pure-Rust, Cross-Platform (macOS, Windows & Linux · x64 & ARM64) Port of [Photato](https://github.com/ForensicIntelligence/Photato): Zero Electron, Zero WebView.**

> **Yes, Russet as in the potato (Photato on Rust).**

[Photato](https://github.com/ForensicIntelligence/Photato) (`v1.3.0`, Build `1112`) proved on macOS (Swift + Apple Metal) that an open-source, subscription-free raster editor can match **Adobe Photoshop 2026 (`27.2.0`)** at **411 / 415 (`99.0%` deterministic)** live pixel-oracle parity (**374 / 417** literal bit-exact, **412 / 417** `<= 1` LSB) while running **`8.80x` faster** than Photoshop on a 12.2 MP 155-pass ExtendScript torture benchmark (`24.852 s` vs `218.713 s`).

**Russet `v1.3.0`** (Build `1112`, version-unified 100% with **Photato `v1.3.0`**, introducing the **Interactive Script & Action Runner Studio GUI** for `.atn` Actions, `.jsx` ExtendScript, `.axon` kernels, and `.flow.json` workflows with auto-generated parameter sliders & live Preview alongside **Axon Compiled Algorithmic Workflow Steps** and the **AI Workflow Flowchart Builder**) brings that entire engine across **macOS, Windows, and Linux (`x86_64` & `ARM64`)** with both a **native Apple Silicon Metal UMA compute backend** on macOS and a **VRAM-resident `wgpu` DirectX 12 / Vulkan accelerator** on Windows and Linux (single-`CommandEncoder` multi-op ExtendScript batching, `Arc::ptr_eq` VRAM source cache, persistent pinned ReBAR/APU staging ring, compact 4 B/px + 8 B/px O(1) sliding-window Gaussian & Motion Blur, 16 KB/32 KB on-chip workgroup-SRAM Perreault-Hebert Median, and WGSL Linear-RAW RCD Demosaic + Wavelet Denoise + 2x Super Resolution). On Apple M3 Ultra, Russet completes the full 12.2 MP 155-pass (~5,115 ops) three-way benchmark in **`18.456 s` (`11.85x` faster than Photoshop `27.2.0` at `218.713 s`)** at **`94.51%` literal 0-LSB exact / `99.44% <= 1 LSB` / `99.98% <= 2 LSB` / `100.00% <= 4 LSB` / `64.01 dB PSNR`**, and native Windows x64 + Linux x64 builds verify **`100.000%` bit-identical to each other** (`90.25 dB` / `99.988%` exact vs macOS Metal, **`64.02 dB PSNR`** vs live Photoshop `27.2.0`). Alongside full Camera Raw PV6 ProPhoto RGB parity (14-bit Bayer `.DNG` live PS `27.2.0` verified + shared opt-in Lensfun optics & ONNX models), full non-destructive layer architecture (live Editable Text with `TySh`/`Txt2`, OpenType/Glyphs/Match Font, live Vector Shapes & Vector Masks with `vogk`/`vmsk`/`vstk`, full nested Smart Objects & Smart Filter stacks with `SoLd`/`lnk2`/`FEid`, live non-destructive `lfx2` Layer Styles, collapsible Layer Groups with `lsct`, Artboards `artb`/`artd`, Spot & Alpha Channels `1006`/`1045`/`1077`/`1053`, live CMYK Soft Proofing & Gamut Warning, Keyframed Video Timeline, macOS EDR 10-bit/32-bit float HDR output), **7/7 bidirectional live Adobe Photoshop `27.2.0` PSD/PSB round-trip parity**, **all 718 / 718 non-cloud Photoshop `27.2.0` desktop menu commands (`732 / 732` dispatched with `0` unhandled)** unified across both the Native OS Global Menu Bar and the In-App Menu Bar, **65 / 65 compiler-enforced exhaustive Photoshop tools**, all **69 Raster Filters**, all **47 Filter Gallery** filters, all **5 Blur Gallery** modes, all **10 `lfx2` Layer Styles**, **17 Photoshop `Settings...` panes**, **Noise-type Gradients (RGB/HSB/Lab)**, **`.acb` Adobe Color Books (`12 / 12` live PS 2026 books, `5,243` colors + open-source RAL/Studio spot books)**, **on-canvas Perspective/Skew/4x4 Bicubic Bezier Warp + Pulled-String/Stylus Tilt/Rotation/Color Dynamics**, **`.atn` v16 binary action recording/export (verified inside live Photoshop `27.2.0`) + `placedLayerReplaceContents` + `conditional` actions**, **full ExtendScript (`.jsx` direct open/drop + `#include` + `File`/`Folder` disk I/O + native AppKit `ScriptUI` + `Photoshoo_Benchmark_1.2.jsx` `2.83 s` / `18.2x` faster than PS M1 Max)**, **UXP (`batchPlay` + HTML `<script src>` + `photoshop.imaging` + `uxp.storage`)**, **native & out-of-process Rosetta 2 `x86_64` `.8bf` plugin execution (`ChannelPortProcs` + `PiPL` + compiled C `.8bf` dylib bit-exact)**, **Hybrid BiRefNet-Lite + Apple Vision Remove Background**, **11 / 11 PanosFX `.atn` action packs (`132` actions, `7,109` steps, `0` unsupported verbs)**, **420 / 420 directly executed live Adobe Photoshop `27.2.0` PSD oracle checks passing (`375 / 420` = `89.3%` literal bit-exact, `416 / 420` = `99.0%` `<= 1` LSB, Waves 10-13 `144 / 144` = `100.0%`, Wave 13 `36 / 36` bit-exact)**, **348 / 348 wire-compatible Photato `/v1` dot-notation commands** (plus **369** legacy `snake_case` commands and all **12** Photato `/v1` parity routes) + Adobe `/v2` API, built-in Web Studios, Offline Workflow Guide, Cloud AI Studio, native installers (`.dmg`, Windows Inno Setup `.exe`, Linux `.deb`/`.AppImage`/Flatpak), and **three genuine OS-native desktop GUI shells** (macOS AppKit + Metal, Windows Win32 + DX12, Linux GTK4 + Vulkan) in **145,000+ lines of pure Rust + Metal/WGSL**, running natively across **macOS, Windows, and Linux on both `x86_64` and `ARM64`**.

---

## 3-Way 12.2 MP Live ExtendScript Benchmark (`v1.0.0` vs. Adobe Photoshop `27.2.0`)

Measured uncontended on **Apple M3 Ultra** running the exact same 12-chapter `.jsx` script (`ThreeWay_Photoshop_Benchmark.jsx`, `4032 x 3024` = 12.2 MP, `155` passes per chapter, ~5,115 full-resolution image operations) inside **Adobe Photoshop 2026 (`27.2.0`)**, **Photato `v1.0.0`**, and **Russet `v1.0.0`**, plus native **Windows x64** and **Linux x64** parity verification:

| Benchmark Chapter (12.2 MP `4032 x 3024`, 155 Passes) | Adobe Photoshop `27.2.0` | Photato `v1.0.0` | Russet `v1.0.0` | Russet Speedup vs. PS |
|---|---:|---:|---:|---:|
| `00_open_source_png` | `0.211 s` | `0.107 s` | `0.061 s` | **`3.46x`** |
| `01_orton_gaussian_glow` | `18.947 s` | `2.215 s` | `1.974 s` | **`9.60x`** |
| `02_highpass_frequency_detail` | `16.714 s` | `1.152 s` | `1.120 s` | **`14.92x`** |
| `03_directional_motion_blur` | `31.224 s` | `0.799 s` | `0.773 s` | **`40.39x`** |
| `04_median_noise_smoothing` | `34.615 s` | `10.609 s` | `7.410 s` | **`4.67x`** |
| `05_levels_and_bright_contrast` | `15.526 s` | `0.628 s` | `0.565 s` | **`27.48x`** |
| `06_huesat_and_chroma_smooth` | `19.117 s` | `3.428 s` | `2.352 s` | **`8.13x`** |
| `07_invert_desaturate_relief` | `18.482 s` | `1.163 s` | `1.112 s` | **`16.62x`** |
| `08_multistage_sharpening` | `28.922 s` | `1.222 s` | `1.173 s` | **`24.66x`** |
| `09_multilayer_composite_flatten` | `34.241 s` | `3.077 s` | `1.838 s` | **`18.63x`** |
| `10_selection_studio_frame` | `0.080 s` | `0.008 s` | `0.014 s` | **`5.71x`** |
| `11_save_lossless_png` | `0.584 s` | `0.443 s` | `0.061 s` | **`9.57x`** |
| **TOTAL WALL TIME** | **`218.713 s` (`1.00x`)** | **`24.852 s` (`8.80x`)** | **`18.456 s` (`11.85x`)** | **`11.85x` Faster** |
| **Final Image Accuracy vs. `output_photoshop.png`** | Reference (`12.2 MP`) | **`94.51%` 0-LSB · `99.44% <= 1` · `64.01 dB PSNR`** | **`94.51%` 0-LSB · `99.44% <= 1` · `64.01 dB PSNR`** | **`Max Err = 4`, `MAE = 0.0218`** |

---

## Parity Scoreboard (`v1.0.0` vs. Adobe Photoshop `27.2.0` & Photato `v1.0.0`)

| Parity Metric | Verified `v1.0.0` Result | Notes |
|---|---|---|
| **Cross-Platform Native Benchmark Parity (Windows x64 & Linux x64)** | **`100.000%` Windows=Linux bit-exact · `90.25 dB` vs macOS · `64.02 dB` vs PS `27.2.0`** | Full 155-pass 12.2 MP `.jsx` verified natively on `windows-latest` & `ubuntu-latest` (`94.52%` 0-LSB exact, `99.44% <= 1 LSB`, `100.00% <= 4 LSB` vs live PS `27.2.0`) |
| **Russet Live PS `27.2.0` Automated PSD Oracles (Full Corpus)** | **`420 / 420` (`100.0%`) PASSING** | **`375 / 420` (`89.3%`) literal bit-exact (`max_err = 0`)** · **`416 / 420` (`99.0%`) `<= 1` LSB** in `1.27 s` (zero duplicates across 4 suites: `130 + 106 + 16 + 168`) |
| **Russet Waves 10-13 Consecutive Live PS `27.2.0` PSDs** | **`144 / 144` (`100.0%`) PASSING** | **`141 / 144` (`97.9%`) literal bit-exact** · **Wave 13 `36 / 36` bit-exact** (including `sel_stroke_center_4px_rgb8` & `sel_stroke_outside_3px_rgb16` at `MAXERR = 0`) |
| **Bidirectional Live PS `27.2.0` PSD/PSB Round-Trip** | **`7 / 7` PASS (opened & verified inside live PS `27.2.0`)** | Editable `TySh`/`Txt2` text, `SoLd`/`lnk2`/`FEid` Smart Objects, multi-`lfx2`, `vogk`/`vmsk` live shapes, `artb`/`artd` artboards, `SPOTCOLOR` Pantone channels, and `8B64` PSB v2 |
| **Adobe Color Books (`.acb`) & Spot Libraries** | **`12 / 12` live PS 2026 `.acb` books (`5,243` colors)** | Full `8BCB` v1 RGB/CMYK/Lab decoder & encoder + built-in royalty-free RAL Classic & Open Studio Spot books |
| **Photato `/v1` Wire Compatibility (Live Loopback TCP)** | **`348 / 348` dot commands + `12 / 12` HTTP routes** | Accepts Photato `"parameters"` wire format + all **369** legacy `snake_case` commands (`photato_v1_wire_parity.rs`) |
| **Photato-vs-Russet Cross-Engine Pixel Parity** | **`83 / 83` (`100.00% <= 2 LSB`)** | **`78 / 83` literal `MAXERR = 0`** + **`30 / 30` 0-bit SHA-256** optimization matches |
| **Scale & Soak Benchmarks (`wave5_scale_and_soak`)** | **50.3 MP 16-bit composite `238.8 ms` · 100 MP HDR32 `1 MB` RAM** | 50.3 MP 16-bit Levels `858.6 ms`, 200-cycle blur/undo/comp soak `86.5 ms` (`0` panics) |
| **Radial Blur `Zoom` & Perona-Malik Smart Blur** | **`98.76% <= 1`** (vs PS `Good` mean) · **`94.78% <= 1`** (`MAE 0.337`) | Exact PS `[0, w-2] x [0, h-2]` bilinear clamp & `1..W-2` Neumann diffusion |
| **Toolbar Tools / Desktop Menus / Dispatched Commands** | **`65 / 65` tools · `718 / 718` non-cloud menus · `732 / 732` commands** | Compiler-enforced exhaustive dispatch (`0` unhandled) |
| **Adobe `.atn` Action Compatibility & v16 Binary Export** | **`11 / 11` PanosFX packs + DarkHaunted + live PS `.atn` export** | `132` actions, `7,109` steps, `0` unsupported verbs; exported `.atn` loaded & executed bit-exact in live PS `27.2.0`; `placedLayerReplaceContents` + `conditional` actions |
| **Scripting & Plugin Ecosystem** | **Full `.jsx` ExtendScript (`#include`, `$.evalFile`, `File`/`Folder` I/O, Native `ScriptUI`) · UXP (`batchPlay`/`imaging`/`storage`) · `.8bf`** | Direct `.jsx` open/double-click/drop execution, `ChannelPortProcs`, `PiPL` binary parser, live compiled C `.8bf` dylib + **Rosetta 2 `x86_64` `.8bf` bridge (`64 / 64` bit-exact)** |
| **Automated Workspace Tests & Strict Clippy** | **`149 / 149` passing** (`145` workspace + `4` CPU-only GPU) | **`0` warnings** under `cargo clippy --workspace --all-targets -- -D warnings` |
| **Cross-Platform Native Installers & Release Matrix** | **macOS `.dmg`/`.app.zip` · Windows Inno Setup `.exe` · Linux `.deb`/`.AppImage`/Flatpak** | 6 OS/CPU targets + macOS Universal `.dmg`/`.app.zip` |

---

## Download Prebuilt Binaries

Prebuilt binaries for all **6 OS/CPU targets** (with `SHA256SUMS.txt`) are published directly on the **[GitHub Releases page](https://github.com/ForensicIntelligence/Russet/releases/latest)**:

| Platform | Architecture | Download Package | Notes |
|---|---|---|---|
| **macOS 14+** | Universal (`arm64` + `x86_64`) | `Russet-<tag>-macos-universal.dmg` / `.app.zip` | Drag-to-Applications `.dmg` & ad-hoc signed `.app` bundle |
| **macOS 14+** | Apple Silicon (`arm64`) / Intel (`x86_64`) | `Russet-<tag>-macos-{arm64,x64}.dmg` / `.app.zip` | Per-architecture `.dmg` and signed `.app` |
| **Windows 10/11** | `x86_64` / `ARM64` | `Russet-<tag>-windows-{x64,arm64}-setup.exe` / `.zip` | Native Inno Setup installer (with file associations) + portable ZIP |
| **Linux** | `x86_64` / `ARM64` | `russet_<ver>_{amd64,arm64}.deb` / `.AppImage` / `.tar.gz` | Native `.deb`, `.AppImage`, Flatpak manifest & portable tarball |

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
- **Direct Live PS `27.2.0` Oracle Baseline (`v1.0.0-rc1`):** Russet `v1.0.0-rc1` directly executes and passes **`420 / 420`** unique live Adobe Photoshop `27.2.0` PSD captures across four dedicated integration suites (`photoshop_live_oracle.rs` `130/130`, `photoshop_live_oracle_extended.rs` `106/106`, `photoshop_live_oracle_waves9_13.rs` `16/16`, and `photoshop_live_oracle_waves9_13_full.rs` `168/168`) in **`1.27 s`** total: **`375 / 420` (`89.3%`)** literal bit-exact (`MAXERR = 0` or `<= 1e-4` HDR32), **`416 / 420` (`99.0%`)** `100% <= 1` LSB, and **`144 / 144` (`100.0%`, `141 / 144` bit-exact, Wave 13 `36 / 36` bit-exact)** across Waves 10-13 consecutive. Alongside **7/7 bidirectional live PS `27.2.0` PSD/PSB round-trip verification**, **12/12 live PS 2026 `.acb` Color Books**, calibrated Adobe Camera Raw PV5 tone curves, and **Wave 5 50.3 MP 16-bit / 100 MP HDR32 / 200-cycle soak benchmarks**, Russet passes **`142`** workspace tests + **`4`** CPU-only `russet-gpu` fallback tests (**`146` total**), with **`0`** Clippy warnings (`-D warnings`).

---

## Workspace Crates (`136,183` Lines of Pure Rust + WGSL across 9 Crates)

| Crate | LOC | Responsibility |
|---|---:|---|
| [`russet-core`](crates/russet-core) | `5,641` | `RGBA8` / `RGBA16` (PS `0..32768` grid) / `RGBA32F` surfaces, sparse `256x256` tiled `PagedSurface` (`300k x 300k`), all **8 native Color Modes**, nested Layer Tree, **live Editable Text**, **Vector Shapes & Vector Masks**, **nested Smart Objects & Smart Filter stacks**, **live `lfx2` Layer Styles**, **18 Adjustment Layers** (incl. `ColorLookup` 3D LUTs), **Layer Comps**, **Keyframed Video Timeline**, **Brush Dynamics**, **Adobe `.atn` v16 Action AST & binary encoder**, raw PSD/PSB source-tag preservation, masks, clipping, Blend If, Knockout, RAM-scaled `Arc` History + Snapshots |
| [`russet-imaging`](crates/russet-imaging) | `36,866` | All 27 Photoshop `27.2.0` blend modes, parallel live compositor (`Text` w/ Gamma 1.45 blending, `VectorShape`, `SmartObject`, `VectorMask` density, live `lfx2` styles, tetrahedral 3D LUTs), exact PS boundary-distance selection stroke (`36/36` Wave 13 bit-exact), **Pulled-String Brush Smoother, Stylus Pressure/Tilt/Rotation & Color Dynamics**, **BicubicLayerScale Q14** & 2-pass affine transforms, **Text Engine** (`ttf-parser`, OpenType/Glyphs/Match Font, 15 warps, Type on a Path, Convert to Shape), **4x4 AA Vector Engine**, **Smart Object & Smart Filter Engine** (`placedLayerReplaceContents`), **Pro Workflows**, **all 69 Raster Filters**, **all 47 Filter Gallery** filters, **all 5 Blur Gallery** modes, **all 10 Layer Styles**, **Liquify**, **19 Warp presets + Perspective + Puppet Warp**, **calibrated PV5 Camera Raw**, **Live CMYK Soft Proofing & Gamut Warning**, Radial Blur `[0, w-2]`, Perona-Malik Smart Blur, calibrated Reduce Noise, all **8 Color Modes**, Matting, Apply Image, `conditional` action branching & **6 Local Neural Filters** |
| [`russet-gpu`](crates/russet-gpu) | `3,753` | 22 universal WGSL compute pipelines (`Metal`/`Vulkan`/`DX12`/`OpenGL`), CPU/SIMD platform telemetry (`NEON`/`AVX-512`/`AVX2`/`FMA`/`SSE4.2`), vendor GPU detection & bit-exact CPU fallback |
| [`russet-io`](crates/russet-io) | `18,585` | Bidirectional lossless **PSD & PSB** codec (`TySh`/`Txt2`/`SoLd`/`lnk2`/`FEid`/`lfx2`/`vogk`/`vmsk`/`vstk`/`artb`/`artd`/`8B64`/Spot & Alpha channels `1006`/`1045`/`1077`/`1053` + official binary decoders for `levl`/`curv`/`hue2`/`grdm`/`clrL`/`brst`), bit-exact `.photato`/`.russet` ZIP archive **+ Swift Photato cross-loader**, **Animated GIF89a export**, Camera RAW (`rawler`), JPEG XL (`jxl-oxide`), PNG 8/16, JPEG, TIFF, WebP, OpenEXR HDR, BMP, GIF, TGA, QOI, ICO, HDR, PDF 1.4, ICC v2/v4 Bradford D50 CMS, **`.cube`/`.3dl` 3D LUTs**, **`.acb` Adobe Color Books (`12/12` live PS 2026 books) + open-source spot libraries**, **`.aco`/`.ase`/`.abr`/`.grd`/`.pat`/`.atn`** Adobe presets, and **420-capture live PS `27.2.0` oracle suite** |
| [`russet-scripting`](crates/russet-scripting) | `5,267` | **Photoshop ExtendScript (`.jsx` + `ScriptUI` `new Window`)** runtime, **UXP (`batchPlay` + HTML `<script src>` + `photoshop.imaging` + `uxp.storage.localFileSystem`)**, and native **Adobe `.8bf` FilterRecord C-ABI plugin host (`ChannelPortProcs` + `PiPL` binary parser + real compiled C `.8bf` dylib execution)** + out-of-process **Rosetta 2 `x86_64` `.8bf` worker bridge** (`--run-8bf-worker`) |
| [`russet-api`](crates/russet-api) | `9,909` | Authenticated loopback `/v1/*` with **348 / 348 Photato dot-notation wire-compatible commands** (`"parameters"` wire format + all **12** Photato `/v1` HTTP routes) alongside **369** legacy `snake_case` aliases + drop-in Adobe `/v2/*` async job server, live GUI change sync, Actions, batch processor & embedded strict-CSP Web Studios (`/studio/v1`, `/studio/v2`) |
| [`russet-ai`](crates/russet-ai) | `2,131` | BYOK OpenRouter / OpenUncensored / Custom OpenAI client, OS keychain credentials, feathered Generative Fill, **Hybrid BiRefNet-Lite CoreML + Apple Vision + Uniform Backdrop Counter Punch-Out** Subject/Background removal, Select Sky, 2x Super-Resolution & Offline Workflow Planner |
| [`russet-ui-core`](crates/russet-ui-core) | `26,028` | Toolkit-independent pure-Rust application controller (`RussetSession`), **65 / 65** exhaustive tools across 21 Adobe groups, **732-command** unified `menu_catalog`, declarative `DialogSpec` for **80+ dialogs** with live preview & rollback, on-canvas **Perspective / Skew / 4x4 Bicubic Bezier Warp + Smart Snapping**, live **Type selection / kerning / leading**, **Pen rubber-band Bezier preview**, stroke-level Brush/Eraser opacity ceiling, Background-layer eraser, single-snapshot bilinear Clone Stamp + live `+` tracking crosshair, 60fps marching ants & HUD overlays, full Adobe modifier matrix, redesigned Russet visual Tour, and offline Help Center + Workflow Guide |
| [`russet-app`](crates/russet-app) | `28,003` | **Three genuine OS-native pure-Rust UI shells** (zero `egui`, zero Electron, zero WebView): **macOS AppKit + Metal (with 10-bit/32-bit float EDR HDR output)** (`objc2-app-kit`), **Windows Win32 + DX12** (`windows-rs`), and **Linux GTK4 + libadwaita + Vulkan** (`gtk4-rs`) with Dual Global/In-App 12-menu bars, 3-pane stacked Right Dock, flush Spectrum Blue tabs with smooth 60fps tear-off/redock, floating document windows, Photoshop 2026 Home & New Document windows, multitouch trackpad gestures, and live preview dialogs |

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
