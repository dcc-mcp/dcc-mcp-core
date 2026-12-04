//! Early-task cleanup before the combined supervisor exists.
//!
//! `start_gateway_tasks` spawns cleanup/watcher/prompt/resource/route-GC tasks
//! before its first `await`. If the caller cancels during one of those awaits,
//! the local `JoinHandle`s are dropped and the tasks detach — the later
//! `TasksStartupGuard`/`GatewayTaskGroup` never see them. [`EarlyTaskCollector`]
//! registers an `AbortHandle` for each such spawn and aborts them all on drop,
//! until the collector is disarmed once the supervisor owns the tasks.

use tokio::task::{AbortHandle, JoinHandle};

/// Tracks every task spawned before the combined supervisor exists.
#[derive(Default)]
pub(super) struct EarlyTaskCollector {
    aborts: Vec<AbortHandle>,
}

impl EarlyTaskCollector {
    /// Register a freshly spawned task and return its handle unchanged.
    pub(super) fn track<T: Send + 'static>(&mut self, handle: JoinHandle<T>) -> JoinHandle<T> {
        self.aborts.push(handle.abort_handle());
        handle
    }

    /// Stop tracking the tasks: ownership has moved to the supervisor.
    pub(super) fn disarm(&mut self) {
        self.aborts.clear();
    }
}

impl Drop for EarlyTaskCollector {
    fn drop(&mut self) {
        for abort in self.aborts.drain(..) {
            abort.abort();
        }
    }
}
