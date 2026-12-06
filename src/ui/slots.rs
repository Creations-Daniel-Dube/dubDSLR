//! Lock-free-ish "latest wins" slots so video never queues up and stalls the UI.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Holds at most one pending value. A new push replaces any unread previous value.
#[derive(Default)]
pub struct LatestSlot<T> {
    inner: Mutex<Option<T>>,
    ready: Condvar,
    closed: AtomicBool,
}

impl<T> LatestSlot<T> {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
            ready: Condvar::new(),
            closed: AtomicBool::new(false),
        }
    }

    pub fn push(&self, value: T) {
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        let mut g = self.inner.lock().unwrap();
        *g = Some(value);
        self.ready.notify_one();
    }

    /// Non-blocking take (UI / coalescing).
    pub fn take(&self) -> Option<T> {
        self.inner.lock().unwrap().take()
    }

    /// Blocking take with timeout — used by decoder threads.
    pub fn wait_take(&self, timeout: Duration) -> Option<T> {
        let mut g = self.inner.lock().unwrap();
        let (guard, _) = self
            .ready
            .wait_timeout_while(g, timeout, |v| v.is_none() && !self.closed.load(Ordering::Relaxed))
            .unwrap();
        g = guard;
        g.take()
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.ready.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
}

pub type SharedLatest<T> = Arc<LatestSlot<T>>;
