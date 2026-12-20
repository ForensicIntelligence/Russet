//! Loopback HTTP server (`127.0.0.1` + `TCP_NODELAY`) hosting `/v1/*`, `/v2/*`,
//! and both bundled strict-CSP Browser Web Studios.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::routing::{delete, get, post};
use axum::Router;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::state::ApiState;
use crate::{ai_routes, v1, v2, web_studios};

/// Builds the full Axum `Router` for `/v1/*`, `/v2/*`, and `/studio/*`.
pub fn build_router(state: Arc<ApiState>) -> Router {
    Router::new()
        // Bundled strict-CSP Browser Web Studios
        .route("/", get(web_studios::serve_v1_studio))
        .route("/studio/v1", get(web_studios::serve_v1_studio))
        .route("/studio/v2", get(web_studios::serve_v2_studio))
        // Interactive /v1 API
        .route("/v1/capabilities", get(v1::get_capabilities))
        .route(
            "/v1/documents",
            get(v1::list_documents).post(v1::create_document),
        )
        .route("/v1/documents/import", post(v1::import_document))
        .route(
            "/v1/documents/{id}",
            get(v1::get_document).delete(v1::delete_document),
        )
        .route("/v1/documents/{id}/commands", post(v1::post_command))
        .route(
            "/v1/documents/{id}/file.{ext}",
            get(v1::export_document_file),
        )
        .route(
            "/v1/documents/{id}/proof-preview.png",
            get(v1::get_document_proof_preview),
        )
        .route(
            "/v1/documents/{id}/color-lookup.cube",
            get(v1::get_document_color_lookup_cube),
        )
        .route(
            "/v1/documents/{id}/print.pdf",
            get(v1::get_document_print_pdf),
        )
        .route("/v1/actions", get(v1::list_actions).post(v1::save_action))
        .route("/v1/action-jobs", get(v1::get_action_jobs))
        .route("/v1/batch-process", post(v1::batch_process))
        .route("/v1/recovery", get(v1::get_recovery_status))
        .route("/v1/recovery/backups", get(v1::get_recovery_backups))
        .route("/v1/recovery/retry", post(v1::post_recovery_retry))
        .route("/v1/recovery/cancel", post(v1::post_recovery_cancel))
        .route("/v1/recent-documents", get(v1::get_recent_documents))
        .route(
            "/v1/recent-documents/clear",
            post(v1::post_clear_recent_documents),
        )
        .route(
            "/v1/preferences/recovery",
            get(v1::get_recovery_prefs).put(v1::put_recovery_prefs),
        )
        .route(
            "/v1/preferences/placement",
            get(v1::get_placement_prefs).put(v1::put_placement_prefs),
        )
        .route("/v1/luts", get(v1::list_luts).post(v1::register_lut))
        .route("/v1/luts/clear", post(v1::clear_luts))
        .route("/v1/documents/{id}/apply-lut", post(v1::apply_document_lut))
        .route(
            "/v1/preferences/color-settings",
            get(v1::get_color_settings).put(v1::put_color_settings),
        )
        .route(
            "/v1/preferences/photoshop-file-handling",
            get(v1::get_file_handling_prefs).put(v1::put_file_handling_prefs),
        )
        .route(
            "/v1/preferences/camera-raw",
            get(v1::get_camera_raw_prefs).put(v1::put_camera_raw_prefs),
        )
        .route(
            "/v1/preferences/keyboard-shortcuts",
            get(v1::get_shortcuts_prefs).put(v1::put_shortcuts_prefs),
        )
        .route(
            "/v1/preferences/menus",
            get(v1::get_menus_prefs).put(v1::put_menus_prefs),
        )
        .route("/v1/pdf/inspect", post(v1::inspect_pdf))
        .route("/v1/automation/events", get(v1::get_automation_events))
        // ExtendScript (.jsx), UXP & Adobe .8bf Plugin Host
        .route("/v1/scripts/run", post(v1::post_run_script))
        .route("/v1/plugins", get(v1::list_plugins))
        .route("/v1/plugins/run", post(v1::post_run_plugin))
        // BYOK Cloud & On-Device AI Routes
        .route("/v1/ai/providers", get(ai_routes::get_ai_providers))
        .route(
            "/v1/ai/providers/key",
            post(ai_routes::post_ai_provider_key),
        )
        .route("/v1/ai/assistant", post(ai_routes::post_ai_assistant))
        .route("/v1/documents/{id}/ai", post(ai_routes::post_document_ai))
        // Drop-in Local Adobe Photoshop API /v2 Routes
        .route("/v2/create-composite", post(v2::post_create_composite))
        .route("/v2/execute-actions", post(v2::post_execute_actions))
        .route("/v2/edit", post(v2::post_edit))
        .route("/v2/remove-background", post(v2::post_remove_background))
        .route("/v2/mask", post(v2::post_mask))
        .route("/v2/generate-manifest", post(v2::post_generate_manifest))
        .route("/v2/create-artboard", post(v2::post_create_artboard))
        .route("/v2/status/{job_id}", get(v2::get_job_status))
        .route("/v2/assets/{job_id}/{idx}", get(v2::get_job_asset))
        .route("/v1/documents/{id}/close", delete(v1::delete_document))
        .with_state(state)
}

/// Binds strictly to `127.0.0.1:{port}` (pass `0` for ephemeral OS port in tests) and spawns
/// the Axum server with `TCP_NODELAY` enabled on every accepted connection.
pub async fn bind_loopback(
    port: u16,
    state: Arc<ApiState>,
) -> std::io::Result<(SocketAddr, JoinHandle<()>)> {
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let listener = TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    let app = build_router(state);
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((bound, handle))
}
