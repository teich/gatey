pub mod api;
pub mod assets;
pub mod auth;
pub mod config;
pub mod db;
pub mod domain;
pub mod error;
pub mod unifi;

use std::sync::Arc;

use tokio::sync::Mutex;

use crate::config::Config;
use crate::db::Db;
use crate::domain::cameras::CameraManager;
use crate::domain::events::EventBus;
use crate::unifi::UnifiClient;

pub struct AppState {
    pub config: Arc<Config>,
    pub db: Db,
    pub unifi: UnifiClient,
    pub events: EventBus,
    pub cameras: CameraManager,
    pub inventory_lock: Mutex<()>,
    pub access_sync_lock: Mutex<()>,
}

impl AppState {
    pub fn new(config: Config, db: Db) -> anyhow::Result<Arc<Self>> {
        let config = Arc::new(config);
        let unifi = UnifiClient::new(config.clone())?;
        let cameras = CameraManager::new(config.clone());
        Ok(Arc::new(Self {
            config,
            db,
            unifi,
            events: EventBus::new(),
            cameras,
            inventory_lock: Mutex::new(()),
            access_sync_lock: Mutex::new(()),
        }))
    }
}
