//! Axon Compiled Algorithmic Workflow Step (Compiler + Native Parallel Pixel VM).
//!
//! Architectural Invariant (100% parity with Photato's `AxonEngine.swift`):
//! An `AxonProgram` stores ONLY the derived algorithmic kernel source code (`algorithm_source`)
//! and its compiled deterministic bytecode (`ops`), NEVER the user's original prompt string.
//! AI derives the algorithm ONCE per creation/change; every preview and workflow execution runs
//! natively on pixels across all CPU cores via `rayon` with zero AI calls.

use rayon::prelude::*;
use russet_core::{PixelDepth, Surface};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxonPaletteMode {
    VanGoghStarry,
    VanGoghLsd,
    GigerBiomech,
    VanGoghGiger,
    WatercolorWash,
    UkiyoWoodblock,
    NeonCyberpunk,
    OilImpasto,
}

impl AxonPaletteMode {
    pub fn from_dsl(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "van_gogh_starry" => Self::VanGoghStarry,
            "van_gogh_lsd" => Self::VanGoghLsd,
            "giger_biomech" => Self::GigerBiomech,
            "van_gogh_giger" => Self::VanGoghGiger,
            "watercolor_wash" => Self::WatercolorWash,
            "ukiyo_woodblock" => Self::UkiyoWoodblock,
            "neon_cyberpunk" => Self::NeonCyberpunk,
            "oil_impasto" => Self::OilImpasto,
            _ => Self::VanGoghStarry,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AxonOp {
    InkToCanvas {
        paper_suppress: f64,
        line_dissolve: f64,
    },
    DomainWarp {
        amplitude: f64,
        frequency: f64,
        swirl: f64,
    },
    FlowFieldImpasto {
        stroke_len: f64,
        ridge: f64,
        bristle_freq: f64,
        emboss: f64,
    },
    PainterlyPalette {
        mode: AxonPaletteMode,
        warmth: f64,
        saturation: f64,
    },
    SpectralInterference {
        cycles: f64,
        rings: f64,
        chroma_shift: f64,
        prism: f64,
    },
    BiomechRelief {
        rib_freq: f64,
        specular: f64,
        metallic_tint: f64,
    },
    ImpastoSharpen {
        amount: f64,
        contrast: f64,
    },
    BlendOutput {
        strength: f64,
    },
}

/// Self-contained compiled Axon algorithm object stored inside an `Axon` flowchart node.
/// Contains ONLY the compiled algorithm (`algorithm_source`, `ops`, `algorithm_hash`), NEVER the prompt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AxonProgram {
    pub algorithm_name: String,
    pub algorithm_hash: String,
    pub algorithm_source: String,
    pub ops: Vec<AxonOp>,
    pub compiled_by: String,
    pub ai_compilation_count: usize,
}

impl AxonProgram {
    pub fn new(
        algorithm_name: impl Into<String>,
        algorithm_source: impl Into<String>,
        ops: Vec<AxonOp>,
        compiled_by: impl Into<String>,
    ) -> Self {
        let src = algorithm_source.into();
        let hash = Self::fnv1a_hex(&src);
        Self {
            algorithm_name: algorithm_name.into(),
            algorithm_hash: hash,
            algorithm_source: src,
            ops,
            compiled_by: compiled_by.into(),
            ai_compilation_count: 1,
        }
    }

    pub fn fnv1a_hex(text: &str) -> String {
        let mut hash: u64 = 14_695_981_039_346_656_037;
        for &b in text.as_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(1_099_511_628_211);
        }
        format!("{hash:016x}")
    }
}

/// Compiles readable Axon Kernel DSL source code into deterministic `Vec<AxonOp>` bytecode.
pub struct AxonCompiler;

impl AxonCompiler {
    pub fn compile(source: &str, fallback_name: &str, compiled_by: &str) -> Option<AxonProgram> {
        let mut name = fallback_name.to_string();
        let mut ops = Vec::new();

        for raw_line in source.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with("//") || line == "}" {
                continue;
            }
            if let Some(rest) = line.strip_prefix("kernel ") {
                if let Some(paren) = rest.find('(') {
                    let parsed = rest[..paren].trim();
                    if !parsed.is_empty() {
                        name = parsed.to_string();
                    }
                }
                continue;
            }
            let (Some(open_idx), Some(close_idx)) = (line.find('('), line.rfind(')')) else {
                continue;
            };
            if open_idx >= close_idx {
                continue;
            }
            let fn_name = line[..open_idx].trim().to_ascii_lowercase();
            let arg_body = &line[open_idx + 1..close_idx];
            let args = parse_kv(arg_body);

            let num = |k: &str, def: f64, lo: f64, hi: f64| -> f64 {
                args.get(k)
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(def)
                    .clamp(lo, hi)
            };

            match fn_name.as_str() {
                "ink_to_canvas" => ops.push(AxonOp::InkToCanvas {
                    paper_suppress: num("paper_suppress", 0.92, 0.0, 1.0),
                    line_dissolve: num("line_dissolve", 0.88, 0.0, 1.0),
                }),
                "domain_warp" => ops.push(AxonOp::DomainWarp {
                    amplitude: num("amplitude", 16.0, 0.0, 64.0),
                    frequency: num("frequency", 2.2, 0.2, 12.0),
                    swirl: num("swirl", 1.25, 0.0, 4.0),
                }),
                "flow_field_impasto" => ops.push(AxonOp::FlowFieldImpasto {
                    stroke_len: num("stroke_len", 14.0, 2.0, 32.0),
                    ridge: num("ridge", 0.85, 0.0, 1.5),
                    bristle_freq: num("bristle_freq", 1.35, 0.3, 4.0),
                    emboss: num("emboss", 0.72, 0.0, 1.5),
                }),
                "painterly_palette" => {
                    let mode_str = args
                        .get("mode")
                        .map(|s| s.as_str())
                        .unwrap_or("van_gogh_starry");
                    ops.push(AxonOp::PainterlyPalette {
                        mode: AxonPaletteMode::from_dsl(mode_str),
                        warmth: num("warmth", 0.68, -1.0, 2.0),
                        saturation: num("saturation", 1.35, 0.2, 2.5),
                    });
                }
                "spectral_interference" => ops.push(AxonOp::SpectralInterference {
                    cycles: num("cycles", 2.6, 0.2, 8.0),
                    rings: num("rings", 3.0, 0.2, 10.0),
                    chroma_shift: num("chroma_shift", 0.88, 0.0, 1.5),
                    prism: num("prism", 5.5, 0.0, 24.0),
                }),
                "biomech_relief" => ops.push(AxonOp::BiomechRelief {
                    rib_freq: num("rib_freq", 2.4, 0.3, 10.0),
                    specular: num("specular", 0.85, 0.0, 1.5),
                    metallic_tint: num("metallic_tint", 0.72, 0.0, 1.0),
                }),
                "impasto_sharpen" => ops.push(AxonOp::ImpastoSharpen {
                    amount: num("amount", 0.62, 0.0, 1.5),
                    contrast: num("contrast", 0.28, -0.5, 1.0),
                }),
                "blend_output" => ops.push(AxonOp::BlendOutput {
                    strength: num("strength", 1.0, 0.0, 1.0),
                }),
                _ => {}
            }
        }

        if ops.is_empty() {
            return None;
        }
        Some(AxonProgram::new(name, source.trim(), ops, compiled_by))
    }
}

fn parse_kv(body: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for part in body.split(',') {
        if let Some((k, v)) = part.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
            out.insert(key, val);
        }
    }
    out
}

/// Detects out-of-band artistic/procedural requests and derives compiled `AxonProgram` kernels.
pub struct AxonSynthesizer;

impl AxonSynthesizer {
    pub const CLOUD_DSL_SYSTEM_PROMPT: &'static str = "You are Russet's Axon Algorithm Compiler. Derive a standalone deterministic pixel-processing algorithm in Axon Kernel DSL (NO prompt text in output). Allowed operations ONLY:\n\
- ink_to_canvas(paper_suppress=0.0..1.0, line_dissolve=0.0..1.0);\n\
- domain_warp(amplitude=0..48, frequency=0.5..8.0, swirl=0.0..3.0);\n\
- flow_field_impasto(stroke_len=4..28, ridge=0.0..1.4, bristle_freq=0.5..3.0, emboss=0.0..1.2);\n\
- painterly_palette(mode=van_gogh_starry|van_gogh_lsd|giger_biomech|van_gogh_giger|watercolor_wash|ukiyo_woodblock|neon_cyberpunk|oil_impasto, warmth=-0.5..1.5, saturation=0.5..2.2);\n\
- spectral_interference(cycles=0.5..6.0, rings=0.5..8.0, chroma_shift=0.0..1.2, prism=0.0..16.0);\n\
- biomech_relief(rib_freq=0.5..8.0, specular=0.0..1.4, metallic_tint=0.0..1.0);\n\
- impasto_sharpen(amount=0.0..1.2, contrast=-0.2..0.8);\n\
- blend_output(strength=0.0..1.0);\n\
Return ONLY the kernel block, e.g.:\n\
kernel VanGogh_StarryImpasto_v1(strength = 1.0) {\n\
  ink_to_canvas(paper_suppress=0.95, line_dissolve=0.90);\n\
  flow_field_impasto(stroke_len=15.0, ridge=0.88, bristle_freq=1.35, emboss=0.78);\n\
  painterly_palette(mode=van_gogh_starry, warmth=0.72, saturation=1.42);\n\
  impasto_sharpen(amount=0.65, contrast=0.30);\n\
  blend_output(strength=1.0);\n\
}";

    pub fn requires_axon(prompt: &str) -> bool {
        let lower = prompt.to_ascii_lowercase();
        const TRIGGERS: &[&str] = &[
            "van gogh",
            "starry night",
            "giger",
            "biomech",
            "lsd",
            "psychedelic",
            "acid",
            "trippy",
            "kaleidoscope",
            "fractal",
            "impasto",
            "oil paint",
            "painting",
            "watercolor",
            "watercolour",
            "ukiyo",
            "woodblock",
            "impressionist",
            "monet",
            "picasso",
            "dali",
            "surreal",
            "stained glass",
            "cyberpunk",
            "vaporwave",
            "holographic",
            "iridescent",
            "mosaic",
            "look like",
            "style of",
            "combination of",
            "hybrid of",
            "axon",
            "algorithm",
            "turn this into",
            "make this look",
            "sketch to",
            "ink wash",
            "comic book",
            "pop art",
        ];
        TRIGGERS.iter().any(|t| lower.contains(t))
    }

    /// Derives a self-contained compiled `AxonProgram` locally (storing ONLY algorithm code, NEVER the prompt).
    pub fn derive_local(request: &str) -> AxonProgram {
        let lower = request.to_ascii_lowercase();
        let has_van_gogh =
            lower.contains("van gogh") || lower.contains("vangogh") || lower.contains("starry");
        let has_lsd = lower.contains("lsd")
            || lower.contains("psychedelic")
            || lower.contains("acid")
            || lower.contains("trippy")
            || lower.contains("kaleidoscope");
        let has_giger =
            lower.contains("giger") || lower.contains("biomech") || lower.contains("alien");
        let has_watercolor = lower.contains("watercolor") || lower.contains("watercolour");
        let has_woodblock = lower.contains("ukiyo") || lower.contains("woodblock");
        let has_cyberpunk =
            lower.contains("cyberpunk") || lower.contains("neon") || lower.contains("vaporwave");

        let (fallback_name, source) = if has_van_gogh && has_lsd {
            (
                "VanGogh_LSD_PsychedelicFlow_v1",
                "// Axon Compiled Kernel: VanGogh_LSD_PsychedelicFlow_v1\n\
                 // Derived once by AI · executes natively with 0 AI calls\n\
                 kernel VanGogh_LSD_PsychedelicFlow_v1(strength = 1.0) {\n\
                   ink_to_canvas(paper_suppress=0.96, line_dissolve=0.92);\n\
                   domain_warp(amplitude=15.0, frequency=2.3, swirl=1.45);\n\
                   flow_field_impasto(stroke_len=14.0, ridge=0.92, bristle_freq=1.45, emboss=0.82);\n\
                   painterly_palette(mode=van_gogh_lsd, warmth=0.72, saturation=1.68);\n\
                   spectral_interference(cycles=2.8, rings=3.4, chroma_shift=0.92, prism=6.0);\n\
                   impasto_sharpen(amount=0.72, contrast=0.34);\n\
                   blend_output(strength=1.0);\n\
                 }",
            )
        } else if has_van_gogh && has_giger {
            (
                "VanGogh_Giger_BiomechSwirl_v1",
                "// Axon Compiled Kernel: VanGogh_Giger_BiomechSwirl_v1\n\
                 // Derived once by AI · executes natively with 0 AI calls\n\
                 kernel VanGogh_Giger_BiomechSwirl_v1(strength = 1.0) {\n\
                   ink_to_canvas(paper_suppress=0.94, line_dissolve=0.88);\n\
                   flow_field_impasto(stroke_len=13.0, ridge=0.85, bristle_freq=1.55, emboss=0.88);\n\
                   biomech_relief(rib_freq=2.8, specular=0.92, metallic_tint=0.76);\n\
                   painterly_palette(mode=van_gogh_giger, warmth=0.22, saturation=1.18);\n\
                   impasto_sharpen(amount=0.74, contrast=0.38);\n\
                   blend_output(strength=1.0);\n\
                 }",
            )
        } else if has_van_gogh {
            (
                "VanGogh_StarryImpasto_FlowField_v1",
                "// Axon Compiled Kernel: VanGogh_StarryImpasto_FlowField_v1\n\
                 // Derived once by AI · executes natively with 0 AI calls\n\
                 kernel VanGogh_StarryImpasto_FlowField_v1(strength = 1.0) {\n\
                   ink_to_canvas(paper_suppress=0.96, line_dissolve=0.90);\n\
                   flow_field_impasto(stroke_len=15.0, ridge=0.88, bristle_freq=1.35, emboss=0.78);\n\
                   painterly_palette(mode=van_gogh_starry, warmth=0.72, saturation=1.42);\n\
                   impasto_sharpen(amount=0.64, contrast=0.28);\n\
                   blend_output(strength=1.0);\n\
                 }",
            )
        } else if has_lsd {
            (
                "LSD_SpectralHarmonic_Warp_v1",
                "// Axon Compiled Kernel: LSD_SpectralHarmonic_Warp_v1\n\
                 // Derived once by AI · executes natively with 0 AI calls\n\
                 kernel LSD_SpectralHarmonic_Warp_v1(strength = 1.0) {\n\
                   ink_to_canvas(paper_suppress=0.90, line_dissolve=0.85);\n\
                   domain_warp(amplitude=18.0, frequency=2.8, swirl=1.60);\n\
                   flow_field_impasto(stroke_len=12.0, ridge=0.75, bristle_freq=1.40, emboss=0.65);\n\
                   painterly_palette(mode=van_gogh_lsd, warmth=0.65, saturation=1.75);\n\
                   spectral_interference(cycles=3.1, rings=3.8, chroma_shift=0.96, prism=6.5);\n\
                   impasto_sharpen(amount=0.68, contrast=0.32);\n\
                   blend_output(strength=1.0);\n\
                 }",
            )
        } else if has_giger {
            (
                "Giger_Biomechanical_Chitin_v1",
                "// Axon Compiled Kernel: Giger_Biomechanical_Chitin_v1\n\
                 // Derived once by AI · executes natively with 0 AI calls\n\
                 kernel Giger_Biomechanical_Chitin_v1(strength = 1.0) {\n\
                   ink_to_canvas(paper_suppress=0.88, line_dissolve=0.82);\n\
                   biomech_relief(rib_freq=3.4, specular=0.96, metallic_tint=0.85);\n\
                   painterly_palette(mode=giger_biomech, warmth=-0.15, saturation=0.78);\n\
                   impasto_sharpen(amount=0.78, contrast=0.40);\n\
                   blend_output(strength=1.0);\n\
                 }",
            )
        } else if has_watercolor {
            (
                "Watercolor_PigmentBleed_v1",
                "// Axon Compiled Kernel: Watercolor_PigmentBleed_v1\n\
                 // Derived once by AI · executes natively with 0 AI calls\n\
                 kernel Watercolor_PigmentBleed_v1(strength = 1.0) {\n\
                   ink_to_canvas(paper_suppress=0.45, line_dissolve=0.75);\n\
                   flow_field_impasto(stroke_len=18.0, ridge=0.35, bristle_freq=0.85, emboss=0.22);\n\
                   painterly_palette(mode=watercolor_wash, warmth=0.55, saturation=1.28);\n\
                   impasto_sharpen(amount=0.32, contrast=0.14);\n\
                   blend_output(strength=1.0);\n\
                 }",
            )
        } else if has_woodblock {
            (
                "Ukiyo_WoodblockPrint_v1",
                "// Axon Compiled Kernel: Ukiyo_WoodblockPrint_v1\n\
                 // Derived once by AI · executes natively with 0 AI calls\n\
                 kernel Ukiyo_WoodblockPrint_v1(strength = 1.0) {\n\
                   ink_to_canvas(paper_suppress=0.72, line_dissolve=0.86);\n\
                   flow_field_impasto(stroke_len=10.0, ridge=0.60, bristle_freq=1.10, emboss=0.45);\n\
                   painterly_palette(mode=ukiyo_woodblock, warmth=0.62, saturation=1.30);\n\
                   impasto_sharpen(amount=0.76, contrast=0.36);\n\
                   blend_output(strength=1.0);\n\
                 }",
            )
        } else if has_cyberpunk {
            (
                "Cyberpunk_NeonFlow_v1",
                "// Axon Compiled Kernel: Cyberpunk_NeonFlow_v1\n\
                 // Derived once by AI · executes natively with 0 AI calls\n\
                 kernel Cyberpunk_NeonFlow_v1(strength = 1.0) {\n\
                   ink_to_canvas(paper_suppress=0.92, line_dissolve=0.85);\n\
                   flow_field_impasto(stroke_len=11.0, ridge=0.70, bristle_freq=1.30, emboss=0.60);\n\
                   painterly_palette(mode=neon_cyberpunk, warmth=-0.20, saturation=1.65);\n\
                   spectral_interference(cycles=1.4, rings=1.8, chroma_shift=0.55, prism=4.0);\n\
                   impasto_sharpen(amount=0.74, contrast=0.36);\n\
                   blend_output(strength=1.0);\n\
                 }",
            )
        } else {
            (
                "Axon_Painterly_Impasto_v1",
                "// Axon Compiled Kernel: Axon_Painterly_Impasto_v1\n\
                 // Derived once by AI · executes natively with 0 AI calls\n\
                 kernel Axon_Painterly_Impasto_v1(strength = 1.0) {\n\
                   ink_to_canvas(paper_suppress=0.85, line_dissolve=0.80);\n\
                   flow_field_impasto(stroke_len=13.0, ridge=0.78, bristle_freq=1.25, emboss=0.65);\n\
                   painterly_palette(mode=oil_impasto, warmth=0.50, saturation=1.35);\n\
                   impasto_sharpen(amount=0.58, contrast=0.25);\n\
                   blend_output(strength=1.0);\n\
                 }",
            )
        };

        AxonCompiler::compile(source, fallback_name, "Axon Local AI Compiler")
            .expect("built-in Axon kernel always compiles")
    }
}

/// Native multi-core parallel Pixel VM for compiled `AxonProgram` objects (0 AI calls on run).
pub struct AxonVirtualMachine;

impl AxonVirtualMachine {
    /// Fast downscaled live preview renderer (max dimension `max_side` px).
    pub fn render_preview(
        program: &AxonProgram,
        source: &Surface,
        strength_override: Option<f64>,
        max_side: usize,
    ) -> Result<Surface, String> {
        let w = source.width() as usize;
        let h = source.height() as usize;
        if w == 0 || h == 0 {
            return Ok(source.clone());
        }
        let scale = (max_side as f64 / w.max(h).max(1) as f64).min(1.0);
        let pw = ((w as f64 * scale).round() as usize).max(16);
        let ph = ((h as f64 * scale).round() as usize).max(16);

        let src_rgba = source.to_rgba8_vec();
        let small_rgba = if pw == w && ph == h {
            src_rgba
        } else {
            let mut ds = vec![0u8; pw * ph * 4];
            for y in 0..ph {
                let sy = ((y * h) / ph).min(h - 1);
                for x in 0..pw {
                    let sx = ((x * w) / pw).min(w - 1);
                    let si = (sy * w + sx) * 4;
                    let di = (y * pw + x) * 4;
                    ds[di..di + 4].copy_from_slice(&src_rgba[si..si + 4]);
                }
            }
            ds
        };
        let mut buf: Vec<[f32; 4]> = small_rgba
            .chunks_exact(4)
            .map(|c| {
                [
                    c[0] as f32 / 255.0,
                    c[1] as f32 / 255.0,
                    c[2] as f32 / 255.0,
                    c[3] as f32 / 255.0,
                ]
            })
            .collect();
        Self::execute_in_place(program, &mut buf, pw, ph, strength_override);
        let out_rgba: Vec<u8> = buf
            .iter()
            .flat_map(|p| {
                [
                    (p[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (p[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (p[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (p[3].clamp(0.0, 1.0) * 255.0).round() as u8,
                ]
            })
            .collect();
        Surface::from_rgba8(pw as u32, ph as u32, out_rgba).map_err(|e| e.to_string())
    }

    /// Full-resolution parallel execution returning a new `Surface` with matching depth.
    pub fn execute(
        program: &AxonProgram,
        source: &Surface,
        strength_override: Option<f64>,
    ) -> Result<Surface, String> {
        let w = source.width() as usize;
        let h = source.height() as usize;
        if w == 0 || h == 0 {
            return Ok(source.clone());
        }
        let src_rgba = source.to_rgba8_vec();
        let mut buf: Vec<[f32; 4]> = src_rgba
            .chunks_exact(4)
            .map(|c| {
                [
                    c[0] as f32 / 255.0,
                    c[1] as f32 / 255.0,
                    c[2] as f32 / 255.0,
                    c[3] as f32 / 255.0,
                ]
            })
            .collect();
        Self::execute_in_place(program, &mut buf, w, h, strength_override);
        let out_rgba: Vec<u8> = buf
            .iter()
            .flat_map(|p| {
                [
                    (p[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (p[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (p[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (p[3].clamp(0.0, 1.0) * 255.0).round() as u8,
                ]
            })
            .collect();
        let out_surface = Surface::from_rgba8(source.width(), source.height(), out_rgba)
            .map_err(|e| e.to_string())?;
        Ok(match source.depth() {
            PixelDepth::U8 => out_surface,
            d => out_surface.converted(d, source.color_encoding()),
        })
    }

    /// Executes `program` directly on normalized `[f32; 4]` RGBA pixel buffer (shared by FlowchartExecutor).
    pub fn execute_in_place(
        program: &AxonProgram,
        buf: &mut [[f32; 4]],
        w: usize,
        h: usize,
        strength_override: Option<f64>,
    ) {
        let n = w * h;
        if n == 0 || buf.len() < n {
            return;
        }

        let mut orig_r = vec![0.0f32; n];
        let mut orig_g = vec![0.0f32; n];
        let mut orig_b = vec![0.0f32; n];
        let mut lum = vec![0.0f32; n];
        let mut ink = vec![0.0f32; n];
        let mut sat = vec![0.0f32; n];

        for i in 0..n {
            let r = buf[i][0];
            let g = buf[i][1];
            let b = buf[i][2];
            orig_r[i] = r;
            orig_g[i] = g;
            orig_b[i] = b;
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            lum[i] = l;
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            sat[i] = mx - mn;
            let dark_score = ((0.76 - l) / 0.56).max(0.0);
            ink[i] = (dark_score * dark_score * 1.45).min(1.0);
        }

        let step = (n / 4096).max(1);
        let mut light_count = 0usize;
        let mut sample_total = 0usize;
        for i in (0..n).step_by(step) {
            sample_total += 1;
            if lum[i] > 0.72 && sat[i] < 0.22 {
                light_count += 1;
            }
        }
        let is_sketch = (light_count as f64 / sample_total.max(1) as f64) > 0.45;

        let min_dim = w.min(h).max(1);
        let density_radius = (min_dim / 36).clamp(4, 42);
        let tensor_radius = (min_dim / 52).clamp(3, 28);
        let ink_density = fast_box_blur(&ink, w, h, density_radius);
        let fine_density = fast_box_blur(&ink, w, h, (density_radius / 3).max(2));
        let smooth_lum = fast_box_blur(&lum, w, h, (min_dim / 480).max(1));

        let mut jxx = vec![0.0f32; n];
        let mut jxy = vec![0.0f32; n];
        let mut jyy = vec![0.0f32; n];

        jxx.par_chunks_mut(w)
            .zip(jxy.par_chunks_mut(w))
            .zip(jyy.par_chunks_mut(w))
            .enumerate()
            .for_each(|(y, ((rxx, rxy), ryy))| {
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(h - 1);
                let row = y * w;
                for x in 0..w {
                    let xm = x.saturating_sub(1);
                    let xp = (x + 1).min(w - 1);
                    let gx = (smooth_lum[ym * w + xp]
                        + 2.0 * smooth_lum[row + xp]
                        + smooth_lum[yp * w + xp])
                        - (smooth_lum[ym * w + xm]
                            + 2.0 * smooth_lum[row + xm]
                            + smooth_lum[yp * w + xm]);
                    let gy = (smooth_lum[yp * w + xm]
                        + 2.0 * smooth_lum[yp * w + x]
                        + smooth_lum[yp * w + xp])
                        - (smooth_lum[ym * w + xm]
                            + 2.0 * smooth_lum[ym * w + x]
                            + smooth_lum[ym * w + xp]);
                    let weight = if is_sketch && lum[row + x] > 0.72 && gy.abs() > gx.abs() * 2.5 {
                        0.08
                    } else {
                        1.0
                    };
                    rxx[x] = gx * gx * weight;
                    rxy[x] = gx * gy * weight;
                    ryy[x] = gy * gy * weight;
                }
            });

        let s_jxx = fast_box_blur(&jxx, w, h, tensor_radius);
        let s_jxy = fast_box_blur(&jxy, w, h, tensor_radius);
        let s_jyy = fast_box_blur(&jyy, w, h, tensor_radius);

        // Continuous doubled-angle orientation (zero pi sign-flip branch cuts!)
        let mut tx = vec![1.0f32; n];
        let mut ty = vec![0.0f32; n];
        let mut coherence = vec![0.0f32; n];
        let mut smooth_angle = vec![0.0f32; n];
        let mut dir_cos2 = vec![1.0f32; n];
        let mut dir_sin2 = vec![0.0f32; n];

        tx.par_chunks_mut(w)
            .zip(ty.par_chunks_mut(w))
            .zip(coherence.par_chunks_mut(w))
            .zip(smooth_angle.par_chunks_mut(w))
            .zip(dir_cos2.par_chunks_mut(w))
            .zip(dir_sin2.par_chunks_mut(w))
            .enumerate()
            .for_each(|(y, (((((rtx, rty), rcoh), rang), rc2), rs2))| {
                let row = y * w;
                let fy = y as f32 / h.max(1) as f32;
                for x in 0..w {
                    let idx = row + x;
                    let fx = x as f32 / w.max(1) as f32;
                    let a = s_jxx[idx];
                    let b = s_jxy[idx];
                    let c = s_jyy[idx];
                    let trace = a + c;
                    let disc = ((a - c) * (a - c) + 4.0 * b * b).max(0.0).sqrt();
                    let raw2 = (2.0 * b).atan2(a - c) + PI;
                    let fallback =
                        (fx * 5.2 + fy * 2.8).sin() * 0.72 + (fy * 4.2 - fx * 3.4).cos() * 0.38;
                    let coh = if trace > 1e-5 {
                        (disc / (trace + 1e-5)).min(1.0)
                    } else {
                        0.0
                    };
                    let energy = (trace.sqrt() * 3.2).min(1.0);
                    let c2 = raw2.cos() * energy + (2.0 * fallback).cos() * (1.0 - energy);
                    let s2 = raw2.sin() * energy + (2.0 * fallback).sin() * (1.0 - energy);
                    let len2 = (c2 * c2 + s2 * s2).sqrt().max(1e-4);
                    let nc2 = c2 / len2;
                    let ns2 = s2 / len2;
                    rc2[x] = nc2;
                    rs2[x] = ns2;
                    let half = 0.5 * ns2.atan2(nc2);
                    rtx[x] = half.cos();
                    rty[x] = half.sin();
                    rcoh[x] = coh;
                    rang[x] = 0.5 + 0.5 * nc2;
                }
            });

        let wide_radius = (min_dim / 24).clamp(8, 54);
        let avg_c2 = fast_box_blur(&dir_cos2, w, h, wide_radius);
        let avg_s2 = fast_box_blur(&dir_sin2, w, h, wide_radius);
        let mut star_raw = vec![0.0f32; n];
        star_raw.par_chunks_mut(w).enumerate().for_each(|(y, rsf)| {
            let row = y * w;
            for (x, slot) in rsf.iter_mut().enumerate().take(w) {
                let i = row + x;
                let r_len = (avg_c2[i] * avg_c2[i] + avg_s2[i] * avg_s2[i]).sqrt();
                let isotropy = (1.0 - r_len).max(0.0);
                let stroke_presence =
                    ((fine_density[i] * 2.6 + ink_density[i] * 1.4) - 0.14).clamp(0.0, 1.0);
                let local_iso = (1.0 - coherence[i] * 0.72).max(0.0);
                *slot = (isotropy * local_iso * stroke_presence * 2.4).min(1.0);
            }
        });
        let vortex_field = fast_box_blur(&star_raw, w, h, (density_radius / 2).max(4));
        let angle_field = fast_box_blur(&smooth_angle, w, h, (tensor_radius / 2).max(3));

        let mut cur_r = orig_r.clone();
        let mut cur_g = orig_g.clone();
        let mut cur_b = orig_b.clone();
        let mut ridge_field = vec![0.0f32; n];
        let mut active_strength = strength_override.unwrap_or(1.0);

        for op in &program.ops {
            match *op {
                AxonOp::InkToCanvas {
                    paper_suppress,
                    line_dissolve,
                } => {
                    let ps = paper_suppress as f32;
                    let ld = line_dissolve as f32;
                    cur_r
                        .par_chunks_mut(w)
                        .zip(cur_g.par_chunks_mut(w))
                        .zip(cur_b.par_chunks_mut(w))
                        .enumerate()
                        .for_each(|(y, ((rr, rg), rb))| {
                            let row = y * w;
                            let fy = y as f32 / h.max(1) as f32;
                            for x in 0..w {
                                let i = row + x;
                                let fx = x as f32 / w.max(1) as f32;
                                if is_sketch {
                                    let is_ruled = lum[i] > 0.70 && ink[i] < 0.14;
                                    let clean_ink = if is_ruled {
                                        ink[i] * (1.0 - ld)
                                    } else {
                                        ink[i]
                                    };
                                    let base_r = 0.09 + 0.14 * (1.0 - fy) + 0.12 * vortex_field[i];
                                    let base_g = 0.16 + 0.18 * (1.0 - fy) + 0.16 * vortex_field[i];
                                    let base_b = 0.36
                                        + 0.28 * (1.0 - fy * 0.65)
                                        + 0.10 * (fx * 9.0 + fy * 4.0).sin();
                                    let stroke_keep = (clean_ink * 1.15).min(1.0);
                                    let pr = base_r * (1.0 - stroke_keep * 0.72)
                                        + rr[x] * stroke_keep * 0.55;
                                    let pg = base_g * (1.0 - stroke_keep * 0.72)
                                        + rg[x] * stroke_keep * 0.55;
                                    let pb = base_b * (1.0 - stroke_keep * 0.62)
                                        + rb[x] * stroke_keep * 0.68;
                                    rr[x] = rr[x] * (1.0 - ps) + pr * ps;
                                    rg[x] = rg[x] * (1.0 - ps) + pg * ps;
                                    rb[x] = rb[x] * (1.0 - ps) + pb * ps;
                                } else {
                                    let boost = 1.0 + ps * 0.12;
                                    rr[x] = ((rr[x] - 0.5) * boost + 0.5).clamp(0.0, 1.0);
                                    rg[x] = ((rg[x] - 0.5) * boost + 0.5).clamp(0.0, 1.0);
                                    rb[x] = ((rb[x] - 0.5) * boost + 0.5).clamp(0.0, 1.0);
                                }
                            }
                        });
                }

                AxonOp::DomainWarp {
                    amplitude,
                    frequency,
                    swirl,
                } => {
                    let amp_px = amplitude as f32 * min_dim as f32 / 1400.0;
                    let freq = frequency as f32 * 4.2;
                    let sw = swirl as f32;
                    let src_r = cur_r.clone();
                    let src_g = cur_g.clone();
                    let src_b = cur_b.clone();
                    let src_ink = ink.clone();
                    let mut new_ink = vec![0.0f32; n];
                    cur_r
                        .par_chunks_mut(w)
                        .zip(cur_g.par_chunks_mut(w))
                        .zip(cur_b.par_chunks_mut(w))
                        .zip(new_ink.par_chunks_mut(w))
                        .enumerate()
                        .for_each(|(y, (((rr, rg), rb), rni))| {
                            let row = y * w;
                            let fy = y as f32 / h.max(1) as f32;
                            for x in 0..w {
                                let i = row + x;
                                let fx = x as f32 / w.max(1) as f32;
                                let wave_x = (fy * freq + angle_field[i] * sw * 2.2).sin()
                                    + 0.5 * (fx * freq * 0.8 - fy * freq * 0.6).cos();
                                let wave_y = (fx * freq + vortex_field[i] * 3.5).cos()
                                    + 0.5 * (fy * freq * 0.9 + fx * freq * 0.5).sin();
                                let dx = wave_x * amp_px * (0.55 + 0.75 * vortex_field[i]);
                                let dy = wave_y * amp_px * (0.55 + 0.75 * vortex_field[i]);
                                let sx = ((x as f32 + dx).round() as isize).clamp(0, w as isize - 1)
                                    as usize;
                                let sy = ((y as f32 + dy).round() as isize).clamp(0, h as isize - 1)
                                    as usize;
                                let si = sy * w + sx;
                                rr[x] = src_r[si];
                                rg[x] = src_g[si];
                                rb[x] = src_b[si];
                                rni[x] = src_ink[si];
                            }
                        });
                    ink = new_ink;
                }

                AxonOp::FlowFieldImpasto {
                    stroke_len,
                    ridge,
                    bristle_freq,
                    emboss,
                } => {
                    let steps = ((stroke_len * 0.5).round() as usize).clamp(3, 10);
                    let step_px =
                        (stroke_len as f32 * min_dim as f32 / 960.0 / steps as f32).max(1.0);
                    let r_str = ridge as f32;
                    let b_freq = bristle_freq as f32 * 0.34 * (900.0 / min_dim.max(240) as f32);
                    let emb = emboss as f32;
                    let src_r = cur_r.clone();
                    let src_g = cur_g.clone();
                    let src_b = cur_b.clone();

                    cur_r
                        .par_chunks_mut(w)
                        .zip(cur_g.par_chunks_mut(w))
                        .zip(cur_b.par_chunks_mut(w))
                        .zip(ridge_field.par_chunks_mut(w))
                        .enumerate()
                        .for_each(|(y, (((rr, rg), rb), rrdg))| {
                            let row = y * w;
                            for x in 0..w {
                                let i = row + x;
                                let mut acc_r = src_r[i] * 1.5;
                                let mut acc_g = src_g[i] * 1.5;
                                let mut acc_b = src_b[i] * 1.5;
                                let mut w_sum = 1.5f32;

                                for dir in [-1.0f32, 1.0f32] {
                                    let mut px = x as f32;
                                    let mut py = y as f32;
                                    for s in 1..=steps {
                                        let ix =
                                            (px.round() as isize).clamp(0, w as isize - 1) as usize;
                                        let iy =
                                            (py.round() as isize).clamp(0, h as isize - 1) as usize;
                                        let ii = iy * w + ix;
                                        px += tx[ii] * step_px * dir;
                                        py += ty[ii] * step_px * dir;
                                        let sx =
                                            (px.round() as isize).clamp(0, w as isize - 1) as usize;
                                        let sy =
                                            (py.round() as isize).clamp(0, h as isize - 1) as usize;
                                        let si = sy * w + sx;
                                        let wt = 1.0 - s as f32 / (steps + 1) as f32;
                                        acc_r += src_r[si] * wt;
                                        acc_g += src_g[si] * wt;
                                        acc_b += src_b[si] * wt;
                                        w_sum += wt;
                                    }
                                }

                                let nx = -ty[i];
                                let ny = tx[i];
                                let along = x as f32 * tx[i] + y as f32 * ty[i];
                                let across = x as f32 * nx + y as f32 * ny;
                                let dab_phase = (along * b_freq * 0.42
                                    + hash_2d((across * 0.14) as i64, (along * 0.04) as i64) * TAU)
                                    .sin();
                                let bristle = (across * b_freq * 2.15 + dab_phase * 1.4).sin();
                                let ridge_val = (bristle * 0.62 + dab_phase * 0.38) * r_str;
                                rrdg[x] = ridge_val;

                                let light = ridge_val * emb * 0.18;
                                rr[x] = (acc_r / w_sum + light).clamp(0.0, 1.0);
                                rg[x] = (acc_g / w_sum + light * 0.96).clamp(0.0, 1.0);
                                rb[x] = (acc_b / w_sum + light * 0.88).clamp(0.0, 1.0);
                            }
                        });
                }

                AxonOp::PainterlyPalette {
                    mode,
                    warmth,
                    saturation,
                } => {
                    let warm = warmth as f32;
                    let sat_mul = saturation as f32;
                    cur_r
                        .par_chunks_mut(w)
                        .zip(cur_g.par_chunks_mut(w))
                        .zip(cur_b.par_chunks_mut(w))
                        .enumerate()
                        .for_each(|(y, ((rr, rg), rb))| {
                            let row = y * w;
                            let fy = y as f32 / h.max(1) as f32;
                            for x in 0..w {
                                let i = row + x;
                                let fx = x as f32 / w.max(1) as f32;
                                let k = ink[i];
                                let dens = ink_density[i];
                                let fine = fine_density[i];
                                let vort = vortex_field[i];
                                let rdg = ridge_field[i];
                                let coh = coherence[i];
                                let ang = angle_field[i];

                                let (mut r, mut g, mut b);

                                match mode {
                                    AxonPaletteMode::VanGoghStarry => {
                                        let sky_mask = ((0.76 - fy) / 0.24).clamp(0.0, 1.0);
                                        let cypress_mask = ((dens - 0.24) * 3.0).clamp(0.0, 1.0)
                                            * ((fy - 0.34) * 2.5).clamp(0.0, 1.0);
                                        let hill_mask = ((fy - 0.64) / 0.14).clamp(0.0, 1.0)
                                            * (1.0 - cypress_mask);
                                        let village_mask = ((fy - 0.75) / 0.11).clamp(0.0, 1.0)
                                            * (1.0 - cypress_mask);
                                        let star_glow = ((vort * 2.65 - 0.24)
                                            * sky_mask
                                            * (1.0 - cypress_mask))
                                            .clamp(0.0, 1.0);
                                        let swirl_ribbon = ((fine * 1.35 + coh * 0.55)
                                            * sky_mask
                                            * (1.0 - cypress_mask))
                                            .clamp(0.0, 1.0);
                                        let dab_lift = rdg.max(0.0) * 0.26;
                                        let dab_shade = (-rdg).max(0.0) * 0.14;

                                        let mut pr = 0.05 + 0.11 * swirl_ribbon + dab_lift * 0.55
                                            - dab_shade * 0.25;
                                        let mut pg = 0.16 + 0.26 * swirl_ribbon + dab_lift * 0.78
                                            - dab_shade * 0.25;
                                        let mut pb = 0.40 + 0.36 * swirl_ribbon + dab_lift * 0.92
                                            - dab_shade * 0.20;

                                        let ribbon_mix = (k * 0.52 + swirl_ribbon * 0.50).min(1.0)
                                            * sky_mask
                                            * (1.0 - cypress_mask);
                                        let ribbon_wave =
                                            0.5 + 0.5 * (fx * 11.0 + fy * 7.5 + ang * 4.0).sin();
                                        let cream_stroke = (rdg - 0.15).max(0.0) * 0.42;
                                        pr = pr * (1.0 - ribbon_mix * 0.50)
                                            + (0.22 + 0.36 * ribbon_wave + cream_stroke)
                                                * ribbon_mix
                                                * 0.50;
                                        pg = pg * (1.0 - ribbon_mix * 0.50)
                                            + (0.46 + 0.34 * ribbon_wave + cream_stroke)
                                                * ribbon_mix
                                                * 0.50;
                                        pb = pb * (1.0 - ribbon_mix * 0.50)
                                            + (0.74 + 0.22 * ribbon_wave + cream_stroke * 0.7)
                                                * ribbon_mix
                                                * 0.50;

                                        let gold_mix =
                                            (star_glow * (0.90 + 0.35 * rdg.max(0.0))).min(1.0);
                                        let hot_core = (star_glow * star_glow * 1.95).min(1.0);
                                        let gold_r = 0.98 + 0.02 * hot_core;
                                        let gold_g = 0.76 + 0.22 * hot_core;
                                        let gold_b = 0.12 + 0.54 * hot_core;
                                        pr = pr * (1.0 - gold_mix) + gold_r * gold_mix;
                                        pg = pg * (1.0 - gold_mix) + gold_g * gold_mix;
                                        pb = pb * (1.0 - gold_mix) + gold_b * gold_mix;

                                        if hill_mask > 0.01 {
                                            let hill_r =
                                                0.07 + 0.09 * rdg.max(0.0) + 0.05 * (1.0 - k);
                                            let hill_g =
                                                0.13 + 0.11 * rdg.max(0.0) + 0.06 * (1.0 - k);
                                            let hill_b =
                                                0.26 + 0.14 * rdg.max(0.0) + 0.08 * (1.0 - k);
                                            let hm = hill_mask * 0.75;
                                            pr = pr * (1.0 - hm) + hill_r * hm;
                                            pg = pg * (1.0 - hm) + hill_g * hm;
                                            pb = pb * (1.0 - hm) + hill_b * hm;
                                        }

                                        if cypress_mask > 0.01 {
                                            let cyp_r =
                                                0.08 + 0.12 * rdg.max(0.0) + 0.06 * (1.0 - k);
                                            let cyp_g =
                                                0.13 + 0.15 * rdg.max(0.0) + 0.06 * (1.0 - k);
                                            let cyp_b =
                                                0.10 + 0.09 * rdg.max(0.0) + 0.06 * (1.0 - k);
                                            pr = pr * (1.0 - cypress_mask) + cyp_r * cypress_mask;
                                            pg = pg * (1.0 - cypress_mask) + cyp_g * cypress_mask;
                                            pb = pb * (1.0 - cypress_mask) + cyp_b * cypress_mask;
                                        }

                                        if village_mask > 0.01 {
                                            let win_glow =
                                                ((0.32 - k) * 1.5 * fine * 2.4).clamp(0.0, 1.0);
                                            let vil_r = 0.14 + 0.14 * (1.0 - k) + 0.80 * win_glow;
                                            let vil_g = 0.18 + 0.14 * (1.0 - k) + 0.60 * win_glow;
                                            let vil_b = 0.28 + 0.16 * (1.0 - k) - 0.10 * win_glow;
                                            pr = pr * (1.0 - village_mask) + vil_r * village_mask;
                                            pg = pg * (1.0 - village_mask) + vil_g * village_mask;
                                            pb = pb * (1.0 - village_mask) + vil_b * village_mask;
                                        }

                                        let contour =
                                            (k * 0.56 * (1.0 - star_glow * 0.60)).min(0.68);
                                        r = pr * (1.0 - contour) + 0.04 * contour;
                                        g = pg * (1.0 - contour) + 0.08 * contour;
                                        b = pb * (1.0 - contour) + 0.20 * contour;

                                        if !is_sketch {
                                            r = rr[x] * 0.45 + r * 0.55;
                                            g = rg[x] * 0.45 + g * 0.55;
                                            b = rb[x] * 0.45 + b * 0.55;
                                        }
                                    }

                                    AxonPaletteMode::VanGoghLsd => {
                                        let src_luma =
                                            0.2126 * rr[x] + 0.7152 * rg[x] + 0.0722 * rb[x];
                                        let sky_mask = ((0.76 - fy) / 0.22).clamp(0.0, 1.0);
                                        let cypress_mask = ((dens - 0.24) * 3.0).clamp(0.0, 1.0)
                                            * ((fy - 0.34) * 2.5).clamp(0.0, 1.0);
                                        let village_mask = ((fy - 0.75) / 0.11).clamp(0.0, 1.0)
                                            * (1.0 - cypress_mask);
                                        let star_pulse = ((vort * 2.75 - 0.20)
                                            * sky_mask
                                            * (1.0 - cypress_mask))
                                            .clamp(0.0, 1.0);

                                        let flow_phase = fx * 5.2 - fy * 4.4
                                            + ang * 4.6
                                            + vort * 7.2
                                            + src_luma * 2.2;
                                        let mut pr =
                                            0.44 + 0.48 * flow_phase.sin() + rdg.max(0.0) * 0.16;
                                        let mut pg = 0.34
                                            + 0.46 * (flow_phase + 2.094).sin()
                                            + rdg.max(0.0) * 0.14;
                                        let mut pb = 0.58
                                            + 0.40 * (flow_phase + 4.188).sin()
                                            + rdg.max(0.0) * 0.16;

                                        if star_pulse > 0.01 {
                                            let ring_wave =
                                                0.5 + 0.5 * (vort * 26.0 - fy * 8.0).sin();
                                            let hr = 1.00;
                                            let hg = 0.35 + 0.62 * ring_wave;
                                            let hb = 0.88 - 0.74 * ring_wave;
                                            pr = pr * (1.0 - star_pulse) + hr * star_pulse;
                                            pg = pg * (1.0 - star_pulse) + hg * star_pulse;
                                            pb = pb * (1.0 - star_pulse) + hb * star_pulse;
                                        }

                                        if cypress_mask > 0.01 {
                                            let cr = 0.14 + 0.24 * rdg.max(0.0);
                                            let cg = 0.06 + 0.36 * rdg.max(0.0) + 0.16 * (1.0 - k);
                                            let cb = 0.24 + 0.32 * rdg.max(0.0);
                                            pr = pr * (1.0 - cypress_mask) + cr * cypress_mask;
                                            pg = pg * (1.0 - cypress_mask) + cg * cypress_mask;
                                            pb = pb * (1.0 - cypress_mask) + cb * cypress_mask;
                                        }

                                        if village_mask > 0.01 {
                                            let win_glow =
                                                ((0.34 - k) * 1.5 * fine * 2.4).clamp(0.0, 1.0);
                                            let vr = 0.22 + 0.76 * win_glow;
                                            let vg = 0.10 + 0.86 * win_glow;
                                            let vb = 0.44 + 0.32 * (1.0 - win_glow);
                                            pr = pr * (1.0 - village_mask) + vr * village_mask;
                                            pg = pg * (1.0 - village_mask) + vg * village_mask;
                                            pb = pb * (1.0 - village_mask) + vb * village_mask;
                                        }

                                        let edge_dark = if is_sketch {
                                            (k * 0.68 * (1.0 - star_pulse * 0.55)).min(0.76)
                                        } else {
                                            ((0.42 - src_luma) * 1.45).clamp(0.0, 0.58)
                                        };
                                        r = pr * (1.0 - edge_dark) + 0.10 * edge_dark;
                                        g = pg * (1.0 - edge_dark) + 0.02 * edge_dark;
                                        b = pb * (1.0 - edge_dark) + 0.26 * edge_dark;
                                    }

                                    AxonPaletteMode::GigerBiomech => {
                                        let base_l =
                                            (0.12 + (1.0 - k) * 0.52 + rdg * 0.28).clamp(0.0, 1.0);
                                        r = base_l * 0.82;
                                        g = base_l * 0.90;
                                        b = base_l * 0.96;
                                    }

                                    AxonPaletteMode::VanGoghGiger => {
                                        let star_spark = (vort * 2.4 - 0.38).clamp(0.0, 1.0);
                                        let metal_l =
                                            (0.10 + (1.0 - k) * 0.46 + rdg * 0.32).clamp(0.0, 1.0);
                                        r = metal_l * 0.68 + star_spark * 0.78;
                                        g = metal_l * 0.82 + star_spark * 0.58;
                                        b = metal_l * 0.98 + star_spark * 0.10;
                                    }

                                    AxonPaletteMode::WatercolorWash => {
                                        let wr =
                                            0.92 - k * 0.55 + 0.18 * (fx * 6.0 + fy * 3.0).sin();
                                        let wg =
                                            0.90 - k * 0.42 + 0.12 * (fx * 5.0 - fy * 4.0).cos();
                                        let wb = 0.94 - k * 0.22 + 0.15 * vort;
                                        r = if is_sketch {
                                            wr
                                        } else {
                                            rr[x] * 0.65 + wr * 0.35
                                        };
                                        g = if is_sketch {
                                            wg
                                        } else {
                                            rg[x] * 0.65 + wg * 0.35
                                        };
                                        b = if is_sketch {
                                            wb
                                        } else {
                                            rb[x] * 0.65 + wb * 0.35
                                        };
                                    }

                                    AxonPaletteMode::UkiyoWoodblock => {
                                        let prussian = 1.0 - (fy * 1.25).min(1.0);
                                        r = (0.88 - k * 0.78) * (0.45 + 0.55 * (1.0 - prussian));
                                        g = (0.84 - k * 0.70) * (0.55 + 0.35 * (1.0 - prussian));
                                        b = (0.76 - k * 0.42) + 0.22 * prussian;
                                    }

                                    AxonPaletteMode::NeonCyberpunk => {
                                        let glow = (k * 1.35 + vort * 0.75).min(1.0);
                                        r = 0.06
                                            + 0.88
                                                * glow
                                                * (0.5 + 0.5 * (fx * 8.0 + fy * 4.0).sin());
                                        g = 0.04
                                            + 0.78
                                                * glow
                                                * (0.5 + 0.5 * (fy * 9.0 - fx * 3.0).cos());
                                        b = 0.16 + 0.84 * glow;
                                    }

                                    AxonPaletteMode::OilImpasto => {
                                        r = (rr[x] + rdg * 0.18).clamp(0.0, 1.0);
                                        g = (rg[x] + rdg * 0.16).clamp(0.0, 1.0);
                                        b = (rb[x] + rdg * 0.14).clamp(0.0, 1.0);
                                    }
                                }

                                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                                r = luma + (r - luma) * sat_mul + warm * 0.045;
                                g = luma + (g - luma) * sat_mul + warm * 0.015;
                                b = luma + (b - luma) * sat_mul - warm * 0.030;
                                rr[x] = r.clamp(0.0, 1.0);
                                rg[x] = g.clamp(0.0, 1.0);
                                rb[x] = b.clamp(0.0, 1.0);
                            }
                        });
                }

                AxonOp::SpectralInterference {
                    cycles,
                    rings,
                    chroma_shift,
                    prism,
                } => {
                    let cyc = cycles as f32 * TAU;
                    let rng = rings as f32 * 14.0;
                    let c_shift = chroma_shift as f32;
                    let p_px = prism as f32 * min_dim as f32 / 900.0;
                    let src_r = cur_r.clone();
                    let src_g = cur_g.clone();
                    let src_b = cur_b.clone();

                    cur_r
                        .par_chunks_mut(w)
                        .zip(cur_g.par_chunks_mut(w))
                        .zip(cur_b.par_chunks_mut(w))
                        .enumerate()
                        .for_each(|(y, ((rr, rg), rb))| {
                            let row = y * w;
                            let fy = y as f32 / h.max(1) as f32;
                            for x in 0..w {
                                let i = row + x;
                                let fx = x as f32 / w.max(1) as f32;
                                let dx = tx[i] * p_px;
                                let dy = ty[i] * p_px;
                                let rx = ((x as f32 + dx).round() as isize).clamp(0, w as isize - 1)
                                    as usize;
                                let ry = ((y as f32 + dy).round() as isize).clamp(0, h as isize - 1)
                                    as usize;
                                let bx = ((x as f32 - dx).round() as isize).clamp(0, w as isize - 1)
                                    as usize;
                                let by = ((y as f32 - dy).round() as isize).clamp(0, h as isize - 1)
                                    as usize;

                                let mut r = src_r[ry * w + rx];
                                let mut g = src_g[i];
                                let mut b = src_b[by * w + bx];

                                let ripple = (vortex_field[i] * rng
                                    + (fx * 1.4 + fy * 1.1) * cyc * 0.35
                                    + angle_field[i] * 4.5)
                                    .sin();
                                let p_phase =
                                    ripple * 2.4 + angle_field[i] * 5.0 + (r + g + b) * 1.6;
                                let ir_r = 0.5 + 0.5 * p_phase.sin();
                                let ir_g = 0.5 + 0.5 * (p_phase + 2.094).sin();
                                let ir_b = 0.5 + 0.5 * (p_phase + 4.188).sin();

                                let blend = (c_shift * (0.18 + 0.34 * vortex_field[i])).min(0.46);
                                r = r * (1.0 - blend) + ir_r * blend;
                                g = g * (1.0 - blend) + ir_g * blend;
                                b = b * (1.0 - blend) + ir_b * blend;

                                let bloom = (ripple - 0.55).max(0.0) * 0.24 * c_shift;
                                rr[x] = (r + bloom * ir_r).clamp(0.0, 1.0);
                                rg[x] = (g + bloom * ir_g).clamp(0.0, 1.0);
                                rb[x] = (b + bloom * ir_b).clamp(0.0, 1.0);
                            }
                        });
                }

                AxonOp::BiomechRelief {
                    rib_freq,
                    specular,
                    metallic_tint,
                } => {
                    let freq = rib_freq as f32 * 0.28 * (900.0 / min_dim.max(240) as f32);
                    let spec = specular as f32;
                    let tint = metallic_tint as f32;
                    cur_r
                        .par_chunks_mut(w)
                        .zip(cur_g.par_chunks_mut(w))
                        .zip(cur_b.par_chunks_mut(w))
                        .zip(ridge_field.par_chunks_mut(w))
                        .enumerate()
                        .for_each(|(y, (((rr, rg), rb), rrdg))| {
                            let row = y * w;
                            for x in 0..w {
                                let i = row + x;
                                let along = x as f32 * tx[i] + y as f32 * ty[i];
                                let across = x as f32 * (-ty[i]) + y as f32 * tx[i];
                                let rib =
                                    (along * freq * 1.4).sin().abs() * (across * freq * 0.55).cos();
                                let spec_peak = rib.max(0.0).powi(3) * spec * 0.65;
                                let dark_groove = (-rib).max(0.0) * 0.35;
                                let lum_v = 0.2126 * rr[x] + 0.7152 * rg[x] + 0.0722 * rb[x];
                                let mr = lum_v * 0.86 + spec_peak * 0.92 - dark_groove * 0.30;
                                let mg = lum_v * 0.93 + spec_peak * 0.96 - dark_groove * 0.28;
                                let mb = lum_v * 1.02 + spec_peak * 1.00 - dark_groove * 0.22;
                                rr[x] = (rr[x] * (1.0 - tint) + mr * tint).clamp(0.0, 1.0);
                                rg[x] = (rg[x] * (1.0 - tint) + mg * tint).clamp(0.0, 1.0);
                                rb[x] = (rb[x] * (1.0 - tint) + mb * tint).clamp(0.0, 1.0);
                                rrdg[x] = rrdg[x] * 0.5 + rib * 0.5;
                            }
                        });
                }

                AxonOp::ImpastoSharpen { amount, contrast } => {
                    let amt = amount as f32;
                    let ct = 1.0 + contrast as f32;
                    let blur_r = fast_box_blur(&cur_r, w, h, 1);
                    let blur_g = fast_box_blur(&cur_g, w, h, 1);
                    let blur_b = fast_box_blur(&cur_b, w, h, 1);
                    cur_r
                        .par_chunks_mut(w)
                        .zip(cur_g.par_chunks_mut(w))
                        .zip(cur_b.par_chunks_mut(w))
                        .enumerate()
                        .for_each(|(y, ((rr, rg), rb))| {
                            let row = y * w;
                            for x in 0..w {
                                let i = row + x;
                                let sr = rr[x] + (rr[x] - blur_r[i]) * amt;
                                let sg = rg[x] + (rg[x] - blur_g[i]) * amt;
                                let sb = rb[x] + (rb[x] - blur_b[i]) * amt;
                                rr[x] = ((sr - 0.5) * ct + 0.5).clamp(0.0, 1.0);
                                rg[x] = ((sg - 0.5) * ct + 0.5).clamp(0.0, 1.0);
                                rb[x] = ((sb - 0.5) * ct + 0.5).clamp(0.0, 1.0);
                            }
                        });
                }

                AxonOp::BlendOutput { strength } => {
                    if strength_override.is_none() {
                        active_strength = strength;
                    }
                }
            }
        }

        let s = active_strength.clamp(0.0, 1.0) as f32;
        buf[..n].par_iter_mut().enumerate().for_each(|(i, px)| {
            px[0] = (orig_r[i] * (1.0 - s) + cur_r[i] * s).clamp(0.0, 1.0);
            px[1] = (orig_g[i] * (1.0 - s) + cur_g[i] * s).clamp(0.0, 1.0);
            px[2] = (orig_b[i] * (1.0 - s) + cur_b[i] * s).clamp(0.0, 1.0);
        });
    }
}

fn fast_box_blur(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    let r = radius.max(1);
    let n = w * h;
    let inv = 1.0 / (2 * r + 1) as f32;
    let mut horiz = vec![0.0f32; n];
    horiz
        .par_chunks_mut(w)
        .enumerate()
        .for_each(|(y, out_row)| {
            let row = y * w;
            let mut sum = 0.0f32;
            for dx in -(r as isize)..=(r as isize) {
                let sx = dx.clamp(0, w as isize - 1) as usize;
                sum += src[row + sx];
            }
            out_row[0] = sum * inv;
            for (x, slot) in out_row.iter_mut().enumerate().take(w).skip(1) {
                let add_x = (x + r).min(w - 1);
                let rem_x = x.saturating_sub(r + 1);
                sum += src[row + add_x] - src[row + rem_x];
                *slot = sum * inv;
            }
        });

    let mut trans = vec![0.0f32; n];
    trans.par_chunks_mut(h).enumerate().for_each(|(x, col)| {
        let mut sum = 0.0f32;
        for dy in -(r as isize)..=(r as isize) {
            let sy = dy.clamp(0, h as isize - 1) as usize;
            sum += horiz[sy * w + x];
        }
        col[0] = sum * inv;
        for (y, slot) in col.iter_mut().enumerate().take(h).skip(1) {
            let add_y = (y + r).min(h - 1);
            let rem_y = y.saturating_sub(r + 1);
            sum += horiz[add_y * w + x] - horiz[rem_y * w + x];
            *slot = sum * inv;
        }
    });

    let mut out = vec![0.0f32; n];
    out.par_chunks_mut(w).enumerate().for_each(|(y, out_row)| {
        for (x, slot) in out_row.iter_mut().enumerate().take(w) {
            *slot = trans[x * h + y];
        }
    });
    out
}

fn hash_2d(x: i64, y: i64) -> f32 {
    let h = (x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263))) as u64;
    let m = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((m ^ (m >> 16)) & 0xFFFF) as f32 / 65535.0
}
