pub mod doors;
pub mod logs;
pub mod users;
pub mod visitors;

use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Mutex;

use crate::config::Config;
use crate::error::AppError;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Deserialize)]
pub struct Pagination {
    pub page_num: Option<u32>,
    pub page_size: Option<u32>,
    pub total: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct ApiEnvelope<T> {
    pub code: Option<String>,
    pub data: Option<T>,
    pub msg: Option<String>,
    pub message: Option<String>,
    pub pagination: Option<Pagination>,
}

#[derive(Debug, Clone)]
pub(crate) struct Cached<T> {
    pub value: T,
    pub expires_at: Instant,
}

#[derive(Clone)]
pub struct UnifiClient {
    http: reqwest::Client,
    config: Arc<Config>,
    door_cache: Arc<Mutex<Option<Cached<doors::Door>>>>,
    status_cache: Arc<Mutex<Option<Cached<doors::GateStatus>>>>,
}

impl UnifiClient {
    pub fn new(config: Arc<Config>) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(DEFAULT_TIMEOUT)
            .danger_accept_invalid_certs(config.unifi_insecure_tls)
            .build()?;
        Ok(Self {
            http,
            config,
            door_cache: Arc::new(Mutex::new(None)),
            status_cache: Arc::new(Mutex::new(None)),
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    fn base_and_token(&self) -> Result<(&str, &str), AppError> {
        let base = self.config.unifi_base_url.as_deref().ok_or_else(|| {
            AppError::ServiceUnavailable("Gatey is missing its UniFi connection settings.".into())
        })?;
        let token = self.config.unifi_token.as_deref().ok_or_else(|| {
            AppError::ServiceUnavailable("Gatey is missing its UniFi connection settings.".into())
        })?;
        Ok((base.trim_end_matches('/'), token))
    }

    pub async fn request_envelope<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<ApiEnvelope<T>, AppError> {
        let (base, token) = self.base_and_token()?;
        let url = format!("{base}{path}");
        let mut req = self
            .http
            .request(method, &url)
            .header("Authorization", format!("Bearer {token}"))
            .header("Accept", "application/json");
        if let Some(json) = body {
            req = req.json(&json);
        }

        let resp = req.send().await.map_err(|e| {
            tracing::warn!(url = %url, error = %e, "UniFi HTTP request failed");
            AppError::BadGateway(format!("UniFi request failed: {e}"))
        })?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let envelope: ApiEnvelope<T> = match serde_json::from_str(&text) {
            Ok(env) => env,
            Err(err) => {
                tracing::warn!(path = %path, status = %status, error = %err, "Failed to decode UniFi JSON envelope");
                ApiEnvelope {
                    code: None,
                    data: None,
                    msg: Some(format!("Failed to parse UniFi response ({status}): {err}")),
                    message: None,
                    pagination: None,
                }
            }
        };

        let code_ok = envelope
            .code
            .as_deref()
            .map(|c| matches!(c.to_ascii_uppercase().as_str(), "SUCCESS" | "OK"))
            .unwrap_or(false);

        if !status.is_success() || !code_ok {
            let msg = envelope
                .msg
                .or(envelope.message)
                .or(envelope.code)
                .unwrap_or_else(|| format!("UniFi request failed ({status})"));
            return Err(AppError::FailedDependency(msg));
        }

        Ok(envelope)
    }

    pub async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, AppError> {
        let env = self.request_envelope::<T>(method, path, body).await?;
        env.data
            .ok_or_else(|| AppError::BadGateway("UniFi returned an empty response body.".into()))
    }

    pub async fn request_empty(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(), AppError> {
        let _ = self.request_envelope::<Value>(method, path, body).await?;
        Ok(())
    }
}

pub fn timestamp_to_iso(ts: Option<i64>) -> Option<String> {
    let raw = ts?;
    let ms = if raw > 100_000_000_000 { raw } else { raw * 1_000 };
    let secs = ms / 1_000;
    let nanos = ((ms % 1_000).unsigned_abs() as u32) * 1_000_000;
    chrono::DateTime::<chrono::Utc>::from_timestamp(secs, nanos)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

pub fn encode_path_segment(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}
