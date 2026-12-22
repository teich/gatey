use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::Json;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::auth::password::hash_password;
use crate::auth::session::delete_other_sessions;
use crate::auth::SystemAdmin;
use crate::db::now_iso;
use crate::domain::access_history::{
    access_activity_totals, detect_unifi_drift, get_access_sync_status, get_inventory_snapshot,
    list_access_activity, list_actor_usage_summaries, refresh_unifi_inventory, sync_access_history,
    AccessActivityItem, AccessActivityTotals, AccessSyncStatus, AccessUsageSummary, DriftItem,
    InventoryRefreshResult, SyncResult,
};
use crate::domain::audit::{list_audit_events, list_twilio_events, record_audit_event, AuditEvent, AuditInput, TwilioEvent};
use crate::domain::gate_codes::{
    adopt_visitor_as_gate_code, change_gate_code, create_gate_code, find_home_code,
    managed_visitor_ids, parse_pin, retire_gate_code, CreateGateCodeInput, GateCodeKind,
};
use crate::domain::people::{
    assign_visitor_to_household, create_household, create_local_user, delete_household,
    get_household, get_person_link, link_unifi_person_atomic, list_assignable_accounts,
    list_households, list_person_links, list_service_accounts, list_user_phone_numbers,
    list_visitor_households, mark_service_account, phone_exists, restore_service_account,
    save_person_pin, update_household, update_person_profile_atomic, AssignableAccount,
    HouseholdAdminRecord, PersonLink, PhoneAccess, PhoneAccessInput, ServiceAccount,
};
use crate::domain::shortcuts::{create_api_token, list_api_tokens, revoke_api_token, ApiTokenView};
use crate::domain::{
    build_welcome_message, clean_text, create_temporary_password, normalize_e164, optional_email,
};
use crate::error::AppError;
use crate::unifi::users::{AccessPolicyOption, UserInventoryItem};
use crate::unifi::visitors::VisitorInventoryItem;
use crate::AppState;

// --- DTOs ---

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AdminOverviewResponse {
    pub household_count: usize,
    pub member_count: usize,
    pub people_count: usize,
    pub unassigned_people_count: usize,
    pub current_visitors_count: usize,
    pub unassigned_visitors_count: usize,
    pub inventory_error: Option<String>,
    #[ts(type = "number")]
    pub inventory_version: i64,
    pub drift: Vec<DriftItem>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AdminPersonRow {
    pub unifi: UserInventoryItem,
    pub link: Option<PersonLink>,
    pub phones: Vec<PhoneAccess>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AdminPeopleResponse {
    pub residents: Vec<AdminPersonRow>,
    pub service_accounts: Vec<UserInventoryItem>,
    pub households: Vec<HouseholdOption>,
    pub assignable_accounts: Vec<AssignableAccount>,
    pub inventory_error: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct HouseholdOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AdminVisitorRow {
    pub unifi: VisitorInventoryItem,
    pub household_id: Option<String>,
    pub household_name: Option<String>,
    pub managed_by_gatey: bool,
    pub managed_pin: Option<String>,
    pub usage: Option<AccessUsageSummary>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AdminVisitorsResponse {
    pub visitors: Vec<AdminVisitorRow>,
    pub households: Vec<HouseholdOption>,
    pub inventory_error: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AdminAccessResponse {
    pub status: AccessSyncStatus,
    pub totals: AccessActivityTotals,
    pub events: Vec<AccessActivityItem>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct CreateHouseholdRequest {
    pub name: String,
    pub slug: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct UpdateHouseholdRequest {
    pub name: String,
    pub slug: String,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct HouseholdGateCodeRequest {
    pub pin: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct CreatePersonRequest {
    pub first_name: String,
    pub last_name: String,
    pub username: String,
    pub email: Option<String>,
    pub household_id: String,
    pub policy_id: String,
    pub phone: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct ConfigurePersonAccessRequest {
    pub policy_id: String,
    pub pin: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AssignPersonRequest {
    pub household_id: String,
    pub account_id: Option<String>,
    pub name: Option<String>,
    pub username: Option<String>,
    pub email: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct UpdatePersonProfileRequest {
    pub name: String,
    pub email: Option<String>,
    pub household_id: String,
    pub disabled: Option<bool>,
    pub phones: Vec<PhoneAccessInput>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct ReplacePinRequest {
    pub pin: Option<String>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AssignVisitorRequest {
    pub household_id: String,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct MigrateVisitorRequest {
    pub household_id: String,
    pub label: String,
    pub pin: String,
    pub kind: GateCodeKind,
}

#[derive(Debug, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct CreateApiTokenRequest {
    pub name: String,
    pub kind: String,
    pub scopes: Vec<String>,
    pub user_id: Option<String>,
    #[ts(type = "number | null")]
    pub cooldown_secs: Option<i64>,
}

// --- Overview ---

pub async fn overview(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<AdminOverviewResponse>, AppError> {
    let households = list_households(&state.db)?;
    let links = list_person_links(&state.db)?;
    let service_accounts = list_service_accounts(&state.db)?;
    let visitor_households = list_visitor_households(&state.db)?;
    let snap = get_inventory_snapshot(&state.db)?;
    let drift = detect_unifi_drift(&state.db, &snap)?;

    let current_visitors: Vec<_> = snap
        .visitors
        .iter()
        .filter(|v| {
            !matches!(
                v.status.to_ascii_uppercase().as_str(),
                "CANCELLED" | "NO_VISIT" | "EXPIRED" | "REVOKED"
            )
        })
        .collect();
    let unassigned_people_count = snap
        .users
        .iter()
        .filter(|u| {
            !service_accounts.contains_key(&u.id)
                && links.get(&u.id).and_then(|l| l.household_id.as_ref()).is_none()
        })
        .count();
    let unassigned_visitors_count = current_visitors
        .iter()
        .filter(|v| !visitor_households.contains_key(&v.id))
        .count();
    let member_count = households.iter().map(|h| h.members.len()).sum();

    Ok(Json(AdminOverviewResponse {
        household_count: households.len(),
        member_count,
        people_count: snap.users.len(),
        unassigned_people_count,
        current_visitors_count: current_visitors.len(),
        unassigned_visitors_count,
        inventory_error: snap.last_error,
        inventory_version: snap.version,
        drift,
    }))
}

// --- Households ---

pub async fn get_households(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<serde_json::Value>, AppError> {
    let households: Vec<HouseholdAdminRecord> = list_households(&state.db)?;
    Ok(Json(serde_json::json!({ "households": households })))
}

pub async fn post_household(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
    Json(body): Json<CreateHouseholdRequest>,
) -> Result<impl IntoResponse, AppError> {
    let household = create_household(&state.db, &body.name, body.slug.as_deref())?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({ "household": household }))))
}

pub async fn patch_household(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
    Path(id): Path<String>,
    Json(body): Json<UpdateHouseholdRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let household = update_household(&state.db, &id, &body.name, &body.slug)?;
    Ok(Json(serde_json::json!({ "household": household })))
}

pub async fn remove_household(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    delete_household(&state.db, &id)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// --- Household home gate code ---

pub async fn create_household_gate_code(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Path(id): Path<String>,
    Json(body): Json<HouseholdGateCodeRequest>,
) -> Result<impl IntoResponse, AppError> {
    let household =
        get_household(&state.db, &id)?.ok_or_else(|| AppError::NotFound("Household not found.".into()))?;
    if find_home_code(&state.db, &id)?.is_some() {
        return Err(AppError::Conflict(
            "This household already has a gate code.".into(),
        ));
    }
    let pin = parse_pin(body.pin.as_deref())?;
    let label = format!("{} gate code", household.name);
    let mut details = BTreeMap::new();
    details.insert("kind".to_string(), Some("home".to_string()));

    match create_gate_code(
        &state,
        CreateGateCodeInput {
            household_id: &household.id,
            household_name: &household.name,
            label: &label,
            kind: GateCodeKind::Home,
            pin,
            starts_at: Utc::now(),
            ends_at: None,
            schedule: None,
        },
    )
    .await
    {
        Ok(code) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &admin.user.id,
                    actor_name: &admin.user.name,
                    household_id: Some(&household.id),
                    household_name: Some(&household.name),
                    action: "gate-code.created",
                    outcome: "succeeded",
                    details,
                },
            );
            Ok((StatusCode::CREATED, Json(serde_json::json!({ "code": code }))))
        }
        Err(err) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &admin.user.id,
                    actor_name: &admin.user.name,
                    household_id: Some(&household.id),
                    household_name: Some(&household.name),
                    action: "gate-code.created",
                    outcome: "failed",
                    details,
                },
            );
            Err(err)
        }
    }
}

pub async fn update_household_gate_code(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Path(id): Path<String>,
    Json(body): Json<HouseholdGateCodeRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let household =
        get_household(&state.db, &id)?.ok_or_else(|| AppError::NotFound("Household not found.".into()))?;
    let code = find_home_code(&state.db, &id)?
        .ok_or_else(|| AppError::NotFound("This household does not have a gate code.".into()))?;
    let pin = match parse_pin(body.pin.as_deref())? {
        Some(p) => p,
        None => state.unifi.generate_gate_code_pin().await?,
    };
    let label = format!("{} gate code", household.name);
    let mut details = BTreeMap::new();
    details.insert("kind".to_string(), Some("home".to_string()));

    match change_gate_code(&state, &id, &code, Some(&label), Some(&pin)).await {
        Ok(updated) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &admin.user.id,
                    actor_name: &admin.user.name,
                    household_id: Some(&household.id),
                    household_name: Some(&household.name),
                    action: "gate-code.updated",
                    outcome: "succeeded",
                    details,
                },
            );
            Ok(Json(serde_json::json!({ "code": updated })))
        }
        Err(err) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &admin.user.id,
                    actor_name: &admin.user.name,
                    household_id: Some(&household.id),
                    household_name: Some(&household.name),
                    action: "gate-code.updated",
                    outcome: "failed",
                    details,
                },
            );
            Err(err)
        }
    }
}

pub async fn delete_household_gate_code(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    let household =
        get_household(&state.db, &id)?.ok_or_else(|| AppError::NotFound("Household not found.".into()))?;
    let code = find_home_code(&state.db, &id)?
        .ok_or_else(|| AppError::NotFound("This household does not have a gate code.".into()))?;
    let mut details = BTreeMap::new();
    details.insert("kind".to_string(), Some("home".to_string()));

    match retire_gate_code(&state, &id, &code).await {
        Ok(()) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &admin.user.id,
                    actor_name: &admin.user.name,
                    household_id: Some(&household.id),
                    household_name: Some(&household.name),
                    action: "gate-code.disabled",
                    outcome: "succeeded",
                    details,
                },
            );
            Ok(Json(serde_json::json!({ "ok": true })))
        }
        Err(err) => {
            record_audit_event(
                &state.db,
                AuditInput {
                    actor_user_id: &admin.user.id,
                    actor_name: &admin.user.name,
                    household_id: Some(&household.id),
                    household_name: Some(&household.name),
                    action: "gate-code.disabled",
                    outcome: "failed",
                    details,
                },
            );
            Err(err)
        }
    }
}

// --- People ---

pub async fn list_people(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<AdminPeopleResponse>, AppError> {
    let households: Vec<HouseholdOption> = list_households(&state.db)?
        .into_iter()
        .map(|h| HouseholdOption {
            id: h.id,
            name: h.name,
        })
        .collect();
    let links = list_person_links(&state.db)?;
    let assignable = list_assignable_accounts(&state.db)?;
    let service_map = list_service_accounts(&state.db)?;
    let snap = get_inventory_snapshot(&state.db)?;

    let mut residents = Vec::new();
    let mut service_accounts = Vec::new();

    for person in snap.users {
        if service_map.contains_key(&person.id) {
            service_accounts.push(person);
        } else {
            let link = links.get(&person.id).cloned();
            let phones = match &link {
                Some(l) => list_user_phone_numbers(&state.db, &l.user_id)?,
                None => Vec::new(),
            };
            residents.push(AdminPersonRow {
                unifi: person,
                link,
                phones,
            });
        }
    }

    Ok(Json(AdminPeopleResponse {
        residents,
        service_accounts,
        households,
        assignable_accounts: assignable,
        inventory_error: snap.last_error,
    }))
}

pub async fn list_policies(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<serde_json::Value>, AppError> {
    let policies: Vec<AccessPolicyOption> = state.unifi.list_access_policies().await?;
    Ok(Json(serde_json::json!({ "policies": policies })))
}

pub async fn create_person(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Json(body): Json<CreatePersonRequest>,
) -> Result<impl IntoResponse, AppError> {
    state.config.assert_unifi_writes_allowed()?;
    let first_name = clean_text(&body.first_name, "First name", 1, 40)?;
    let last_name = clean_text(&body.last_name, "Last name", 1, 40)?;
    let name = format!("{first_name} {last_name}");
    let username = clean_text(&body.username, "Username", 3, 64)?.to_ascii_lowercase();
    if !username
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
    {
        return Err(AppError::BadRequest(
            "Use 3–64 letters, numbers, underscores, or periods for the username.".into(),
        ));
    }
    let email = optional_email(body.email.as_deref())?;
    let household = get_household(&state.db, &body.household_id)?
        .ok_or_else(|| AppError::BadRequest("Choose an existing household.".into()))?;
    let policies = state.unifi.list_access_policies().await?;
    if !policies.iter().any(|p| p.id == body.policy_id) {
        return Err(AppError::BadRequest(
            "Choose an available UniFi access policy.".into(),
        ));
    }
    let phone = match body.phone.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let normalized = normalize_e164(raw)?;
            if phone_exists(&state.db, &normalized)? {
                return Err(AppError::Conflict(
                    "That phone number is already assigned to a Gatey account.".into(),
                ));
            }
            Some(normalized)
        }
        None => None,
    };

    let password = create_temporary_password();
    // Reserve the unique local account before making the non-idempotent UniFi POST.
    let account_id = create_local_user(
        &state.db,
        &name,
        &username,
        email.as_deref(),
        &password,
        "resident",
        None,
    )?;
    let welcome = build_welcome_message(
        &state.config.base_url,
        &state.config.site_name,
        &household.name,
        &name,
        email.as_deref(),
        &username,
        &password,
    );

    let controller_user_id = match state
        .unifi
        .create_unifi_person(&first_name, &last_name, email.as_deref())
        .await
    {
        Ok(id) => id,
        Err(err) => {
            return Ok((
                StatusCode::BAD_GATEWAY,
                Json(serde_json::json!({
                    "error": format!("{err} The Gatey account was saved, but setup is incomplete. Do not create another person; check UniFi and use Assign."),
                    "needsRecovery": true,
                    "welcomeMessage": welcome,
                })),
            ));
        }
    };

    if let Err(err) = link_unifi_person_atomic(
        &state.db,
        &controller_user_id,
        &account_id,
        &household.id,
        phone.as_deref(),
    ) {
        return Ok((
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({
                "error": format!("{err} UniFi person ID: {controller_user_id}. Refresh People and use Assign."),
                "needsRecovery": true,
                "welcomeMessage": welcome,
            })),
        ));
    }

    let mut details = BTreeMap::new();
    details.insert("controllerUserId".to_string(), Some(controller_user_id.clone()));
    details.insert("userId".to_string(), Some(account_id));
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &admin.user.id,
            actor_name: &admin.user.name,
            household_id: Some(&household.id),
            household_name: Some(&household.name),
            action: "person.create",
            outcome: "succeeded",
            details,
        },
    );
    let _ = refresh_unifi_inventory(&state, true).await;

    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "personId": controller_user_id,
            "welcomeMessage": welcome,
        })),
    ))
}

pub async fn configure_person_access(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Path(id): Path<String>,
    Json(body): Json<ConfigurePersonAccessRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let person = get_person_link(&state.db, &id)?
        .filter(|p| p.household_id.is_some())
        .ok_or_else(|| AppError::Conflict("Assign this person to a household first.".into()))?;

    let pin = body
        .pin
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(p) = pin
        && (!(4..=8).contains(&p.len()) || !p.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(AppError::BadRequest("Use a 4 to 8 digit PIN.".into()));
    }

    let policies = state.unifi.list_access_policies().await?;
    if !policies.iter().any(|p| p.id == body.policy_id) {
        return Err(AppError::BadRequest(
            "Choose an available access policy.".into(),
        ));
    }
    state
        .unifi
        .assign_user_access_policy(&id, &body.policy_id)
        .await?;

    if let Some(p) = pin {
        if let Err(err) = state.unifi.replace_user_pin(&id, Some(p)).await {
            return Err(AppError::BadGateway(format!(
                "The access policy was saved, but PIN setup did not finish: {err}"
            )));
        }
        save_person_pin(&state.db, &id, p)?;
    }

    let mut details = BTreeMap::new();
    details.insert("controllerUserId".to_string(), Some(id));
    details.insert("policyId".to_string(), Some(body.policy_id));
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &admin.user.id,
            actor_name: &admin.user.name,
            household_id: person.household_id.as_deref(),
            household_name: person.household_name.as_deref(),
            action: "person.access.update",
            outcome: "succeeded",
            details,
        },
    );
    let _ = refresh_unifi_inventory(&state, true).await;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn assign_person(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
    Path(id): Path<String>,
    Json(body): Json<AssignPersonRequest>,
) -> Result<impl IntoResponse, AppError> {
    let household = get_household(&state.db, &body.household_id)?
        .ok_or_else(|| AppError::NotFound("Household not found.".into()))?;

    if let Some(existing) = get_person_link(&state.db, &id)? {
        if let Some(hname) = existing.household_name {
            return Err(AppError::Conflict(format!(
                "This person already belongs to {hname}."
            )));
        }
        link_unifi_person_atomic(&state.db, &id, &existing.user_id, &household.id, None)?;
        return Ok((
            StatusCode::OK,
            Json(serde_json::json!({ "account": existing, "household": household })),
        ));
    }

    let users = state.unifi.list_user_inventory().await?;
    if !users.iter().any(|u| u.id == id) {
        return Err(AppError::NotFound("UniFi person not found.".into()));
    }

    if let Some(account_id) = body.account_id.as_deref().filter(|s| !s.is_empty()) {
        let acct = list_assignable_accounts(&state.db)?
            .into_iter()
            .find(|a| a.id == account_id)
            .ok_or_else(|| {
                AppError::Conflict("That Gatey account is no longer available to link.".into())
            })?;
        if let Some(hname) = &acct.household_name
            && acct.household_id.as_deref() != Some(household.id.as_str())
        {
            return Err(AppError::Conflict(format!(
                "This account already belongs to {hname}."
            )));
        }
        link_unifi_person_atomic(&state.db, &id, &acct.id, &household.id, None)?;
        return Ok((
            StatusCode::OK,
            Json(serde_json::json!({ "account": acct, "household": household })),
        ));
    }

    let name = clean_text(body.name.as_deref().unwrap_or(""), "Person's name", 1, 80)?;
    let username =
        clean_text(body.username.as_deref().unwrap_or(""), "Username", 3, 64)?.to_ascii_lowercase();
    let email = optional_email(body.email.as_deref())?;
    let password = create_temporary_password();
    let new_user_id = create_local_user(
        &state.db,
        &name,
        &username,
        email.as_deref(),
        &password,
        "resident",
        Some(&household.id),
    )?;
    link_unifi_person_atomic(&state.db, &id, &new_user_id, &household.id, None)?;

    let welcome = build_welcome_message(
        &state.config.base_url,
        &state.config.site_name,
        &household.name,
        &name,
        email.as_deref(),
        &username,
        &password,
    );
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "account": { "id": new_user_id, "name": name, "email": email, "username": username },
            "household": household,
            "welcomeMessage": welcome,
        })),
    ))
}

pub async fn update_person_profile(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
    Path(id): Path<String>,
    Json(body): Json<UpdatePersonProfileRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    update_person_profile_atomic(
        &state.db,
        &id,
        &body.name,
        body.email.as_deref(),
        &body.household_id,
        body.disabled,
        &body.phones,
    )?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn replace_person_pin(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
    Path(id): Path<String>,
    Json(body): Json<ReplacePinRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let _person = get_person_link(&state.db, &id)?
        .filter(|p| p.household_id.is_some())
        .ok_or_else(|| {
            AppError::Conflict("Assign this person to a household before managing their PIN.".into())
        })?;
    let requested = body
        .pin
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(p) = requested
        && (!(4..=8).contains(&p.len()) || !p.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(AppError::BadRequest("Use a 4 to 8 digit PIN.".into()));
    }
    let pin = state.unifi.replace_user_pin(&id, requested).await?;
    save_person_pin(&state.db, &id, &pin)?;
    Ok(Json(serde_json::json!({ "pin": pin })))
}

pub async fn reset_person_password(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    let person = get_person_link(&state.db, &id)?;
    let (Some(person), Some(hname)) = (
        person.as_ref(),
        person.as_ref().and_then(|p| p.household_name.as_deref()),
    ) else {
        return Err(AppError::Conflict(
            "Assign this person to a household before resetting their password.".into(),
        ));
    };

    let password = create_temporary_password();
    let pw_clone = password.clone();
    let hash = tokio::task::spawn_blocking(move || hash_password(&pw_clone))
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;
    state.db.with(|conn| {
        conn.execute(
            "UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3",
            rusqlite::params![hash, now_iso(), person.user_id],
        )
    })?;
    delete_other_sessions(&state.db, &person.user_id, None)?;

    let welcome = build_welcome_message(
        &state.config.base_url,
        &state.config.site_name,
        hname,
        &person.account_name,
        person.email.as_deref(),
        &person.username,
        &password,
    );
    Ok(Json(serde_json::json!({ "welcomeMessage": welcome })))
}

pub async fn mark_as_service_account(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    if get_person_link(&state.db, &id)?.is_some() {
        return Err(AppError::Conflict(
            "Remove this person's Gatey account link before classifying it as a service account."
                .into(),
        ));
    }
    let person = state
        .unifi
        .list_user_inventory()
        .await?
        .into_iter()
        .find(|u| u.id == id)
        .ok_or_else(|| AppError::NotFound("UniFi person not found.".into()))?;
    mark_service_account(&state.db, &id, &person.name, &admin.user.id, &admin.user.name)?;
    let mut details = BTreeMap::new();
    details.insert("person".to_string(), Some(person.name));
    details.insert("controllerUserId".to_string(), Some(id));
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &admin.user.id,
            actor_name: &admin.user.name,
            household_id: None,
            household_name: None,
            action: "person.service-account-marked",
            outcome: "succeeded",
            details,
        },
    );
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn unmark_service_account(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Path(id): Path<String>,
) -> Result<StatusCode, AppError> {
    let existing: Option<ServiceAccount> = list_service_accounts(&state.db)?.remove(&id);
    let Some(sa) = existing else {
        return Err(AppError::NotFound(
            "Service account classification not found.".into(),
        ));
    };
    restore_service_account(&state.db, &id)?;
    let mut details = BTreeMap::new();
    details.insert("person".to_string(), Some(sa.label));
    details.insert("controllerUserId".to_string(), Some(id));
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &admin.user.id,
            actor_name: &admin.user.name,
            household_id: None,
            household_name: None,
            action: "person.service-account-restored",
            outcome: "succeeded",
            details,
        },
    );
    Ok(StatusCode::NO_CONTENT)
}

// --- Visitors ---

pub async fn list_visitors(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<AdminVisitorsResponse>, AppError> {
    let households: Vec<HouseholdOption> = list_households(&state.db)?
        .into_iter()
        .map(|h| HouseholdOption {
            id: h.id,
            name: h.name,
        })
        .collect();
    let assignments = list_visitor_households(&state.db)?;
    let managed = managed_visitor_ids(&state.db)?;
    let snap = get_inventory_snapshot(&state.db)?;

    // Build PIN lookup from active gate_codes
    let pins: std::collections::HashMap<String, String> = state.db.with(|conn| {
        let mut stmt =
            conn.prepare("SELECT unifi_visitor_id, pin FROM gate_codes WHERE disabled_at IS NULL")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()
    })?;

    let current: Vec<VisitorInventoryItem> = snap
        .visitors
        .into_iter()
        .filter(|v| {
            let st = v.status.to_ascii_uppercase();
            let archived = matches!(st.as_str(), "CANCELLED" | "NO_VISIT" | "EXPIRED" | "REVOKED");
            let interrupted_migration = st == "CANCELLED"
                && v.has_pin
                && assignments.contains_key(&v.id)
                && !managed.contains(&v.id);
            !archived || interrupted_migration
        })
        .collect();

    let ids: Vec<String> = current.iter().map(|v| v.id.clone()).collect();
    let usage = list_actor_usage_summaries(&state.db, &ids)?;

    let rows = current
        .into_iter()
        .map(|v| {
            let assignment = assignments.get(&v.id);
            let managed_by_gatey = managed.contains(&v.id);
            let managed_pin = pins.get(&v.id).cloned();
            let u = usage.get(&v.id).cloned();
            AdminVisitorRow {
                household_id: assignment.map(|a| a.0.clone()),
                household_name: assignment.map(|a| a.1.clone()),
                managed_by_gatey,
                managed_pin,
                usage: u,
                unifi: v,
            }
        })
        .collect();

    Ok(Json(AdminVisitorsResponse {
        visitors: rows,
        households,
        inventory_error: snap.last_error,
    }))
}

pub async fn assign_visitor(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
    Path(id): Path<String>,
    Json(body): Json<AssignVisitorRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    assign_visitor_to_household(&state.db, &id, &body.household_id)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn migrate_visitor(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Path(id): Path<String>,
    Json(body): Json<MigrateVisitorRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let household = get_household(&state.db, &body.household_id)?
        .ok_or_else(|| AppError::BadRequest("Choose a household, name, and code type.".into()))?;
    let label: String = body.label.trim().chars().take(80).collect();
    if label.is_empty() {
        return Err(AppError::BadRequest(
            "Choose a household, name, and code type.".into(),
        ));
    }
    let pin = parse_pin(Some(&body.pin))?
        .ok_or_else(|| AppError::BadRequest("Use the existing 4 to 6 digit code.".into()))?;

    let code_id = adopt_visitor_as_gate_code(
        &state,
        &id,
        &household.id,
        &household.name,
        &label,
        body.kind,
        &pin,
    )
    .await?;

    let mut details = BTreeMap::new();
    details.insert("label".to_string(), Some(label));
    details.insert("kind".to_string(), Some(body.kind.as_str().to_string()));
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &admin.user.id,
            actor_name: &admin.user.name,
            household_id: Some(&household.id),
            household_name: Some(&household.name),
            action: "gate-code.migrated",
            outcome: "succeeded",
            details,
        },
    );
    Ok(Json(serde_json::json!({ "codeId": code_id })))
}

// --- Access history, Inventory refresh, Calls, Activity ---

pub async fn get_access_history(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<AdminAccessResponse>, AppError> {
    Ok(Json(AdminAccessResponse {
        status: get_access_sync_status(&state.db)?,
        totals: access_activity_totals(&state.db, 30)?,
        events: list_access_activity(&state.db, 250)?,
    }))
}

pub async fn trigger_access_sync(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<SyncResult>, AppError> {
    sync_access_history(&state).await.map(Json)
}

pub async fn trigger_inventory_refresh(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<InventoryRefreshResult>, AppError> {
    refresh_unifi_inventory(&state, false).await.map(Json)
}

pub async fn get_calls(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<serde_json::Value>, AppError> {
    let events: Vec<TwilioEvent> = list_twilio_events(&state.db, 200)?;
    Ok(Json(serde_json::json!({ "events": events })))
}

pub async fn get_activity(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<serde_json::Value>, AppError> {
    let events: Vec<AuditEvent> = list_audit_events(&state.db, 200)?;
    Ok(Json(serde_json::json!({ "events": events })))
}

// --- API Tokens (Home Assistant / future Native iOS App / automation) ---

pub async fn get_tokens(
    State(state): State<Arc<AppState>>,
    _admin: SystemAdmin,
) -> Result<Json<serde_json::Value>, AppError> {
    let tokens: Vec<ApiTokenView> = list_api_tokens(&state.db)?;
    Ok(Json(serde_json::json!({ "tokens": tokens })))
}

pub async fn post_token(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Json(body): Json<CreateApiTokenRequest>,
) -> Result<impl IntoResponse, AppError> {
    let (raw_token, token) = create_api_token(
        &state.db,
        &body.name,
        &body.kind,
        &body.scopes,
        body.user_id.as_deref(),
        body.cooldown_secs.unwrap_or(0),
    )?;
    let mut details = BTreeMap::new();
    details.insert("name".to_string(), Some(token.name.clone()));
    details.insert("kind".to_string(), Some(token.kind.clone()));
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &admin.user.id,
            actor_name: &admin.user.name,
            household_id: None,
            household_name: None,
            action: "token.created",
            outcome: "succeeded",
            details,
        },
    );
    Ok((
        StatusCode::CREATED,
        [("cache-control", "private, no-store")],
        Json(serde_json::json!({ "secret": raw_token, "token": token })),
    ))
}

pub async fn delete_token(
    State(state): State<Arc<AppState>>,
    SystemAdmin(admin): SystemAdmin,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    if !revoke_api_token(&state.db, &id)? {
        return Err(AppError::NotFound("Token not found.".into()));
    }
    let mut details = BTreeMap::new();
    details.insert("tokenId".to_string(), Some(id));
    record_audit_event(
        &state.db,
        AuditInput {
            actor_user_id: &admin.user.id,
            actor_name: &admin.user.name,
            household_id: None,
            household_name: None,
            action: "token.revoked",
            outcome: "succeeded",
            details,
        },
    );
    Ok(Json(serde_json::json!({ "ok": true })))
}
