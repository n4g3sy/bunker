use axum::Json;
use axum::routing::get;
use serde_json::{Value, json};

use super::Routes;

pub(super) fn routes() -> Routes {
    Routes::new().route("/system/info", get(info)).route("/auth/device/capability", get(device_capability))
}

async fn info() -> Json<Value> {
    Json(json!({
        "api_major": 2,
        "server_version": "mock-silo",
        "contract_digest": "sha256:mock",
        "links": {
            "capabilities": "/api/v2/capabilities",
            "identity": "/api/v2/system/identity",
            "openapi": "/api/v2/openapi.json",
        },
    }))
}

async fn device_capability() -> Json<Value> {
    Json(json!({
        "state": "available",
        "allowed": true,
        "revision": "1",
        "protocol_versions": [1],
        "cancel": true,
        "opened_signal": true,
        "preapprove": false,
        "session_binding": false,
        "jellyfin_quick_connect": false,
        "remote_playback_handoff": false,
    }))
}
