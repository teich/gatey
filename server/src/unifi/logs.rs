use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use crate::error::AppError;

use super::{timestamp_to_iso, UnifiClient};

#[derive(Debug, Deserialize)]
pub struct UnifiSystemLog {
    #[serde(rename = "@timestamp")]
    pub timestamp: Option<String>,
    pub _id: Option<String>,
    pub _source: Option<UnifiLogSource>,
}

#[derive(Debug, Deserialize)]
pub struct UnifiLogSource {
    pub actor: Option<UnifiLogActor>,
    pub authentication: Option<UnifiLogAuth>,
    pub event: Option<UnifiLogEvent>,
    pub target: Option<Vec<UnifiLogTarget>>,
}

#[derive(Debug, Deserialize)]
pub struct UnifiLogActor {
    pub id: Option<String>,
    #[serde(rename = "type")]
    pub actor_type: Option<String>,
    pub display_name: Option<String>,
    pub alternate_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UnifiLogAuth {
    pub credential_provider: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UnifiLogEvent {
    pub published: Option<i64>,
    pub result: Option<String>,
    #[serde(rename = "type")]
    pub event_type: Option<String>,
    pub display_message: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UnifiLogTarget {
    pub id: Option<String>,
    #[serde(rename = "type")]
    pub target_type: Option<String>,
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LogHitsData {
    hits: Option<Vec<UnifiSystemLog>>,
}

pub struct UnifiAccessLogPage {
    pub hits: Vec<UnifiSystemLog>,
    pub page_num: u32,
    pub page_size: u32,
    pub total: u32,
}

impl UnifiSystemLog {
    pub fn occurred_at_iso(&self) -> Option<String> {
        if let Some(published) = self._source.as_ref().and_then(|s| s.event.as_ref()).and_then(|e| e.published) {
            return timestamp_to_iso(Some(published));
        }
        let ts = self.timestamp.as_deref()?;
        chrono::DateTime::parse_from_rfc3339(ts)
            .ok()
            .map(|dt| dt.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    }
}

impl UnifiClient {
    pub async fn fetch_access_log_page(
        &self,
        since_secs: i64,
        until_secs: i64,
        page_num: u32,
        page_size: u32,
    ) -> Result<UnifiAccessLogPage, AppError> {
        let p_num = page_num.max(1);
        let p_size = page_size.clamp(1, 100);
        let path = format!("/system/logs?page_num={p_num}&page_size={p_size}");
        let env = self
            .request_envelope::<LogHitsData>(
                Method::POST,
                &path,
                Some(json!({
                    "topic": "door_openings",
                    "since": since_secs,
                    "until": until_secs,
                })),
            )
            .await?;
        let pagination = env.pagination;
        Ok(UnifiAccessLogPage {
            hits: env.data.and_then(|d| d.hits).unwrap_or_default(),
            page_num: pagination.as_ref().and_then(|p| p.page_num).unwrap_or(p_num),
            page_size: pagination.as_ref().and_then(|p| p.page_size).unwrap_or(p_size),
            total: pagination.as_ref().and_then(|p| p.total).unwrap_or(0),
        })
    }
}
