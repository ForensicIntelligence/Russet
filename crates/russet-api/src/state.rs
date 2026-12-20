//! Shared loopback HTTP API state: session bearer authentication, document registry,
//! Undo/Redo history, Actions library, and async Adobe `/v2` job queue.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use russet_ai::{CloudAiClient, DefaultCredentialStore};
use russet_core::{Document, EngineMode, HistoryStack, Surface};
use russet_gpu::ComputeEngine;
use russet_io::ColorLut;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::commands::CommandRequest;

/// Explicit per-document API state (includes RAM-scaled Undo/Redo history and sharing opt-in).
pub struct ManagedDocument {
    pub id: String,
    pub doc: Document,
    pub history: HistoryStack,
    /// Security boundary matching Photato: documents must be explicitly shared before API mutation.
    pub shared: bool,
    pub recording_action: Option<String>,
    pub recorded_steps: Vec<CommandRequest>,
    /// Live per-document clipboard surface for `clipboard.copy` / `cut` / `paste` / `newDocument`.
    pub clipboard: Option<Surface>,
    /// Most recent `.photato` recovery snapshot written by `document.autosave`.
    pub autosave_snapshot: Option<Vec<u8>>,
    /// Real per-document state bag for Photato `/v1` metadata namespaces (proof, print, raw,
    /// variables, data sets, layer comps, video/audio timeline, file info, indexed color table,
    /// vanishing point planes, slices, notes, view overlays).
    pub metadata: serde_json::Map<String, serde_json::Value>,
}

impl ManagedDocument {
    pub fn new(id: String, doc: Document, shared: bool) -> Self {
        let history = HistoryStack::new("Initial State", doc.clone());
        Self {
            id,
            doc,
            history,
            shared,
            recording_action: None,
            recorded_steps: Vec::new(),
            clipboard: None,
            autosave_snapshot: None,
            metadata: serde_json::Map::new(),
        }
    }
}

/// Async status values matching Adobe Photoshop API v2 specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V2JobStatus {
    NotStarted,
    Running,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct V2OutputDestination {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embedded: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct V2JobOutput {
    pub media_type: String,
    pub destination: V2OutputDestination,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct V2JobErrorDetail {
    pub error_code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct V2JobResult {
    pub outputs: Vec<V2JobOutput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct V2JobSnapshot {
    pub job_id: String,
    pub created_time: String,
    pub modified_time: String,
    pub status: V2JobStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<V2JobResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_details: Option<Vec<V2JobErrorDetail>>,
}

#[derive(Debug, Clone)]
pub struct V2Asset {
    pub media_type: String,
    pub bytes: Vec<u8>,
}

pub struct StoredV2Job {
    pub snapshot: V2JobSnapshot,
    pub assets: Vec<V2Asset>,
}

/// Callback fired whenever an API call mutates a shared document (wakes native desktop GUI).
pub type ChangeListener = Arc<dyn Fn() + Send + Sync>;

/// Shared application state for the loopback HTTP server.
pub struct ApiState {
    pub bearer_token: String,
    pub engine: Arc<ComputeEngine>,
    pub documents: RwLock<HashMap<String, ManagedDocument>>,
    pub actions_library: RwLock<HashMap<String, Vec<CommandRequest>>>,
    pub luts_library: RwLock<HashMap<String, ColorLut>>,
    pub color_settings: RwLock<serde_json::Value>,
    pub file_handling_prefs: RwLock<serde_json::Value>,
    pub camera_raw_prefs: RwLock<serde_json::Value>,
    pub shortcuts_prefs: RwLock<serde_json::Value>,
    pub menus_prefs: RwLock<serde_json::Value>,
    pub recovery_prefs: RwLock<serde_json::Value>,
    pub placement_prefs: RwLock<serde_json::Value>,
    pub recent_documents: RwLock<Vec<serde_json::Value>>,
    pub jobs: RwLock<HashMap<String, StoredV2Job>>,
    pub credentials: DefaultCredentialStore,
    pub ai_client: CloudAiClient,
    pub change_epoch: AtomicU64,
    pub last_changed_doc: Mutex<Option<String>>,
    pub on_change: Mutex<Option<ChangeListener>>,
}

impl ApiState {
    /// Creates a new loopback `ApiState` with a fresh random UUID v4 session bearer token
    /// and auto-detected hardware GPU (`Metal` / `Vulkan` / `DX12` / `CPU`).
    pub fn new_auto() -> Arc<Self> {
        let token = format!("russet_{}", Uuid::new_v4().simple());
        Self::with_token_and_engine(token, ComputeEngine::auto_detect())
    }

    pub fn with_token_and_engine(
        bearer_token: impl Into<String>,
        engine: ComputeEngine,
    ) -> Arc<Self> {
        Self::with_token_and_shared_engine(bearer_token, Arc::new(engine))
    }

    pub fn with_token_and_shared_engine(
        bearer_token: impl Into<String>,
        engine: Arc<ComputeEngine>,
    ) -> Arc<Self> {
        Arc::new(Self {
            bearer_token: bearer_token.into(),
            engine,
            documents: RwLock::new(HashMap::new()),
            actions_library: RwLock::new(HashMap::new()),
            luts_library: RwLock::new(HashMap::new()),
            color_settings: RwLock::new(serde_json::json!({
                "workingRgb": "sRGB IEC61966-2.1",
                "workingCmyk": "U.S. Web Coated (SWOP) v2",
                "workingGray": "Dot Gain 20%",
                "renderingIntent": "relativeColorimetric",
                "blackPointCompensation": true,
                "engineMode": "photoshop2026Calibrated"
            })),
            file_handling_prefs: RwLock::new(serde_json::json!({
                "maximizePsdCompatibility": true,
                "saveAsOriginalFolder": true,
                "autoRecoveryMinutes": 10,
                "defaultNativeFormat": "photato"
            })),
            camera_raw_prefs: RwLock::new(serde_json::json!({
                "colorSpace": "sRGB",
                "bitDepth": 16,
                "autoWhiteBalance": true,
                "sharpenFor": "screen"
            })),
            shortcuts_prefs: RwLock::new(serde_json::json!({
                "preset": "Photoshop Defaults",
                "customBindings": {}
            })),
            menus_prefs: RwLock::new(serde_json::json!({
                "showGlobalMenu": true,
                "showInAppMenu": true,
                "preset": "Photoshop Defaults"
            })),
            recovery_prefs: RwLock::new(serde_json::json!({
                "enabled": true,
                "intervalMinutes": 10,
                "recentFileLimit": 20
            })),
            placement_prefs: RwLock::new(serde_json::json!({
                "alwaysCreateSmartObjectWhenPlacing": true,
                "resizeImageDuringPlace": true,
                "skipTransformWhenPlacing": false
            })),
            recent_documents: RwLock::new(Vec::new()),
            jobs: RwLock::new(HashMap::new()),
            credentials: DefaultCredentialStore::new(),
            ai_client: CloudAiClient::new(),
            change_epoch: AtomicU64::new(0),
            last_changed_doc: Mutex::new(None),
            on_change: Mutex::new(None),
        })
    }

    /// Registers a listener invoked immediately whenever any shared document mutates via HTTP.
    pub fn set_change_listener(&self, cb: ChangeListener) {
        if let Ok(mut guard) = self.on_change.lock() {
            *guard = Some(cb);
        }
    }

    /// Bumps the change epoch, records `doc_id`, and wakes any attached native GUI listener.
    pub fn notify_change(&self, doc_id: &str) {
        if let Ok(mut last) = self.last_changed_doc.lock() {
            *last = Some(doc_id.to_string());
        }
        self.change_epoch.fetch_add(1, Ordering::Release);
        if let Ok(guard) = self.on_change.lock() {
            if let Some(cb) = guard.as_ref() {
                cb();
            }
        }
    }

    /// Constant-time bearer token check (guards against timing leaks on loopback).
    pub fn verify_bearer(&self, auth_header: Option<&str>) -> bool {
        let Some(raw) = auth_header else {
            return false;
        };
        let Some(token) = raw.strip_prefix("Bearer ") else {
            return false;
        };
        let a = token.as_bytes();
        let b = self.bearer_token.as_bytes();
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&x, &y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }
}

/// Parses `X-Photato-Engine-Mode` header into `EngineMode`.
pub fn parse_engine_mode(val: Option<&str>) -> EngineMode {
    match val.map(|s| s.trim()) {
        Some("native") => EngineMode::Native,
        _ => EngineMode::Photoshop2026Calibrated,
    }
}

pub fn engine_mode_str(mode: EngineMode) -> &'static str {
    match mode {
        EngineMode::Photoshop2026Calibrated => "photoshop2026Calibrated",
        EngineMode::Native => "native",
    }
}

/// Compact ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SS.mmmZ`) with zero extra crate deps.
pub fn iso_utc_now() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs();
    let millis = dur.subsec_millis();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = y + i64::from(m <= 2);
    format!("{yr:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{millis:03}Z")
}
