use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{Duration, Utc};
use rand::RngCore;
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

use crate::db::{now_iso, Db};
use crate::error::AppError;

pub const SESSION_COOKIE_NAME: &str = "gatey_session";
pub const SESSION_TTL_DAYS: i64 = 90;

pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hash_token(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn create_session(db: &Db, user_id: &str, user_agent: Option<&str>) -> Result<String, AppError> {
    let token = generate_token();
    let token_hash = hash_token(&token);
    let now = Utc::now();
    let now_s = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let expires_s = (now + Duration::days(SESSION_TTL_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    db.with(|conn| {
        conn.execute(
            "INSERT INTO sessions (token_hash, user_id, created_at, expires_at, last_seen_at, user_agent)
             VALUES (?1, ?2, ?3, ?4, ?3, ?5)",
            rusqlite::params![token_hash, user_id, now_s, expires_s, user_agent],
        )
    })?;
    Ok(token)
}

pub fn lookup_session_user_id(db: &Db, token: &str) -> Result<Option<String>, AppError> {
    let token_hash = hash_token(token);
    let now_s = now_iso();
    let row: Option<(String, String, String)> = db.with(|conn| {
        conn.query_row(
            "SELECT user_id, expires_at, last_seen_at FROM sessions WHERE token_hash = ?1",
            [&token_hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
    })?;

    let Some((user_id, expires_at, last_seen_at)) = row else {
        return Ok(None);
    };
    if expires_at <= now_s {
        let _ = db.with(|conn| {
            conn.execute("DELETE FROM sessions WHERE token_hash = ?1", [&token_hash])
        });
        return Ok(None);
    }

    // Slide expiry once per day to avoid write amplification on every GET.
    if let Ok(last) = chrono::DateTime::parse_from_rfc3339(&last_seen_at)
        && Utc::now().signed_duration_since(last.with_timezone(&Utc)) >= Duration::hours(24)
    {
        let new_expires = (Utc::now() + Duration::days(SESSION_TTL_DAYS))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let _ = db.with(|conn| {
            conn.execute(
                "UPDATE sessions SET last_seen_at = ?1, expires_at = ?2 WHERE token_hash = ?3",
                rusqlite::params![now_s, new_expires, token_hash],
            )
        });
    }

    Ok(Some(user_id))
}

pub fn delete_session(db: &Db, token: &str) -> Result<(), AppError> {
    let token_hash = hash_token(token);
    db.with(|conn| conn.execute("DELETE FROM sessions WHERE token_hash = ?1", [&token_hash]))?;
    Ok(())
}

pub fn delete_other_sessions(db: &Db, user_id: &str, keep_token: Option<&str>) -> Result<(), AppError> {
    db.with(|conn| match keep_token {
        Some(tok) => {
            let keep_hash = hash_token(tok);
            conn.execute(
                "DELETE FROM sessions WHERE user_id = ?1 AND token_hash != ?2",
                rusqlite::params![user_id, keep_hash],
            )
        }
        None => conn.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id]),
    })?;
    Ok(())
}

pub fn build_session_cookie(token: &str, secure: bool) -> String {
    let max_age = SESSION_TTL_DAYS * 86_400;
    let secure_attr = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure_attr}")
}

pub fn clear_session_cookie(secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!("{SESSION_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure_attr}")
}

pub fn extract_cookie_token(cookie_header: &str) -> Option<String> {
    for part in cookie_header.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == SESSION_COOKIE_NAME
            && !v.trim().is_empty()
        {
            return Some(v.trim().to_string());
        }
    }
    None
}
