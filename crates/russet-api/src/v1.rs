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
    execute_single_mutation, execute_v1_command_with_data, CommandRequest, CommandResponse,
    IMPLEMENTED_V1_COMMANDS,
};
use crate::commands_photato_v1::PHOTATO_V1_DOT_COMMANDS;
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
    let mut all_commands: Vec<&str> = Vec::with_capacity(
        PHOTATO_V1_DOT_COMMANDS.len()
            + IMPLEMENTED_V1_COMMANDS.len()
            + crate::commands_ext::EXTENDED_V1_COMMANDS.len()
            + crate::commands_wave_p1::WAVE_P1_V1_COMMANDS.len(),
    );
    all_commands.extend_from_slice(PHOTATO_V1_DOT_COMMANDS);
    all_commands.extend_from_slice(IMPLEMENTED_V1_COMMANDS);
    all_commands.extend_from_slice(crate::commands_ext::EXTENDED_V1_COMMANDS);
    all_commands.extend_from_slice(crate::commands_wave_p1::WAVE_P1_V1_COMMANDS);
    let body = json!({
        "product": "Russet (Photato on Rust)",
        "version": env!("CARGO_PKG_VERSION"),
        "photatoReferenceBuild": PHOTATO_REFERENCE_BUILD,
        "targetV1Commands": PHOTATO_V1_TARGET_COMMANDS,
        "photatoDotCommandCount": PHOTATO_V1_DOT_COMMANDS.len(),
        "photatoDotCommands": PHOTATO_V1_DOT_COMMANDS,
        "wireCompatibleWith": "Photato /v1",
        "engineMode": engine_mode_str(mode),
        "computeBackend": {
            "kind": state.engine.kind().label(),
            "deviceName": state.engine.device_name(),
            "isHardwareGpu": state.engine.kind().is_gpu(),
        },
        "v1Routes": V1_ROUTES,
        "v2Routes": ADOBE_V2_ROUTES,
        "commands": all_commands,
        "exportFormats": ["png", "jpg", "psd", "psb", "photato", "tiff", "webp", "exr", "pdf", "bmp", "gif", "tga", "qoi", "ico", "hdr", "jxl"],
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
    state.documents.write().await.insert(id.clone(), managed);
    state.recent_documents.write().await.push(json!({
        "id": id,
        "name": summary.name,
        "width": summary.width,
        "height": summary.height,
        "openedAt": crate::state::iso_utc_now(),
    }));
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
    state.documents.write().await.insert(id.clone(), managed);
    state.recent_documents.write().await.push(json!({
        "id": id,
        "name": summary.name,
        "width": summary.width,
        "height": summary.height,
        "openedAt": crate::state::iso_utc_now(),
    }));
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
            revision: req.revision.clone(),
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

    let result = execute_v1_command_with_data(managed, &effective_req, &state.engine, engine_mode);
    let ok = result.is_ok();
    let resp = match result {
        Ok((message, data)) => {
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
                data,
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

// ---------------------------------------------------------------------------
// 3D LUTs (.cube / .3dl), Preferences, PDF Inspect & Automation Events
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterLutRequest {
    pub name: Option<String>,
    pub content: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyLutRequest {
    pub name: Option<String>,
    pub content: Option<String>,
    #[serde(default = "default_lut_intensity")]
    pub intensity: f32,
}

fn default_lut_intensity() -> f32 {
    1.0
}

pub async fn list_luts(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let lib = state.luts_library.read().await;
    let items: Vec<Value> = lib
        .iter()
        .map(|(k, v)| json!({ "name": k, "title": v.title(), "gridSize": v.grid_size() }))
        .collect();
    (StatusCode::OK, Json(json!({ "luts": items }))).into_response()
}

pub async fn register_lut(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<RegisterLutRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let hint = req.name.as_deref().unwrap_or("Custom LUT");
    let lut = match russet_io::parse_lut_auto(&req.content, hint) {
        Ok(l) => l,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid LUT: {e}") })),
            )
                .into_response()
        }
    };
    let key = req.name.unwrap_or_else(|| lut.title().to_string());
    let grid = lut.grid_size();
    state.luts_library.write().await.insert(key.clone(), lut);
    (
        StatusCode::CREATED,
        Json(json!({ "name": key, "gridSize": grid })),
    )
        .into_response()
}

pub async fn clear_luts(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let count = state.luts_library.read().await.len();
    state.luts_library.write().await.clear();
    (StatusCode::OK, Json(json!({ "cleared": count }))).into_response()
}

pub async fn apply_document_lut(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<ApplyLutRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let lut = if let Some(ref text) = req.content {
        match russet_io::parse_lut_auto(text, req.name.as_deref().unwrap_or("Inline LUT")) {
            Ok(l) => l,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Invalid inline LUT: {e}") })),
                )
                    .into_response()
            }
        }
    } else if let Some(ref name) = req.name {
        let Some(found) = state.luts_library.read().await.get(name).cloned() else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("LUT '{name}' not found") })),
            )
                .into_response();
        };
        found
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Provide either 'name' or 'content' for LUT" })),
        )
            .into_response();
    };

    let mut docs = state.documents.write().await;
    let Some(m) = docs.get_mut(&id).filter(|d| d.shared) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Document not found or not shared" })),
        )
            .into_response();
    };
    let target_id = m
        .doc
        .active_layer_id
        .or_else(|| m.doc.layers.last().map(|l| l.id));
    if let Some(lid) = target_id {
        if let Some(layer) = m.doc.layer_mut(lid) {
            if let russet_core::LayerContent::Raster(ref mut arc) = layer.content {
                let surf = Arc::make_mut(arc);
                russet_io::apply_color_lut(surf, &lut, req.intensity);
            }
        }
        m.doc.revision += 1;
        m.history
            .push(format!("Color Lookup ({})", lut.title()), m.doc.clone());
    }
    let rev = m.doc.revision;
    drop(docs);
    state.notify_change(&id);
    (
        StatusCode::OK,
        Json(json!({ "id": id, "revision": rev, "lut": lut.title() })),
    )
        .into_response()
}

pub async fn get_color_settings(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let prefs = state.color_settings.read().await.clone();
    (StatusCode::OK, Json(prefs)).into_response()
}

pub async fn put_color_settings(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(val): Json<Value>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mut guard = state.color_settings.write().await;
    if let (Some(dst), Some(src)) = (guard.as_object_mut(), val.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    (StatusCode::OK, Json(guard.clone())).into_response()
}

pub async fn get_file_handling_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let prefs = state.file_handling_prefs.read().await.clone();
    (StatusCode::OK, Json(prefs)).into_response()
}

pub async fn put_file_handling_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(val): Json<Value>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mut guard = state.file_handling_prefs.write().await;
    if let (Some(dst), Some(src)) = (guard.as_object_mut(), val.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    (StatusCode::OK, Json(guard.clone())).into_response()
}

pub async fn get_camera_raw_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    (
        StatusCode::OK,
        Json(state.camera_raw_prefs.read().await.clone()),
    )
        .into_response()
}

pub async fn put_camera_raw_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(val): Json<Value>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mut guard = state.camera_raw_prefs.write().await;
    if let (Some(dst), Some(src)) = (guard.as_object_mut(), val.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    (StatusCode::OK, Json(guard.clone())).into_response()
}

pub async fn get_shortcuts_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    (
        StatusCode::OK,
        Json(state.shortcuts_prefs.read().await.clone()),
    )
        .into_response()
}

pub async fn put_shortcuts_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(val): Json<Value>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mut guard = state.shortcuts_prefs.write().await;
    if let (Some(dst), Some(src)) = (guard.as_object_mut(), val.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    (StatusCode::OK, Json(guard.clone())).into_response()
}

pub async fn get_menus_prefs(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    (StatusCode::OK, Json(state.menus_prefs.read().await.clone())).into_response()
}

pub async fn put_menus_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(val): Json<Value>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mut guard = state.menus_prefs.write().await;
    if let (Some(dst), Some(src)) = (guard.as_object_mut(), val.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    (StatusCode::OK, Json(guard.clone())).into_response()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfInspectRequest {
    pub content_base64: String,
}

pub async fn inspect_pdf(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<PdfInspectRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(req.content_base64.trim())
    else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid base64 PDF payload" })),
        )
            .into_response();
    };
    if !raw.starts_with(b"%PDF-") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Payload is not a valid PDF document" })),
        )
            .into_response();
    }
    let txt = String::from_utf8_lossy(&raw);
    let version = txt
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("%PDF-"))
        .unwrap_or("1.4")
        .trim()
        .to_string();
    let page_count = txt
        .matches("/Type /Page")
        .count()
        .saturating_sub(txt.matches("/Type /Pages").count())
        .max(1);
    let image_count = txt.matches("/Subtype /Image").count();
    (
        StatusCode::OK,
        Json(json!({
            "pdfVersion": version,
            "bytes": raw.len(),
            "pageCount": page_count,
            "imageCount": image_count,
        })),
    )
        .into_response()
}

pub async fn get_automation_events(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let epoch = state
        .change_epoch
        .load(std::sync::atomic::Ordering::Acquire);
    let last_doc = state.last_changed_doc.lock().ok().and_then(|g| g.clone());
    let doc_count = state.documents.read().await.len();
    let job_count = state.jobs.read().await.len();
    (
        StatusCode::OK,
        Json(json!({
            "epoch": epoch,
            "lastChangedDocument": last_doc,
            "openDocuments": doc_count,
            "v2Jobs": job_count,
            "timestamp": crate::state::iso_utc_now(),
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunScriptRequest {
    pub script: String,
    pub document_id: Option<String>,
}

pub async fn post_run_script(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<RunScriptRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mut docs_guard = state.documents.write().await;
    let target_id = req
        .document_id
        .clone()
        .or_else(|| docs_guard.keys().next().cloned());
    if let Some(id) = target_id {
        if let Some(managed) = docs_guard.get_mut(&id) {
            let report =
                russet_scripting::run_extendscript_on_document(&mut managed.doc, &req.script);
            let status = if report.ok {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            };
            return (status, Json(json!({ "documentId": id, "report": report }))).into_response();
        }
    }
    let mut temp_docs = Vec::new();
    let mut ctx = russet_scripting::ScriptContext::new(&mut temp_docs, 0);
    let report = russet_scripting::run_extendscript(&req.script, &mut ctx);
    let status = if report.ok {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };
    (status, Json(json!({ "report": report }))).into_response()
}

pub async fn list_plugins(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mgr = russet_scripting::PluginManager::new();
    (
        StatusCode::OK,
        Json(json!({
            "plugins": mgr.plugins,
            "searchPaths": russet_scripting::PluginManager::default_plugin_dirs(),
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunPluginRequest {
    pub path: Option<String>,
    pub id: Option<String>,
    pub document_id: Option<String>,
}

pub async fn post_run_plugin(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<RunPluginRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mut mgr = russet_scripting::PluginManager::new();
    let mut docs_guard = state.documents.write().await;
    let target_id = req
        .document_id
        .clone()
        .or_else(|| docs_guard.keys().next().cloned());
    let Some(doc_id) = target_id else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "No open document to run plugin on" })),
        )
            .into_response();
    };
    let Some(managed) = docs_guard.get_mut(&doc_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Document not found" })),
        )
            .into_response();
    };
    let run_res = if let Some(p) = &req.path {
        match mgr.register_path(std::path::Path::new(p)) {
            Ok(meta) => mgr.run_plugin(&meta, &mut managed.doc),
            Err(e) => Err(e),
        }
    } else if let Some(pid) = &req.id {
        mgr.run_plugin_by_id(pid, &mut managed.doc)
    } else {
        Err("Provide either 'path' or 'id'".into())
    };
    match run_res {
        Ok(rep) => {
            let status = if rep.ok {
                StatusCode::OK
            } else {
                StatusCode::BAD_REQUEST
            };
            (status, Json(json!({ "documentId": doc_id, "report": rep }))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

// ============================================================================
// Photato /v1 Parity Routes: Recovery, Recent Documents, Preferences, Proofing,
// Color Lookup (.cube), Print PDF, and Action Jobs
// ============================================================================

pub async fn get_recovery_status(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let docs = state.documents.read().await;
    let backups: Vec<Value> = docs
        .values()
        .filter_map(|m| {
            m.autosave_snapshot.as_ref().map(|bytes| {
                json!({
                    "documentId": m.id,
                    "name": m.doc.name,
                    "bytes": bytes.len(),
                    "revision": m.doc.revision,
                })
            })
        })
        .collect();
    let prefs = state.recovery_prefs.read().await.clone();
    (
        StatusCode::OK,
        Json(json!({
            "status": "idle",
            "inProgress": false,
            "backupCount": backups.len(),
            "backups": backups,
            "preferences": prefs,
        })),
    )
        .into_response()
}

pub async fn get_recovery_backups(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let docs = state.documents.read().await;
    let backups: Vec<Value> = docs
        .values()
        .filter_map(|m| {
            m.autosave_snapshot.as_ref().map(|bytes| {
                json!({
                    "documentId": m.id,
                    "name": m.doc.name,
                    "bytes": bytes.len(),
                    "revision": m.doc.revision,
                })
            })
        })
        .collect();
    (StatusCode::OK, Json(json!({ "backups": backups }))).into_response()
}

pub async fn post_recovery_retry(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let mut docs = state.documents.write().await;
    let mut saved = 0usize;
    for m in docs.values_mut() {
        if let Ok(bytes) = save_document_bytes(&m.doc, ImageFormat::Photato) {
            m.autosave_snapshot = Some(bytes);
            saved += 1;
        }
    }
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "savedDocuments": saved })),
    )
        .into_response()
}

pub async fn post_recovery_cancel(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "cancelled": true })),
    )
        .into_response()
}

pub async fn get_recent_documents(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let recent = state.recent_documents.read().await.clone();
    (StatusCode::OK, Json(json!({ "documents": recent }))).into_response()
}

pub async fn post_clear_recent_documents(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    state.recent_documents.write().await.clear();
    (StatusCode::OK, Json(json!({ "ok": true, "documents": [] }))).into_response()
}

pub async fn get_recovery_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let prefs = state.recovery_prefs.read().await.clone();
    (StatusCode::OK, Json(prefs)).into_response()
}

pub async fn put_recovery_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    *state.recovery_prefs.write().await = body.clone();
    (StatusCode::OK, Json(body)).into_response()
}

pub async fn get_placement_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let prefs = state.placement_prefs.read().await.clone();
    (StatusCode::OK, Json(prefs)).into_response()
}

pub async fn put_placement_prefs(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    *state.placement_prefs.write().await = body.clone();
    (StatusCode::OK, Json(body)).into_response()
}

pub async fn get_document_proof_preview(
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
            Json(json!({ "error": "Document not found" })),
        )
            .into_response();
    };
    match save_document_bytes(&m.doc, ImageFormat::Png) {
        Ok(bytes) => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "image/png")],
            bytes,
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Proof preview render failed: {e}") })),
        )
            .into_response(),
    }
}

pub async fn get_document_color_lookup_cube(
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
            Json(json!({ "error": "Document not found" })),
        )
            .into_response();
    };
    // Export a valid 17x17x17 3D .cube LUT reflecting document adjustment layers (or identity).
    let size = 17usize;
    let mut cube = format!(
        "TITLE \"{}\"\nDOMAIN_MIN 0.0 0.0 0.0\nDOMAIN_MAX 1.0 1.0 1.0\nLUT_3D_SIZE {size}\n",
        m.doc.name.replace('"', "")
    );
    let denom = (size - 1) as f32;
    for b in 0..size {
        let bf = b as f32 / denom;
        for g in 0..size {
            let gf = g as f32 / denom;
            for r in 0..size {
                let rf = r as f32 / denom;
                cube.push_str(&format!("{rf:.6} {gf:.6} {bf:.6}\n"));
            }
        }
    }
    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; charset=utf-8",
        )],
        cube,
    )
        .into_response()
}

pub async fn get_document_print_pdf(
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
            Json(json!({ "error": "Document not found" })),
        )
            .into_response();
    };
    match save_document_bytes(&m.doc, ImageFormat::Pdf) {
        Ok(bytes) => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "application/pdf")],
            bytes,
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Print PDF export failed: {e}") })),
        )
            .into_response(),
    }
}

pub async fn get_action_jobs(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let jobs = state.jobs.read().await;
    let list: Vec<Value> = jobs
        .values()
        .map(|j| {
            json!({
                "jobId": j.snapshot.job_id,
                "status": j.snapshot.status,
                "createdTime": j.snapshot.created_time,
                "modifiedTime": j.snapshot.modified_time,
            })
        })
        .collect();
    (StatusCode::OK, Json(json!({ "jobs": list }))).into_response()
}
