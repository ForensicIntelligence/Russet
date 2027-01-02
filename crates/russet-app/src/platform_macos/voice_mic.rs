//! Lazy macOS Voice Dictation + Configured Cloud AI Workflow Refiner for Russet.
//!
//! STRICT PRIVACY INVARIANT: Never touches macOS Microphone or Speech Recognition APIs until
//! `toggle_voice_listening()` is explicitly called by clicking the Voice Microphone button.

use std::ffi::CStr;
use std::os::raw::{c_char, c_int};
use std::process::Command;
use std::sync::Mutex;

use russet_ai::{CloudImageProvider, CredentialStore, DefaultCredentialStore};
use russet_ui_core::{
    AiWorkflowPlanResult, AiWorkflowPlanner, AxonCompiler, AxonProgram, AxonSynthesizer,
};

type RussetVoiceCallback = extern "C" fn(*const c_char, *const c_char, c_int);

extern "C" {
    fn russet_voice_start(cb: RussetVoiceCallback);
    fn russet_voice_stop();
}

#[derive(Debug, Clone)]
pub struct VoiceUpdate {
    pub transcript: Option<String>,
    pub status: Option<String>,
    pub is_listening: bool,
}

static PENDING_VOICE: Mutex<Option<VoiceUpdate>> = Mutex::new(None);
static PENDING_CLOUD_AI: Mutex<Option<Result<AiWorkflowPlanResult, String>>> = Mutex::new(None);
static PENDING_AXON_DERIVE: Mutex<Option<AxonProgram>> = Mutex::new(None);

extern "C" fn voice_ffi_callback(
    transcript: *const c_char,
    status: *const c_char,
    is_listening: c_int,
) {
    let t = if transcript.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(transcript) }
            .to_str()
            .ok()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    };
    let s = if status.is_null() {
        None
    } else {
        unsafe { CStr::from_ptr(status) }
            .to_str()
            .ok()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    };
    if let Ok(mut guard) = PENDING_VOICE.lock() {
        *guard = Some(VoiceUpdate {
            transcript: t,
            status: s,
            is_listening: is_listening != 0,
        });
    }
}

/// Starts or stops native macOS Apple Speech + AVAudioEngine dictation.
/// Microphone & Speech permissions are requested ONLY inside `russet_voice_start` on click.
pub fn set_voice_listening(enable: bool) {
    if enable {
        unsafe { russet_voice_start(voice_ffi_callback) };
    } else {
        unsafe { russet_voice_stop() };
    }
}

pub fn take_pending_voice_update() -> Option<VoiceUpdate> {
    PENDING_VOICE.try_lock().ok().and_then(|mut g| g.take())
}

pub fn take_pending_cloud_ai_result() -> Option<Result<AiWorkflowPlanResult, String>> {
    PENDING_CLOUD_AI.try_lock().ok().and_then(|mut g| g.take())
}

pub fn take_pending_axon_derive() -> Option<AxonProgram> {
    PENDING_AXON_DERIVE
        .try_lock()
        .ok()
        .and_then(|mut g| g.take())
}

/// Derives a compiled `AxonProgram` ONCE using configured AI Settings (or local AI compiler fallback).
/// Stores ONLY the compiled algorithm (`algorithm_source` + `ops`), NEVER the user prompt.
pub fn spawn_cloud_ai_axon_derive(request: String) {
    std::thread::spawn(move || {
        let store = DefaultCredentialStore::new();
        let found = CloudImageProvider::ALL.into_iter().find_map(|prov| {
            let key = store.get_api_key(prov).ok().flatten()?;
            let trimmed = key.trim();
            if trimmed.is_empty() {
                return None;
            }
            let base = prov.default_base_url();
            if base.is_empty() {
                return None;
            }
            let model = match prov {
                CloudImageProvider::OpenRouter => "openai/gpt-4o-mini",
                _ => "default",
            };
            Some((
                prov.display_name(),
                base.to_string(),
                trimmed.to_string(),
                model.to_string(),
            ))
        });

        let program = if let Some((provider_name, base_url, api_key, model)) = found {
            let payload = serde_json::json!({
                "model": model,
                "temperature": 0.25,
                "messages": [
                    { "role": "system", "content": AxonSynthesizer::CLOUD_DSL_SYSTEM_PROMPT },
                    { "role": "user", "content": format!("Derive a compiled Axon pixel algorithm for: {request}") }
                ]
            });
            let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));
            let compiled = Command::new("curl")
                .args([
                    "-fsS",
                    "--max-time",
                    "18",
                    "-X",
                    "POST",
                    &endpoint,
                    "-H",
                    "Content-Type: application/json",
                    "-H",
                    &format!("Authorization: Bearer {api_key}"),
                    "-H",
                    "HTTP-Referer: https://forensicintelligence.github.io/Russet/",
                    "-H",
                    "X-Title: Russet Axon Compiler",
                    "-d",
                    &payload.to_string(),
                ])
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| {
                    let body = String::from_utf8_lossy(&out.stdout);
                    let content = serde_json::from_str::<serde_json::Value>(&body)
                        .ok()
                        .and_then(|v| {
                            v.get("choices")?
                                .as_array()?
                                .first()?
                                .get("message")?
                                .get("content")?
                                .as_str()
                                .map(|s| s.to_string())
                        })?;
                    let cleaned = content
                        .replace("```axon", "")
                        .replace("```c", "")
                        .replace("```", "");
                    AxonCompiler::compile(
                        cleaned.trim(),
                        "Axon_Cloud_Derived_v1",
                        &format!("{provider_name} ({model})"),
                    )
                });
            compiled.unwrap_or_else(|| AxonSynthesizer::derive_local(&request))
        } else {
            AxonSynthesizer::derive_local(&request)
        };

        if let Ok(mut g) = PENDING_AXON_DERIVE.lock() {
            *g = Some(program);
        }
    });
}

/// Refines a workflow prompt asynchronously using the user's configured AI Settings
/// (`KeychainCredentialStore`: OpenRouter, OpenUncensored, or Custom OpenAI-compatible server).
pub fn spawn_cloud_ai_workflow_refine(prompt: String) {
    std::thread::spawn(move || {
        let store = DefaultCredentialStore::new();
        let found = CloudImageProvider::ALL.into_iter().find_map(|prov| {
            let key = store.get_api_key(prov).ok().flatten()?;
            let trimmed = key.trim();
            if trimmed.is_empty() {
                return None;
            }
            let base = prov.default_base_url();
            if base.is_empty() {
                return None;
            }
            let model = match prov {
                CloudImageProvider::OpenRouter => "openai/gpt-4o-mini",
                _ => "default",
            };
            Some((
                prov.display_name(),
                base.to_string(),
                trimmed.to_string(),
                model.to_string(),
            ))
        });

        let Some((provider_name, base_url, api_key, model)) = found else {
            if let Ok(mut g) = PENDING_CLOUD_AI.lock() {
                *g = Some(Err(
                    "Built with Local AI Planner (configure AI Settings… for cloud LLM refinement)."
                        .into(),
                ));
            }
            return;
        };

        let system_prompt = "You are Russet's Workflow Flowchart Planner. Convert the user's plain-English photo editing request into compact JSON. Allowed step kinds ONLY: duplicateLayer, gaussianBlur, brightnessContrast, hueSaturation, levels, unsharpMask, reduceNoise, invert, desaturate, removeBackground. Return ONLY valid JSON: {\"name\":\"Short title\",\"variables\":[{\"name\":\"contrast_boost\",\"value\":42,\"bindNodeIndex\":1,\"bindParam\":\"contrast\"}],\"steps\":[{\"kind\":\"gaussianBlur\",\"title\":\"Soft Glow\",\"params\":{\"radius\":2.0}}]}";

        let payload = serde_json::json!({
            "model": model,
            "temperature": 0.2,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": prompt }
            ]
        });

        let endpoint = format!("{}/chat/completions", base_url.trim_end_matches('/'));
        let output = Command::new("curl")
            .args([
                "-fsS",
                "--max-time",
                "18",
                "-X",
                "POST",
                &endpoint,
                "-H",
                "Content-Type: application/json",
                "-H",
                &format!("Authorization: Bearer {api_key}"),
                "-H",
                "HTTP-Referer: https://forensicintelligence.github.io/Russet/",
                "-H",
                "X-Title: Russet Workflow Builder",
                "-d",
                &payload.to_string(),
            ])
            .output();

        let outcome = match output {
            Ok(out) if out.status.success() => {
                let body = String::from_utf8_lossy(&out.stdout);
                let content = serde_json::from_str::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|v| {
                        v.get("choices")?
                            .as_array()?
                            .first()?
                            .get("message")?
                            .get("content")?
                            .as_str()
                            .map(|s| s.to_string())
                    });
                if let Some(txt) = content {
                    if let Some(mut plan) = AiWorkflowPlanner::parse_cloud_json(&txt, &prompt) {
                        plan.explanation = format!("{provider_name}: {}", plan.explanation);
                        Ok(plan)
                    } else {
                        Err(format!(
                            "Built with Local AI Planner ({provider_name} returned non-JSON)."
                        ))
                    }
                } else {
                    Err(format!(
                        "Built with Local AI Planner ({provider_name} response empty)."
                    ))
                }
            }
            _ => Err(format!(
                "Built with Local AI Planner ({provider_name} request unavailable)."
            )),
        };

        if let Ok(mut g) = PENDING_CLOUD_AI.lock() {
            *g = Some(outcome);
        }
    });
}
