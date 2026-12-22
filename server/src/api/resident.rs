use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use axum::Json;
use chrono::{DateTime, Utc};
use futures_core::Stream;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::auth::{ActiveResident, GateCaller};
use crate::domain::access_history::list_gate_code_usage_summaries;
use crate::domain::audit::{record_audit_event, AuditInput};
use crate::domain::events::GateyEvent;
use crate::domain::gate_codes::{
    change_gate_code, create_gate_code, find_gate_code, list_gate_codes, parse_pin,
    retire_gate_code, CodeSchedule, CreateGateCodeInput, GateCode, GateCodeKind,
};
use crate::domain::party_mode::{
    end_party_mode, get_party_mode, schedule_party_mode, PartyModeView, SchedulePartyInput,
};
use crate::error::AppError;
use crate::unifi::doors::GateStatus;
use crate::AppState;

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct GateCodeWithUsage {
    #[serde(flatten)]
    pub code: GateCode,
    pub use_count: u32,
    #[ts(type = "number")]
    pub usage_window_days: i64,
    pub weekly_uses: Vec<u32>,
    pub last_used_at: Option<String>,
    pub last_use_known: bool,
    pub usage_coverage_starts_at: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct GateCodesResponse {
    pub codes: Vec<GateCodeWithUsage>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct CreateGateCodeRequest {
    pub label: String,
    #[serde(default)]
    pub kind: Option<GateCodeKind>,
    pub pin: Option<String>,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    #[serde(default)]
    pub schedule: Option<CodeSchedule>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct UpdateGateCodeRequest {
    pub label: Option<String>,
    pub pin: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct PartyModeResponse {
    pub party: Option<PartyModeView>,
    pub can_end: bool,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct SchedulePartyRequest {
    pub starts_at: String,
    pub ends_at: String,
}

// --- Gate status & unlock (supports browser session, future iOS app, and Home Assistant tokens) ---

pub async fn get_gate(
    State(state): State<Arc<AppState>>,
    caller: GateCaller,
) -> Result<Json<GateStatus>, AppError> {
    if !caller.has_scope("gate:read") && !caller.has_scope("gate:open") {
        return Err(AppError::Forbidden("Token lacks gate:read scope.".into()));
    }
    state
        .unifi
        .get_gate_status(false)
        .await
        .map(Json)
        .map_err(|_| AppError::ServiceUnavailable("Gate status is unavailable.".to_string()))
}

pub async fn open_gate(
    State(state): State<Arc<AppState>>,
    caller: GateCaller,
) -> Result<Json<GateStatus>, AppError> {
    if !caller.has_scope("gate:open") {
        return Err(AppError::Forbidden("Token lacks gate:open scope.".into()));
    }

    // Use linked UniFi person ID when available so UniFi attributes the remote unlock cleanly.
    let unifi_actor_id = state
        .db
        .with(|conn| {
            conn.query_row(
                "SELECT unifi_user_id FROM users WHERE id = ?1",
                [&caller.actor_id],
                |r| r.get::<_, Option<String>>(0),
            )
        })
        .ok()
        .flatten()
        .unwrap_or_else(|| caller.actor_id.clone());

    match state
        .unifi
        .unlock_gate(&unifi_actor_id, &caller.actor_name, &caller.source, BTreeMap::new())
        .await
    {
        Ok(status) => {
            let mut details = BTreeMap::new();
            details.insert("source".to_string(), Some(caller.source.clone()));
            details.insert("position".to_string(), status.position.clone());
            details.insert("relay".to_string(), status.relay.clone());
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &caller.actor_id,
                    actor_name: &caller.actor_name,
                    household_id: caller.household_id.as_deref(),
                    household_name: caller.household_name.as_deref(),
                    action: "gate.open",
                    outcome: "succeeded",
                    details,
                },
            );
            state
                .events
                .publish(GateyEvent::GateStatus { status: status.clone() });
            Ok(Json(status))
        }
        Err(_) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &caller.actor_id,
                    actor_name: &caller.actor_name,
                    household_id: caller.household_id.as_deref(),
                    household_name: caller.household_name.as_deref(),
                    action: "gate.open",
                    outcome: "failed",
                    details: BTreeMap::new(),
                },
            );
            Err(AppError::ServiceUnavailable(
                "Gate could not be opened. Try again.".to_string(),
            ))
        }
    }
}

// --- Real-time SSE stream ---

pub async fn events_sse(
    State(state): State<Arc<AppState>>,
    caller: GateCaller,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, AppError> {
    if !caller.has_scope("gate:read") && !caller.has_scope("gate:open") {
        return Err(AppError::Forbidden("Token lacks gate:read scope.".into()));
    }

    let guard = state.events.subscribe();
    let shutdown_rx = state.shutdown_rx();
    let initial_status = state.unifi.get_gate_status(false).await.ok();
    let initial_party = get_party_mode(&state.db).ok().flatten();

    let stream = async_stream_sse(guard, shutdown_rx, initial_status, initial_party);
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(20))))
}

fn async_stream_sse(
    guard: crate::domain::events::SubscriptionGuard,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
    initial_status: Option<GateStatus>,
    initial_party: Option<PartyModeView>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let mut initial = Vec::new();
    if let Some(status) = initial_status
        && let Ok(json) = serde_json::to_string(&GateyEvent::GateStatus { status })
    {
        initial.push(Ok(Event::default().data(json)));
    }
    if let Ok(json) = serde_json::to_string(&GateyEvent::PartyMode {
        party: initial_party,
    }) {
        initial.push(Ok(Event::default().data(json)));
    }

    // Hold `guard` in a tiny channel task so SubscriptionGuard drops cleanly on disconnect
    // and exits immediately on SIGTERM/SIGINT so restarts don't block on open SSE tabs.
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Event, Infallible>>(32);
    tokio::spawn(async move {
        let mut g = guard;
        for item in initial {
            if tx.send(item).await.is_err() {
                return;
            }
        }
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => break,
                res = g.rx.recv() => match res {
                    Ok(ev) => {
                        if let Ok(json) = serde_json::to_string(&ev)
                            && tx.send(Ok(Event::default().data(json))).await.is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });

    tokio_stream::wrappers::ReceiverStream::new(rx)
}

// --- Gate codes ---

pub async fn list_codes(
    State(state): State<Arc<AppState>>,
    resident: ActiveResident,
) -> Result<Json<GateCodesResponse>, AppError> {
    let codes = list_gate_codes(&state.db, &resident.household_id)?;
    let usage = list_gate_code_usage_summaries(&state.db, &resident.household_id)?;
    let combined = codes
        .into_iter()
        .map(|code| {
            let sum = usage.get(&code.id);
            GateCodeWithUsage {
                use_count: sum.map(|s| s.use_count).unwrap_or(0),
                usage_window_days: sum.map(|s| s.usage_window_days).unwrap_or(90),
                weekly_uses: sum.map(|s| s.weekly_uses.clone()).unwrap_or_default(),
                last_used_at: sum.and_then(|s| s.last_used_at.clone()),
                last_use_known: sum.is_some_and(|s| s.known),
                usage_coverage_starts_at: sum.and_then(|s| s.coverage_starts_at.clone()),
                code,
            }
        })
        .collect();
    Ok(Json(GateCodesResponse { codes: combined }))
}

pub async fn create_code(
    State(state): State<Arc<AppState>>,
    resident: ActiveResident,
    Json(body): Json<CreateGateCodeRequest>,
) -> Result<impl IntoResponse, AppError> {
    let label: String = body.label.trim().chars().take(80).collect();
    if label.is_empty() {
        return Err(AppError::BadRequest(
            "Enter a name for this code.".to_string(),
        ));
    }
    let kind = body.kind.unwrap_or_else(|| {
        if body.ends_at.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            GateCodeKind::Temporary
        } else {
            GateCodeKind::Ongoing
        }
    });
    let pin = parse_pin(body.pin.as_deref())?;
    if pin.is_none() && kind == GateCodeKind::Home {
        return Err(AppError::BadRequest(
            "Choose a 4 to 6 digit gate code.".to_string(),
        ));
    }
    let starts_at = match body.starts_at.as_deref() {
        Some(s) => DateTime::parse_from_rfc3339(s)
            .map(|d| d.with_timezone(&Utc))
            .map_err(|_| AppError::BadRequest("Choose a valid start time.".to_string()))?,
        None => Utc::now(),
    };
    let ends_at = if kind == GateCodeKind::Temporary {
        let s = body
            .ends_at
            .as_deref()
            .ok_or_else(|| AppError::BadRequest("Choose a valid end time.".to_string()))?;
        Some(
            DateTime::parse_from_rfc3339(s)
                .map(|d| d.with_timezone(&Utc))
                .map_err(|_| AppError::BadRequest("Choose a valid end time.".to_string()))?,
        )
    } else {
        None
    };

    match create_gate_code(
        &state,
        CreateGateCodeInput {
            household_id: &resident.household_id,
            household_name: &resident.household_name,
            label: &label,
            kind,
            pin,
            starts_at,
            ends_at,
            schedule: body.schedule,
        },
    )
    .await
    {
        Ok(code) => {
            let mut details = BTreeMap::new();
            details.insert("label".to_string(), Some(code.label.clone()));
            details.insert("kind".to_string(), Some(code.kind.as_str().to_string()));
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &resident.user.id,
                    actor_name: &resident.user.name,
                    household_id: Some(&resident.household_id),
                    household_name: Some(&resident.household_name),
                    action: "gate-code.created",
                    outcome: "succeeded",
                    details,
                },
            );
            Ok((StatusCode::CREATED, Json(serde_json::json!({ "code": code }))))
        }
        Err(AppError::PinUnavailable(msg)) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &resident.user.id,
                    actor_name: &resident.user.name,
                    household_id: Some(&resident.household_id),
                    household_name: Some(&resident.household_name),
                    action: "gate-code.pin-unavailable",
                    outcome: "failed",
                    details: BTreeMap::new(),
                },
            );
            Err(AppError::PinUnavailable(msg))
        }
        Err(err @ (AppError::BadRequest(_) | AppError::Conflict(_) | AppError::NotFound(_))) => {
            Err(err)
        }
        Err(err) => {
            tracing::error!(error = %err, "Could not create gate code");
            Err(AppError::FailedDependency(
                "Could not create this gate code.".to_string(),
            ))
        }
    }
}

pub async fn update_code(
    State(state): State<Arc<AppState>>,
    resident: ActiveResident,
    Path(id): Path<String>,
    Json(body): Json<UpdateGateCodeRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let code = find_gate_code(&state.db, &resident.household_id, &id)?
        .filter(|c| c.disabled_at.is_none())
        .ok_or_else(|| AppError::NotFound("Gate code not found.".to_string()))?;

    let label = match body.label.as_deref() {
        Some(raw) => {
            let trimmed: String = raw.trim().chars().take(80).collect();
            if trimmed.is_empty() {
                return Err(AppError::BadRequest(
                    "Enter a name for this code.".to_string(),
                ));
            }
            Some(trimmed)
        }
        None => None,
    };
    let pin = match body.pin.as_deref() {
        Some(raw) => Some(
            parse_pin(Some(raw))?
                .ok_or_else(|| AppError::BadRequest("Use a 4 to 6 digit gate code.".to_string()))?,
        ),
        None => None,
    };

    match change_gate_code(
        &state,
        &resident.household_id,
        &code,
        label.as_deref(),
        pin.as_deref(),
    )
    .await
    {
        Ok(updated) => {
            let mut details = BTreeMap::new();
            details.insert("label".to_string(), Some(updated.label.clone()));
            details.insert("kind".to_string(), Some(updated.kind.as_str().to_string()));
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &resident.user.id,
                    actor_name: &resident.user.name,
                    household_id: Some(&resident.household_id),
                    household_name: Some(&resident.household_name),
                    action: "gate-code.updated",
                    outcome: "succeeded",
                    details,
                },
            );
            Ok(Json(serde_json::json!({ "code": updated })))
        }
        Err(AppError::PinUnavailable(msg)) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &resident.user.id,
                    actor_name: &resident.user.name,
                    household_id: Some(&resident.household_id),
                    household_name: Some(&resident.household_name),
                    action: "gate-code.pin-unavailable",
                    outcome: "failed",
                    details: BTreeMap::new(),
                },
            );
            Err(AppError::PinUnavailable(msg))
        }
        Err(err @ (AppError::BadRequest(_) | AppError::Conflict(_) | AppError::NotFound(_))) => {
            Err(err)
        }
        Err(err) => {
            tracing::error!(error = %err, "Could not update gate code");
            Err(AppError::FailedDependency(
                "Could not update this gate code.".to_string(),
            ))
        }
    }
}

pub async fn delete_code(
    State(state): State<Arc<AppState>>,
    resident: ActiveResident,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    let code = find_gate_code(&state.db, &resident.household_id, &id)?
        .filter(|c| c.disabled_at.is_none())
        .ok_or_else(|| AppError::NotFound("Gate code not found.".to_string()))?;

    retire_gate_code(&state, &resident.household_id, &code)
        .await
        .map_err(|err| {
            tracing::error!(error = %err, "Could not disable gate code");
            AppError::FailedDependency("Could not disable this gate code.".to_string())
        })?;

    let mut details = BTreeMap::new();
    details.insert("label".to_string(), Some(code.label));
    details.insert("kind".to_string(), Some(code.kind.as_str().to_string()));
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &resident.user.id,
            actor_name: &resident.user.name,
            household_id: Some(&resident.household_id),
            household_name: Some(&resident.household_name),
            action: "gate-code.disabled",
            outcome: "succeeded",
            details,
        },
    );
    Ok(Json(serde_json::json!({ "ok": true })))
}

// --- Party mode ---

pub async fn get_party(
    State(state): State<Arc<AppState>>,
    caller: GateCaller,
) -> Result<Json<PartyModeResponse>, AppError> {
    if !caller.has_scope("gate:read") && !caller.has_scope("party:manage") {
        return Err(AppError::Forbidden("Token lacks gate:read scope.".into()));
    }
    let party = get_party_mode(&state.db)?;
    let can_end = party.as_ref().is_some_and(|p| {
        caller.is_admin || caller.household_id.as_deref() == Some(p.household_id.as_str())
    });
    Ok(Json(PartyModeResponse { party, can_end }))
}

pub async fn create_party(
    State(state): State<Arc<AppState>>,
    resident: ActiveResident,
    Json(body): Json<SchedulePartyRequest>,
) -> Result<Json<PartyModeResponse>, AppError> {
    let starts_at = DateTime::parse_from_rfc3339(&body.starts_at)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|_| AppError::BadRequest("Choose a valid start and end time.".to_string()))?;
    let ends_at = DateTime::parse_from_rfc3339(&body.ends_at)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|_| AppError::BadRequest("Choose a valid start and end time.".to_string()))?;

    let res = schedule_party_mode(
        &state,
        SchedulePartyInput {
            starts_at,
            ends_at,
            household_id: &resident.household_id,
            household_name: &resident.household_name,
            actor_user_id: &resident.user.id,
            actor_name: &resident.user.name,
        },
    )
    .await;

    let mut details = BTreeMap::new();
    details.insert("startsAt".to_string(), Some(body.starts_at));
    details.insert("endsAt".to_string(), Some(body.ends_at));

    match res {
        Ok(party) => {
            let action = if party.state == crate::domain::party_mode::PartyModePhase::Scheduled {
                "party.scheduled"
            } else {
                "party.enabled"
            };
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &resident.user.id,
                    actor_name: &resident.user.name,
                    household_id: Some(&resident.household_id),
                    household_name: Some(&resident.household_name),
                    action,
                    outcome: "succeeded",
                    details,
                },
            );
            Ok(Json(PartyModeResponse {
                party: Some(party),
                can_end: true,
            }))
        }
        Err(err) => {
            let action = if starts_at > Utc::now() {
                "party.scheduled"
            } else {
                "party.enabled"
            };
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &resident.user.id,
                    actor_name: &resident.user.name,
                    household_id: Some(&resident.household_id),
                    household_name: Some(&resident.household_name),
                    action,
                    outcome: "failed",
                    details,
                },
            );
            Err(err)
        }
    }
}

pub async fn cancel_party(
    State(state): State<Arc<AppState>>,
    resident: ActiveResident,
) -> Result<Json<PartyModeResponse>, AppError> {
    match end_party_mode(&state, Some(&resident.household_id), resident.user.is_admin()).await {
        Ok(party) => {
            let action = if party.state == crate::domain::party_mode::PartyModePhase::Scheduled {
                "party.cancelled"
            } else {
                "party.ended"
            };
            let mut details = BTreeMap::new();
            details.insert("startsAt".to_string(), Some(party.starts_at));
            details.insert("endsAt".to_string(), Some(party.ends_at));
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &resident.user.id,
                    actor_name: &resident.user.name,
                    household_id: Some(&resident.household_id),
                    household_name: Some(&resident.household_name),
                    action,
                    outcome: "succeeded",
                    details,
                },
            );
            Ok(Json(PartyModeResponse {
                party: None,
                can_end: false,
            }))
        }
        Err(err) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &resident.user.id,
                    actor_name: &resident.user.name,
                    household_id: Some(&resident.household_id),
                    household_name: Some(&resident.household_name),
                    action: "party.ended",
                    outcome: "failed",
                    details: BTreeMap::new(),
                },
            );
            Err(err)
        }
    }
}

// --- Camera snapshots & live MJPEG stream ---

pub async fn camera_snapshot(
    State(state): State<Arc<AppState>>,
    caller: GateCaller,
    Path(camera): Path<String>,
) -> Result<impl IntoResponse, AppError> {
    if !caller.has_scope("gate:read") && !caller.has_scope("cameras:read") {
        return Err(AppError::Forbidden("Token lacks cameras:read scope.".into()));
    }
    let frame = state.cameras.get_snapshot(&camera).await?;
    let captured_at = frame
        .captured_at
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    Ok((
        StatusCode::OK,
        [
            ("content-type", "image/jpeg".to_string()),
            ("cache-control", "private, no-store, max-age=0".to_string()),
            ("x-gatey-captured-at", captured_at),
        ],
        frame.bytes.as_ref().clone(),
    ))
}

fn format_mjpeg_part(jpeg: &[u8]) -> Vec<u8> {
    let header = format!(
        "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
        jpeg.len()
    );
    let mut out = Vec::with_capacity(header.len() + jpeg.len() + 2);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(jpeg);
    out.extend_from_slice(b"\r\n");
    out
}

pub async fn camera_stream(
    State(state): State<Arc<AppState>>,
    caller: GateCaller,
    Path(camera): Path<String>,
) -> Result<impl IntoResponse, AppError> {
    if !caller.has_scope("gate:read") && !caller.has_scope("cameras:read") {
        return Err(AppError::Forbidden("Token lacks cameras:read scope.".into()));
    }

    let mut sub = state.cameras.subscribe_live(&camera).await?;
    let mut shutdown_rx = state.shutdown_rx();
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, Infallible>>(4);

    tokio::spawn(async move {
        // Emit the hot cached frame immediately (<1ms) so the image slams into place!
        let initial = sub.rx.borrow_and_update().clone();
        if let Some(frame) = initial
            && tx.send(Ok(format_mjpeg_part(&frame.bytes))).await.is_err()
        {
            return;
        }

        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => break,
                res = sub.rx.changed() => match res {
                    Ok(()) => {
                        let Some(frame) = sub.rx.borrow_and_update().clone() else {
                            continue;
                        };
                        // Drop frame if client is slow rather than piling up latency.
                        match tx.try_send(Ok(format_mjpeg_part(&frame.bytes))) {
                            Ok(()) => {}
                            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {}
                            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => break,
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    });

    let body = axum::body::Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx));
    Ok((
        StatusCode::OK,
        [
            ("content-type", "multipart/x-mixed-replace; boundary=frame"),
            ("cache-control", "private, no-store, no-cache, max-age=0"),
            ("x-accel-buffering", "no"),
        ],
        body,
    ))
}
