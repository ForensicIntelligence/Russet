//! Intelligent Helper / Edit Plan Engine (port of Photato's `NativeEditPlan.swift`).
//!
//! Translates plain-English user creative requests into a structured, inspectable,
//! undoable list of Russet `/v1` edit steps — works 100% offline locally!

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedStep {
    pub command: String,
    pub params: Value,
    pub rationale: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditPlan {
    pub prompt: String,
    pub summary: String,
    pub steps: Vec<PlannedStep>,
}

/// Parses a plain-English editing request into an executable multi-step Russet edit plan.
pub fn plan_edits_offline(prompt: &str) -> EditPlan {
    let low = prompt.to_ascii_lowercase();
    let mut steps = Vec::new();

    if low.contains("black and white") || low.contains("b&w") || low.contains("monochrome") {
        steps.push(PlannedStep {
            command: "black_white".into(),
            params: json!({ "red": 45, "yellow": 65, "green": 40, "cyan": 55, "blue": 15, "magenta": 80 }),
            rationale: "Convert to calibrated 6-channel Black & White with rich sky contrast.".into(),
        });
    }
    if low.contains("sepia") || low.contains("vintage") {
        steps.push(PlannedStep {
            command: "photo_filter".into(),
            params: json!({ "r": 172, "g": 122, "b": 51, "density": 42, "preserveLuminosity": true }),
            rationale: "Apply warm Sepia Photo Filter via Adobe ACE Bradford D50 adaptation.".into(),
        });
    } else if low.contains("warm") || low.contains("golden") || low.contains("sunset") {
        steps.push(PlannedStep {
            command: "photo_filter".into(),
            params: json!({ "r": 236, "g": 138, "b": 0, "density": 25, "preserveLuminosity": true }),
            rationale: "Warm tones using Warming Filter (85) at 25% density preserving luminosity.".into(),
        });
    } else if low.contains("cool") || low.contains("cold") || low.contains("cinematic") {
        steps.push(PlannedStep {
            command: "photo_filter".into(),
            params: json!({ "r": 0, "g": 109, "b": 255, "density": 22, "preserveLuminosity": true }),
            rationale: "Apply Cooling Filter (80) for crisp cinematic highlights.".into(),
        });
    }
    if low.contains("punch") || low.contains("contrast") || low.contains("dramatic") {
        steps.push(PlannedStep {
            command: "levels".into(),
            params: json!({ "inputBlack": 14, "inputWhite": 242, "gamma": 1.08 }),
            rationale: "Deepen blacks and lift midtones with calibrated Levels.".into(),
        });
    }
    if low.contains("vibran")
        || low.contains("pop")
        || low.contains("vivid")
        || low.contains("color")
    {
        steps.push(PlannedStep {
            command: "vibrance".into(),
            params: json!({ "vibrance": 38, "saturation": 10 }),
            rationale: "Boost muted colors with skin-tone-protected Vibrance.".into(),
        });
    }
    if low.contains("sharp") || low.contains("crisp") || low.contains("detail") {
        steps.push(PlannedStep {
            command: "unsharp_mask".into(),
            params: json!({ "amount": 135, "radius": 1.5, "threshold": 2 }),
            rationale: "Enhance fine edge detail with calibrated Unsharp Mask.".into(),
        });
    }
    if low.contains("smooth") || low.contains("skin") || low.contains("denoise") {
        steps.push(PlannedStep {
            command: "surface_blur".into(),
            params: json!({ "radius": 5, "threshold": 20 }),
            rationale:
                "Smooth skin/surface noise while preserving crisp edges via bilateral Surface Blur."
                    .into(),
        });
    }
    if low.contains("blur") || low.contains("soft") || low.contains("dream") || low.contains("glow")
    {
        steps.push(PlannedStep {
            command: "gaussian_blur".into(),
            params: json!({ "radius": if low.contains("glow") { 8.0 } else { 4.0 } }),
            rationale: "Apply smooth calibrated Gaussian Blur.".into(),
        });
    }
    if low.contains("invert") || low.contains("negative") {
        steps.push(PlannedStep {
            command: "invert".into(),
            params: json!({}),
            rationale: "Invert RGB channels bit-exact.".into(),
        });
    }
    if low.contains("mosaic") || low.contains("pixel") {
        steps.push(PlannedStep {
            command: "mosaic".into(),
            params: json!({ "cellSize": 16 }),
            rationale: "Stylize into 16px Pixelate: Mosaic tiles.".into(),
        });
    }
    if steps.is_empty() {
        steps.push(PlannedStep {
            command: "levels".into(),
            params: json!({ "inputBlack": 10, "inputWhite": 246, "gamma": 1.05 }),
            rationale: "Balanced tonal polish.".into(),
        });
        steps.push(PlannedStep {
            command: "vibrance".into(),
            params: json!({ "vibrance": 22, "saturation": 5 }),
            rationale: "Subtle natural color enhancement.".into(),
        });
        steps.push(PlannedStep {
            command: "unsharp_mask".into(),
            params: json!({ "amount": 90, "radius": 1.2, "threshold": 2 }),
            rationale: "Crisp output sharpening.".into(),
        });
    }

    let summary = format!(
        "Prepared {}-step calibrated edit plan for \"{}\".",
        steps.len(),
        prompt.trim()
    );
    EditPlan {
        prompt: prompt.to_string(),
        summary,
        steps,
    }
}
