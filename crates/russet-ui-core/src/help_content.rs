//! Unified Offline Help Center, Onboarding Welcome Tour, Interactive Workflow Guide,
//! and Photoshop 27.2.0 Keyboard Shortcut Reference for Russet v1.2.0 (Build 1111, aligned 1:1 with Photato).

#[derive(Debug, Clone, Copy)]
pub struct HelpTopic {
    pub id: &'static str,
    pub category: &'static str,
    pub title: &'static str,
    pub keywords: &'static str,
    pub shortcut: &'static str,
    pub menu_path: &'static str,
    pub steps: &'static [&'static str],
}

#[derive(Debug, Clone, Copy)]
pub struct OnboardingStep {
    pub route: &'static str, // "switching" or "beginner"
    pub eyebrow: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    pub instructions: &'static [&'static str],
    pub shortcuts: &'static [(&'static str, &'static str)],
    pub help_topic_id: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct WorkflowLesson {
    pub id: &'static str,
    pub title: &'static str,
    pub context: &'static str,
    pub goal: &'static str,
    pub steps: &'static [&'static str],
}

pub const ONBOARDING_STEPS: &[OnboardingStep] = &[
    OnboardingStep {
        route: "switching",
        eyebrow: "WORKSPACE & NATIVE CHROME",
        title: "Find the Photoshop controls you know",
        body: "Tools sit on the left rail (21 groups, 65 tools; right-click or Option-click any tool to cycle its group). Tool Options span the top, and Layers, Color, Adjustments, and History dock on the right.",
        instructions: &[
            "Tools sit on the left rail (21 groups, 65 tools; right-click or Option-click any tool to cycle its group). Tool Options span the top, and Layers, Color, Adjustments, and History dock on the right.",
            "Tear off any document tab in one continuous 60 fps drag to float it, drag back onto the blue dock strip to redock, drag a layer with Move (V) onto another document window with a translucent live drag ghost and blue drop border, reorder layers with the Photoshop double insertion line, or toggle 1-click Align To: Selection / Canvas.",
        ],
        shortcuts: &[
            ("Tab", "Toggle Panels"),
            ("F", "Screen Mode"),
            ("Cmd/Ctrl+0", "Fit Canvas"),
            ("Cmd/Ctrl+1", "100% Pixels"),
        ],
        help_topic_id: "workspace",
    },
    OnboardingStep {
        route: "switching",
        eyebrow: "SHORTCUTS & ADOBE FEEL",
        title: "Familiar shortcuts, modifiers & marching ants",
        body: "Use V (Move), M (Marquee), L (Lasso), W (Wand), B (Brush), G (Gradient), C (Crop), T (Type), H (Hand), and Z (Zoom). Every tool fires on the first click with live hover cursors and 60 fps marching ants.",
        instructions: &[
            "Use V (Move), M (Marquee), L (Lasso), W (Wand), B (Brush), G (Gradient), C (Crop with 8 interactive handles, straighten & aspect presets), T (Type), H (Hand), and Z (Zoom). Every tool fires on the first click with full tablet stylus pressure, tilt, and barrel rotation.",
            "Hold Space to pan, Space+Cmd/Ctrl for Scrubby Zoom, Option/Alt while painting for Eyedropper, [ / ] for brush size, Shift+[ / ] for hardness, and Option/Alt+Delete or Cmd/Ctrl+Delete to fill.",
        ],
        shortcuts: &[
            ("Space", "Pan"),
            ("Space+Cmd", "Scrubby Zoom"),
            ("[ / ]", "Brush Size"),
            ("Opt+Del", "Fill FG"),
            ("Cmd+T", "Transform"),
        ],
        help_topic_id: "photoshop-feel",
    },
    OnboardingStep {
        route: "switching",
        eyebrow: "50+ FORMATS, SCRIPTS & ACTIONS",
        title: "Drop any file right onto the Desktop or Dock icon",
        body: "Drag PSD, PSB, Camera RAW, EXR, .photato, .russet, ExtendScript (.jsx/.js), Adobe .atn actions, .8bf/UXP plugins, .aco/.ase/.acb/.abr/.grd/.pat presets, .cube/.3dl LUTs, or .icc profiles straight onto the Russet icon.",
        instructions: &[
            "Drop any of 50+ supported formats directly onto the Russet Desktop or Dock icon (cold-launch or running) or open with Cmd/Ctrl+O. Enjoy 7/7 live Photoshop 27.2 PSD/PSB round-trip and native AppKit ScriptUI dialogs.",
            "Powered by Russet's native Apple Silicon Metal + Heterogeneous GPU/NEON UMA engine (11.85x faster than Photoshop 27.2.0 at 64.01 dB PSNR) alongside universal wgpu Vulkan/DX12 on Windows and Linux.",
        ],
        shortcuts: &[
            ("Cmd/Ctrl+O", "Open Any"),
            ("Shift+Cmd+S", "Save As"),
            ("Opt+Shift+Cmd+W", "Export As"),
            ("Alt+F9", "Actions"),
        ],
        help_topic_id: "drag-drop-formats",
    },
    OnboardingStep {
        route: "switching",
        eyebrow: "BEYOND PHOTOSHOP · AXON COMPILED STEPS, FLOWCHART BUILDER & .PHOTATO-KIT",
        title: "Axon Steps, AI Flowcharts, Sync & Protection",
        body: "Open Window > Workflow Flowchart... to build visual actions with connected nodes, live Variables, toggle-able Top-3 Smart Path Suggestions, the optional AI Workflow Builder (live typing + lazy Voice Mic), and Axon Compiled Algorithmic Steps with live Preview.",
        instructions: &[
            "Open Window > Workflow Flowchart... to build repeatable node workflows manually or with the optional AI Workflow Builder (toggleable off). Type a plain-English description to build nodes live, or click Voice for hands-free dictation & commands (permissions requested ONLY on click).",
            "For transformations beyond standard Action steps (such as 'Make this look like Van Gogh' or 'Van Gogh and Giger'), click Create Axon to derive compiled pixel-processing kernel code ONCE with a live Preview (storing ONLY the compiled algorithm, never the prompt, with 0 AI calls on run) and chain multiple Axons per workflow alongside .photato-kit sync.",
        ],
        shortcuts: &[
            ("Window>Flow", "Flowchart"),
            ("File>Export", ".jsx / Py / curl"),
            (".photato-kit", "Cross-App Sync"),
            ("Help", "What's New / Diag"),
        ],
        help_topic_id: "workflow-flowchart",
    },
    OnboardingStep {
        route: "beginner",
        eyebrow: "STEP 1 · START A CANVAS",
        title: "Open or create your first document",
        body: "Click Open Practice Canvas below, press Cmd/Ctrl+N for a custom canvas, or drag any image or Photoshop file straight onto the Russet Desktop or Dock icon.",
        instructions: &[
            "Click Open Practice Canvas below to start immediately with a colorful studio canvas, press Cmd/Ctrl+O, or drag any photo directly onto the Russet icon.",
            "Press Cmd/Ctrl+0 anytime to fit the whole canvas into view, and use the tabs along the top to switch between open documents.",
        ],
        shortcuts: &[
            ("Cmd/Ctrl+N", "New File"),
            ("Cmd/Ctrl+O", "Open File"),
            ("Cmd/Ctrl+0", "Fit Screen"),
        ],
        help_topic_id: "start",
    },
    OnboardingStep {
        route: "beginner",
        eyebrow: "STEP 2 · NON-DESTRUCTIVE LAYERS",
        title: "Paint & edit on a separate layer",
        body: "Click + in the Layers panel to add a transparent layer before painting with Brush (B), so your original photo always stays untouched.",
        instructions: &[
            "Layers stack from bottom to top in the right dock. Click the eye icon to toggle visibility (transparent-backdrop Layer Styles stay visible even when Background is hidden), or double-click any layer name to rename it inline.",
            "Click + (or Shift+Cmd/Ctrl+N) to create a transparent layer, pick Brush (B), and paint a few strokes. Hide that layer anytime to compare with the original.",
        ],
        shortcuts: &[
            ("Shift+Cmd+N", "New Layer"),
            ("Cmd/Ctrl+J", "Duplicate"),
            ("B", "Brush"),
            ("[ / ]", "Brush Size"),
        ],
        help_topic_id: "layers",
    },
    OnboardingStep {
        route: "beginner",
        eyebrow: "STEP 3 · CROP & SELECTIONS",
        title: "Frame the image and isolate areas",
        body: "Drag with Crop (C) for Rule-of-Thirds framing, or drag with Marquee (M) and Lasso (L) for live 60 fps marching ants.",
        instructions: &[
            "Press C for Crop and drag any edge handle, then press Return to commit or Esc to cancel. Use Cmd/Ctrl+Z to step backward through History.",
            "Press M for Marquee or L for Lasso to draw live 60 fps marching ants. Hold Shift to add, Option/Alt to subtract, and press Cmd/Ctrl+D to deselect.",
        ],
        shortcuts: &[
            ("C", "Crop"),
            ("M", "Marquee"),
            ("Cmd/Ctrl+D", "Deselect"),
            ("Cmd/Ctrl+Z", "Undo"),
        ],
        help_topic_id: "selection",
    },
    OnboardingStep {
        route: "beginner",
        eyebrow: "STEP 4 · TONE, COLOR & DENOISE",
        title: "Refine tone with live GPU previews",
        body: "Open Levels, Curves, Hue/Saturation, calibrated Reduce Noise, or drop any .cube/.3dl 3D LUT onto the app icon with instant GPU preview.",
        instructions: &[
            "Open Levels (Cmd/Ctrl+L), Curves (Cmd/Ctrl+M), or Hue/Saturation (Cmd/Ctrl+U) to tune contrast and color with live GPU preview right on the canvas.",
            "Use Filter > Noise > Reduce Noise for calibrated luminance & chroma denoising, Select > Subject / Remove Background for Hybrid BiRefNet-Lite + Vision masks, or drop a .cube/.3dl 3D LUT onto Russet.",
        ],
        shortcuts: &[
            ("Cmd/Ctrl+L", "Levels"),
            ("Cmd/Ctrl+M", "Curves"),
            ("Cmd/Ctrl+U", "Hue/Sat"),
            ("X / D", "Swap / Default B&W"),
        ],
        help_topic_id: "reduce-noise-gradients",
    },
    OnboardingStep {
        route: "beginner",
        eyebrow: "STEP 5 · SAVE & EXPORT",
        title: "Save layered masters & share copies",
        body: "Save as .photato, .russet, or .psd to keep every layer, mask, and style intact across Russet, Photato, and Photoshop, or pick any of 13 formats directly in Save As and Export As.",
        instructions: &[
            "Choose File > Save As (Shift+Cmd/Ctrl+S) and select from 13 formats (including PNG, JPEG, PSD, PSB, TIFF, WebP, EXR, PDF, Photato, and Russet) right in the native save dialog.",
            "Choose File > Export > Export As (Opt+Shift+Cmd+W) for sticky format preferences, resizing, quality control, and sRGB ICC profile embedding.",
        ],
        shortcuts: &[
            ("Cmd/Ctrl+S", "Save"),
            ("Shift+Cmd+S", "Save As"),
            ("Opt+Shift+Cmd+W", "Export As"),
        ],
        help_topic_id: "save",
    },
];

pub const HELP_TOPICS: &[HelpTopic] = &[
    HelpTopic {
        id: "start",
        category: "Getting Started",
        title: "Edit your first image",
        keywords: "beginner basics start open new document canvas",
        shortcut: "Cmd/Ctrl+O",
        menu_path: "File > Open...",
        steps: &[
            "Choose File > Open (Cmd/Ctrl+O), File > New (Cmd/Ctrl+N), or drag any supported file onto the Russet Desktop or Dock icon.",
            "Duplicate the background layer (Cmd/Ctrl+J) or add a new layer so edits remain reversible.",
            "Use Crop (C), Brush (B), Marquee (M), or live-preview Adjustments and Filters.",
            "Save as .photato, .russet, or .psd to preserve layers, masks, and styles, or pick JPEG/PNG/WebP/TIFF/EXR in Save As or Export As.",
        ],
    },
    HelpTopic {
        id: "drag-drop-formats",
        category: "Working with Files",
        title: "Drag & Drop 50+ Formats onto Desktop or Dock Icon",
        keywords: "drag drop dock desktop icon open with formats psd psb raw png jpg tiff exr webp svg pdf jsx js atn 8bf plugin aco ase acb abr grd pat cube 3dl icc photato russet",
        shortcut: "Cmd/Ctrl+O",
        menu_path: "File > Open...",
        steps: &[
            "Drag any of 50+ supported formats straight onto the Russet Desktop icon or Dock icon (both while running and from a cold launch; the 3-second startup splash dismisses immediately).",
            "Projects & Images: .russet, .photato, .pcswift, .pcraft, .psd, .psb, PNG, JPEG, TIFF, WebP, GIF, BMP, TGA, QOI, ICO, JXL, HEIC/HEIF, AVIF, EXR, HDR, PDF, SVG/EPS/AI, DICOM, and 20 Camera RAW formats.",
            "Scripts, Actions & Plugins: .jsx/.js/.jsxbin ExtendScripts execute directly in your session; .atn files load into Actions; .8bf/.plugin/.ccx and UXP manifest.json plugins register and run.",
            "Presets, LUTs & Profiles: .aco/.ase swatches, .acb Adobe Color Books, .abr brushes, .grd gradients, .pat patterns, .cube/.3dl/.look/.csp 3D LUTs (applied to active raster layer with Undo), and .icc/.icm profiles load natively.",
        ],
    },
    HelpTopic {
        id: "camera-raw-studio",
        category: "RAW & Color",
        title: "Camera Raw Studio: Linear RAW, DCP Profiles, Optics, Masks & Enhance",
        keywords: "camera raw acr dng rawler rcd xtrans dcp lcp lensfun xmp sidecar upright hdr merge panorama lens blur denoise super resolution enhance",
        shortcut: "Shift+Cmd/Ctrl+A",
        menu_path: "Filter > Camera Raw Filter...",
        steps: &[
            "Open Camera Raw Studio via Filter > Camera Raw Filter (Shift+Cmd/Ctrl+A) or drop any .dng, .cr2, .cr3, .nef, .arw, .orf, .raf, or .rw2 file directly onto Russet.",
            "Linear 32-bit float Bayer RCD & Fujifilm X-Trans demosaicing with chromatic highlight recovery feeds dual-illuminant DNG .dcp camera profiles and .lcp / Lensfun distortion, lateral CA, and vignetting correction.",
            "Apply Adobe .xmp (crs:*) sidecars with non-destructive Local Masks (Linear/Radial/Brush/Subject/Sky/Background/Luminance/Color Range), Auto Upright perspective geometry, 32-bit HDR Merge, Panorama Stitch + Edge Fill, and Depth Lens Blur.",
            "Enable On-Device RAW AI Denoise and 2x Super Resolution right inside Camera Raw Studio and export standards-compliant 16-bit Linear DNG files via File > Export > Export As.",
        ],
    },
    HelpTopic {
        id: "prepress-typography-video",
        category: "Print, Type & Video",
        title: "Commercial CMYK PDF/X Prepress, OpenType BiDi Type & Video Transitions",
        keywords: "cmyk icc clut swop fogra39 gracol pdfx pdf/x-1a pdf/x-4 soft proof gamut warning overprint opentype harfbuzz rustybuzz bidi rtl arabic hebrew video transitions audio",
        shortcut: "Shift+Opt+Cmd+W",
        menu_path: "File > Export > Export As...",
        steps: &[
            "Typography now uses HarfBuzz-compatible shaping (rustybuzz) with UAX #9 BiDi RTL reordering (Arabic, Hebrew, Devanagari, Thai) and all 20 Photoshop OpenType features (ligatures, kerning, small caps, swashes, oldstyle/tabular figures, fractions).",
            "Commercial CMYK Prepress runs true 3D CLUT ICC transforms (SWOP v2, FOGRA39, GRACoL 2006) with Black Point Compensation, live Soft Proofing with out-of-gamut warning and Overprint Preview.",
            "Export press-ready PDF/X-1a:2001 (DeviceCMYK + OutputIntent + TrimBox + BleedBox) and PDF/X-4 files directly from File > Export > Export As.",
            "Video Timelines support Cross Dissolve, Fade with Black/White, Dip, and Wipe transitions plus multi-track AAC audio fade-in/fade-out muxing.",
        ],
    },
    HelpTopic {
        id: "workspace",
        category: "Getting Started",
        title: "Native OS Workspace, 60fps Tab Tear-Off & Dual Menu Bars",
        keywords: "workspace native appkit win32 gtk4 menu bar global in-app floating windows tear off dock reopen cross document move",
        shortcut: "Tab / F",
        menu_path: "Window > Menu Bars",
        steps: &[
            "Russet runs natively on macOS (AppKit + Native Metal), Windows (Win32/Fluent Dark + DX12/Vulkan), and Linux (GTK4/libadwaita + Vulkan) with zero Electron or WebView.",
            "Toggle the Native OS Global Menu Bar and/or In-App Menu Bar independently under Window > Menu Bars (at least one always stays active).",
            "Tear off any tab in one continuous 60fps motion to float it above the workspace; click the Dock icon anytime to restore minimized floating windows; or drag a layer with the Move tool (V) directly onto another open Russet window to composite it there.",
            "Press Tab to hide/show panels, Shift+Tab for right dock only, Cmd/Ctrl+0 to fit the active viewport cleanly, and F to cycle screen modes.",
        ],
    },
    HelpTopic {
        id: "photoshop-feel",
        category: "Getting Started",
        title: "Adobe Photoshop 27.2 Modifier Keys, Cursors & Marching Ants",
        keywords: "modifiers space scrubby zoom marching ants cursor shift option alt brackets fill gunsight",
        shortcut: "Space / Shift / Opt",
        menu_path: "Edit > Keyboard Shortcuts...",
        steps: &[
            "Hover cursors (including precision gunsight cursors and Spectrum-blue active tool highlights) update immediately without clicking first, and every tool executes on the very first click on both docked and floating documents.",
            "Marquee (M) and Lasso (L) render live 60fps 4px black-and-white marching ants from pixel 1. Hold Shift to constrain 1:1 or Add, Option/Alt to draw from center or Subtract, and Shift+Option/Alt to Intersect.",
            "Hold Space for temporary Hand pan, Space+Cmd/Ctrl for Scrubby Zoom in, Space+Cmd/Ctrl+Opt/Alt for Scrubby Zoom out, and Cmd/Ctrl for temporary Move.",
            "Hold Option/Alt while painting for temporary Eyedropper; press [ and ] for logarithmic brush size, Shift+[ and Shift+] for hardness, X to swap FG/BG, D for default Black/White, Option/Alt+Delete to fill FG, and Cmd/Ctrl+Delete to fill BG.",
        ],
    },
    HelpTopic {
        id: "layers",
        category: "Editing",
        title: "Layers, 27 Blend Modes, Alpha-Aware Layer Styles & Cross-Doc Drag",
        keywords: "layers stack blend modes opacity multi-select shift duplicate delete flatten lfx2 drop shadow transparent backdrop",
        shortcut: "Cmd/Ctrl+J",
        menu_path: "Layer > New > Layer",
        steps: &[
            "Select layers in the right Layers dock; Shift-click selects contiguous ranges and Cmd/Ctrl-click toggles individual layers for batch delete or grouping.",
            "Choose any of the 27 Photoshop-calibrated blend modes (100% MAXERR=0 parity) and adjust Opacity live.",
            "Layer > Layer Style puts Drop Shadow basic controls (Angle, Distance, Spread, Size, Opacity) right at the top and uses Porter-Duff alpha-aware compositing so styled layers remain visible even when Background is hidden.",
        ],
    },
    HelpTopic {
        id: "selection",
        category: "Editing",
        title: "Selections, Quick Mask, Remove Background & Select and Mask",
        keywords: "marquee lasso magnetic magic wand quick select feather inverse quick mask remove background subject birefnet",
        shortcut: "M / L / W / Q",
        menu_path: "Select > Select and Mask...",
        steps: &[
            "Use Rectangular/Elliptical/Row/Column Marquee (M), Lasso/Polygonal/Magnetic Lasso (L), or Object/Quick Select/Magic Wand (W).",
            "Press Cmd/Ctrl+A to Select All, Cmd/Ctrl+D to Deselect, Shift+Cmd/Ctrl+I to Invert, and Q to toggle Quick Mask mode.",
            "Use Select > Subject, Remove Background (Hybrid BiRefNet-Lite + Apple Vision), Select Sky, Color Range, or Select > Modify (exact O(W*H) EDT Expand/Contract/Feather/Border/Smooth).",
        ],
    },
    HelpTopic {
        id: "scripting-plugins",
        category: "Automation & Plugins",
        title: "Photoshop ExtendScript (.jsx + ScriptUI), UXP & .8bf Plugins",
        keywords: "extendscript jsx js jsxbin scriptui include evalfile file folder uxp batchplay imaging storage 8bf plugin rosetta pipl",
        shortcut: "",
        menu_path: "File > Scripts > Browse...",
        steps: &[
            "Run any Photoshop .jsx / .js script via File > Scripts > Browse..., Desktop/Dock icon drag-and-drop, or CLI --run-script <path>. Supports recursive #include / //@include / $.evalFile, real File & Folder disk I/O, multi-document app.documents, and native AppKit ScriptUI dialogs.",
            "Load UXP plugins (batchPlay + HTML <script src> + photoshop.imaging + uxp.storage) or native and Rosetta 2 x86_64 Adobe .8bf FilterRecord plugins (ChannelPortProcs + PiPL binary parser).",
            "All script and plugin modifications commit cleanly to History so Cmd/Ctrl+Z reverts in one step.",
        ],
    },
    HelpTopic {
        id: "adobe-atn",
        category: "Automation & Plugins",
        title: "Adobe Photoshop .atn v16 Actions, Export & /v1 + /v2 HTTP APIs",
        keywords: "atn v16 actions export panosfx automation v1 v2 http loopback web studio batch",
        shortcut: "Alt+F9",
        menu_path: "Window > Actions",
        steps: &[
            "Russet natively parses, plays, records, and exports Adobe binary v16 .atn Action sets (11/11 PanosFX packs = 132 actions, 7,109 steps verified; exported .atn verified inside live Photoshop 27.2.0).",
            "Drag any .atn file onto the Russet Desktop or Dock icon to load it immediately into the Actions panel.",
            "Launch with --serve [PORT] or --api-port <PORT> to expose all 348 Photato-compatible /v1 dot commands, 369 snake_case commands, Adobe /v2 routes, and strict-CSP Web Studios.",
        ],
    },
    HelpTopic {
        id: "color-books-luts-hdr",
        category: "Color & Effects",
        title: "Adobe Color Books (.acb), 3D LUTs (.cube/.3dl), ACR PV5 & EDR HDR",
        keywords: "acb color book pantone ral spot lut cube 3dl camera raw pv5 edr hdr 10-bit 32-bit float icc",
        shortcut: "Shift+Cmd+A",
        menu_path: "Filter > Camera Raw Filter...",
        steps: &[
            "Load any of Adobe Photoshop 2026's 12 .acb Color Books (5,243 colors verified) or built-in royalty-free RAL Classic and Open Studio Spot books by dropping them onto Russet.",
            "Drag any .cube, .3dl, .look, or .csp 3D LUT onto the app icon to apply tetrahedral color grading directly to the active raster layer with single-step Undo.",
            "Edit 16-bit (Photoshop 0..32768 grid) and unclamped 32-bit float HDR images with macOS EDR extended dynamic range output and calibrated PV5 Camera Raw tone curves.",
        ],
    },
    HelpTopic {
        id: "reduce-noise-gradients",
        category: "Color & Effects",
        title: "Calibrated Reduce Noise, Perona-Malik Smart Blur & Noise Gradients",
        keywords: "reduce noise denoise smart blur radial blur bilateral chroma jpeg gradient solid noise rgb hsb lab",
        shortcut: "G",
        menu_path: "Filter > Noise > Reduce Noise...",
        steps: &[
            "Filter > Noise > Reduce Noise runs the Photoshop 27.2 calibrated luminance denoiser (Strength 0-10), Preserve Details, Reduce Color Noise, Sharpen Details, and Remove JPEG Artifact.",
            "Radial Blur (exact [0, w-2] bilinear clamp) and Perona-Malik Smart Blur match Photoshop 27.2.0 closely alongside 420/420 passing live PS PSD oracles.",
            "Gradient Tool (G) and Gradient Fill Layers support all 5 styles (Linear, Radial, Angle, Reflected, Diamond), Classic/Perceptual Oklab/Linear interpolation, and RGB/HSB/Lab Noise Gradients.",
        ],
    },
    HelpTopic {
        id: "apple-silicon-gpu",
        category: "Performance & Architecture",
        title: "Apple Silicon Native Metal, Heterogeneous GPU/NEON UMA & Cross-Platform wgpu",
        keywords: "metal apple silicon m1 m2 m3 m4 m5 uma neon median gpu wgpu vulkan dx12 benchmark speed 11.85x",
        shortcut: "",
        menu_path: "Help > GPU Compatibility...",
        steps: &[
            "On macOS Apple Silicon (M1 through M5+), Russet runs a native Metal compute backend directly on zero-copy StorageModeShared Unified Memory with compact uchar4/ushort4 O(1) shaders, single-MTLCommandBuffer ExtendScript batching, and an 800 GB/s hardware blit cache.",
            "Heavy Median filtering splits disjoint row bands concurrently across GPU threadgroup SRAM and branchless ARM64 NEON Hillis-Steele CPU threads, finishing the 12.2 MP 155-pass benchmark in 18.46 s (11.85x faster than Photoshop 27.2.0 at 64.01 dB PSNR).",
            "On Windows and Linux, Russet runs 22 universal WGSL compute pipelines over DirectX 12, Vulkan, and OpenGL with zero-bit-loss CPU fallback.",
        ],
    },
    HelpTopic {
        id: "save",
        category: "Working with Files",
        title: "13-Format Save As, Sticky Export As, Camera RAW & 7/7 PS Round-Trip",
        keywords: "save export psd psb photato russet png jpeg tiff webp exr jxl raw dng cr3 nef arw round trip",
        shortcut: "Cmd/Ctrl+S",
        menu_path: "File > Save As...",
        steps: &[
            "File > Save As includes a native 13-format picker (PNG, JPEG, PSD, PSB, TIFF, WebP, PDF, OpenEXR, GIF, BMP, TGA, Photato, Russet) that updates extensions live.",
            "Open and save layered .photato, .russet, .psd, and 64-bit .psb documents with 7/7 verified bidirectional live Adobe Photoshop 27.2.0 round-trip (editable TySh text, SoLd Smart Objects, multi-lfx2 Layer Styles, vogk/vmsk Vector Shapes, Artboards, and Spot channels).",
            "File > Export > Export As remembers your preferred format, quality, and sRGB embed settings across sessions and lets you pick the exact destination.",
        ],
    },
    HelpTopic {
        id: "about-card",
        category: "Getting Started",
        title: "3-Second Instant-Dismiss Splash, Movable About Card & Diagnostics",
        keywords: "about splash 3 seconds instant dismiss gpu metal vulkan dx12 cpu simd",
        shortcut: "",
        menu_path: "Help > About Russet",
        steps: &[
            "The startup splash appears immediately on launch, persists cleanly for 3.0 seconds (no fade), and dismisses instantaneously on any tap, click, keypress, or file drop.",
            "Drag anywhere on the About Russet card (>= 3pt) to move it; click inside, click outside, or press Esc to close it.",
            "Run russet-app --info from the terminal or choose Help > Copy Diagnostics Bundle for zero-pixel GPU/system diagnostics.",
        ],
    },
    HelpTopic {
        id: "workflow-macro-export",
        category: "Automation & Plugins",
        title: "Live Workflow Recorder: Export to .jsx, Python & curl",
        keywords: "workflow macro recorder export extendscript jsx python requests curl bash automation script",
        shortcut: "",
        menu_path: "File > Export > Copy Workflow Script (.jsx)",
        steps: &[
            "Edit normally in Russet; the built-in Workflow Macro Recorder logs commands and parameters automatically.",
            "Choose File > Export > Copy Workflow Script (.jsx), Copy Workflow Script (Python), or Copy Workflow Script (curl) to generate a runnable automation script.",
            "Replay the .jsx ExtendScript in Russet, Photato, or Adobe Photoshop, or execute the Python/curl scripts against Russet's local loopback REST API at $0 per call.",
        ],
    },
    HelpTopic {
        id: "raw-ai-smart-layers",
        category: "RAW & Color",
        title: "Non-Destructive RAW & Local AI Smart Layers",
        keywords: "smart layer raw smart parameters camera raw ai mask birefnet skyseg people non destructive re-edit threshold feather invert",
        shortcut: "Shift+Cmd/Ctrl+A",
        menu_path: "Filter > Camera Raw Filter...",
        steps: &[
            "Store editable Camera Raw recipes (RawSmartParameters: exposure, contrast, highlights, shadows, temperature, tint, vibrance, saturation, clarity, noise reduction) alongside immutable original source pixels.",
            "Store editable Local AI mask recipes (AiMaskSmartParameters: BiRefNet, SkySeg, People, threshold, feather, expand, invert, preserve edges) so masks can be re-refined anytime with zero quality loss.",
            "Re-tune any parameter non-destructively; Russet re-evaluates cleanly from the original source surface.",
        ],
    },
    HelpTopic {
        id: "photato-kit-sync",
        category: "Working with Files",
        title: "Portable .photato-kit Cross-App Sync with Photato",
        keywords: "photato-kit kit sync export import presets workspace brushes shortcuts actions lut photato cross-app",
        shortcut: "",
        menu_path: "File > Export > Copy Cross-App Kit (.photato-kit)",
        steps: &[
            "Choose File > Export > Copy Cross-App Kit (.photato-kit) to serialize your workspace layout, shortcuts, brushes, recorded workflow actions, and LUT references into canonical format-v1 JSON.",
            "Import that exact .photato-kit package into Photato on macOS or Russet on macOS, Windows, or Linux to synchronize your studio settings with zero cloud sign-in.",
            "Both Russet (Rust) and Photato (Swift) share the identical camelCase .photato-kit schema.",
        ],
    },
    HelpTopic {
        id: "whats-new-diagnostics-recovery",
        category: "Getting Started",
        title: "What's New, Smart Updater, Diagnostics Bundle & Crash Recovery",
        keywords: "whats new changelog update updater build number developer id signed diagnostics bundle clipboard zero pixel crash recovery restore unsaved crop 8-point stylus tilt rotation",
        shortcut: "",
        menu_path: "Help > Copy Diagnostics Bundle",
        steps: &[
            "After a fresh install or update, Russet automatically displays What's New with Latest Build and Previous Build in separate sections. Check 'Don't show this again' anytime, or reopen from Help > What's New...",
            "Choose Help > Copy Diagnostics Bundle to copy version, build, OS/arch, Metal/DX12/Vulkan GPU info, and active document metadata to the clipboard with zero pixel data.",
            "If Russet ever exits unexpectedly with unsaved work, launch recovery prompts 'Restore Unsaved Documents?' from ~/.config/russet/recovery/. GitHub Releases updates compare both SemVer and Build number and can be toggled in Settings > Updates.",
            "UX highlights in v1.0.1: double-line Layers drag-reordering, Shift multi-select Move with 3-plane GPU preview cache, 1-click Align To: Canvas, interactive 8-point Crop handles with straighten & aspect presets, translucent cross-doc drag ghosts, and tablet stylus pressure/tilt/barrel rotation.",
        ],
    },
    HelpTopic {
        id: "workflow-flowchart",
        category: "Automation & AI",
        title: "Visual Workflow Flowchart, AI Builder & Axon Compiled Steps",
        keywords: "axon compiled algorithm preview flowchart workflow node graph builder ai workflow builder voice microphone dictation smart suggestions top 3 variable animated walkthrough action jsx automation",
        shortcut: "",
        menu_path: "Window > Workflow Flowchart…",
        steps: &[
            "Choose Window > Workflow Flowchart… to open the interactive visual action builder. Add any of 14 node types via + Add Node and click Output -> Input ports to draw smooth cubic Bezier flow wires.",
            "Use the optional AI Workflow Builder bar (toggleable off via AI Builder) to type a plain-English workflow description that constructs connected nodes and live Variables in real time, or click Voice for hands-free dictation and commands (permissions are never requested until you click Voice).",
            "Need an effect beyond standard Action steps (for example 'Make this look like Van Gogh', 'Make this look like Van Gogh on LSD', or 'Van Gogh and Giger')? Click Create Axon to derive compiled pixel-processing kernel code ONCE via your app AI Settings (or Local AI Compiler), inspect the live Preview and compiled Axon code (no prompt is ever stored), click + Add to Workflow, and stack multiple independent Axon steps per workflow with 0 AI calls on run.",
            "Select any Output or Input port for toggle-able Top-3 Smart Path Suggestions, replay the First-Time Animated Walkthrough anytime, click Run Flow to apply as a single undoable edit (Cmd/Ctrl+Z), or click Copy .jsx to export ExtendScript.",
        ],
    },
];

pub const WORKFLOW_LESSONS: &[WorkflowLesson] = &[
    WorkflowLesson {
        id: "build-workflow-flowchart",
        title: "Build an AI Workflow Flowchart or Compiled Axon Step",
        context: "Automation",
        goal: "Type or speak a workflow, or compile a custom Axon algorithmic step with live Preview and execute it natively with 0 AI calls.",
        steps: &[
            "Open Window > Workflow Flowchart… and type a workflow description in the optional AI Workflow Builder bar (or click Voice to dictate hands-free; permissions are requested only when clicked).",
            "For styles beyond standard Action steps (like 'Make this look like Van Gogh'), click Create Axon to derive compiled algorithm code ONCE with a live Preview, then click + Add to Workflow (multiple Axons supported).",
            "Click Run Flow (or Run This Axon Only) to execute natively with 0 AI calls in one undoable step (Cmd/Ctrl+Z), or click Copy .jsx to export ExtendScript.",
        ],
    },
    WorkflowLesson {
        id: "first-retouch",
        title: "Non-Destructive Retouch & Color Grade",
        context: "Adjustments & Filters",
        goal: "Duplicate the base image, denoise, balance tone, and sharpen cleanly.",
        steps: &[
            "Duplicate your base layer with Cmd/Ctrl+J.",
            "Open Filter > Noise > Reduce Noise with Preview enabled.",
            "Adjust tone with Image > Adjustments > Levels or Curves.",
            "Finish with Filter > Sharpen > Unsharp Mask.",
        ],
    },
    WorkflowLesson {
        id: "precision-selection",
        title: "Precision Selection & Marching Ants",
        context: "Selections",
        goal: "Combine selection tools using Adobe Photoshop modifiers.",
        steps: &[
            "Press M for Marquee and drag; hold Shift for 1:1 square or Option/Alt to draw from center.",
            "Hold Shift while dragging a second marquee to Add, or Option/Alt to Subtract.",
            "Feather with Select > Modify > Feather and fill with Option/Alt+Delete.",
        ],
    },
    WorkflowLesson {
        id: "floating-multi-doc",
        title: "Multi-Document Floating Workspace, Drag Ghost & Align To Canvas",
        context: "Workspace",
        goal: "Float tabs at 60fps, drag layers across documents with a live ghost, and align to canvas.",
        steps: &[
            "Open two images with Cmd/Ctrl+O (or drop both onto the Russet icon) and press Cmd-~ to cycle floating windows.",
            "Select Move (V) and drag a layer onto the second document window: Russet displays a translucent thumbnail ghost, green + badge, and blue drop border.",
            "Select multiple layers with Shift, drag smoothly via the 3-plane GPU Move cache, reorder with the double horizontal insertion bar, or toggle Align To: Canvas in the options bar.",
        ],
    },
    WorkflowLesson {
        id: "atn-batch",
        title: "Photoshop .atn v16 Actions & Batch Processing",
        context: "Automation",
        goal: "Load, run, and export repeatable Photoshop action pipelines.",
        steps: &[
            "Drag any Adobe .atn file onto the Russet Desktop or Dock icon (or open Window > Actions).",
            "Select an action and click Play, or batch-process folders via File > Automate > Batch Image Processor.",
            "Export your own recorded actions as standard Photoshop .atn v16 binaries.",
        ],
    },
    WorkflowLesson {
        id: "extendscript-plugins",
        title: "ExtendScript (.jsx + ScriptUI), UXP & .8bf Plugins",
        context: "Scripting & Plugins",
        goal: "Execute real Photoshop scripts and third-party filter plugins.",
        steps: &[
            "Drop any .jsx or .js file onto the Russet icon (or choose File > Scripts > Browse...).",
            "Russet executes #include, File/Folder disk I/O, and native AppKit ScriptUI dialogs with single-MTLCommandBuffer GPU batching.",
            "Drop .8bf or UXP plugins to register and run filters (including Rosetta 2 x86_64 .8bf plugins on Apple Silicon).",
        ],
    },
    WorkflowLesson {
        id: "drag-drop-any",
        title: "Drag & Drop 50+ Formats onto the App Icon",
        context: "Working with Files",
        goal: "Open images, RAW, scripts, actions, presets, LUTs, and profiles in one gesture.",
        steps: &[
            "Drag any PSD, PSB, RAW, PNG, EXR, .photato, .russet, .jsx, .atn, .8bf, .aco, .acb, .abr, .grd, .pat, .cube, .3dl, or .icc file onto Russet's Desktop or Dock icon.",
            "Russet immediately dismisses the splash screen and routes the file to its native document, script, action, preset, LUT, or ICC handler.",
            "Press Cmd/Ctrl+Z anytime to undo applied LUTs, scripts, or actions.",
        ],
    },
    WorkflowLesson {
        id: "luts-color-books",
        title: "3D Color LUTs (.cube / .3dl) & .acb Color Books",
        context: "Color & Grading",
        goal: "Apply studio cinema LUTs and inspect Pantone/RAL spot color books.",
        steps: &[
            "Open a photo, then drag any .cube or .3dl LUT directly onto the Russet icon to apply tetrahedral 3D color grading.",
            "Drop any Adobe .acb Color Book (or .aco/.ase swatches) to load calibrated colors right into your foreground palette.",
            "Use View > Quick Compare (\\) to inspect before and after instantly.",
        ],
    },
    WorkflowLesson {
        id: "ai-remove-bg",
        title: "Hybrid AI Remove Background & Transparent Layer Styles",
        context: "AI & Compositing",
        goal: "Cut out subjects cleanly and apply Drop Shadows over transparent backdrops.",
        steps: &[
            "Choose Select > Subject or Remove Background to run Hybrid BiRefNet-Lite + Apple Vision masking.",
            "Open Layer > Layer Style (Drop Shadow basic controls sit right at the top) and add a shadow.",
            "Hide the Background layer to verify your alpha-aware shadow renders cleanly over transparency, then Save As PNG or PSD.",
        ],
    },
    WorkflowLesson {
        id: "export-workflow-macro",
        title: "Export a Live Workflow to .jsx, Python, or curl",
        context: "Automation",
        goal: "Turn recorded session steps into runnable ExtendScript, Python, or curl scripts.",
        steps: &[
            "Perform your editing steps normally; Russet's Workflow Macro Recorder captures commands and parameters automatically.",
            "Choose File > Export > Copy Workflow Script (.jsx), Copy Workflow Script (Python), or Copy Workflow Script (curl).",
            "Run the .jsx script inside Russet, Photato, or Photoshop, or execute the Python/curl script against the local REST API.",
        ],
    },
    WorkflowLesson {
        id: "raw-ai-smart-layers",
        title: "Edit Non-Destructive RAW & Local AI Smart Layers",
        context: "RAW & AI",
        goal: "Keep RAW development and AI mask refinement editable from original source pixels.",
        steps: &[
            "Open Camera Raw (Shift+Cmd/Ctrl+A) or Select > Subject / Remove Background to attach non-destructive RAW or AI Mask parameters.",
            "Re-tune exposure, contrast, temperature, or AI mask threshold, feather, and inversion anytime without mutating source pixels.",
            "Toggle layer visibility or press \\ (Quick Compare) to inspect the re-evaluated Smart Layer cleanly.",
        ],
    },
    WorkflowLesson {
        id: "sync-photato-kit",
        title: "Sync Presets & Workspace with .photato-kit",
        context: "Cross-App Sync",
        goal: "Move workspace layout, shortcuts, brushes, actions, and LUTs between Russet and Photato.",
        steps: &[
            "Choose File > Export > Copy Cross-App Kit (.photato-kit) to export your studio configuration in canonical JSON.",
            "Import that .photato-kit file into Photato on macOS or Russet on macOS, Windows, or Linux.",
            "Verify your brushes, rulers, and workspace preferences sync immediately with zero cloud sign-in.",
        ],
    },
    WorkflowLesson {
        id: "interactive-crop-and-diagnostics",
        title: "Interactive 8-Point Crop, Stylus Dynamics & Beta Diagnostics",
        context: "UX & Reliability",
        goal: "Frame precisely with 8-point Crop handles and capture zero-pixel diagnostics.",
        steps: &[
            "Press C for Crop, choose an aspect preset (Free, 1:1, 4:5, 16:9, Original), drag any of the 8 grab handles or drag outside a corner to straighten, then press Return.",
            "Paint with a pressure/tilt/rotation stylus for live calligraphic nib orientation while keeping mouse strokes bit-exact.",
            "Choose Help > What's New... for release history or Help > Copy Diagnostics Bundle to copy zero-pixel diagnostics to the clipboard.",
        ],
    },
];

pub fn search_help_topics(query: &str) -> Vec<&'static HelpTopic> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return HELP_TOPICS.iter().collect();
    }
    let words: Vec<&str> = q.split_whitespace().collect();
    HELP_TOPICS
        .iter()
        .filter(|t| {
            let hay = format!(
                "{} {} {} {} {} {}",
                t.title,
                t.category,
                t.keywords,
                t.shortcut,
                t.menu_path,
                t.steps.join(" ")
            )
            .to_ascii_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .collect()
}
