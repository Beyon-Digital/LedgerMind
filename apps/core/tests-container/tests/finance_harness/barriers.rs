//! Deterministic release barriers — the harness's replacement for sleeps.
//!
//! Handoff §22.2: "Use explicit barriers/hook points instead of arbitrary
//! sleeps for concurrency proofs." A `RaceGate` parks N participants until
//! every participant has arrived, then releases them simultaneously; pairing
//! it with the staged-commit hook points makes the contested interleave a
//! property of the test's structure, not of scheduler luck.

use std::sync::Arc;
use tokio::sync::Barrier;

/// Release barrier for N concurrent participants.
///
/// ```ignore
/// let gate = RaceGate::new(tasks);
/// // in each participant, immediately before the contested operation:
/// gate.wait().await;
/// ```
#[derive(Clone)]
pub struct RaceGate {
    barrier: Arc<Barrier>,
}

impl RaceGate {
    pub fn new(participants: usize) -> Self {
        Self {
            barrier: Arc::new(Barrier::new(participants)),
        }
    }

    /// Block until all participants arrive — the deterministic "go" signal.
    pub async fn wait(&self) {
        self.barrier.wait().await;
    }
}
