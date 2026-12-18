use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

struct Gate {
    sem: Arc<Semaphore>,
    cap: AtomicUsize,
    /// Permits still to be retired when their holders release them (back-off while busy).
    debt: AtomicUsize,
}

/// A connection slot; releasing it pays down any back-off debt instead of freeing it.
pub struct HostPermit {
    permit: Option<OwnedSemaphorePermit>,
    gate: Arc<Gate>,
}

impl Drop for HostPermit {
    fn drop(&mut self) {
        #[allow(deprecated)] // `try_update` only exists on very new toolchains
        let owed = self
            .gate
            .debt
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |d| d.checked_sub(1))
            .is_ok();
        if let (true, Some(p)) = (owed, self.permit.take()) {
            p.forget();
        }
    }
}

/// Caps simultaneous connections per server (default 8) so sites don't block the user.
pub struct HostLimits {
    default_cap: usize,
    gates: Mutex<HashMap<String, Arc<Gate>>>,
}

impl HostLimits {
    pub fn new(default_cap: usize) -> Self {
        Self { default_cap: default_cap.max(1), gates: Mutex::new(HashMap::new()) }
    }

    fn gate(&self, host: &str) -> Arc<Gate> {
        self.gates
            .lock()
            .unwrap()
            .entry(host.to_owned())
            .or_insert_with(|| {
                Arc::new(Gate {
                    sem: Arc::new(Semaphore::new(self.default_cap)),
                    cap: AtomicUsize::new(self.default_cap),
                    debt: AtomicUsize::new(0),
                })
            })
            .clone()
    }

    pub async fn acquire(&self, host: &str) -> HostPermit {
        let gate = self.gate(host);
        let permit = gate.sem.clone().acquire_owned().await.expect("semaphore never closed");
        HostPermit { permit: Some(permit), gate }
    }

    /// Back off after a 429/503: allow one fewer connection to this host (minimum 1).
    pub fn reduce(&self, host: &str) {
        let g = self.gate(host);
        let cap = g.cap.load(Ordering::SeqCst);
        if cap > 1 && g.cap.compare_exchange(cap, cap - 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
            // retire a free slot now; if all are busy, the next release retires one
            if g.sem.forget_permits(1) == 0 {
                g.debt.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    pub fn cap(&self, host: &str) -> usize {
        self.gate(host).cap.load(Ordering::SeqCst)
    }
}

pub fn host_of(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or("").to_owned()
}
