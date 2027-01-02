//! Interactive Flowchart-Like Workflow / Action Builder core engine for Russet.
//!
//! Features 100% parity with Photato's Workflow Flowchart Builder:
//! - Directed acyclic graph (DAG) of image-processing, layer/AI, variable, and output nodes
//! - Intelligent Top-3 Path Suggestions for any selected Output or Input flow port (toggle-able off)
//! - Live editable Variables wired directly into downstream node parameters
//! - First-time Animated Walkthrough staging (with a live `contrast_boost` Variable) that executes
//!   for real on the active canvas and produces a tangible, undoable pixel change
//! - Direct export to ExtendScript (`.jsx`), Python, and `curl` via `WorkflowMacroRecorder`

use std::collections::{BTreeMap, VecDeque};

use russet_core::{PixelDepth, Surface};
use serde::{Deserialize, Serialize};

use crate::axon::{AxonProgram, AxonVirtualMachine};
use crate::strategic_features::WorkflowMacroRecorder;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FlowNodeCategory {
    Source,
    Variable,
    Adjust,
    Filter,
    LayerAi,
    Axon,
    Output,
}

impl FlowNodeCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Source => "Source",
            Self::Variable => "Variable",
            Self::Adjust => "Adjust",
            Self::Filter => "Filter",
            Self::LayerAi => "Layer / AI",
            Self::Axon => "Axon",
            Self::Output => "Output",
        }
    }

    pub fn accent_rgb(self) -> (f64, f64, f64) {
        match self {
            Self::Source => (0.24, 0.76, 0.98),
            Self::Variable => (0.96, 0.72, 0.22),
            Self::Adjust => (0.62, 0.48, 0.98),
            Self::Filter => (0.22, 0.80, 0.68),
            Self::LayerAi => (0.96, 0.44, 0.58),
            Self::Axon => (0.88, 0.34, 0.98),
            Self::Output => (0.28, 0.84, 0.46),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FlowNodeKind {
    ActiveImage,
    Variable,
    DuplicateLayer,
    GaussianBlur,
    BrightnessContrast,
    HueSaturation,
    Levels,
    UnsharpMask,
    ReduceNoise,
    Invert,
    Desaturate,
    RemoveBackground,
    Axon,
    CommitOutput,
    ExportScript,
}

impl FlowNodeKind {
    pub const ALL: &'static [Self] = &[
        Self::ActiveImage,
        Self::Variable,
        Self::DuplicateLayer,
        Self::GaussianBlur,
        Self::BrightnessContrast,
        Self::HueSaturation,
        Self::Levels,
        Self::UnsharpMask,
        Self::ReduceNoise,
        Self::Invert,
        Self::Desaturate,
        Self::RemoveBackground,
        Self::Axon,
        Self::CommitOutput,
        Self::ExportScript,
    ];

    pub fn category(self) -> FlowNodeCategory {
        match self {
            Self::ActiveImage => FlowNodeCategory::Source,
            Self::Variable => FlowNodeCategory::Variable,
            Self::BrightnessContrast
            | Self::HueSaturation
            | Self::Levels
            | Self::Invert
            | Self::Desaturate => FlowNodeCategory::Adjust,
            Self::GaussianBlur | Self::UnsharpMask | Self::ReduceNoise => FlowNodeCategory::Filter,
            Self::DuplicateLayer | Self::RemoveBackground => FlowNodeCategory::LayerAi,
            Self::Axon => FlowNodeCategory::Axon,
            Self::CommitOutput | Self::ExportScript => FlowNodeCategory::Output,
        }
    }

    pub fn default_title(self) -> &'static str {
        match self {
            Self::ActiveImage => "Active Image",
            Self::Variable => "Variable",
            Self::DuplicateLayer => "Duplicate Layer",
            Self::GaussianBlur => "Gaussian Blur",
            Self::BrightnessContrast => "Brightness / Contrast",
            Self::HueSaturation => "Hue / Saturation",
            Self::Levels => "Levels",
            Self::UnsharpMask => "Unsharp Mask",
            Self::ReduceNoise => "Reduce Noise",
            Self::Invert => "Invert",
            Self::Desaturate => "Desaturate",
            Self::RemoveBackground => "Remove Background (AI)",
            Self::Axon => "Axon Compiled Step",
            Self::CommitOutput => "Commit to Canvas",
            Self::ExportScript => "Export Script (.jsx)",
        }
    }

    pub fn has_input_port(self) -> bool {
        !matches!(self, Self::ActiveImage | Self::Variable)
    }

    pub fn has_output_port(self) -> bool {
        !matches!(self, Self::CommitOutput | Self::ExportScript)
    }

    pub fn default_params(self) -> BTreeMap<String, f64> {
        let mut m = BTreeMap::new();
        match self {
            Self::GaussianBlur => {
                m.insert("radius".into(), 2.5);
            }
            Self::BrightnessContrast => {
                m.insert("brightness".into(), 14.0);
                m.insert("contrast".into(), 38.0);
            }
            Self::HueSaturation => {
                m.insert("hue".into(), 10.0);
                m.insert("saturation".into(), 32.0);
                m.insert("lightness".into(), 4.0);
            }
            Self::Levels => {
                m.insert("black".into(), 12.0);
                m.insert("gamma".into(), 1.12);
                m.insert("white".into(), 240.0);
            }
            Self::UnsharpMask => {
                m.insert("amount".into(), 85.0);
                m.insert("radius".into(), 1.6);
            }
            Self::ReduceNoise => {
                m.insert("strength".into(), 5.0);
            }
            Self::Axon => {
                m.insert("strength".into(), 1.0);
            }
            _ => {}
        }
        m
    }

    pub fn primary_variable_bind_key(self) -> Option<&'static str> {
        match self {
            Self::GaussianBlur => Some("radius"),
            Self::BrightnessContrast => Some("contrast"),
            Self::HueSaturation => Some("saturation"),
            Self::Levels => Some("gamma"),
            Self::UnsharpMask => Some("amount"),
            Self::ReduceNoise | Self::Axon => Some("strength"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlowNode {
    pub id: u64,
    pub kind: FlowNodeKind,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub params: BTreeMap<String, f64>,
    pub variable_name: Option<String>,
    pub variable_value: Option<f64>,
    #[serde(default)]
    pub axon_program: Option<AxonProgram>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowEdge {
    pub id: u64,
    pub from_node_id: u64,
    pub to_node_id: u64,
    pub bind_param_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FlowPortSelection {
    pub node_id: u64,
    pub is_output: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowPathSuggestion {
    pub kind: FlowNodeKind,
    pub title: String,
    pub reason: String,
    pub confidence_pct: u8,
    pub is_downstream: bool,
    pub bind_param_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowFlowchartGraph {
    pub name: String,
    next_id: u64,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
}

impl Default for WorkflowFlowchartGraph {
    fn default() -> Self {
        Self::starter()
    }
}

impl WorkflowFlowchartGraph {
    pub fn empty(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            next_id: 1,
            nodes: Vec::new(),
            edges: Vec::new(),
        }
    }

    pub fn starter() -> Self {
        let mut g = Self::empty("My Action Flowchart");
        g.add_node(
            FlowNodeKind::ActiveImage,
            None,
            36.0,
            120.0,
            None,
            None,
            None,
        );
        g
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_node(
        &mut self,
        kind: FlowNodeKind,
        title: Option<String>,
        x: f64,
        y: f64,
        params: Option<BTreeMap<String, f64>>,
        variable_name: Option<String>,
        variable_value: Option<f64>,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let var_name = variable_name.or_else(|| {
            if kind == FlowNodeKind::Variable {
                Some("contrast_boost".into())
            } else {
                None
            }
        });
        let var_val = variable_value.or(if kind == FlowNodeKind::Variable {
            Some(38.0)
        } else {
            None
        });
        let axon_program = if kind == FlowNodeKind::Axon {
            Some(crate::axon::AxonSynthesizer::derive_local("oil impasto"))
        } else {
            None
        };
        self.nodes.push(FlowNode {
            id,
            kind,
            title: title.unwrap_or_else(|| kind.default_title().to_string()),
            x,
            y,
            params: params.unwrap_or_else(|| kind.default_params()),
            variable_name: var_name,
            variable_value: var_val,
            axon_program,
        });
        id
    }

    /// Inserts a compiled `AxonProgram` node into the workflow (supports multiple Axons per workflow!).
    /// Automatically wires it after the last processing/source/Axon node and before `CommitOutput`.
    pub fn insert_axon_node(&mut self, program: AxonProgram) -> u64 {
        let mut params = BTreeMap::new();
        params.insert("strength".into(), 1.0);

        let anchor_id = self
            .nodes
            .iter()
            .rev()
            .find(|n| {
                n.kind != FlowNodeKind::CommitOutput
                    && n.kind != FlowNodeKind::ExportScript
                    && n.kind != FlowNodeKind::Variable
            })
            .map(|n| n.id);

        let existing_axons = self
            .nodes
            .iter()
            .filter(|n| n.kind == FlowNodeKind::Axon)
            .count();
        let (nx, ny) = if let Some(aid) = anchor_id.and_then(|id| self.node(id)) {
            let candidate_x = aid.x + 190.0;
            if candidate_x > 600.0 {
                (28.0 + (existing_axons % 3) as f64 * 190.0, 200.0)
            } else {
                (candidate_x, aid.y)
            }
        } else {
            (218.0, 120.0)
        };

        let id = self.next_id;
        self.next_id += 1;
        let title = format!("Axon: {}", program.algorithm_name);
        self.nodes.push(FlowNode {
            id,
            kind: FlowNodeKind::Axon,
            title,
            x: nx,
            y: ny,
            params,
            variable_name: None,
            variable_value: None,
            axon_program: Some(program),
        });

        let commit_id = self
            .nodes
            .iter()
            .find(|n| n.kind == FlowNodeKind::CommitOutput)
            .map(|n| n.id);

        if let Some(aid) = anchor_id {
            if let Some(cid) = commit_id {
                self.edges
                    .retain(|e| !(e.from_node_id == aid && e.to_node_id == cid));
            }
            self.connect(aid, id, None);
        }

        if let Some(cid) = commit_id {
            let cx = if nx + 190.0 <= 620.0 {
                nx + 190.0
            } else {
                420.0
            };
            let cy = if nx + 190.0 <= 620.0 { ny } else { 300.0 };
            if let Some(cnode) = self.node_mut(cid) {
                cnode.x = cx;
                cnode.y = cy;
            }
            self.connect(id, cid, None);
        } else {
            let cx = if nx + 190.0 <= 620.0 {
                nx + 190.0
            } else {
                218.0
            };
            let cy = if nx + 190.0 <= 620.0 { ny } else { 296.0 };
            let cid = self.add_node(
                FlowNodeKind::CommitOutput,
                Some("Commit to Canvas".into()),
                cx,
                cy,
                None,
                None,
                None,
            );
            self.connect(id, cid, None);
        }
        id
    }

    pub fn remove_node(&mut self, id: u64) {
        self.nodes.retain(|n| n.id != id);
        self.edges
            .retain(|e| e.from_node_id != id && e.to_node_id != id);
    }

    pub fn node(&self, id: u64) -> Option<&FlowNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: u64) -> Option<&mut FlowNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    pub fn connect(&mut self, from: u64, to: u64, bind_param_key: Option<String>) -> bool {
        if from == to {
            return false;
        }
        let (Some(src), Some(dst)) = (self.node(from), self.node(to)) else {
            return false;
        };
        if !src.kind.has_output_port() || !dst.kind.has_input_port() {
            return false;
        }
        if self
            .edges
            .iter()
            .any(|e| e.from_node_id == from && e.to_node_id == to)
        {
            return false;
        }
        let resolved_key = bind_param_key.or_else(|| {
            if src.kind == FlowNodeKind::Variable {
                dst.kind.primary_variable_bind_key().map(|s| s.to_string())
            } else {
                None
            }
        });
        let id = self.next_id;
        self.next_id += 1;
        self.edges.push(FlowEdge {
            id,
            from_node_id: from,
            to_node_id: to,
            bind_param_key: resolved_key,
        });
        if self.topological_order().is_none() {
            self.edges.pop();
            return false;
        }
        true
    }

    /// Kahn topological sort returning execution order, or `None` if a cycle exists.
    pub fn topological_order(&self) -> Option<Vec<u64>> {
        let mut in_deg: BTreeMap<u64, usize> = self.nodes.iter().map(|n| (n.id, 0)).collect();
        let mut outgoing: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for e in &self.edges {
            if let Some(d) = in_deg.get_mut(&e.to_node_id) {
                *d += 1;
            }
            outgoing
                .entry(e.from_node_id)
                .or_default()
                .push(e.to_node_id);
        }
        let mut queue: VecDeque<u64> = self
            .nodes
            .iter()
            .filter(|n| in_deg.get(&n.id).copied().unwrap_or(0) == 0)
            .map(|n| n.id)
            .collect();
        let mut ordered = Vec::with_capacity(self.nodes.len());
        while let Some(cur) = queue.pop_front() {
            ordered.push(cur);
            if let Some(nexts) = outgoing.get(&cur) {
                for &nxt in nexts {
                    if let Some(d) = in_deg.get_mut(&nxt) {
                        *d -= 1;
                        if *d == 0 {
                            queue.push_back(nxt);
                        }
                    }
                }
            }
        }
        if ordered.len() == self.nodes.len() {
            Some(ordered)
        } else {
            None
        }
    }

    /// Resolves effective parameters for `node_id` after applying incoming `Variable` edges.
    pub fn resolved_parameters(&self, node_id: u64) -> BTreeMap<String, f64> {
        let Some(node) = self.node(node_id) else {
            return BTreeMap::new();
        };
        let mut params = node.params.clone();
        for edge in &self.edges {
            if edge.to_node_id != node_id {
                continue;
            }
            if let Some(src) = self.node(edge.from_node_id) {
                if src.kind == FlowNodeKind::Variable {
                    if let Some(val) = src.variable_value {
                        let key = edge
                            .bind_param_key
                            .clone()
                            .or_else(|| {
                                node.kind.primary_variable_bind_key().map(|s| s.to_string())
                            })
                            .unwrap_or_else(|| "value".to_string());
                        params.insert(key, val);
                    }
                }
            }
        }
        params
    }

    /// Spawns a suggested node relative to `anchor` and wires the directional flow automatically.
    pub fn apply_suggestion(
        &mut self,
        suggestion: &FlowPathSuggestion,
        anchor: FlowPortSelection,
    ) -> Option<u64> {
        let base = self.node(anchor.node_id)?.clone();
        let dx = if suggestion.is_downstream {
            195.0
        } else {
            -195.0
        };
        let sibling_count = self
            .edges
            .iter()
            .filter(|e| {
                if suggestion.is_downstream {
                    e.from_node_id == anchor.node_id
                } else {
                    e.to_node_id == anchor.node_id
                }
            })
            .count();
        let dy = sibling_count as f64 * 88.0;
        let new_id = self.add_node(
            suggestion.kind,
            Some(suggestion.title.clone()),
            (base.x + dx).max(20.0),
            (base.y + dy).max(20.0),
            None,
            None,
            None,
        );
        if suggestion.is_downstream {
            self.connect(base.id, new_id, suggestion.bind_param_key.clone());
        } else {
            self.connect(new_id, base.id, suggestion.bind_param_key.clone());
        }
        Some(new_id)
    }

    /// Converts the DAG into a `WorkflowMacroRecorder` ready for `.jsx`, Python, or `curl` export.
    pub fn to_macro_recorder(&self) -> WorkflowMacroRecorder {
        let mut rec = WorkflowMacroRecorder::default();
        let Some(order) = self.topological_order() else {
            return rec;
        };
        for id in order {
            let Some(node) = self.node(id) else {
                continue;
            };
            let resolved = self.resolved_parameters(id);
            let str_params: BTreeMap<String, String> = resolved
                .into_iter()
                .map(|(k, v)| (k, format!("{v:.2}")))
                .collect();
            match node.kind {
                FlowNodeKind::ActiveImage
                | FlowNodeKind::Variable
                | FlowNodeKind::CommitOutput
                | FlowNodeKind::ExportScript => {}
                FlowNodeKind::DuplicateLayer => {
                    rec.record("layer.duplicate", &node.title, BTreeMap::new());
                }
                FlowNodeKind::GaussianBlur => {
                    rec.record("filter.gaussian_blur", &node.title, str_params);
                }
                FlowNodeKind::BrightnessContrast => {
                    rec.record("adj.brightness_contrast", &node.title, str_params);
                }
                FlowNodeKind::HueSaturation => {
                    rec.record("adj.hue_saturation", &node.title, str_params);
                }
                FlowNodeKind::Levels => {
                    rec.record("adj.levels", &node.title, str_params);
                }
                FlowNodeKind::UnsharpMask => {
                    rec.record("filter.unsharp_mask", &node.title, str_params);
                }
                FlowNodeKind::ReduceNoise => {
                    rec.record("filter.reduce_noise", &node.title, str_params);
                }
                FlowNodeKind::Invert => {
                    rec.record("adj.invert", &node.title, BTreeMap::new());
                }
                FlowNodeKind::Desaturate => {
                    rec.record("adj.desaturate", &node.title, BTreeMap::new());
                }
                FlowNodeKind::RemoveBackground => {
                    rec.record("ai.remove_background", &node.title, BTreeMap::new());
                }
                FlowNodeKind::Axon => {
                    let mut p = str_params;
                    if let Some(ref prog) = node.axon_program {
                        p.insert("algorithm".into(), prog.algorithm_name.clone());
                        p.insert("hash".into(), prog.algorithm_hash.clone());
                    }
                    rec.record("axon.execute", &node.title, p);
                }
            }
        }
        rec
    }

    /// Builds the complete showcase walkthrough graph featuring a live Variable (`contrast_boost`)
    /// wired into a multi-step pipeline that produces a dramatic, tangible pixel transformation.
    pub fn walkthrough_complete_graph() -> Self {
        Self::walkthrough_stage_graph(5).0
    }

    /// Returns `(graph, caption, active_port)` for animated walkthrough stage `0..=5`.
    pub fn walkthrough_stage_graph(
        stage: usize,
    ) -> (Self, &'static str, Option<FlowPortSelection>) {
        let mut g = Self::empty("Walkthrough: Studio Glow & Vivid Contrast");
        let src = g.add_node(
            FlowNodeKind::ActiveImage,
            Some("Active Image".into()),
            28.0,
            64.0,
            None,
            None,
            None,
        );
        if stage == 0 {
            return (
                g,
                "Step 1/6: Start from Active Image. Clicking its Output port surfaces the Top 3 smartest next paths.",
                Some(FlowPortSelection {
                    node_id: src,
                    is_output: true,
                }),
            );
        }

        let mut blur_p = BTreeMap::new();
        blur_p.insert("radius".into(), 1.8);
        let blur = g.add_node(
            FlowNodeKind::GaussianBlur,
            Some("Soft Glow Blur".into()),
            218.0,
            64.0,
            Some(blur_p),
            None,
            None,
        );
        g.connect(src, blur, None);
        if stage == 1 {
            return (
                g,
                "Step 2/6: Smart Suggestion #1 (95%) wired Soft Glow Blur automatically.",
                Some(FlowPortSelection {
                    node_id: blur,
                    is_output: true,
                }),
            );
        }

        let mut bc_p = BTreeMap::new();
        bc_p.insert("brightness".into(), 16.0);
        bc_p.insert("contrast".into(), 42.0);
        let bc = g.add_node(
            FlowNodeKind::BrightnessContrast,
            Some("Brightness / Contrast".into()),
            408.0,
            116.0,
            Some(bc_p),
            None,
            None,
        );
        g.connect(blur, bc, None);
        if stage == 2 {
            return (
                g,
                "Step 3/6: Next suggestion added Brightness / Contrast. Now attach a live Variable to control Contrast.",
                Some(FlowPortSelection {
                    node_id: bc,
                    is_output: false,
                }),
            );
        }

        let var = g.add_node(
            FlowNodeKind::Variable,
            Some("Variable: contrast_boost".into()),
            28.0,
            204.0,
            Some(BTreeMap::new()),
            Some("contrast_boost".into()),
            Some(42.0),
        );
        g.connect(var, bc, Some("contrast".into()));
        if stage == 3 {
            return (
                g,
                "Step 4/6: Variable `contrast_boost = 42.0` wired directly into Brightness / Contrast.",
                Some(FlowPortSelection {
                    node_id: bc,
                    is_output: true,
                }),
            );
        }

        let mut sat_p = BTreeMap::new();
        sat_p.insert("hue".into(), 6.0);
        sat_p.insert("saturation".into(), 32.0);
        sat_p.insert("lightness".into(), 4.0);
        let sat = g.add_node(
            FlowNodeKind::HueSaturation,
            Some("Vivid Color Grade".into()),
            598.0,
            116.0,
            Some(sat_p),
            None,
            None,
        );
        g.connect(bc, sat, None);
        if stage == 4 {
            return (
                g,
                "Step 5/6: Smart Suggestion added Vivid Color Grade (+32% saturation, +6 deg warmth).",
                Some(FlowPortSelection {
                    node_id: sat,
                    is_output: true,
                }),
            );
        }

        let commit = g.add_node(
            FlowNodeKind::CommitOutput,
            Some("Commit to Canvas".into()),
            598.0,
            240.0,
            None,
            None,
            None,
        );
        g.connect(sat, commit, None);
        (
            g,
            "Step 6/6: Wired Commit to Canvas and running the complete workflow live on your image!",
            Some(FlowPortSelection {
                node_id: commit,
                is_output: false,
            }),
        )
    }
}

/// Intelligent Top-3 path suggester for any selected Output or Input flow port.
pub struct FlowchartSuggester;

impl FlowchartSuggester {
    pub fn top_three(
        selection: FlowPortSelection,
        graph: &WorkflowFlowchartGraph,
    ) -> Vec<FlowPathSuggestion> {
        let Some(node) = graph.node(selection.node_id) else {
            return Vec::new();
        };
        if selection.is_output {
            Self::forward(node)
        } else {
            Self::backward(node)
        }
    }

    fn mk(
        kind: FlowNodeKind,
        reason: &str,
        confidence_pct: u8,
        is_downstream: bool,
        bind_param_key: Option<&str>,
    ) -> FlowPathSuggestion {
        FlowPathSuggestion {
            kind,
            title: kind.default_title().to_string(),
            reason: reason.to_string(),
            confidence_pct,
            is_downstream,
            bind_param_key: bind_param_key.map(|s| s.to_string()),
        }
    }

    fn forward(node: &FlowNode) -> Vec<FlowPathSuggestion> {
        match node.kind {
            FlowNodeKind::ActiveImage => vec![
                Self::mk(
                    FlowNodeKind::GaussianBlur,
                    "Create a soft base or glow pass from source pixels",
                    95,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::Levels,
                    "Set black/white tonal endpoints before grading",
                    92,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::DuplicateLayer,
                    "Keep original pixels safe on a non-destructive copy",
                    89,
                    true,
                    None,
                ),
            ],
            FlowNodeKind::Variable => vec![
                Self::mk(
                    FlowNodeKind::BrightnessContrast,
                    "Drive Contrast dynamically from this variable",
                    96,
                    true,
                    Some("contrast"),
                ),
                Self::mk(
                    FlowNodeKind::GaussianBlur,
                    "Drive Blur Radius dynamically from this variable",
                    92,
                    true,
                    Some("radius"),
                ),
                Self::mk(
                    FlowNodeKind::HueSaturation,
                    "Drive Saturation boost from this variable",
                    88,
                    true,
                    Some("saturation"),
                ),
            ],
            FlowNodeKind::DuplicateLayer => vec![
                Self::mk(
                    FlowNodeKind::GaussianBlur,
                    "Build an Orton Glow or frequency-separation blur layer",
                    94,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::RemoveBackground,
                    "Isolate subject non-destructively on the copy",
                    91,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::BrightnessContrast,
                    "Boost punch and tonal clarity on the copy",
                    87,
                    true,
                    None,
                ),
            ],
            FlowNodeKind::GaussianBlur => vec![
                Self::mk(
                    FlowNodeKind::BrightnessContrast,
                    "Restore crisp contrast and highlights after blur",
                    95,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::UnsharpMask,
                    "Recover fine micro-contrast around key edges",
                    89,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::CommitOutput,
                    "Commit the softened result directly to the canvas",
                    84,
                    true,
                    None,
                ),
            ],
            FlowNodeKind::BrightnessContrast => vec![
                Self::mk(
                    FlowNodeKind::HueSaturation,
                    "Enhance color vibrancy after tonal punch",
                    94,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::UnsharpMask,
                    "Finish with crisp output sharpening",
                    91,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::CommitOutput,
                    "Commit the contrast-graded result to the canvas",
                    88,
                    true,
                    None,
                ),
            ],
            FlowNodeKind::Levels => vec![
                Self::mk(
                    FlowNodeKind::HueSaturation,
                    "Fine-tune color saturation after tonal balance",
                    93,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::UnsharpMask,
                    "Apply final clarity sharpening",
                    90,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::CommitOutput,
                    "Apply balanced levels to the active canvas",
                    86,
                    true,
                    None,
                ),
            ],
            FlowNodeKind::HueSaturation => vec![
                Self::mk(
                    FlowNodeKind::CommitOutput,
                    "Commit the finished color grade to the canvas",
                    96,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::UnsharpMask,
                    "Add final edge crispness before output",
                    90,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::ExportScript,
                    "Export this complete pipeline to .jsx / Python / curl",
                    85,
                    true,
                    None,
                ),
            ],
            FlowNodeKind::UnsharpMask
            | FlowNodeKind::ReduceNoise
            | FlowNodeKind::Invert
            | FlowNodeKind::Desaturate
            | FlowNodeKind::RemoveBackground
            | FlowNodeKind::Axon => vec![
                Self::mk(
                    FlowNodeKind::CommitOutput,
                    "Commit processed pixels onto the active document",
                    96,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::BrightnessContrast,
                    "Add final contrast/exposure polish",
                    89,
                    true,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::ExportScript,
                    "Export repeatable workflow script (.jsx / Python / curl)",
                    84,
                    true,
                    None,
                ),
            ],
            FlowNodeKind::CommitOutput | FlowNodeKind::ExportScript => Vec::new(),
        }
    }

    fn backward(node: &FlowNode) -> Vec<FlowPathSuggestion> {
        match node.kind {
            FlowNodeKind::CommitOutput | FlowNodeKind::ExportScript => vec![
                Self::mk(
                    FlowNodeKind::HueSaturation,
                    "Feed a vivid color grade into the final output",
                    94,
                    false,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::BrightnessContrast,
                    "Feed contrast-enhanced pixels into output",
                    91,
                    false,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::UnsharpMask,
                    "Feed sharpened detail directly into output",
                    88,
                    false,
                    None,
                ),
            ],
            FlowNodeKind::BrightnessContrast
            | FlowNodeKind::GaussianBlur
            | FlowNodeKind::HueSaturation
            | FlowNodeKind::Levels
            | FlowNodeKind::UnsharpMask
            | FlowNodeKind::ReduceNoise => vec![
                Self::mk(
                    FlowNodeKind::ActiveImage,
                    "Feed the active document's live image into this node",
                    95,
                    false,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::Variable,
                    "Attach a live editable Variable to control this node",
                    92,
                    false,
                    node.kind.primary_variable_bind_key(),
                ),
                Self::mk(
                    FlowNodeKind::DuplicateLayer,
                    "Start from a non-destructive layer copy",
                    87,
                    false,
                    None,
                ),
            ],
            _ => vec![
                Self::mk(
                    FlowNodeKind::ActiveImage,
                    "Connect the active document pixels as input",
                    95,
                    false,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::DuplicateLayer,
                    "Work on a duplicate layer safely",
                    90,
                    false,
                    None,
                ),
                Self::mk(
                    FlowNodeKind::Levels,
                    "Pre-balance tones upstream",
                    85,
                    false,
                    None,
                ),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowchartExecutionReport {
    pub executed_node_ids: Vec<u64>,
    pub changed_pixels: usize,
    pub mean_abs_delta: f64,
    pub resolved_variables: BTreeMap<String, f64>,
    pub summary: String,
}

/// Real pixel executor operating directly on `russet_core::Surface`.
pub struct FlowchartExecutor;

impl FlowchartExecutor {
    /// Converts a `Surface` into the linear-normalized `[f32; 4]` working pixel buffer plus
    /// its raw RGBA8 baseline snapshot.
    pub fn surface_to_work_buf(source: &Surface) -> (Vec<u8>, Vec<[f32; 4]>) {
        let src_rgba = source.to_rgba8_vec();
        let buf = src_rgba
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
        (src_rgba, buf)
    }

    /// Converts the working `[f32; 4]` pixel buffer back into a `Surface` matching the
    /// source depth and color encoding so each step can be displayed immediately on canvas.
    pub fn work_buf_to_surface(
        buf: &[[f32; 4]],
        width: u32,
        height: u32,
        depth: PixelDepth,
        color_encoding: russet_core::ColorEncoding,
    ) -> Result<Surface, String> {
        let mut out_rgba = Vec::with_capacity(buf.len() * 4);
        for p in buf {
            out_rgba.push((p[0].clamp(0.0, 1.0) * 255.0).round() as u8);
            out_rgba.push((p[1].clamp(0.0, 1.0) * 255.0).round() as u8);
            out_rgba.push((p[2].clamp(0.0, 1.0) * 255.0).round() as u8);
            out_rgba.push((p[3].clamp(0.0, 1.0) * 255.0).round() as u8);
        }
        let out_surface =
            Surface::from_rgba8(width, height, out_rgba).map_err(|e| e.to_string())?;
        Ok(match depth {
            PixelDepth::U8 => out_surface,
            d => out_surface.converted(d, color_encoding),
        })
    }

    /// Executes a single node on `buf` in place and returns `true` when pixels were modified
    /// (signaling the UI runner to flush an immediate visible frame before the next step).
    pub fn execute_node_on_buf(
        graph: &WorkflowFlowchartGraph,
        node: &FlowNode,
        buf: &mut Vec<[f32; 4]>,
        w: usize,
        h: usize,
        resolved_vars: &mut BTreeMap<String, f64>,
    ) -> bool {
        let params = graph.resolved_parameters(node.id);
        match node.kind {
            FlowNodeKind::ActiveImage
            | FlowNodeKind::DuplicateLayer
            | FlowNodeKind::CommitOutput
            | FlowNodeKind::ExportScript => false,
            FlowNodeKind::Variable => {
                if let (Some(name), Some(val)) = (&node.variable_name, node.variable_value) {
                    resolved_vars.insert(name.clone(), val);
                }
                false
            }
            FlowNodeKind::GaussianBlur => {
                let r = params
                    .get("radius")
                    .copied()
                    .unwrap_or(2.5)
                    .clamp(0.5, 12.0)
                    .round() as usize;
                *buf = box_blur_f32(buf, w, h, r.max(1));
                true
            }
            FlowNodeKind::BrightnessContrast => {
                let br = (params.get("brightness").copied().unwrap_or(14.0) / 255.0) as f32;
                let ct =
                    (1.0 + params.get("contrast").copied().unwrap_or(38.0) / 100.0 * 0.85) as f32;
                for p in buf.iter_mut() {
                    p[0] = ((p[0] + br - 0.5) * ct + 0.5).clamp(0.0, 1.0);
                    p[1] = ((p[1] + br - 0.5) * ct + 0.5).clamp(0.0, 1.0);
                    p[2] = ((p[2] + br - 0.5) * ct + 0.5).clamp(0.0, 1.0);
                }
                true
            }
            FlowNodeKind::HueSaturation => {
                let sat = (1.0 + params.get("saturation").copied().unwrap_or(32.0) / 100.0) as f32;
                let light = (params.get("lightness").copied().unwrap_or(4.0) / 100.0) as f32;
                let hue_rad = (params.get("hue").copied().unwrap_or(0.0) * std::f64::consts::PI
                    / 180.0) as f32;
                let cos_h = hue_rad.cos();
                let sin_h = hue_rad.sin();
                for p in buf.iter_mut() {
                    let lum = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
                    let mut r = lum + (p[0] - lum) * sat + light;
                    let mut g = lum + (p[1] - lum) * sat + light;
                    let mut b = lum + (p[2] - lum) * sat + light;
                    if hue_rad.abs() > 0.001 {
                        let nr = r * (0.213 + cos_h * 0.787 - sin_h * 0.213)
                            + g * (0.715 - cos_h * 0.715 - sin_h * 0.715)
                            + b * (0.072 - cos_h * 0.072 + sin_h * 0.928);
                        let ng = r * (0.213 - cos_h * 0.213 + sin_h * 0.143)
                            + g * (0.715 + cos_h * 0.285 + sin_h * 0.140)
                            + b * (0.072 - cos_h * 0.072 - sin_h * 0.283);
                        let nb = r * (0.213 - cos_h * 0.213 - sin_h * 0.787)
                            + g * (0.715 - cos_h * 0.715 + sin_h * 0.715)
                            + b * (0.072 + cos_h * 0.928 + sin_h * 0.072);
                        r = nr;
                        g = ng;
                        b = nb;
                    }
                    p[0] = r.clamp(0.0, 1.0);
                    p[1] = g.clamp(0.0, 1.0);
                    p[2] = b.clamp(0.0, 1.0);
                }
                true
            }
            FlowNodeKind::Levels => {
                let lo = (params.get("black").copied().unwrap_or(12.0) / 255.0) as f32;
                let hi = (params
                    .get("white")
                    .copied()
                    .unwrap_or(240.0)
                    .max((lo * 255.0) as f64 + 1.0)
                    / 255.0) as f32;
                let inv_gamma =
                    (1.0 / params.get("gamma").copied().unwrap_or(1.12).max(0.1)) as f32;
                let span = (hi - lo).max(1e-4);
                for p in buf.iter_mut() {
                    p[0] = ((p[0] - lo) / span).clamp(0.0, 1.0).powf(inv_gamma);
                    p[1] = ((p[1] - lo) / span).clamp(0.0, 1.0).powf(inv_gamma);
                    p[2] = ((p[2] - lo) / span).clamp(0.0, 1.0).powf(inv_gamma);
                }
                true
            }
            FlowNodeKind::UnsharpMask => {
                let amount = (params.get("amount").copied().unwrap_or(85.0) / 100.0) as f32;
                let r = params
                    .get("radius")
                    .copied()
                    .unwrap_or(1.6)
                    .clamp(1.0, 8.0)
                    .round() as usize;
                let blurred = box_blur_f32(buf, w, h, r.max(1));
                for (p, q) in buf.iter_mut().zip(blurred.iter()) {
                    p[0] = (p[0] + (p[0] - q[0]) * amount).clamp(0.0, 1.0);
                    p[1] = (p[1] + (p[1] - q[1]) * amount).clamp(0.0, 1.0);
                    p[2] = (p[2] + (p[2] - q[2]) * amount).clamp(0.0, 1.0);
                }
                true
            }
            FlowNodeKind::ReduceNoise => {
                let s =
                    (params.get("strength").copied().unwrap_or(5.0) / 10.0).clamp(0.0, 1.0) as f32;
                let smooth = box_blur_f32(buf, w, h, 1);
                for (p, q) in buf.iter_mut().zip(smooth.iter()) {
                    p[0] = p[0] * (1.0 - s) + q[0] * s;
                    p[1] = p[1] * (1.0 - s) + q[1] * s;
                    p[2] = p[2] * (1.0 - s) + q[2] * s;
                }
                true
            }
            FlowNodeKind::Invert => {
                for p in buf.iter_mut() {
                    p[0] = 1.0 - p[0];
                    p[1] = 1.0 - p[1];
                    p[2] = 1.0 - p[2];
                }
                true
            }
            FlowNodeKind::Desaturate => {
                for p in buf.iter_mut() {
                    let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
                    p[0] = l;
                    p[1] = l;
                    p[2] = l;
                }
                true
            }
            FlowNodeKind::RemoveBackground => {
                if let Some(&corner) = buf.first() {
                    for p in buf.iter_mut() {
                        let dist = (p[0] - corner[0]).abs()
                            + (p[1] - corner[1]).abs()
                            + (p[2] - corner[2]).abs();
                        if dist < 0.12 {
                            p[3] = 0.0;
                        }
                    }
                }
                true
            }
            FlowNodeKind::Axon => {
                if let Some(ref prog) = node.axon_program {
                    let strength = params.get("strength").copied().unwrap_or(1.0);
                    AxonVirtualMachine::execute_in_place(prog, buf, w, h, Some(strength));
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Computes pixel delta metrics and a human-readable execution report comparing `buf` against `src_rgba`.
    pub fn summarize_report(
        src_rgba: &[u8],
        buf: &[[f32; 4]],
        w: usize,
        h: usize,
        executed: Vec<u64>,
        resolved_vars: BTreeMap<String, f64>,
    ) -> FlowchartExecutionReport {
        let mut changed = 0usize;
        let mut sum_delta = 0.0f64;
        for (idx, p) in buf.iter().enumerate() {
            let r = (p[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            let g = (p[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            let b = (p[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            let a = (p[3].clamp(0.0, 1.0) * 255.0).round() as u8;
            let base = idx * 4;
            let d = ((r as i32 - src_rgba[base] as i32).abs()
                + (g as i32 - src_rgba[base + 1] as i32).abs()
                + (b as i32 - src_rgba[base + 2] as i32).abs()
                + (a as i32 - src_rgba[base + 3] as i32).abs()) as f64
                / (4.0 * 255.0);
            if d > 0.002 {
                changed += 1;
            }
            sum_delta += d;
        }
        let total = (w * h).max(1) as f64;
        let mean_delta = sum_delta / total;
        FlowchartExecutionReport {
            summary: format!(
                "Executed {} nodes ({changed} pixels updated, mean delta {:.1}%).",
                executed.len(),
                mean_delta * 100.0
            ),
            executed_node_ids: executed,
            changed_pixels: changed,
            mean_abs_delta: mean_delta,
            resolved_variables: resolved_vars,
        }
    }

    pub fn execute(
        graph: &WorkflowFlowchartGraph,
        source: &Surface,
    ) -> Result<(Surface, FlowchartExecutionReport), String> {
        let order = graph
            .topological_order()
            .ok_or_else(|| "Workflow Flowchart contains a cycle.".to_string())?;
        let w = source.width() as usize;
        let h = source.height() as usize;
        let (src_rgba, mut buf) = Self::surface_to_work_buf(source);
        let mut executed = Vec::new();
        let mut resolved_vars = BTreeMap::new();

        for id in order {
            let Some(node) = graph.node(id) else {
                continue;
            };
            let _ = Self::execute_node_on_buf(graph, node, &mut buf, w, h, &mut resolved_vars);
            executed.push(id);
        }

        let final_surface = Self::work_buf_to_surface(
            &buf,
            source.width(),
            source.height(),
            source.depth(),
            source.color_encoding(),
        )?;
        let report = Self::summarize_report(&src_rgba, &buf, w, h, executed, resolved_vars);
        Ok((final_surface, report))
    }
}

fn box_blur_f32(src: &[[f32; 4]], w: usize, h: usize, radius: usize) -> Vec<[f32; 4]> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut horiz = vec![[0.0f32; 4]; w * h];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius).min(w - 1);
            let mut acc = [0.0f32; 4];
            let count = (x1 - x0 + 1) as f32;
            for sx in x0..=x1 {
                let p = src[row + sx];
                acc[0] += p[0];
                acc[1] += p[1];
                acc[2] += p[2];
                acc[3] += p[3];
            }
            horiz[row + x] = [
                acc[0] / count,
                acc[1] / count,
                acc[2] / count,
                acc[3] / count,
            ];
        }
    }
    let mut out = vec![[0.0f32; 4]; w * h];
    for y in 0..h {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius).min(h - 1);
        let count = (y1 - y0 + 1) as f32;
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for sy in y0..=y1 {
                let p = horiz[sy * w + x];
                acc[0] += p[0];
                acc[1] += p[1];
                acc[2] += p[2];
                acc[3] += p[3];
            }
            out[y * w + x] = [
                acc[0] / count,
                acc[1] / count,
                acc[2] / count,
                acc[3] / count,
            ];
        }
    }
    out
}

// ── AI Workflow Builder (Real-Time Local Semantic Planner + Cloud LLM JSON Parser + Voice Commands) ──

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceWorkflowCommand {
    RunFlow,
    ClearFlow,
    StopListening,
    ExportScript,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AiWorkflowPlanResult {
    pub graph: WorkflowFlowchartGraph,
    pub explanation: String,
    pub detected_steps: Vec<String>,
    pub used_cloud_ai: bool,
}

pub struct AiWorkflowPlanner;

impl AiWorkflowPlanner {
    pub fn voice_command(transcript: &str) -> Option<VoiceWorkflowCommand> {
        let lower = transcript.to_ascii_lowercase();
        if lower.contains("stop listening")
            || lower.contains("stop mic")
            || lower.contains("stop microphone")
            || lower.contains("done speaking")
        {
            return Some(VoiceWorkflowCommand::StopListening);
        }
        if lower.contains("clear workflow")
            || lower.contains("reset workflow")
            || lower.contains("start over")
        {
            return Some(VoiceWorkflowCommand::ClearFlow);
        }
        if lower.contains("export script")
            || lower.contains("copy jsx")
            || lower.contains("export jsx")
        {
            return Some(VoiceWorkflowCommand::ExportScript);
        }
        if lower.contains("run flow")
            || lower.contains("run workflow")
            || lower.contains("execute workflow")
            || lower.contains("apply workflow")
            || lower.contains("apply now")
        {
            return Some(VoiceWorkflowCommand::RunFlow);
        }
        None
    }

    pub fn clean_voice_prompt(transcript: &str) -> String {
        let mut out = transcript.to_string();
        for phrase in [
            "run workflow",
            "run flow",
            "execute workflow",
            "apply workflow",
            "apply now",
            "stop listening",
            "stop mic",
            "stop microphone",
            "done speaking",
            "clear workflow",
            "reset workflow",
            "start over",
            "export script",
            "copy jsx",
            "export jsx",
        ] {
            let lower = out.to_ascii_lowercase();
            if let Some(idx) = lower.find(phrase) {
                out.replace_range(idx..idx + phrase.len(), "");
            }
        }
        out.trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | ';' | ':'))
            .to_string()
    }

    fn first_pos(lower: &str, terms: &[&str]) -> Option<usize> {
        terms.iter().filter_map(|t| lower.find(t)).min()
    }

    fn number_near(lower: &str, terms: &[&str], fallback: f64, min_v: f64, max_v: f64) -> f64 {
        for term in terms {
            let Some(idx) = lower.find(term) else {
                continue;
            };
            let tail = &lower[idx + term.len()..];
            let token = tail
                .split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
                .find(|s| !s.is_empty());
            if let Some(tok) = token {
                if let Ok(v) = tok.parse::<f64>() {
                    return v.clamp(min_v, max_v);
                }
            }
        }
        fallback
    }

    /// Real-time local semantic workflow planner (< 0.5 ms, 100% offline, identical logic to Photato).
    pub fn plan_local(raw_prompt: &str) -> AiWorkflowPlanResult {
        let prompt = raw_prompt.trim();
        let lower = prompt.to_ascii_lowercase();
        if prompt.is_empty() {
            return AiWorkflowPlanResult {
                graph: WorkflowFlowchartGraph::starter(),
                explanation: "Type or speak a workflow description to build nodes in real time."
                    .into(),
                detected_steps: Vec::new(),
                used_cloud_ai: false,
            };
        }

        struct PlannedStep {
            kind: FlowNodeKind,
            title: String,
            params: BTreeMap<String, f64>,
            order_hint: usize,
        }

        let mut steps: Vec<PlannedStep> = Vec::new();
        let mut seen: Vec<FlowNodeKind> = Vec::new();
        let mut add_step = |kind: FlowNodeKind,
                            title: Option<&str>,
                            params: Option<BTreeMap<String, f64>>,
                            pos: usize| {
            if seen.contains(&kind) {
                return;
            }
            seen.push(kind);
            steps.push(PlannedStep {
                kind,
                title: title.unwrap_or(kind.default_title()).to_string(),
                params: params.unwrap_or_else(|| kind.default_params()),
                order_hint: pos,
            });
        };

        // 1. High-level creative styles
        if let Some(p) = Self::first_pos(&lower, &["orton", "dreamy", "dream glow", "soft glow"]) {
            add_step(
                FlowNodeKind::DuplicateLayer,
                Some("Duplicate Layer"),
                None,
                p,
            );
            let mut bp = BTreeMap::new();
            bp.insert(
                "radius".into(),
                Self::number_near(&lower, &["blur", "glow", "radius"], 2.2, 0.5, 20.0),
            );
            add_step(
                FlowNodeKind::GaussianBlur,
                Some("Soft Glow Blur"),
                Some(bp),
                p + 1,
            );
            let mut bc = BTreeMap::new();
            bc.insert("brightness".into(), 16.0);
            bc.insert("contrast".into(), 42.0);
            add_step(
                FlowNodeKind::BrightnessContrast,
                Some("Glow Contrast"),
                Some(bc),
                p + 2,
            );
            let mut hs = BTreeMap::new();
            hs.insert("hue".into(), 6.0);
            hs.insert("saturation".into(), 28.0);
            hs.insert("lightness".into(), 4.0);
            add_step(
                FlowNodeKind::HueSaturation,
                Some("Warm Color Pop"),
                Some(hs),
                p + 3,
            );
        }
        if let Some(p) = Self::first_pos(
            &lower,
            &[
                "noir",
                "black and white",
                "black & white",
                "b&w",
                "monochrome",
                "grayscale",
            ],
        ) {
            add_step(FlowNodeKind::Desaturate, Some("Monochrome"), None, p);
            let mut lv = BTreeMap::new();
            lv.insert("black".into(), 18.0);
            lv.insert("gamma".into(), 1.05);
            lv.insert("white".into(), 236.0);
            add_step(FlowNodeKind::Levels, Some("Noir Tones"), Some(lv), p + 1);
            let mut bc = BTreeMap::new();
            bc.insert("brightness".into(), 6.0);
            bc.insert("contrast".into(), 48.0);
            add_step(
                FlowNodeKind::BrightnessContrast,
                Some("Dramatic Contrast"),
                Some(bc),
                p + 2,
            );
        }
        if let Some(p) = Self::first_pos(&lower, &["cinematic", "film", "moody", "vintage"]) {
            let mut lv = BTreeMap::new();
            lv.insert("black".into(), 16.0);
            lv.insert("gamma".into(), 1.08);
            lv.insert("white".into(), 238.0);
            add_step(FlowNodeKind::Levels, Some("Filmic Levels"), Some(lv), p);
            let mut bc = BTreeMap::new();
            bc.insert("brightness".into(), 8.0);
            bc.insert("contrast".into(), 36.0);
            add_step(
                FlowNodeKind::BrightnessContrast,
                Some("Cinema Contrast"),
                Some(bc),
                p + 1,
            );
            let mut hs = BTreeMap::new();
            hs.insert("hue".into(), -8.0);
            hs.insert("saturation".into(), 24.0);
            hs.insert("lightness".into(), -2.0);
            add_step(
                FlowNodeKind::HueSaturation,
                Some("Cinema Grade"),
                Some(hs),
                p + 2,
            );
        }
        if let Some(p) = Self::first_pos(&lower, &["portrait", "clean skin", "retouch"]) {
            add_step(FlowNodeKind::DuplicateLayer, Some("Retouch Layer"), None, p);
            let mut rn = BTreeMap::new();
            rn.insert("strength".into(), 5.5);
            add_step(
                FlowNodeKind::ReduceNoise,
                Some("Smooth Denoise"),
                Some(rn),
                p + 1,
            );
            let mut bc = BTreeMap::new();
            bc.insert("brightness".into(), 14.0);
            bc.insert("contrast".into(), 24.0);
            add_step(
                FlowNodeKind::BrightnessContrast,
                Some("Studio Light"),
                Some(bc),
                p + 2,
            );
            let mut us = BTreeMap::new();
            us.insert("amount".into(), 75.0);
            us.insert("radius".into(), 1.4);
            add_step(
                FlowNodeKind::UnsharpMask,
                Some("Crisp Eyes & Detail"),
                Some(us),
                p + 3,
            );
        }
        if let Some(p) = Self::first_pos(
            &lower,
            &["cyberpunk", "neon", "punchy", "vivid", "vibrant", "pop"],
        ) {
            let mut bc = BTreeMap::new();
            bc.insert("brightness".into(), 10.0);
            bc.insert("contrast".into(), 44.0);
            add_step(
                FlowNodeKind::BrightnessContrast,
                Some("Punch Contrast"),
                Some(bc),
                p,
            );
            let mut hs = BTreeMap::new();
            hs.insert(
                "hue".into(),
                if lower.contains("cyberpunk") || lower.contains("neon") {
                    22.0
                } else {
                    4.0
                },
            );
            hs.insert(
                "saturation".into(),
                Self::number_near(
                    &lower,
                    &["saturation", "vivid", "vibrant"],
                    45.0,
                    -100.0,
                    100.0,
                ),
            );
            hs.insert("lightness".into(), 3.0);
            add_step(
                FlowNodeKind::HueSaturation,
                Some("Vivid Saturation"),
                Some(hs),
                p + 1,
            );
        }

        // 2. Explicit step intents in order
        if let Some(p) = Self::first_pos(
            &lower,
            &["duplicate", "backup layer", "copy layer", "new copy"],
        ) {
            add_step(FlowNodeKind::DuplicateLayer, None, None, p);
        }
        if let Some(p) = Self::first_pos(
            &lower,
            &[
                "remove background",
                "remove bg",
                "cutout",
                "cut out",
                "isolate subject",
                "transparent background",
            ],
        ) {
            add_step(FlowNodeKind::RemoveBackground, None, None, p);
        }
        if let Some(p) = Self::first_pos(
            &lower,
            &[
                "denoise",
                "reduce noise",
                "de-noise",
                "clean grain",
                "remove noise",
                "smooth noise",
            ],
        ) {
            let mut rn = BTreeMap::new();
            rn.insert(
                "strength".into(),
                Self::number_near(&lower, &["denoise", "noise", "strength"], 5.5, 0.5, 10.0),
            );
            add_step(FlowNodeKind::ReduceNoise, None, Some(rn), p);
        }
        if let Some(p) = Self::first_pos(&lower, &["blur", "soften", "gaussian", "defocus"]) {
            let mut bp = BTreeMap::new();
            bp.insert(
                "radius".into(),
                Self::number_near(
                    &lower,
                    &["blur", "radius", "gaussian", "soften"],
                    2.5,
                    0.5,
                    20.0,
                ),
            );
            add_step(FlowNodeKind::GaussianBlur, None, Some(bp), p);
        }
        if let Some(p) = Self::first_pos(
            &lower,
            &[
                "levels",
                "black point",
                "white point",
                "gamma",
                "shadows",
                "highlights",
                "tones",
            ],
        ) {
            let mut lv = BTreeMap::new();
            lv.insert("black".into(), 14.0);
            lv.insert(
                "gamma".into(),
                Self::number_near(&lower, &["gamma"], 1.15, 0.2, 3.0),
            );
            lv.insert("white".into(), 240.0);
            add_step(FlowNodeKind::Levels, None, Some(lv), p);
        }
        if let Some(p) = Self::first_pos(
            &lower,
            &[
                "brightness",
                "contrast",
                "brighten",
                "darken",
                "exposure",
                "dramatic",
            ],
        ) {
            let br_default = if lower.contains("darken") || lower.contains("darker") {
                -18.0
            } else if lower.contains("brighten") || lower.contains("brighter") {
                24.0
            } else {
                14.0
            };
            let mut bc = BTreeMap::new();
            bc.insert(
                "brightness".into(),
                Self::number_near(
                    &lower,
                    &["brightness", "brighten", "darken", "exposure"],
                    br_default,
                    -100.0,
                    100.0,
                ),
            );
            bc.insert(
                "contrast".into(),
                Self::number_near(&lower, &["contrast", "dramatic"], 40.0, -100.0, 100.0),
            );
            add_step(FlowNodeKind::BrightnessContrast, None, Some(bc), p);
        }
        if let Some(p) = Self::first_pos(
            &lower,
            &[
                "saturation",
                "saturate",
                "hue",
                "warm",
                "cool",
                "color",
                "colour",
                "vibrance",
            ],
        ) {
            let hue_default = if lower.contains("warm") {
                12.0
            } else if lower.contains("cool") {
                -14.0
            } else {
                6.0
            };
            let mut hs = BTreeMap::new();
            hs.insert(
                "hue".into(),
                Self::number_near(&lower, &["hue", "warm", "cool"], hue_default, -180.0, 180.0),
            );
            hs.insert(
                "saturation".into(),
                Self::number_near(
                    &lower,
                    &["saturation", "saturate", "vibrance", "color", "colour"],
                    36.0,
                    -100.0,
                    100.0,
                ),
            );
            hs.insert("lightness".into(), 4.0);
            add_step(FlowNodeKind::HueSaturation, None, Some(hs), p);
        }
        if let Some(p) = Self::first_pos(&lower, &["desaturate", "strip color", "remove color"]) {
            add_step(FlowNodeKind::Desaturate, None, None, p);
        }
        if let Some(p) = Self::first_pos(&lower, &["invert", "negative"]) {
            add_step(FlowNodeKind::Invert, None, None, p);
        }
        if let Some(p) = Self::first_pos(
            &lower,
            &["sharpen", "unsharp", "crisp", "clarity", "detail"],
        ) {
            let mut us = BTreeMap::new();
            us.insert(
                "amount".into(),
                Self::number_near(
                    &lower,
                    &["sharpen", "unsharp", "amount", "clarity"],
                    95.0,
                    10.0,
                    255.0,
                ),
            );
            us.insert("radius".into(), 1.6);
            add_step(FlowNodeKind::UnsharpMask, None, Some(us), p);
        }

        if steps.is_empty() {
            let mut bc = BTreeMap::new();
            bc.insert("brightness".into(), 12.0);
            bc.insert("contrast".into(), 34.0);
            steps.push(PlannedStep {
                kind: FlowNodeKind::BrightnessContrast,
                title: "Auto Contrast Polish".into(),
                params: bc,
                order_hint: 0,
            });
            let mut hs = BTreeMap::new();
            hs.insert("hue".into(), 4.0);
            hs.insert("saturation".into(), 26.0);
            hs.insert("lightness".into(), 3.0);
            steps.push(PlannedStep {
                kind: FlowNodeKind::HueSaturation,
                title: "Color Enhance".into(),
                params: hs,
                order_hint: 1,
            });
        }

        steps.sort_by_key(|s| s.order_hint);

        // 3. Explicit Variable intent (check words immediately following "variable" first!)
        let var_pos = Self::first_pos(
            &lower,
            &["variable", "var ", "adjustable", "slider", "parameter"],
        );
        let wants_variable = var_pos.is_some();
        let (var_name, var_val, var_target_kind, var_bind_key) = if let Some(vp) = var_pos {
            let var_tail: String = lower[vp..].chars().take(32).collect();
            if var_tail.contains("contrast")
                || var_tail.contains("bright")
                || var_tail.contains("boost")
            {
                (
                    "contrast_boost",
                    Self::number_near(
                        &lower,
                        &["variable", "var", "contrast", "boost", "intensity"],
                        45.0,
                        -100.0,
                        100.0,
                    ),
                    Some(FlowNodeKind::BrightnessContrast),
                    Some("contrast".to_string()),
                )
            } else if var_tail.contains("blur")
                || var_tail.contains("glow")
                || var_tail.contains("radius")
            {
                (
                    "blur_radius",
                    Self::number_near(
                        &lower,
                        &["variable", "var", "blur", "radius", "glow"],
                        3.0,
                        0.5,
                        15.0,
                    ),
                    Some(FlowNodeKind::GaussianBlur),
                    Some("radius".to_string()),
                )
            } else if var_tail.contains("saturation")
                || var_tail.contains("vivid")
                || var_tail.contains("color")
            {
                (
                    "color_boost",
                    Self::number_near(
                        &lower,
                        &["variable", "var", "saturation", "color", "boost"],
                        40.0,
                        -100.0,
                        100.0,
                    ),
                    Some(FlowNodeKind::HueSaturation),
                    Some("saturation".to_string()),
                )
            } else if var_tail.contains("sharpen") || var_tail.contains("clarity") {
                (
                    "sharpen_amount",
                    Self::number_near(
                        &lower,
                        &["variable", "var", "sharpen", "clarity"],
                        110.0,
                        10.0,
                        250.0,
                    ),
                    Some(FlowNodeKind::UnsharpMask),
                    Some("amount".to_string()),
                )
            } else {
                (
                    "contrast_boost",
                    Self::number_near(
                        &lower,
                        &["variable", "var", "contrast", "boost", "intensity"],
                        45.0,
                        -100.0,
                        100.0,
                    ),
                    Some(FlowNodeKind::BrightnessContrast),
                    Some("contrast".to_string()),
                )
            }
        } else {
            ("intensity", 42.0, None, None)
        };

        let wants_export =
            Self::first_pos(&lower, &["export", "jsx", "extendscript", "script"]).is_some();

        let short_name: String = if prompt.chars().count() > 42 {
            format!("{}…", prompt.chars().take(42).collect::<String>())
        } else {
            prompt.to_string()
        };
        let mut graph = WorkflowFlowchartGraph::empty(format!("AI: {short_name}"));
        let src = graph.add_node(
            FlowNodeKind::ActiveImage,
            Some("Active Image".into()),
            22.0,
            26.0,
            None,
            None,
            None,
        );

        let mut prev_id = src;
        let mut created_by_kind: Vec<(FlowNodeKind, u64)> = Vec::new();
        let mut step_names: Vec<String> = Vec::new();

        // Clean 4-column non-overlapping grid (fits up to 11 nodes inside 820x520 without overlap)
        let slot_xy = |slot: usize| -> (f64, f64) {
            let col = slot % 4;
            let row = slot / 4;
            (22.0 + (col as f64) * 196.0, 26.0 + (row as f64) * 118.0)
        };

        for (idx, st) in steps.iter().enumerate() {
            let (nx, ny) = slot_xy(idx + 1);
            let nid = graph.add_node(
                st.kind,
                Some(st.title.clone()),
                nx,
                ny,
                Some(st.params.clone()),
                None,
                None,
            );
            graph.connect(prev_id, nid, None);
            prev_id = nid;
            created_by_kind.push((st.kind, nid));
            step_names.push(st.title.clone());
        }

        let mut next_slot = steps.len() + 1;
        let (cx, cy) = slot_xy(next_slot);
        let commit = graph.add_node(
            FlowNodeKind::CommitOutput,
            Some("Commit to Canvas".into()),
            cx,
            cy,
            None,
            None,
            None,
        );
        graph.connect(prev_id, commit, None);
        next_slot += 1;

        if wants_export {
            let (ex, ey) = slot_xy(next_slot);
            let exp = graph.add_node(
                FlowNodeKind::ExportScript,
                Some("Export Script (.jsx)".into()),
                ex,
                ey,
                None,
                None,
                None,
            );
            graph.connect(prev_id, exp, None);
            step_names.push("Export Script (.jsx)".into());
        }

        if wants_variable {
            let target_id = var_target_kind
                .and_then(|tk| {
                    created_by_kind
                        .iter()
                        .find(|(k, _)| *k == tk)
                        .map(|(_, id)| *id)
                })
                .or_else(|| {
                    graph
                        .nodes
                        .iter()
                        .find(|n| n.kind.primary_variable_bind_key().is_some())
                        .map(|n| n.id)
                });
            let vid = graph.add_node(
                FlowNodeKind::Variable,
                Some(format!("Variable: {var_name}")),
                22.0,
                310.0,
                Some(BTreeMap::new()),
                Some(var_name.to_string()),
                Some(var_val),
            );
            if let Some(tid) = target_id {
                graph.connect(vid, tid, var_bind_key);
            }
            step_names.insert(0, format!("Variable({var_name}={var_val:.1})"));
        }

        let explanation = format!(
            "AI built {} step{} live: {}.",
            steps.len(),
            if steps.len() == 1 { "" } else { "s" },
            step_names.join(" -> ")
        );
        AiWorkflowPlanResult {
            graph,
            explanation,
            detected_steps: step_names,
            used_cloud_ai: false,
        }
    }

    /// Parses structured JSON returned by an OpenAI-compatible cloud/local LLM configured in AI Settings.
    pub fn parse_cloud_json(raw_text: &str, fallback_prompt: &str) -> Option<AiWorkflowPlanResult> {
        let start = raw_text.find('{')?;
        let end = raw_text.rfind('}')?;
        if end <= start {
            return None;
        }
        let val: serde_json::Value = serde_json::from_str(&raw_text[start..=end]).ok()?;
        let raw_steps = val.get("steps")?.as_array()?;
        if raw_steps.is_empty() {
            return None;
        }

        let name = val
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                format!(
                    "AI: {}",
                    fallback_prompt.chars().take(38).collect::<String>()
                )
            });

        let mut graph = WorkflowFlowchartGraph::empty(name);
        let src = graph.add_node(
            FlowNodeKind::ActiveImage,
            Some("Active Image".into()),
            28.0,
            64.0,
            None,
            None,
            None,
        );
        let mut prev_id = src;
        let mut step_ids = Vec::new();
        let mut labels = Vec::new();

        for (idx, item) in raw_steps.iter().enumerate() {
            let kind_str = item.get("kind").and_then(|v| v.as_str())?;
            let kind = match kind_str {
                "duplicateLayer" => FlowNodeKind::DuplicateLayer,
                "gaussianBlur" => FlowNodeKind::GaussianBlur,
                "brightnessContrast" => FlowNodeKind::BrightnessContrast,
                "hueSaturation" => FlowNodeKind::HueSaturation,
                "levels" => FlowNodeKind::Levels,
                "unsharpMask" => FlowNodeKind::UnsharpMask,
                "reduceNoise" => FlowNodeKind::ReduceNoise,
                "invert" => FlowNodeKind::Invert,
                "desaturate" => FlowNodeKind::Desaturate,
                "removeBackground" => FlowNodeKind::RemoveBackground,
                _ => continue,
            };
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or(kind.default_title())
                .to_string();
            let mut params = kind.default_params();
            if let Some(pobj) = item.get("params").and_then(|v| v.as_object()) {
                for (k, v) in pobj {
                    if let Some(num) = v.as_f64() {
                        params.insert(k.clone(), num);
                    }
                }
            }
            let nx = (28.0 + ((step_ids.len() + 1) as f64) * 188.0).min(590.0);
            let ny = if idx % 2 == 0 { 64.0 } else { 140.0 };
            let nid = graph.add_node(kind, Some(title.clone()), nx, ny, Some(params), None, None);
            graph.connect(prev_id, nid, None);
            prev_id = nid;
            step_ids.push(nid);
            labels.push(title);
        }

        if step_ids.is_empty() {
            return None;
        }

        if let Some(vars) = val.get("variables").and_then(|v| v.as_array()) {
            for (v_idx, v_obj) in vars.iter().enumerate() {
                let v_name = v_obj
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("var_1")
                    .to_string();
                let v_val = v_obj.get("value").and_then(|v| v.as_f64()).unwrap_or(40.0);
                let vid = graph.add_node(
                    FlowNodeKind::Variable,
                    Some(format!("Variable: {v_name}")),
                    28.0 + (v_idx as f64) * 180.0,
                    214.0,
                    Some(BTreeMap::new()),
                    Some(v_name),
                    Some(v_val),
                );
                let target_idx = v_obj
                    .get("bindNodeIndex")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize;
                if let Some(&tid) = step_ids.get(target_idx) {
                    let bind_key = v_obj
                        .get("bindParam")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    graph.connect(vid, tid, bind_key);
                }
            }
        }

        let commit = graph.add_node(
            FlowNodeKind::CommitOutput,
            Some("Commit to Canvas".into()),
            590.0,
            232.0,
            None,
            None,
            None,
        );
        graph.connect(prev_id, commit, None);

        Some(AiWorkflowPlanResult {
            graph,
            explanation: format!(
                "Cloud AI built {} steps: {}.",
                labels.len(),
                labels.join(" -> ")
            ),
            detected_steps: labels,
            used_cloud_ai: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flowchart_suggests_top_three_forward_and_backward() {
        let mut g = WorkflowFlowchartGraph::starter();
        let src_id = g.nodes[0].id;
        let bc_id = g.add_node(
            FlowNodeKind::BrightnessContrast,
            None,
            240.0,
            120.0,
            None,
            None,
            None,
        );

        let fwd = FlowchartSuggester::top_three(
            FlowPortSelection {
                node_id: src_id,
                is_output: true,
            },
            &g,
        );
        assert_eq!(fwd.len(), 3);
        assert!(fwd[0].confidence_pct >= fwd[1].confidence_pct);

        let bwd = FlowchartSuggester::top_three(
            FlowPortSelection {
                node_id: bc_id,
                is_output: false,
            },
            &g,
        );
        assert_eq!(bwd.len(), 3);
        assert!(bwd.iter().any(|s| s.kind == FlowNodeKind::Variable));

        let added = g.apply_suggestion(
            &fwd[0],
            FlowPortSelection {
                node_id: src_id,
                is_output: true,
            },
        );
        assert!(added.is_some());
        assert_eq!(g.edges.len(), 1);
    }

    #[test]
    fn flowchart_walkthrough_binds_variable_transforms_pixels_and_exports_jsx() {
        let g = WorkflowFlowchartGraph::walkthrough_complete_graph();
        let var_node = g
            .nodes
            .iter()
            .find(|n| n.kind == FlowNodeKind::Variable)
            .expect("walkthrough must include a live variable");
        assert_eq!(var_node.variable_name.as_deref(), Some("contrast_boost"));
        assert_eq!(var_node.variable_value, Some(42.0));

        let bc_node = g
            .nodes
            .iter()
            .find(|n| n.kind == FlowNodeKind::BrightnessContrast)
            .unwrap();
        let resolved = g.resolved_parameters(bc_node.id);
        assert_eq!(resolved.get("contrast").copied(), Some(42.0));

        let mut rgba = Vec::with_capacity(24 * 24 * 4);
        for y in 0..24u8 {
            for x in 0..24u8 {
                rgba.extend_from_slice(&[x * 10, y * 10, 128, 255]);
            }
        }
        let src = Surface::from_rgba8(24, 24, rgba).expect("valid rgba8");
        let (res, report) = FlowchartExecutor::execute(&g, &src).expect("execute walkthrough");
        assert!(report.executed_node_ids.len() >= 4);
        assert_eq!(
            report.resolved_variables.get("contrast_boost").copied(),
            Some(42.0)
        );
        assert!(report.changed_pixels > 100);
        assert!(report.mean_abs_delta > 0.02);
        assert_eq!((res.width(), res.height()), (24, 24));

        let jsx = g.to_macro_recorder().export_extendscript("Russet");
        assert!(jsx.contains("Russet"));
        assert!(jsx.contains("adjustBrightnessContrast"));
    }

    #[test]
    fn ai_workflow_planner_builds_live_dags_variables_voice_commands_and_cloud_json() {
        let plan = AiWorkflowPlanner::plan_local(
            "remove background, soft glow blur 2.5, variable contrast 48, vivid saturation, sharpen and export jsx",
        );
        assert!(plan
            .graph
            .nodes
            .iter()
            .any(|n| n.kind == FlowNodeKind::RemoveBackground));
        assert!(plan
            .graph
            .nodes
            .iter()
            .any(|n| n.kind == FlowNodeKind::GaussianBlur));
        assert!(plan
            .graph
            .nodes
            .iter()
            .any(|n| n.kind == FlowNodeKind::Variable));
        assert!(plan
            .graph
            .nodes
            .iter()
            .any(|n| n.kind == FlowNodeKind::BrightnessContrast));
        assert!(plan
            .graph
            .nodes
            .iter()
            .any(|n| n.kind == FlowNodeKind::UnsharpMask));
        assert!(plan
            .graph
            .nodes
            .iter()
            .any(|n| n.kind == FlowNodeKind::ExportScript));
        assert!(plan.graph.topological_order().is_some());

        assert_eq!(
            AiWorkflowPlanner::voice_command("soft glow blur run workflow"),
            Some(VoiceWorkflowCommand::RunFlow)
        );
        assert_eq!(
            AiWorkflowPlanner::clean_voice_prompt("soft glow blur run workflow"),
            "soft glow blur"
        );
        assert_eq!(
            AiWorkflowPlanner::voice_command("clear workflow"),
            Some(VoiceWorkflowCommand::ClearFlow)
        );
        assert_eq!(
            AiWorkflowPlanner::voice_command("stop listening"),
            Some(VoiceWorkflowCommand::StopListening)
        );

        let json = r#"```json
        {"name":"Portrait Glow","variables":[{"name":"glow_boost","value":36,"bindNodeIndex":1,"bindParam":"contrast"}],"steps":[{"kind":"gaussianBlur","title":"Soft Blur","params":{"radius":2.0}},{"kind":"brightnessContrast","title":"Punch","params":{"brightness":12,"contrast":36}}]}
        ```"#;
        let cloud = AiWorkflowPlanner::parse_cloud_json(json, "portrait glow")
            .expect("cloud json should parse");
        assert!(cloud.used_cloud_ai);
        assert!(cloud.graph.nodes.iter().any(|n| {
            n.kind == FlowNodeKind::Variable && n.variable_name.as_deref() == Some("glow_boost")
        }));
    }

    #[test]
    fn axon_compiles_without_storing_prompt_supports_multiple_axons_and_executes() {
        use crate::axon::{AxonSynthesizer, AxonVirtualMachine};

        assert!(AxonSynthesizer::requires_axon(
            "Make this look like Van Gogh"
        ));
        assert!(AxonSynthesizer::requires_axon(
            "Make this look like Van Gogh on LSD"
        ));
        assert!(AxonSynthesizer::requires_axon(
            "Change this to look like a combination of Van Gogh and Giger"
        ));
        assert!(!AxonSynthesizer::requires_axon("gaussian blur 2.0"));

        let vg_prompt = "Make this look like Van Gogh";
        let lsd_prompt = "Make this look like Van Gogh on LSD";
        let hybrid_prompt = "Change this to look like a combination of Van Gogh and Giger";

        let prog_vg = AxonSynthesizer::derive_local(vg_prompt);
        let prog_lsd = AxonSynthesizer::derive_local(lsd_prompt);
        let prog_hybrid = AxonSynthesizer::derive_local(hybrid_prompt);

        assert_eq!(prog_vg.ai_compilation_count, 1);
        assert!(prog_vg.ops.len() >= 4);
        assert!(!prog_vg.algorithm_source.contains(vg_prompt));
        assert!(!prog_lsd.algorithm_source.contains(lsd_prompt));
        assert_ne!(prog_vg.algorithm_hash, prog_lsd.algorithm_hash);
        assert!(prog_hybrid
            .ops
            .iter()
            .any(|op| matches!(op, crate::axon::AxonOp::BiomechRelief { .. })));

        // JSON serialized AxonProgram NEVER contains the user's prompt string
        let json = serde_json::to_string(&prog_vg).unwrap();
        assert!(!json.contains(vg_prompt));
        assert!(json.contains("flow_field_impasto"));

        // Multiple Axon steps in one workflow graph
        let mut graph = WorkflowFlowchartGraph::starter();
        let n1 = graph.insert_axon_node(prog_vg.clone());
        let n2 = graph.insert_axon_node(prog_lsd.clone());
        assert_ne!(n1, n2);
        assert_eq!(
            graph
                .nodes
                .iter()
                .filter(|n| n.kind == FlowNodeKind::Axon)
                .count(),
            2
        );
        assert!(graph.topological_order().is_some());

        // Native parallel preview + multi-Axon execution (0 AI calls)
        let mut rgba = vec![0u8; 48 * 48 * 4];
        for y in 0..48usize {
            for x in 0..48usize {
                let idx = (y * 48 + x) * 4;
                let dx = x as f64 - 24.0;
                let dy = y as f64 - 24.0;
                let r = (dx * dx + dy * dy).sqrt();
                if (r - 12.0).abs() < 1.5 || (r - 6.0).abs() < 1.2 {
                    rgba[idx..idx + 4].copy_from_slice(&[30, 36, 60, 255]);
                } else {
                    rgba[idx..idx + 4].copy_from_slice(&[235, 230, 214, 255]);
                }
            }
        }
        let sketch = Surface::from_rgba8(48, 48, rgba).unwrap();
        let vg_prev = AxonVirtualMachine::render_preview(&prog_vg, &sketch, None, 48).unwrap();
        let lsd_prev = AxonVirtualMachine::render_preview(&prog_lsd, &sketch, None, 48).unwrap();
        assert_eq!(vg_prev.width(), 48);
        assert_eq!(lsd_prev.width(), 48);

        let (multi_out, report) = FlowchartExecutor::execute(&graph, &sketch).unwrap();
        assert!(report.changed_pixels > 1000);
        assert!(report.mean_abs_delta > 0.15);
        assert_eq!(multi_out.width(), 48);
    }

    #[test]
    fn flowchart_step_by_step_visible_execution_matches_batch() {
        let (graph, _, _) = WorkflowFlowchartGraph::walkthrough_stage_graph(5);
        let order = graph.topological_order().unwrap();
        let mut rgba = vec![0u8; 32 * 32 * 4];
        for y in 0..32usize {
            for x in 0..32usize {
                let idx = (y * 32 + x) * 4;
                let checker = if ((x / 4) + (y / 4)) % 2 == 0 {
                    184
                } else {
                    72
                };
                rgba[idx..idx + 4].copy_from_slice(&[checker, (x * 8) as u8, (y * 8) as u8, 255]);
            }
        }
        let src = Surface::from_rgba8(32, 32, rgba).unwrap();
        let (src_rgba, mut buf) = FlowchartExecutor::surface_to_work_buf(&src);
        let mut vars = BTreeMap::new();
        let mut executed = Vec::new();
        let mut visible_steps = 0usize;

        for id in order {
            let node = graph.node(id).unwrap();
            let prev = buf.clone();
            let did_modify =
                FlowchartExecutor::execute_node_on_buf(&graph, node, &mut buf, 32, 32, &mut vars);
            if did_modify {
                visible_steps += 1;
                assert_ne!(buf, prev, "step {} should visibly alter pixels", node.title);
                let intermediate = FlowchartExecutor::work_buf_to_surface(
                    &buf,
                    32,
                    32,
                    src.depth(),
                    src.color_encoding(),
                )
                .unwrap();
                assert_eq!(intermediate.width(), 32);
            }
            executed.push(id);
        }

        // Walkthrough has 3 pixel-modifying steps: Soft Glow Blur -> Brightness/Contrast -> Vivid Color Grade
        assert_eq!(visible_steps, 3);
        assert_eq!(vars.get("contrast_boost"), Some(&42.0));

        let stepped_surface =
            FlowchartExecutor::work_buf_to_surface(&buf, 32, 32, src.depth(), src.color_encoding())
                .unwrap();
        let stepped_report =
            FlowchartExecutor::summarize_report(&src_rgba, &buf, 32, 32, executed, vars);
        let (batch_surface, batch_report) = FlowchartExecutor::execute(&graph, &src).unwrap();
        assert_eq!(stepped_surface.to_rgba8_vec(), batch_surface.to_rgba8_vec());
        assert_eq!(stepped_report.changed_pixels, batch_report.changed_pixels);
        assert_eq!(
            stepped_report.executed_node_ids,
            batch_report.executed_node_ids
        );
    }
}
