use std::{
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use rusqlite::InterruptHandle;

use super::LoadError;

// Match the desktop query budget. Only the background caller polls cancellation;
// cancelling a generation on the UI thread never has to take a SQLite mutex.
const QUERY_PERMITS: usize = 4;
const CANCEL_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) struct Task {
    cancel: Cancel,
    deadline: Instant,
    interrupt: OnceLock<InterruptHandle>,
}

impl Task {
    fn remaining(&self) -> Result<Duration, LoadError> {
        if self.cancel.0.load(Ordering::Acquire) {
            return Err(LoadError::Cancelled);
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .ok_or(LoadError::Timeout)
    }

    pub(super) fn check(&self) -> Result<(), LoadError> {
        self.remaining().map(|_| ())
    }

    pub(super) fn register(&self, handle: InterruptHandle) -> Result<(), LoadError> {
        self.interrupt.set(handle).map_err(|_| LoadError::Failed)?;
        // Also covers cancellation before the connection was ready.
        self.check()
    }
}

struct Slots {
    available: Mutex<usize>,
    released: Condvar,
}

struct Permit(Arc<Slots>);

impl Drop for Permit {
    fn drop(&mut self) {
        let mut available = self.0.available.lock().expect("query permits poisoned");
        *available += 1;
        self.0.released.notify_one();
    }
}

#[derive(Clone)]
pub(super) struct Workers(Arc<Slots>);

impl Default for Workers {
    fn default() -> Self {
        Self::new(QUERY_PERMITS)
    }
}

impl Workers {
    fn new(count: usize) -> Self {
        Self(Arc::new(Slots {
            available: Mutex::new(count),
            released: Condvar::new(),
        }))
    }

    fn acquire(&self, task: &Task) -> Result<Permit, LoadError> {
        let mut available = self.0.available.lock().map_err(|_| LoadError::Failed)?;
        while *available == 0 {
            let wait = task.remaining()?.min(CANCEL_INTERVAL);
            (available, _) = self
                .0
                .released
                .wait_timeout(available, wait)
                .map_err(|_| LoadError::Failed)?;
        }
        task.check()?;
        *available -= 1;
        Ok(Permit(self.0.clone()))
    }

    pub(super) fn run<T: Send + 'static>(
        &self,
        cancel: &Cancel,
        timeout: Duration,
        work: impl FnOnce(&Task) -> Result<T, LoadError> + Send + 'static,
    ) -> Result<T, LoadError> {
        let task = Arc::new(Task {
            cancel: cancel.clone(),
            deadline: Instant::now() + timeout,
            interrupt: OnceLock::new(),
        });
        let permit = self.acquire(&task)?;
        let (send, receive) = mpsc::sync_channel(1);
        let active = task.clone();
        thread::Builder::new().spawn(move || {
            // The caller may already be gone. Only finishing the actual work
            // (including unwinding and connection cleanup) returns its slot.
            let _permit = permit;
            let result = active.check().and_then(|()| work(&active));
            let _ = send.send(result);
        })?;

        loop {
            let remaining = task.remaining().inspect_err(|_| {
                if let Some(handle) = task.interrupt.get() {
                    handle.interrupt();
                }
            })?;
            match receive.recv_timeout(remaining.min(CANCEL_INTERVAL)) {
                Ok(result) => {
                    task.check()?;
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(LoadError::Failed),
            }
        }
    }
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
