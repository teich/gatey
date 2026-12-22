use rusqlite::OptionalExtension;
use serde::Serialize;
use ts_rs::TS;
use url::Url;
use uuid::Uuid;

use crate::auth::require_active_resident_by_id;
use crate::auth::session::{generate_token, hash_token};
use crate::config::Config;
use crate::db::{now_iso, now_ms, Db};
use crate::error::AppError;

pub const SHORTCUT_COOLDOWN_SECS: i64 = 30;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct ShortcutConnectionView {
    pub id: String,
    pub created_at: String,
    #[ts(type = "number | null")]
    pub last_used_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct ApiTokenView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub scopes: Vec<String>,
    pub user_id: Option<String>,
    pub user_name: Option<String>,
    #[ts(type = "number")]
    pub cooldown_secs: i64,
    pub created_at: String,
    #[ts(type = "number | null")]
    pub last_used_at: Option<i64>,
}

pub enum ShortcutClaim {
    Unauthorized,
    Cooldown,
    Claimed {
        token_id: String,
        user_id: String,
        actor_name: String,
        household_id: String,
        household_name: String,
    },
}

pub fn shortcut_open_url(config: &Config) -> Result<String, AppError> {
    let url = Url::parse(&config.base_url)
        .map_err(|_| AppError::BadRequest("GATEY_BASE_URL is invalid.".into()))?;
    let is_local = url.scheme() == "http"
        && matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    if url.scheme() != "https" && !is_local {
        return Err(AppError::BadRequest(
            "Shortcut setup requires an HTTPS GATEY_BASE_URL.".to_string(),
        ));
    }
    Ok(format!("{}/api/shortcuts/open", url.origin().ascii_serialization()))
}

pub fn get_shortcut_connection(
    db: &Db,
    user_id: &str,
) -> Result<Option<ShortcutConnectionView>, AppError> {
    db.with(|conn| {
        conn.query_row(
            "SELECT id, created_at, last_used_at
             FROM api_tokens
             WHERE user_id = ?1 AND kind = 'shortcut' AND revoked_at IS NULL
             ORDER BY created_at DESC LIMIT 1",
            [user_id],
            |r| {
                Ok(ShortcutConnectionView {
                    id: r.get(0)?,
                    created_at: r.get(1)?,
                    last_used_at: r.get(2)?,
                })
            },
        )
        .optional()
    })
    .map_err(AppError::from)
}

pub fn create_shortcut_connection(
    db: &Db,
    config: &Config,
    user_id: &str,
) -> Result<(String, String, ShortcutConnectionView), AppError> {
    if require_active_resident_by_id(db, user_id)?.is_none() {
        return Err(AppError::Forbidden(
            "Resident access is no longer available.".to_string(),
        ));
    }
    let open_url = shortcut_open_url(config)?;
    let raw_token = generate_token();
    let token_hash = hash_token(&raw_token);
    let id = Uuid::new_v4().to_string();
    let now = now_iso();

    db.tx::<_, AppError, _>(|tx| {
        tx.execute(
            "DELETE FROM api_tokens WHERE user_id = ?1 AND kind = 'shortcut'",
            [user_id],
        )?;
        tx.execute(
            "INSERT INTO api_tokens (
               id, user_id, name, kind, scopes, token_hash, cooldown_secs, created_at
             ) VALUES (?1, ?2, 'iPhone Arrival Shortcut', 'shortcut', 'gate:open', ?3, ?4, ?5)",
            rusqlite::params![id, user_id, token_hash, SHORTCUT_COOLDOWN_SECS, now],
        )?;
        Ok(())
    })?;

    Ok((
        raw_token,
        open_url,
        ShortcutConnectionView {
            id,
            created_at: now,
            last_used_at: None,
        },
    ))
}

pub fn revoke_shortcut_connection(db: &Db, user_id: &str) -> Result<(), AppError> {
    db.with(|conn| {
        conn.execute(
            "DELETE FROM api_tokens WHERE user_id = ?1 AND kind = 'shortcut'",
            [user_id],
        )
    })?;
    Ok(())
}

/// Atomically claims a shortcut open before touching UniFi.
/// Household is always resolved dynamically from `users.household_id` so moving a
/// resident between households never breaks their iPhone Shortcut.
pub fn claim_shortcut_open(db: &Db, raw_token: &str) -> Result<ShortcutClaim, AppError> {
    if raw_token.len() != 43
        || !raw_token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Ok(ShortcutClaim::Unauthorized);
    }
    let hash = hash_token(raw_token);
    let now = now_ms();

    let token_info: Option<(String, String, i64)> = db.with(|conn| {
        conn.query_row(
            "SELECT id, user_id, cooldown_secs FROM api_tokens
             WHERE token_hash = ?1 AND kind = 'shortcut' AND revoked_at IS NULL AND user_id IS NOT NULL",
            [&hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
    })?;
    let Some((token_id, user_id, cooldown_secs)) = token_info else {
        return Ok(ShortcutClaim::Unauthorized);
    };

    let Some((user, household_id, household_name)) = require_active_resident_by_id(db, &user_id)?
    else {
        return Ok(ShortcutClaim::Unauthorized);
    };

    let cooldown_ms = cooldown_secs.max(0) * 1_000;
    let claimed = db.tx::<_, AppError, _>(|tx| {
        let updated = tx.execute(
            "UPDATE api_tokens
             SET last_attempt_at = ?1
             WHERE id = ?2
               AND revoked_at IS NULL
               AND (last_attempt_at IS NULL OR last_attempt_at <= ?3)",
            rusqlite::params![now, token_id, now - cooldown_ms],
        )?;
        Ok(updated > 0)
    })?;

    if !claimed {
        return Ok(ShortcutClaim::Cooldown);
    }

    Ok(ShortcutClaim::Claimed {
        token_id,
        user_id: user.id,
        actor_name: user.name,
        household_id,
        household_name,
    })
}

pub fn mark_token_used(db: &Db, token_id: &str) {
    let _ = db.with(|conn| {
        conn.execute(
            "UPDATE api_tokens SET last_used_at = ?1 WHERE id = ?2",
            rusqlite::params![now_ms(), token_id],
        )
    });
}

// --- General API / Home Assistant / Future Native iOS App Token Management ---

pub fn list_api_tokens(db: &Db) -> Result<Vec<ApiTokenView>, AppError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT t.id, t.name, t.kind, t.scopes, t.user_id, u.name, t.cooldown_secs, t.created_at, t.last_used_at
             FROM api_tokens t
             LEFT JOIN users u ON u.id = t.user_id
             WHERE t.revoked_at IS NULL
             ORDER BY t.created_at DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let scopes_s: String = r.get(3)?;
                Ok(ApiTokenView {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind: r.get(2)?,
                    scopes: scopes_s
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                    user_id: r.get(4)?,
                    user_name: r.get(5)?,
                    cooldown_secs: r.get(6)?,
                    created_at: r.get(7)?,
                    last_used_at: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .map_err(AppError::from)
}

pub fn create_api_token(
    db: &Db,
    name: &str,
    kind: &str,
    scopes: &[String],
    user_id: Option<&str>,
    cooldown_secs: i64,
) -> Result<(String, ApiTokenView), AppError> {
    if !matches!(kind, "shortcut" | "mobile_app" | "home_assistant" | "api") {
        return Err(AppError::BadRequest("Invalid token kind.".to_string()));
    }
    let clean_name = crate::domain::clean_text(name, "Token name", 1, 80)?;
    let raw_token = generate_token();
    let token_hash = hash_token(&raw_token);
    let id = Uuid::new_v4().to_string();
    let scopes_joined = if scopes.is_empty() {
        "gate:read,gate:open".to_string()
    } else {
        scopes.join(",")
    };
    let now = now_iso();

    db.with(|conn| {
        conn.execute(
            "INSERT INTO api_tokens (
               id, user_id, name, kind, scopes, token_hash, cooldown_secs, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                id,
                user_id,
                clean_name,
                kind,
                scopes_joined,
                token_hash,
                cooldown_secs.max(0),
                now,
            ],
        )
    })?;

    let view = list_api_tokens(db)?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| AppError::Internal("Created token missing.".into()))?;
    Ok((raw_token, view))
}

pub fn revoke_api_token(db: &Db, token_id: &str) -> Result<bool, AppError> {
    let changed = db.with(|conn| {
        conn.execute(
            "UPDATE api_tokens SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
            rusqlite::params![now_iso(), token_id],
        )
    })?;
    Ok(changed > 0)
}
