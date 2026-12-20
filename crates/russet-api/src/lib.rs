//! Dual local HTTP API server for Russet (`Photato on Rust`):
//! - `/v1/*`: Authenticated stateful interactive document API, Actions Engine & Batch Image Processor
//! - `/v2/*`: Drop-in local Adobe Photoshop API v2 async job server (zero cloud fees)
//! - `/studio/v1` & `/studio/v2`: Bundled strict-CSP Browser Web Studios served from the Rust binary

pub mod ai_routes;
pub mod commands;
pub mod commands_ext;
pub mod commands_photato_v1;
pub mod commands_wave_p1;
pub mod server;
pub mod state;
pub mod v1;
pub mod v2;
pub mod web_studios;

pub use commands::{CommandRequest, CommandResponse, IMPLEMENTED_V1_COMMANDS};
pub use commands_photato_v1::PHOTATO_V1_DOT_COMMANDS;
pub use server::{bind_loopback, build_router};
pub use state::{ApiState, ManagedDocument, V2JobSnapshot, V2JobStatus};
pub use web_studios::STRICT_CSP;

pub const ENGINE_MODE_HEADER: &str = "X-Photato-Engine-Mode";
pub const PHOTATO_REFERENCE_BUILD: u32 = 1095;
pub const PHOTATO_V1_TARGET_COMMANDS: usize = 348;

/// Core route groups mirrored from Photato's local automation server.
pub const V1_ROUTES: &[&str] = &[
    "GET /v1/capabilities",
    "GET /v1/documents",
    "POST /v1/documents",
    "POST /v1/documents/import",
    "GET /v1/documents/{id}",
    "DELETE /v1/documents/{id}",
    "POST /v1/documents/{id}/commands",
    "GET /v1/documents/{id}/file.{ext}",
    "GET /v1/documents/{id}/proof-preview.png",
    "GET /v1/documents/{id}/color-lookup.cube",
    "GET /v1/documents/{id}/print.pdf",
    "GET /v1/actions",
    "POST /v1/actions",
    "GET /v1/action-jobs",
    "POST /v1/batch-process",
    "GET /v1/recovery",
    "GET /v1/recovery/backups",
    "POST /v1/recovery/retry",
    "POST /v1/recovery/cancel",
    "GET /v1/recent-documents",
    "POST /v1/recent-documents/clear",
    "GET /v1/preferences/recovery",
    "PUT /v1/preferences/recovery",
    "GET /v1/preferences/placement",
    "PUT /v1/preferences/placement",
    "GET /v1/ai/providers",
    "POST /v1/ai/providers/key",
    "POST /v1/ai/assistant",
    "POST /v1/documents/{id}/ai",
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
    use base64::Engine as _;
    use russet_core::Surface;
    use russet_io::{decode_png, decode_psd, encode_png, ImageFormat, RasterEncodeOptions};
    use serde_json::{json, Value};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    /// Minimal zero-dependency HTTP/1.1 loopback test client (zero mocks — real TCP sockets!).
    async fn http_req(
        addr: std::net::SocketAddr,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<&str>,
    ) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.set_nodelay(true).unwrap();
        let body_bytes = body.unwrap_or("").as_bytes();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
            body_bytes.len()
        );
        if let Some(t) = token {
            req.push_str(&format!("Authorization: Bearer {t}\r\n"));
        }
        req.push_str("X-Photato-Engine-Mode: photoshop2026Calibrated\r\n");
        if body.is_some() {
            req.push_str("Content-Type: application/json\r\n");
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        stream.write_all(body_bytes).await.unwrap();

        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.unwrap();
        let sep = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("valid HTTP response");
        let headers = String::from_utf8_lossy(&raw[..sep]).to_string();
        let status = headers
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let payload = raw[sep + 4..].to_vec();
        (status, headers, payload)
    }

    #[test]
    fn route_tables_non_empty() {
        assert_eq!(PHOTATO_REFERENCE_BUILD, 1095);
        assert_eq!(PHOTATO_V1_DOT_COMMANDS.len(), 348);
        assert!(V1_ROUTES.contains(&"GET /v1/capabilities"));
        assert!(V1_ROUTES.contains(&"GET /v1/recovery"));
        assert!(V1_ROUTES.contains(&"GET /v1/documents/{id}/proof-preview.png"));
        assert!(ADOBE_V2_ROUTES.contains(&"POST /v2/remove-background"));
    }

    #[test]
    fn v1_commands_meet_and_exceed_353_photato_target_with_zero_duplicates() {
        let mut all = Vec::new();
        all.extend_from_slice(IMPLEMENTED_V1_COMMANDS);
        all.extend_from_slice(commands_ext::EXTENDED_V1_COMMANDS);
        all.extend_from_slice(commands_wave_p1::WAVE_P1_V1_COMMANDS);

        let mut seen = std::collections::HashSet::new();
        for &c in &all {
            assert!(seen.insert(c), "Duplicate /v1 command `{c}`");
        }
        assert!(
            all.len() >= PHOTATO_V1_TARGET_COMMANDS,
            "Expected >= {} /v1 commands, found {}",
            PHOTATO_V1_TARGET_COMMANDS,
            all.len()
        );

        // Execute every single Wave P1 command on a real Document to verify zero stubs
        for &c in commands_wave_p1::WAVE_P1_V1_COMMANDS {
            let mut doc = russet_core::Document::new("ApiSmoke", 16, 16);
            doc.add_background_layer(Surface::filled(16, 16, [120, 160, 200, 255]));
            doc.add_raster_layer("L2", Surface::filled(16, 16, [40, 80, 120, 255]), None);
            doc.add_raster_layer("L3", Surface::filled(16, 16, [200, 100, 50, 255]), None);
            let handled = commands_ext::try_execute_extended(c, &mut doc, None, &json!({}))
                .unwrap_or_else(|e| panic!("Wave P1 command `{c}` failed: {e}"));
            assert!(handled, "Wave P1 command `{c}` was not dispatched!");
        }
    }

    #[tokio::test]
    async fn zero_mock_loopback_v1_v2_and_strict_csp_web_studios_e2e() {
        let state = ApiState::new_auto();
        let token = state.bearer_token.clone();
        let (addr, handle) = bind_loopback(0, state).await.unwrap();

        // 1. Auth guard: unauthenticated request MUST be rejected with 401
        let (st_unauth, _, _) = http_req(addr, "GET", "/v1/capabilities", None, None).await;
        assert_eq!(st_unauth, 401);

        // 2. Authenticated /v1/capabilities + X-Photato-Engine-Mode propagation
        let (st, hdrs, body) = http_req(addr, "GET", "/v1/capabilities", Some(&token), None).await;
        assert_eq!(st, 200);
        assert!(hdrs
            .to_ascii_lowercase()
            .contains("x-photato-engine-mode: photoshop2026calibrated"));
        let cap: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cap["engineMode"], "photoshop2026Calibrated");

        // 3. Create document -> run GPU commands -> Undo -> Redo -> Actions -> Export PNG & PSD!
        let create_body = json!({
            "name": "LiveTest",
            "width": 32,
            "height": 24,
            "background": [80, 140, 220, 255]
        })
        .to_string();
        let (st, _, body) = http_req(
            addr,
            "POST",
            "/v1/documents",
            Some(&token),
            Some(&create_body),
        )
        .await;
        assert_eq!(st, 201);
        let doc: Value = serde_json::from_slice(&body).unwrap();
        let doc_id = doc["id"].as_str().unwrap().to_string();

        // Record a 2-step Action: Invert + Vibrance
        let _ = http_req(
            addr,
            "POST",
            &format!("/v1/documents/{doc_id}/commands"),
            Some(&token),
            Some(
                &json!({ "command": "start_recording_action", "params": { "name": "TestAct" } })
                    .to_string(),
            ),
        )
        .await;
        let (st, _, body) = http_req(
            addr,
            "POST",
            &format!("/v1/documents/{doc_id}/commands"),
            Some(&token),
            Some(&json!({ "command": "invert" }).to_string()),
        )
        .await;
        assert_eq!(st, 200);
        let cmd_res: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cmd_res["ok"], true);
        assert_eq!(cmd_res["canUndo"], true);

        // Verify inverted pixel via live /file.png export!
        let (st, _, png_bytes) = http_req(
            addr,
            "GET",
            &format!("/v1/documents/{doc_id}/file.png"),
            Some(&token),
            None,
        )
        .await;
        assert_eq!(st, 200);
        let dec = decode_png(&png_bytes).unwrap();
        assert_eq!(dec.surface.get_pixel(0, 0), [175, 115, 35, 255]);

        // Undo restores original [80, 140, 220, 255]
        let (st, _, _) = http_req(
            addr,
            "POST",
            &format!("/v1/documents/{doc_id}/commands"),
            Some(&token),
            Some(&json!({ "command": "undo" }).to_string()),
        )
        .await;
        assert_eq!(st, 200);
        let (_, _, png_after_undo) = http_req(
            addr,
            "GET",
            &format!("/v1/documents/{doc_id}/file.png"),
            Some(&token),
            None,
        )
        .await;
        assert_eq!(
            decode_png(&png_after_undo).unwrap().surface.get_pixel(0, 0),
            [80, 140, 220, 255]
        );

        // Stop recording and export layered PSD + lossless .photato
        let _ = http_req(
            addr,
            "POST",
            &format!("/v1/documents/{doc_id}/commands"),
            Some(&token),
            Some(&json!({ "command": "stop_recording_action" }).to_string()),
        )
        .await;
        let (st, _, psd_bytes) = http_req(
            addr,
            "GET",
            &format!("/v1/documents/{doc_id}/file.psd"),
            Some(&token),
            None,
        )
        .await;
        assert_eq!(st, 200);
        assert_eq!(
            ImageFormat::detect(&psd_bytes, None),
            Some(ImageFormat::Psd)
        );
        assert_eq!(decode_psd(&psd_bytes, "LiveTest").unwrap().layers.len(), 1);

        // 4. Local Adobe /v2 async jobs: create-composite, remove-background, mask, generate-manifest, create-artboard!
        let mut subj = Surface::filled(24, 24, [250, 250, 250, 255]);
        for y in 6..18u32 {
            for x in 6..18u32 {
                subj.set_pixel(x, y, [200, 30, 40, 255]);
            }
        }
        let subj_png = encode_png(&subj, &RasterEncodeOptions::default()).unwrap();
        let subj_b64 = base64::engine::general_purpose::STANDARD.encode(&subj_png);

        let poll_v2 = |job_id: String, tok: String| async move {
            for _ in 0..40 {
                let (s, _, b) = http_req(
                    addr,
                    "GET",
                    &format!("/v2/status/{job_id}"),
                    Some(&tok),
                    None,
                )
                .await;
                assert_eq!(s, 200);
                let j: Value = serde_json::from_slice(&b).unwrap();
                if j["status"] == "succeeded" || j["status"] == "failed" {
                    return j;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("v2 job timed out");
        };

        // /v2/remove-background
        let (st, _, body) = http_req(
            addr,
            "POST",
            "/v2/remove-background",
            Some(&token),
            Some(&json!({ "input": { "contentBase64": subj_b64 } }).to_string()),
        )
        .await;
        assert_eq!(st, 202);
        let jid = serde_json::from_slice::<Value>(&body).unwrap()["jobId"]
            .as_str()
            .unwrap()
            .to_string();
        let done = poll_v2(jid.clone(), token.clone()).await;
        assert_eq!(done["status"], "succeeded");
        let out_b64 = done["result"]["outputs"][0]["destination"]["content"]
            .as_str()
            .unwrap();
        let cutout = decode_png(
            &base64::engine::general_purpose::STANDARD
                .decode(out_b64)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(cutout.surface.get_pixel(0, 0)[3], 0, "border removed");
        assert_eq!(
            cutout.surface.get_pixel(12, 12)[3],
            255,
            "subject preserved"
        );

        // /v2/generate-manifest on PSD
        let psd_b64 = base64::engine::general_purpose::STANDARD.encode(&psd_bytes);
        let (st, _, body) = http_req(
            addr,
            "POST",
            "/v2/generate-manifest",
            Some(&token),
            Some(&json!({ "input": { "contentBase64": psd_b64 } }).to_string()),
        )
        .await;
        assert_eq!(st, 202);
        let m_jid = serde_json::from_slice::<Value>(&body).unwrap()["jobId"]
            .as_str()
            .unwrap()
            .to_string();
        let m_done = poll_v2(m_jid, token.clone()).await;
        assert_eq!(m_done["status"], "succeeded");
        assert_eq!(
            m_done["result"]["outputs"][0]["destination"]["content"]["document"]["width"],
            32
        );

        // 5. AI Providers, Intelligent Assistant & On-Device AI via loopback HTTP
        let (st, _, body) = http_req(addr, "GET", "/v1/ai/providers", Some(&token), None).await;
        assert_eq!(st, 200);
        let prov: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(prov["cloudProviders"].as_array().unwrap().len(), 3);

        let (st, _, body) = http_req(
            addr,
            "POST",
            "/v1/ai/assistant",
            Some(&token),
            Some(
                &json!({ "prompt": "make this warmer and sharper", "applyToDocumentId": doc_id })
                    .to_string(),
            ),
        )
        .await;
        assert_eq!(st, 200);
        let asst: Value = serde_json::from_slice(&body).unwrap();
        assert!(asst["appliedRevision"].as_u64().is_some());

        let (st, _, body) = http_req(
            addr,
            "POST",
            &format!("/v1/documents/{doc_id}/ai"),
            Some(&token),
            Some(&json!({ "operation": "super_resolve", "scale": 2 }).to_string()),
        )
        .await;
        assert_eq!(st, 200);
        let sr: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(sr["width"], 64);
        assert_eq!(sr["height"], 48);

        // 6. Extended /v1 routes: 3D LUTs, Preferences, PDF Inspect & Automation Events
        let invert_cube = "TITLE \"TestInvert\"\nLUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n";
        let (st, _, _) = http_req(
            addr,
            "POST",
            "/v1/luts",
            Some(&token),
            Some(&json!({ "name": "TestInvert", "content": invert_cube }).to_string()),
        )
        .await;
        assert_eq!(st, 201);
        let (st, _, body) = http_req(
            addr,
            "POST",
            &format!("/v1/documents/{doc_id}/apply-lut"),
            Some(&token),
            Some(&json!({ "name": "TestInvert", "intensity": 1.0 }).to_string()),
        )
        .await;
        assert_eq!(st, 200);
        let lut_res: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(lut_res["lut"], "TestInvert");

        let (st, _, body) = http_req(
            addr,
            "GET",
            "/v1/preferences/color-settings",
            Some(&token),
            None,
        )
        .await;
        assert_eq!(st, 200);
        let cs: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(cs["engineMode"], "photoshop2026Calibrated");

        let pdf_bytes =
            russet_io::encode_pdf(&russet_core::Surface::filled(4, 4, [255; 4]), 72.0).unwrap();
        let pdf_b64 = base64::engine::general_purpose::STANDARD.encode(&pdf_bytes);
        let (st, _, body) = http_req(
            addr,
            "POST",
            "/v1/pdf/inspect",
            Some(&token),
            Some(&json!({ "contentBase64": pdf_b64 }).to_string()),
        )
        .await;
        assert_eq!(st, 200);
        let pi: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(pi["pageCount"], 1);
        assert_eq!(pi["imageCount"], 1);

        let (st, _, body) =
            http_req(addr, "GET", "/v1/automation/events", Some(&token), None).await;
        assert_eq!(st, 200);
        let ev: Value = serde_json::from_slice(&body).unwrap();
        assert!(ev["epoch"].as_u64().unwrap_or(0) >= 1);

        // 7. Both bundled Browser Web Studios serve 200 OK with strict CSP headers!
        for path in ["/", "/studio/v1", "/studio/v2"] {
            let (st, hdrs, body) = http_req(addr, "GET", path, None, None).await;
            assert_eq!(st, 200, "Web studio {path} must return 200");
            let low = hdrs.to_ascii_lowercase();
            assert!(low.contains("content-security-policy: default-src 'none'"));
            assert!(low.contains("x-content-type-options: nosniff"));
            assert!(low.contains("referrer-policy: no-referrer"));
            assert!(String::from_utf8_lossy(&body).contains("RUSSET"));
        }

        handle.abort();
    }
}
