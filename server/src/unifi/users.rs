use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use ts_rs::TS;

use crate::error::AppError;

use super::{encode_path_segment, UnifiClient};

#[derive(Debug, Deserialize)]
struct UnifiUser {
    id: String,
    first_name: Option<String>,
    last_name: Option<String>,
    full_name: Option<String>,
    alias: Option<String>,
    status: Option<String>,
    pin_code: Option<Value>,
    access_policies: Option<Vec<PolicyRef>>,
    nfc_cards: Option<Vec<Value>>,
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
struct PolicyRef {
    name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct UserInventoryItem {
    pub id: String,
    pub name: String,
    pub status: String,
    pub has_pin: bool,
    pub policy_names: Vec<String>,
    pub has_nfc_card: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct AccessPolicyOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
struct CreatedId {
    id: String,
}

fn user_path(user_id: &str) -> String {
    format!("/users/{}", encode_path_segment(user_id))
}

impl UnifiClient {
    /// Paginates through all UniFi users so communities > 100 users never silently truncate.
    pub async fn list_user_inventory(&self) -> Result<Vec<UserInventoryItem>, AppError> {
        let page_size: u32 = 100;
        let mut page_num: u32 = 1;
        let mut items = Vec::new();

        loop {
            let path = format!(
                "/users?page_num={page_num}&page_size={page_size}&expand[]=access_policy"
            );
            let env = self
                .request_envelope::<Vec<UnifiUser>>(Method::GET, &path, None)
                .await?;
            let batch = env.data.unwrap_or_default();
            let batch_len = batch.len() as u32;

            for u in batch {
                let fallback_name = [u.first_name.as_deref(), u.last_name.as_deref()]
                    .into_iter()
                    .flatten()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                let name = u
                    .full_name
                    .filter(|s| !s.is_empty())
                    .or_else(|| u.alias.filter(|s| !s.is_empty()))
                    .or_else(|| (!fallback_name.is_empty()).then_some(fallback_name))
                    .unwrap_or_else(|| "Unnamed person".to_string());
                let mut policy_names: Vec<String> = u
                    .access_policies
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| p.name.filter(|s| !s.is_empty()).unwrap_or_else(|| "Unnamed policy".to_string()))
                    .collect();
                policy_names.sort();

                items.push(UserInventoryItem {
                    id: u.id,
                    name,
                    status: u.status.unwrap_or_else(|| "UNKNOWN".to_string()),
                    has_pin: has_pin_value(u.pin_code.as_ref()),
                    policy_names,
                    has_nfc_card: u.nfc_cards.is_some_and(|c| !c.is_empty()),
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

        items.sort_by_key(|a| a.name.to_lowercase());
        Ok(items)
    }

    pub async fn list_access_policies(&self) -> Result<Vec<AccessPolicyOption>, AppError> {
        let mut policies: Vec<AccessPolicyOption> =
            self.request(Method::GET, "/access_policies", None).await?;
        policies.sort_by_key(|a| a.name.to_lowercase());
        Ok(policies)
    }

    pub async fn create_unifi_person(
        &self,
        first_name: &str,
        last_name: &str,
        email: Option<&str>,
    ) -> Result<String, AppError> {
        self.config.assert_unifi_writes_allowed()?;
        let mut payload = serde_json::Map::new();
        payload.insert("first_name".to_string(), json!(first_name));
        payload.insert("last_name".to_string(), json!(last_name));
        if let Some(em) = email {
            payload.insert("user_email".to_string(), json!(em));
        }
        let created: CreatedId = self
            .request(Method::POST, "/users", Some(Value::Object(payload)))
            .await?;
        if created.id.is_empty() {
            return Err(AppError::BadGateway(
                "UniFi did not return the new person's ID.".to_string(),
            ));
        }
        Ok(created.id)
    }

    pub async fn assign_user_access_policy(
        &self,
        user_id: &str,
        policy_id: &str,
    ) -> Result<(), AppError> {
        self.config.assert_unifi_writes_allowed()?;
        let path = format!("{}/access_policies", user_path(user_id));
        self.request_empty(
            Method::PUT,
            &path,
            Some(json!({ "access_policy_ids": [policy_id] })),
        )
        .await
    }

    pub async fn replace_user_pin(
        &self,
        user_id: &str,
        requested_pin: Option<&str>,
    ) -> Result<String, AppError> {
        self.replace_subject_pin(&user_path(user_id), requested_pin)
            .await
    }
}
