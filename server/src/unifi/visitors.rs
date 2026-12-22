use chrono::{DateTime, Utc};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use ts_rs::TS;

use crate::domain::gate_codes::{CodeSchedule, Weekday};
use crate::error::AppError;

use super::{encode_path_segment, timestamp_to_iso, UnifiClient};

#[derive(Debug, Deserialize)]
struct UnifiVisitor {
    id: String,
    first_name: Option<String>,
    last_name: Option<String>,
    status: Option<String>,
    start_time: Option<i64>,
    end_time: Option<i64>,
    pin_code: Option<Value>,
    schedule: Option<Value>,
    resources: Option<Vec<VisitorResource>>,
}

fn has_pin_value(val: Option<&Value>) -> bool {
    match val {
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Object(map)) => map
            .get("token")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty()),
        _ => false,
    }
}

#[derive(Debug, Deserialize)]
struct VisitorResource {
    name: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct VisitorInventoryItem {
    pub id: String,
    pub name: String,
    pub status: String,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub has_pin: bool,
    pub recurring: bool,
    pub resources: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct CreatedVisitor {
    id: String,
}

#[derive(Debug, Clone)]
pub struct GateCodeVisitorInput {
    pub household_name: String,
    pub label: String,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub schedule: Option<CodeSchedule>,
}

fn visitor_path(visitor_id: &str) -> String {
    format!("/visitors/{}", encode_path_segment(visitor_id))
}

fn all_day_schedule() -> Value {
    let slot = json!([{ "start_time": "00:00:00", "end_time": "23:59:59" }]);
    json!({
        "sunday": slot,
        "monday": slot,
        "tuesday": slot,
        "wednesday": slot,
        "thursday": slot,
        "friday": slot,
        "saturday": slot,
    })
}

pub fn week_schedule_for(schedule: Option<&CodeSchedule>) -> Value {
    let Some(sched) = schedule else {
        return all_day_schedule();
    };
    let slot = json!([{
        "start_time": format!("{}:00", sched.start_time),
        "end_time": format!("{}:00", sched.end_time),
    }]);
    let day_val = |day: Weekday| {
        if sched.days.contains(&day) {
            slot.clone()
        } else {
            json!([])
        }
    };
    json!({
        "sunday": day_val(Weekday::Sun),
        "monday": day_val(Weekday::Mon),
        "tuesday": day_val(Weekday::Tue),
        "wednesday": day_val(Weekday::Wed),
        "thursday": day_val(Weekday::Thu),
        "friday": day_val(Weekday::Fri),
        "saturday": day_val(Weekday::Sat),
    })
}

pub fn is_pin_conflict_error(err: &AppError) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("pin") && (msg.contains("exist") || msg.contains("duplicate") || msg.contains("conflict") || msg.contains("used"))
}

impl UnifiClient {
    pub async fn generate_gate_code_pin(&self) -> Result<String, AppError> {
        self.config.assert_unifi_writes_allowed()?;
        self.request(Method::POST, "/credentials/pin_codes", None)
            .await
    }

    pub async fn replace_subject_pin(
        &self,
        subject_path: &str,
        requested_pin: Option<&str>,
    ) -> Result<String, AppError> {
        self.config.assert_unifi_writes_allowed()?;
        let pin_path = format!("{subject_path}/pin_codes");
        if let Some(pin) = requested_pin {
            self.request_empty(Method::PUT, &pin_path, Some(json!({ "pin_code": pin })))
                .await?;
            return Ok(pin.to_string());
        }

        let pin = self.generate_gate_code_pin().await?;
        self.request_empty(Method::DELETE, &pin_path, None).await?;
        if let Err(err) = self
            .request_empty(Method::PUT, &pin_path, Some(json!({ "pin_code": pin })))
            .await
        {
            return Err(AppError::FailedDependency(format!(
                "The old PIN was removed, but UniFi could not assign the new PIN: {err}"
            )));
        }
        Ok(pin)
    }

    async fn create_gate_code_visitor(
        &self,
        input: &GateCodeVisitorInput,
    ) -> Result<String, AppError> {
        let door = self.gate_door().await?;
        let last_name: String = format!("{} — {}", input.household_name, input.label)
            .chars()
            .take(80)
            .collect();
        let remarks: String = format!(
            "Managed by Gatey for {}. Change this code in Gatey.",
            input.household_name
        )
        .chars()
        .take(255)
        .collect();

        let created: CreatedVisitor = self
            .request(
                Method::POST,
                "/visitors",
                Some(json!({
                    "first_name": "Gatey",
                    "last_name": last_name,
                    "remarks": remarks,
                    "start_time": input.starts_at.timestamp(),
                    "end_time": input.ends_at.timestamp(),
                    "visit_reason": "Others",
                    "week_schedule": week_schedule_for(input.schedule.as_ref()),
                    "resources": [{ "id": door.id, "type": "door" }],
                })),
            )
            .await?;
        Ok(created.id)
    }

    pub async fn assign_visitor_pin(&self, visitor_id: &str, pin: &str) -> Result<(), AppError> {
        let path = format!("{}/pin_codes", visitor_path(visitor_id));
        self.request_empty(Method::PUT, &path, Some(json!({ "pin_code": pin })))
            .await
    }

    pub async fn remove_visitor_pin(&self, visitor_id: &str) -> Result<(), AppError> {
        let path = format!("{}/pin_codes", visitor_path(visitor_id));
        self.request_empty(Method::DELETE, &path, None).await
    }

    /// Detaches the globally unique PIN before deleting the visitor so the PIN is released.
    pub async fn discard_visitor(&self, visitor_id: &str) -> Result<(), AppError> {
        self.config.assert_unifi_writes_allowed()?;
        let _ = self.remove_visitor_pin(visitor_id).await;
        self.request_empty(Method::DELETE, &visitor_path(visitor_id), None)
            .await
    }

    pub async fn provision_gate_code(
        &self,
        input: &GateCodeVisitorInput,
        pin: &str,
    ) -> Result<String, AppError> {
        self.config.assert_unifi_writes_allowed()?;
        let visitor_id = self.create_gate_code_visitor(input).await?;
        if let Err(err) = self.assign_visitor_pin(&visitor_id, pin).await {
            let _ = self.remove_visitor_pin(&visitor_id).await;
            let _ = self
                .request_empty(Method::DELETE, &visitor_path(&visitor_id), None)
                .await;
            return Err(err);
        }
        Ok(visitor_id)
    }

    pub async fn provision_and_persist_gate_code<T, F>(
        &self,
        input: &GateCodeVisitorInput,
        pin: &str,
        persist: F,
    ) -> Result<(String, T), AppError>
    where
        F: FnOnce(&str) -> Result<T, AppError>,
    {
        let visitor_id = self.provision_gate_code(input, pin).await?;
        match persist(&visitor_id) {
            Ok(val) => Ok((visitor_id, val)),
            Err(persist_err) => {
                if let Err(cleanup_err) = self.discard_visitor(&visitor_id).await {
                    return Err(AppError::FailedDependency(format!(
                        "Gatey could not save the new code ({persist_err}) or remove its UniFi visitor: {cleanup_err}"
                    )));
                }
                Err(persist_err)
            }
        }
    }

    /// Migrates an existing UniFi visitor's PIN to a Gatey-managed visitor with full rollback.
    pub async fn migrate_visitor_gate_code<T, F>(
        &self,
        old_visitor_id: &str,
        input: &GateCodeVisitorInput,
        pin: &str,
        persist: F,
    ) -> Result<(String, T), AppError>
    where
        F: FnOnce(&str) -> Result<T, AppError>,
    {
        self.config.assert_unifi_writes_allowed()?;
        let new_visitor_id = self.create_gate_code_visitor(input).await?;
        let mut old_pin_removed = false;

        let step_result: Result<T, AppError> = async {
            self.remove_visitor_pin(old_visitor_id).await?;
            old_pin_removed = true;
            self.assign_visitor_pin(&new_visitor_id, pin).await?;
            persist(&new_visitor_id)
        }
        .await;

        match step_result {
            Ok(persisted) => {
                // Replacement is live and persisted; archive old visitor best-effort.
                if let Err(err) = self
                    .request_empty(Method::DELETE, &visitor_path(old_visitor_id), None)
                    .await
                {
                    tracing::error!(
                        old_visitor_id = %old_visitor_id,
                        error = %err,
                        "UniFi could not archive the migrated visitor"
                    );
                }
                Ok((new_visitor_id, persisted))
            }
            Err(err) => {
                let _ = self.remove_visitor_pin(&new_visitor_id).await;
                let _ = self
                    .request_empty(Method::DELETE, &visitor_path(&new_visitor_id), None)
                    .await;
                if old_pin_removed
                    && let Err(restore_err) = self.assign_visitor_pin(old_visitor_id, pin).await
                {
                    return Err(AppError::FailedDependency(format!(
                        "Migration failed ({err}) and UniFi could not restore the original PIN: {restore_err}"
                    )));
                }
                Err(err)
            }
        }
    }

    pub async fn replace_visitor_pin(
        &self,
        visitor_id: &str,
        requested_pin: Option<&str>,
    ) -> Result<String, AppError> {
        self.replace_subject_pin(&visitor_path(visitor_id), requested_pin)
            .await
    }

    pub async fn list_visitor_inventory(&self) -> Result<Vec<VisitorInventoryItem>, AppError> {
        let page_size: u32 = 100;
        let mut page_num: u32 = 1;
        let mut items = Vec::new();

        loop {
            let path = format!("/visitors?page_num={page_num}&page_size={page_size}");
            let env = self
                .request_envelope::<Vec<UnifiVisitor>>(Method::GET, &path, None)
                .await?;
            let batch = env.data.unwrap_or_default();
            let batch_len = batch.len() as u32;

            for v in batch {
                let full_name = [v.first_name.as_deref(), v.last_name.as_deref()]
                    .into_iter()
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut resources: Vec<String> = v
                    .resources
                    .unwrap_or_default()
                    .into_iter()
                    .map(|r| {
                        r.name
                            .filter(|s| !s.is_empty())
                            .or(r.kind)
                            .unwrap_or_else(|| "Unnamed location".to_string())
                    })
                    .collect();
                resources.sort();

                items.push(VisitorInventoryItem {
                    id: v.id,
                    name: if full_name.is_empty() {
                        "Unnamed visitor".to_string()
                    } else {
                        full_name
                    },
                    status: v.status.unwrap_or_else(|| "UNKNOWN".to_string()),
                    starts_at: timestamp_to_iso(v.start_time),
                    ends_at: timestamp_to_iso(v.end_time),
                    has_pin: has_pin_value(v.pin_code.as_ref()),
                    recurring: v.schedule.is_some(),
                    resources,
                });
            }

            let total = env.pagination.and_then(|p| p.total);
            match total {
                Some(t) if page_num * page_size < t && batch_len > 0 => page_num += 1,
                None if batch_len == page_size => page_num += 1,
                _ => break,
            }
            if page_num > 100 {
                break;
            }
        }

        items.sort_by(|a, b| b.ends_at.cmp(&a.ends_at));
        Ok(items)
    }
}
