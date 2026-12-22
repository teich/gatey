use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::db::{now_iso, Db};
use crate::domain::audit::{record_audit_event, AuditInput};
use crate::domain::events::GateyEvent;
use crate::error::AppError;
use crate::unifi::UnifiClient;
use crate::AppState;

const RECOVERY_DELAY_SECS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyState {
    Scheduled,
    Starting,
    Active,
    Ending,
    Failed,
    Ended,
    Cancelled,
}

impl PartyState {
    fn as_str(self) -> &'static str {
        match self {
            PartyState::Scheduled => "scheduled",
            PartyState::Starting => "starting",
            PartyState::Active => "active",
            PartyState::Ending => "ending",
            PartyState::Failed => "failed",
            PartyState::Ended => "ended",
            PartyState::Cancelled => "cancelled",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "scheduled" => Some(Self::Scheduled),
            "starting" => Some(Self::Starting),
            "active" => Some(Self::Active),
            "ending" => Some(Self::Ending),
            "failed" => Some(Self::Failed),
            "ended" => Some(Self::Ended),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    fn is_live(self) -> bool {
        matches!(
            self,
            Self::Scheduled | Self::Starting | Self::Active | Self::Ending
        )
    }
}

#[derive(Debug, Clone)]
struct PartyRow {
    state: PartyState,
    starts_at: String,
    ends_at: String,
    household_id: String,
    household_name: String,
    actor_user_id: String,
    actor_name: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub enum PartyModePhase {
    Scheduled,
    Active,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct PartyModeView {
    pub state: PartyModePhase,
    pub starts_at: String,
    pub ends_at: String,
    pub household_id: String,
    pub household_name: String,
}

fn read_row(conn: &rusqlite::Connection) -> rusqlite::Result<Option<PartyRow>> {
    conn.query_row(
        "SELECT state, starts_at, ends_at, household_id, household_name,
                actor_user_id, actor_name, updated_at
         FROM party_mode WHERE id = 1",
        [],
        |r| {
            let state_str: String = r.get(0)?;
            Ok(PartyRow {
                state: PartyState::parse(&state_str).unwrap_or(PartyState::Ended),
                starts_at: r.get(1)?,
                ends_at: r.get(2)?,
                household_id: r.get(3)?,
                household_name: r.get(4)?,
                actor_user_id: r.get(5)?,
                actor_name: r.get(6)?,
                updated_at: r.get(7)?,
            })
        },
    )
    .optional()
}

fn current_row(db: &Db) -> Result<Option<PartyRow>, AppError> {
    db.with(read_row).map_err(AppError::from)
}

fn to_view(row: Option<&PartyRow>, now: DateTime<Utc>) -> Option<PartyModeView> {
    let row = row?;
    let ends_at = DateTime::parse_from_rfc3339(&row.ends_at).ok()?.with_timezone(&Utc);
    if ends_at <= now {
        return None;
    }
    let phase = match row.state {
        PartyState::Scheduled => PartyModePhase::Scheduled,
        PartyState::Active | PartyState::Ending => PartyModePhase::Active,
        _ => return None,
    };
    Some(PartyModeView {
        state: phase,
        starts_at: row.starts_at.clone(),
        ends_at: row.ends_at.clone(),
        household_id: row.household_id.clone(),
        household_name: row.household_name.clone(),
    })
}

fn update_state(db: &Db, state: PartyState) -> Result<(), AppError> {
    db.with(|conn| {
        conn.execute(
            "UPDATE party_mode SET state = ?1, updated_at = ?2 WHERE id = 1",
            rusqlite::params![state.as_str(), now_iso()],
        )
    })?;
    Ok(())
}

fn claim_transition(
    db: &Db,
    expected_updated_at: &str,
    from: PartyState,
    to: PartyState,
    require_stale: bool,
) -> Result<bool, AppError> {
    db.tx(|tx| {
        let Some(cur) = read_row(tx)? else {
            return Ok(false);
        };
        if cur.state != from || cur.updated_at != expected_updated_at {
            return Ok(false);
        }
        if require_stale {
            let Ok(updated) = DateTime::parse_from_rfc3339(&cur.updated_at) else {
                return Ok(false);
            };
            if Utc::now().signed_duration_since(updated.with_timezone(&Utc)).num_seconds()
                < RECOVERY_DELAY_SECS
            {
                return Ok(false);
            }
        }
        tx.execute(
            "UPDATE party_mode SET state = ?1, updated_at = ?2 WHERE id = 1",
            rusqlite::params![to.as_str(), now_iso()],
        )?;
        Ok(true)
    })
}

fn audit_party(db: &Db, row: &PartyRow, action: &str, outcome: &str, source: &str) {
    let mut details = BTreeMap::new();
    details.insert("startsAt".to_string(), Some(row.starts_at.clone()));
    details.insert("endsAt".to_string(), Some(row.ends_at.clone()));
    details.insert("source".to_string(), Some(source.to_string()));
    record_audit_event(
        db,
        AuditInput {
            actor_user_id: &row.actor_user_id,
            actor_name: &row.actor_name,
            household_id: Some(&row.household_id),
            household_name: Some(&row.household_name),
            action,
            outcome,
            details,
        },
    );
}

fn is_today_in_tz(dt: DateTime<Utc>, now: DateTime<Utc>, tz: Tz) -> bool {
    dt.with_timezone(&tz).date_naive() == now.with_timezone(&tz).date_naive()
}

pub fn get_party_mode(db: &Db) -> Result<Option<PartyModeView>, AppError> {
    let row = current_row(db)?;
    Ok(to_view(row.as_ref(), Utc::now()))
}

async fn apply_hold(db: &Db, unifi: &UnifiClient, row: &PartyRow, source: &str) {
    let Ok(ends_at) = DateTime::parse_from_rfc3339(&row.ends_at) else {
        let _ = update_state(db, PartyState::Failed);
        return;
    };
    match unifi.hold_gate_open_until(ends_at.with_timezone(&Utc)).await {
        Ok(()) => {
            let _ = update_state(db, PartyState::Active);
            audit_party(db, row, "party.started", "succeeded", source);
        }
        Err(_) => {
            let _ = update_state(db, PartyState::Failed);
            audit_party(db, row, "party.started", "failed", source);
        }
    }
}

async fn release_hold(db: &Db, unifi: &UnifiClient) -> Result<(), AppError> {
    match unifi.end_gate_hold_open().await {
        Ok(()) => {
            update_state(db, PartyState::Cancelled)?;
            Ok(())
        }
        Err(err) => {
            let _ = update_state(db, PartyState::Active);
            Err(err)
        }
    }
}

pub async fn reconcile_party_mode(state: &AppState) -> Result<Option<PartyModeView>, AppError> {
    let Some(row) = current_row(&state.db)? else {
        return Ok(None);
    };
    let now = Utc::now();
    let starts_at = DateTime::parse_from_rfc3339(&row.starts_at)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(now);
    let ends_at = DateTime::parse_from_rfc3339(&row.ends_at)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(now);

    let mut changed = false;

    if ends_at <= now && row.state.is_live() {
        update_state(&state.db, PartyState::Ended)?;
        if matches!(row.state, PartyState::Active | PartyState::Ending) {
            audit_party(&state.db, &row, "party.ended", "succeeded", "controller schedule");
        }
        changed = true;
    } else if row.state == PartyState::Scheduled && starts_at <= now {
        if claim_transition(&state.db, &row.updated_at, PartyState::Scheduled, PartyState::Starting, false)? {
            apply_hold(&state.db, &state.unifi, &row, "scheduler").await;
            changed = true;
        }
    } else if row.state == PartyState::Starting {
        if claim_transition(&state.db, &row.updated_at, PartyState::Starting, PartyState::Starting, true)? {
            apply_hold(&state.db, &state.unifi, &row, "recovery").await;
            changed = true;
        }
    } else if row.state == PartyState::Ending
        && claim_transition(&state.db, &row.updated_at, PartyState::Ending, PartyState::Ending, true)?
    {
        match release_hold(&state.db, &state.unifi).await {
            Ok(()) => audit_party(&state.db, &row, "party.ended", "succeeded", "recovery"),
            Err(_) => audit_party(&state.db, &row, "party.ended", "failed", "recovery"),
        }
        changed = true;
    }

    let view = get_party_mode(&state.db)?;
    if changed {
        state.events.publish(GateyEvent::PartyMode { party: view.clone() });
    }
    Ok(view)
}

pub struct SchedulePartyInput<'a> {
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub household_id: &'a str,
    pub household_name: &'a str,
    pub actor_user_id: &'a str,
    pub actor_name: &'a str,
}

pub async fn schedule_party_mode(
    state: &AppState,
    input: SchedulePartyInput<'_>,
) -> Result<PartyModeView, AppError> {
    let now = Utc::now();
    let tz = state.config.time_zone;
    if !is_today_in_tz(input.starts_at, now, tz) || !is_today_in_tz(input.ends_at, now, tz) {
        return Err(AppError::BadRequest(
            "Party mode can only be scheduled for today.".to_string(),
        ));
    }
    if input.starts_at < now - chrono::Duration::seconds(30) {
        return Err(AppError::BadRequest(
            "Choose a start time that has not passed.".to_string(),
        ));
    }
    if input.ends_at <= input.starts_at {
        return Err(AppError::BadRequest(
            "The closing time must be after the starting time.".to_string(),
        ));
    }

    let starts_iso = input.starts_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let ends_iso = input.ends_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let actor_name: String = input.actor_name.chars().take(160).collect();

    state.db.tx::<_, AppError, _>(|tx| {
        if let Some(existing) = read_row(tx)?
            && existing.state.is_live()
            && DateTime::parse_from_rfc3339(&existing.ends_at)
                .map(|d| d.with_timezone(&Utc) > now)
                .unwrap_or(false)
        {
            return Err(AppError::Conflict(format!(
                "Party mode is already planned by {}.",
                existing.household_name
            )));
        }
        let ts = now_iso();
        tx.execute(
            "INSERT INTO party_mode (
               id, state, starts_at, ends_at, household_id, household_name,
               actor_user_id, actor_name, created_at, updated_at
             ) VALUES (1, 'scheduled', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
             ON CONFLICT(id) DO UPDATE SET
               state = excluded.state, starts_at = excluded.starts_at, ends_at = excluded.ends_at,
               household_id = excluded.household_id, household_name = excluded.household_name,
               actor_user_id = excluded.actor_user_id, actor_name = excluded.actor_name,
               created_at = excluded.created_at, updated_at = excluded.updated_at",
            rusqlite::params![
                starts_iso,
                ends_iso,
                input.household_id,
                input.household_name,
                input.actor_user_id,
                actor_name,
                ts,
            ],
        )?;
        Ok(())
    })?;

    let party = reconcile_party_mode(state).await?;
    let Some(view) = party else {
        return Err(AppError::ServiceUnavailable(
            "UniFi could not hold the gate open until that time. Try an earlier closing time."
                .to_string(),
        ));
    };
    state
        .events
        .publish(GateyEvent::PartyMode { party: Some(view.clone()) });
    Ok(view)
}

/// Atomic phone hold (fixes v1's non-transactional check-then-insert race).
pub async fn start_phone_hold(
    state: &AppState,
    ends_at: DateTime<Utc>,
    household_id: &str,
    household_name: &str,
    actor_user_id: &str,
    actor_name: &str,
) -> Result<(PartyModeView, bool), AppError> {
    let now = Utc::now();
    if ends_at <= now {
        return Err(AppError::BadRequest(
            "The phone hold must end in the future.".to_string(),
        ));
    }

    // Reconcile any expired or stale row first.
    let _ = reconcile_party_mode(state).await;

    let ends_iso = ends_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let ts = now_iso();
    let actor_trimmed: String = actor_name.chars().take(160).collect();

    // Atomic check + claim 'starting' inside a single IMMEDIATE transaction.
    let already_active: Option<PartyModeView> = state.db.tx::<_, AppError, _>(|tx| {
        if let Some(existing) = read_row(tx)? {
            let not_ended = DateTime::parse_from_rfc3339(&existing.ends_at)
                .map(|d| d.with_timezone(&Utc) > now)
                .unwrap_or(false);
            if not_ended && existing.state.is_live() {
                return match existing.state {
                    PartyState::Active | PartyState::Ending => {
                        Ok(to_view(Some(&existing), now))
                    }
                    PartyState::Scheduled => Err(AppError::Conflict(format!(
                        "{} already scheduled party mode.",
                        existing.household_name
                    ))),
                    PartyState::Starting => Err(AppError::Conflict(
                        "Another gate hold is already being processed.".to_string(),
                    )),
                    _ => Ok(None),
                };
            }
        }
        tx.execute(
            "INSERT INTO party_mode (
               id, state, starts_at, ends_at, household_id, household_name,
               actor_user_id, actor_name, created_at, updated_at
             ) VALUES (1, 'starting', ?1, ?2, ?3, ?4, ?5, ?6, ?1, ?1)
             ON CONFLICT(id) DO UPDATE SET
               state = excluded.state, starts_at = excluded.starts_at, ends_at = excluded.ends_at,
               household_id = excluded.household_id, household_name = excluded.household_name,
               actor_user_id = excluded.actor_user_id, actor_name = excluded.actor_name,
               created_at = excluded.created_at, updated_at = excluded.updated_at",
            rusqlite::params![
                ts,
                ends_iso,
                household_id,
                household_name,
                actor_user_id,
                actor_trimmed,
            ],
        )?;
        Ok(None)
    })?;

    if let Some(view) = already_active {
        return Ok((view, true));
    }

    match state.unifi.hold_gate_open_until(ends_at).await {
        Ok(()) => {
            update_state(&state.db, PartyState::Active)?;
            let view = get_party_mode(&state.db)?.ok_or_else(|| {
                AppError::Internal("Gatey did not retain the phone hold.".to_string())
            })?;
            state
                .events
                .publish(GateyEvent::PartyMode { party: Some(view.clone()) });
            Ok((view, false))
        }
        Err(err) => {
            let _ = update_state(&state.db, PartyState::Failed);
            Err(err)
        }
    }
}

pub async fn end_party_mode(
    state: &AppState,
    household_id: Option<&str>,
    is_admin: bool,
) -> Result<PartyModeView, AppError> {
    let Some(party) = reconcile_party_mode(state).await? else {
        return Err(AppError::BadRequest(
            "There is no current party mode to end.".to_string(),
        ));
    };
    if !is_admin && household_id != Some(party.household_id.as_str()) {
        return Err(AppError::Conflict(format!(
            "{} set this party mode, so only their household can end it.",
            party.household_name
        )));
    }

    let Some(row) = current_row(&state.db)? else {
        return Err(AppError::BadRequest(
            "There is no current party mode to end.".to_string(),
        ));
    };
    if row.state == PartyState::Scheduled {
        if !claim_transition(&state.db, &row.updated_at, PartyState::Scheduled, PartyState::Cancelled, false)? {
            return Err(AppError::Conflict(
                "Party mode changed while it was being cancelled. Try again.".to_string(),
            ));
        }
        state.events.publish(GateyEvent::PartyMode { party: None });
        return Ok(party);
    }

    if !claim_transition(&state.db, &row.updated_at, PartyState::Active, PartyState::Ending, false)? {
        return Err(AppError::Conflict(
            "Party mode is already being ended.".to_string(),
        ));
    }

    release_hold(&state.db, &state.unifi).await?;
    state.events.publish(GateyEvent::PartyMode { party: None });
    Ok(party)
}

/// Native in-process reconciler replacing the external systemd party timer.
pub fn spawn_party_reconciler(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(15));
        loop {
            interval.tick().await;
            if let Err(err) = reconcile_party_mode(&state).await {
                tracing::warn!(error = %err, "Party-mode reconciliation failed");
            }
        }
    });
}
