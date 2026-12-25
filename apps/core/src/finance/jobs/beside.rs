//! Work that runs beside the worker's pass.
//!
//! A lane whose work can take long (sending to a slow address, packing an
//! export, posting thousands of documents) starts it here and returns, so the
//! pass goes on to the next lane and the next workspace. A workspace has one
//! task of a lane at a time, and a lane has only so many at once; the rest wait
//! for a later pass, which starts at another workspace each time.
//!
//! What a task was doing when the worker stops is the lane's to recover: each
//! holds a lease in its own table and does the step again.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use uuid::Uuid;

pub struct Beside {
    lane: &'static str,
    places: Arc<Semaphore>,
    out: Arc<Mutex<HashSet<Uuid>>>,
    tasks: Mutex<JoinSet<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A workspace whose task is out, until the task ends however it ends.
struct Out {
    all: Arc<Mutex<HashSet<Uuid>>>,
    tenant: Uuid,
    _place: OwnedSemaphorePermit,
}

impl Drop for Out {
    fn drop(&mut self) {
        lock(&self.all).remove(&self.tenant);
    }
}

impl Beside {
    pub fn new(lane: &'static str, at_once: usize) -> Self {
        Beside {
            lane,
            places: Arc::new(Semaphore::new(at_once)),
            out: Arc::default(),
            tasks: Mutex::default(),
        }
    }

    /// Start `work` for a workspace and return at once. `false`: its last task
    /// is still out, or every place is taken; `work` is dropped, not run.
    pub fn start(&self, tenant: Uuid, work: impl Future<Output = ()> + Send + 'static) -> bool {
        let mut tasks = lock(&self.tasks);
        while tasks.try_join_next().is_some() {}
        let Ok(place) = self.places.clone().try_acquire_owned() else {
            return false;
        };
        if !lock(&self.out).insert(tenant) {
            return false;
        }
        let out = Out {
            all: self.out.clone(),
            tenant,
            _place: place,
        };
        tasks.spawn(async move {
            let _out = out;
            work.await;
        });
        true
    }

    /// Let what is out finish, for at most `grace`; what does not is stopped and
    /// done again when its lease ends.
    pub async fn drain(&self, grace: Duration) {
        let mut tasks = std::mem::take(&mut *lock(&self.tasks));
        let finish = async { while tasks.join_next().await.is_some() {} };
        if tokio::time::timeout(grace, finish).await.is_err() {
            tracing::warn!(
                lane = self.lane,
                "work was still going when the worker stopped"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_task_a_workspace_and_only_so_many_at_once() {
        let beside = Beside::new("test", 2);
        let gate = Arc::new(Semaphore::new(0));
        let wait = || {
            let gate = gate.clone();
            async move {
                let _ = gate.acquire().await;
            }
        };
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        assert!(beside.start(a, wait()));
        assert!(!beside.start(a, wait()), "its last task is still out");
        assert!(beside.start(b, wait()));
        assert!(!beside.start(c, wait()), "every place is taken");
        gate.add_permits(10);
        beside.drain(Duration::from_secs(5)).await;
        assert!(beside.start(c, wait()));
        assert!(
            beside.start(a, wait()),
            "a finished task frees its workspace"
        );
        beside.drain(Duration::from_secs(5)).await;
    }

    #[tokio::test]
    async fn a_task_that_panics_frees_its_place() {
        let beside = Beside::new("test", 1);
        let tenant = Uuid::from_u128(1);
        assert!(beside.start(tenant, async { panic!("on purpose") }));
        beside.drain(Duration::from_secs(5)).await;
        assert!(beside.start(tenant, async {}));
    }
}
