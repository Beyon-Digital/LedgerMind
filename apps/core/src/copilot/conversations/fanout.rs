//! In-process run-event fanout for SSE subscribers.
//!
//! Durable truth is `ai_run_events` — this broadcast layer only removes the
//! poll latency between an event landing and an open stream seeing it. A
//! subscriber always first replays SQL (`events_after`), then merges this
//! live feed, so a missed broadcast is recovered on the next reconnect and
//! duplicate sequences are filtered client- and server-side.
//!
//! Multi-instance deployments should swap `Fanout` for a Redis Streams
//! transport (the SQL contract is already instance-agnostic).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::broadcast;
use uuid::Uuid;

use crate::copilot::conversations::types::RunEvent;

const CHANNEL_CAPACITY: usize = 256;

#[derive(Clone, Default)]
pub struct Fanout {
    channels: Arc<Mutex<HashMap<Uuid, broadcast::Sender<RunEvent>>>>,
}

impl Fanout {
    pub fn subscribe(&self, run_id: Uuid) -> broadcast::Receiver<RunEvent> {
        self.channels
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(run_id)
            .or_insert_with(|| broadcast::channel(CHANNEL_CAPACITY).0)
            .subscribe()
    }

    pub fn publish(&self, event: &RunEvent) {
        let mut channels = self.channels.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(tx) = channels.get(&event.run_id) {
            // Lagging receivers simply hit the SQL replay path on reconnect.
            let _ = tx.send(event.clone());
            if tx.receiver_count() == 0 {
                channels.remove(&event.run_id);
            }
        }
    }
}
