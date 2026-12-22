use std::collections::HashMap;
use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags};

use crate::auth::password::LEGACY_BETTER_AUTH_PREFIX;
use crate::db::{now_iso, Db};

const MANAGED_EMAIL_SUFFIX: &str = "@users.gatey.invalid";
const LEGACY_INITIAL_HOUSEHOLD_ID: &str = "oren-home";

#[derive(Debug, Default)]
pub struct MigrationReport {
    pub households: usize,
    pub users: usize,
    pub gate_codes: usize,
    pub phone_numbers: usize,
    pub shortcut_tokens: usize,
    pub access_events: usize,
    pub actor_links: usize,
    pub service_accounts: usize,
    pub audit_rows: usize,
    pub twilio_attempts: usize,
    pub party_mode: bool,
}

fn table_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |r| r.get(0),
    )
}

fn ms_to_iso(ms: Option<i64>) -> String {
    match ms {
        Some(v) => {
            let secs = v / 1_000;
            let nanos = ((v % 1_000).unsigned_abs() as u32) * 1_000_000;
            DateTime::<Utc>::from_timestamp(secs, nanos)
                .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
                .unwrap_or_else(now_iso)
        }
        None => now_iso(),
    }
}

fn clean_email(email: &str) -> Option<String> {
    let trimmed = email.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.ends_with(MANAGED_EMAIL_SUFFIX) {
        None
    } else {
        Some(trimmed)
    }
}

/// Losslessly migrates a v1 Gatey SQLite database (Drizzle + Better Auth) into a
/// clean v2 Gatey SQLite database. Safe to run repeatedly on a fresh target DB.
pub fn migrate_v1_database(v1_path: &Path, v2_db: &Db) -> anyhow::Result<MigrationReport> {
    let src = Connection::open_with_flags(v1_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut report = MigrationReport::default();

    // 1. Collect source data into memory first so the v2 write is a single atomic transaction.
    let households: Vec<(String, String, String, Option<i64>)> = if table_exists(&src, "organization")? {
        let mut stmt = src.prepare("SELECT id, name, slug, created_at FROM organization")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };

    // Passwords from Better Auth `account` table
    let mut passwords: HashMap<String, String> = HashMap::new();
    if table_exists(&src, "account")? {
        let mut stmt = src.prepare(
            "SELECT user_id, password FROM account WHERE provider_id = 'credential' AND password IS NOT NULL",
        )?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (uid, pw) = row?;
            passwords.insert(uid, pw);
        }
    }

    // Household memberships
    let mut user_households: HashMap<String, String> = HashMap::new();
    if table_exists(&src, "member")? {
        let mut stmt = src.prepare("SELECT user_id, organization_id FROM member ORDER BY created_at ASC")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (uid, oid) = row?;
            user_households.entry(uid).or_insert(oid);
        }
    }

    // UniFi person links & personal PINs
    let mut user_unifi: HashMap<String, String> = HashMap::new();
    if table_exists(&src, "unifi_person_links")? {
        let mut stmt = src.prepare("SELECT user_id, controller_user_id FROM unifi_person_links")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (uid, cid) = row?;
            user_unifi.insert(uid, cid);
        }
    }

    let mut person_pins: HashMap<String, String> = HashMap::new();
    if table_exists(&src, "person_pins")? {
        let mut stmt = src.prepare("SELECT controller_user_id, pin FROM person_pins")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (cid, pin) = row?;
            person_pins.insert(cid, pin);
        }
    }

    struct V1User {
        id: String,
        name: String,
        email: String,
        username: Option<String>,
        role: Option<String>,
        banned: Option<i64>,
        created_at: Option<i64>,
        updated_at: Option<i64>,
    }

    let users: Vec<V1User> = if table_exists(&src, "user")? {
        let mut stmt = src.prepare(
            "SELECT id, name, email, username, role, banned, created_at, updated_at FROM user",
        )?;
        stmt.query_map([], |r| {
            Ok(V1User {
                id: r.get(0)?,
                name: r.get(1)?,
                email: r.get(2)?,
                username: r.get(3)?,
                role: r.get(4)?,
                banned: r.get(5)?,
                created_at: r.get(6)?,
                updated_at: r.get(7)?,
            })
        })?
        .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };

    #[allow(clippy::type_complexity)]
    let gate_codes: Vec<(
        String,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
    )> = if table_exists(&src, "gate_codes")? {
        let mut stmt = src.prepare(
            "SELECT id, household_id, kind, label, pin, starts_at, ends_at, controller_ends_at,
                    controller_visitor_id, state, disabled_at, created_at, updated_at
             FROM gate_codes",
        )?;
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
                r.get(11)?,
                r.get(12)?,
            ))
        })?
        .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };

    #[allow(clippy::type_complexity)]
    let phones: Vec<(String, String, String, String, String, i64, i64, i64, String, String)> =
        if table_exists(&src, "user_phone_numbers")? {
            let mut stmt = src.prepare(
                "SELECT id, user_id, phone_e164, label, notes, enabled, can_open, can_hold_open, created_at, updated_at
                 FROM user_phone_numbers",
            )?;
            stmt.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            })?
            .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };

    #[allow(clippy::type_complexity)]
    let shortcuts: Vec<(String, String, String, i64, Option<i64>, Option<i64>)> =
        if table_exists(&src, "shortcut_connections")? {
            let mut stmt = src.prepare(
                "SELECT id, user_id, token_hash, created_at, last_attempt_at, last_used_at
                 FROM shortcut_connections",
            )?;
            stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })?
            .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };

    #[allow(clippy::type_complexity)]
    let party: Option<(String, String, String, String, String, String, String, String, String)> =
        if table_exists(&src, "party_mode")? {
            let mut stmt = src.prepare(
                "SELECT state, starts_at, ends_at, household_id, household_name,
                        actor_user_id, actor_name, created_at, updated_at
                 FROM party_mode WHERE id = 1",
            )?;
            let mut rows = stmt.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            })?;
            rows.next().transpose()?
        } else {
            None
        };

    #[allow(clippy::type_complexity)]
    let access_events: Vec<(
        String,
        String,
        Option<String>,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        String,
    )> = if table_exists(&src, "unifi_access_events")? {
        let mut stmt = src.prepare(
            "SELECT id, occurred_at, actor_controller_id, actor_type, actor_display_name,
                    credential_provider, event_type, result, display_message, reason,
                    door_id, door_name, activity_resource_id, received_at
             FROM unifi_access_events",
        )?;
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
                r.get(9)?,
                r.get(10)?,
                r.get(11)?,
                r.get(12)?,
                r.get(13)?,
            ))
        })?
        .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };

    #[allow(clippy::type_complexity)]
    let mut actor_links: Vec<(
        String,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        String,
        Option<String>,
    )> = if table_exists(&src, "unifi_actor_links")? {
        let mut stmt = src.prepare(
            "SELECT controller_actor_id, actor_type, subject_type, subject_id,
                    household_id, label, role, linked_at, retired_at
             FROM unifi_actor_links",
        )?;
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        })?
        .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };

    // Fold v1 `visitor_households` into `unifi_actor_links` (role = 'assigned') if not already present.
    if table_exists(&src, "visitor_households")? {
        let mut stmt = src.prepare(
            "SELECT controller_visitor_id, household_id, assigned_at FROM visitor_households",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })? {
            let (vid, hid, assigned_at) = row?;
            if !actor_links.iter().any(|l| l.0 == vid) {
                actor_links.push((
                    vid.clone(),
                    "visitor".to_string(),
                    "visitor".to_string(),
                    vid,
                    Some(hid),
                    String::new(),
                    "assigned".to_string(),
                    assigned_at,
                    None,
                ));
            }
        }
    }

    let service_accounts: Vec<(String, String, String, String, String)> =
        if table_exists(&src, "unifi_service_accounts")? {
            let mut stmt = src.prepare(
                "SELECT controller_user_id, label, marked_at, marked_by_user_id, marked_by_name
                 FROM unifi_service_accounts",
            )?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };

    #[allow(clippy::type_complexity)]
    let sync_state: Option<(String, Option<String>, Option<String>, Option<String>, Option<String>, String)> =
        if table_exists(&src, "unifi_access_sync_state")? {
            let mut stmt = src.prepare(
                "SELECT state, coverage_starts_at, complete_through, last_started_at, last_succeeded_at, last_error
                 FROM unifi_access_sync_state WHERE id = 1",
            )?;
            let mut rows = stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
            })?;
            rows.next().transpose()?
        } else {
            None
        };

    #[allow(clippy::type_complexity)]
    let inv_snap: Option<(String, String, i64, Option<String>, Option<String>, Option<String>, String)> =
        if table_exists(&src, "unifi_inventory_snapshot")? {
            let mut stmt = src.prepare(
                "SELECT users_json, visitors_json, version, last_attempted_at, last_succeeded_at, last_changed_at, last_error
                 FROM unifi_inventory_snapshot WHERE id = 1",
            )?;
            let mut rows = stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })?;
            rows.next().transpose()?
        } else {
            None
        };

    #[allow(clippy::type_complexity)]
    let audits: Vec<(String, String, String, String, Option<String>, Option<String>, String, String, String)> =
        if table_exists(&src, "audit_events")? {
            let mut stmt = src.prepare(
                "SELECT id, occurred_at, actor_user_id, actor_name, household_id, household_name, action, outcome, details
                 FROM audit_events",
            )?;
            stmt.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            })?
            .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };

    #[allow(clippy::type_complexity)]
    let twilio_events: Vec<(String, String, String, String, String, String, Option<String>, Option<String>)> =
        if table_exists(&src, "twilio_events")? {
            let mut stmt = src.prepare(
                "SELECT id, occurred_at, call_sid, caller_e164, event, detail, actor_user_id, household_id
                 FROM twilio_events",
            )?;
            stmt.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })?
            .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };

    #[allow(clippy::type_complexity)]
    let twilio_attempts: Vec<(String, String, String, String, String, String, String, String, String, String, Option<String>, String)> =
        if table_exists(&src, "twilio_action_attempts")? {
            let mut stmt = src.prepare(
                "SELECT id, call_sid, action, caller_e164, actor_user_id, actor_name,
                        household_id, household_name, status, requested_at, completed_at, detail
                 FROM twilio_action_attempts",
            )?;
            stmt.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                ))
            })?
            .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };

    // 2. Write everything into v2 in a single IMMEDIATE transaction.
    v2_db.tx::<_, anyhow::Error, _>(|tx| {
        for (id, name, slug, created_at) in &households {
            let is_protected = i64::from(id == LEGACY_INITIAL_HOUSEHOLD_ID);
            tx.execute(
                "INSERT OR REPLACE INTO households (id, name, slug, is_protected, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![id, name, slug, is_protected, ms_to_iso(*created_at)],
            )?;
            report.households += 1;
        }

        for u in &users {
            let username = u
                .username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase)
                .unwrap_or_else(|| u.email.split('@').next().unwrap_or(&u.id).to_ascii_lowercase());
            let email = clean_email(&u.email);
            let role = if u
                .role
                .as_deref()
                .unwrap_or("")
                .split(',')
                .any(|r| r.trim() == "admin")
            {
                "admin"
            } else {
                "resident"
            };
            let password_hash = passwords
                .get(&u.id)
                .map(|raw| {
                    if raw.starts_with("$argon2") || raw.starts_with(LEGACY_BETTER_AUTH_PREFIX) {
                        raw.clone()
                    } else {
                        format!("{LEGACY_BETTER_AUTH_PREFIX}{raw}")
                    }
                })
                .unwrap_or_else(|| "!unusable".to_string());
            let household_id = user_households.get(&u.id).cloned();
            let unifi_user_id = user_unifi.get(&u.id).cloned();
            let personal_pin = unifi_user_id
                .as_deref()
                .and_then(|cid| person_pins.get(cid))
                .cloned();
            let disabled_at = if u.banned.unwrap_or(0) != 0 {
                Some(now_iso())
            } else {
                None
            };
            tx.execute(
                "INSERT OR REPLACE INTO users (
                   id, household_id, username, name, email, password_hash, role,
                   unifi_user_id, personal_pin, disabled_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                rusqlite::params![
                    u.id,
                    household_id,
                    username,
                    u.name,
                    email,
                    password_hash,
                    role,
                    unifi_user_id,
                    personal_pin,
                    disabled_at,
                    ms_to_iso(u.created_at),
                    ms_to_iso(u.updated_at),
                ],
            )?;
            report.users += 1;
        }

        for (
            id,
            household_id,
            kind,
            label,
            pin,
            starts_at,
            ends_at,
            controller_ends_at,
            visitor_id,
            state,
            disabled_at,
            created_at,
            updated_at,
        ) in &gate_codes
        {
            let eff_disabled = if state == "disabled" {
                disabled_at.clone().or_else(|| Some(updated_at.clone()))
            } else {
                None
            };
            tx.execute(
                "INSERT OR REPLACE INTO gate_codes (
                   id, household_id, kind, label, pin, starts_at, ends_at,
                   controller_ends_at, unifi_visitor_id, disabled_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                rusqlite::params![
                    id,
                    household_id,
                    kind,
                    label,
                    pin,
                    starts_at,
                    ends_at,
                    controller_ends_at,
                    visitor_id,
                    eff_disabled,
                    created_at,
                    updated_at,
                ],
            )?;
            report.gate_codes += 1;
        }

        for (id, user_id, phone_e164, label, notes, enabled, can_open, can_hold_open, created_at, updated_at) in &phones {
            tx.execute(
                "INSERT OR REPLACE INTO phone_numbers (
                   id, user_id, phone_e164, label, notes, enabled, can_open, can_hold_open, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                rusqlite::params![
                    id,
                    user_id,
                    phone_e164,
                    label,
                    notes,
                    i64::from(*enabled != 0),
                    i64::from(*can_open != 0),
                    i64::from(*can_hold_open != 0),
                    created_at,
                    updated_at,
                ],
            )?;
            report.phone_numbers += 1;
        }

        for (id, user_id, token_hash, created_at, last_attempt_at, last_used_at) in &shortcuts {
            tx.execute(
                "INSERT OR REPLACE INTO api_tokens (
                   id, user_id, name, kind, scopes, token_hash, cooldown_secs,
                   last_attempt_at, last_used_at, revoked_at, created_at
                 ) VALUES (?1, ?2, 'iPhone Arrival Shortcut', 'shortcut', 'gate:open', ?3, 30, ?4, ?5, NULL, ?6)",
                rusqlite::params![
                    id,
                    user_id,
                    token_hash,
                    last_attempt_at,
                    last_used_at,
                    ms_to_iso(Some(*created_at)),
                ],
            )?;
            report.shortcut_tokens += 1;
        }

        if let Some((state, starts_at, ends_at, hid, hname, aid, aname, created_at, updated_at)) = &party {
            tx.execute(
                "INSERT OR REPLACE INTO party_mode (
                   id, state, starts_at, ends_at, household_id, household_name,
                   actor_user_id, actor_name, created_at, updated_at
                 ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![state, starts_at, ends_at, hid, hname, aid, aname, created_at, updated_at],
            )?;
            report.party_mode = true;
        }

        for e in &access_events {
            tx.execute(
                "INSERT OR REPLACE INTO unifi_access_events (
                   id, occurred_at, actor_controller_id, actor_type, actor_display_name,
                   credential_provider, event_type, result, display_message, reason,
                   door_id, door_name, activity_resource_id, received_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                rusqlite::params![
                    e.0, e.1, e.2, e.3, e.4, e.5, e.6, e.7, e.8, e.9, e.10, e.11, e.12, e.13
                ],
            )?;
            report.access_events += 1;
        }

        for l in &actor_links {
            tx.execute(
                "INSERT OR REPLACE INTO unifi_actor_links (
                   controller_actor_id, actor_type, subject_type, subject_id,
                   household_id, label, role, linked_at, retired_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![l.0, l.1, l.2, l.3, l.4, l.5, l.6, l.7, l.8],
            )?;
            report.actor_links += 1;
        }

        for s in &service_accounts {
            tx.execute(
                "INSERT OR REPLACE INTO unifi_service_accounts (
                   controller_user_id, label, marked_at, marked_by_user_id, marked_by_name
                 ) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![s.0, s.1, s.2, s.3, s.4],
            )?;
            report.service_accounts += 1;
        }

        if sync_state.is_some() || inv_snap.is_some() {
            let (acc_state, cov, thru, a_start, a_ok, a_err) = sync_state.unwrap_or_else(|| {
                ("idle".to_string(), None, None, None, None, String::new())
            });
            let (u_json, v_json, ver, i_att, i_ok, i_chg, i_err) = inv_snap.unwrap_or_else(|| {
                ("[]".to_string(), "[]".to_string(), 0, None, None, None, String::new())
            });
            tx.execute(
                "INSERT OR REPLACE INTO unifi_sync_state (
                   id, access_state, coverage_starts_at, complete_through,
                   access_last_started_at, access_last_succeeded_at, access_last_error,
                   inventory_users_json, inventory_visitors_json, inventory_version,
                   inventory_last_attempted_at, inventory_last_succeeded_at, inventory_last_changed_at,
                   inventory_last_error, updated_at
                 ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                rusqlite::params![
                    acc_state, cov, thru, a_start, a_ok, a_err,
                    u_json, v_json, ver, i_att, i_ok, i_chg, i_err,
                    now_iso(),
                ],
            )?;
        }

        for a in &audits {
            tx.execute(
                "INSERT OR REPLACE INTO audit_log (
                   id, occurred_at, category, actor_user_id, actor_name,
                   household_id, household_name, action, outcome, details_json
                 ) VALUES (?1, ?2, 'audit', ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8],
            )?;
            report.audit_rows += 1;
        }

        for t in &twilio_events {
            tx.execute(
                "INSERT OR REPLACE INTO audit_log (
                   id, occurred_at, category, actor_user_id, household_id,
                   action, outcome, call_sid, caller_e164, detail
                 ) VALUES (?1, ?2, 'twilio', ?3, ?4, ?5, 'info', ?6, ?7, ?8)",
                rusqlite::params![t.0, t.1, t.6, t.7, t.4, t.2, t.3, t.5],
            )?;
            report.audit_rows += 1;
        }

        for a in &twilio_attempts {
            tx.execute(
                "INSERT OR REPLACE INTO twilio_call_actions (
                   id, call_sid, action, caller_e164, actor_user_id, actor_name,
                   household_id, household_name, status, requested_at, completed_at, detail
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                rusqlite::params![a.0, a.1, a.2, a.3, a.4, a.5, a.6, a.7, a.8, a.9, a.10, a.11],
            )?;
            report.twilio_attempts += 1;
        }

        Ok(())
    })?;

    Ok(report)
}
