//! Unified Script & Action Runner Studio Core Engine (100% parity with Photato's `ScriptActionStudio.swift`).
//!
//! Powers the interactive GUI runner for:
//! - Adobe Photoshop Actions (`.atn` / Loaded Actions)
//! - Adobe ExtendScript (`.jsx` / `.js`)
//! - Russet / Photato Native Axon Kernel Scripts (`.axon`)
//! - Russet / Photato Workflow Flowchart Scripts (`.flow.json`)
//!
//! Automatically parses script parameters (`// @param`, top-level JS `var`/`let`/`const`,
//! Axon Kernel DSL op arguments, and Flowchart Variables) into live native GUI sliders,
//! toggles, and dropdowns, and rewrites the script cleanly with tuned values before execution.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use crate::axon::{AxonPaletteMode, AxonSynthesizer};
use crate::flowchart::WorkflowFlowchartGraph;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptStudioKind {
    PhotoshopAction,
    ExtendScript,
    AxonKernel,
    WorkflowFlow,
}

impl ScriptStudioKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::PhotoshopAction => "Action (.atn)",
            Self::ExtendScript => "ExtendScript (.jsx)",
            Self::AxonKernel => "Axon Script (.axon)",
            Self::WorkflowFlow => "Flowchart (.flow.json)",
        }
    }

    pub fn file_extension(self) -> &'static str {
        match self {
            Self::PhotoshopAction => "atn",
            Self::ExtendScript => "jsx",
            Self::AxonKernel => "axon",
            Self::WorkflowFlow => "flow.json",
        }
    }

    pub fn accent_rgb(self) -> (f64, f64, f64) {
        match self {
            Self::PhotoshopAction => (0.96, 0.62, 0.24),
            Self::ExtendScript => (0.28, 0.76, 1.0),
            Self::AxonKernel => (0.88, 0.36, 0.98),
            Self::WorkflowFlow => (0.28, 0.84, 0.56),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScriptStudioFilter {
    All,
    Actions,
    ExtendScript,
    Ours,
}

impl ScriptStudioFilter {
    pub const ALL: &'static [Self] = &[Self::All, Self::Actions, Self::ExtendScript, Self::Ours];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Actions => "Actions (.atn)",
            Self::ExtendScript => "ExtendScript (.jsx)",
            Self::Ours => "Our Scripts (.axon/.flow)",
        }
    }

    pub fn matches(self, kind: ScriptStudioKind) -> bool {
        match self {
            Self::All => true,
            Self::Actions => kind == ScriptStudioKind::PhotoshopAction,
            Self::ExtendScript => kind == ScriptStudioKind::ExtendScript,
            Self::Ours => matches!(
                kind,
                ScriptStudioKind::AxonKernel | ScriptStudioKind::WorkflowFlow
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ScriptParamControl {
    Slider {
        min: f64,
        max: f64,
        value: f64,
        step: f64,
    },
    Toggle {
        value: bool,
    },
    Choice {
        options: Vec<String>,
        selected: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptParameter {
    pub key: String,
    pub label: String,
    pub control: ScriptParamControl,
    pub source_tag: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptStudioItem {
    pub id: String,
    pub name: String,
    pub kind: ScriptStudioKind,
    pub subtitle: String,
    pub source: String,
    pub file_path: Option<String>,
    pub action_flat_index: Option<usize>,
    pub is_built_in: bool,
}

pub struct ScriptParameterEngine;

impl ScriptParameterEngine {
    pub fn extract_parameters(source: &str, kind: ScriptStudioKind) -> Vec<ScriptParameter> {
        match kind {
            ScriptStudioKind::ExtendScript | ScriptStudioKind::PhotoshopAction => {
                Self::extract_extendscript_params(source)
            }
            ScriptStudioKind::AxonKernel => Self::extract_axon_params(source),
            ScriptStudioKind::WorkflowFlow => Self::extract_flowchart_params(source),
        }
    }

    pub fn apply_parameters(
        params: &[ScriptParameter],
        source: &str,
        kind: ScriptStudioKind,
    ) -> String {
        if params.is_empty() {
            return source.to_string();
        }
        match kind {
            ScriptStudioKind::ExtendScript | ScriptStudioKind::PhotoshopAction => {
                Self::apply_extendscript_params(params, source)
            }
            ScriptStudioKind::AxonKernel => Self::apply_axon_params(params, source),
            ScriptStudioKind::WorkflowFlow => Self::apply_flowchart_params(params, source),
        }
    }

    fn extract_extendscript_params(source: &str) -> Vec<ScriptParameter> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();

        for raw in source.lines() {
            let line = raw.trim();
            let body = if let Some(b) = line.strip_prefix("// @param ") {
                b.trim()
            } else if let Some(b) = line.strip_prefix("//@param ") {
                b.trim()
            } else {
                continue;
            };
            let Some((k, rest)) = body.split_once(':') else {
                continue;
            };
            let key = k.trim();
            if key.is_empty() || seen.contains(key) {
                continue;
            }
            let rest = rest.trim();
            let lower = rest.to_ascii_lowercase();
            if lower.starts_with("bool") {
                out.push(ScriptParameter {
                    key: key.to_string(),
                    label: human_label(key),
                    control: ScriptParamControl::Toggle {
                        value: lower.contains("true"),
                    },
                    source_tag: "@param".into(),
                });
                seen.insert(key.to_string());
            } else if lower.starts_with("number")
                || lower.starts_with("float")
                || lower.starts_with("int")
            {
                let eq_val = extract_number_after_equals(rest).unwrap_or(0.0);
                let (lo, hi) =
                    extract_range_parens(rest).unwrap_or_else(|| default_range(key, eq_val));
                let step = if (hi - lo) <= 5.0 {
                    0.05
                } else if (hi - lo) <= 30.0 {
                    0.5
                } else {
                    1.0
                };
                out.push(ScriptParameter {
                    key: key.to_string(),
                    label: human_label(key),
                    control: ScriptParamControl::Slider {
                        min: lo,
                        max: hi,
                        value: eq_val.clamp(lo, hi),
                        step,
                    },
                    source_tag: "@param".into(),
                });
                seen.insert(key.to_string());
            }
        }

        for raw in source.lines() {
            let line = raw.trim();
            let dropped = if let Some(d) = line.strip_prefix("var ") {
                d
            } else if let Some(d) = line.strip_prefix("let ") {
                d
            } else if let Some(d) = line.strip_prefix("const ") {
                d
            } else {
                continue;
            };
            let Some((k, rhs_raw)) = dropped.split_once('=') else {
                continue;
            };
            let key = k.trim();
            if key.is_empty()
                || seen.contains(key)
                || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                continue;
            }
            let rhs = rhs_raw
                .split(';')
                .next()
                .unwrap_or("")
                .split("//")
                .next()
                .unwrap_or("")
                .trim();
            if rhs == "true" || rhs == "false" {
                out.push(ScriptParameter {
                    key: key.to_string(),
                    label: human_label(key),
                    control: ScriptParamControl::Toggle {
                        value: rhs == "true",
                    },
                    source_tag: "jsVar".into(),
                });
                seen.insert(key.to_string());
            } else if let Ok(num) = rhs.parse::<f64>() {
                let (lo, hi) = default_range(key, num);
                let step = if (hi - lo) <= 5.0 {
                    0.05
                } else if (hi - lo) <= 30.0 {
                    0.5
                } else {
                    1.0
                };
                out.push(ScriptParameter {
                    key: key.to_string(),
                    label: human_label(key),
                    control: ScriptParamControl::Slider {
                        min: lo,
                        max: hi,
                        value: num.clamp(lo, hi),
                        step,
                    },
                    source_tag: "jsVar".into(),
                });
                seen.insert(key.to_string());
            }
            if out.len() >= 8 {
                break;
            }
        }
        out
    }

    fn apply_extendscript_params(params: &[ScriptParameter], source: &str) -> String {
        let mut map = std::collections::HashMap::new();
        for p in params {
            let formatted = match &p.control {
                ScriptParamControl::Slider { value, step, .. } => {
                    if *step < 1.0 {
                        format!("{value:.2}")
                    } else {
                        format!("{value:.0}")
                    }
                }
                ScriptParamControl::Toggle { value } => {
                    if *value {
                        "true".into()
                    } else {
                        "false".into()
                    }
                }
                ScriptParamControl::Choice { options, selected } => {
                    let v = options.get(*selected).map(|s| s.as_str()).unwrap_or("");
                    format!("\"{v}\"")
                }
            };
            map.insert(p.key.clone(), formatted);
        }

        let mut replaced = HashSet::new();
        let mut new_lines = Vec::new();
        for raw in source.lines() {
            let trimmed = raw.trim_start();
            let indent = &raw[..raw.len() - trimmed.len()];
            let mut updated = raw.to_string();
            for prefix in ["var ", "let ", "const "] {
                if let Some(after) = trimmed.strip_prefix(prefix) {
                    if let Some((k, _)) = after.split_once('=') {
                        let key = k.trim();
                        if let Some(val) = map.get(key) {
                            updated = format!("{indent}{prefix}{key} = {val};");
                            replaced.insert(key.to_string());
                        }
                    }
                }
            }
            new_lines.push(updated);
        }

        let mut prepend = Vec::new();
        for p in params {
            if !replaced.contains(&p.key) {
                if let Some(val) = map.get(&p.key) {
                    prepend.push(format!("var {} = {val};", p.key));
                }
            }
        }
        if prepend.is_empty() {
            new_lines.join("\n")
        } else {
            prepend.extend(new_lines);
            prepend.join("\n")
        }
    }

    fn extract_axon_params(source: &str) -> Vec<ScriptParameter> {
        const ALL_MODES: &[&str] = &[
            "van_gogh_starry",
            "van_gogh_lsd",
            "giger_biomech",
            "van_gogh_giger",
            "watercolor_wash",
            "ukiyo_woodblock",
            "neon_cyberpunk",
            "oil_impasto",
        ];
        let mut out = Vec::new();
        let mut seen = HashSet::new();

        for raw in source.lines() {
            let line = raw.trim();
            if line.is_empty()
                || line.starts_with("//")
                || line.starts_with("kernel ")
                || line == "}"
            {
                continue;
            }
            let (Some(open), Some(close)) = (line.find('('), line.rfind(')')) else {
                continue;
            };
            if open >= close {
                continue;
            }
            let body = &line[open + 1..close];
            for part in body.split(',') {
                let Some((k_raw, v_raw)) = part.split_once('=') else {
                    continue;
                };
                let k = k_raw.trim().to_ascii_lowercase();
                let v = v_raw.trim().trim_matches(|c| c == '"' || c == '\'');
                if k.is_empty() || seen.contains(&k) {
                    continue;
                }
                if k == "mode" {
                    let _ = AxonPaletteMode::from_dsl(v);
                    let idx = ALL_MODES.iter().position(|&m| m == v).unwrap_or(0);
                    out.push(ScriptParameter {
                        key: k.clone(),
                        label: "Palette Mode".into(),
                        control: ScriptParamControl::Choice {
                            options: ALL_MODES.iter().map(|s| s.to_string()).collect(),
                            selected: idx,
                        },
                        source_tag: "axonOp".into(),
                    });
                    seen.insert(k);
                } else if let Ok(num) = v.parse::<f64>() {
                    let (lo, hi) = axon_range(&k, num);
                    let step = if (hi - lo) <= 3.0 { 0.05 } else { 0.5 };
                    out.push(ScriptParameter {
                        key: k.clone(),
                        label: human_label(&k),
                        control: ScriptParamControl::Slider {
                            min: lo,
                            max: hi,
                            value: num.clamp(lo, hi),
                            step,
                        },
                        source_tag: "axonOp".into(),
                    });
                    seen.insert(k);
                }
            }
            if out.len() >= 8 {
                break;
            }
        }
        out
    }

    fn apply_axon_params(params: &[ScriptParameter], source: &str) -> String {
        let mut map = std::collections::HashMap::new();
        for p in params {
            match &p.control {
                ScriptParamControl::Slider { value, .. } => {
                    map.insert(p.key.clone(), format!("{value:.2}"));
                }
                ScriptParamControl::Toggle { value } => {
                    map.insert(
                        p.key.clone(),
                        if *value { "1.0" } else { "0.0" }.to_string(),
                    );
                }
                ScriptParamControl::Choice { options, selected } => {
                    if let Some(opt) = options.get(*selected) {
                        map.insert(p.key.clone(), opt.clone());
                    }
                }
            }
        }

        let mut out_lines = Vec::new();
        for raw in source.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || trimmed.starts_with("//")
                || trimmed.starts_with("kernel ")
                || trimmed == "}"
            {
                out_lines.push(raw.to_string());
                continue;
            }
            let (Some(open), Some(close)) = (raw.find('('), raw.rfind(')')) else {
                out_lines.push(raw.to_string());
                continue;
            };
            if open >= close {
                out_lines.push(raw.to_string());
                continue;
            }
            let prefix = &raw[..=open];
            let suffix = &raw[close..];
            let body = &raw[open + 1..close];
            let parts: Vec<String> = body
                .split(',')
                .map(|part| {
                    if let Some((k_raw, _)) = part.split_once('=') {
                        let k = k_raw.trim();
                        if let Some(v) = map.get(&k.to_ascii_lowercase()) {
                            return format!("{k}={v}");
                        }
                    }
                    part.trim().to_string()
                })
                .collect();
            out_lines.push(format!("{prefix}{}{suffix}", parts.join(", ")));
        }
        out_lines.join("\n")
    }

    fn extract_flowchart_params(source: &str) -> Vec<ScriptParameter> {
        let Ok(graph) = serde_json::from_str::<WorkflowFlowchartGraph>(source) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for node in &graph.nodes {
            if node.kind == crate::flowchart::FlowNodeKind::Variable {
                if let (Some(vn), Some(vv)) = (&node.variable_name, node.variable_value) {
                    out.push(ScriptParameter {
                        key: format!("var:{vn}"),
                        label: format!("Variable: {vn}"),
                        control: ScriptParamControl::Slider {
                            min: -100.0,
                            max: 100.0,
                            value: vv,
                            step: 1.0,
                        },
                        source_tag: "flowVar".into(),
                    });
                }
            } else {
                for (k, &v) in &node.params {
                    let (lo, hi) = default_range(k, v);
                    let step = if (hi - lo) <= 5.0 { 0.05 } else { 0.5 };
                    out.push(ScriptParameter {
                        key: format!("{}:{k}", node.id),
                        label: format!("{} · {}", node.title, human_label(k)),
                        control: ScriptParamControl::Slider {
                            min: lo,
                            max: hi,
                            value: v.clamp(lo, hi),
                            step,
                        },
                        source_tag: "flowParam".into(),
                    });
                }
            }
            if out.len() >= 8 {
                break;
            }
        }
        out
    }

    fn apply_flowchart_params(params: &[ScriptParameter], source: &str) -> String {
        let Ok(mut graph) = serde_json::from_str::<WorkflowFlowchartGraph>(source) else {
            return source.to_string();
        };
        for p in params {
            let ScriptParamControl::Slider { value, .. } = p.control else {
                continue;
            };
            if let Some(vn) = p.key.strip_prefix("var:") {
                for node in &mut graph.nodes {
                    if node.kind == crate::flowchart::FlowNodeKind::Variable
                        && node.variable_name.as_deref() == Some(vn)
                    {
                        node.variable_value = Some(value);
                    }
                }
            } else if let Some((id_s, param_name)) = p.key.split_once(':') {
                if let Ok(nid) = id_s.parse::<u64>() {
                    if let Some(node) = graph.node_mut(nid) {
                        node.params.insert(param_name.to_string(), value);
                    }
                }
            }
        }
        serde_json::to_string_pretty(&graph).unwrap_or_else(|_| source.to_string())
    }
}

fn extract_number_after_equals(text: &str) -> Option<f64> {
    let (_, tail) = text.split_once('=')?;
    let tok: String = tail
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    tok.parse::<f64>().ok()
}

fn extract_range_parens(text: &str) -> Option<(f64, f64)> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if open >= close {
        return None;
    }
    let inside = &text[open + 1..close];
    let (a, b) = inside.split_once("..")?;
    let lo = a.trim().parse::<f64>().ok()?;
    let hi = b.trim().parse::<f64>().ok()?;
    (hi > lo).then_some((lo, hi))
}

fn default_range(key: &str, value: f64) -> (f64, f64) {
    let k = key.to_ascii_lowercase();
    if k.contains("radius") || k.contains("blur") {
        return (0.5, 25.0);
    }
    if k.contains("gamma") {
        return (0.2, 3.0);
    }
    if k.contains("strength") {
        return if value <= 1.0 {
            (0.0, 1.0)
        } else {
            (0.0, 10.0)
        };
    }
    if k.contains("amount") {
        return (0.0, 250.0);
    }
    if k.contains("brightness")
        || k.contains("contrast")
        || k.contains("hue")
        || k.contains("saturation")
        || k.contains("lightness")
    {
        return (-100.0, 100.0);
    }
    if k.contains("black") || k.contains("white") {
        return (0.0, 255.0);
    }
    let span = (value.abs() * 2.0).max(10.0);
    ((value - span).min(0.0), (value + span).max(span))
}

fn axon_range(key: &str, value: f64) -> (f64, f64) {
    match key {
        "paper_suppress" | "line_dissolve" | "metallic_tint" | "strength" => (0.0, 1.0),
        "amplitude" => (0.0, 48.0),
        "frequency" | "rib_freq" | "cycles" | "rings" => (0.4, 8.0),
        "swirl" | "bristle_freq" => (0.2, 3.5),
        "stroke_len" => (4.0, 28.0),
        "ridge" | "emboss" | "chroma_shift" | "specular" | "amount" => (0.0, 1.4),
        "warmth" => (-0.6, 1.5),
        "saturation" => (0.4, 2.2),
        "prism" => (0.0, 16.0),
        "contrast" => (-0.3, 0.8),
        _ => default_range(key, value),
    }
}

fn human_label(key: &str) -> String {
    let mut spaced = String::new();
    for (idx, ch) in key.chars().enumerate() {
        if ch == '_' {
            spaced.push(' ');
        } else if idx > 0 && ch.is_uppercase() && !spaced.ends_with(' ') {
            spaced.push(' ');
            spaced.push(ch);
        } else {
            spaced.push(ch);
        }
    }
    spaced
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct ScriptStudioLibrary;

impl ScriptStudioLibrary {
    pub fn built_in_items() -> Vec<ScriptStudioItem> {
        let vg_source =
            AxonSynthesizer::derive_local("Make this look like Van Gogh").algorithm_source;
        let lsd_source =
            AxonSynthesizer::derive_local("Make this look like Van Gogh on LSD").algorithm_source;
        let giger_source = AxonSynthesizer::derive_local(
            "Change this to look like a combination of Van Gogh and Giger",
        )
        .algorithm_source;
        let flow_json =
            serde_json::to_string_pretty(&WorkflowFlowchartGraph::walkthrough_complete_graph())
                .unwrap_or_else(|_| "{}".into());

        vec![
            ScriptStudioItem {
                id: "builtin.action.vintage_glow".into(),
                name: "Action: Vintage Warm Glow (.atn)".into(),
                kind: ScriptStudioKind::PhotoshopAction,
                subtitle: "Interactive Action with GUI sliders for blur, contrast & warm tone"
                    .into(),
                source: "// @param blurRadius: number = 1.8 (0.5..12)\n\
// @param brightness: number = 14 (-60..80)\n\
// @param contrast: number = 28 (-50..100)\n\
var blurRadius = 1.8;\n\
var brightness = 14;\n\
var contrast = 28;\n\
var doc = app.activeDocument;\n\
doc.activeLayer.applyGaussianBlur(blurRadius);\n\
doc.activeLayer.adjustBrightnessContrast(brightness, contrast);"
                    .into(),
                file_path: None,
                action_flat_index: None,
                is_built_in: true,
            },
            ScriptStudioItem {
                id: "builtin.action.crisp_portrait".into(),
                name: "Action: Crisp Editorial Punch (.atn)".into(),
                kind: ScriptStudioKind::PhotoshopAction,
                subtitle: "Interactive Action: Levels polish + crisp Unsharp Mask".into(),
                source: "// @param blackPoint: number = 10 (0..80)\n\
// @param gamma: number = 1.12 (0.4..2.4)\n\
// @param sharpenAmount: number = 85 (0..250)\n\
var blackPoint = 10;\n\
var gamma = 1.12;\n\
var sharpenAmount = 85;\n\
var doc = app.activeDocument;\n\
doc.activeLayer.adjustLevels(blackPoint, 245, gamma, 0, 255);\n\
doc.activeLayer.applyUnSharpMask(sharpenAmount, 1.4, 2);"
                    .into(),
                file_path: None,
                action_flat_index: None,
                is_built_in: true,
            },
            ScriptStudioItem {
                id: "builtin.jsx.soft_glow".into(),
                name: "ExtendScript: Soft Glow & Contrast (.jsx)".into(),
                kind: ScriptStudioKind::ExtendScript,
                subtitle: "Adobe Photoshop ExtendScript with auto-generated parameter GUI".into(),
                source: "// @param blurRadius: number = 2.5 (0.5..20)\n\
// @param brightness: number = 12 (-80..80)\n\
// @param contrast: number = 34 (-80..100)\n\
// @param sharpenAmount: number = 65 (0..200)\n\
var blurRadius = 2.5;\n\
var brightness = 12;\n\
var contrast = 34;\n\
var sharpenAmount = 65;\n\
\n\
var doc = app.activeDocument;\n\
doc.activeLayer.applyGaussianBlur(blurRadius);\n\
doc.activeLayer.adjustBrightnessContrast(brightness, contrast);\n\
doc.activeLayer.applyUnSharpMask(sharpenAmount, 1.5, 2);"
                    .into(),
                file_path: None,
                action_flat_index: None,
                is_built_in: true,
            },
            ScriptStudioItem {
                id: "builtin.jsx.monochrome".into(),
                name: "ExtendScript: High-Contrast Monochrome (.jsx)".into(),
                kind: ScriptStudioKind::ExtendScript,
                subtitle: "Desaturate, boost film contrast, and optional invert toggle".into(),
                source: "// @param brightness: number = 6 (-80..80)\n\
// @param contrast: number = 48 (-50..100)\n\
// @param invertOutput: bool = false\n\
var brightness = 6;\n\
var contrast = 48;\n\
var invertOutput = false;\n\
\n\
var doc = app.activeDocument;\n\
doc.activeLayer.desaturate();\n\
doc.activeLayer.adjustBrightnessContrast(brightness, contrast);\n\
if (invertOutput) {\n\
  doc.activeLayer.invert();\n\
}"
                .into(),
                file_path: None,
                action_flat_index: None,
                is_built_in: true,
            },
            ScriptStudioItem {
                id: "builtin.axon.vangogh".into(),
                name: "Axon Script: Van Gogh Starry Impasto (.axon)".into(),
                kind: ScriptStudioKind::AxonKernel,
                subtitle: "Our compiled Axon pixel kernel with live impasto & palette GUI".into(),
                source: vg_source,
                file_path: None,
                action_flat_index: None,
                is_built_in: true,
            },
            ScriptStudioItem {
                id: "builtin.axon.vangogh_lsd".into(),
                name: "Axon Script: Van Gogh on LSD (.axon)".into(),
                kind: ScriptStudioKind::AxonKernel,
                subtitle: "Our compiled psychedelic Axon kernel with live warp & prism GUI".into(),
                source: lsd_source,
                file_path: None,
                action_flat_index: None,
                is_built_in: true,
            },
            ScriptStudioItem {
                id: "builtin.axon.vangogh_giger".into(),
                name: "Axon Script: Van Gogh + Giger Biomech (.axon)".into(),
                kind: ScriptStudioKind::AxonKernel,
                subtitle: "Hybrid biomechanical chrome relief + Starry Night gold sparks".into(),
                source: giger_source,
                file_path: None,
                action_flat_index: None,
                is_built_in: true,
            },
            ScriptStudioItem {
                id: "builtin.flow.studio_glow".into(),
                name: "Flowchart Script: Studio Glow + Variable (.flow.json)".into(),
                kind: ScriptStudioKind::WorkflowFlow,
                subtitle: "Our native Flowchart workflow with live Variable contrast_boost".into(),
                source: flow_json,
                file_path: None,
                action_flat_index: None,
                is_built_in: true,
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::axon::AxonCompiler;

    #[test]
    fn script_studio_extracts_and_rewrites_gui_parameters_across_all_kinds() {
        let items = ScriptStudioLibrary::built_in_items();
        assert!(items
            .iter()
            .any(|i| i.kind == ScriptStudioKind::PhotoshopAction));
        assert!(items
            .iter()
            .any(|i| i.kind == ScriptStudioKind::ExtendScript));
        assert!(items.iter().any(|i| i.kind == ScriptStudioKind::AxonKernel));
        assert!(items
            .iter()
            .any(|i| i.kind == ScriptStudioKind::WorkflowFlow));

        // 1. ExtendScript @param + toggle rewriting
        let mono = items
            .iter()
            .find(|i| i.id == "builtin.jsx.monochrome")
            .unwrap();
        let mut params =
            ScriptParameterEngine::extract_parameters(&mono.source, ScriptStudioKind::ExtendScript);
        assert!(params.iter().any(|p| p.key == "contrast"));
        assert!(params.iter().any(|p| p.key == "invertOutput"));
        for p in &mut params {
            if p.key == "contrast" {
                p.control = ScriptParamControl::Slider {
                    min: -50.0,
                    max: 100.0,
                    value: 77.0,
                    step: 1.0,
                };
            }
            if p.key == "invertOutput" {
                p.control = ScriptParamControl::Toggle { value: true };
            }
        }
        let rewritten_jsx = ScriptParameterEngine::apply_parameters(
            &params,
            &mono.source,
            ScriptStudioKind::ExtendScript,
        );
        assert!(rewritten_jsx.contains("var contrast = 77;"));
        assert!(rewritten_jsx.contains("var invertOutput = true;"));

        // 2. Axon Kernel DSL parameter extraction & rewriting
        let vg = items
            .iter()
            .find(|i| i.id == "builtin.axon.vangogh")
            .unwrap();
        let mut axon_params =
            ScriptParameterEngine::extract_parameters(&vg.source, ScriptStudioKind::AxonKernel);
        assert!(axon_params.iter().any(|p| p.key == "mode"));
        assert!(axon_params.iter().any(|p| p.key == "stroke_len"));
        for p in &mut axon_params {
            if p.key == "stroke_len" {
                p.control = ScriptParamControl::Slider {
                    min: 4.0,
                    max: 28.0,
                    value: 21.5,
                    step: 0.5,
                };
            }
        }
        let rewritten_axon = ScriptParameterEngine::apply_parameters(
            &axon_params,
            &vg.source,
            ScriptStudioKind::AxonKernel,
        );
        assert!(rewritten_axon.contains("stroke_len=21.50"));
        assert!(AxonCompiler::compile(&rewritten_axon, "VG", "Test").is_some());

        // 3. Flowchart JSON Variable extraction & rewriting
        let flow = items
            .iter()
            .find(|i| i.id == "builtin.flow.studio_glow")
            .unwrap();
        let mut flow_params =
            ScriptParameterEngine::extract_parameters(&flow.source, ScriptStudioKind::WorkflowFlow);
        assert!(flow_params.iter().any(|p| p.key == "var:contrast_boost"));
        for p in &mut flow_params {
            if p.key == "var:contrast_boost" {
                p.control = ScriptParamControl::Slider {
                    min: -100.0,
                    max: 100.0,
                    value: 68.0,
                    step: 1.0,
                };
            }
        }
        let rewritten_flow = ScriptParameterEngine::apply_parameters(
            &flow_params,
            &flow.source,
            ScriptStudioKind::WorkflowFlow,
        );
        assert!(rewritten_flow.contains("68"));
    }
}
