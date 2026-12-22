use std::collections::{HashMap, HashSet};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

use crate::auth::password::hash_password;
use crate::auth::require_active_resident_by_id;
use crate::db::{now_iso, Db};
use crate::domain::{clean_text, normalize_e164, optional_email, slug_from};
use crate::error::AppError;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct PhoneAccess {
    pub id: String,
    pub user_id: String,
    pub phone_e164: String,
    pub label: String,
    pub notes: String,
    pub enabled: bool,
    pub can_open: bool,
    pub can_hold_open: bool,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct PhoneAccessInput {
    pub id: Option<String>,
    pub phone_e164: String,
    pub label: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub can_open: bool,
    #[serde(default)]
    pub can_hold_open: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct AuthorizedPhoneCaller {
    pub user_id: String,
    pub user_name: String,
    pub household_id: String,
    pub household_name: String,
    pub phone_e164: String,
    pub can_open: bool,
    pub can_hold_open: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct HouseholdMember {
    pub id: String,
    pub user_id: String,
    pub name: String,
    pub email: Option<String>,
    pub username: String,
    pub role: String,
    pub controller_user_id: Option<String>,
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct HouseholdHomeCode {
    pub id: String,
    pub pin: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct HouseholdAdminRecord {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub is_protected: bool,
    pub members: Vec<HouseholdMember>,
    #[ts(type = "number")]
    pub visitor_count: i64,
    pub gate_code: Option<HouseholdHomeCode>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct PersonLink {
    pub controller_user_id: String,
    pub user_id: String,
    pub account_name: String,
    pub email: Option<String>,
    pub username: String,
    pub household_id: Option<String>,
    pub household_name: Option<String>,
    pub personal_pin: Option<String>,
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AssignableAccount {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub username: String,
    pub household_id: Option<String>,
    pub household_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct ServiceAccount {
    pub controller_user_id: String,
    pub label: String,
    pub marked_at: String,
    pub marked_by_user_id: String,
    pub marked_by_name: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct HouseholdPermanentCode {
    pub id: String,
    pub label: String,
    pub pin: String,
}

// --- Households ---

pub fn list_households(db: &Db) -> Result<Vec<HouseholdAdminRecord>, AppError> {
    db.with(|conn| {
        let mut h_stmt = conn.prepare(
            "SELECT id, name, slug, is_protected FROM households ORDER BY name COLLATE NOCASE, created_at ASC",
        )?;
        let households: Vec<(String, String, String, bool)> = h_stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0)))?
            .collect::<Result<_, _>>()?;

        let mut m_stmt = conn.prepare(
            "SELECT id, household_id, name, email, username, role, unifi_user_id, disabled_at
             FROM users
             WHERE household_id IS NOT NULL
             ORDER BY name COLLATE NOCASE, username COLLATE NOCASE",
        )?;
        let mut members_by_h: HashMap<String, Vec<HouseholdMember>> = HashMap::new();
        for row in m_stmt.query_map([], |r| {
            let uid: String = r.get(0)?;
            let hid: String = r.get(1)?;
            let disabled: Option<String> = r.get(7)?;
            Ok((
                hid,
                HouseholdMember {
                    id: uid.clone(),
                    user_id: uid,
                    name: r.get(2)?,
                    email: r.get(3)?,
                    username: r.get(4)?,
                    role: r.get(5)?,
                    controller_user_id: r.get(6)?,
                    disabled: disabled.is_some(),
                },
            ))
        })? {
            let (hid, m) = row?;
            members_by_h.entry(hid).or_default().push(m);
        }

        let mut v_stmt = conn.prepare(
            "SELECT household_id, COUNT(*)
             FROM unifi_actor_links
             WHERE household_id IS NOT NULL
               AND actor_type = 'visitor'
               AND role IN ('current', 'assigned')
               AND NOT EXISTS (
                 SELECT 1 FROM gate_codes gc
                 WHERE gc.unifi_visitor_id = unifi_actor_links.controller_actor_id
                   AND gc.kind = 'home'
                   AND gc.disabled_at IS NULL
               )
             GROUP BY household_id",
        )?;
        let mut visitor_counts: HashMap<String, i64> = HashMap::new();
        for row in v_stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (hid, cnt) = row?;
            visitor_counts.insert(hid, cnt);
        }

        let mut hc_stmt = conn.prepare(
            "SELECT household_id, id, pin FROM gate_codes WHERE kind = 'home' AND disabled_at IS NULL",
        )?;
        let mut home_codes: HashMap<String, HouseholdHomeCode> = HashMap::new();
        for row in hc_stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                HouseholdHomeCode {
                    id: r.get(1)?,
                    pin: r.get(2)?,
                },
            ))
        })? {
            let (hid, hc) = row?;
            home_codes.insert(hid, hc);
        }

        Ok(households
            .into_iter()
            .map(|(id, name, slug, is_protected)| HouseholdAdminRecord {
                members: members_by_h.remove(&id).unwrap_or_default(),
                visitor_count: *visitor_counts.get(&id).unwrap_or(&0),
                gate_code: home_codes.remove(&id),
                id,
                name,
                slug,
                is_protected,
            })
            .collect())
    })
    .map_err(AppError::from)
}

pub fn get_household(db: &Db, id: &str) -> Result<Option<HouseholdAdminRecord>, AppError> {
    Ok(list_households(db)?.into_iter().find(|h| h.id == id))
}

pub fn create_household(
    db: &Db,
    name_raw: &str,
    slug_raw: Option<&str>,
) -> Result<HouseholdAdminRecord, AppError> {
    let name = clean_text(name_raw, "Household name", 1, 80)?;
    let slug = slug_from(slug_raw.filter(|s| !s.trim().is_empty()).unwrap_or(&name));
    if slug.is_empty() {
        return Err(AppError::BadRequest(
            "Choose a household name that can make a URL-safe slug.".to_string(),
        ));
    }
    let id = Uuid::new_v4().to_string();
    db.with(|conn| {
        conn.execute(
            "INSERT INTO households (id, name, slug, is_protected, created_at) VALUES (?1, ?2, ?3, 0, ?4)",
            rusqlite::params![id, name, slug, now_iso()],
        )
    })
    .map_err(|e| {
        if e.to_string().contains("UNIQUE") {
            AppError::Conflict("A household with that slug already exists.".to_string())
        } else {
            AppError::from(e)
        }
    })?;
    get_household(db, &id)?.ok_or_else(|| AppError::Internal("Created household missing.".into()))
}

pub fn update_household(
    db: &Db,
    id: &str,
    name_raw: &str,
    slug_raw: &str,
) -> Result<HouseholdAdminRecord, AppError> {
    let name = clean_text(name_raw, "Household name", 1, 80)?;
    let slug = clean_text(slug_raw, "Slug", 1, 64)?.to_ascii_lowercase();
    let changed = db
        .with(|conn| {
            conn.execute(
                "UPDATE households SET name = ?1, slug = ?2 WHERE id = ?3",
                rusqlite::params![name, slug, id],
            )
        })
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                AppError::Conflict("That household slug is already in use.".to_string())
            } else {
                AppError::from(e)
            }
        })?;
    if changed == 0 {
        return Err(AppError::NotFound("Household not found.".to_string()));
    }
    get_household(db, id)?.ok_or_else(|| AppError::NotFound("Household not found.".to_string()))
}

pub fn delete_household(db: &Db, id: &str) -> Result<(), AppError> {
    db.tx::<_, AppError, _>(|tx| {
        let protected: Option<i64> = tx
            .query_row(
                "SELECT is_protected FROM households WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(is_protected) = protected else {
            return Err(AppError::NotFound("Household not found.".to_string()));
        };
        if is_protected != 0 {
            return Err(AppError::BadRequest(
                "The initial Gatey household cannot be deleted.".to_string(),
            ));
        }
        let has_members: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM users WHERE household_id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if has_members {
            return Err(AppError::BadRequest(
                "Remove the household's residents before deleting it.".to_string(),
            ));
        }
        let has_records: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM gate_codes WHERE household_id = ?1)
                 OR EXISTS(SELECT 1 FROM unifi_actor_links WHERE household_id = ?1)
                 OR EXISTS(SELECT 1 FROM party_mode WHERE household_id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if has_records {
            return Err(AppError::BadRequest(
                "This household has Gatey records and cannot be deleted.".to_string(),
            ));
        }
        tx.execute("DELETE FROM households WHERE id = ?1", [id])?;
        Ok(())
    })
}

// --- Resident permanent personal PINs (from users.personal_pin) ---

pub fn list_household_personal_codes(
    db: &Db,
    household_id: &str,
) -> Result<Vec<HouseholdPermanentCode>, AppError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT COALESCE(unifi_user_id, id), name, personal_pin
             FROM users
             WHERE household_id = ?1 AND personal_pin IS NOT NULL AND personal_pin != '' AND disabled_at IS NULL
             ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map([household_id], |r| {
                Ok(HouseholdPermanentCode {
                    id: r.get(0)?,
                    label: r.get(1)?,
                    pin: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .map_err(AppError::from)
}

// --- People & UniFi Links ---

pub fn list_person_links(db: &Db) -> Result<HashMap<String, PersonLink>, AppError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT u.unifi_user_id, u.id, u.name, u.email, u.username,
                    u.household_id, h.name, u.personal_pin, u.disabled_at
             FROM users u
             LEFT JOIN households h ON h.id = u.household_id
             WHERE u.unifi_user_id IS NOT NULL
             ORDER BY u.name COLLATE NOCASE",
        )?;
        let mut map = HashMap::new();
        for row in stmt.query_map([], |r| {
            let cid: String = r.get(0)?;
            let disabled: Option<String> = r.get(8)?;
            Ok((
                cid.clone(),
                PersonLink {
                    controller_user_id: cid,
                    user_id: r.get(1)?,
                    account_name: r.get(2)?,
                    email: r.get(3)?,
                    username: r.get(4)?,
                    household_id: r.get(5)?,
                    household_name: r.get(6)?,
                    personal_pin: r.get(7)?,
                    disabled: disabled.is_some(),
                },
            ))
        })? {
            let (cid, link) = row?;
            map.insert(cid, link);
        }
        Ok(map)
    })
    .map_err(AppError::from)
}

pub fn get_person_link(db: &Db, controller_user_id: &str) -> Result<Option<PersonLink>, AppError> {
    Ok(list_person_links(db)?.remove(controller_user_id))
}

pub fn list_assignable_accounts(db: &Db) -> Result<Vec<AssignableAccount>, AppError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT u.id, u.name, u.email, u.username, u.household_id, h.name
             FROM users u
             LEFT JOIN households h ON h.id = u.household_id
             WHERE u.unifi_user_id IS NULL
             ORDER BY u.name COLLATE NOCASE, u.username COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(AssignableAccount {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    email: r.get(2)?,
                    username: r.get(3)?,
                    household_id: r.get(4)?,
                    household_name: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .map_err(AppError::from)
}

pub fn create_local_user(
    db: &Db,
    name: &str,
    username: &str,
    email: Option<&str>,
    password: &str,
    role: &str,
    household_id: Option<&str>,
) -> Result<String, AppError> {
    let pw_hash = hash_password(password)?;
    let id = Uuid::new_v4().to_string();
    let now = now_iso();
    db.with(|conn| {
        conn.execute(
            "INSERT INTO users (
               id, household_id, username, name, email, password_hash, role, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            rusqlite::params![id, household_id, username, name, email, pw_hash, role, now],
        )
    })
    .map_err(|e| {
        let msg = e.to_string();
        if msg.contains("username") {
            AppError::Conflict("That username is already taken.".to_string())
        } else if msg.contains("email") {
            AppError::Conflict("That email address is already taken.".to_string())
        } else {
            AppError::from(e)
        }
    })?;
    Ok(id)
}

pub fn link_unifi_person_atomic(
    db: &Db,
    controller_user_id: &str,
    user_id: &str,
    household_id: &str,
    phone_e164: Option<&str>,
) -> Result<(), AppError> {
    let now = now_iso();
    db.tx::<_, AppError, _>(|tx| {
        tx.execute(
            "UPDATE users SET unifi_user_id = ?1, household_id = ?2, updated_at = ?3 WHERE id = ?4",
            rusqlite::params![controller_user_id, household_id, now, user_id],
        )?;
        if let Some(phone) = phone_e164 {
            tx.execute(
                "INSERT INTO phone_numbers (
                   id, user_id, phone_e164, label, notes, enabled, can_open, can_hold_open, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, 'Mobile', '', 1, 1, 0, ?4, ?4)",
                rusqlite::params![Uuid::new_v4().to_string(), user_id, phone, now],
            )?;
        }
        Ok(())
    })
}

pub fn save_person_pin(db: &Db, controller_user_id: &str, pin: &str) -> Result<(), AppError> {
    db.with(|conn| {
        conn.execute(
            "UPDATE users SET personal_pin = ?1, updated_at = ?2 WHERE unifi_user_id = ?3",
            rusqlite::params![pin, now_iso(), controller_user_id],
        )
    })?;
    Ok(())
}

/// Atomic single-transaction profile edit (fixes v1's partial-write bug across Better Auth + Drizzle).
/// Also supports toggling `disabled` (which immediately revokes sessions & blocks Web/Twilio/Shortcut).
pub fn update_person_profile_atomic(
    db: &Db,
    controller_user_id: &str,
    name_raw: &str,
    email_raw: Option<&str>,
    household_id: &str,
    disabled: Option<bool>,
    phones_in: &[PhoneAccessInput],
) -> Result<(), AppError> {
    let name = clean_text(name_raw, "Name", 1, 80)?;
    let email = optional_email(email_raw)?;

    let mut prepared = Vec::with_capacity(phones_in.len());
    let mut seen_e164 = HashSet::new();
    for p in phones_in {
        let e164 = normalize_e164(&clean_text(&p.phone_e164, "Phone number", 2, 32)?)?;
        if !seen_e164.insert(e164.clone()) {
            return Err(AppError::BadRequest(
                "Each phone number can only be listed once.".to_string(),
            ));
        }
        let label = clean_text(&p.label, "Phone label", 1, 80)?;
        let notes: String = p.notes.trim().chars().take(240).collect();
        prepared.push((p.id.clone(), e164, label, notes, p.enabled, p.can_open, p.can_hold_open));
    }

    let now = now_iso();
    db.tx::<_, AppError, _>(|tx| {
        let user_id: Option<String> = tx
            .query_row(
                "SELECT id FROM users WHERE unifi_user_id = ?1",
                [controller_user_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(user_id) = user_id else {
            return Err(AppError::NotFound(
                "This UniFi person is not linked to a Gatey account.".to_string(),
            ));
        };

        let h_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM households WHERE id = ?1)",
            [household_id],
            |r| r.get(0),
        )?;
        if !h_exists {
            return Err(AppError::NotFound("Household not found.".to_string()));
        }

        tx.execute(
            "UPDATE users SET name = ?1, email = ?2, household_id = ?3, updated_at = ?4 WHERE id = ?5",
            rusqlite::params![name, email, household_id, now, user_id],
        )
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                AppError::Conflict("That email address is already assigned to another account.".to_string())
            } else {
                AppError::from(e)
            }
        })?;

        if let Some(is_disabled) = disabled {
            let disabled_val = is_disabled.then_some(now.as_str());
            tx.execute(
                "UPDATE users SET disabled_at = ?1, updated_at = ?2 WHERE id = ?3",
                rusqlite::params![disabled_val, now, user_id],
            )?;
            if is_disabled {
                tx.execute("DELETE FROM sessions WHERE user_id = ?1", [&user_id])?;
            }
        }

        // Preserve existing phone IDs when still present
        let mut existing_stmt =
            tx.prepare("SELECT id FROM phone_numbers WHERE user_id = ?1")?;
        let existing_ids: HashSet<String> = existing_stmt
            .query_map([&user_id], |r| r.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        drop(existing_stmt);

        tx.execute("DELETE FROM phone_numbers WHERE user_id = ?1", [&user_id])?;
        for (opt_id, e164, label, notes, enabled, can_open, can_hold_open) in prepared {
            let id = opt_id
                .filter(|i| existing_ids.contains(i))
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            tx.execute(
                "INSERT INTO phone_numbers (
                   id, user_id, phone_e164, label, notes, enabled, can_open, can_hold_open, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                rusqlite::params![
                    id,
                    user_id,
                    e164,
                    label,
                    notes,
                    i64::from(enabled),
                    i64::from(can_open),
                    i64::from(can_hold_open),
                    now,
                ],
            )
            .map_err(|e| {
                if e.to_string().contains("UNIQUE") {
                    AppError::Conflict(
                        "That phone number is already assigned to a Gatey account.".to_string(),
                    )
                } else {
                    AppError::from(e)
                }
            })?;
        }
        Ok(())
    })
}

// --- Phone numbers ---

pub fn list_user_phone_numbers(db: &Db, user_id: &str) -> Result<Vec<PhoneAccess>, AppError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, user_id, phone_e164, label, notes, enabled, can_open, can_hold_open
             FROM phone_numbers
             WHERE user_id = ?1
             ORDER BY enabled DESC, label COLLATE NOCASE, phone_e164",
        )?;
        let rows = stmt
            .query_map([user_id], |r| {
                Ok(PhoneAccess {
                    id: r.get(0)?,
                    user_id: r.get(1)?,
                    phone_e164: r.get(2)?,
                    label: r.get(3)?,
                    notes: r.get(4)?,
                    enabled: r.get::<_, i64>(5)? != 0,
                    can_open: r.get::<_, i64>(6)? != 0,
                    can_hold_open: r.get::<_, i64>(7)? != 0,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .map_err(AppError::from)
}

/// Checks `require_active_resident_by_id` so banned/disabled users CANNOT call-to-open via Twilio!
pub fn find_authorized_phone_caller(
    db: &Db,
    raw_phone: &str,
) -> Result<Option<AuthorizedPhoneCaller>, AppError> {
    let Ok(e164) = normalize_e164(raw_phone) else {
        return Ok(None);
    };
    let row: Option<(String, String, bool, bool)> = db.with(|conn| {
        conn.query_row(
            "SELECT user_id, phone_e164, can_open, can_hold_open
             FROM phone_numbers
             WHERE phone_e164 = ?1 AND enabled = 1",
            [&e164],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get::<_, i64>(2)? != 0,
                    r.get::<_, i64>(3)? != 0,
                ))
            },
        )
        .optional()
    })?;
    let Some((user_id, phone_e164, can_open, can_hold_open)) = row else {
        return Ok(None);
    };
    let Some((user, household_id, household_name)) = require_active_resident_by_id(db, &user_id)?
    else {
        return Ok(None);
    };
    Ok(Some(AuthorizedPhoneCaller {
        user_id: user.id,
        user_name: user.name,
        household_id,
        household_name,
        phone_e164,
        can_open,
        can_hold_open,
    }))
}

pub fn phone_exists(db: &Db, phone_e164: &str) -> Result<bool, AppError> {
    db.with(|conn| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM phone_numbers WHERE phone_e164 = ?1)",
            [phone_e164],
            |r| r.get(0),
        )
    })
    .map_err(AppError::from)
}

// --- Service accounts ---

pub fn list_service_accounts(db: &Db) -> Result<HashMap<String, ServiceAccount>, AppError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT controller_user_id, label, marked_at, marked_by_user_id, marked_by_name
             FROM unifi_service_accounts
             ORDER BY label COLLATE NOCASE",
        )?;
        let mut map = HashMap::new();
        for row in stmt.query_map([], |r| {
            let cid: String = r.get(0)?;
            Ok((
                cid.clone(),
                ServiceAccount {
                    controller_user_id: cid,
                    label: r.get(1)?,
                    marked_at: r.get(2)?,
                    marked_by_user_id: r.get(3)?,
                    marked_by_name: r.get(4)?,
                },
            ))
        })? {
            let (cid, sa) = row?;
            map.insert(cid, sa);
        }
        Ok(map)
    })
    .map_err(AppError::from)
}

pub fn mark_service_account(
    db: &Db,
    controller_user_id: &str,
    label: &str,
    actor_user_id: &str,
    actor_name: &str,
) -> Result<(), AppError> {
    let label_trim: String = label.chars().take(160).collect();
    let actor_trim: String = actor_name.chars().take(160).collect();
    db.with(|conn| {
        conn.execute(
            "INSERT INTO unifi_service_accounts (
               controller_user_id, label, marked_at, marked_by_user_id, marked_by_name
             ) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(controller_user_id) DO UPDATE SET
               label = excluded.label, marked_at = excluded.marked_at,
               marked_by_user_id = excluded.marked_by_user_id, marked_by_name = excluded.marked_by_name",
            rusqlite::params![controller_user_id, label_trim, now_iso(), actor_user_id, actor_trim],
        )
    })?;
    Ok(())
}

pub fn restore_service_account(db: &Db, controller_user_id: &str) -> Result<bool, AppError> {
    let changed = db.with(|conn| {
        conn.execute(
            "DELETE FROM unifi_service_accounts WHERE controller_user_id = ?1",
            [controller_user_id],
        )
    })?;
    Ok(changed > 0)
}

// --- Unmanaged visitor household assignment (stored cleanly in unifi_actor_links) ---

pub fn list_visitor_households(db: &Db) -> Result<HashMap<String, (String, String)>, AppError> {
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT l.controller_actor_id, l.household_id, h.name
             FROM unifi_actor_links l
             INNER JOIN households h ON h.id = l.household_id
             WHERE l.actor_type = 'visitor' AND l.household_id IS NOT NULL",
        )?;
        let mut map = HashMap::new();
        for row in stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, (r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
        })? {
            let (vid, pair) = row?;
            map.insert(vid, pair);
        }
        Ok(map)
    })
    .map_err(AppError::from)
}

pub fn assign_visitor_to_household(
    db: &Db,
    controller_visitor_id: &str,
    household_id: &str,
) -> Result<(), AppError> {
    let now = now_iso();
    db.tx::<_, AppError, _>(|tx| {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM households WHERE id = ?1)",
            [household_id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(AppError::NotFound("Household not found.".to_string()));
        }
        tx.execute(
            "INSERT INTO unifi_actor_links (
               controller_actor_id, actor_type, subject_type, subject_id,
               household_id, label, role, linked_at, retired_at
             ) VALUES (?1, 'visitor', 'visitor', ?1, ?2, '', 'assigned', ?3, NULL)
             ON CONFLICT(controller_actor_id) DO UPDATE SET
               household_id = excluded.household_id, linked_at = excluded.linked_at",
            rusqlite::params![controller_visitor_id, household_id, now],
        )?;
        Ok(())
    })
}
