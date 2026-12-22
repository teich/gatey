use std::sync::Arc;

use axum::extract::State;
use axum::http::header::{SET_COOKIE, USER_AGENT};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::auth::password::{hash_password, verify_password, VerifyOutcome};
use crate::auth::session::{
    build_session_cookie, clear_session_cookie, create_session, delete_other_sessions,
    delete_session,
};
use crate::auth::Authenticated;
use crate::db::now_iso;
use crate::domain::people::{
    list_household_personal_codes, list_user_phone_numbers, HouseholdPermanentCode,
};
use crate::error::AppError;
use crate::AppState;

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct PublicConfigResponse {
    pub site_name: String,
    pub time_zone: String,
    pub cameras_configured: bool,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct MeUser {
    pub id: String,
    pub username: String,
    pub name: String,
    pub email: Option<String>,
    pub is_admin: bool,
    pub household_id: Option<String>,
    pub household_name: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct MeResponse {
    pub user: MeUser,
    pub site_name: String,
    pub time_zone: String,
    pub cameras_configured: bool,
    pub gate_phone_number: String,
    pub stored_permanent_codes: Vec<HouseholdPermanentCode>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct SignInRequest {
    pub identifier: String,
    pub password: String,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

pub async fn public_config(State(state): State<Arc<AppState>>) -> Json<PublicConfigResponse> {
    Json(PublicConfigResponse {
        site_name: state.config.site_name.clone(),
        time_zone: state.config.time_zone.name().to_string(),
        cameras_configured: state.config.cameras_configured(),
    })
}

pub async fn me(
    State(state): State<Arc<AppState>>,
    Authenticated(ctx): Authenticated,
) -> Result<Json<MeResponse>, AppError> {
    let can_call = list_user_phone_numbers(&state.db, &ctx.user.id)?
        .into_iter()
        .any(|p| p.enabled && (p.can_open || p.can_hold_open));
    let stored_permanent_codes = match &ctx.user.household_id {
        Some(hid) => list_household_personal_codes(&state.db, hid)?,
        None => Vec::new(),
    };
    Ok(Json(MeResponse {
        user: MeUser {
            id: ctx.user.id,
            username: ctx.user.username,
            name: ctx.user.name,
            email: ctx.user.email,
            is_admin: ctx.user.role == "admin",
            household_id: ctx.user.household_id,
            household_name: ctx.user.household_name,
        },
        site_name: state.config.site_name.clone(),
        time_zone: state.config.time_zone.name().to_string(),
        cameras_configured: state.config.cameras_configured(),
        gate_phone_number: if can_call {
            state.config.twilio_phone_number.clone()
        } else {
            String::new()
        },
        stored_permanent_codes,
    }))
}

pub async fn sign_in(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<SignInRequest>,
) -> Result<impl IntoResponse, AppError> {
    let identifier = body.identifier.trim().to_ascii_lowercase();
    if identifier.is_empty() || body.password.is_empty() {
        return Err(AppError::BadRequest(
            "Enter your username or email and password.".to_string(),
        ));
    }

    let row: Option<(String, String, Option<String>)> = state.db.with(|conn| {
        conn.query_row(
            "SELECT id, password_hash, disabled_at FROM users
             WHERE lower(username) = ?1 OR lower(email) = ?1
             LIMIT 1",
            [&identifier],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
    })?;

    let Some((user_id, stored_hash, disabled_at)) = row else {
        return Err(AppError::Unauthorized(
            "Invalid username or password.".to_string(),
        ));
    };
    if disabled_at.is_some() {
        return Err(AppError::Forbidden(
            "This account has been disabled.".to_string(),
        ));
    }

    let pw = body.password.clone();
    let stored = stored_hash.clone();
    let outcome = tokio::task::spawn_blocking(move || verify_password(&stored, &pw))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;

    match outcome {
        VerifyOutcome::Invalid => {
            return Err(AppError::Unauthorized(
                "Invalid username or password.".to_string(),
            ));
        }
        VerifyOutcome::ValidNeedsRehash => {
            // Transparently upgrade imported Better Auth scrypt hash to Argon2id.
            let pw2 = body.password.clone();
            if let Ok(Ok(new_hash)) =
                tokio::task::spawn_blocking(move || hash_password(&pw2)).await
            {
                let _ = state.db.with(|conn| {
                    conn.execute(
                        "UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3",
                        rusqlite::params![new_hash, now_iso(), user_id],
                    )
                });
            }
        }
        VerifyOutcome::Valid => {}
    }

    let ua = headers.get(USER_AGENT).and_then(|v| v.to_str().ok());
    let token = create_session(&state.db, &user_id, ua)?;
    let cookie = build_session_cookie(&token, state.config.secure_cookies);

    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(|e| AppError::Internal(e.to_string()))?,
    );
    Ok((StatusCode::OK, resp_headers, Json(serde_json::json!({ "ok": true }))))
}

pub async fn sign_out(
    State(state): State<Arc<AppState>>,
    Authenticated(ctx): Authenticated,
) -> Result<impl IntoResponse, AppError> {
    if let Some(tok) = ctx.session_token.as_deref() {
        delete_session(&state.db, tok)?;
    }
    let cookie = clear_session_cookie(state.config.secure_cookies);
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(|e| AppError::Internal(e.to_string()))?,
    );
    Ok((StatusCode::OK, resp_headers, Json(serde_json::json!({ "ok": true }))))
}

pub async fn change_password(
    State(state): State<Arc<AppState>>,
    Authenticated(ctx): Authenticated,
    Json(body): Json<ChangePasswordRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    if body.new_password.len() < 8 {
        return Err(AppError::BadRequest(
            "Your new password must be at least 8 characters.".to_string(),
        ));
    }
    let stored_hash: String = state.db.with(|conn| {
        conn.query_row(
            "SELECT password_hash FROM users WHERE id = ?1",
            [&ctx.user.id],
            |r| r.get(0),
        )
    })?;

    let cur_pw = body.current_password.clone();
    let check = tokio::task::spawn_blocking(move || verify_password(&stored_hash, &cur_pw))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    if matches!(check, VerifyOutcome::Invalid) {
        return Err(AppError::BadRequest(
            "Your current password is incorrect.".to_string(),
        ));
    }

    let new_pw = body.new_password.clone();
    let new_hash = tokio::task::spawn_blocking(move || hash_password(&new_pw))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

    state.db.with(|conn| {
        conn.execute(
            "UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![new_hash, now_iso(), ctx.user.id],
        )
    })?;
    delete_other_sessions(&state.db, &ctx.user.id, ctx.session_token.as_deref())?;

    Ok(Json(serde_json::json!({ "ok": true })))
}
