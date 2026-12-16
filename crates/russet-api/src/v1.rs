//! Stateful `/v1/*` Interactive Document API, Actions Library & Batch Image Processor.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine as _;
use russet_core::{ColorEncoding, ColorMode, Document, PixelDepth, Surface};
use russet_gpu::ComputeBackend;
use russet_io::{open_document_bytes, save_document_bytes, ImageFormat};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::commands::{
    execute_single_mutation, execute_v1_command, CommandRequest, CommandResponse,
    IMPLEMENTED_V1_COMMANDS,
};
use crate::state::{engine_mode_str, parse_engine_mode, ApiState, ManagedDocument};
use crate::{
    ADOBE_V2_ROUTES, ENGINE_MODE_HEADER, PHOTATO_REFERENCE_BUILD, PHOTATO_V1_TARGET_COMMANDS,
    V1_ROUTES,
};

pub fn check_auth(state: &ApiState, headers: &HeaderMap) -> Result<(), Response> {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if state.verify_bearer(auth) {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Missing or invalid Bearer token." })),
        )
            .into_response())
    }
}

fn with_engine_header(mut resp: Response, mode: &str) -> Response {
    if let Ok(hv) = HeaderValue::from_str(mode) {
        resp.headers_mut().insert(ENGINE_MODE_HEADER, hv);
    }
    resp
}

pub async fn get_capabilities(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mode = parse_engine_mode(
        headers
            .get(ENGINE_MODE_HEADER)
            .and_then(|v| v.to_str().ok()),
    );
    let body = json!({
        "product": "Russet (Photato on Rust)",
        "version": env!("CARGO_PKG_VERSION"),
        "photatoReferenceBuild": PHOTATO_REFERENCE_BUILD,
        "targetV1Commands": PHOTATO_V1_TARGET_COMMANDS,
        "engineMode": engine_mode_str(mode),
        "computeBackend": {
            "kind": state.engine.kind().label(),
            "deviceName": state.engine.device_name(),
            "isHardwareGpu": state.engine.kind().is_gpu(),
        },
        "v1Routes": V1_ROUTES,
        "v2Routes": ADOBE_V2_ROUTES,
        "commands": IMPLEMENTED_V1_COMMANDS,
        "exportFormats": ["png", "jpg", "psd", "psb", "photato", "tiff", "webp", "exr", "pdf"],
    });
    with_engine_header(
        (StatusCode::OK, Json(body)).into_response(),
        engine_mode_str(mode),
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DocumentSummary {
    id: String,
    name: String,
    width: u32,
    height: u32,
    dpi: f32,
    depth: String,
    color_mode: String,
    revision: u64,
    layer_count: usize,
    shared: bool,
}

fn summarize_doc(m: &ManagedDocument) -> DocumentSummary {
    DocumentSummary {
        id: m.id.clone(),
        name: m.doc.name.clone(),
        width: m.doc.width,
        height: m.doc.height,
        dpi: m.doc.dpi,
        depth: format!("{:?}", m.doc.depth),
        color_mode: format!("{:?}", m.doc.color_mode),
        revision: m.doc.revision,
        layer_count: m.doc.layers.len(),
        shared: m.shared,
    }
}

pub async fn list_documents(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let docs = state.documents.read().await;
    let list: Vec<DocumentSummary> = docs
        .values()
        .filter(|d| d.shared)
        .map(summarize_doc)
        .collect();
    (StatusCode::OK, Json(json!({ "documents": list }))).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDocumentRequest {
    #[serde(default = "default_doc_name")]
    pub name: String,
    #[serde(default = "default_width")]
    pub width: u32,
    #[serde(default = "default_height")]
    pub height: u32,
    #[serde(default = "default_dpi")]
    pub dpi: f32,
    #[serde(default)]
    pub depth: Option<String>,
    #[serde(default)]
    pub background: Option<[u8; 4]>,
}

fn default_doc_name() -> String {
    "Untitled".into()
}
fn default_width() -> u32 {
    800
}
fn default_height() -> u32 {
    600
}
fn default_dpi() -> f32 {
    72.0
}

pub async fn create_document(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<CreateDocumentRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    if req.width == 0 || req.height == 0 || req.width > 30_000 || req.height > 30_000 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Document dimensions must be within 1..=30000" })),
        )
            .into_response();
    }
    let depth = match req.depth.as_deref() {
        Some("16") | Some("u16") => PixelDepth::U16,
        Some("32") | Some("f32") => PixelDepth::F32,
        _ => PixelDepth::U8,
    };
    let enc = if depth == PixelDepth::F32 {
        ColorEncoding::LinearRgb
    } else {
        ColorEncoding::SRgb
    };
    let mut doc =
        Document::new_with_format(&req.name, req.width, req.height, ColorMode::Rgb, depth, enc);
    doc.dpi = req.dpi.max(1.0);
    doc.engine_mode = parse_engine_mode(
        headers
            .get(ENGINE_MODE_HEADER)
            .and_then(|v| v.to_str().ok()),
    );

    let bg = if let Some(rgba) = req.background {
        let s8 = Surface::filled(req.width, req.height, rgba);
        if depth == PixelDepth::U8 {
            s8
        } else {
            s8.converted(depth, enc)
        }
    } else {
        // Default colorful studio test gradient or clean white canvas
        let s8 = Surface::filled(req.width, req.height, [255, 255, 255, 255]);
        if depth == PixelDepth::U8 {
            s8
        } else {
            s8.converted(depth, enc)
        }
    };
    doc.add_background_layer(bg);

    let id = Uuid::new_v4().to_string();
    let managed = ManagedDocument::new(id.clone(), doc, true);
    let summary = summarize_doc(&managed);
    state.documents.write().await.insert(id, managed);
    (StatusCode::CREATED, Json(summary)).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportDocumentRequest {
    #[serde(default = "default_doc_name")]
    pub name: String,
    pub content_base64: String,
}

pub async fn import_document(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<ImportDocumentRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let raw = match base64::engine::general_purpose::STANDARD.decode(req.content_base64.trim()) {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid base64 payload: {e}") })),
            )
                .into_response()
        }
    };
    let doc = match open_document_bytes(&raw, &req.name, None) {
        Ok(d) => d,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Failed to import document: {e}") })),
            )
                .into_response()
        }
    };
    let id = Uuid::new_v4().to_string();
    let managed = ManagedDocument::new(id.clone(), doc, true);
    let summary = summarize_doc(&managed);
    state.documents.write().await.insert(id, managed);
    (StatusCode::CREATED, Json(summary)).into_response()
}

pub async fn get_document(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let docs = state.documents.read().await;
    let Some(m) = docs.get(&id).filter(|d| d.shared) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Document not found or not shared for API access." })),
        )
            .into_response();
    };
    let layers: Vec<Value> = m
        .doc
        .layers
        .iter()
        .map(|l| {
            json!({
                "id": l.id.0,
                "parentId": l.parent_id.map(|p| p.0),
                "name": l.name,
                "visible": l.visible,
                "opacity": l.opacity,
                "fillOpacity": l.blending.fill_opacity,
                "blendMode": format!("{:?}", l.blend_mode),
                "clipped": l.clipped,
                "hasMask": l.mask.is_some(),
                "offsetX": l.offset_x,
                "offsetY": l.offset_y,
            })
        })
        .collect();
    (
        StatusCode::OK,
        Json(json!({
            "id": m.id,
            "name": m.doc.name,
            "width": m.doc.width,
            "height": m.doc.height,
            "dpi": m.doc.dpi,
            "depth": format!("{:?}", m.doc.depth),
            "colorMode": format!("{:?}", m.doc.color_mode),
            "engineMode": engine_mode_str(m.doc.engine_mode),
            "revision": m.doc.revision,
            "activeLayerId": m.doc.active_layer_id.map(|x| x.0),
            "canUndo": m.history.can_undo(),
            "canRedo": m.history.can_redo(),
            "hasSelection": m.doc.selection.is_some(),
            "guideCount": m.doc.guides.len(),
            "layers": layers,
        })),
    )
        .into_response()
}

pub async fn delete_document(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    if state.documents.write().await.remove(&id).is_some() {
        (StatusCode::OK, Json(json!({ "deleted": id }))).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Document not found" })),
        )
            .into_response()
    }
}

pub async fn post_command(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<CommandRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let engine_mode = parse_engine_mode(
        headers
            .get(ENGINE_MODE_HEADER)
            .and_then(|v| v.to_str().ok()),
    );

    // Support `play_action` referencing the shared actions_library
    let effective_req = if req.command == "play_action" {
        let name = req
            .params
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let lib = state.actions_library.read().await;
        let Some(steps) = lib.get(name).cloned() else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("Action '{name}' not found") })),
            )
                .into_response();
        };
        CommandRequest {
            command: "batch".into(),
            layer_id: req.layer_id,
            params: json!({ "commands": steps }),
        }
    } else {
        req.clone()
    };

    let mut docs = state.documents.write().await;
    let Some(managed) = docs.get_mut(&id).filter(|d| d.shared) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Document not found or not shared for API access." })),
        )
            .into_response();
    };

    // Save recorded steps into library on `stop_recording_action`
    let maybe_save_action = if effective_req.command == "stop_recording_action" {
        managed
            .recording_action
            .clone()
            .map(|n| (n, managed.recorded_steps.clone()))
    } else {
        None
    };

    let result = execute_v1_command(managed, &effective_req, &state.engine, engine_mode);
    let ok = result.is_ok();
    let resp = match result {
        Ok(message) => {
            let body = CommandResponse {
                ok: true,
                command: req.command,
                document_id: id.clone(),
                revision: managed.doc.revision,
                engine_mode: engine_mode_str(engine_mode).to_string(),
                backend: state.engine.kind().label().to_string(),
                active_layer_id: managed.doc.active_layer_id.map(|x| x.0),
                layer_count: managed.doc.layers.len(),
                can_undo: managed.history.can_undo(),
                can_redo: managed.history.can_redo(),
                message,
            };
            with_engine_header(
                (StatusCode::OK, Json(body)).into_response(),
                engine_mode_str(engine_mode),
            )
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": err })),
        )
            .into_response(),
    };
    drop(docs);

    if let Some((name, steps)) = maybe_save_action {
        state.actions_library.write().await.insert(name, steps);
    }
    if ok {
        state.notify_change(&id);
    }
    resp
}

pub async fn export_document_file(
    State(state): State<Arc<ApiState>>,
    Path((id, ext)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let (fmt, content_type) = match ext.to_ascii_lowercase().as_str() {
        "png" => (ImageFormat::Png, "image/png"),
        "jpg" | "jpeg" => (ImageFormat::Jpeg, "image/jpeg"),
        "psd" => (ImageFormat::Psd, "image/vnd.adobe.photoshop"),
        "psb" => (ImageFormat::Psb, "application/octet-stream"),
        "photato" | "russet" => (ImageFormat::Photato, "application/octet-stream"),
        "tif" | "tiff" => (ImageFormat::Tiff, "image/tiff"),
        "webp" => (ImageFormat::WebP, "image/webp"),
        "exr" => (ImageFormat::OpenExr, "image/x-exr"),
        "pdf" => (ImageFormat::Pdf, "application/pdf"),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Unsupported export format '.{ext}'") })),
            )
                .into_response()
        }
    };

    let docs = state.documents.read().await;
    let Some(managed) = docs.get(&id).filter(|d| d.shared) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Document not found or not shared." })),
        )
            .into_response();
    };
    match save_document_bytes(&managed.doc, fmt) {
        Ok(bytes) => {
            let mut resp = (StatusCode::OK, bytes).into_response();
            resp.headers_mut()
                .insert("content-type", HeaderValue::from_static(content_type));
            resp.headers_mut()
                .insert("cache-control", HeaderValue::from_static("no-store"));
            with_engine_header(resp, engine_mode_str(managed.doc.engine_mode))
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Export failed: {e}") })),
        )
            .into_response(),
    }
}

pub async fn list_actions(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let lib = state.actions_library.read().await;
    let items: Vec<Value> = lib
        .iter()
        .map(|(k, v)| json!({ "name": k, "stepCount": v.len(), "steps": v }))
        .collect();
    (StatusCode::OK, Json(json!({ "actions": items }))).into_response()
}

#[derive(Deserialize)]
pub struct SaveActionRequest {
    pub name: String,
    pub steps: Vec<CommandRequest>,
}

pub async fn save_action(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<SaveActionRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let count = req.steps.len();
    state
        .actions_library
        .write()
        .await
        .insert(req.name.clone(), req.steps);
    (
        StatusCode::CREATED,
        Json(json!({ "saved": req.name, "stepCount": count })),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchProcessRequest {
    pub images_base64: Vec<String>,
    pub commands: Vec<CommandRequest>,
    #[serde(default = "default_batch_format")]
    pub format: String,
}

fn default_batch_format() -> String {
    "png".into()
}

/// `/v1/batch-process` — Image Processor: runs an action list on a batch of images via GPU!
pub async fn batch_process(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<BatchProcessRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let fmt = match req.format.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "psd" => ImageFormat::Psd,
        "webp" => ImageFormat::WebP,
        "tiff" => ImageFormat::Tiff,
        _ => ImageFormat::Png,
    };
    let mut outputs = Vec::with_capacity(req.images_base64.len());
    for (idx, b64) in req.images_base64.iter().enumerate() {
        let raw = match base64::engine::general_purpose::STANDARD.decode(b64.trim()) {
            Ok(b) => b,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Image {idx} invalid base64: {e}") })),
                )
                    .into_response()
            }
        };
        let mut doc = match open_document_bytes(&raw, format!("Batch_{idx}"), None) {
            Ok(d) => d,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Image {idx} decode error: {e}") })),
                )
                    .into_response()
            }
        };
        for step in &req.commands {
            if let Err(e) = execute_single_mutation(&mut doc, step, &state.engine) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Image {idx} command '{}' failed: {e}", step.command) })),
                )
                    .into_response();
            }
        }
        let encoded = match save_document_bytes(&doc, fmt) {
            Ok(b) => b,
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("Image {idx} export failed: {e}") })),
                )
                    .into_response()
            }
        };
        outputs.push(json!({
            "index": idx,
            "width": doc.width,
            "height": doc.height,
            "format": req.format,
            "contentBase64": base64::engine::general_purpose::STANDARD.encode(&encoded),
        }));
    }
    (
        StatusCode::OK,
        Json(json!({ "processed": outputs.len(), "outputs": outputs })),
    )
        .into_response()
}
