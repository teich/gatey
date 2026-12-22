use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::OptionalExtension;
use serde::Serialize;
use ts_rs::TS;

use crate::db::{now_iso, Db};
use crate::domain::events::GateyEvent;
use crate::domain::gate_codes::active_gate_codes_all;
use crate::error::AppError;
use crate::unifi::users::UserInventoryItem;
use crate::unifi::visitors::VisitorInventoryItem;
use crate::AppState;

const PAGE_SIZE: u32 = 100;
const OVERLAP_SECS: i64 = 10 * 60;
const USAGE_WINDOW_DAYS: i64 = 90;
const WEEK_BUCKETS: usize = 8;
const INVENTORY_COOLDOWN_SECS: i64 = 30;

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AccessUsageSummary {
    pub use_count: u32,
    #[ts(type = "number")]
    pub usage_window_days: i64,
    pub last_used_at: Option<String>,
    pub weekly_uses: Vec<u32>,
    pub known: bool,
    pub coverage_starts_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AccessSyncStatus {
    pub state: String,
    pub coverage_starts_at: Option<String>,
    pub complete_through: Option<String>,
    pub last_started_at: Option<String>,
    pub last_succeeded_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AccessActivityItem {
    pub id: String,
    pub occurred_at: String,
    pub actor_id: Option<String>,
    pub actor_name: String,
    pub actor_type: String,
    pub actor_kind: String,
    pub household_name: Option<String>,
    pub subject_label: Option<String>,
    pub subject_type: Option<String>,
    pub credential_provider: String,
    pub result: String,
    pub display_message: String,
    pub reason: String,
    pub door_name: String,
    pub attributable: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AccessActivityTotals {
    #[ts(type = "number")]
    pub window_days: i64,
    #[ts(type = "number")]
    pub total: i64,
    #[ts(type = "number")]
    pub granted: i64,
    #[ts(type = "number")]
    pub blocked: i64,
    #[ts(type = "number")]
    pub pin_uses: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct InventorySnapshot {
    pub users: Vec<UserInventoryItem>,
    pub visitors: Vec<VisitorInventoryItem>,
    #[ts(type = "number")]
    pub version: i64,
    pub last_succeeded_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct DriftItem {
    pub kind: String,
    pub id: String,
    pub label: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct SyncResult {
    pub imported: usize,
    pub total: u32,
    pub complete_through: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct InventoryRefreshResult {
    pub changed: bool,
    pub users_changed: bool,
    pub visitors_changed: bool,
    pub recovered: bool,
    #[ts(type = "number")]
    pub version: i64,
    pub skipped: bool,
}

fn ensure_sync_row(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO unifi_sync_state (id, updated_at) VALUES (1, ?1)",
        [now_iso()],
    )?;
    Ok(())
}

pub fn get_access_sync_status(db: &Db) -> Result<AccessSyncStatus, AppError> {
    db.with(|conn| {
        let row = conn
            .query_row(
                "SELECT access_state, coverage_starts_at, complete_through,
                        access_last_started_at, access_last_succeeded_at, access_last_error
                 FROM unifi_sync_state WHERE id = 1",
                [],
                |r| {
                    let err: String = r.get(5)?;
                    Ok(AccessSyncStatus {
                        state: r.get(0)?,
                        coverage_starts_at: r.get(1)?,
                        complete_through: r.get(2)?,
                        last_started_at: r.get(3)?,
                        last_succeeded_at: r.get(4)?,
                        last_error: (!err.is_empty()).then_some(err),
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or(AccessSyncStatus {
            state: "idle".to_string(),
            coverage_starts_at: None,
            complete_through: None,
            last_started_at: None,
            last_succeeded_at: None,
            last_error: None,
        }))
    })
    .map_err(AppError::from)
}

pub fn get_inventory_snapshot(db: &Db) -> Result<InventorySnapshot, AppError> {
    db.with(|conn| {
        let row = conn
            .query_row(
                "SELECT inventory_users_json, inventory_visitors_json, inventory_version,
                        inventory_last_succeeded_at, inventory_last_error
                 FROM unifi_sync_state WHERE id = 1",
                [],
                |r| {
                    let u_json: String = r.get(0)?;
                    let v_json: String = r.get(1)?;
                    let err: String = r.get(4)?;
                    Ok(InventorySnapshot {
                        users: serde_json::from_str(&u_json).unwrap_or_default(),
                        visitors: serde_json::from_str(&v_json).unwrap_or_default(),
                        version: r.get(2)?,
                        last_succeeded_at: r.get(3)?,
                        last_error: (!err.is_empty()).then_some(err),
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or(InventorySnapshot {
            users: Vec::new(),
            visitors: Vec::new(),
            version: 0,
            last_succeeded_at: None,
            last_error: None,
        }))
    })
    .map_err(AppError::from)
}

/// Detects drift between active Gatey-managed codes/users and the latest UniFi inventory snapshot.
pub fn detect_unifi_drift(db: &Db, snapshot: &InventorySnapshot) -> Result<Vec<DriftItem>, AppError> {
    if snapshot.last_succeeded_at.is_none() {
        return Ok(Vec::new());
    }
    let mut drifts = Vec::new();
    let visitors_by_id: HashMap<&str, &VisitorInventoryItem> = snapshot
        .visitors
        .iter()
        .map(|v| (v.id.as_str(), v))
        .collect();
    let users_by_id: HashSet<&str> = snapshot.users.iter().map(|u| u.id.as_str()).collect();
    let now = Utc::now();

    for (_hid, code) in active_gate_codes_all(db)? {
        if let Some(ends_at) = code.ends_at.as_deref()
            && let Ok(dt) = DateTime::parse_from_rfc3339(ends_at)
            && dt.with_timezone(&Utc) < now
        {
            continue;
        }
        match visitors_by_id.get(code.unifi_visitor_id.as_str()) {
            None => drifts.push(DriftItem {
                kind: "gate_code".to_string(),
                id: code.id,
                label: code.label,
                message: "Managed gate code visitor is missing in UniFi.".to_string(),
            }),
            Some(v) => {
                let st = v.status.to_ascii_uppercase();
                if matches!(st.as_str(), "CANCELLED" | "REVOKED" | "EXPIRED") {
                    drifts.push(DriftItem {
                        kind: "gate_code".to_string(),
                        id: code.id,
                        label: code.label,
                        message: format!("UniFi visitor is {}, but code is still active in Gatey.", v.status),
                    });
                } else if !v.has_pin {
                    drifts.push(DriftItem {
                        kind: "gate_code".to_string(),
                        id: code.id,
                        label: code.label,
                        message: "UniFi visitor no longer has a PIN assigned.".to_string(),
                    });
                }
            }
        }
    }

    let linked_users: Vec<(String, String, String)> = db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, unifi_user_id FROM users WHERE unifi_user_id IS NOT NULL AND disabled_at IS NULL",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()
    })?;
    for (uid, name, unifi_id) in linked_users {
        if !users_by_id.contains(unifi_id.as_str()) {
            drifts.push(DriftItem {
                kind: "person".to_string(),
                id: uid,
                label: name,
                message: "Linked UniFi person was not found in UniFi inventory.".to_string(),
            });
        }
    }

    Ok(drifts)
}

pub async fn refresh_unifi_inventory(
    state: &AppState,
    force: bool,
) -> Result<InventoryRefreshResult, AppError> {
    let _guard = state.inventory_lock.lock().await;

    let prev_meta: Option<(Option<String>, i64)> = state.db.with(|conn| {
        conn.query_row(
            "SELECT inventory_last_attempted_at, inventory_version FROM unifi_sync_state WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
    })?;

    if !force
        && let Some((Some(last_att), ver)) = &prev_meta
        && let Ok(dt) = DateTime::parse_from_rfc3339(last_att)
        && Utc::now().signed_duration_since(dt.with_timezone(&Utc)).num_seconds()
            < INVENTORY_COOLDOWN_SECS
    {
        return Ok(InventoryRefreshResult {
            changed: false,
            users_changed: false,
            visitors_changed: false,
            recovered: false,
            version: *ver,
            skipped: true,
        });
    }

    let attempted_at = now_iso();
    let fetch_res = tokio::try_join!(
        state.unifi.list_visitor_inventory(),
        state.unifi.list_user_inventory(),
    );

    match fetch_res {
        Ok((visitors, users)) => {
            let users_json = serde_json::to_string(&users).unwrap_or_else(|_| "[]".to_string());
            let visitors_json =
                serde_json::to_string(&visitors).unwrap_or_else(|_| "[]".to_string());

            let res = state.db.tx::<_, AppError, _>(|tx| {
                ensure_sync_row(tx)?;
                let (prev_u, prev_v, prev_ver, prev_changed, prev_err): (
                    String,
                    String,
                    i64,
                    Option<String>,
                    String,
                ) = tx.query_row(
                    "SELECT inventory_users_json, inventory_visitors_json, inventory_version,
                            inventory_last_changed_at, inventory_last_error
                     FROM unifi_sync_state WHERE id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )?;
                let users_changed = prev_u != users_json;
                let visitors_changed = prev_v != visitors_json;
                let changed = users_changed || visitors_changed;
                let recovered = !prev_err.is_empty();
                let version = prev_ver + i64::from(changed);
                let last_changed = if changed {
                    Some(attempted_at.clone())
                } else {
                    prev_changed
                };
                tx.execute(
                    "UPDATE unifi_sync_state
                     SET inventory_users_json = ?1, inventory_visitors_json = ?2,
                         inventory_version = ?3, inventory_last_attempted_at = ?4,
                         inventory_last_succeeded_at = ?4, inventory_last_changed_at = ?5,
                         inventory_last_error = '', updated_at = ?4
                     WHERE id = 1",
                    rusqlite::params![users_json, visitors_json, version, attempted_at, last_changed],
                )?;
                Ok(InventoryRefreshResult {
                    changed,
                    users_changed,
                    visitors_changed,
                    recovered,
                    version,
                    skipped: false,
                })
            })?;

            if res.changed {
                state
                    .events
                    .publish(GateyEvent::InventoryChanged { version: res.version });
            }
            Ok(res)
        }
        Err(err) => {
            let msg: String = err.to_string().chars().take(500).collect();
            let _ = state.db.tx::<_, rusqlite::Error, _>(|tx| {
                ensure_sync_row(tx)?;
                tx.execute(
                    "UPDATE unifi_sync_state
                     SET inventory_last_attempted_at = ?1, inventory_last_error = ?2, updated_at = ?1
                     WHERE id = 1",
                    rusqlite::params![attempted_at, msg],
                )?;
                Ok(())
            });
            Err(err)
        }
    }
}

pub async fn sync_access_history(state: &AppState) -> Result<SyncResult, AppError> {
    let _guard = state.access_sync_lock.lock().await;

    let started = Utc::now();
    let started_iso = started.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let prev = get_access_sync_status(&state.db)?;

    let since = prev
        .complete_through
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc) - chrono::Duration::seconds(OVERLAP_SECS))
        .unwrap_or_else(|| {
            DateTime::parse_from_rfc3339(&state.config.access_history_start)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| {
                    DateTime::parse_from_rfc3339("2020-01-01T00:00:00.000Z")
                        .unwrap()
                        .with_timezone(&Utc)
                })
        });

    state.db.tx::<_, AppError, _>(|tx| {
        ensure_sync_row(tx)?;
        tx.execute(
            "UPDATE unifi_sync_state
             SET access_state = 'running', access_last_started_at = ?1, access_last_error = '', updated_at = ?1
             WHERE id = 1",
            [&started_iso],
        )?;
        Ok(())
    })?;

    let sync_res: Result<SyncResult, AppError> = async {
        let gate = state.unifi.configured_gate_identity().await?;
        let mut page_num: u32 = 1;
        let mut total: u32;
        let mut imported: usize = 0;
        let mut earliest: Option<String> = None;

        loop {
            let page = state
                .unifi
                .fetch_access_log_page(since.timestamp(), started.timestamp(), page_num, PAGE_SIZE)
                .await?;
            total = page.total;
            let received_at = now_iso();

            let mut batch = Vec::new();
            for log in page.hits {
                let Some(id) = log._id.clone().filter(|s| !s.is_empty()) else {
                    continue;
                };
                let Some(occurred_at) = log.occurred_at_iso() else {
                    continue;
                };
                let Some(src) = log._source else {
                    continue;
                };
                let Some(ev) = src.event else {
                    continue;
                };
                if ev.event_type.as_deref() != Some("access.door.unlock") {
                    continue;
                }
                let targets = src.target.unwrap_or_default();
                let Some(door) = targets
                    .iter()
                    .find(|t| t.target_type.as_deref() == Some("door") && t.id.as_deref() == Some(&gate.id))
                else {
                    continue;
                };
                if earliest.as_ref().is_none_or(|e| occurred_at < *e) {
                    earliest = Some(occurred_at.clone());
                }
                let activity_res_id = targets
                    .iter()
                    .find(|t| t.target_type.as_deref() == Some("activities_resource"))
                    .and_then(|t| t.id.clone());
                let actor = src.actor;
                let actor_id = actor.as_ref().and_then(|a| a.id.clone());
                let actor_type = actor
                    .as_ref()
                    .and_then(|a| a.actor_type.clone())
                    .unwrap_or_default();
                let actor_name = actor
                    .as_ref()
                    .and_then(|a| a.display_name.clone().or_else(|| a.alternate_name.clone()))
                    .unwrap_or_default();
                let cred_provider = src
                    .authentication
                    .and_then(|a| a.credential_provider)
                    .unwrap_or_default();

                batch.push((
                    id,
                    occurred_at,
                    actor_id,
                    actor_type,
                    actor_name,
                    cred_provider,
                    "access.door.unlock".to_string(),
                    ev.result.unwrap_or_default(),
                    ev.display_message.unwrap_or_default(),
                    ev.reason.unwrap_or_default(),
                    door.id.clone().unwrap_or_else(|| gate.id.clone()),
                    door.display_name.clone().unwrap_or_else(|| gate.name.clone()),
                    activity_res_id,
                    received_at.clone(),
                ));
            }

            let count = batch.len();
            state.db.tx::<_, AppError, _>(|tx| {
                for r in batch {
                    tx.execute(
                        "INSERT INTO unifi_access_events (
                           id, occurred_at, actor_controller_id, actor_type, actor_display_name,
                           credential_provider, event_type, result, display_message, reason,
                           door_id, door_name, activity_resource_id, received_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                         ON CONFLICT(id) DO UPDATE SET
                           occurred_at = excluded.occurred_at,
                           actor_controller_id = excluded.actor_controller_id,
                           actor_type = excluded.actor_type,
                           actor_display_name = excluded.actor_display_name,
                           credential_provider = excluded.credential_provider,
                           result = excluded.result,
                           display_message = excluded.display_message,
                           reason = excluded.reason,
                           door_id = excluded.door_id,
                           door_name = excluded.door_name,
                           activity_resource_id = excluded.activity_resource_id,
                           received_at = excluded.received_at",
                        rusqlite::params![
                            r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7, r.8, r.9, r.10, r.11, r.12, r.13
                        ],
                    )?;
                }
                Ok(())
            })?;

            imported += count;
            if page_num * PAGE_SIZE >= total {
                break;
            }
            page_num += 1;
            if page_num > 500 {
                break;
            }
        }

        let coverage = match (prev.coverage_starts_at, earliest) {
            (Some(a), Some(b)) => Some(if a < b { a } else { b }),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let done_iso = now_iso();
        state.db.tx::<_, AppError, _>(|tx| {
            ensure_sync_row(tx)?;
            tx.execute(
                "UPDATE unifi_sync_state
                 SET access_state = 'succeeded', coverage_starts_at = ?1, complete_through = ?2,
                     access_last_succeeded_at = ?3, access_last_error = '', updated_at = ?3
                 WHERE id = 1",
                rusqlite::params![coverage, started_iso, done_iso],
            )?;
            Ok(())
        })?;

        Ok(SyncResult {
            imported,
            total,
            complete_through: started_iso,
        })
    }
    .await;

    if let Err(ref err) = sync_res {
        let msg: String = err.to_string().chars().take(500).collect();
        let _ = state.db.tx::<_, rusqlite::Error, _>(|tx| {
            ensure_sync_row(tx)?;
            tx.execute(
                "UPDATE unifi_sync_state
                 SET access_state = 'failed', access_last_error = ?1, updated_at = ?2
                 WHERE id = 1",
                rusqlite::params![msg, now_iso()],
            )?;
            Ok(())
        });
    }

    sync_res
}

fn summarize_usage(
    status: &AccessSyncStatus,
    rows: &[(String, String)],
    keys: &[String],
    window_days: i64,
) -> HashMap<String, AccessUsageSummary> {
    let known = status.last_succeeded_at.is_some();
    let mut result: HashMap<String, AccessUsageSummary> = keys
        .iter()
        .map(|k| {
            (
                k.clone(),
                AccessUsageSummary {
                    use_count: 0,
                    usage_window_days: window_days,
                    last_used_at: None,
                    weekly_uses: vec![0; WEEK_BUCKETS],
                    known,
                    coverage_starts_at: status.coverage_starts_at.clone(),
                },
            )
        })
        .collect();

    let weekly_start_ms =
        Utc::now().timestamp_millis() - (WEEK_BUCKETS as i64) * 7 * 86_400_000;
    for (key, occurred_at) in rows {
        let Some(summary) = result.get_mut(key) else {
            continue;
        };
        summary.use_count += 1;
        if summary
            .last_used_at
            .as_ref()
            .is_none_or(|prev| occurred_at > prev)
        {
            summary.last_used_at = Some(occurred_at.clone());
        }
        if let Ok(dt) = DateTime::parse_from_rfc3339(occurred_at) {
            let ms = dt.timestamp_millis();
            if ms >= weekly_start_ms {
                let idx = ((ms - weekly_start_ms) / (7 * 86_400_000)) as usize;
                let clamped = idx.min(WEEK_BUCKETS - 1);
                summary.weekly_uses[clamped] += 1;
            }
        }
    }
    result
}

pub fn list_gate_code_usage_summaries(
    db: &Db,
    household_id: &str,
) -> Result<HashMap<String, AccessUsageSummary>, AppError> {
    let status = get_access_sync_status(db)?;
    let code_ids: Vec<String> = db.with(|conn| {
        let mut stmt = conn.prepare("SELECT id FROM gate_codes WHERE household_id = ?1")?;
        stmt.query_map([household_id], |r| r.get(0))?
            .collect::<Result<_, _>>()
    })?;
    if code_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let since = (Utc::now() - chrono::Duration::days(USAGE_WINDOW_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let rows: Vec<(String, String)> = db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT l.subject_id, e.occurred_at
             FROM unifi_actor_links l
             JOIN unifi_access_events e ON e.actor_controller_id = l.controller_actor_id
             WHERE l.subject_type = 'gate_code'
               AND l.household_id = ?1
               AND e.event_type = 'access.door.unlock'
               AND e.result = 'ACCESS'
               AND e.credential_provider = 'PIN_CODE'
               AND e.occurred_at >= ?2
             ORDER BY e.occurred_at DESC",
        )?;
        stmt.query_map(rusqlite::params![household_id, since], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<Result<_, _>>()
    })?;
    Ok(summarize_usage(&status, &rows, &code_ids, USAGE_WINDOW_DAYS))
}

pub fn list_actor_usage_summaries(
    db: &Db,
    actor_ids: &[String],
) -> Result<HashMap<String, AccessUsageSummary>, AppError> {
    let unique: Vec<String> = actor_ids
        .iter()
        .filter(|s| !s.is_empty())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }
    let status = get_access_sync_status(db)?;
    let since = (Utc::now() - chrono::Duration::days(USAGE_WINDOW_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let placeholders = unique.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT COALESCE(cur.controller_actor_id, e.actor_controller_id) AS k, e.occurred_at
         FROM unifi_access_events e
         LEFT JOIN unifi_actor_links hist ON hist.controller_actor_id = e.actor_controller_id
         LEFT JOIN unifi_actor_links cur
           ON cur.subject_type = hist.subject_type
          AND cur.subject_id = hist.subject_id
          AND cur.role = 'current'
         WHERE COALESCE(cur.controller_actor_id, e.actor_controller_id) IN ({placeholders})
           AND e.event_type = 'access.door.unlock'
           AND e.result = 'ACCESS'
           AND e.credential_provider = 'PIN_CODE'
           AND e.occurred_at >= ?
         ORDER BY e.occurred_at DESC"
    );

    let rows: Vec<(String, String)> = db.with(|conn| {
        let mut stmt = conn.prepare(&sql)?;
        let mut params: Vec<&dyn rusqlite::ToSql> =
            unique.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        params.push(&since);
        stmt.query_map(params.as_slice(), |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()
    })?;
    Ok(summarize_usage(&status, &rows, &unique, USAGE_WINDOW_DAYS))
}

pub fn list_access_activity(db: &Db, limit: usize) -> Result<Vec<AccessActivityItem>, AppError> {
    let safe_limit = limit.clamp(1, 500) as i64;
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT e.id, e.occurred_at, e.actor_controller_id, e.actor_display_name, e.actor_type,
                    e.credential_provider, e.result, e.display_message, e.reason, e.door_name,
                    l.subject_type, l.label,
                    COALESCE(sa.label, (
                      SELECT msa.label FROM unifi_service_accounts msa
                      WHERE e.actor_type = 'open_api'
                        AND lower(trim(msa.label)) = lower(trim(e.actor_display_name))
                      LIMIT 1
                    )) AS service_account_label,
                    u.id AS person_user_id,
                    COALESCE(lh.name, uh.name) AS household_name
             FROM unifi_access_events e
             LEFT JOIN unifi_actor_links l ON l.controller_actor_id = e.actor_controller_id
             LEFT JOIN unifi_service_accounts sa ON sa.controller_user_id = e.actor_controller_id
             LEFT JOIN households lh ON lh.id = l.household_id
             LEFT JOIN users u ON u.unifi_user_id = e.actor_controller_id OR u.id = e.actor_controller_id
             LEFT JOIN households uh ON uh.id = u.household_id
             ORDER BY e.occurred_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map([safe_limit], |r| {
                let actor_id: Option<String> = r.get(2)?;
                let actor_display: String = r.get(3)?;
                let actor_type: String = r.get(4)?;
                let subject_type: Option<String> = r.get(10)?;
                let subject_label: Option<String> = r.get(11)?;
                let service_label: Option<String> = r.get(12)?;
                let person_user_id: Option<String> = r.get(13)?;
                let household_name: Option<String> = r.get(14)?;

                let actor_kind = if service_label.is_some() {
                    "service_account"
                } else if matches!(subject_type.as_deref(), Some("gate_code" | "credential")) {
                    "managed_code"
                } else if person_user_id.is_some() {
                    "person"
                } else if subject_type.as_deref() == Some("visitor") || actor_type == "visitor" {
                    "visitor"
                } else {
                    "other"
                };

                let actor_name = subject_label
                    .clone()
                    .filter(|s| !s.is_empty())
                    .or_else(|| service_label.clone())
                    .or_else(|| (!actor_display.is_empty()).then_some(actor_display))
                    .unwrap_or_else(|| "Unknown".to_string());

                let attributable = subject_label.as_deref().is_some_and(|s| !s.is_empty())
                    || person_user_id.is_some()
                    || household_name.is_some()
                    || service_label.is_some();

                let door_name: String = r.get(9)?;
                Ok(AccessActivityItem {
                    id: r.get(0)?,
                    occurred_at: r.get(1)?,
                    actor_id,
                    actor_name,
                    actor_type,
                    actor_kind: actor_kind.to_string(),
                    household_name,
                    subject_label: subject_label.filter(|s| !s.is_empty()),
                    subject_type,
                    credential_provider: r.get(5)?,
                    result: r.get(6)?,
                    display_message: r.get(7)?,
                    reason: r.get(8)?,
                    door_name: if door_name.is_empty() {
                        "Gate".to_string()
                    } else {
                        door_name
                    },
                    attributable,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .map_err(AppError::from)
}

pub fn access_activity_totals(db: &Db, window_days: i64) -> Result<AccessActivityTotals, AppError> {
    let since = (Utc::now() - chrono::Duration::days(window_days))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    db.with(|conn| {
        conn.query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(CASE WHEN result = 'ACCESS' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN result = 'BLOCKED' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN result = 'ACCESS' AND credential_provider = 'PIN_CODE' THEN 1 ELSE 0 END), 0)
             FROM unifi_access_events WHERE occurred_at >= ?1",
            [since],
            |r| {
                Ok(AccessActivityTotals {
                    window_days,
                    total: r.get(0)?,
                    granted: r.get(1)?,
                    blocked: r.get(2)?,
                    pin_uses: r.get(3)?,
                })
            },
        )
    })
    .map_err(AppError::from)
}

/// Native background loop replacing the external systemd access-history timer,
/// plus periodic inventory refresh for drift visibility.
pub fn spawn_unifi_sync_loops(state: Arc<AppState>) {
    tokio::spawn(async move {
        // Wait briefly on boot before first sync.
        tokio::time::sleep(Duration::from_secs(5)).await;
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            if state.config.unifi_base_url.is_none() {
                continue;
            }
            if let Err(err) = sync_access_history(&state).await {
                tracing::warn!(error = %err, "Periodic UniFi access-history sync failed");
            }
            if let Err(err) = refresh_unifi_inventory(&state, false).await {
                tracing::warn!(error = %err, "Periodic UniFi inventory refresh failed");
            }
        }
    });
}
