use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::broadcast;
use ts_rs::TS;

use crate::domain::party_mode::PartyModeView;
use crate::unifi::doors::GateStatus;
use crate::AppState;

/// Structured real-time events pushed over SSE (`/api/events`) and ready for a
/// future Home Assistant / native iOS push subscriber.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export, export_to = "../../web/src/api/generated/")]
pub enum GateyEvent {
    GateStatus { status: GateStatus },
    PartyMode { party: Option<PartyModeView> },
    CodesChanged { household_id: String },
    InventoryChanged { #[ts(type = "number")] version: i64 },
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<GateyEvent>,
    subscribers: Arc<AtomicUsize>,
}

pub struct SubscriptionGuard {
    pub rx: broadcast::Receiver<GateyEvent>,
    subscribers: Arc<AtomicUsize>,
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        self.subscribers.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(64);
        Self {
            tx,
            subscribers: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub fn publish(&self, event: GateyEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> SubscriptionGuard {
        self.subscribers.fetch_add(1, Ordering::Relaxed);
        SubscriptionGuard {
            rx: self.tx.subscribe(),
            subscribers: self.subscribers.clone(),
        }
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers.load(Ordering::Relaxed)
    }
}

/// Polls UniFi gate status every 3s ONLY when at least one SSE client is connected.
/// Zero UniFi requests when nobody has the app open.
pub fn spawn_gate_status_poller(state: Arc<AppState>) {
    tokio::spawn(async move {
        let mut last_status: Option<GateStatus> = None;
        let mut interval = tokio::time::interval(Duration::from_secs(3));
        loop {
            interval.tick().await;
            if state.events.subscriber_count() == 0 {
                last_status = None;
                continue;
            }
            if let Ok(status) = state.unifi.get_gate_status(true).await
                && last_status.as_ref() != Some(&status)
            {
                last_status = Some(status.clone());
                state.events.publish(GateyEvent::GateStatus { status });
            }
        }
    });
}
