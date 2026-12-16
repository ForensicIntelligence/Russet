//! BYOK Cloud Generative AI Client — OpenRouter, OpenUncensored & Custom OpenAI-Compatible.
//!
//! Mirrors Photato Build 1089's `OpenRouterClient.swift`:
//! - `OpenRouter` (`https://openrouter.ai/api/v1`)
//! - `OpenUncensored` (`https://api.openuncensored.com/v1`)
//! - `Custom` (Ollama / ComfyUI / vLLM / Automatic1111 / LM Studio / any OpenAI-compatible server)
//! - Non-destructive `Generate Image`, `Prompt to Edit`, and selection-masked `Generative Fill`
//!   arriving as editable layers with single-step Undo.

use std::sync::Arc;

use base64::Engine as _;
use russet_core::{Document, LayerId, SelectionMask, Surface};
use russet_imaging::{composite_document, feather_mask, resize, ResamplingMethod};
use russet_io::{decode_standard, encode_png, ImageFormat, RasterEncodeOptions};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{AiError, AiResult};

pub const MAX_CLOUD_IMAGE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_PROMPT_CHARS: usize = 4_000;

/// Supported BYOK cloud image-generation & editing providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloudImageProvider {
    OpenRouter,
    OpenUncensored,
    Custom,
}

impl CloudImageProvider {
    pub const ALL: [Self; 3] = [Self::OpenRouter, Self::OpenUncensored, Self::Custom];

    pub fn id(self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter",
            Self::OpenUncensored => "openuncensored",
            Self::Custom => "custom",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::OpenRouter => "OpenRouter",
            Self::OpenUncensored => "OpenUncensored",
            Self::Custom => "Custom (OpenAI-Compatible)",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::OpenUncensored => "https://api.openuncensored.com/v1",
            Self::Custom => "",
        }
    }

    pub fn key_placeholder(self) -> &'static str {
        match self {
            Self::OpenRouter => "sk-or-v1-...",
            Self::OpenUncensored => "ou-...",
            Self::Custom => "Enter API key",
        }
    }

    pub fn keychain_account(self) -> &'static str {
        match self {
            Self::OpenRouter => "api-key",
            Self::OpenUncensored => "api-key-openuncensored",
            Self::Custom => "api-key-custom",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "openrouter" | "open_router" => Some(Self::OpenRouter),
            "openuncensored" | "open_uncensored" => Some(Self::OpenUncensored),
            "custom" | "openai" | "local" => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Provider configuration for a single cloud AI request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudProviderConfig {
    pub provider: CloudImageProvider,
    pub base_url: Option<String>,
    pub model: String,
    pub api_key: String,
}

impl CloudProviderConfig {
    pub fn resolved_base_url(&self) -> AiResult<String> {
        let raw = self
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.provider.default_base_url());
        validate_base_url(raw)?;
        Ok(raw.trim_end_matches('/').to_string())
    }
}

/// Validates that a provider base URL uses `https://` or loopback `http://localhost` / `http://127.0.0.1`.
pub fn validate_base_url(url: &str) -> AiResult<()> {
    let trimmed = url.trim();
    if trimmed.starts_with("https://")
        || trimmed.starts_with("http://127.0.0.1")
        || trimmed.starts_with("http://localhost")
        || trimmed.starts_with("http://[::1]")
    {
        Ok(())
    } else {
        Err(AiError::InvalidBaseUrl)
    }
}

/// Model descriptor returned by `/models`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudModelInfo {
    pub id: String,
    pub name: String,
    pub accepts_reference: bool,
}

/// Result of a cloud image generation or edit call.
#[derive(Debug, Clone)]
pub struct GeneratedImageResult {
    pub surface: Surface,
    pub provider: CloudImageProvider,
    pub model: String,
    pub prompt: String,
}

/// Pure-Rust async HTTP client for OpenRouter, OpenUncensored, and Custom OpenAI-compatible servers.
#[derive(Clone)]
pub struct CloudAiClient {
    http: reqwest::Client,
}

impl Default for CloudAiClient {
    fn default() -> Self {
        Self::new()
    }
}

impl CloudAiClient {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Russet/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("reqwest rustls client");
        Self { http }
    }

    /// Fetches available image-capable models from `{base_url}/models`.
    pub async fn list_models(&self, cfg: &CloudProviderConfig) -> AiResult<Vec<CloudModelInfo>> {
        let base = cfg.resolved_base_url()?;
        let url = format!("{base}/models");
        let resp = self
            .http
            .get(&url)
            .bearer_auth(cfg.api_key.trim())
            .header(
                "HTTP-Referer",
                "https://www.forensicintelligence.ca/photato/",
            )
            .header("X-Title", "Russet (Photato on Rust)")
            .send()
            .await
            .map_err(|e| AiError::Unavailable(e.to_string()))?;
        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(AiError::InvalidKey);
        }
        if status == 402 {
            return Err(AiError::PaymentRequired);
        }
        if status == 429 {
            return Err(AiError::RateLimited);
        }
        if !resp.status().is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(AiError::ProviderRefused(status, txt));
        }
        let val: Value = resp
            .json()
            .await
            .map_err(|e| AiError::InvalidResponse(e.to_string()))?;
        let data = val
            .get("data")
            .and_then(|v| v.as_array())
            .ok_or_else(|| AiError::InvalidResponse("missing 'data' array in /models".into()))?;
        let mut models = Vec::new();
        for item in data {
            let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(id)
                .to_string();
            let (gen_ok, accepts_ref) = if let Some(arch) = item.get("architecture") {
                let ins: Vec<&str> = arch
                    .get("input_modalities")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
                    .unwrap_or_default();
                let outs: Vec<&str> = arch
                    .get("output_modalities")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
                    .unwrap_or_default();
                if ins.is_empty() && outs.is_empty() {
                    (true, true)
                } else {
                    (
                        ins.contains(&"text") && outs.contains(&"image"),
                        ins.contains(&"image"),
                    )
                }
            } else {
                (true, true)
            };
            if gen_ok {
                models.push(CloudModelInfo {
                    id: id.to_string(),
                    name,
                    accepts_reference: accepts_ref,
                });
            }
        }
        Ok(models)
    }

    /// Generates an image from a text prompt (optionally conditioned on a reference surface for
    /// `Prompt to Edit` or `Generative Fill`).
    pub async fn generate_or_edit(
        &self,
        cfg: &CloudProviderConfig,
        prompt: &str,
        reference: Option<&Surface>,
        size: Option<&str>,
    ) -> AiResult<GeneratedImageResult> {
        let prompt = prompt.trim();
        if prompt.is_empty() || prompt.chars().count() > MAX_PROMPT_CHARS {
            return Err(AiError::InvalidPrompt);
        }
        if cfg.model.trim().is_empty() {
            return Err(AiError::InvalidModel);
        }
        let base = cfg.resolved_base_url()?;

        let (endpoint, payload) = if cfg.provider == CloudImageProvider::OpenRouter {
            let mut content = vec![json!({ "type": "text", "text": prompt })];
            if let Some(ref_surf) = reference {
                let png = encode_png(ref_surf, &RasterEncodeOptions::default())
                    .map_err(|e| AiError::Image(e.to_string()))?;
                let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
                content.push(json!({
                    "type": "image_url",
                    "image_url": { "url": format!("data:image/png;base64,{b64}") }
                }));
            }
            (
                format!("{base}/chat/completions"),
                json!({
                    "model": cfg.model.trim(),
                    "modalities": ["image", "text"],
                    "messages": [{ "role": "user", "content": content }],
                }),
            )
        } else {
            // OpenUncensored & Custom OpenAI-compatible `/images/generations` (or `/images/edits`)
            let mut body = json!({
                "model": cfg.model.trim(),
                "prompt": prompt,
                "n": 1,
                "response_format": "b64_json",
            });
            if let Some(sz) = size {
                body["size"] = Value::String(sz.to_string());
            }
            if let Some(ref_surf) = reference {
                let png = encode_png(ref_surf, &RasterEncodeOptions::default())
                    .map_err(|e| AiError::Image(e.to_string()))?;
                let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
                body["image"] = Value::String(format!("data:image/png;base64,{b64}"));
                (format!("{base}/images/edits"), body)
            } else {
                (format!("{base}/images/generations"), body)
            }
        };

        let resp = self
            .http
            .post(&endpoint)
            .bearer_auth(cfg.api_key.trim())
            .header(
                "HTTP-Referer",
                "https://www.forensicintelligence.ca/photato/",
            )
            .header("X-Title", "Russet (Photato on Rust)")
            .json(&payload)
            .send()
            .await
            .map_err(|e| AiError::Unavailable(e.to_string()))?;

        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(AiError::InvalidKey);
        }
        if status == 402 {
            return Err(AiError::PaymentRequired);
        }
        if status == 429 {
            return Err(AiError::RateLimited);
        }
        if !resp.status().is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(AiError::ProviderRefused(status, txt));
        }

        let val: Value = resp
            .json()
            .await
            .map_err(|e| AiError::InvalidResponse(e.to_string()))?;
        let raw_bytes = self.extract_image_bytes(&val).await?;
        if raw_bytes.len() > MAX_CLOUD_IMAGE_BYTES {
            return Err(AiError::ImageTooLarge);
        }
        let fmt = ImageFormat::detect(&raw_bytes, None).unwrap_or(ImageFormat::Png);
        let decoded =
            decode_standard(&raw_bytes, fmt).map_err(|e| AiError::Image(e.to_string()))?;

        Ok(GeneratedImageResult {
            surface: decoded.surface,
            provider: cfg.provider,
            model: cfg.model.clone(),
            prompt: prompt.to_string(),
        })
    }

    async fn extract_image_bytes(&self, val: &Value) -> AiResult<Vec<u8>> {
        // 1. Standard OpenAI / OpenUncensored `data[0].b64_json` or `data[0].url`
        if let Some(first) = val
            .get("data")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
        {
            if let Some(b64) = first.get("b64_json").and_then(|v| v.as_str()) {
                return decode_base64_or_data_url(b64);
            }
            if let Some(url) = first.get("url").and_then(|v| v.as_str()) {
                return self.resolve_image_url(url).await;
            }
        }
        // 2. OpenRouter `choices[0].message.images[0].image_url.url`
        if let Some(msg) = val
            .get("choices")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|c| c.get("message"))
        {
            if let Some(url) = msg
                .get("images")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|img| img.get("image_url").or_else(|| img.get("imageUrl")))
                .and_then(|iu| iu.get("url"))
                .and_then(|v| v.as_str())
            {
                return self.resolve_image_url(url).await;
            }
            if let Some(content) = msg.get("content").and_then(|v| v.as_str()) {
                if let Some(idx) = content.find("data:image/") {
                    let tail = &content[idx..];
                    let end = tail
                        .find(|c: char| c.is_whitespace() || c == ')' || c == '"')
                        .unwrap_or(tail.len());
                    return decode_base64_or_data_url(&tail[..end]);
                }
            }
        }
        Err(AiError::InvalidResponse(
            "no image payload found in provider response".into(),
        ))
    }

    async fn resolve_image_url(&self, url: &str) -> AiResult<Vec<u8>> {
        if url.starts_with("data:image/") {
            return decode_base64_or_data_url(url);
        }
        validate_base_url(url)?;
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| AiError::Unavailable(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(AiError::ProviderRefused(
                resp.status().as_u16(),
                "image download failed".into(),
            ));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| AiError::InvalidResponse(e.to_string()))?;
        if bytes.len() > MAX_CLOUD_IMAGE_BYTES {
            return Err(AiError::ImageTooLarge);
        }
        Ok(bytes.to_vec())
    }

    /// Non-destructive **Generative Fill** or **Prompt to Edit**:
    /// Calls the BYOK cloud provider with the current composite canvas and attaches the result
    /// as a new editable raster layer. When `doc.selection` is active, converts the selection
    /// (with soft feathering) into the new layer's raster mask so only the selected region fills!
    pub async fn apply_generative_fill_to_document(
        &self,
        doc: &mut Document,
        cfg: &CloudProviderConfig,
        prompt: &str,
        feather_px: f64,
    ) -> AiResult<LayerId> {
        let composite = composite_document(doc).map_err(|e| AiError::Image(e.to_string()))?;
        let gen = self
            .generate_or_edit(cfg, prompt, Some(&composite), None)
            .await?;
        let fitted = if gen.surface.width() != doc.width || gen.surface.height() != doc.height {
            resize(
                &gen.surface,
                doc.width,
                doc.height,
                ResamplingMethod::Bicubic,
            )
            .map_err(|e| AiError::Image(e.to_string()))?
        } else {
            gen.surface
        };

        let layer_name = format!(
            "AI Fill ({}): {}",
            cfg.provider.display_name(),
            prompt.chars().take(28).collect::<String>()
        );
        let lid = doc.add_raster_layer(layer_name, fitted, None);
        if let Some(sel) = &doc.selection {
            let mask_surf = selection_to_mask_surface(sel, feather_px);
            if let Some(layer) = doc.layer_mut(lid) {
                layer.mask = Some(Arc::new(mask_surf));
            }
        }
        Ok(lid)
    }
}

fn selection_to_mask_surface(sel: &SelectionMask, feather_px: f64) -> Surface {
    let mut bytes = Vec::with_capacity(sel.coverage.len() * 4);
    for &c in &sel.coverage {
        bytes.extend_from_slice(&[c, c, c, 255]);
    }
    let surf = Surface::from_rgba8(sel.width, sel.height, bytes).unwrap();
    if feather_px > 0.2 {
        feather_mask(&surf, feather_px)
    } else {
        surf
    }
}

fn decode_base64_or_data_url(raw: &str) -> AiResult<Vec<u8>> {
    let payload = if let Some((_, b64)) = raw.split_once(";base64,") {
        b64.trim()
    } else {
        raw.trim()
    };
    base64::engine::general_purpose::STANDARD
        .decode(payload)
        .map_err(|e| AiError::InvalidResponse(format!("invalid base64 image: {e}")))
}
