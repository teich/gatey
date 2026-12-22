pub mod admin;
pub mod auth;
pub mod resident;
pub mod shortcuts;
pub mod twilio;

use std::sync::Arc;

use axum::http::{HeaderValue, StatusCode};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::assets::serve_spa;
use crate::AppState;

async fn healthz() -> (StatusCode, Json<serde_json::Value>) {
    (StatusCode::OK, Json(serde_json::json!({ "ok": true })))
}

async fn manifest(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
) -> impl axum::response::IntoResponse {
    let body = serde_json::json!({
        "name": state.config.site_name,
        "short_name": "Gatey",
        "description": format!("Open {} and manage household access.", state.config.site_name),
        "start_url": "/",
        "display": "standalone",
        "background_color": "#f4f4f8",
        "theme_color": "#f4f4f8",
        "icons": [
            { "src": "/gatey-icon-192.png", "sizes": "192x192", "type": "image/png" },
            { "src": "/gatey-icon-512.png", "sizes": "512x512", "type": "image/png" }
        ]
    });
    (
        StatusCode::OK,
        [("content-type", "application/manifest+json; charset=utf-8")],
        Json(body),
    )
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let csp = if state.config.secure_cookies {
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'; upgrade-insecure-requests"
    } else {
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"
    };

    Router::new()
        .route("/healthz", get(healthz))
        .route("/manifest.webmanifest", get(manifest))
        // Auth & config
        .route("/api/config", get(auth::public_config))
        .route("/api/auth/me", get(auth::me))
        .route("/api/auth/sign-in", post(auth::sign_in))
        .route("/api/auth/sign-out", post(auth::sign_out))
        .route("/api/auth/change-password", post(auth::change_password))
        // Resident + Bearer API (iOS app / Home Assistant)
        .route("/api/gate", get(resident::get_gate).post(resident::open_gate))
        .route("/api/events", get(resident::events_sse))
        .route("/api/gate-codes", get(resident::list_codes).post(resident::create_code))
        .route(
            "/api/gate-codes/{id}",
            patch(resident::update_code).delete(resident::delete_code),
        )
        .route(
            "/api/party-mode",
            get(resident::get_party)
                .post(resident::create_party)
                .delete(resident::cancel_party),
        )
        .route("/api/cameras/{camera}/snapshot", get(resident::camera_snapshot))
        .route("/api/cameras/{camera}/stream", get(resident::camera_stream))
        // Apple Shortcuts
        .route(
            "/api/shortcuts",
            get(shortcuts::get_shortcut)
                .post(shortcuts::create_shortcut)
                .delete(shortcuts::delete_shortcut),
        )
        .route("/api/shortcuts/open", post(shortcuts::open_via_shortcut))
        // Twilio webhooks
        .route("/twilio/voice", post(twilio::voice))
        .route("/twilio/voice/confirm", post(twilio::voice_confirm))
        // Admin API
        .route("/api/admin/overview", get(admin::overview))
        .route(
            "/api/admin/households",
            get(admin::get_households).post(admin::post_household),
        )
        .route(
            "/api/admin/households/{id}",
            patch(admin::patch_household).delete(admin::remove_household),
        )
        .route(
            "/api/admin/households/{id}/gate-code",
            post(admin::create_household_gate_code)
                .patch(admin::update_household_gate_code)
                .delete(admin::delete_household_gate_code),
        )
        .route(
            "/api/admin/people",
            get(admin::list_people).post(admin::create_person),
        )
        .route("/api/admin/policies", get(admin::list_policies))
        .route("/api/admin/people/{id}/access", put(admin::configure_person_access))
        .route("/api/admin/people/{id}/assignment", post(admin::assign_person))
        .route("/api/admin/people/{id}/profile", patch(admin::update_person_profile))
        .route("/api/admin/people/{id}/replace-pin", post(admin::replace_person_pin))
        .route("/api/admin/people/{id}/reset-password", post(admin::reset_person_password))
        .route(
            "/api/admin/people/{id}/service-account",
            put(admin::mark_as_service_account).delete(admin::unmark_service_account),
        )
        .route("/api/admin/visitors", get(admin::list_visitors))
        .route("/api/admin/visitors/{id}/assignment", put(admin::assign_visitor))
        .route("/api/admin/visitors/{id}/migrate", post(admin::migrate_visitor))
        .route("/api/admin/access", get(admin::get_access_history))
        .route("/api/admin/access/sync", post(admin::trigger_access_sync))
        .route("/api/admin/inventory/refresh", post(admin::trigger_inventory_refresh))
        .route("/api/admin/calls", get(admin::get_calls))
        .route("/api/admin/activity", get(admin::get_activity))
        .route(
            "/api/admin/tokens",
            get(admin::get_tokens).post(admin::post_token),
        )
        .route("/api/admin/tokens/{id}", delete(admin::delete_token))
        // Embedded SPA fallback
        .fallback(serve_spa)
        .layer(RequestBodyLimitLayer::new(1024 * 1024))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_str(csp).expect("valid CSP"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            axum::http::header::REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .with_state(state)
}
