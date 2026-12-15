//! Dual local HTTP API contract for Russet, wire-compatible with Photato Build 1087:
//! - `/v1/*`: Stateful interactive document API (353 commands + Web Studio wire protocol)
//! - `/v2/*`: Drop-in local Adobe Photoshop API v2 resource action job routes

pub const ENGINE_MODE_HEADER: &str = "X-Photato-Engine-Mode";
pub const PHOTATO_REFERENCE_BUILD: u32 = 1087;
pub const PHOTATO_V1_TARGET_COMMANDS: usize = 353;

/// Core route groups mirrored from Photato's local automation server.
pub const V1_ROUTES: &[&str] = &[
    "GET /v1/capabilities",
    "GET /v1/documents",
    "POST /v1/documents/{id}/commands",
    "GET /v1/documents/{id}/file.png",
];

/// Drop-in local Adobe Photoshop API v2 routes mirrored from Photato.
pub const ADOBE_V2_ROUTES: &[&str] = &[
    "POST /v2/create-composite",
    "POST /v2/execute-actions",
    "POST /v2/edit",
    "POST /v2/remove-background",
    "POST /v2/mask",
    "POST /v2/generate-manifest",
    "POST /v2/create-artboard",
    "GET /v2/status/{jobID}",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_tables_non_empty() {
        assert_eq!(PHOTATO_REFERENCE_BUILD, 1087);
        assert!(V1_ROUTES.contains(&"GET /v1/capabilities"));
        assert!(ADOBE_V2_ROUTES.contains(&"POST /v2/remove-background"));
    }
}
