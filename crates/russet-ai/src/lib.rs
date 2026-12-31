//! BYOK Cloud Generative AI & Cross-Platform On-Device AI for Russet (`Photato on Rust`).
//!
//! - **BYOK Cloud Generative AI (`cloud`):** OpenRouter, OpenUncensored, and Custom OpenAI-Compatible
//!   endpoints (Ollama / ComfyUI / vLLM / Automatic1111) with non-destructive `Generate Image`,
//!   `Prompt to Edit`, and selection-masked `Generative Fill`.
//! - **Credential Store (`credentials`):** Cross-platform OS keychain (`os-keyring` feature) +
//!   environment variables + in-memory session storage.
//! - **On-Device AI (`local_ai`):** Zero-cloud-fee Subject Segmentation, Remove Background,
//!   Sky Segmentation, and 2×/4× Super-Resolution with hardware ML provider probing.
//! - **Intelligent Helper (`assistant`):** Natural-language edit planner targeting Russet's `/v1` engine.

pub mod assistant;
pub mod cloud;
pub mod credentials;
pub mod error;
pub mod local_ai;
pub mod onnx_matting;
pub mod raw_models;

pub use assistant::{plan_edits_offline, EditPlan, PlannedStep};
pub use cloud::{
    validate_base_url, CloudAiClient, CloudImageProvider, CloudModelInfo, CloudProviderConfig,
    GeneratedImageResult, MAX_CLOUD_IMAGE_BYTES, MAX_PROMPT_CHARS,
};
pub use credentials::{CredentialStore, DefaultCredentialStore, KEYRING_SERVICE};
pub use error::{AiError, AiResult};
pub use local_ai::{
    is_birefnet_installed, remove_background, segment_sky, segment_subject, super_resolve,
    uniform_backdrop_matte, OnDeviceRuntimeInfo,
};
pub use onnx_matting::{discover_onnx_model_path, install_birefnet_model, shared_models_dir};
pub use raw_models::{
    find_lensfun_profile, install_lensfun_database, install_neural_raw_enhance_models,
    installed_lensfun_xml_count, is_neural_raw_denoise_installed,
    is_neural_raw_superres_installed, register_neural_raw_enhance_hooks,
    run_onnx_raw_denoise_f32, run_onnx_raw_superres_2x_f32, shared_lensfun_dir,
    shared_raw_models_dir,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use axum::routing::{get, post};
    use axum::{Json, Router};
    use base64::Engine as _;
    use russet_core::{Document, SelectionMask, Surface};
    use russet_io::{encode_png, RasterEncodeOptions};
    use serde_json::json;
    use tokio::net::TcpListener;

    #[test]
    fn credential_store_round_trip_and_base_url_validation() {
        let store = DefaultCredentialStore::new();
        assert_eq!(
            store.get_api_key(CloudImageProvider::OpenRouter).unwrap(),
            None
        );
        store
            .set_api_key(CloudImageProvider::OpenRouter, "sk-or-v1-test-key")
            .unwrap();
        assert_eq!(
            store
                .get_api_key(CloudImageProvider::OpenRouter)
                .unwrap()
                .as_deref(),
            Some("sk-or-v1-test-key")
        );
        store
            .delete_api_key(CloudImageProvider::OpenRouter)
            .unwrap();
        assert_eq!(
            store.get_api_key(CloudImageProvider::OpenRouter).unwrap(),
            None
        );

        assert!(validate_base_url("https://openrouter.ai/api/v1").is_ok());
        assert!(validate_base_url("https://api.openuncensored.com/v1").is_ok());
        assert!(validate_base_url("http://127.0.0.1:8188/v1").is_ok());
        assert!(validate_base_url("http://evil.example.com/v1").is_err());
    }

    #[test]
    fn on_device_subject_sky_segmentation_and_super_resolution() {
        // 1. Remove Background & Select Subject on centered red subject over white studio backdrop
        let mut img = Surface::filled(32, 32, [250, 250, 250, 255]);
        for y in 8..24u32 {
            for x in 8..24u32 {
                img.set_pixel(x, y, [210, 35, 45, 255]);
            }
        }
        let cutout = remove_background(&img, 24.0, 0.0);
        assert_eq!(cutout.get_pixel(0, 0)[3], 0, "backdrop removed");
        assert_eq!(cutout.get_pixel(16, 16)[3], 255, "subject kept");

        // 2. Sky segmentation on blue upper half + dark green terrain lower half
        let mut landscape = Surface::filled(32, 32, [30, 80, 35, 255]);
        for y in 0..14u32 {
            for x in 0..32u32 {
                landscape.set_pixel(x, y, [110, 175, 240, 255]);
            }
        }
        let sky = segment_sky(&landscape);
        assert!(sky.get_pixel(16, 4)[0] > 200, "upper sky detected");
        assert!(sky.get_pixel(16, 28)[0] < 30, "lower terrain excluded");

        // 3. 2x Super-Resolution
        let up = super_resolve(&img, 2).unwrap();
        assert_eq!((up.width(), up.height()), (64, 64));

        // 4. Intelligent Helper offline plan
        let plan = plan_edits_offline("Make this dramatic black and white, punchier and sharper");
        assert!(plan.steps.iter().any(|s| s.command == "black_white"));
        assert!(plan.steps.iter().any(|s| s.command == "levels"));
        assert!(plan.steps.iter().any(|s| s.command == "unsharp_mask"));
    }

    #[tokio::test]
    async fn live_loopback_openrouter_and_openuncensored_generative_fill_e2e() {
        // Spin up a real local loopback OpenAI/OpenRouter compatible server to test the full HTTP pipeline!
        let sample = Surface::filled(16, 16, [255, 190, 40, 255]);
        let png = encode_png(&sample, &RasterEncodeOptions::default()).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
        let b64_or = b64.clone();
        let b64_ou = b64.clone();

        let app = Router::new()
            .route(
                "/models",
                get(|| async {
                    Json(json!({
                        "data": [
                            {
                                "id": "google/gemini-image-pro",
                                "name": "Gemini Image Pro",
                                "architecture": {
                                    "input_modalities": ["text", "image"],
                                    "output_modalities": ["image"]
                                }
                            },
                            {
                                "id": "text-only-llm",
                                "name": "Text Only",
                                "architecture": {
                                    "input_modalities": ["text"],
                                    "output_modalities": ["text"]
                                }
                            }
                        ]
                    }))
                }),
            )
            .route(
                "/chat/completions",
                post(move || {
                    let b = b64_or.clone();
                    async move {
                        Json(json!({
                            "choices": [{
                                "message": {
                                    "images": [{
                                        "image_url": { "url": format!("data:image/png;base64,{b}") }
                                    }]
                                }
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/images/edits",
                post(move || {
                    let b = b64_ou.clone();
                    async move { Json(json!({ "data": [{ "b64_json": b }] })) }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = CloudAiClient::new();

        // 1. OpenRouter model discovery filters to image-generating models
        let or_cfg = CloudProviderConfig {
            provider: CloudImageProvider::OpenRouter,
            base_url: Some(format!("http://{addr}")),
            model: "google/gemini-image-pro".into(),
            api_key: "sk-or-v1-demo".into(),
        };
        let models = client.list_models(&or_cfg).await.unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "google/gemini-image-pro");

        // 2. OpenRouter selection-masked Generative Fill creates non-destructive masked layer
        let mut doc = Document::new("GenFill", 16, 16);
        doc.add_background_layer(Surface::filled(16, 16, [20, 40, 80, 255]));
        doc.selection = Some(Arc::new(SelectionMask::rect(16, 16, 4, 4, 8, 8)));
        let lid = client
            .apply_generative_fill_to_document(&mut doc, &or_cfg, "golden sun", 0.0)
            .await
            .unwrap();
        let layer = doc.layer(lid).unwrap();
        assert!(layer.mask.is_some(), "selection attached as editable mask");
        assert_eq!(
            layer.raster_surface().unwrap().get_pixel(8, 8),
            [255, 190, 40, 255]
        );
        assert_eq!(layer.mask.as_ref().unwrap().get_pixel(0, 0)[0], 0);
        assert_eq!(layer.mask.as_ref().unwrap().get_pixel(8, 8)[0], 255);

        // 3. OpenUncensored `/images/edits` endpoint round-trip
        let ou_cfg = CloudProviderConfig {
            provider: CloudImageProvider::OpenUncensored,
            base_url: Some(format!("http://{addr}")),
            model: "flux-uncensored".into(),
            api_key: "ou-demo".into(),
        };
        let res = client
            .generate_or_edit(&ou_cfg, "dramatic studio rim light", Some(&sample), None)
            .await
            .unwrap();
        assert_eq!(res.surface.get_pixel(0, 0), [255, 190, 40, 255]);

        srv.abort();
    }
}
