pub mod password;
pub mod session;

use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, COOKIE, ORIGIN};
use axum::http::request::Parts;
use axum::http::Method;
use rusqlite::OptionalExtension;

use crate::db::Db;
use crate::error::AppError;
use crate::AppState;

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub name: String,
    pub email: Option<String>,
    pub role: String,
    pub household_id: Option<String>,
    pub household_name: Option<String>,
    pub unifi_user_id: Option<String>,
    pub personal_pin: Option<String>,
    pub disabled_at: Option<String>,
}

impl AuthUser {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }

    pub fn is_active(&self) -> bool {
        self.disabled_at.is_none()
    }
}

#[derive(Debug, Clone)]
pub struct AuthContext {
    pub user: AuthUser,
    pub session_token: Option<String>,
    pub token_kind: Option<String>,
    pub scopes: Vec<String>,
}

impl AuthContext {
    pub fn has_scope(&self, scope: &str) -> bool {
        // Browser sessions have full user scopes; Bearer tokens check explicit scopes.
        if self.session_token.is_some() {
            return true;
        }
        self.scopes.iter().any(|s| s == "*" || s == scope)
    }
}

/// Authenticated active user (may or may not have a household).
#[derive(Debug, Clone)]
pub struct Authenticated(pub AuthContext);

/// Authenticated active resident with a household (also supports Bearer tokens with user_id).
#[derive(Debug, Clone)]
pub struct ActiveResident {
    pub user: AuthUser,
    pub household_id: String,
    pub household_name: String,
    pub ctx: AuthContext,
}

/// Authenticated active system administrator.
#[derive(Debug, Clone)]
pub struct SystemAdmin(pub AuthContext);

/// Authenticated caller allowed to read/operate the gate: either an ActiveResident
/// OR a system integration Bearer token (e.g. `home_assistant`) with matching scope.
#[derive(Debug, Clone)]
pub struct GateCaller {
    pub actor_id: String,
    pub actor_name: String,
    pub household_id: Option<String>,
    pub household_name: Option<String>,
    pub is_admin: bool,
    pub source: String,
    pub scopes: Vec<String>,
    pub is_session: bool,
}

impl GateCaller {
    pub fn has_scope(&self, scope: &str) -> bool {
        self.is_session || self.scopes.iter().any(|s| s == "*" || s == scope)
    }
}

pub fn load_user_by_id(db: &Db, user_id: &str) -> Result<Option<AuthUser>, AppError> {
    db.with(|conn| {
        conn.query_row(
            "SELECT u.id, u.username, u.name, u.email, u.role, u.household_id, h.name,
                    u.unifi_user_id, u.personal_pin, u.disabled_at
             FROM users u
             LEFT JOIN households h ON h.id = u.household_id
             WHERE u.id = ?1",
            [user_id],
            |r| {
                Ok(AuthUser {
                    id: r.get(0)?,
                    username: r.get(1)?,
                    name: r.get(2)?,
                    email: r.get(3)?,
                    role: r.get(4)?,
                    household_id: r.get(5)?,
                    household_name: r.get(6)?,
                    unifi_user_id: r.get(7)?,
                    personal_pin: r.get(8)?,
                    disabled_at: r.get(9)?,
                })
            },
        )
        .optional()
    })
    .map_err(AppError::from)
}

/// Shared active-resident lookup used by Web, Twilio, and Apple Shortcuts so a
/// disabled/removed user is immediately blocked across every access channel.
pub fn require_active_resident_by_id(
    db: &Db,
    user_id: &str,
) -> Result<Option<(AuthUser, String, String)>, AppError> {
    let Some(user) = load_user_by_id(db, user_id)? else {
        return Ok(None);
    };
    if !user.is_active() {
        return Ok(None);
    }
    let (Some(hid), Some(hname)) = (user.household_id.clone(), user.household_name.clone()) else {
        return Ok(None);
    };
    Ok(Some((user, hid, hname)))
}

fn check_csrf_origin(parts: &Parts, app_origin: &str) -> Result<(), AppError> {
    if matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return Ok(());
    }
    let origin = parts
        .headers
        .get(ORIGIN)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if origin != app_origin {
        return Err(AppError::Forbidden(
            "Open Gatey to make this change.".to_string(),
        ));
    }
    Ok(())
}

fn extract_bearer(parts: &Parts) -> Option<String> {
    let header = parts.headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, tok) = header.split_once(' ')?;
    if scheme.eq_ignore_ascii_case("bearer") && !tok.trim().is_empty() {
        Some(tok.trim().to_string())
    } else {
        None
    }
}

struct TokenRow {
    id: String,
    user_id: Option<String>,
    name: String,
    kind: String,
    scopes: Vec<String>,
}

fn lookup_api_token(db: &Db, raw_token: &str) -> Result<Option<TokenRow>, AppError> {
    let hash = session::hash_token(raw_token);
    let row = db.with(|conn| {
        conn.query_row(
            "SELECT id, user_id, name, kind, scopes FROM api_tokens
             WHERE token_hash = ?1 AND revoked_at IS NULL",
            [&hash],
            |r| {
                let scopes_str: String = r.get(4)?;
                Ok(TokenRow {
                    id: r.get(0)?,
                    user_id: r.get(1)?,
                    name: r.get(2)?,
                    kind: r.get(3)?,
                    scopes: scopes_str
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                })
            },
        )
        .optional()
    })?;
    Ok(row)
}

fn authenticate_user_from_parts(parts: &Parts, state: &AppState) -> Result<AuthContext, AppError> {
    // 1. Check Bearer token (used by future native iOS app / API clients)
    if let Some(bearer) = extract_bearer(parts) {
        let tok = lookup_api_token(&state.db, &bearer)?
            .ok_or_else(|| AppError::Unauthorized("Invalid or revoked access token.".to_string()))?;
        let user_id = tok
            .user_id
            .ok_or_else(|| AppError::Forbidden("This token is not bound to a user account.".to_string()))?;
        let user = load_user_by_id(&state.db, &user_id)?
            .filter(|u| u.is_active())
            .ok_or_else(|| AppError::Unauthorized("Sign in to continue.".to_string()))?;
        let _ = state.db.with(|conn| {
            conn.execute(
                "UPDATE api_tokens SET last_used_at = ?1 WHERE id = ?2",
                rusqlite::params![crate::db::now_ms(), tok.id],
            )
        });
        return Ok(AuthContext {
            user,
            session_token: None,
            token_kind: Some(tok.kind),
            scopes: tok.scopes,
        });
    }

    // 2. Cookie session — enforce CSRF Origin on mutating requests.
    check_csrf_origin(parts, &state.config.app_origin)?;
    let cookie_hdr = parts
        .headers
        .get(COOKIE)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| AppError::Unauthorized("Sign in to continue.".to_string()))?;
    let token = session::extract_cookie_token(cookie_hdr)
        .ok_or_else(|| AppError::Unauthorized("Sign in to continue.".to_string()))?;
    let user_id = session::lookup_session_user_id(&state.db, &token)?
        .ok_or_else(|| AppError::Unauthorized("Sign in to continue.".to_string()))?;
    let user = load_user_by_id(&state.db, &user_id)?
        .filter(|u| u.is_active())
        .ok_or_else(|| AppError::Unauthorized("Sign in to continue.".to_string()))?;

    Ok(AuthContext {
        user,
        session_token: Some(token),
        token_kind: None,
        scopes: vec!["*".to_string()],
    })
}

impl FromRequestParts<Arc<AppState>> for Authenticated {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        Ok(Authenticated(authenticate_user_from_parts(parts, state)?))
    }
}

impl FromRequestParts<Arc<AppState>> for ActiveResident {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let ctx = authenticate_user_from_parts(parts, state)?;
        let (Some(household_id), Some(household_name)) =
            (ctx.user.household_id.clone(), ctx.user.household_name.clone())
        else {
            return Err(AppError::Forbidden(
                "Your account is not assigned to a household.".to_string(),
            ));
        };
        Ok(ActiveResident {
            user: ctx.user.clone(),
            household_id,
            household_name,
            ctx,
        })
    }
}

impl FromRequestParts<Arc<AppState>> for SystemAdmin {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let ctx = authenticate_user_from_parts(parts, state)?;
        if !ctx.user.is_admin() {
            return Err(AppError::Forbidden(
                "Administrator access is required.".to_string(),
            ));
        }
        if !ctx.has_scope("admin") {
            return Err(AppError::Forbidden(
                "Token lacks administrator scope.".to_string(),
            ));
        }
        Ok(SystemAdmin(ctx))
    }
}

impl FromRequestParts<Arc<AppState>> for GateCaller {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        if let Some(bearer) = extract_bearer(parts) {
            let tok = lookup_api_token(&state.db, &bearer)?.ok_or_else(|| {
                AppError::Unauthorized("Invalid or revoked access token.".to_string())
            })?;
            let _ = state.db.with(|conn| {
                conn.execute(
                    "UPDATE api_tokens SET last_used_at = ?1 WHERE id = ?2",
                    rusqlite::params![crate::db::now_ms(), tok.id],
                )
            });
            if let Some(user_id) = tok.user_id {
                let (user, hid, hname) = require_active_resident_by_id(&state.db, &user_id)?
                    .ok_or_else(|| {
                        AppError::Forbidden(
                            "Your account is not assigned to an active household.".to_string(),
                        )
                    })?;
                return Ok(GateCaller {
                    actor_id: user.id.clone(),
                    actor_name: user.name.clone(),
                    household_id: Some(hid),
                    household_name: Some(hname),
                    is_admin: user.is_admin(),
                    source: tok.kind,
                    scopes: tok.scopes,
                    is_session: false,
                });
            }
            // System integration token (e.g. Home Assistant)
            return Ok(GateCaller {
                actor_id: format!("token:{}", tok.id),
                actor_name: tok.name,
                household_id: None,
                household_name: None,
                is_admin: false,
                source: tok.kind,
                scopes: tok.scopes,
                is_session: false,
            });
        }

        let resident = ActiveResident::from_request_parts(parts, state).await?;
        let is_admin = resident.user.is_admin();
        Ok(GateCaller {
            actor_id: resident.user.id,
            actor_name: resident.user.name,
            household_id: Some(resident.household_id),
            household_name: Some(resident.household_name),
            is_admin,
            source: "gatey".to_string(),
            scopes: vec!["*".to_string()],
            is_session: true,
        })
    }
}
