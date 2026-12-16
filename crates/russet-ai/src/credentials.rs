//! Cross-platform BYOK API key storage (macOS Keychain, Windows Credential Manager,
//! Linux Secret Service via optional `os-keyring` feature, plus environment variables
//! and in-memory storage for headless/CI sessions).

use std::collections::HashMap;
use std::sync::RwLock;

use crate::cloud::CloudImageProvider;
use crate::error::{AiError, AiResult};

pub const KEYRING_SERVICE: &str = "ca.forensicintelligence.russet";

/// Unified credential storage abstraction across OS keychains, env vars, and tests.
pub trait CredentialStore: Send + Sync {
    fn get_api_key(&self, provider: CloudImageProvider) -> AiResult<Option<String>>;
    fn set_api_key(&self, provider: CloudImageProvider, key: &str) -> AiResult<()>;
    fn delete_api_key(&self, provider: CloudImageProvider) -> AiResult<()>;
}

/// Environment-variable + in-memory credential store (works everywhere with zero OS daemon deps).
#[derive(Default)]
pub struct DefaultCredentialStore {
    memory: RwLock<HashMap<CloudImageProvider, String>>,
}

impl DefaultCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn env_var_name(provider: CloudImageProvider) -> &'static str {
        match provider {
            CloudImageProvider::OpenRouter => "RUSSET_OPENROUTER_API_KEY",
            CloudImageProvider::OpenUncensored => "RUSSET_OPENUNCENSORED_API_KEY",
            CloudImageProvider::Custom => "RUSSET_CUSTOM_AI_API_KEY",
        }
    }
}

impl CredentialStore for DefaultCredentialStore {
    fn get_api_key(&self, provider: CloudImageProvider) -> AiResult<Option<String>> {
        if let Ok(guard) = self.memory.read() {
            if let Some(k) = guard.get(&provider) {
                if !k.trim().is_empty() {
                    return Ok(Some(k.clone()));
                }
            }
        }
        #[cfg(feature = "os-keyring")]
        {
            if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, provider.keychain_account()) {
                if let Ok(secret) = entry.get_password() {
                    if !secret.trim().is_empty() {
                        return Ok(Some(secret));
                    }
                }
            }
        }
        if let Ok(val) = std::env::var(Self::env_var_name(provider)) {
            if !val.trim().is_empty() {
                return Ok(Some(val));
            }
        }
        Ok(None)
    }

    fn set_api_key(&self, provider: CloudImageProvider, key: &str) -> AiResult<()> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return self.delete_api_key(provider);
        }
        #[cfg(feature = "os-keyring")]
        {
            if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, provider.keychain_account()) {
                entry
                    .set_password(trimmed)
                    .map_err(|e| AiError::Credential(e.to_string()))?;
            }
        }
        let mut guard = self
            .memory
            .write()
            .map_err(|_| AiError::Credential("credential lock poisoned".into()))?;
        guard.insert(provider, trimmed.to_string());
        Ok(())
    }

    fn delete_api_key(&self, provider: CloudImageProvider) -> AiResult<()> {
        #[cfg(feature = "os-keyring")]
        {
            if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, provider.keychain_account()) {
                let _ = entry.delete_credential();
            }
        }
        let mut guard = self
            .memory
            .write()
            .map_err(|_| AiError::Credential("credential lock poisoned".into()))?;
        guard.remove(&provider);
        Ok(())
    }
}
