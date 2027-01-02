# Russet — Photato on Rust: Development Diary

Complete engineering record of rebuilding **Photato (`v0.8.1`, Build `1095`)** in **100% pure Rust + WGSL** (zero `egui`, zero Electron, zero WebView) across macOS, Windows, and Linux (`x86_64` & `ARM64`).

- **Repository:** `https://github.com/ForensicIntelligence/Russet`
- **Unified Release Baseline:** **`v1.3.1` (Build `1113`)** (version-unified 100% with **Photato `v1.3.1`**, Build `1113`: **`411 / 415` = `99.0%`** deterministic live Adobe Photoshop `27.2.0` pixel-oracle parity, **`374 / 417`** literal bit-exact, **`412 / 417`** `<= 1` step, Waves 10-13 **`144 / 144` = `100.0%`**)
- **Current Codebase (`v1.3.1`):** **`155,000+` lines of pure Rust + Metal/WGSL** across **9 crates** (with `script_studio.rs`, `axon.rs`, `flowchart.rs`, native macOS Speech/AVAudioEngine `voice_bridge.m`, and modularized `session/` & `platform_macos/`), **`188+`** automated workspace & GPU parity tests passing, **`420 / 420`** live PS `27.2.0` PSD oracles passing (**`375 / 420`** = `89.3%` literal bit-exact, **`416 / 420`** = `99.0%` `<= 1` LSB, Wave 13 **`36 / 36`** bit-exact), **`7 / 7`** bidirectional live PS `27.2.0` PSD/PSB round-trip verified, **`0`** Clippy warnings (`-D warnings`), **6 / 6** OS/CPU native installer & release matrix targets green.

### 2027-01-01: `v1.3.1` (Build `1113`, Unified 100% with Photato `v1.3.1`), Live Step-by-Step Visible Workflow Execution
- **Immediate Visible Reflection Per Step (`FlowchartExecutor::execute_node_on_buf`, `ActiveFlowchartRun`, `flowchart_tick_live_run`, `widgets.rs`, `dialogs.rs`):** Factored `FlowchartExecutor` into single-node execution (`execute_node_on_buf`) + summary reporting (`summarize_report`) and wired a non-blocking main-runloop step driver (`ActiveFlowchartRun` + `flowchart_tick_live_run`) across `Run Flow`, `Animated Walkthrough`, and `.flow.json` scripts inside Script & Action Runner Studio. Every pixel-modifying node immediately flushes its updated `Surface` to the live Metal/wgpu canvas and highlights the active node in amber-gold (`▶ `) before advancing to the next step (`450 ms` visible beat).
- **Single Clean Undo (`Cmd+Z`) & Bit-Exact Parity:** Intermediate steps update the live viewport without polluting History; completing the final step commits one clean `tab.commit_state` undo record producing bit-identical pixels to batch execution (verified by `flowchart_step_by_step_visible_execution_matches_batch`).
- **100% Per-Commit Feature Parity with Photato `v1.3.1`:** Shipped identically across both repositories with updated What's New (`Latest: v1.3.1 Build 1113`, `Previous: v1.3.0 Build 1112`), Dev Diaries, READMEs, CI workflows, and both GitHub Pages microsites (`docs/index.html`).

### 2027-01-01: `v1.3.0` (Build `1112`, Unified 100% with Photato `v1.3.0`), Interactive Script & Action Runner Studio GUI (.atn, .jsx, .axon & .flow.json)
- **Unified Script & Action Runner Studio (`crates/russet-ui-core/src/script_studio.rs`, `platform_macos/dialogs.rs`, `widgets.rs`, `File > Scripts > Script & Action Studio…`):** Run Adobe Photoshop Actions (`.atn` and loaded library actions), Adobe ExtendScript (`.jsx` / `.js`), Russet/Photato compiled Axon Kernel scripts (`.axon`), and Workflow Flowchart scripts (`.flow.json`) from one native DarkAqua AppKit studio with category filters (`All`, `Actions (.atn)`, `ExtendScript (.jsx)`, `Our Scripts (.axon/.flow)`), disk Open/Save, live Preview thumbnail, synced Menlo source code viewer, and execution console.
- **Auto-Generated Parameter GUI (`ScriptParameterEngine`):** Automatically parses `// @param` directives, top-level JavaScript `var`/`let`/`const` declarations, Axon Kernel DSL op arguments (including `Palette Mode` dropdowns), and Flowchart JSON `Variable` / node parameters into live native sliders, toggles, and dropdowns. Adjusting any GUI control updates the script source and live Preview immediately before running on the canvas as a single undoable step (`Cmd+Z`).
- **100% Per-Commit Feature Parity with Photato `v1.3.0`:** Shipped identically across both repositories with updated Onboarding, Help Center, Workflow Guide, What's New (`Latest: v1.3.0 Build 1112`, `Previous: v1.2.0 Build 1111`), Dev Diaries, READMEs, and both GitHub Pages microsites (`docs/index.html`).

### 2027-01-01: `v1.2.0` (Build `1111`, Unified 100% with Photato `v1.2.0`), Axon Compiled Algorithmic Workflow Steps, Multi-Axon Pipelines & Live Algorithm Previews
- **Axon Algorithm Compiler & Parallel `rayon` Pixel VM (`crates/russet-ui-core/src/axon.rs`, `flowchart.rs`, `voice_mic.rs`):** Whenever a user requests a transformation outside the abilities of standard Action steps (such as *"Make this look like Van Gogh"*, *"Make this look like Van Gogh on LSD"*, or *"Change this to look like a combination of Van Gogh and Giger"*), `Create Axon` derives a standalone deterministic algorithm in Axon Kernel DSL (`ink_to_canvas`, `domain_warp`, `flow_field_impasto`, `painterly_palette`, `spectral_interference`, `biomech_relief`, `impasto_sharpen`, `blend_output`) using the app's configured AI Settings (or the built-in Local AI Compiler).
- **Compiled Algorithm Only (Zero Prompts Stored · 0 AI Calls on Run):** `AxonProgram` stores ONLY the compiled algorithm source (`algorithm_source`), deterministic bytecode (`ops`), and FNV-1a `algorithm_hash`, NEVER the user's prompt. AI runs once per creation/change; every live preview, strength tweak, and workflow execution runs natively across all CPU cores via `rayon` with doubled-angle structure-tensor tangent fields (zero branch-cut seams), circular isotropy star/halo detection, bidirectional LIC oil impasto brushstrokes, and iridescent spectral interference.
- **Native AppKit Live Preview, Compiled Code Inspector & Multiple Axons per Workflow (`platform_macos/dialogs.rs`, `widgets.rs`):** Renders a live `NSImageView` preview + scrollable Menlo monospace compiled Axon Kernel DSL card before and after inserting into the flowchart (`insert_axon_node`), supports chaining multiple independent Axons in one workflow, and is verified live on `starrynight-original pen.png` (Van Gogh + Van Gogh on LSD) with 100% per-commit parity with Photato.

### 2027-01-01: `v1.1.0` (Build `1110`, Unified 100% with Photato `v1.1.0`), Optional AI Workflow Builder (Real-Time Typing + Lazy Voice Microphone + App AI Settings)
- **Optional AI Workflow Builder (`AiWorkflowPlanner` in `flowchart.rs`, `platform_macos/dialogs.rs`, `widgets.rs`):** Completely optional and toggle-able off via the toolbar `AI Builder` switch (`MenuBarPrefs.flowchart_ai_builder_enabled`). Typing a plain-English workflow description constructs connected nodes, parameter values, and golden live `Variable` wires in real time (`< 0.5 ms` local semantic planner with continuous focus preservation), and `Refine AI` / Return optionally refines via the user's configured app AI Settings (`DefaultCredentialStore`: OpenRouter, OpenUncensored, or Custom OpenAI-compatible server) with a 1-click `AI Settings…` button.
- **Native macOS Voice Microphone with Strict Lazy Permissions (`voice_bridge.m`, `build.rs`, `voice_mic.rs`, `Russet-Direct.entitlements`, `Info.plist`):** Clicking the `Voice` button streams live on-device Apple Speech + `AVAudioEngine` dictation straight into the workflow builder and supports full voice commands (`"run workflow"`, `"clear workflow"`, `"export script"`, `"stop listening"`). Zero microphone or speech calls happen on launch or panel open; permissions are requested ONLY when the user clicks Voice.
- **100% Per-Commit Feature Parity Enforcement:** Added mandatory bidirectional parity rules across both repos and unified Onboarding, Help Center, Workflow Guide, What's New (`Latest: v1.1.0 Build 1110`, `Previous: v1.0.2 Build 1109`), Dev Diaries, READMEs, and both GitHub Pages microsites (`docs/index.html`).

### 2027-01-01: `v1.0.2` (Build `1109`, Unified with Photato `v1.0.2`), Visual Workflow Flowchart Builder, Top-3 Smart Path Suggestions, Live Variables & Animated Walkthrough
- **Interactive Workflow Flowchart Engine & Native DarkAqua AppKit Studio (`crates/russet-ui-core/src/flowchart.rs`, `platform_macos/dialogs.rs`, `Window > Workflow Flowchart…`):** Built a 100% pure-Rust DAG engine and native AppKit node-graph studio (1:1 parity with Photato) featuring smooth cubic Bezier wires, golden live Variable bindings, clickable Output/Input ports, inline Variable slider inspection, one-click `.jsx` / Python / `curl` macro export, and live single-undo pixel execution on the active canvas.
- **Toggle-able Top-3 Smart Path Suggestions (`FlowchartSuggester::top_three`, `MenuBarPrefs.flowchart_smart_suggestions`):** Selecting any Output or Input flow port immediately suggests the 3 most likely downstream or upstream nodes with confidence percentages and reasons; clicking any suggestion spawns and auto-wires it, and the persisted `Smart Suggestions (Top 3)` toolbar switch turns suggestions off anytime.
- **First-Time Animated Walkthrough (`flowchart_tick_walkthrough`, `MenuBarPrefs.flowchart_walkthrough_seen`):** Mentioned in Onboarding, Help Center, and Workflow Guide (`help_content.rs`). First open suggests a quick Animated Walkthrough; accepting steps smoothly across 6 animated stages on the native timer (`antsTick:`), wires a live `Variable: contrast_boost = 42.0` into `Brightness / Contrast`, and automatically executes the finished workflow live on the active canvas (auto-generating a rich studio landscape canvas if none is open) for a dramatic, visible pixel edit.
- **Hardened GitHub Releases Auto-Updater & Microsite Update:** Verified live end-to-end GitHub Releases `(SemVer, Build)` background download + strict Apple Developer ID `codesign` verification + detached atomic bundle swap, updated `What's New` (`Latest: v1.0.2 Build 1109` / `Previous: v1.0.1 Build 1108`), and updated `docs/index.html`.

### 2027-01-01: `v1.0.1` (Build `1108`, Unified with Photato `v1.0.1`), Developer ID Signing, What's New Auto-Dialog, Interactive 8-Point Crop, 3-Plane GPU Move Cache, Monolith Split & Strategic Suite
- **CI, Updater & Apple Developer ID Signing (`updates.rs`, `scripts/build-macos-app.sh`, `.github/workflows/ci-release.yml`):** Upgraded GitHub release updater to compare `(semver, build_number)`, added `Swatinem/rust-cache@v2` + `hdiutil -fs HFS+` + Developer ID signing/notarization hooks in CI and local macOS build script.
- **Automatic What's New Dialog (`theme.rs`, `dialog_spec.rs`, `platform_macos/dialogs.rs`):** Auto-presents after fresh install or update with Latest Build (`v1.0.1` Build `1108`) and Previous Build (`v1.0.0` Build `1107`) in separate sections and an unchecked-by-default `"Don't show this again"` toggle.
- **Photoshop-Feel UX Polish (`layer_ops.rs`, `session/`, `canvas_view.rs`, `options_bar.rs`):** Added double-line Photoshop Layers drag-to-reorder, Shift multi-select Move preservation, 1-click `Align To: Selection / Canvas` pill, interactive 8-point Crop handles with drag-inside reposition + outside-corner straighten + aspect presets (`Free`, `1:1`, `4:5`, `16:9`, `Original`), cross-document Move translucent thumbnail ghost + blue drop border, GPU-backed 3-plane `MovePreviewCache`, and tablet stylus pressure/tilt/barrel-rotation nib dynamics.
- **Monolith Architecture Split, UI Smoke Harness, Diagnostics & Crash Recovery (`session/`, `platform_macos/`, `diagnostics.rs`, `scripts/ui-smoke-test.py`):** Split `session.rs` (7.8k LOC) into 4 submodules and `platform_macos/mod.rs` (9.7k LOC) into 5 submodules with zero Clippy warnings, added `Help > Copy Diagnostics Bundle` (zero pixel data), added `~/.config/russet/recovery/` crash-recovery snapshots with launch restore prompt, and checked in `scripts/ui-smoke-test.py`.
- **Strategic Features (`strategic_features.rs`):** Added Live Workflow Recorder `.jsx` / Python / `curl` script export, non-destructive RAW (`RawSmartParameters`) & AI Mask (`AiMaskSmartParameters`) Smart Layer re-evaluation, and canonical `.photato-kit` cross-app preset & workspace sync packages natively interchangeable with Photato.

### 2026-12-30: `v1.0.0` General Availability (Aligned with Photato `v1.0.0` Build `1107`), Cross-Platform Windows/Linux 155-Pass Parity Verification, VRAM-Resident DX12/Vulkan Accelerator & Full Camera Raw PV6 Parity
- **Cross-Platform Windows DX12 / Linux Vulkan VRAM-Resident Accelerator (`crates/russet-gpu/src/filters_gpu.rs`, `filter_shaders.wgsl`):** Brought full GPU-resident acceleration parity to Windows and Linux via `wgpu`: single-`CommandEncoder` multi-op ExtendScript batching (`execute_batch`) across all 11 `GpuBatchOp` variants, 1-slot `Arc::ptr_eq` VRAM source cache (VRAM-to-VRAM DMA blit, zero PCIe upload on hit), persistent pinned upload/readback staging ring (ReBAR/SAM & APU friendly), compact 4 B/px (`u32`) + 8 B/px (`u16x2`) O(1) sliding-window Gaussian & Motion Blur (2.7x-4x lower VRAM bandwidth), 16 KB & 32 KB on-chip workgroup-SRAM (`var<workgroup>`) 0-bit exact Perreault-Hebert Median, and WGSL Linear-RAW RCD Demosaic + 3-Scale Wavelet Denoise + 2x Directional Super Resolution (`wgpu_vram_resident_batch_sram_median_and_raw_parity` passing).
- **Verified Native Windows x64, Linux x64 & macOS ARM64 155-Pass Benchmark Parity (Run `52906007362`):** Ran the exact 12.2 MP `ThreeWay_Photoshop_Benchmark.jsx` (~5,115 full-res ops) natively on `windows-latest`, `ubuntu-latest`, and `macos-latest`. Windows x64 and Linux x64 produced bit-identical output SHA-256 (`9d41fc3cd0bc...`), achieving **`99.988%` exact / `90.25 dB`** vs macOS M3 Ultra Metal (`f8d10073acb7...`) and **`94.52%` exact / `99.44% <= 1 LSB` / `100.00% <= 4 LSB` / `64.02 dB PSNR`** vs live Adobe Photoshop `27.2.0`.
- **Full Camera Raw PV6 & 14-Bit Bayer `.DNG` Parity (`camera_raw.rs`, `raw_models.rs`, `raw_enhance.rs`):** Closed all 4 RAW gaps (ProPhoto RGB PV6 calibration `6.62 -> 3.50 LSB` / `34.18 dB` across 16 live PS ACR oracles, Metal + WGSL GPU RAW demosaic/enhance, shared opt-in Lensfun XML + ONNX `NAFNet`/`Swin2SR 2x` manager, and real 14-bit Bayer `.DNG` live PS `27.2.0` verification `46.62 -> 8.44 LSB` / `25.00 dB`).

### 2026-12-30: `v1.0.0-rc4` Apple Silicon Native Metal Backend, Heterogeneous GPU+NEON Median, GPU-Resident ExtendScript Batching (`18.456 s` = `11.85x` Faster Than Photoshop `27.2.0` at `64.01 dB PSNR`) & 3s Solid Splash (Aligned with Photato `v1.0.0-rc4`, Build `1106`)
- **Native Apple Silicon Metal Backend (`crates/russet-gpu/src/metal_apple.rs`):** Added a direct `metal = "0.31"` + `objc = "0.2"` compute engine on macOS (retaining universal `wgpu` on Windows/Linux) that operates directly on zero-copy `StorageModeShared` Unified Memory buffers without `wgpu` staging belt copies or per-pass readbacks.
- **Compact `uchar4`/`ushort4` O(1) Sliding-Window Shaders:** Cut UMA memory traffic 4x on Gaussian Blur, Unsharp Mask, High Pass, and Motion Blur with Photoshop-calibrated fixed-point rounding (`0`-bit GPU-vs-CPU parity verified in `apple_metal_native_sram_median_and_batched_chain_0bit_parity`).
- **True Heterogeneous Apple Silicon UMA Concurrent Median:** Split `Median` across disjoint row bands of the exact same `StorageModeShared` UMA buffer: the GPU runs dynamic-SRAM `median_sram_u8` (`set_threadgroup_memory_length` + register-only coarse/fine bucket search) on the top band while all CPU P-cores simultaneously execute a branchless ARM64 NEON Hillis-Steele prefix-sum (`vextq_u16`/`vcleq_u16`/`vaddvq_u8`) solver (`median_rgba8_band`) on the bottom band.
- **Single-`MTLCommandBuffer` GPU-Resident ExtendScript Batching & 800 GB/s Blit Cache:** Batched multi-pass `.jsx` filter sequences into a single `MTLCommandBuffer` with `Arc::ptr_eq` hardware `MTLBlitCommandEncoder` source caching.
- **3-Second Solid Instant-Dismiss Splash Screen:** Displays launch splash immediately on macOS, Windows, and Linux for 3.0 seconds with zero fade, dismissing instantly on any click, tap, or keystroke.
- **Verified Uncontended 3-Way 12.2 MP Benchmark (`ThreeWay_Photoshop_Benchmark.jsx`, 155 passes / ~5,115 ops on Apple M3 Ultra):**
  - **Adobe Photoshop 2026 (`27.2.0`):** `218.713 s` (`1.00x`, reference `output_photoshop.png`)
  - **Photato `v1.0.0-rc4` (Swift + Heterogeneous Metal):** **`24.852 s`** (**`8.80x` faster than PS**, **`8.83x` faster than `v1.0.0-rc3`**; `94.51%` 0-LSB exact, `99.44% <= 1 LSB`, `100.00% <= 4 LSB`, `MAE 0.0218`, `Max Err 4`, **`64.01 dB PSNR`**)
  - **Russet `v1.0.0-rc4` (Pure Rust + Native Metal):** **`18.456 s`** (**`11.85x` faster than PS**, **`13.49x` faster than `v1.0.0-rc3`**; `94.51%` 0-LSB exact, `99.44% <= 1 LSB`, `100.00% <= 4 LSB`, `MAE 0.0218`, `Max Err 4`, **`64.01 dB PSNR`**)

### 2026-12-29: `v1.0.0-rc3` Unified Release (`Photoshoo_Benchmark_1.2.jsx` `2.83 s` / `18.2x` Faster Than PS M1 Max & Full `.jsx` ExtendScript Parity)
- Unified marketing release `v1.0.0-rc3` with Photato Build `1105`, adding direct `.jsx` open/drop, recursive `#include`/`$.evalFile`, real `File`/`Folder` disk I/O, native AppKit `ScriptUI`, O(W*H) EDT selection expand, and 196 MP pyramid Content-Aware Fill (`2.83 s` total on `Photoshoo_Benchmark_1.2.jsx`).

### 2026-12-29: `v1.0.0-rc2` Beta Testing Fix Sweep (Aligned with Photato `v1.0.0-rc2`, Build `1101`)
- **Transparent-Backdrop Layer Styles Compositing (`crates/russet-imaging/src/layer_styles.rs`)**: Added alpha-aware Porter-Duff source-over RGB8 and RGB16 helpers (`ls_composite_over_rgb8`, `ls_composite_over_rgb15`) so hiding the Background layer never turns styled layers (Drop Shadow, Outer Glow, Stroke, Blend Interior) invisible (`alpha = 0`), while keeping opaque-backdrop (`ba == 255` / `32768`) math bit-for-bit identical across all 420 live PS oracles.
- **macOS 14+ Canvas Bounds Clipping (`crates/russet-app/src/platform_macos/canvas_view.rs`)**: Enabled `clipsToBounds = true` on `RussetCanvasView` and wrapped `render_canvas()` in `NSGraphicsContext::saveGraphicsState` + `NSBezierPath::clipRect(bounds)` + `restoreGraphicsState` so zoomed floating documents (`Cmd-+`) never draw outside canvas bounds over toolbars or docks.
- **Cross-Document Move Tool Compositing & Real-Viewport `Cmd+0` (`session.rs`, `canvas_view.rs`, `commands.rs`)**: Dragging a layer with the Move Tool onto another open Russet document window now restores the source layer in Window A and composites a new layer into Window B centered at the drop position (or centered in Window B with `Shift`), and `Cmd+0` (`view.fit`) now uses the active canvas's actual viewport dimensions and resets pan to `(0, 0)`.
- **Drop Shadow Dialog Ergonomics (`dialog_spec.rs`)**: Moved Drop Shadow controls (Enable, Angle, Distance, Spread, Size, Opacity, Color) directly to the top of `Layer Style` so basic settings are immediately visible without scrolling.
- **Save As Format Picker, Sticky Export Preferences & Destination Picker (`theme.rs`, `session.rs`, `platform_macos/mod.rs`)**: Added a native macOS `Format:` `NSPopUpButton` accessory view (13 formats: PNG, JPEG, PSD, PSB, TIFF, WebP, PDF, OpenEXR, GIF, BMP, TGA, Photato, Russet) to `NSSavePanel` that updates the filename extension live; persisted `open_as_tabs`, `quick_export_format`, `quick_export_quality`, and `quick_export_srgb` in `menu_bar.json`; pre-populated `Export As` from saved preferences; and wired both `Export As` and `Quick Export` to open `NSSavePanel` with the chosen format.
- **Floating Window Z-Order Flicker Fix (`platform_macos/mod.rs`)**: Replaced `orderWindow_relativeTo(Above, main_window)` with `if !isKeyWindow { orderFront(None) }` so switching between overlapping floating windows stays crisp and flicker-free.

---

## Crate Inventory (`v0.8.1`)

| Crate | Lines (Rust + WGSL) | Role |
|---|---:|---|
| `crates/russet-core` | `5,213` | Multi-depth `Surface` (`U8`/`U16`/`F32`), sparse tiled `PagedSurface` (`300k×300k`), 8 native Color Modes, nested Layer Tree, live Editable Text, Vector Shapes & Masks, nested Smart Objects & Smart Filters, live `lfx2` Layer Styles, Layer Comps, Keyframed Video Timeline, Brush Dynamics, Adobe `.atn` Action AST, History + Snapshots |
| `crates/russet-imaging` | `33,440` | 27 PS `27.2.0` blend modes, live non-destructive compositor, Text Engine (`ttf-parser`, OpenType/Glyphs/Match Font), 4x4 AA Vector Engine, Smart Object/Filter Engine, Deep Brush Dynamics, Pro Workflows (Select & Mask, Photomerge, HDR Pro, Focus Stack, Contact Sheet II, Vanishing Point, Trap, Calculations, Flame/Tree/Picture Frame), all 69 Raster Filters, 47 Filter Gallery, 5 Blur Gallery, 10 Layer Styles, Liquify, 19 Warps, Camera Raw, Live CMYK Soft Proofing & Gamut Warning, Radial Blur `[0, w-2]`, Perona-Malik Smart Blur, calibrated Reduce Noise, 8 Color Modes & 6 Neural Filters |
| `crates/russet-gpu` | `3,753` | 22 universal WGSL compute pipelines (`wgpu`), CPU/SIMD platform telemetry, vendor probes & bit-exact CPU fallback |
| `crates/russet-io` | `9,957` | Full layered PSD/PSB (`TySh`, `vmsk`/`vstk`, `SoLd`/`PlLd`, `lfx2`, `lsct`, `lyid`, `lclr`, `clbl`, `infx`, Saved Paths, all adjustments), bit-exact `.photato`/`.russet`, Animated GIF89a, RAW, JXL, PNG 8/16, JPEG, TIFF, WebP, OpenEXR HDR, PDF 1.4, ICC CMS, `.cube`/`.3dl`, `.aco`/`.ase`/`.abr`/`.grd`/`.pat`/`.atn`, and 130-capture live PS `27.2.0` oracle suite |
| `crates/russet-scripting` | `4,723` | Photoshop ExtendScript (`.jsx`) runtime, UXP (`batchPlay` + HTML `<script src>` / inline scripts + shared Photato/Russet plugin discovery), and native Adobe `.8bf` FilterRecord C-ABI plugin host + out-of-process Rosetta 2 `x86_64` `.8bf` worker bridge (`--run-8bf-worker`) |
| `crates/russet-api` | `7,370` | Authenticated loopback `/v1/*` (`369` commands) + drop-in Adobe `/v2/*` server, live GUI sync, Actions & strict-CSP Web Studios |
| `crates/russet-ai` | `2,111` | BYOK OpenRouter / OpenUncensored / Custom OpenAI client, Hybrid BiRefNet-Lite CoreML + Apple Vision + Uniform Backdrop Counter Punch-Out Remove Background/Select Subject, Select Sky, 2× Super-Res & Offline Helper |
| `crates/russet-ui-core` | `25,426` | Toolkit-independent pure-Rust application controller (`RussetSession`), 65/65 exhaustive tools, 732-command `menu_catalog`, 80+ declarative `DialogSpec` live-preview specs, stroke-level Brush/Eraser opacity ceiling, Background-layer eraser, single-snapshot bilinear Clone Stamp + live `+` tracking crosshair, 60fps marching ants & HUD overlays, Adobe modifier matrix, Help Center & Workflow Guide |
| `crates/russet-app` | `26,409` | Three genuine OS-native pure-Rust UI shells: macOS AppKit + Metal (`objc2-app-kit`), Windows Win32 + DX12 (`windows-rs`), and Linux GTK4 + libadwaita + Vulkan (`gtk4-rs`) with Dual Global/In-App 12-menu bars, 3-pane stacked Right Dock, flush Spectrum Blue tabs with tear-off/redock, floating windows, Photoshop 2026 Home & New Document screens & multitouch gestures |
| **Total** | **`118,402`** | **100% Pure Rust + WGSL · 9 Crates · Zero `egui` · Zero Electron · Zero WebView** |

---

## Chronological Engineering Log

### 2026-12-15 — Foundation & Swift-to-Rust Sync Pipeline

- **`e825b75` — Initial Russet Workspace Foundation**
  - Created the multi-crate Cargo workspace (`russet-core`, `russet-imaging`, `russet-gpu`, `russet-api`, `russet-app`), core `Surface` pixel buffer, initial Photoshop `27.2.0`-calibrated kernels (`Invert`, 6-channel `Black & White`, integer blend anchors), and cross-platform CI skeleton.
- **`1bca7a1` — Photato → Russet Swift-to-Rust Commit-Sync Pipeline**
  - Added automated sync tracking (`SYNC_STATE.json`, `.russet-sync/`, `scripts/`) so upstream Photato commits can be tracked and mirrored cleanly into Russet.

---

### 2026-12-16 — Phases 1 through 7c (Engine, GPU, I/O, APIs, AI & Desktop Shell)

- **`476e9e9` — Universal Cross-Vendor GPU Compute Engine**
  - Built `russet-gpu` on `wgpu` targeting **Metal** (macOS), **Vulkan** (Linux/Windows), **DirectX 12** (Windows), and **OpenGL/GLES**, plus optional vendor-native runtime probes (`CUDA`, `ROCm/HIP`, `Intel oneAPI Level Zero`, `OpenCL`) and a deterministic `CpuBackend` (`--no-default-features`) verified bit-exact (`MAXERR == 0`).
- **`27187a9` — Phase 1: Core Document Graph, 27 Blend Modes & Parallel Compositor**
  - Implemented `U8`, Photoshop `0..32768` `U16`, and linear HDR `F32` pixel storage, sparse `256×256` `PagedSurface` (tested on `300,000 × 300,000` canvas with single allocated tile), nested Pass-Through/Isolated layer groups, clipping masks, `Blend If` (Gray/R/G/B with feather), Shallow/Deep `Knockout`, RAM-scaled `Arc` History with undo/redo, all **27 Photoshop `27.2.0` blend modes** (CPU + GPU WGSL), and Rayon parallel packed-RGBA8 compositing.
- **`c81a1fd` — Phase 2: Calibrated Adjustments, Filters, Distortions, Resampling & `lfx2` Styles**
  - Ported all **14 Photoshop-calibrated Adjustments** (Levels, Curves, Brightness/Contrast Modern & Legacy, Exposure HDR, Vibrance, Color Balance, Photo Filter ACE XYZ_D50, 6-Channel Black & White + Tint, Hue/Saturation, Channel Mixer, Selective Color, Gradient Map, Posterize, Threshold, Invert, Desaturate, Equalize), **17 Filters & Distortions** (3-pass Gaussian Blur, Box Blur, 3-pass Paeth/Keys Motion Blur, Radial Zoom Blur, bilateral Surface Blur, High Pass, Unsharp Mask, Median, Dust & Scratches, Mosaic, Emboss, Find Edges, Solarize, Spherize, Twirl, Pinch, Polar Coordinates, ZigZag, Ripple), **5 Photoshop Resamplers** (`Nearest`, `Bilinear`, `Bicubic`, `Bicubic Sharper`, `Bicubic Smoother`), and **`lfx2` Layer Styles** (Drop Shadow, Inner Shadow, Outer Glow, Color Overlay, Stroke). Validated with live Photoshop `27.2.0` oracle unit tests.
- **`fcbd033` — Phase 3: 22-Shader Universal WGSL Compute Engine & Single-Submit Chains**
  - Expanded `russet-gpu` to **22 WGSL compute pipelines** with single-submit multi-pass command encoding (eliminating per-pass host readbacks on Gaussian Blur, Motion Blur, Surface Blur, Mosaic, Unsharp Mask, High Pass, etc.) and verified bit-exact GPU-vs-CPU parity across all 19 filter shaders plus 3 core shaders.
- **`dad2241` — Phase 4: `russet-io` Complete File Format & ICC Color Management Stack**
  - Built pure-Rust layered **PSD & PSB** reader/writer (Raw, PackBits, ZIP, ZIP-with-Prediction across 8/16/32-bit RGB, Grayscale, CMYK, Lab), bit-for-bit lossless `.photato`/`.russet` ZIP archive, PNG (8/16-bit + `iCCP` + `pHYs` DPI), JPEG, TIFF (8/16/32-bit), WebP, OpenEXR 32-bit linear HDR (preserving `< 0.0` and `> 1.0`), PDF 1.4 export, ICC v2/v4 Bradford D50 working-space CMS (`sRGB`, `Display P3`, `Adobe RGB 1998`, `ProPhoto RGB`, `Linear sRGB`, `Gray 2.2`, `Dot Gain 20%`, `SWOP CMYK v2`), and Photoshop `.aco`/`.ase` swatch interchange.
- **`d6b0953` — Phase 5: `russet-api` Dual Local HTTP APIs & Strict-CSP Web Studios**
  - Built authenticated loopback HTTP server supporting interactive `/v1/*` document commands + drop-in local **Adobe Photoshop API `/v2/*`** async job routes, Actions recording/playback, batch mutation endpoints, and embedded strict-CSP browser Web Studios (`/studio/v1` and `/studio/v2`) with zero-mock loopback E2E tests.
- **`dda81c7` — Phase 6: `russet-ai` Cloud BYOK Providers & On-Device AI**
  - Implemented BYOK **OpenRouter**, **OpenUncensored**, and custom OpenAI-compatible clients with secure credential storage and feathered non-destructive selection-masked `Generative Fill`, plus on-device `Select Subject`, `Remove Background`, `Select Sky`, `2× Super-Resolution`, and offline workflow planning (`plan_edits_offline`).
- **`478ed72` — Phase 7: Native Pure-Rust Desktop GUI (`eframe` + `wgpu`)**
  - Built the zero-Electron, zero-WebView native desktop application with Photoshop dark-neutral `StudioTheme`, multi-tab workspace, Clipboard-aware two-pane `New Document`, non-zooming `Canvas Size` (3×3 anchor grid), artistic Photato Man splash screen, and Adobe-style About dialog.
- **`df574fe` — Phase 7b: Complete 12-Menu Bar & 44-Dialog Wiring**
  - Added all 12 Photoshop/Photato menus (`menus.rs`), all 44 `ActiveDialog` workflows (`dialogs.rs`), and clickable `HistoryStack::entries()`/`jump_to()`.
- **`e4823db` — Phase 7c: Live Desktop GUI ↔ Local API Synchronization**
  - Wired atomic `change_epoch`, `last_changed_doc`, and `on_change` egui repaint wakeup so external `/v1` & `/v2` API commands update the native GPU viewport in real time, plus `revert`/`focus` commands and CLI launch flags (`--open`, `--api-port`, `--api-token`, `--window-pos`, `--window-size`, `--no-splash`).
- **`e415078` — Cross-Platform `x64` & `ARM64` Architecture Support & 6-Target CI Matrix**
  - Added `CpuPlatformInfo` runtime SIMD detection (`NEON`, `AVX-512`, `AVX2`, `FMA`, `SSE4.2`, `SSE2`), Qualcomm Adreno & ARM Mali vendor recognition, ARM64 Linux ROCm/LevelZero probes, and full 6-target CI & release workflow (`.github/workflows/ci-release.yml`: macOS ARM64/x64, Windows x64/ARM64, Linux x64/ARM64).

---

### 2026-12-16 — Visual & Interactive Parity Waves A – D

After capturing our first side-by-side viewport comparison (`twins_check.png`) against Photato Build `1089`, we executed four focused parity waves to close every visual and workflow gap:

- **`8922848` — Wave A: Retina 2D Vector Icons, FG/BG Swatch Stack & Full Options Bar**
  - Created `icons.rs` with custom Retina 2D vector icons (`egui::Painter`) for all 21 tool groups (eliminating Unicode missing-glyph boxes), Photoshop overlapping FG/BG Swatch Stack (`D`/`X`), Quick Mask icon, Selection Mode icons, 5 Layer Lock icons, 6 Align icons, and Home icon.
  - Upgraded the Options Bar with Brush Tip & Presets popover (6 built-in presets), blend mode, opacity, flow, smoothing, airbrush, pressure toggles, 5 Gradient styles (`Linear`, `Radial`, `Angle`, `Reflected`, `Diamond`), Ruler measurement overlay, layer lock enforcement, selection-clipped painting, and live circular brush cursor ring.
- **`1c4ca6a` — Wave B: Photato Right Dock, Secondary Icon Strip & Live Thumbnails**
  - Extracted `panels.rs` with collapsed Secondary Icon Strip + slide-out drawers (`Brush Settings`, `Info` with live XY/RGB/CMYK/Hex, `Character`, `Layer Comps`).
  - Built GPU-interpolated 2D Saturation/Brightness spectrum mesh + smooth Hue spectrum, `Swatches` (`.aco`/`.ase` import/export), `Gradients`, `Patterns`, `Histogram`, `Navigator` (with red viewport box), `Properties` (live non-destructive Adjustment sliders, Transform, 6 Align icons, Mask Properties, Quick Actions), `Adjustments`, `Libraries`, `Guide/Helper`, `Layers` (Kind filter + search, 27 blend modes, 5 locks, live cached `36×24` checkerboard layer & mask thumbnails, double-click rename), `Channels` (live RGB/R/G/B isolation), `Paths` (polygon rasterizer), `History` (+ Snapshots), and `Actions`.
- **`45a8e63` — Wave C: Interactive Tools, TrueType Typography, Free Transform & Live Previews**
  - Added pure-Rust cross-platform TrueType rasterizer (`typography.rs` via `fontdue`) resolving native system fonts across macOS, Windows, and Linux.
  - Implemented interactive **Free Transform (`⌘T`)** with live bilinear preview, `W%`/`H%`/`∠°`/`X`/`Y` Options Bar, 8-handle rotated canvas box, and drag/Shift-scale/Alt-rotate.
  - Wired **Live Canvas Preview** + instant Cancel/`Esc` rollback across all Adjustment, Filter, and Distortion dialogs.
  - Added arbitrary-contour animated marching ants, full Photoshop Crop overlay (dimmed exterior + Rule-of-Thirds + corner brackets), Pen/Paths with anchor handles, Freehand/Magnetic/Polygon Lasso, Row/Column Marquee, Object/Quick Selection, all 6 Vector Shapes (Fill/Stroke + live drag preview), mask-target painting, Smudge, Red Eye, History Brush, and Color Replacement.
- **`7eac2aa` — Wave D: 9 Specialized Photato Workspaces & Dialogs**
  - Created `workspaces.rs` implementing:
    1. **Camera Raw Filter (`⇧⌘A`)** — 13 sliders + GPU clarity/vibrance + presets + live preview
    2. **Select & Mask (`⌥⌘R`)** — Smooth, Feather, Contrast, Shift Edge, Ruby overlay & Output To
    3. **Color Range** — Sampled RGB, Luminance zones & 6 hue ranges with live selection preview
    4. **Blur Gallery** — Tilt-Shift & Iris Blur via GPU Gaussian distance-field blend + live preview
    5. **Liquify / Warp Studio (`⇧⌘X`)** — Arc, Bloat, Pucker, Wave, Flag, Fisheye & Swirl Twist + live preview
    6. **Content-Aware Fill** — 4-direction boundary seeding + iterative Laplace diffusion inpainting + live preview
    7. **Apply Image** — Source layer/channel blending across all 27 blend modes + live preview
    8. **Batch Image Processor** — Multi-file folder converter + Resize-to-Fit + saved Action playback
    9. **Export As (`⌥⇧⌘W`)** — 8 formats, quality, resize + resampler, sRGB ICC embed & live byte-size readout.
- **`700b04f` — Glyph Polish**
  - Replaced the final 4 non-ASCII glyphs in Russet's Options & Contextual bars with crisp ASCII labels so twin viewports rendered with zero missing-glyph boxes.

---

### 2026-12-16 — Live Photato Build 1089 vs. Russet Head-to-Head Benchmark & Broadcast Video

Executed the full **15-operation simultaneous real-time benchmark** (`Photato Build 1089` Left vs. `Russet` Right on `2400 × 1600`, 3.84 MP images) and rendered the `2560 × 1080` Cinema Ultrawide broadcast showcase video (`3m 44s`, 60 fps visual-paint verification, 10× pixel-diff maps, unbroken `64.57 s` vs. `10.54 s` Grand Capstone marathon, 4 live exclusive capabilities demos, and FI end card):

- **Ops 01 – 14 (`coastal_4mp.png`):** `Photato 1.03 s` vs. `Russet 0.41 s` — **Russet wins 13 / 14**, **`100.00% <= 2 LSB`** on all 14 ops (`0.0000 MAE` on Ops 01–13, `0.0001 MAE` on Op 14 7-Step VFX Stack).
- **Op 15 Grand Capstone (`portrait_4mp.png`, 240 Looks / 2,160 full 3.84 MP GPU + Compositor operations — apples-to-apples 1 native Action/batch call per look):**
  - **Photato Build 1089 (Swift + Metal):** `64.57 s`
  - **Russet (Pure Rust + wgpu):** `10.54 s` (**`6.12×` faster**, `54.03 s` saved)
  - **Final Chiaroscuro Portrait Equivalence:** **`100.00% <= 2 LSB`** (`MAE 0.0844`)
- **Grand Total (All 15 Live Tests):**
  - **Photato Build 1089:** `65.60 s`
  - **Russet:** `10.95 s` (**`5.99×` faster overall**, **14 – 1** win record, **`100.00% <= 2 LSB`** across **15 / 15** operations)

---

### 2026-12-16 — Dual Toggleable Global OS & In-App Menu Bars

- **`1daa003` — Independently Toggleable Global OS Menu Bar & In-App Menu Bar**
  - Added `global_menu.rs` (`muda` on macOS & Windows; clean top global strip on Linux with zero GTK window coupling) exposing the identical 12-menu hierarchy in both the OS Global Menu Bar and the In-App Menu Bar.
  - Added `View > Menu Bars` and `Window > Menu Bars` checkboxes (`Global Menu Bar`, `In-App Menu Bar`) in both menus, enforcing a strict **at-least-one-active invariant** (`show_global_menu || show_in_app_menu`) while allowing both to be active simultaneously.
  - Persisted preferences to per-OS `ui_prefs.json`, added CLI overrides (`--global-menu` / `--no-global-menu` / `--in-app-menu` / `--no-in-app-menu`), added invariant unit tests, and live-verified native macOS Global Menu Bar population and dynamic removal.

---

### 2026-12-16 — 100% Multitouch Trackpad Support, Clean Blank Canvas & Automated 6-Target Release Publishing (`v0.1.1`)

- **Multitouch Trackpad & Canvas Rotation Engine (`trackpad.rs`):**
  - Implemented cursor-anchored **Pinch-to-Zoom** (macOS `PinchGesture`, Windows Precision Touchpads, Linux libinput & multi-touch), smooth inertial **Two-Finger 2D Pan** (`MouseWheelUnit::Point`, cleanly separated from notched mouse wheel zoom), native macOS **Two-Finger Twist Rotation** (`NSEventMask::Rotate` local monitor with clean `Drop` unregistration & gentle 0° magnetic detent), native macOS **Two-Finger Double-Tap Smart Zoom** (`NSEventMask::SmartMagnify` toggling `Fit ↔ 100%` under cursor), `RotateView (R)` tool + Options Bar + Status Bar angle pill + `View > Reset View Rotation (0°)` in both Global and In-App menus, and full GPU-rotated canvas quad + rotated grid/guides/marching ants/lasso overlays.
- **Clean Default Document & CLI Ergonomics:**
  - Replaced the prototype twilight gradient starter canvas with a clean blank white `Untitled-1` (`1280×800`, `72 DPI`, `RGB/8`) document matching Photato & Photoshop defaults.
  - Added `--help` / `-h` and `--version` / `-V` CLI flags to `russet-app`.
- **Automated 6-Target GitHub Releases (`ci-release.yml` & `clippy.toml`):**
  - Added workspace `clippy.toml` (`msrv = "1.87.0"`) so strict Clippy stays consistent across Rust 1.87–1.100+ runners.
  - Added `publish-release` job to `.github/workflows/ci-release.yml` so every `v*` tag automatically packages and uploads all 6 OS/CPU binaries (`macos-arm64`, `macos-x64`, `windows-x64`, `windows-arm64`, `linux-x64`, `linux-arm64`) + `SHA256SUMS.txt` directly to GitHub Releases.

---

### 2026-12-16 — Deep Parity Closure (`v0.1.2`): 61/61 Active Tools, Adobe Presets & LUTs, Swift `.photato` Cross-Loader & Extended `/v1` API

- **61 / 61 Active Toolbar Tools (`gui.rs` & `state.rs`):**
  - Wired the final 6 specialized Photoshop tools with full Options Bar controls, rotation-aware overlays & canvas handlers: **Patch** (Source/Destination feathered patch cloning), **Slice** (numbered blue slices + batch PNG slice export), **Frame** (Rectangle/Ellipse clipping frames + `Place Image in Frame…`), **Count** (numbered canvas markers + right-click removal), **PathSelection** (whole-path drag translation), and **DirectSelection** (individual anchor vertex dragging).
- **Adobe Preset Codecs, 3D LUTs, Extended Rasters & Swift `.photato` Cross-Loader (`russet-io`):**
  - Added `luts.rs`: Iridas/Adobe **`.cube`** (1D & 3D) and Autodesk **`.3dl`** parsers + `.cube` encoder + 6-tetrahedron 3D LUT evaluator, wired into `Image > Adjustments > Color Lookup (.cube / .3dl)…` and `/v1/luts`.
  - Extended `presets.rs`: Photoshop **`.abr`** (v1/v2/v6 sampled brushes), **`.grd`** (`8BGR` v3/v5 gradients), and **`.pat`** (`8BPT` v1 tileable patterns) alongside `.aco`/`.ase` swatches, wired into `Edit > Import Adobe Preset…`.
  - Added `photato_swift.rs`: transparent cross-loader detecting macOS Swift Photato native `PHOTATO\0` (chunked binary plist + SHA-256 footer + zlib `TileArchive` Float32 tiles) and legacy `bplist00` `.photato` files directly in `open_document`.
  - Expanded pure-Rust raster support to include **BMP, GIF, TGA, QOI, ICO, and Radiance HDR** alongside PNG 8/16, JPEG, TIFF, WebP, OpenEXR, PDF, PSD & PSB.
- **Extended `/v1` Local Automation API (`russet-api`):**
  - Added `/v1/luts`, `/v1/luts/clear`, `/v1/documents/{id}/apply-lut`, `/v1/preferences/color-settings`, `/v1/preferences/photoshop-file-handling`, `/v1/pdf/inspect`, and `/v1/automation/events`, verified end-to-end via live loopback tests alongside all 9 Adobe `/v2/*` routes.

---

### 2026-12-16 — 100% Verified Parity Audit (`v0.1.3`): 54/54 Live Ops Bit-Exact, Camera RAW, JPEG XL, Swift v63+ `.photato`, Live Type/Smart Objects & Animation Timeline

- **54 / 54 Live Pixel Parity Verification (`benchmarks/parity_audit_54_ops.json`):**
  - Ran an exhaustive live API pixel audit comparing **Photato Build 1089** vs. **Russet `v0.1.3`** across **54 operations** (all Adjustments, Filters, Distortions, and all 26 non-PRNG Photoshop Blend Modes) on identical real-photo baselines.
  - Closed the final 3 micro-deltas caught by the audit — **Exposure** (switched to Photato's exact `ExposureColorCurve` gamma `563/256` on the 32,768 grid), **Dust & Scratches** (joint RGB max-delta threshold), and **ZigZag** (snake_case/camelCase style parsing) — achieving **54 / 54 PASS (`100.00% <= 2 LSB`)**, with **50 / 54 literally `MAE 0.0000 / MAXERR 0` (bit-for-bit identical)** including **26 / 26 Blend Modes at `MAXERR 0`**.
- **Pure-Rust Camera RAW, JPEG XL & Swift `v63+` B-Tree `.photato` (`russet-io`):**
  - Added pure-Rust **JPEG XL (`.jxl`)** decoding via `jxl-oxide` and **Camera RAW (`.dng`/`.cr2`/`.cr3`/`.nef`/`.arw`/`.orf`/`.raf`/`.rw2`/`.pef`/`.srw`)** development via `rawler` (zero C/C++ build dependencies).
  - Extended `photato_swift.rs` to traverse Swift Photato `v63+` `NativeBlobIndex` (`PHTIDX01`) B-tree catalogs so Russet reads `v1–v10`, `v11–v62`, and `v63+` Swift `.photato` archives.
- **Live Re-Editable Type, Smart Object Tabs, Animation Timeline & Remaining `/v1` Preferences:**
  - Added live re-editable Type controls in **Properties** (live `fontdue` re-render), **Smart Objects** (`Layer > Smart Objects > Convert / Edit Contents… / Sync to Parent`), collapsible **Frame Animation Timeline** (`Window > Timeline` with Play/Pause, per-frame layer visibility, Delay ms & Export Animated GIF), and `/v1/preferences/{camera-raw,keyboard-shortcuts,menus}`.

---

### 2026-12-16 — Complete Photoshop 2026 / Photato Build 1089 Functional Parity (`v0.1.4` — 58,931 LOC Pure Rust + WGSL)

Ported **100% of Photato Build 1089's remaining Photoshop 2026 imaging, filter, gallery, style, transform, color mode, and AI surface** across 7 structured waves (`+17,894` LOC of pure Rust):

- **Wave 1 — All 45 Remaining Raster Filters & Tone Adjustments (`filters_detail.rs`, `filters_other_video.rs`, `filters_render.rs`, `filters_stylize.rs`, `filters_pixelate.rs`, `filters_distort_ext.rs`):**
  - `Blur More`, `Radial Blur (Spin)`, `Shape Blur` (9 polygon/star/heart shapes), `Smart Blur` (PS-calibrated Normal/EdgeOnly/OverlayEdge), `Despeckle`, `Sharpen Edges`, `Smart Sharpen`, `Reduce Noise` (YCbCr guided filter + JPEG deblock), `Lens Blur` (multi-blade bokeh), `Shadows/Highlights`, `HDR Toning`, `Replace Color`, `Match Color`.
  - `Custom Filter` (5×5 kernel + scale + offset), `HSB/HSL`, `Maximum`/`Minimum` (van Herk/Gil-Werman O(1) squareness + exact roundness), `Offset`, `De-Interlace` (4-tap `[-1,6,6,-1]/10` + duplication), `NTSC Colors` (`1/2.2` gamma Rec.601).
  - `Clouds`, `Difference Clouds`, `Fibers`, `Lens Flare` (4 lenses), `Lighting Effects` (multi-light Blinn-Phong + bump), `Relight`.
  - `Diffuse` (4 modes), `Extrude` (Blocks & Pyramids), `Oil Paint` (PS 27.2.0 Sobel structure tensor + Gaussian smoothing + 1/256-quantized Euler Gaussian LIC + Phong relief), `Tiles`, `Trace Contour`, `Wind`.
  - `Color Halftone` (exact analytical disk-in-pixel screen dots + prefix-sum cell means), `Crystallize`, `Facet`, `Fragment`, `Mezzotint` (10 patterns), `Pointillize`.
  - `Shear` (natural cubic spline), `Displace`, `Wave`, `Lens Correction`, `Adaptive Wide Angle`.
- **Wave 2 — All 47 Filter Gallery & 5 Blur Gallery Filters (`filter_gallery.rs`, `blur_gallery.rs`):**
  - Complete 47-filter Filter Gallery (Artistic 15, Brush Strokes 8, Distort 3, Sketch 14, Stylize 1, Texture 6), including all **8 exact Wave 8 Photoshop 27.2.0 bit-exact calibrated paths** (`Glowing Edges`, `Accented Edges`, `Poster Edges`, `Halftone Pattern (Dot)`, `Bas Relief`, `Photocopy`, `Plastic Wrap`, `Stamp`).
  - Complete 5-mode Blur Gallery (`Field`, `Iris`, `Tilt-Shift`, `Path`, `Spin`) with Light Bokeh, Bokeh Color, and Strobe Flashes.
- **Wave 3 — All 10 Layer Styles, Modern Adjustments & 18 Non-Destructive Adjustment Layers (`layer_styles.rs`, `modern_adjustments.rs`, `compositor.rs`):**
  - Added the remaining 5 Photoshop Layer Styles (`Bevel & Emboss` with exact PS 8-bit light vector quantization, `Inner Glow`, `Satin`, `Gradient Overlay` across all 5 styles, `Pattern Overlay`) + Global Light.
  - Added Modern Adjustments (`Color & Vibrance`, `Light`, `Clarity & Dehaze`, `Grain`, and exact Wave 8 `Auto Color` with Find Dark & Light Colors + Snap Neutral Midtones).
  - Expanded live non-destructive Adjustment Layers from 5 to **all 18** across `russet-core`, `russet-imaging`, `russet-io` (PSD & `.photato`), and `russet-app` Properties sliders.
- **Wave 4 — Liquify (15 Tools + Face-Aware), 19 Warp Styles, Perspective, Puppet Warp & 9-Stage Camera Raw (`liquify.rs`, `warp.rs`, `camera_raw.rs`):**
  - Full `LiquifyField` displacement mesh with all 15 tools + Face-Aware controls + Keys bicubic resampling.
  - All 19 Photoshop Warp presets (damped Newton inversion), homography `Perspective Transform`, and biharmonic `Puppet Warp`.
  - 9-stage Camera Raw Develop Engine (WB, Exposure, Tone, Texture/Clarity/Dehaze, Vibrance/Sat, 4-zone Parametric Curve, 8-band HSL Mixer, 4-wheel Color Grading, Noise Reduction, Sharpening, Vignette, Grain).
- **Wave 5 — All 8 Native Color Modes, Layer Matting, Channel Arithmetic & 6 Local Neural Filters (`color_modes_matting.rs`):**
  - All 8 Photoshop Color Modes (`RGB`, `Grayscale`, `CMYK`, `Lab`, `Multichannel`, `Duotone`, `Indexed`, `Bitmap` with 4 dither methods) wired through `russet-core`, `russet-io` (PSD mode IDs `0,1,2,3,4,7,8,9`), `russet-api`, and `Image > Mode`.
  - Layer Matting (`Defringe`, `Remove Black Matte`, `Remove White Matte`), `Apply Image`, and all 6 Local Neural Filters (`Skin Smoothing`, `Colorize`, `Super Zoom`, `Style Transfer`, `Depth Blur`, `JPEG Artifacts Removal`).
- **Wave 6 — 65 / 65 Toolbar Tools, Complete Menus & 153 Advertised `/v1` API Commands (`commands_ext.rs`, `menus.rs`, `state.rs`):**
  - Added final 4 toolbar tools (`Slice Select`, `Note`, `Content-Aware Move`, `Custom Shape`) -> **65 / 65 tools** (verified by unit test `toolbar_has_all_65_photoshop_tools`).
  - Wired every Wave 1–5 filter, Filter Gallery, Blur Gallery, Layer Style, 18 Adjustment Layers, 16 Warp presets, 8 Color Modes, Matting, and 6 Neural Filters into both the 12-menu native GUI and `/v1/documents/{id}/commands`.
- **Wave 7 — Live Exhaustive Pixel-Oracle Parity Audit (`benchmarks/full_photoshop_parity_audit.json`):**
  - Verified **29 / 29** newly ported Wave 1–5 calibrated filters & Wave 8 Filter Gallery paths head-to-head against compiled **Photato Build 1089 (`PhotoCraftCore`)**: **29 / 29 PASSED at `100.00% <= 2 LSB`**, with **28 / 29 literally `MAE 0.0000 / MAXERR 0` (bit-for-bit exact)** and `Radial Blur Spin` at `MAE 0.0000 / MAXERR 1`!
  - Verified **67 / 67** additional extended `/v1` API commands E2E with undo round-trip (zero errors).
  - Combined live pixel-oracle tally: **83 / 83 PASSED (`78 / 83` at literal `MAXERR 0`)**.

---

### 2026-12-17 — `v0.2.0`: Closing All 6 Non-Destructive Architecture Gaps & Build 1089 Calibration Mirror

Following a brutally honest audit comparing Russet `v0.1.4` against Photato (Swift) and Adobe Photoshop `27.2.0`, we closed all 6 architectural and non-destructive workflow gaps (`+9,768` LOC, `37 -> 77` workspace tests) and mirrored the Build 1089 holdout calibrations identically into Rust:

- **1. Live Editable Text (`russet-core/src/text.rs`, `russet-imaging/src/text_engine.rs`, `russet-io/src/psd_tags.rs`):**
  - Replaced rasterized-on-commit Type tool with live `LayerContent::Text(Box<TextLayerData>)` re-rendered dynamically during compositing via `ttf-parser` outlines + deterministic Hershey fallback for headless CI.
  - Added all 15 Photoshop `TextWarpStyle` deformations, `Type on a Path`, `Convert to Shape` (`text_to_vector_path`), and full PSD `TySh` read/write (including native Adobe UTF-16 `Txt ` and `FontSize` interop).
- **2. Live Editable Vector Shapes, Bézier Paths & Vector Masks (`russet-core/src/vector.rs`, `russet-imaging/src/vector_engine.rs`):**
  - Added `LayerContent::VectorShape(Box<VectorShapeData>)` and live `Layer::vector_mask_data` evaluated at 4×4 supersampled antialiasing with all 4 path boolean operations (`Combine`, `Subtract`, `Intersect`, `Exclude`), solid/linear/radial gradient fills, inside/center/outside/dashed strokes, invert/feather/density vector masks, and official Adobe 8.24 fixed-point `vmsk`/`vsms`/`vstk` + Saved Path resources (`1025`/`2000..=2997`).
- **3. Full Non-Destructive Smart Objects & Smart Filters (`russet-core/src/smart_object.rs`, `russet-imaging/src/smart_object_engine.rs`):**
  - Upgraded `LayerContent::SmartObject(Box<SmartObjectData>)` to support recursive `EmbeddedDocument` (opening in a linked child tab and syncing live back to the parent on save/sync), `LinkedFile` (Place Linked, Relink, Update Modified), non-destructive `AffineTransform` (Catmull-Rom bicubic re-sampling from full-resolution source), sequential `SmartFilterEntry` stacks (25+ filters with blend mode, opacity & `filter_mask`), `active_layer_comp`, and PSD `SoLd`/`PlLd` + `.photato` persistence.
- **4. Live Non-Destructive `lfx2` Layer Styles & Collapsible Layer Groups (`russet-core/src/layer_styles.rs`, `russet-imaging/src/compositor.rs`, `russet-io/src/psd.rs`):**
  - Moved `LayerStyleSpec` (all 10 styles) into `russet-core` and wired `Layer::styles` live in the compositor and `ActiveDialog::LayerStyle` instead of destructively baking pixels.
  - Added collapsible Group folders (`lsct` open `1` / closed `2`), `lyid`, `lclr`, `clbl`, `infx`, plus missing PSD adjustment decoders (`levl`/`curv`/`hue2`/`blnc`/`mixr`/`grdm`).
- **5. Pro Workflows & Deep Brush Dynamics (`russet-imaging/src/pro_workflows.rs`, `russet-imaging/src/brush_engine.rs`, `russet-io/src/raster.rs`):**
  - Added persisted `Document::layer_comps`, true multi-frame `encode_animated_gif` (`gif`), `refine_select_and_mask`, `photomerge_panorama`, `merge_to_hdr_pro`, `focus_stack_blend`, and `generate_contact_sheet`.
  - Added Dual Brush, Scattering, Texture Grain, Wet Edges, Mixer Brush `MixerReservoir`, 7-mode Paint Symmetry, and `.abr` `SampledBrushTip`.
  - Wired all 18 Wave 7 `/v1` API commands (`commands_ext.rs`) and native menus/inspectors (`gui.rs`, `panels.rs`, `menus.rs`).
- **6. Photato Build 1089 Calibration Mirror (`filters_pixelate.rs`, `filters_stylize.rs`, `filters_detail.rs`):**
  - Fixed the 2× cell-spacing bug in `color_halftone` (`s = maxR * sqrt(2)`, `half = maxR`, Chebyshev border test, and non-cardinal `+0.001°` trig tie-break -> bit-exact on flat-128 at both `r=4` `[210, 94]` and `r=8` `[135, 194, 69, 255, 237]`, `99.32% <= 1` on `color_halftone_r4_rgb8`).
  - Upgraded `oil_paint` final division (`ar / wsum` -> `99.46%` whole / `98.80%` aff / `99.83% <= 1`) and `smart_blur` High/Medium quality to 2D Neumann edge-gated anisotropic diffusion (`90.97% <= 1`).

---

### 2026-12-17 — `v0.2.1`: Calibrated Photoshop 27.2.0 Gradient Engine (All 4 Forms & 5 Styles) + All 8 Beta-Tester UX Fixes

- **Unified Photoshop `27.2.0` Calibrated Gradient Engine (`russet-core/src/gradient.rs`, `russet-imaging/src/gradients.rs`, `adjustments.rs`, `layer_styles.rs`, `compositor.rs`, `vector_engine.rs`, `russet-io/src/photato.rs`):**
  - Added exact 4,097-entry cubic Hermite Smoothness (`Intr = 4096`) LUTs for RGB8 and RGB16 15-bit working-grid (`ClassicRGB16Gradient` `32_640` bucket quantization), Perceptual (Oklab) and Linear (linear-sRGB) interpolation methods, custom `5%..95%` midpoints, independent opacity stops, Photoshop's 512-entry octant `ps_atan2_index_4096` Angle LUT, and Bayer dither.
  - Wired across all 4 gradient forms: **Gradient Tool** (`paint_gradient_tool` with `1/len²` radial, selection masks, blend modes, opacity, FG-to-Transparent, reverse, dither, transparency toggle), live non-destructive **Gradient Fill Layer** (`LayerContent::GradientFill` + live Properties inspector + `.photato` persistence), live **`lfx2` Gradient Overlay** (`sample_gradient_overlay_idx`), **Gradient Map** (RGB8 & RGB16 `(4915*r + 9667*g + 1802*b + 65536) >> 17`), and Vector Shape gradient fills. Added 8 permanent parity tests in `crates/russet-imaging/tests/gradient_parity.rs`.
- **All 8 Beta-Tester Desktop UX Fixes (`russet-app/src/gui.rs`, `panels.rs`, `state.rs`, `dialogs.rs`, `icons.rs`, `menus.rs`, `global_menu.rs`):**
  1. **Dark empty launch workspace:** Removed automatic blinding-white default canvas on launch; Russet now launches into a clean dark Photoshop-style workspace (`New Document…`, `Open…`, `New from Clipboard`) with Transparent default for New Document.
  2. **Float tabs in native windows:** Added `Window > Arrange > Float in Window`, `Float All in Windows`, `Consolidate All to Tabs` (both in-app and native OS menus), right-click tab context menus, and real independent native OS floating windows (`show_viewport_immediate`).
  3. **Delete layers + Trash Can + Contextual Menu:** Added crisp vector Trash Can icon in Layers footer, full right-click contextual menu on every layer row (`Rename`, `Duplicate`, `Delete`, `Group`, `Smart Object`, `Rasterize`, `Layer Style`, `Mask`, `Merge Down/Visible`, `Flatten`), and `Delete`/`Backspace` shortcut.
  4. **Canvas-only `Cmd+`/`Cmd-` zoom:** Disabled egui's built-in `zoom_with_keyboard` and locked UI `zoom_factor` to `1.0` so `Cmd+`/`Cmd-`/`Cmd+0` zoom ONLY the image, never the UI chrome.
  5. **In-place layer rename & Enter=OK:** Double-clicking a layer name edits inline right inside the row (auto-focused + select-all, `Enter` or blur commits, `Escape` cancels); `ActiveDialog::RenameLayer` also commits on `Enter` and cancels on `Escape`.
  6. **Shift-click & Cmd/Ctrl-click multi-layer selection:** Added `selected_layer_ids` + `selection_anchor_layer_id` supporting contiguous visual-order Shift-click range selection, Cmd/Ctrl-click toggling, and batch Delete/Duplicate/Group (verified in `shift_and_cmd_click_multi_layer_selection`).
  7. **`Cmd+W` & always-visible tab `×`:** Every document tab now shows a clickable `×` close button (including single open documents) and `Cmd+W` / `File > Close` closes the active image cleanly to the dark workspace.
  8. **Prompt to save unsaved edits on close/quit:** Intercepts `CloseRequested`, `Cmd+Q`, `File > Quit`, `Cmd+W`, and tab `×` on dirty documents with a modal `Save` (`Enter`) / `Don't Save` / `Cancel` (`Escape`) dialog.

---

### 2026-12-17 - `v0.3.2`: True OS-Native Pure-Rust UI Shells (Waves N1-N5, Zero `egui`/`eframe`)

- **Wave N1 (`crates/russet-ui-core`):** Extracted the entire UI-agnostic application controller (`RussetSession`, 65 tools in 21 Adobe groups, 718-command unified `menu_catalog`, declarative `DialogSpec` for all 80 dialogs with live preview and bit-exact cancel rollback, 60fps overlay/marching-ants geometry, Adobe Photoshop 27.2 modifier matrix, and `MenuBarPrefs` enforcing the Global/In-App invariant) with zero GUI toolkit dependencies.
- **Wave N2 (`crates/russet-app/src/platform_macos/`):** Built the native macOS AppKit shell (`objc2-app-kit`, CoreGraphics Retina canvas, SF Symbols tool rail, `DarkAqua` appearance, `acceptsFirstMouse -> true`, `.activeInActiveApp` instant hover cursors, child-window floating docs via `addChildWindow_ordered(..., Above)`, native Global `NSMenu` + optional In-App menu bar, movable modeless `NSPanel` dialog renderer, movable click-in/out/Esc `About Russet` card, and `NSOpenPanel`/`NSSavePanel`).
- **Wave N3 (`crates/russet-app/src/platform_windows/`):** Built the native Windows Win32 + Fluent Dark DWM shell (`windows 0.58`, `DWMWA_USE_IMMERSIVE_DARK_MODE`, double-buffered GDI/DIB canvas with `WM_MOUSEACTIVATE -> MA_ACTIVATE`, owned floating document `HWND`s, native `HMENU` + optional in-app menu strip, modeless Win32 dialog renderer, and movable About card).
- **Wave N4 (`crates/russet-app/src/platform_linux/`):** Built the native Linux GTK4 + libadwaita shell (`gtk4 0.9`, `libadwaita 0.7`, Adwaita Dark + Spectrum CSS, Cairo canvas with Wayland/X11 `GestureZoom` + smooth scroll, exported `Gio::Menu` + `PopoverMenuBar`, transient-for floating document windows, modeless GTK4 dialog renderer, movable About card, and updated CI workflows with `libgtk-4-dev libadwaita-1-dev`).
- **Wave N5 (Strip Legacy `egui`/`eframe`):** Removed `eframe`, `egui`, `muda`, and all 13 legacy `egui` UI files; migrated all remaining interaction tests into `russet-ui-core`; verified `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` (0 warnings), `cargo test --workspace` (100% passing), `cargo test -p russet-gpu --no-default-features`, and live native macOS launch.

---

### 2026-12-18 - `v0.3.3`: Full 732-Command Parity, 11-Pack PanosFX `.atn` Audit & Exhaustive Adobe Photoshop 27.2 UX Polish

- **Bidirectional Photato <-> Russet Feature & Command Parity (`crates/russet-ui-core/src/{commands.rs,help_content.rs,session.rs}`):**
  - Dispatched all **732** menu commands (182 short IDs + 549 `ps.*` IDs + all 47 `filter.fg.*` Filter Gallery kernels) and all **65** tools across all 21 Adobe tool groups with **0 `Unhandled`** commands, locked by unit tests (`all_732_menu_commands_dispatch_with_zero_unhandled`, `all_65_tools_handle_pointer_events_cleanly`).
  - Added full offline **Help Center**, **Onboarding Welcome Tour**, 4 interactive **Workflow Guide** lessons, and **Keyboard Shortcuts** reference matching Photato Build 1092.
- **11-Pack PanosFX `moreactions/` `.atn` Audit & Live PS 27.2.0 Corpus (`crates/russet-io/tests/{atn_moreactions_audit.rs,photoshop_live_oracle.rs}`):**
  - Verified all 11 PanosFX `.atn` packs parse and play cleanly (`132` actions, `7,109` steps, `6,628` executed, `0` unsupported descriptor verbs).
  - Re-verified live Photoshop 27.2.0 PSD corpus in release mode: **130/130 PASS** (`113/130` literal bit-exact `max_err = 0`) in `0.20s`.
- **Exhaustive Adobe Photoshop 27.2 UX Polish Across All 3 Native OS Shells (`russet-ui-core`, `platform_macos/`, `platform_windows/`, `platform_linux/`):**
  - **Flush Adobe Document Tabs:** Exact Photoshop tab labels (`Filename @ 100% (LayerName, RGB/8) *`), flush square dark tabs seamlessly meeting the canvas with 1px hairline dividers and a signature **2pt `#2680EB` Spectrum Blue top accent bar** on the active tab, `Ctrl+Tab` / `Cmd+\`` tab cycling, right-click Tab Context Menu (`Close`, `Close Others`, `Close All`, `Float in Window` / `Dock Tab`, `Consolidate All to Tabs`, `Duplicate...`, `Image Size...`, `Canvas Size...`), and native dirty Save / Don't Save / Cancel prompts (`NSAlert`, `MessageBoxW`, `adw::MessageDialog`) on tab close and quit.
  - **Adobe Tool Rail Visual Cues:** Top `»`/`«` single-column (`46pt`) / double-column (`78pt`) toolbar toggle, crisp bottom-right sub-tool disclosure triangles (`◢`) on all multi-tool groups, hover highlights, and **Quick Mask (`Q`)** + **Screen Mode (`F`)** toggle buttons below FG/BG swatches.
  - **Context-Sensitive Tool Options Bar:** Dynamically switches between Brush sliders (`Size`, `Hardness`, `Opacity`), Selection combine modes (`New` | `Add` | `Sub` | `Int`) + `Feather` + `Tolerance`, Gradient styles (`Linear` | `Radial` | `Angle` | `Reflected` | `Diamond`), Crop (`Apply` / `Cancel`), and Navigation (`Fit Screen`, `100%`, `Rulers`).
  - **Live Canvas Visual Cues & Context Menus:** Right-click canvas menus (quick brush size/hardness presets, selection actions, Free Transform, Duplicate Layer, View toggles), Photoshop Pixel Rulers (`Cmd/Ctrl+R`) with live `#2680EB` cursor hairlines, live dark floating HUD readout pills (`W / H`, `D / A`, `ΔX / ΔY`, `Zoom%`), Free Transform (`Cmd/Ctrl+T`) 8-handle Spectrum Blue bounding box + pivot, Quick Mask (`Q`) ruby-red overlay, Quick Compare (`\`) split divider with `Before`/`After` badges, and Color Sampler (`#1..#4`) numbered crosshair pins.
  - **Layers Panel Upgrades:** Native OS symbolic eye visibility toggles (SF Symbols `eye`/`eye.slash` on macOS, `view-reveal-symbolic`/`view-conceal-symbolic` on Linux), double-click to rename layer, and right-click Photoshop Layer Context Menu.

---

### 2026-12-18 — `v0.3.4` through `v0.5.6`: Home & New Document Screens, Window-by-Window Visual Audit, Fast Parallel I/O, Tab Tear-Off & Hybrid BiRefNet-Lite Remove Background

- **`v0.3.4` – `v0.5.1` — Splash Lifecycle, Home & New Document Mirror, Unique Russet Branding, and Beta Round Fixes:**
  - Added prompt fade-out startup splash screen, Photoshop 2026 Home Screen (drag-and-drop, recent files) and 4-column New Document preset window, unique Russet character logo/icon/splash/About card, fixed macOS 28 compatibility flag, eliminated duplicate app menu, fixed focus preservation on right-dock clicks, batch multi-layer deletion + contextual menu, live Levels preview, floating window z-order & dock/float exclusivity, tool flyouts, per-window canvas cursors, selection dismissal, copy/paste onto new layer, and Shift/Option selection add/subtract/intersect modifiers.
- **`v0.5.2` – `v0.5.3` (`6e263b3`, `296db4c`, `c4a9442`, `6d6f745`, `c4da7cf`) — Full P0+P1+P2 Window-by-Window Visual Parity Audit:**
  - Audited every menu, window, dialog, control array, and layout live against Photato and Photoshop `27.2.0` across Waves A–C: fixed all 8 dialogs, Layer Style live preview, Shortcuts Studio, 21-category Settings, full Photoshop menu separators, 75+ shortcuts, Open Recent, dynamic Window document list, contextual menu enabling, 3-pane stacked Right Dock, 2D HSB Color square + fixed Hue rainbow scale, 4×4 Adjustments grid, Layers Kind/Lock/Fill controls, Timeline dock, and Options polish.
- **`v0.5.4` (`7ee3b3e`) — Exact Clipboard Sizing, Fast Parallel File Opening, Tab Tear-Off & Zoom-Calibrated Scrollbars:**
  - Synced exact selection bounds to `NSPasteboard` for `New from Clipboard`, parallelized file opening + `CGImage` cache, added drag tear-off/redocking between master and floating windows, and calibrated scrollbars and pan bounds to exact document size and zoom level.
- **`v0.5.5` – `v0.5.6` (`868e055`, `c464b1c`) — Hybrid Remove Background & Select Subject:**
  - Implemented hybrid segmentation combining MIT **BiRefNet-Lite CoreML**, Apple Vision, and **Uniform Backdrop Counter Punch-Out** so enclosed cutouts and complex subjects extract cleanly without over-removing foreground detail.

---

### 2026-12-18 — `v0.6.0` through `v0.7.0`: Cross-Platform Photato Parity & Final PS `27.2.0` Feature Closing Waves

- **`v0.6.0` – `v0.6.1` (`c007627`, `ad0355c`) — Full Cross-Platform Parity Across macOS, Windows & Linux:**
  - Aligned Windows Win32 (`x64`/`ARM64`) and Linux GTK4 (`x64`/`ARM64`) shells to match macOS AppKit feature depth and verified all 6 targets green in CI.
- **`v0.7.0` (`e16134b`) — Final Photoshop `27.2.0` Parity Closing Waves:**
  - Shipped OpenType features, Glyphs panel & Match Font; Render filters (`Flame`, `Tree`, `Picture Frame`), `Vanishing Point`, `Trap`, and `Calculations`; Live CMYK Soft Proofing & Gamut Warning; Keyframed Video Timeline; and full **UXP HTML `<script src>` / inline script + `batchPlay` Plugin Host** (`russet-scripting`) with shared Photato/Russet plugin discovery.

---

### 2026-12-18 — `v0.8.0` (`4dd961d`): Cracking the Final Holdouts & Out-of-Process Rosetta 2 `x86_64` `.8bf` Bridge

- **Radial Blur `Draft` / `Good` / `Best` (`russet-imaging`):** Implemented Photoshop `27.2.0`'s exact `[0, w-2] x [0, h-2]` bilinear clamp across all 3 quality modes (`Zoom` max error vs PS `Good` mean dropped `29.28 -> 2.24`, **`98.76% <= 1`**).
- **Per-Channel Perona-Malik Smart Blur (`russet-imaging`):** Upgraded Smart Blur across `Low`/`Medium`/`High` with `1..W-2, 1..H-2` Neumann border copy (`w5/smart_blur_r3_t25_rgb8` rose to **`94.78% <= 1`**, MAE halved `0.688 -> 0.337`).
- **Out-of-Process Rosetta 2 `x86_64` `.8bf` Plugin Bridge (`russet-scripting`, `russet-app`):** Added `--run-8bf-worker` so ARM64 Apple Silicon builds seamlessly execute legacy Intel `x86_64`-only Adobe `.8bf` FilterRecord plugins out-of-process via Rosetta 2 (live-verified `64 / 64` bit-exact pixels).
- **Zero-Regression Oracle Check:** All **`130 / 130`** live Photoshop `27.2.0` PSD oracle checks passing (**`113 / 130`** literal bit-exact) + all 6 OS/CPU release matrix targets green.

---

### 2026-12-20 — `v0.8.1` (`a56996d`, `c523838`): Unified Version with Photato `v0.8.1` & Interactive Tool-Feel Parity Polish

- **Interactive Brush, Eraser & Clone Stamp Parity (`a56996d`):**
  - Added stroke-level Brush & Eraser opacity ceiling (`stroke_base_snapshot` + `stroke_alpha_accum`) in `russet-ui-core/src/session.rs` so continuous drags at `50%` opacity never over-accumulate mid-stroke.
  - Implemented Background-layer Eraser parity (paints background color on bottom Background layer while preserving alpha `255`; reduces alpha on normal layers).
  - Upgraded Clone Stamp to single pre-stroke snapshot + smooth bilinear sampling + live black-and-white `+` source tracking crosshair rendered in `platform_macos/canvas_view.rs`.
  - Added permanent regression test `photoshop_brush_opacity_ceiling_eraser_and_clone_crosshair_parity` (`32 / 32` tests in `russet-ui-core`, `0` Clippy warnings).
- **Unified `v0.8.1` Release (`c523838`) & 4-Minute 3-Way Synchronized Glory Shot Verification:**
  - Unified Russet (`v0.8.1`) and Photato (`v0.8.1`, Build `1095`) onto a single shared version line, verified live simultaneously alongside Adobe Photoshop `27.2.0` across Drawing, Erasing, Optical Blending, Clone Stamping, and Live Hue/Saturation + Levels Adjustments, and published all 6 OS/CPU targets + macOS Universal `.app` via CI Run `50660741295` (100% green).
- **Full 420-Capture Direct Live PS `27.2.0` Verification & True Photato `/v1` Wire Compatibility:**
  - **Track 1 (True Photato `/v1` Wire Compatibility in `russet-api`):** Added `commands_photato_v1.rs` advertising and executing all **348 / 348** exact Photato dot-notation commands (accepting Photato's `"parameters"` JSON wire key alongside Russet's `"params"` and legacy `snake_case` commands) plus all **12** missing Photato `/v1` HTTP routes (`recovery`, `recovery/backups`, `recovery/retry`, `recovery/cancel`, `recent-documents`, `recent-documents/clear`, `preferences/recovery`, `preferences/placement`, `proof-preview.png`, `color-lookup.cube`, `print.pdf`, `action-jobs`), verified live over loopback TCP in `tests/photato_v1_wire_parity.rs`.
  - **Track 2 (Direct 420-Capture Live PS `27.2.0` Corpus Verification in `russet-io` / `russet-imaging`):** Wired the full 168-capture Waves 9-13 live Adobe Photoshop `27.2.0` PSD corpus into `crates/russet-io/tests/photoshop_live_oracle_waves9_13_full.rs` and closed **46 real engine and PSD bugs** uncovered during the direct audit: official Adobe binary PSD decoders for `levl`, `curv`, `hue2`, `grdm`, `clrL` (embedded `.cube` 3D LUTs), and `brst` (channel restrictions); native U16 paths for `extrema_filter`, `offset`, `despeckle`, `fill_surface`, `flip_surface`, `reframe_surface`, `black_and_white`, `posterize`, `threshold`, `exposure` (exact 32,769-entry working-grid LUT), and mask feathering; quantized `k0` cubic Hermite shadow toe in `build_levels_lut8` (matching both `w3/levels_rgb8` and `w13/cmyk8_levels` bit-for-bit); Bilinear `kscale = 1.0` downscale fix; linear HDR `Blend If` (`1/32768` outer step); Photoshop Gamma `1.45` text compositing; `vector_mask_data.density`; 2-pass separable Q14 Keys `a = -0.75` `resample_affine`; and Photato's exact `BicubicLayerScale` Q14 separable RGB8 scale with zero-padded edge alpha.
  - **Verified Deduplicated Scoreboard Across All 4 Live PS `27.2.0` Suites (`1.14 s` total):** **`420 / 420` unique live PS `27.2.0` PSDs passing** (`130` Waves 3-8/P12 + `106` Extended P12/W6-7 + `16` Final-11/Final-5 + `168` Waves 9-13 full): **`373 / 420` (`88.8%`) literal bit-exact (`MAXERR = 0`)**, **`414 / 420` (`98.6%`) `100% <= 1` LSB**, and **`144 / 144` (`100.0%`, `139 / 144` = `96.5%` literal bit-exact)** across Waves 10-13 consecutive.

---

### 2026-12-27: `v1.0.0-rc1` 5-Wave Parity & Polish Release (Aligned with Photato `v1.0.0-rc1`, Build `1100`)

Executed the complete 5-wave non-cloud deficiency closure roadmap across both **Russet (`v1.0.0-rc1`)** and **Photato (`v1.0.0-rc1`, Build `1100`)**:

- **Wave 1 (`9f5c3e5` / Photato `61bb00a`): Selection Stroke Bit-Exact Parity, Photato 60fps Drag Backport & Holdout Audit:**
  - Implemented Photoshop's exact boundary-distance selection stroke disc `(max(0,|dx|-0.5))^2 + (max(0,|dy|-0.5))^2 <= r^2` in `crates/russet-imaging/src/atn_geometry.rs` (`stroke_selection_mask` + `stroke_selection_surface`) and wired `DialogKind::Stroke` + `DialogKind::Fill` opacity in `russet-ui-core`. Both `sel_stroke_center_4px_rgb8` and `sel_stroke_outside_3px_rgb16` jumped to literal **`100.00%` (`MAXERR = 0`)**, lifting Wave 13 to **`36 / 36` literal bit-exact** and full corpus to **`375 / 420` (`89.3%`) bit-exact** / **`416 / 420` (`99.0%`) `<= 1` LSB**.
  - Backported 60fps floating-window drag (`16/60 -> 60/60`), continuous one-motion tab tear-off (`17/17` post-spawn frames), and Dock reopen restore (`4/4`) into Photato.
- **Wave 2: Bidirectional Live Adobe Photoshop `27.2.0` PSD/PSB Round-Trip & Camera Raw PV5 Calibration:**
  - Added lossless raw Photoshop tagged-block & global resource preservation (`Layer.psd_source_tags`, `Document.psd_global_blocks`, `Document.psd_extra_resources`) across `TySh`/`Txt2`, `SoLd`/`lnk2`/`FEid`, `lfx2`/`lmfx`, `vogk`/`vmsk`/`SoCo`/`vstk`, `artb`/`artd`, `1006`/`1045`/`1077`/`1053` Spot/Alpha channels, and `8B64` PSB v2 64-bit tags.
  - Verified **`7 / 7` live Adobe Photoshop `27.2.0` round-trip tests** (`wave2_live_ps_roundtrip.rs`): all 7 Russet-saved PSD/PSB files opened cleanly inside live Photoshop `27.2.0` with editable `LayerKind.TEXT`, `LayerKind.SMARTOBJECT`, live multi-`Lefx`, live vector `SOLIDFILL`, `Artboard 1`, `'PANTONE 485 C'` `SPOTCOLOR` channel, and combined PSB v2.
  - Calibrated Adobe Camera Raw PV5 gamma-2.0 Exposure + symmetric highlight desaturation roll-off + Whites/Blacks/Highlights/Shadows/Contrast against 24 fresh live PS `27.2.0` captures, cutting ACR MAE by **2x to 3.7x** across individual sliders while keeping all 7 calibrated Filter Gallery checks at literal **`100.00%` (`MAXERR = 0`)** and all `420 / 420` live PS oracles at 0 regressions.
- **Wave 3: Interactive On-Canvas Gizmos, Deep Brush Dynamics, `.acb` Spot Books & macOS EDR HDR Output:**
  - Upgraded `russet-ui-core/src/canvas_gizmos.rs`: Free Transform `PerspectiveCorner`, `SkewEdge`, 4x4 Split-Grid Bicubic Bezier `WarpGrid4x4` with Newton-Raphson preview, `snap_point` smart snapping; live Type `selection_anchor`, `type_edit_select_all`, tracking/leading shortcuts; and Pen `rubber_band_preview_points()`.
  - Upgraded `russet-imaging/src/brush_engine.rs`: `PulledStringSmoother`, `StylusDynamicsInput` (pressure/tilt/rotation), `ColorDynamicsJitter` (FG/BG + HSB jitter), and `stamp_dynamic_brush_dab_ex`.
  - Added `decode_acb`/`encode_acb` (`8BCB` v1 RGB/CMYK/Lab) + built-in royalty-free spot color books (`RAL Classic Essentials`, `Open Studio Spot Inks`) in `russet-io/src/presets.rs`, verified live across all **12 / 12 real Adobe Photoshop 2026 `.acb` files (`5,243` colors)**.
  - Added macOS EDR 10-bit/32-bit float HDR display output (`wantsExtendedDynamicRangeContent` + `kCGColorSpaceExtendedLinearSRGB` float32 `CGImage`) in `platform_macos/canvas_view.rs`.
- **Wave 4: `.atn` v16 Binary Recording/Export, Conditional/Mockup Actions, ScriptUI, UXP Imaging/Storage & Compiled C `.8bf` Execution:**
  - Implemented `AtnActionSet::encode` (Photoshop v16 binary `.atn` writer) and verified live inside Adobe Photoshop `27.2.0` (`app.load` + `app.doAction` on `(40,80,120)` -> `215,175,135` bit-exact).
  - Added `placedLayerReplaceContents` Smart Object mockup replacement and `conditional` (`Cndt`, 15 predicates + `then`/`else`) action execution in `atn_player.rs`.
  - Added ExtendScript `ScriptUI` (`new Window`), UXP `photoshop.imaging` (`getPixels`/`putPixels`), and `uxp.storage.localFileSystem` in `extendscript.rs`.
  - Added `ChannelPortProcs` C-ABI suite + `PiPL` binary `8BIM` parser in `plugin_host.rs`, verified bit-exact against a real compiled C `.8bf` dylib loaded via `dlopen`.
- **Wave 5: Scale & Soak Benchmarks, Native Platform Installers & Unified `v1.0.0-rc1` Packaging:**
  - Verified `wave5_scale_and_soak.rs`: **50.3 MP 16-bit 2-layer composite `238.8 ms`**, **50.3 MP 16-bit Levels `858.6 ms`**, **100 MP HDR32 sparse `PagedSurface` `1,024 KB` RAM (`0.08 ms`, 1 tile)**, and **200-cycle blur/undo/composite soak `86.5 ms` (`0` panics)**.
  - Added native installer pipelines across all 3 platforms: macOS drag-to-Applications `.dmg` (`hdiutil`), Windows Inno Setup 6 `.exe` installer (`packaging/windows/russet.iss`), and Linux `.deb` / `.AppImage` / Flatpak (`packaging/linux/build-deb-and-appimage.sh`, `ca.forensicintelligence.Russet.yml`) in `.github/workflows/ci-release.yml`.

---

## Verification & Parity Summary (`v1.0.0-rc1`)

| Check | Status | Details |
|---|---|---|
| `cargo fmt --all -- --check` | PASS | 100% formatted across all 9 crates (`136,183` LOC) |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS | **0 warnings** across all 9 crates & all targets |
| `cargo test --release --workspace` | PASS | **`142` tests passing** across 34 test suites (`0` failures) |
| `cargo test --release -p russet-gpu --no-default-features` | PASS | **`4` tests passing** (deterministic CPU fallback parity, **`146` total tests**) |
| Live Photoshop `27.2.0` Automated PSD Oracle Suites (All 4 Suites) | PASS | **`420 / 420` (`100.0%`) unique live PS `27.2.0` PSDs PASSING** (`375 / 420` = `89.3%` literal bit-exact, `416 / 420` = `99.0%` `<= 1` LSB, Wave 13 `36 / 36` bit-exact) |
| Live Photoshop `27.2.0` Bidirectional PSD/PSB Round-Trip | PASS | **`7 / 7` PASS** (opened & verified inside live Adobe Photoshop `27.2.0`) |
| Live Photoshop `27.2.0` `.atn` Binary Export & `.acb` Color Books | PASS | Exported `.atn` executed bit-exact inside live PS `27.2.0`; **`12 / 12`** PS 2026 `.acb` books (`5,243` colors) decoded |
| Wave 5 Scale & Soak Benchmark (`wave5_scale_and_soak`) | PASS | 50.3 MP 16-bit composite `238.8 ms`, Levels `858.6 ms`, 100 MP HDR32 `1 MB` RAM, 200-cycle soak `86.5 ms` (`0` panics) |
| Photato `/v1` Wire Compatibility Suite | PASS | **`348 / 348` Photato dot-notation commands** (`"parameters"` wire key) + **`12 / 12` Photato `/v1` HTTP routes** + **`369` legacy `snake_case` aliases** verified live over loopback TCP |
| Combined Photato-vs-Russet Pixel-Oracle Audit | PASS | **`83 / 83` PASS (`100.00% <= 2 LSB`, `78 / 83` at `MAXERR 0`)** + **`30 / 30` 0-bit SHA-256** optimization matches |
| 6-Target Native Installer & CI/CD Release Matrix (`v1.0.0-rc1`) | PASS | macOS `.dmg`/`.app.zip` (ARM64/x64/Universal), Windows Inno Setup `.exe`/`.zip` (x64/ARM64), Linux `.deb`/`.AppImage`/Flatpak/`.tar.gz` (x64/ARM64) |

---

### 2026-12-29: `v1.0.0-rc2` Full Adobe Photoshop `.jsx` ExtendScript Parity & M2 Beta Tester Polish (Aligned with Photato Build `1103`)

- **RC2 Beta Tester Fixes (`253f53d`):** Resolved all M2 beta-tester items across both Photato and Russet, including floating window bounds clamping on `Cmd++`, cross-document drag-to-composite and `Cmd+0` recentering, Drop Shadow primary Angle/Distance placement, persistent Export format preferences, and Save As format selection.
- **Full Photoshop `.jsx` ExtendScript Parity (`russet-scripting`, `russet-ui-core`, `russet-app`):**
  - **Direct `.jsx` Opening & Execution:** Registered `.jsx` and `.jsxbin` in macOS `Info.plist` (`CFBundleTypeExtensions` + `public.javascript-source`) and intercepted `.jsx` / `.jsxbin` / `.js` across Finder double-click/Open With (`open_external_files_from_macos`), `File > Open` (`run_open_panel`), and CLI startup paths so scripts execute immediately even with zero open documents.
  - **Recursive `#include` / `//@include` / `#includepath` & `$.evalFile(...)`:** Implemented cycle-safe relative and search-path include resolution in `crates/russet-scripting/src/extendscript.rs`.
  - **Real `File` & `Folder` Disk I/O + Native OS Dialogs:** Full `File` (`exists`, `length`, `name`, `displayName`, `fsName`, `fullName`, `path`, `parent`, `encoding`, `open("r"|"w"|"a")`, `read`, `readln`, `eof`, `write`, `writeln`, `close`, `remove`, `copy`, `File.openDialog`, `File.saveDialog`) and `Folder` (`desktop`, `myDocuments`, `temp`, `current`, `exists`, `create`, glob `getFiles(mask)`, `Folder.selectDialog`) backed by real filesystem I/O and `MacScriptHostCallbacks` (`NSOpenPanel`/`NSSavePanel`).
  - **Native AppKit Interactive `ScriptUI` (`new Window("dialog"|"palette"|"window", title)`):** Added `ScriptHostCallbacks` trait and `MacScriptHostCallbacks` rendering nested widget trees (`statictext`, `edittext`, `checkbox`, `radiobutton`, `slider`, `dropdownlist`, `listbox`, `panel`, `group`) as live macOS modal dialogs with two-way value sync (`selection.index` + `selection.text`, `text`, `value`), while remaining headless-safe in automated tests.
  - **Multi-Document Session Lifecycle:** Wired `app.documents`, `app.open(file)`, `doc.saveAs(file)`, `doc.close()`, `doc.duplicate()`, `doc.resizeImage()`, and `doc.flatten()` directly into `russet_io` and `RussetSession`.
  - **Verification:** `149 / 149` release tests passing (`145` workspace + `4` CPU-only `russet-gpu`, including `extendscript_jsx_full_photoshop_parity`), `0` Clippy warnings under `-D warnings`, and live `.jsx` execution verified directly via `/Users/johnczlonka/Desktop/Russet.app` (`RUSSET_ALIVE_OK` + `RUSSET_LIVE_JSX_OK`).

---

### 2026-12-29: `v1.0.0-rc3` Unified Release & `Photoshoo_Benchmark_1.2.jsx` Live Verification (Aligned with Photato `v1.0.0-rc3`, Build `1105`)

- **Real-World `Photoshoo_Benchmark_1.2.jsx` Parity & Performance (`0578bf0`):** Closed every ExtendScript and Action Manager gap exercised by the obfuscated 2-image Photoshop Speed Benchmark v1.2 (`\xHH`/`\uHHHH` string escapes, block-level nested function hoisting, computed bracket method calls, `$.hiresTimer`, `UnitValue` dual coercion, `RasterizeType`, global `activeDocument`, `doc.activeHistoryState` selection snapshot restore, `doc.selection.bounds` empty-throw, `layer.rasterize()`, full `PsReference` emission in `ActionDescriptor.putReference`, `Bttm` vertical anchor, `"Layer 0"` single-layer Smart Object naming, macOS YCbCr JPEG-in-TIFF fallback, exact O(W*H) Felzenszwalb-Huttenlocher 2D EDT selection expansion, parallel multi-scale pull-push pyramid Content-Aware Fill at `14,000 x 14,000` / 196 MP, and real `russet-ai` BiRefNet/Vision `autoCutout`).
- **Verified Live Head-to-Head Result:** **`2.83 s`** total wall time across both images (**`18.2x` faster** than Photoshop 24.5 M1 Max `51.4 s`; `FINAL_DOC=14000x14000 layers=2 top=Content-Aware Fill`), alongside Photato Build `1104`/`1105` at **`11.26 s`** (**`4.6x` faster**).
- **Unified `v1.0.0-rc3` Tag & Release:** Bumped workspace version to `1.0.0-rc3` across all 9 crates, verified `149 / 149` release tests + `0` Clippy warnings, rebuilt and deployed `/Users/johnczlonka/Desktop/Russet.app`, and tagged `v1.0.0-rc3` to trigger the 6-target native installer release matrix.
