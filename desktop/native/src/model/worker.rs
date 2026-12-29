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
const SECTION_PERMITS: usize = 2;
const CANCEL_INTERVAL: Duration = Duration::from_millis(10);

// Queueing and any retry consume the same wall-clock budget.
#[derive(Clone, Copy)]
pub(super) struct Budget {
    deadline: Instant,
    section: bool,
}

impl Budget {
    pub(super) fn foreground(timeout: Duration) -> Self {
        Self {
            deadline: Instant::now() + timeout,
            section: false,
        }
    }

    pub(super) fn section(timeout: Duration) -> Self {
        Self {
            deadline: Instant::now() + timeout,
            section: true,
        }
    }
}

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
            .filter(|remaining| !remaining.is_zero())
            .ok_or(LoadError::Timeout)
    }

    pub(super) fn check(&self) -> Result<(), LoadError> {
        self.remaining().map(|_| ())
    }

    #[cfg(test)]
    pub(super) fn retry_state(&self) -> (Instant, bool) {
        (self.deadline, self.interrupt.get().is_some())
    }

    pub(super) fn register(&self, handle: InterruptHandle) -> Result<(), LoadError> {
        self.interrupt.set(handle).map_err(|_| LoadError::Failed)?;
        // Also covers cancellation before the connection was ready.
        self.check()
    }
}

struct Available {
    total: usize,
    sections: usize,
}

struct Slots {
    available: Mutex<Available>,
    released: Condvar,
}

struct Permit {
    slots: Arc<Slots>,
    section: bool,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut available = self.slots.available.lock().expect("query permits poisoned");
        available.total += 1;
        if self.section {
            available.sections += 1;
        }
        drop(available);
        // A section waiter may still be ineligible when a foreground slot opens.
        self.slots.released.notify_all();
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
            available: Mutex::new(Available {
                total: count,
                sections: SECTION_PERMITS,
            }),
            released: Condvar::new(),
        }))
    }

    fn acquire(&self, task: &Task, section: bool) -> Result<Permit, LoadError> {
        let mut available = self.0.available.lock().map_err(|_| LoadError::Failed)?;
        // Admit atomically: a queued section must never reserve a global slot.
        while available.total == 0 || (section && available.sections == 0) {
            let wait = task.remaining()?.min(CANCEL_INTERVAL);
            (available, _) = self
                .0
                .released
                .wait_timeout(available, wait)
                .map_err(|_| LoadError::Failed)?;
        }
        task.check()?;
        available.total -= 1;
        if section {
            available.sections -= 1;
        }
        Ok(Permit {
            slots: self.0.clone(),
            section,
        })
    }

    // Direct foreground work (quota, sync preflight, import snapshot) needs
    // only a global permit. Secondary reads opt into the shared section limit.
    pub(super) fn run<T: Send + 'static>(
        &self,
        cancel: &Cancel,
        timeout: Duration,
        work: impl FnOnce(&Task) -> Result<T, LoadError> + Send + 'static,
    ) -> Result<T, LoadError> {
        self.run_with(cancel, Budget::foreground(timeout), work)
    }

    pub(super) fn run_with<T: Send + 'static>(
        &self,
        cancel: &Cancel,
        budget: Budget,
        work: impl FnOnce(&Task) -> Result<T, LoadError> + Send + 'static,
    ) -> Result<T, LoadError> {
        let task = Arc::new(Task {
            cancel: cancel.clone(),
            deadline: budget.deadline,
            interrupt: OnceLock::new(),
        });
        let permit = self.acquire(&task, budget.section)?;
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
