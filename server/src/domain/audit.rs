use std::collections::BTreeMap;

use serde::Serialize;
use ts_rs::TS;
use uuid::Uuid;

use crate::db::{now_iso, Db};
use crate::error::AppError;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AuditEvent {
    pub id: String,
    pub occurred_at: String,
    pub actor_user_id: String,
    pub actor_name: String,
    pub household_id: Option<String>,
    pub household_name: Option<String>,
    pub action: String,
    pub outcome: String,
    pub details: BTreeMap<String, Option<String>>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct TwilioEvent {
    pub id: String,
    pub occurred_at: String,
    pub call_sid: String,
    pub caller_e164: String,
    pub event: String,
    pub detail: String,
    pub actor_name: Option<String>,
    pub household_name: Option<String>,
}

pub struct AuditInput<'a> {
    pub actor_user_id: &'a str,
    pub actor_name: &'a str,
    pub household_id: Option<&'a str>,
    pub household_name: Option<&'a str>,
    pub action: &'a str,
    pub outcome: &'a str,
    pub details: BTreeMap<String, Option<String>>,
}

/// Audit logging never throws on physical actions that already succeeded.
pub fn record_audit_event(db: &Db, input: AuditInput<'_>) {
    let details_json = serde_json::to_string(&input.details).unwrap_or_else(|_| "{}".to_string());
    let actor_name: String = input.actor_name.chars().take(160).collect();
    let household_name: Option<String> = input
        .household_name
        .map(|s| s.chars().take(160).collect());

    let res = db.with(|conn| {
        conn.execute(
            "INSERT INTO audit_log (
               id, occurred_at, category, actor_user_id, actor_name,
               household_id, household_name, action, outcome, details_json
             ) VALUES (?1, ?2, 'audit', ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                Uuid::new_v4().to_string(),
                now_iso(),
                input.actor_user_id,
                actor_name,
                input.household_id,
                household_name,
                input.action,
                input.outcome,
                details_json,
            ],
        )
    });
    if let Err(err) = res {
        tracing::error!(action = input.action, error = %err, "Failed to write audit event");
    }
}

pub fn record_twilio_event(
    db: &Db,
    event: &str,
    detail: &str,
    call_sid: &str,
    caller_e164: &str,
    actor_user_id: Option<&str>,
    household_id: Option<&str>,
) {
    let res = db.with(|conn| {
        conn.execute(
            "INSERT INTO audit_log (
               id, occurred_at, category, actor_user_id, household_id,
               action, outcome, call_sid, caller_e164, detail
             ) VALUES (?1, ?2, 'twilio', ?3, ?4, ?5, 'info', ?6, ?7, ?8)",
            rusqlite::params![
                Uuid::new_v4().to_string(),
                now_iso(),
                actor_user_id,
                household_id,
                event,
                call_sid,
                caller_e164,
                detail,
            ],
        )
    });
    if let Err(err) = res {
        tracing::error!(event, error = %err, "Failed to write Twilio event");
    }
}

pub fn list_audit_events(db: &Db, limit: usize) -> Result<Vec<AuditEvent>, AppError> {
    let safe_limit = limit.clamp(1, 500) as i64;
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, occurred_at, COALESCE(actor_user_id, ''), actor_name,
                    household_id, household_name, action, outcome, details_json
             FROM audit_log
             WHERE category = 'audit'
             ORDER BY occurred_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([safe_limit], |r| {
                let details_str: String = r.get(8)?;
                let details: BTreeMap<String, Option<String>> =
                    serde_json::from_str(&details_str).unwrap_or_default();
                Ok(AuditEvent {
                    id: r.get(0)?,
                    occurred_at: r.get(1)?,
                    actor_user_id: r.get(2)?,
                    actor_name: r.get(3)?,
                    household_id: r.get(4)?,
                    household_name: r.get(5)?,
                    action: r.get(6)?,
                    outcome: r.get(7)?,
                    details,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .map_err(AppError::from)
}

pub fn list_twilio_events(db: &Db, limit: usize) -> Result<Vec<TwilioEvent>, AppError> {
    let safe_limit = limit.clamp(1, 500) as i64;
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT a.id, a.occurred_at, a.call_sid, a.caller_e164, a.action, a.detail,
                    u.name, h.name
             FROM audit_log a
             LEFT JOIN users u ON u.id = a.actor_user_id
             LEFT JOIN households h ON h.id = a.household_id
             WHERE a.category = 'twilio'
             ORDER BY a.occurred_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([safe_limit], |r| {
                Ok(TwilioEvent {
                    id: r.get(0)?,
                    occurred_at: r.get(1)?,
                    call_sid: r.get(2)?,
                    caller_e164: r.get(3)?,
                    event: r.get(4)?,
                    detail: r.get(5)?,
                    actor_name: r.get(6)?,
                    household_name: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .map_err(AppError::from)
}
