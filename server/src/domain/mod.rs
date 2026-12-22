pub mod access_history;
pub mod audit;
pub mod cameras;
pub mod events;
pub mod gate_codes;
pub mod party_mode;
pub mod people;
pub mod shortcuts;
pub mod twilio;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;

use crate::error::AppError;

pub fn create_temporary_password() -> String {
    let mut bytes = [0u8; 18];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn build_welcome_message(
    base_url: &str,
    site_name: &str,
    household_name: &str,
    name: &str,
    email: Option<&str>,
    username: &str,
    password: &str,
) -> String {
    let email_line = email.map(|e| format!("\nEmail: {e}")).unwrap_or_default();
    format!(
        "Hi {name},\n\nYou now have access to {site_name} for {household_name}.\n\nSign in: {base_url}/sign-in\nUsername: {username}{email_line}\nTemporary password: {password}\n\nYou can create, view, and cancel your household's guest gate codes. If you need help or a password reset, reply to this message."
    )
}

pub fn optional_email(raw: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(s) = raw else {
        return Ok(None);
    };
    let trimmed = s.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 254 || !trimmed.contains('@') || trimmed.contains(char::is_whitespace) {
        return Err(AppError::BadRequest(
            "Enter a valid email address or leave it blank.".to_string(),
        ));
    }
    let Some((local, domain)) = trimmed.split_once('@') else {
        return Err(AppError::BadRequest(
            "Enter a valid email address or leave it blank.".to_string(),
        ));
    };
    if local.is_empty() || !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.')
    {
        return Err(AppError::BadRequest(
            "Enter a valid email address or leave it blank.".to_string(),
        ));
    }
    Ok(Some(trimmed))
}

pub fn normalize_e164(raw: &str) -> Result<String, AppError> {
    let compact: String = raw
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '(' | ')' | '.' | '-'))
        .collect();
    let digits = compact.strip_prefix('+').unwrap_or("");
    let valid = !digits.is_empty()
        && digits.len() <= 15
        && digits.starts_with(|c: char| ('1'..='9').contains(&c))
        && digits.chars().all(|c| c.is_ascii_digit());
    if !valid {
        return Err(AppError::BadRequest(
            "Phone number must use E.164 format, such as +17075551111.".to_string(),
        ));
    }
    Ok(compact)
}

pub fn slug_from(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_dash = false;
        } else if (lower.is_whitespace() || lower == '-' || lower == '_') && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').chars().take(64).collect()
}

pub fn clean_text(raw: &str, field: &str, min: usize, max: usize) -> Result<String, AppError> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    if len < min || len > max {
        return Err(AppError::BadRequest(format!(
            "{field} must be between {min} and {max} characters."
        )));
    }
    Ok(trimmed.to_string())
}
