use std::collections::BTreeMap;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::{Duration, Utc};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::db::{now_iso, Db};
use crate::domain::audit::{record_audit_event, record_twilio_event, AuditInput};
use crate::domain::party_mode::start_phone_hold;
use crate::domain::people::{find_authorized_phone_caller, AuthorizedPhoneCaller};
use crate::AppState;

const HOLD_OPEN_MINUTES: i64 = 30;
const MAX_BODY_BYTES: usize = 16_384;
const VERIFIED_CALLER_ID: &str = "TN-Validation-Passed-A";

type HmacSha1 = Hmac<Sha1>;

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn twiml_say(voice: &str, message: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Response><Say voice="{}">{}</Say><Hangup/></Response>"#,
        escape_xml(voice),
        escape_xml(message)
    )
}

fn twiml_gather(voice: &str, message: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Response><Gather input="dtmf" numDigits="1" action="/twilio/voice/confirm" method="POST" timeout="5"><Say voice="{v}">{m}</Say></Gather><Say voice="{v}">No input received. Goodbye.</Say><Hangup/></Response>"#,
        v = escape_xml(voice),
        m = escape_xml(message)
    )
}

fn xml_response(body: String) -> Response {
    (
        StatusCode::OK,
        [
            ("content-type", "text/xml; charset=utf-8"),
            ("cache-control", "no-store"),
            ("x-content-type-options", "nosniff"),
        ],
        body,
    )
        .into_response()
}

pub fn valid_twilio_signature(
    signature: &str,
    url: &str,
    params: &[(String, String)],
    auth_token: &str,
) -> bool {
    let mut grouped: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (k, v) in params {
        grouped.entry(k.as_str()).or_default().push(v.as_str());
    }
    let mut payload = String::from(url);
    for (k, vals) in grouped {
        for v in vals {
            payload.push_str(k);
            payload.push_str(v);
        }
    }
    let Ok(mut mac) = HmacSha1::new_from_slice(auth_token.as_bytes()) else {
        return false;
    };
    mac.update(payload.as_bytes());
    let expected = BASE64.encode(mac.finalize().into_bytes());
    let actual = signature.trim();
    expected.len() == actual.len() && bool::from(expected.as_bytes().ct_eq(actual.as_bytes()))
}

fn read_signed_form(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
    pathname: &str,
) -> Result<Vec<(String, String)>, Response> {
    if !state.config.twilio_enabled {
        return Err((StatusCode::NOT_FOUND, "not found").into_response());
    }
    let Some(auth_token) = state.config.twilio_auth_token.as_deref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "unavailable").into_response());
    };
    let content_type = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if content_type != "application/x-www-form-urlencoded" {
        return Err((StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported media type").into_response());
    }
    if body.len() > MAX_BODY_BYTES {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "request too large").into_response());
    }
    let params: Vec<(String, String)> = url::form_urlencoded::parse(body)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    let url = format!("{}{pathname}", state.config.twilio_public_base_url);
    let sig = headers
        .get("x-twilio-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !valid_twilio_signature(sig, &url, &params, auth_token) {
        record_twilio_event(&state.db, "signature_invalid", pathname, "", "", None, None);
        return Err((StatusCode::FORBIDDEN, "forbidden").into_response());
    }
    Ok(params)
}

fn param<'a>(params: &'a [(String, String)], key: &str) -> &'a str {
    params
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

fn caller_prompt(caller: &AuthorizedPhoneCaller) -> String {
    let mut choices = Vec::new();
    if caller.can_open {
        choices.push("Press 1 now to open the gate.".to_string());
    }
    if caller.can_hold_open {
        choices.push(format!(
            "Press 2 to hold the gate open for {HOLD_OPEN_MINUTES} minutes."
        ));
    }
    if choices.is_empty() {
        "No gate actions are available for this number.".to_string()
    } else {
        choices.join(" ")
    }
}

fn action_message(action: &str, status: &str) -> String {
    match status {
        "succeeded" => {
            if action == "open" {
                "The gate is now open.".to_string()
            } else {
                format!("The gate will remain open for {HOLD_OPEN_MINUTES} minutes.")
            }
        }
        "pending" => "This gate request is already being processed.".to_string(),
        "unknown" => {
            "The previous gate request has an unknown result. Please check the gate before trying again."
                .to_string()
        }
        _ => {
            if action == "open" {
                "Unable to open the gate right now. Please try again.".to_string()
            } else {
                "Unable to hold the gate open right now. Please try again.".to_string()
            }
        }
    }
}

fn begin_twilio_action(
    db: &Db,
    call_sid: &str,
    action: &str,
    caller: &AuthorizedPhoneCaller,
) -> anyhow::Result<(bool, String)> {
    if call_sid.is_empty() {
        anyhow::bail!("Twilio did not provide a CallSid.");
    }
    db.tx::<_, anyhow::Error, _>(|tx| {
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO twilio_call_actions (
               id, call_sid, action, caller_e164, actor_user_id, actor_name,
               household_id, household_name, status, requested_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9)",
            rusqlite::params![
                Uuid::new_v4().to_string(),
                call_sid,
                action,
                caller.phone_e164,
                caller.user_id,
                caller.user_name,
                caller.household_id,
                caller.household_name,
                now_iso(),
            ],
        )?;
        let status: String = tx.query_row(
            "SELECT status FROM twilio_call_actions WHERE call_sid = ?1 AND action = ?2",
            rusqlite::params![call_sid, action],
            |r| r.get(0),
        )?;
        Ok((inserted > 0, status))
    })
}

fn finish_twilio_action(db: &Db, call_sid: &str, action: &str, status: &str, detail: &str) {
    let trimmed: String = detail.chars().take(500).collect();
    let _ = db.with(|conn| {
        conn.execute(
            "UPDATE twilio_call_actions
             SET status = ?1, completed_at = ?2, detail = ?3
             WHERE call_sid = ?4 AND action = ?5 AND status = 'pending'",
            rusqlite::params![status, now_iso(), trimmed, call_sid, action],
        )
    });
}

/// Marks any in-flight Twilio actions interrupted by a server restart as `unknown`.
pub fn recover_pending_twilio_actions(db: &Db) -> usize {
    db.with(|conn| {
        conn.execute(
            "UPDATE twilio_call_actions
             SET status = 'unknown', completed_at = ?1,
                 detail = 'Gatey restarted before the controller result was recorded.'
             WHERE status = 'pending'",
            [now_iso()],
        )
    })
    .unwrap_or(0)
}

pub async fn handle_voice(state: &AppState, headers: &HeaderMap, body: &[u8]) -> Response {
    let params = match read_signed_form(state, headers, body, "/twilio/voice") {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let voice = &state.config.twilio_tts_voice;
    let from = param(&params, "From");
    let call_sid = param(&params, "CallSid").trim();
    let verstat = {
        let v = param(&params, "StirVerstat").trim();
        if v.is_empty() {
            "No STIR/SHAKEN result"
        } else {
            v
        }
    };

    let caller = match find_authorized_phone_caller(&state.db, from) {
        Ok(Some(c)) => c,
        _ => {
            record_twilio_event(
                &state.db,
                "caller_blocked",
                &format!("Caller ID: {verstat}"),
                call_sid,
                from,
                None,
                None,
            );
            return xml_response(twiml_say(
                voice,
                "This incoming number is not authorized for this gate.",
            ));
        }
    };

    if verstat != VERIFIED_CALLER_ID {
        record_twilio_event(
            &state.db,
            "caller_unverified",
            verstat,
            call_sid,
            &caller.phone_e164,
            Some(&caller.user_id),
            Some(&caller.household_id),
        );
    }
    record_twilio_event(
        &state.db,
        "caller_prompted",
        &format!("Caller ID: {verstat}"),
        call_sid,
        &caller.phone_e164,
        Some(&caller.user_id),
        Some(&caller.household_id),
    );
    xml_response(twiml_gather(voice, &caller_prompt(&caller)))
}

pub async fn handle_voice_confirm(state: &AppState, headers: &HeaderMap, body: &[u8]) -> Response {
    let params = match read_signed_form(state, headers, body, "/twilio/voice/confirm") {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let voice = &state.config.twilio_tts_voice;
    let from = param(&params, "From");
    let call_sid = param(&params, "CallSid").trim();
    let caller = match find_authorized_phone_caller(&state.db, from) {
        Ok(Some(c)) => c,
        _ => {
            record_twilio_event(&state.db, "caller_blocked", "", call_sid, from, None, None);
            return xml_response(twiml_say(
                voice,
                "This incoming number is not authorized for this gate.",
            ));
        }
    };

    let digit = param(&params, "Digits").trim();
    let verstat = param(&params, "StirVerstat").trim();
    let action = match digit {
        "1" => "open",
        "2" => "hold_open",
        _ => {
            record_twilio_event(
                &state.db,
                "invalid_digit",
                if digit.is_empty() { "empty" } else { digit },
                call_sid,
                &caller.phone_e164,
                Some(&caller.user_id),
                Some(&caller.household_id),
            );
            return xml_response(twiml_say(voice, "Invalid selection. Goodbye."));
        }
    };

    if (action == "open" && !caller.can_open) || (action == "hold_open" && !caller.can_hold_open) {
        record_twilio_event(
            &state.db,
            "action_unauthorized",
            action,
            call_sid,
            &caller.phone_e164,
            Some(&caller.user_id),
            Some(&caller.household_id),
        );
        return xml_response(twiml_say(
            voice,
            "This number is not authorized for that action.",
        ));
    }

    let (created, existing_status) = match begin_twilio_action(&state.db, call_sid, action, &caller)
    {
        Ok(r) => r,
        Err(_) => return xml_response(twiml_say(voice, &action_message(action, "failed"))),
    };
    if !created {
        return xml_response(twiml_say(voice, &action_message(action, &existing_status)));
    }

    let outcome: Result<(String, String), String> = if action == "open" {
        let mut extra = BTreeMap::new();
        extra.insert("from".to_string(), caller.phone_e164.clone());
        extra.insert("call_sid".to_string(), call_sid.to_string());
        extra.insert("digit".to_string(), digit.to_string());
        if !verstat.is_empty() {
            extra.insert("stir_verstat".to_string(), verstat.to_string());
        }
        // Resolve UniFi user ID if linked
        let actor_id = state
            .db
            .with(|conn| {
                conn.query_row(
                    "SELECT unifi_user_id FROM users WHERE id = ?1",
                    [&caller.user_id],
                    |r| r.get::<_, Option<String>>(0),
                )
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| caller.user_id.clone());

        match state
            .unifi
            .unlock_gate(&actor_id, &caller.user_name, "twilio-voice", extra)
            .await
        {
            Ok(status) => {
                let state_s = serde_json::to_value(&status.state)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| "unknown".to_string());
                state
                    .events
                    .publish(crate::domain::events::GateyEvent::GateStatus { status });
                Ok((state_s, action_message(action, "succeeded")))
            }
            Err(e) => Err(e.to_string()),
        }
    } else {
        let ends_at = Utc::now() + Duration::minutes(HOLD_OPEN_MINUTES);
        match start_phone_hold(
            state,
            ends_at,
            &caller.household_id,
            &caller.household_name,
            &caller.user_id,
            &caller.user_name,
        )
        .await
        {
            Ok((party, already_active)) => {
                let detail = if already_active {
                    "already active".to_string()
                } else {
                    party.ends_at
                };
                let msg = if already_active {
                    "The gate is already held open.".to_string()
                } else {
                    action_message(action, "succeeded")
                };
                Ok((detail, msg))
            }
            Err(e) => Err(e.to_string()),
        }
    };

    let mut audit_details = BTreeMap::new();
    audit_details.insert("source".to_string(), Some("twilio".to_string()));
    audit_details.insert("callSid".to_string(), Some(call_sid.to_string()));
    audit_details.insert("phone".to_string(), Some(caller.phone_e164.clone()));
    if !verstat.is_empty() {
        audit_details.insert("callerId".to_string(), Some(verstat.to_string()));
    }
    let audit_action = if action == "open" {
        "gate.open"
    } else {
        "party.enabled"
    };

    match outcome {
        Ok((detail, msg)) => {
            finish_twilio_action(&state.db, call_sid, action, "succeeded", &detail);
            record_twilio_event(
                &state.db,
                if action == "open" {
                    "unlock_success"
                } else {
                    "hold_open"
                },
                &detail,
                call_sid,
                &caller.phone_e164,
                Some(&caller.user_id),
                Some(&caller.household_id),
            );
            audit_details.insert("result".to_string(), Some(detail));
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &caller.user_id,
                    actor_name: &caller.user_name,
                    household_id: Some(&caller.household_id),
                    household_name: Some(&caller.household_name),
                    action: audit_action,
                    outcome: "succeeded",
                    details: audit_details,
                },
            );
            xml_response(twiml_say(voice, &msg))
        }
        Err(err_detail) => {
            finish_twilio_action(&state.db, call_sid, action, "failed", &err_detail);
            record_twilio_event(
                &state.db,
                if action == "open" {
                    "unlock_failed"
                } else {
                    "action_failed"
                },
                &err_detail,
                call_sid,
                &caller.phone_e164,
                Some(&caller.user_id),
                Some(&caller.household_id),
            );
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &caller.user_id,
                    actor_name: &caller.user_name,
                    household_id: Some(&caller.household_id),
                    household_name: Some(&caller.household_name),
                    action: audit_action,
                    outcome: "failed",
                    details: audit_details,
                },
            );
            xml_response(twiml_say(voice, &action_message(action, "failed")))
        }
    }
}
