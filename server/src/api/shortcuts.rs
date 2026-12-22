use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use serde::Serialize;
use ts_rs::TS;

use crate::auth::ActiveResident;
use crate::domain::audit::{record_audit_event, AuditInput};
use crate::domain::events::GateyEvent;
use crate::domain::shortcuts::{
    claim_shortcut_open, create_shortcut_connection, get_shortcut_connection, mark_token_used,
    revoke_shortcut_connection, ShortcutClaim, ShortcutConnectionView,
};
use crate::error::AppError;
use crate::AppState;

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct ShortcutStatusResponse {
    pub connection: Option<ShortcutConnectionView>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct ShortcutCreatedResponse {
    pub token: String,
    pub open_url: String,
    pub connection: ShortcutConnectionView,
}

pub async fn get_shortcut(
    State(state): State<Arc<AppState>>,
    resident: ActiveResident,
) -> Result<Json<ShortcutStatusResponse>, AppError> {
    let connection = get_shortcut_connection(&state.db, &resident.user.id)?;
    Ok(Json(ShortcutStatusResponse { connection }))
}

pub async fn create_shortcut(
    State(state): State<Arc<AppState>>,
    resident: ActiveResident,
) -> Result<impl IntoResponse, AppError> {
    let (token, open_url, connection) =
        create_shortcut_connection(&state.db, &state.config, &resident.user.id)?;
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &resident.user.id,
            actor_name: &resident.user.name,
            household_id: Some(&resident.household_id),
            household_name: Some(&resident.household_name),
            action: "shortcut.created",
            outcome: "succeeded",
            details: BTreeMap::new(),
        },
    );
    Ok((
        StatusCode::CREATED,
        [("cache-control", "private, no-store"), ("referrer-policy", "no-referrer")],
        Json(ShortcutCreatedResponse {
            token,
            open_url,
            connection,
        }),
    ))
}

pub async fn delete_shortcut(
    State(state): State<Arc<AppState>>,
    resident: ActiveResident,
) -> Result<impl IntoResponse, AppError> {
    revoke_shortcut_connection(&state.db, &resident.user.id)?;
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &resident.user.id,
            actor_name: &resident.user.name,
            household_id: Some(&resident.household_id),
            household_name: Some(&resident.household_name),
            action: "shortcut.revoked",
            outcome: "succeeded",
            details: BTreeMap::new(),
        },
    );
    Ok((
        StatusCode::OK,
        [("cache-control", "private, no-store")],
        Json(serde_json::json!({ "ok": true })),
    ))
}

pub async fn open_via_shortcut(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, tok)| tok.trim())
        .unwrap_or("");

    let claim = match claim_shortcut_open(&state.db, token) {
        Ok(c) => c,
        Err(_) => ShortcutClaim::Unauthorized,
    };

    match claim {
        ShortcutClaim::Unauthorized => (
            StatusCode::UNAUTHORIZED,
            [("cache-control", "private, no-store"), ("referrer-policy", "no-referrer")],
            Json(serde_json::json!({
                "message": "Gatey access is disconnected. Create a new key in Gatey and paste it into your shortcut."
            })),
        )
            .into_response(),
        ShortcutClaim::Cooldown => (
            StatusCode::TOO_MANY_REQUESTS,
            [
                ("cache-control", "private, no-store"),
                ("referrer-policy", "no-referrer"),
                ("retry-after", "30"),
            ],
            Json(serde_json::json!({
                "message": "An opening was requested recently. Wait 30 seconds before trying again."
            })),
        )
            .into_response(),
        ShortcutClaim::Claimed {
            token_id,
            user_id,
            actor_name,
            household_id,
            household_name,
        } => {
            let unifi_actor_id = state
                .db
                .with(|conn| {
                    conn.query_row(
                        "SELECT unifi_user_id FROM users WHERE id = ?1",
                        [&user_id],
                        |r| r.get::<_, Option<String>>(0),
                    )
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| user_id.clone());

            let mut details = BTreeMap::new();
            details.insert("source".to_string(), Some("shortcut".to_string()));

            match state
                .unifi
                .unlock_gate(&unifi_actor_id, &actor_name, "gatey", BTreeMap::new())
                .await
            {
                Ok(status) => {
                    mark_token_used(&state.db, &token_id);
                    record_audit_event(
                        &state.db,
                        AuditInput {
                            actor_user_id: &user_id,
                            actor_name: &actor_name,
                            household_id: Some(&household_id),
                            household_name: Some(&household_name),
                            action: "gate.open",
                            outcome: "succeeded",
                            details,
                        },
                    );
                    state
                        .events
                        .publish(GateyEvent::GateStatus { status });
                    (
                        StatusCode::OK,
                        [("cache-control", "private, no-store"), ("referrer-policy", "no-referrer")],
                        Json(serde_json::json!({ "ok": true, "message": "Gate opening requested." })),
                    )
                        .into_response()
                }
                Err(_) => {
                    record_audit_event(
                        &state.db,
                        AuditInput {
                            actor_user_id: &user_id,
                            actor_name: &actor_name,
                            household_id: Some(&household_id),
                            household_name: Some(&household_name),
                            action: "gate.open",
                            outcome: "failed",
                            details,
                        },
                    );
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        [("cache-control", "private, no-store"), ("referrer-policy", "no-referrer")],
                        Json(serde_json::json!({
                            "message": "Gate opening could not be confirmed. Check the gate in Gatey before trying again."
                        })),
                    )
                        .into_response()
                }
            }
        }
    }
}
