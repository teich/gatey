use chrono::{DateTime, Utc};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::db::{now_iso, Db};
use crate::domain::events::GateyEvent;
use crate::error::AppError;
use crate::unifi::visitors::{is_pin_conflict_error, GateCodeVisitorInput};
use crate::AppState;

pub const ONGOING_CONTROLLER_END: &str = "2040-01-01T00:00:00.000Z";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub enum GateCodeKind {
    Home,
    Ongoing,
    Temporary,
}

impl GateCodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Ongoing => "ongoing",
            Self::Temporary => "temporary",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "home" => Some(Self::Home),
            "ongoing" => Some(Self::Ongoing),
            "temporary" => Some(Self::Temporary),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub enum Weekday {
    Sun,
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct CodeSchedule {
    pub days: Vec<Weekday>,
    /// 24-hour "HH:MM", e.g. "08:00"
    pub start_time: String,
    /// 24-hour "HH:MM", e.g. "17:00"
    pub end_time: String,
}

fn parse_hhmm(raw: &str) -> Option<(u8, u8)> {
    let (h_str, m_str) = raw.trim().split_once(':')?;
    if h_str.len() != 2 || m_str.len() != 2 {
        return None;
    }
    let h: u8 = h_str.parse().ok()?;
    let m: u8 = m_str.parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some((h, m))
}

impl CodeSchedule {
    /// Validates and canonicalizes a weekly hours schedule.
    /// Returns `Ok(None)` when the schedule covers all 7 days 00:00–23:59 (equivalent to "Any time").
    pub fn validate_and_normalize(mut self) -> Result<Option<Self>, AppError> {
        let Some((sh, sm)) = parse_hhmm(&self.start_time) else {
            return Err(AppError::BadRequest(
                "Choose a valid start time (HH:MM).".to_string(),
            ));
        };
        let Some((eh, em)) = parse_hhmm(&self.end_time) else {
            return Err(AppError::BadRequest(
                "Choose a valid end time (HH:MM).".to_string(),
            ));
        };
        if (eh, em) <= (sh, sm) {
            return Err(AppError::BadRequest(
                "End time must be after start time.".to_string(),
            ));
        }
        self.days.sort();
        self.days.dedup();
        if self.days.is_empty() {
            return Err(AppError::BadRequest(
                "Choose at least one day of the week.".to_string(),
            ));
        }
        self.start_time = format!("{sh:02}:{sm:02}");
        self.end_time = format!("{eh:02}:{em:02}");
        if self.days.len() == 7 && sh == 0 && sm == 0 && eh == 23 && em == 59 {
            return Ok(None);
        }
        Ok(Some(self))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct GateCode {
    pub id: String,
    pub label: String,
    pub pin: String,
    pub kind: GateCodeKind,
    pub starts_at: String,
    pub ends_at: Option<String>,
    pub controller_ends_at: String,
    pub unifi_visitor_id: String,
    pub schedule: Option<CodeSchedule>,
    pub disabled_at: Option<String>,
}

fn pin_unavailable() -> AppError {
    AppError::PinUnavailable("This code can't be used. Choose a different one.".to_string())
}

pub fn parse_pin(raw: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(val) = raw else {
        return Ok(None);
    };
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !(4..=6).contains(&trimmed.len()) || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err(AppError::BadRequest(
            "Use a 4 to 6 digit gate code.".to_string(),
        ));
    }
    Ok(Some(trimmed.to_string()))
}

fn parse_schedule_json(raw: Option<String>) -> Option<CodeSchedule> {
    raw.and_then(|s| serde_json::from_str::<CodeSchedule>(&s).ok())
}

fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<GateCode> {
    let kind_str: String = r.get(3)?;
    let schedule_raw: Option<String> = r.get(9)?;
    Ok(GateCode {
        id: r.get(0)?,
        label: r.get(1)?,
        pin: r.get(2)?,
        kind: GateCodeKind::parse(&kind_str).unwrap_or(GateCodeKind::Temporary),
        starts_at: r.get(4)?,
        ends_at: r.get(5)?,
        controller_ends_at: r.get(6)?,
        unifi_visitor_id: r.get(7)?,
        schedule: parse_schedule_json(schedule_raw),
        disabled_at: r.get(8)?,
    })
}

pub fn list_gate_codes(db: &Db, household_id: &str) -> Result<Vec<GateCode>, AppError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, label, pin, kind, starts_at, ends_at, controller_ends_at, unifi_visitor_id, disabled_at, schedule_json
             FROM gate_codes
             WHERE household_id = ?1
             ORDER BY CASE kind WHEN 'home' THEN 0 WHEN 'ongoing' THEN 1 ELSE 2 END,
                      label COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map([household_id], map_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .map_err(AppError::from)
}

pub fn find_gate_code(db: &Db, household_id: &str, id: &str) -> Result<Option<GateCode>, AppError> {
    db.with(|conn| {
        conn.query_row(
            "SELECT id, label, pin, kind, starts_at, ends_at, controller_ends_at, unifi_visitor_id, disabled_at, schedule_json
             FROM gate_codes
             WHERE household_id = ?1 AND id = ?2",
            rusqlite::params![household_id, id],
            map_row,
        )
        .optional()
    })
    .map_err(AppError::from)
}

pub fn find_home_code(db: &Db, household_id: &str) -> Result<Option<GateCode>, AppError> {
    db.with(|conn| {
        conn.query_row(
            "SELECT id, label, pin, kind, starts_at, ends_at, controller_ends_at, unifi_visitor_id, disabled_at, schedule_json
             FROM gate_codes
             WHERE household_id = ?1 AND kind = 'home' AND disabled_at IS NULL",
            [household_id],
            map_row,
        )
        .optional()
    })
    .map_err(AppError::from)
}

/// Checks PIN availability across BOTH active `gate_codes` AND resident `users.personal_pin`
/// (fixing v1's incomplete uniqueness check).
pub fn is_pin_in_use(db: &Db, pin: &str, except_code_id: Option<&str>) -> Result<bool, AppError> {
    let except = except_code_id.unwrap_or("");
    db.with(|conn| {
        let in_codes: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM gate_codes WHERE pin = ?1 AND disabled_at IS NULL AND id != ?2)",
            rusqlite::params![pin, except],
            |r| r.get(0),
        )?;
        if in_codes {
            return Ok(true);
        }
        let in_users: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM users WHERE personal_pin = ?1 AND disabled_at IS NULL)",
            [pin],
            |r| r.get(0),
        )?;
        Ok(in_users)
    })
    .map_err(AppError::from)
}

pub fn managed_visitor_ids(db: &Db) -> Result<std::collections::HashSet<String>, AppError> {
    db.with(|conn| {
        let mut stmt =
            conn.prepare("SELECT unifi_visitor_id FROM gate_codes WHERE disabled_at IS NULL")?;
        let ids = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<std::collections::HashSet<_>, _>>()?;
        Ok(ids)
    })
    .map_err(AppError::from)
}

pub fn active_gate_codes_all(db: &Db) -> Result<Vec<(String, GateCode)>, AppError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT household_id, id, label, pin, kind, starts_at, ends_at, controller_ends_at, unifi_visitor_id, disabled_at, schedule_json
             FROM gate_codes
             WHERE disabled_at IS NULL",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let kind_str: String = r.get(4)?;
                let schedule_raw: Option<String> = r.get(10)?;
                Ok((
                    r.get::<_, String>(0)?,
                    GateCode {
                        id: r.get(1)?,
                        label: r.get(2)?,
                        pin: r.get(3)?,
                        kind: GateCodeKind::parse(&kind_str).unwrap_or(GateCodeKind::Temporary),
                        starts_at: r.get(5)?,
                        ends_at: r.get(6)?,
                        controller_ends_at: r.get(7)?,
                        unifi_visitor_id: r.get(8)?,
                        schedule: parse_schedule_json(schedule_raw),
                        disabled_at: r.get(9)?,
                    },
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .map_err(AppError::from)
}

#[allow(clippy::too_many_arguments)]
fn save_gate_code_row(
    db: &Db,
    household_id: &str,
    label: &str,
    pin: &str,
    kind: GateCodeKind,
    starts_at: &str,
    ends_at: Option<&str>,
    controller_ends_at: &str,
    unifi_visitor_id: &str,
    schedule: Option<&CodeSchedule>,
    legacy_visitor_ids: &[&str],
) -> Result<String, AppError> {
    let id = Uuid::new_v4().to_string();
    let now = now_iso();
    let schedule_json = schedule
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| AppError::Internal(format!("Could not encode schedule: {e}")))?;
    db.tx::<_, AppError, _>(|tx| {
        tx.execute(
            "INSERT INTO gate_codes (
               id, household_id, kind, label, pin, starts_at, ends_at,
               controller_ends_at, unifi_visitor_id, schedule_json, disabled_at, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, ?11, ?11)",
            rusqlite::params![
                id,
                household_id,
                kind.as_str(),
                label,
                pin,
                starts_at,
                ends_at,
                controller_ends_at,
                unifi_visitor_id,
                schedule_json,
                now,
            ],
        )?;
        tx.execute(
            "INSERT INTO unifi_actor_links (
               controller_actor_id, actor_type, subject_type, subject_id,
               household_id, label, role, linked_at, retired_at
             ) VALUES (?1, 'visitor', 'gate_code', ?2, ?3, ?4, 'current', ?5, NULL)
             ON CONFLICT(controller_actor_id) DO UPDATE SET
               subject_type = excluded.subject_type, subject_id = excluded.subject_id,
               household_id = excluded.household_id, label = excluded.label,
               role = 'current', linked_at = excluded.linked_at, retired_at = NULL",
            rusqlite::params![unifi_visitor_id, id, household_id, label, now],
        )?;
        for legacy_id in legacy_visitor_ids {
            if *legacy_id == unifi_visitor_id {
                continue;
            }
            tx.execute(
                "INSERT INTO unifi_actor_links (
                   controller_actor_id, actor_type, subject_type, subject_id,
                   household_id, label, role, linked_at, retired_at
                 ) VALUES (?1, 'visitor', 'gate_code', ?2, ?3, ?4, 'legacy', ?5, ?5)
                 ON CONFLICT(controller_actor_id) DO UPDATE SET
                   subject_type = excluded.subject_type, subject_id = excluded.subject_id,
                   household_id = excluded.household_id, label = excluded.label,
                   role = 'legacy', retired_at = excluded.retired_at",
                rusqlite::params![legacy_id, id, household_id, label, now],
            )?;
        }
        Ok(())
    })?;
    Ok(id)
}

pub struct CreateGateCodeInput<'a> {
    pub household_id: &'a str,
    pub household_name: &'a str,
    pub label: &'a str,
    pub kind: GateCodeKind,
    pub pin: Option<String>,
    pub starts_at: DateTime<Utc>,
    pub ends_at: Option<DateTime<Utc>>,
    pub schedule: Option<CodeSchedule>,
}

pub async fn create_gate_code(
    state: &AppState,
    input: CreateGateCodeInput<'_>,
) -> Result<GateCode, AppError> {
    let schedule = match input.schedule {
        Some(s) => s.validate_and_normalize()?,
        None => None,
    };
    if input.kind == GateCodeKind::Home && schedule.is_some() {
        return Err(AppError::BadRequest(
            "The house code always works any time.".to_string(),
        ));
    }

    let controller_end = match (input.kind, input.ends_at) {
        (GateCodeKind::Temporary, Some(e)) => e,
        _ => DateTime::parse_from_rfc3339(ONGOING_CONTROLLER_END)
            .unwrap()
            .with_timezone(&Utc),
    };
    if controller_end <= input.starts_at {
        return Err(AppError::BadRequest(
            "Choose a valid time for this code.".to_string(),
        ));
    }
    if input.kind == GateCodeKind::Home && find_home_code(&state.db, input.household_id)?.is_some()
    {
        return Err(AppError::Conflict(
            "This household already has a home code.".to_string(),
        ));
    }

    let pin = match input.pin {
        Some(p) => p,
        None => state.unifi.generate_gate_code_pin().await?,
    };
    if is_pin_in_use(&state.db, &pin, None)? {
        return Err(pin_unavailable());
    }

    let starts_iso = input
        .starts_at
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let ctrl_end_iso = controller_end.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let ends_opt = (input.kind == GateCodeKind::Temporary).then_some(ctrl_end_iso.as_str());

    let visitor_input = GateCodeVisitorInput {
        household_name: input.household_name.to_string(),
        label: input.label.to_string(),
        starts_at: input.starts_at,
        ends_at: controller_end,
        schedule: schedule.clone(),
    };

    let (_, id) = state
        .unifi
        .provision_and_persist_gate_code(&visitor_input, &pin, |visitor_id| {
            save_gate_code_row(
                &state.db,
                input.household_id,
                input.label,
                &pin,
                input.kind,
                &starts_iso,
                ends_opt,
                &ctrl_end_iso,
                visitor_id,
                schedule.as_ref(),
                &[],
            )
        })
        .await
        .map_err(|err| if is_pin_conflict_error(&err) { pin_unavailable() } else { err })?;

    state.events.publish(GateyEvent::CodesChanged {
        household_id: input.household_id.to_string(),
    });
    find_gate_code(&state.db, input.household_id, &id)?
        .ok_or_else(|| AppError::Internal("Gatey could not find the gate code after saving it.".into()))
}

pub async fn change_gate_code(
    state: &AppState,
    household_id: &str,
    code: &GateCode,
    label: Option<&str>,
    pin: Option<&str>,
) -> Result<GateCode, AppError> {
    if let Some(new_pin) = pin
        && is_pin_in_use(&state.db, new_pin, Some(&code.id))?
    {
        return Err(pin_unavailable());
    }

    let controller_pin_changed = pin.is_some_and(|p| p != code.pin);
    if controller_pin_changed {
        state
            .unifi
            .replace_visitor_pin(&code.unifi_visitor_id, pin)
            .await
            .map_err(|err| if is_pin_conflict_error(&err) { pin_unavailable() } else { err })?;
    }

    let next_label = label.unwrap_or(&code.label);
    let next_pin = pin.unwrap_or(&code.pin);
    let update_res = state.db.tx::<_, AppError, _>(|tx| {
        let changed = tx.execute(
            "UPDATE gate_codes SET label = ?1, pin = ?2, updated_at = ?3
             WHERE id = ?4 AND household_id = ?5 AND disabled_at IS NULL",
            rusqlite::params![next_label, next_pin, now_iso(), code.id, household_id],
        )?;
        if changed == 0 {
            return Err(AppError::NotFound(
                "Gate code was removed while it was being updated.".to_string(),
            ));
        }
        if label.is_some() {
            tx.execute(
                "UPDATE unifi_actor_links SET label = ?1
                 WHERE subject_type = 'gate_code' AND subject_id = ?2 AND household_id = ?3",
                rusqlite::params![next_label, code.id, household_id],
            )?;
        }
        Ok(())
    });

    if let Err(persist_err) = update_res {
        if controller_pin_changed
            && let Err(restore_err) = state
                .unifi
                .replace_visitor_pin(&code.unifi_visitor_id, Some(&code.pin))
                .await
        {
            return Err(AppError::FailedDependency(format!(
                "Gatey could not save the new PIN ({persist_err}) or restore the old UniFi PIN: {restore_err}"
            )));
        }
        return Err(persist_err);
    }

    state.events.publish(GateyEvent::CodesChanged {
        household_id: household_id.to_string(),
    });
    find_gate_code(&state.db, household_id, &code.id)?
        .ok_or_else(|| AppError::NotFound("Gate code not found.".into()))
}

pub async fn retire_gate_code(
    state: &AppState,
    household_id: &str,
    code: &GateCode,
) -> Result<(), AppError> {
    // Detach PIN before deleting visitor so UniFi releases the PIN cleanly.
    state.unifi.discard_visitor(&code.unifi_visitor_id).await?;
    let now = now_iso();
    state.db.with(|conn| {
        conn.execute(
            "UPDATE gate_codes SET disabled_at = ?1, updated_at = ?1 WHERE id = ?2 AND household_id = ?3",
            rusqlite::params![now, code.id, household_id],
        )
    })?;
    state.events.publish(GateyEvent::CodesChanged {
        household_id: household_id.to_string(),
    });
    Ok(())
}

pub async fn adopt_visitor_as_gate_code(
    state: &AppState,
    old_visitor_id: &str,
    household_id: &str,
    household_name: &str,
    label: &str,
    kind: GateCodeKind,
    pin: &str,
) -> Result<String, AppError> {
    if is_pin_in_use(&state.db, pin, None)? {
        return Err(AppError::Conflict(
            "That PIN is already managed by Gatey.".to_string(),
        ));
    }
    if kind == GateCodeKind::Home && find_home_code(&state.db, household_id)?.is_some() {
        return Err(AppError::Conflict(
            "This household already has a home code.".to_string(),
        ));
    }

    let starts_at = Utc::now();
    let ends_at = DateTime::parse_from_rfc3339(ONGOING_CONTROLLER_END)
        .unwrap()
        .with_timezone(&Utc);
    let starts_iso = starts_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let ends_iso = ends_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    let input = GateCodeVisitorInput {
        household_name: household_name.to_string(),
        label: label.to_string(),
        starts_at,
        ends_at,
        schedule: None,
    };

    let (_, code_id) = state
        .unifi
        .migrate_visitor_gate_code(old_visitor_id, &input, pin, |new_visitor_id| {
            save_gate_code_row(
                &state.db,
                household_id,
                label,
                pin,
                kind,
                &starts_iso,
                None,
                &ends_iso,
                new_visitor_id,
                None,
                &[old_visitor_id],
            )
        })
        .await?;

    state.events.publish(GateyEvent::CodesChanged {
        household_id: household_id.to_string(),
    });
    Ok(code_id)
}
