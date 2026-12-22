use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;
use ts_rs::TS;

use crate::error::AppError;

use super::{encode_path_segment, Cached, UnifiClient};

const GATE_STATUS_TTL: Duration = Duration::from_secs(5);
const GATE_DOOR_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Deserialize)]
pub struct Door {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub is_bind_hub: Option<bool>,
    pub door_lock_relay_status: Option<String>,
    pub door_position_status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub enum GateState {
    Closed,
    Opening,
    Open,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TS)]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub struct GateStatus {
    pub state: GateState,
    pub position: Option<String>,
    pub relay: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GateIdentity {
    pub id: String,
    pub name: String,
}

fn door_to_status(door: &Door) -> GateStatus {
    let position = door.door_position_status.clone().filter(|s| !s.is_empty());
    let relay = door.door_lock_relay_status.clone().filter(|s| !s.is_empty());

    let state = match (position.as_deref(), relay.as_deref()) {
        (Some("open"), _) => GateState::Open,
        (Some("close"), Some("unlock")) => GateState::Opening,
        (Some("close"), _) => GateState::Closed,
        _ => GateState::Unknown,
    };

    GateStatus {
        state,
        position,
        relay,
    }
}

impl UnifiClient {
    pub async fn forget_gate_door(&self) {
        *self.door_cache.lock().await = None;
        *self.status_cache.lock().await = None;
    }

    async fn cache_status(&self, status: GateStatus) -> GateStatus {
        *self.status_cache.lock().await = Some(Cached {
            value: status.clone(),
            expires_at: Instant::now() + GATE_STATUS_TTL,
        });
        status
    }

    pub async fn fetch_gate_door(&self) -> Result<Door, AppError> {
        let doors: Vec<Door> = self.request(Method::GET, "/doors", None).await?;
        let expected = self.config.unifi_door_name.trim().to_ascii_lowercase();
        let door = doors
            .into_iter()
            .find(|d| d.name.trim().to_ascii_lowercase() == expected)
            .ok_or_else(|| {
                AppError::FailedDependency(format!(
                    "UniFi could not find the '{}' gate.",
                    self.config.unifi_door_name
                ))
            })?;
        *self.door_cache.lock().await = Some(Cached {
            value: door.clone(),
            expires_at: Instant::now() + GATE_DOOR_TTL,
        });
        Ok(door)
    }

    pub async fn gate_door(&self) -> Result<Door, AppError> {
        if let Some(cached) = self.door_cache.lock().await.as_ref()
            && cached.expires_at > Instant::now()
        {
            return Ok(cached.value.clone());
        }
        self.fetch_gate_door().await
    }

    pub async fn configured_gate_identity(&self) -> Result<GateIdentity, AppError> {
        let door = self.gate_door().await?;
        Ok(GateIdentity {
            id: door.id,
            name: door.name,
        })
    }

    pub async fn get_gate_status(&self, fresh: bool) -> Result<GateStatus, AppError> {
        if !fresh
            && let Some(cached) = self.status_cache.lock().await.as_ref()
            && cached.expires_at > Instant::now()
        {
            return Ok(cached.value.clone());
        }
        let door = self.fetch_gate_door().await?;
        Ok(self.cache_status(door_to_status(&door)).await)
    }

    pub async fn unlock_gate(
        &self,
        actor_id: &str,
        actor_name: &str,
        source: &str,
        extra: BTreeMap<String, String>,
    ) -> Result<GateStatus, AppError> {
        let door = self.gate_door().await?;
        if door.is_bind_hub == Some(false) {
            return Err(AppError::FailedDependency(
                "UniFi cannot remotely open this gate because it is not connected to a hub."
                    .to_string(),
            ));
        }

        let mut extra_map = serde_json::Map::new();
        extra_map.insert("source".to_string(), json!(source));
        for (k, v) in extra {
            extra_map.insert(k, json!(v));
        }

        let truncated_name: String = actor_name.chars().take(120).collect();
        let path = format!(
            "/doors/{}/unlock?control_cmd=open",
            encode_path_segment(&door.id)
        );
        if let Err(err) = self
            .request_empty(
                Method::PUT,
                &path,
                Some(json!({
                    "actor_id": actor_id,
                    "actor_name": truncated_name,
                    "extra": extra_map,
                })),
            )
            .await
        {
            self.forget_gate_door().await;
            return Err(err);
        }

        let refreshed = self.fetch_gate_door().await?;
        Ok(self.cache_status(door_to_status(&refreshed)).await)
    }

    pub async fn hold_gate_open_until(&self, ends_at: DateTime<Utc>) -> Result<(), AppError> {
        self.config.assert_unifi_writes_allowed()?;
        let diff_ms = ends_at.timestamp_millis() - Utc::now().timestamp_millis();
        let minutes = (diff_ms + 59_999) / 60_000;
        if minutes < 1 {
            return Err(AppError::BadRequest(
                "Choose a party end time at least one minute from now.".to_string(),
            ));
        }

        let door = self.gate_door().await?;
        let path = format!("/doors/{}/lock_rule", encode_path_segment(&door.id));
        if let Err(err) = self
            .request_empty(
                Method::PUT,
                &path,
                Some(json!({ "type": "custom", "interval": minutes })),
            )
            .await
        {
            self.forget_gate_door().await;
            return Err(err);
        }
        *self.status_cache.lock().await = None;
        Ok(())
    }

    pub async fn end_gate_hold_open(&self) -> Result<(), AppError> {
        self.config.assert_unifi_writes_allowed()?;
        let door = self.gate_door().await?;
        let path = format!("/doors/{}/lock_rule", encode_path_segment(&door.id));
        if let Err(err) = self
            .request_empty(Method::PUT, &path, Some(json!({ "type": "lock_now" })))
            .await
        {
            self.forget_gate_door().await;
            return Err(err);
        }
        *self.status_cache.lock().await = None;
        Ok(())
    }
}
