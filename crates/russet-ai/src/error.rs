//! Error types for `russet-ai`.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiError {
    #[error("the provider rejected the API key; check it in AI Provider Settings")]
    InvalidKey,

    #[error("could not reach the cloud AI provider: {0}")]
    Unavailable(String),

    #[error("provider requires additional credits (HTTP 402)")]
    PaymentRequired,

    #[error("provider rate-limited the request (HTTP 429)")]
    RateLimited,

    #[error("provider refused request (HTTP {0}): {1}")]
    ProviderRefused(u16, String),

    #[error("provider returned unexpected response: {0}")]
    InvalidResponse(String),

    #[error("prompt must be 1..=4000 characters")]
    InvalidPrompt,

    #[error("choose a valid AI model ID")]
    InvalidModel,

    #[error(
        "base URL must use https:// (or http://127.0.0.1 / http://localhost for local servers)"
    )]
    InvalidBaseUrl,

    #[error("cloud image exceeded 32 MiB limit")]
    ImageTooLarge,

    #[error("credential store error: {0}")]
    Credential(String),

    #[error("image decode/encode error: {0}")]
    Image(String),
}

pub type AiResult<T> = Result<T, AiError>;
