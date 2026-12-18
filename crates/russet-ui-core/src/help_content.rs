//! Unified Offline Help Center, Onboarding Welcome Tour, Interactive Workflow Guide,
//! and Photoshop 27.2.0 Keyboard Shortcut Reference for Russet (aligned 1:1 with Photato).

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
    pub title: &'static str,
    pub body: &'static str,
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
        title: "1. Find the Adobe Photoshop controls you know",
        body: "Tools sit on the left rail (21 groups, 65 tools; right-click any tool for sub-tools). Tool Options span the top, and Layers, Color, Adjustments, and History dock on the right. Use Window > Menu Bars to toggle the Native OS Global Menu Bar and/or In-App Menu Bar.",
        help_topic_id: "workspace",
    },
    OnboardingStep {
        route: "switching",
        title: "2. Familiar Adobe shortcuts, modifiers & marching ants",
        body: "Use V (Move), M (Marquee), L (Lasso), W (Wand/Quick Select), B (Brush), G (Gradient), C (Crop), T (Type), H (Hand), Z (Zoom). Hold Space to pan, Space+Cmd/Ctrl for Scrubby Zoom, Option/Alt while painting for Eyedropper, [ / ] for brush size, Shift+[ / ] for hardness, Option+Delete / Cmd+Delete to fill. Every tool fires on the first click with instant hover cursors and 60fps marching ants.",
        help_topic_id: "photoshop-feel",
    },
    OnboardingStep {
        route: "switching",
        title: "3. Open PSD, PSB, Camera RAW & Adobe .atn Actions",
        body: "Open layered PSD, PSB, Camera RAW (DNG/CR3/NEF/ARW), JPEG XL, EXR, PNG, TIFF, or .photato files with Cmd/Ctrl+O. Run Adobe Photoshop .atn action files natively, or automate with the local /v1 and Adobe /v2 HTTP APIs.",
        help_topic_id: "adobe-atn",
    },
    OnboardingStep {
        route: "beginner",
        title: "1. Open or create your first document",
        body: "Press Cmd/Ctrl+N to create a new blank, white, black, or custom-color canvas, or Cmd/Ctrl+O to open an existing photo.",
        help_topic_id: "start",
    },
    OnboardingStep {
        route: "beginner",
        title: "2. Edit non-destructively with layers & adjustments",
        body: "Click + in the Layers panel to add a transparent layer before painting with Brush (B), or open Levels, Curves, Hue/Saturation, or Reduce Noise from the Adjustments tab with live canvas preview.",
        help_topic_id: "layers",
    },
    OnboardingStep {
        route: "beginner",
        title: "3. Select, crop, transform & export",
        body: "Drag with Marquee (M) or Lasso (L) to see live 60fps marching ants, Crop (C) with Rule-of-Thirds, Free Transform with Cmd/Ctrl+T, and Save (.photato / .psd) or Export As (PNG/JPEG/WebP/TIFF/EXR).",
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
            "Choose File > Open (Cmd/Ctrl+O) to open one or more images, or File > New (Cmd/Ctrl+N) for a blank, white, black, or custom canvas.",
            "Duplicate the background layer (Cmd/Ctrl+J) or add a new layer so edits remain reversible.",
            "Use Crop (C), Brush (B), Marquee (M), or live-preview Adjustments and Filters.",
            "Save as .photato or .psd to preserve layers, masks, and styles, or Export As PNG/JPEG/WebP/TIFF/EXR.",
        ],
    },
    HelpTopic {
        id: "workspace",
        category: "Getting Started",
        title: "Native OS Workspace & Dual Menu Bars",
        keywords: "workspace native appkit win32 gtk4 menu bar global in-app floating windows",
        shortcut: "Tab / F",
        menu_path: "Window > Menu Bars",
        steps: &[
            "Russet runs natively on macOS (AppKit), Windows (Win32/Fluent Dark), and Linux (GTK4/libadwaita) with zero Electron or WebView.",
            "Toggle the Native OS Global Menu Bar and/or In-App Menu Bar independently under Window > Menu Bars (at least one always stays active).",
            "Float any document via Window > Arrange > Float in Window or the tab bar Float button. Floating windows remain strictly above the workspace so they never hide behind panels.",
            "Press Tab to hide/show panels, Shift+Tab for right dock only, and F to cycle Standard / Full Screen with Menus / Full Screen modes.",
        ],
    },
    HelpTopic {
        id: "photoshop-feel",
        category: "Getting Started",
        title: "Adobe Photoshop 27.2 Modifier Keys, Cursors & Marching Ants",
        keywords: "modifiers space scrubby zoom marching ants cursor shift option alt brackets fill",
        shortcut: "Space / Shift / Opt",
        menu_path: "Edit > Keyboard Shortcuts...",
        steps: &[
            "Hover cursors update immediately without clicking first, and every tool executes on the very first click on both docked and floating documents.",
            "Marquee (M) and Lasso (L) render live 60fps 4px black-and-white marching ants from pixel 1. Hold Shift to constrain 1:1 or Add, Option/Alt to draw from center or Subtract, and Shift+Option/Alt to Intersect.",
            "Hold Space for temporary Hand pan, Space+Cmd/Ctrl for Scrubby Zoom in, Space+Cmd/Ctrl+Opt/Alt for Scrubby Zoom out, and Cmd/Ctrl for temporary Move.",
            "Hold Option/Alt while painting for temporary Eyedropper; press [ and ] for logarithmic brush size, Shift+[ and Shift+] for hardness, X to swap FG/BG, D for default Black/White, Option/Alt+Delete to fill FG, and Cmd/Ctrl+Delete to fill BG.",
        ],
    },
    HelpTopic {
        id: "layers",
        category: "Editing",
        title: "Work with Layers, Blend Modes & Layer Styles",
        keywords: "layers stack blend modes opacity multi-select shift duplicate delete flatten lfx2",
        shortcut: "Cmd/Ctrl+J",
        menu_path: "Layer > New > Layer",
        steps: &[
            "Select layers in the right Layers dock; Shift-click selects contiguous ranges and Cmd/Ctrl-click toggles individual layers.",
            "Choose any of the 27 Photoshop-calibrated blend modes and adjust Opacity live.",
            "Use +, Dup, Up, Down, Flat, and Del in the Layers footer or Layer > Layer Style for all 10 live lfx2 effects.",
        ],
    },
    HelpTopic {
        id: "selection",
        category: "Editing",
        title: "Selections, Quick Mask & Select and Mask",
        keywords: "marquee lasso magnetic magic wand quick select feather inverse quick mask",
        shortcut: "M / L / W / Q",
        menu_path: "Select > Select and Mask...",
        steps: &[
            "Use Rectangular/Elliptical/Row/Column Marquee (M), Lasso/Polygonal/Magnetic Lasso (L), or Object/Quick Select/Magic Wand (W).",
            "Press Cmd/Ctrl+A to Select All, Cmd/Ctrl+D to Deselect, Shift+Cmd/Ctrl+I to Invert, and Q to toggle Quick Mask mode.",
            "Refine edges with Select > Modify (Feather, Expand, Contract, Border, Smooth), Color Range, Subject, Sky, or Select and Mask.",
        ],
    },
    HelpTopic {
        id: "reduce-noise-gradients",
        category: "Color & Effects",
        title: "Calibrated Reduce Noise & Solid/Noise Gradients",
        keywords: "reduce noise denoise bilateral chroma jpeg gradient solid noise rgb hsb lab",
        shortcut: "G",
        menu_path: "Filter > Noise > Reduce Noise...",
        steps: &[
            "Filter > Noise > Reduce Noise runs the Photoshop 27.2 calibrated luminance denoiser (Strength 0-10), Preserve Details, Reduce Color Noise, Sharpen Details, and Remove JPEG Artifact.",
            "Gradient Tool (G) and Gradient Fill Layers support all 5 styles (Linear, Radial, Angle, Reflected, Diamond), Classic/Perceptual Oklab/Linear interpolation, and RGB/HSB/Lab Noise Gradients.",
        ],
    },
    HelpTopic {
        id: "adobe-atn",
        category: "Working with Files",
        title: "Adobe Photoshop .atn Actions & Automation APIs",
        keywords: "atn actions automation v1 v2 http loopback web studio batch",
        shortcut: "Alt+F9",
        menu_path: "Window > Actions",
        steps: &[
            "Russet natively parses and executes Adobe binary v16 .atn Action files with calibrated descriptor playback.",
            "Launch with --serve [PORT] or --api-port <PORT> to expose all 369 /v1 Automation commands, Adobe /v2 routes, and the local Web Studios.",
        ],
    },
    HelpTopic {
        id: "save",
        category: "Working with Files",
        title: "File Formats, Camera RAW & Photato Interchange",
        keywords: "save export psd psb photato png jpeg tiff webp exr jxl raw dng cr3 nef arw",
        shortcut: "Cmd/Ctrl+S",
        menu_path: "File > Export > Export As...",
        steps: &[
            "Open and save layered .photato (100% compatible with Swift Photato), .psd, and 64-bit .psb documents.",
            "Decode Camera RAW (DNG, CR2, CR3, NEF, ARW, ORF, RAF, RW2), JPEG XL, OpenEXR, 8/16-bit PNG, JPEG, TIFF, WebP, GIF, and PDF.",
            "Use File > Export > Export As for format conversion, resizing, quality control, and ICC profile embedding.",
        ],
    },
    HelpTopic {
        id: "about-card",
        category: "Getting Started",
        title: "Movable About Card & Diagnostics",
        keywords: "about splash gpu metal vulkan dx12 cpu simd",
        shortcut: "",
        menu_path: "Help > About Russet",
        steps: &[
            "Drag anywhere on the About Russet card (>= 3pt) to move it around the screen.",
            "Click once inside the card, click outside on the main window, or press Esc to close it.",
            "Run russet-app --info from the terminal for full CPU SIMD and Metal/Vulkan/DX12 GPU diagnostics.",
        ],
    },
];

pub const WORKFLOW_LESSONS: &[WorkflowLesson] = &[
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
        title: "Multi-Document Floating Workspace",
        context: "Workspace",
        goal: "Compare two documents side-by-side without losing floating windows.",
        steps: &[
            "Open two images with Cmd/Ctrl+O (multi-select supported).",
            "Click Float Win on the tab bar or choose Window > Arrange > Float in Window.",
            "Use Space+drag and pinch-zoom independently on each canvas; click Dock Tab to re-dock.",
        ],
    },
    WorkflowLesson {
        id: "atn-batch",
        title: "Photoshop .atn Actions & Batch Processing",
        context: "Automation",
        goal: "Apply repeatable Photoshop action pipelines.",
        steps: &[
            "Open File > Automate > Batch Image Processor or Window > Actions.",
            "Load a .atn action file or trigger steps via the local /v1 HTTP API.",
            "Inspect results with View > Quick Compare (\\).",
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
