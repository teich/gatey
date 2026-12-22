use std::net::SocketAddr;
use std::path::PathBuf;

use chrono_tz::Tz;
use url::Url;

#[derive(Debug, Clone)]
pub struct Config {
    pub bind_addr: SocketAddr,
    pub db_path: PathBuf,
    pub base_url: String,
    pub app_origin: String,
    pub site_name: String,
    pub time_zone: Tz,
    pub secure_cookies: bool,

    // UniFi Access
    pub unifi_base_url: Option<String>,
    pub unifi_token: Option<String>,
    pub unifi_door_name: String,
    pub unifi_insecure_tls: bool,
    pub unifi_writes_enabled: bool,
    pub access_history_start: String,

    // Cameras
    pub camera_person_rtsps_url: Option<String>,
    pub camera_road_rtsps_url: Option<String>,
    pub camera_insecure_tls: bool,

    // Twilio
    pub twilio_enabled: bool,
    pub twilio_public_base_url: String,
    pub twilio_auth_token: Option<String>,
    pub twilio_phone_number: String,
    pub twilio_tts_voice: String,

    // Bootstrap admin (optional, used by CLI)
    pub admin_email: Option<String>,
    pub admin_username: Option<String>,
    pub admin_name: Option<String>,
}

pub fn env_flag(name: &str) -> bool {
    matches!(
        std::env::var(name)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true" | "yes"
    )
}

fn env_opt(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let host = env_opt("GATEY_BIND_ADDR")
            .or_else(|| env_opt("HOSTNAME"))
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let port: u16 = env_opt("GATEY_PORT")
            .or_else(|| env_opt("PORT"))
            .unwrap_or_else(|| "3000".to_string())
            .parse()?;
        let bind_addr: SocketAddr = format!("{host}:{port}").parse()?;

        let db_path = env_opt("GATEY_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("data/gatey.sqlite"));

        let base_url = env_opt("GATEY_BASE_URL")
            .or_else(|| env_opt("BETTER_AUTH_URL"))
            .unwrap_or_else(|| format!("http://localhost:{port}"));
        let parsed_url = Url::parse(&base_url)?;
        let app_origin = parsed_url.origin().ascii_serialization();
        let secure_cookies = parsed_url.scheme() == "https";

        let site_name = env_opt("GATEY_SITE_NAME").unwrap_or_else(|| "Gatey".to_string());
        let tz_name =
            env_opt("GATEY_TIME_ZONE").unwrap_or_else(|| "America/Los_Angeles".to_string());
        let time_zone: Tz = tz_name
            .parse()
            .map_err(|_| anyhow::anyhow!("Invalid GATEY_TIME_ZONE: {tz_name}"))?;

        let unifi_base_url = env_opt("UNIFI_BASE_URL").or_else(|| {
            env_opt("UNIFI_HOST").map(|h| {
                let port = env_opt("UNIFI_ACCESS_PORT").unwrap_or_else(|| "12445".to_string());
                format!("https://{h}:{port}/api/v1/developer")
            })
        });

        let twilio_public_base_url = env_opt("TWILIO_PUBLIC_BASE_URL")
            .unwrap_or_else(|| base_url.clone())
            .trim_end_matches('/')
            .to_string();

        Ok(Self {
            bind_addr,
            db_path,
            base_url: base_url.trim_end_matches('/').to_string(),
            app_origin,
            site_name,
            time_zone,
            secure_cookies,
            unifi_base_url,
            unifi_token: env_opt("UNIFI_ACCESS_API_TOKEN"),
            unifi_door_name: env_opt("UNIFI_DOOR_NAME").unwrap_or_else(|| "Gate".to_string()),
            unifi_insecure_tls: env_flag("UNIFI_INSECURE_TLS"),
            unifi_writes_enabled: env_flag("GATEY_UNIFI_WRITES"),
            access_history_start: env_opt("GATEY_ACCESS_HISTORY_START")
                .unwrap_or_else(|| "2020-01-01T00:00:00.000Z".to_string()),
            camera_person_rtsps_url: env_opt("GATEY_CAMERA_PERSON_RTSPS_URL"),
            camera_road_rtsps_url: env_opt("GATEY_CAMERA_ROAD_RTSPS_URL"),
            camera_insecure_tls: env_flag("GATEY_CAMERA_INSECURE_TLS"),
            twilio_enabled: env_flag("GATEY_TWILIO_ENABLED"),
            twilio_public_base_url,
            twilio_auth_token: env_opt("TWILIO_AUTH_TOKEN"),
            twilio_phone_number: env_opt("TWILIO_PHONE_NUMBER").unwrap_or_default(),
            twilio_tts_voice: env_opt("TWILIO_TTS_VOICE")
                .unwrap_or_else(|| "Polly.Joanna-Neural".to_string()),
            admin_email: env_opt("GATEY_ADMIN_EMAIL").map(|s| s.to_ascii_lowercase()),
            admin_username: env_opt("GATEY_ADMIN_USERNAME").map(|s| s.to_ascii_lowercase()),
            admin_name: env_opt("GATEY_ADMIN_NAME"),
        })
    }

    pub fn cameras_configured(&self) -> bool {
        self.camera_person_rtsps_url.is_some() && self.camera_road_rtsps_url.is_some()
    }

    pub fn camera_url(&self, camera: &str) -> Option<&str> {
        match camera {
            "person" => self.camera_person_rtsps_url.as_deref(),
            "road" => self.camera_road_rtsps_url.as_deref(),
            _ => None,
        }
    }

    pub fn assert_unifi_writes_allowed(&self) -> Result<(), crate::error::AppError> {
        if self.unifi_writes_enabled {
            Ok(())
        } else {
            Err(crate::error::AppError::FailedDependency(
                "UniFi changes are enabled only on Gatey's production server.".to_string(),
            ))
        }
    }
}
