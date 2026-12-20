//! `/v1/ai/*` and `/v1/documents/{id}/ai` HTTP routes wired to `russet-ai`.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use russet_ai::{
    plan_edits_offline, remove_background, segment_sky, segment_subject, super_resolve,
    CloudImageProvider, CloudProviderConfig, CredentialStore, OnDeviceRuntimeInfo,
};
use russet_core::{SelectionMask, Surface};
use russet_imaging::composite_document;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::commands::{execute_single_mutation, CommandRequest};
use crate::state::ApiState;
use crate::v1::check_auth;

pub async fn get_ai_providers(State(state): State<Arc<ApiState>>, headers: HeaderMap) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let providers: Vec<Value> = CloudImageProvider::ALL
        .iter()
        .map(|&p| {
            let has_key = state.credentials.get_api_key(p).ok().flatten().is_some();
            json!({
                "id": p.id(),
                "displayName": p.display_name(),
                "defaultBaseUrl": p.default_base_url(),
                "keyPlaceholder": p.key_placeholder(),
                "configured": has_key,
            })
        })
        .collect();
    let local = OnDeviceRuntimeInfo::probe();
    (
        StatusCode::OK,
        Json(json!({
            "cloudProviders": providers,
            "onDevice": local,
            "onDeviceCapabilities": ["remove_background", "select_subject", "select_sky", "super_resolve"],
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetApiKeyRequest {
    pub provider: String,
    pub api_key: String,
}

pub async fn post_ai_provider_key(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<SetApiKeyRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let Some(p) = CloudImageProvider::parse(&req.provider) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("Unknown provider '{}'", req.provider) })),
        )
            .into_response();
    };
    if let Err(e) = state.credentials.set_api_key(p, &req.api_key) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response();
    }
    (
        StatusCode::OK,
        Json(json!({ "provider": p.id(), "configured": !req.api_key.trim().is_empty() })),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantRequest {
    pub prompt: String,
    #[serde(default)]
    pub apply_to_document_id: Option<String>,
}

pub async fn post_ai_assistant(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(req): Json<AssistantRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }
    let plan = plan_edits_offline(&req.prompt);
    let mut applied_revision = None;
    if let Some(doc_id) = &req.apply_to_document_id {
        let mut docs = state.documents.write().await;
        let Some(managed) = docs.get_mut(doc_id).filter(|d| d.shared) else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "Document not found or not shared." })),
            )
                .into_response();
        };
        for step in &plan.steps {
            let cmd = CommandRequest {
                command: step.command.clone(),
                layer_id: None,
                params: step.params.clone(),
                revision: None,
            };
            if let Err(e) = execute_single_mutation(&mut managed.doc, &cmd, &state.engine) {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Step '{}' failed: {e}", step.command) })),
                )
                    .into_response();
            }
        }
        managed.doc.revision += 1;
        managed
            .history
            .push(format!("Assistant: {}", req.prompt), managed.doc.clone());
        applied_revision = Some(managed.doc.revision);
    }
    (
        StatusCode::OK,
        Json(json!({ "plan": plan, "appliedRevision": applied_revision })),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentAiRequest {
    pub operation: String,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub tolerance: Option<f32>,
    #[serde(default)]
    pub feather: Option<f64>,
    #[serde(default)]
    pub scale: Option<u32>,
}

fn mask_surface_to_selection(mask: &Surface) -> SelectionMask {
    let cov: Vec<u8> = mask.bytes().chunks_exact(4).map(|px| px[0]).collect();
    SelectionMask {
        width: mask.width(),
        height: mask.height(),
        coverage: cov,
    }
}

pub async fn post_document_ai(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<DocumentAiRequest>,
) -> Response {
    if let Err(r) = check_auth(&state, &headers) {
        return r;
    }

    match req.operation.trim().to_ascii_lowercase().as_str() {
        "remove_background" => {
            let mut docs = state.documents.write().await;
            let Some(m) = docs.get_mut(&id).filter(|d| d.shared) else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": "Document not found" })),
                )
                    .into_response();
            };
            let flat = match composite_document(&m.doc) {
                Ok(s) => s,
                Err(e) => {
                    return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response()
                }
            };
            let cut = remove_background(
                &flat,
                req.tolerance.unwrap_or(28.0),
                req.feather.unwrap_or(0.0),
            );
            for existing in &mut m.doc.layers {
                existing.visible = false;
            }
            let lid = m.doc.add_raster_layer("Subject Cutout", cut, None);
            m.doc.revision += 1;
            m.history.push("AI Remove Background", m.doc.clone());
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "operation": "remove_background", "layerId": lid.0, "revision": m.doc.revision })),
            )
                .into_response()
        }
        "select_subject" | "select_sky" => {
            let is_sky = req.operation.eq_ignore_ascii_case("select_sky");
            let mut docs = state.documents.write().await;
            let Some(m) = docs.get_mut(&id).filter(|d| d.shared) else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": "Document not found" })),
                )
                    .into_response();
            };
            let flat = match composite_document(&m.doc) {
                Ok(s) => s,
                Err(e) => {
                    return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response()
                }
            };
            let mask = if is_sky {
                segment_sky(&flat)
            } else {
                segment_subject(
                    &flat,
                    req.tolerance.unwrap_or(28.0),
                    req.feather.unwrap_or(1.0),
                )
            };
            m.doc.selection = Some(Arc::new(mask_surface_to_selection(&mask)));
            m.doc.revision += 1;
            m.history.push(
                if is_sky {
                    "AI Select Sky"
                } else {
                    "AI Select Subject"
                },
                m.doc.clone(),
            );
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "operation": req.operation, "revision": m.doc.revision })),
            )
                .into_response()
        }
        "super_resolve" => {
            let mut docs = state.documents.write().await;
            let Some(m) = docs.get_mut(&id).filter(|d| d.shared) else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": "Document not found" })),
                )
                    .into_response();
            };
            let flat = match composite_document(&m.doc) {
                Ok(s) => s,
                Err(e) => {
                    return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response()
                }
            };
            let up = match super_resolve(&flat, req.scale.unwrap_or(2)) {
                Ok(s) => s,
                Err(e) => {
                    return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response()
                }
            };
            m.doc.width = up.width();
            m.doc.height = up.height();
            m.doc.layers.clear();
            m.doc.add_background_layer(up);
            m.doc.revision += 1;
            m.history.push("AI Super Resolution", m.doc.clone());
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "operation": "super_resolve", "width": m.doc.width, "height": m.doc.height, "revision": m.doc.revision })),
            )
                .into_response()
        }
        "generate_image" | "prompt_edit" | "generative_fill" => {
            let prompt = req.prompt.clone().unwrap_or_default();
            let provider = req
                .provider
                .as_deref()
                .and_then(CloudImageProvider::parse)
                .unwrap_or(CloudImageProvider::OpenRouter);
            let key = req
                .api_key
                .clone()
                .filter(|k| !k.trim().is_empty())
                .or_else(|| state.credentials.get_api_key(provider).ok().flatten())
                .unwrap_or_default();
            let cfg = CloudProviderConfig {
                provider,
                base_url: req.base_url.clone(),
                model: req
                    .model
                    .clone()
                    .unwrap_or_else(|| "google/gemini-2.5-flash-image-preview".into()),
                api_key: key,
            };

            let mut doc_clone = {
                let docs = state.documents.read().await;
                let Some(m) = docs.get(&id).filter(|d| d.shared) else {
                    return (
                        StatusCode::NOT_FOUND,
                        Json(json!({ "error": "Document not found" })),
                    )
                        .into_response();
                };
                m.doc.clone()
            };

            let op_res = if req.operation.eq_ignore_ascii_case("generate_image") {
                state
                    .ai_client
                    .generate_or_edit(&cfg, &prompt, None, None)
                    .await
                    .map(|g| {
                        doc_clone.add_raster_layer(
                            format!("AI Generated: {prompt}"),
                            g.surface,
                            None,
                        )
                    })
            } else {
                state
                    .ai_client
                    .apply_generative_fill_to_document(
                        &mut doc_clone,
                        &cfg,
                        &prompt,
                        req.feather.unwrap_or(2.0),
                    )
                    .await
            };

            match op_res {
                Ok(lid) => {
                    let mut docs = state.documents.write().await;
                    if let Some(m) = docs.get_mut(&id) {
                        doc_clone.revision = m.doc.revision + 1;
                        m.doc = doc_clone;
                        m.history
                            .push(format!("AI {}: {}", req.operation, prompt), m.doc.clone());
                        return (
                            StatusCode::OK,
                            Json(json!({
                                "ok": true,
                                "operation": req.operation,
                                "provider": provider.id(),
                                "layerId": lid.0,
                                "revision": m.doc.revision,
                            })),
                        )
                            .into_response();
                    }
                    (
                        StatusCode::NOT_FOUND,
                        Json(json!({ "error": "Document closed" })),
                    )
                        .into_response()
                }
                Err(e) => (
                    StatusCode::BAD_GATEWAY,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                )
                    .into_response(),
            }
        }
        other => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("Unsupported AI operation '{other}'") })),
        )
            .into_response(),
    }
}
