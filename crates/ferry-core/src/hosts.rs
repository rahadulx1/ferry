use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

struct Gate {
    sem: Arc<Semaphore>,
    cap: AtomicUsize,
    /// Permits still to be retired when their holders release them (back-off while busy).
    debt: AtomicUsize,
    /// Downloads currently using this host; the cap is shared evenly between them.
    users: AtomicUsize,
    /// Connections queued for a slot right now.
    waiting: AtomicUsize,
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
                    users: AtomicUsize::new(0),
                    waiting: AtomicUsize::new(0),
                })
            })
            .clone()
    }

    pub async fn acquire(&self, host: &str) -> HostPermit {
        acquire_on(self.gate(host)).await
    }

    /// Join the downloads sharing `host`'s connection cap (until the handle is dropped).
    pub fn register(&self, host: &str) -> HostUser {
        let gate = self.gate(host);
        gate.users.fetch_add(1, Ordering::SeqCst);
        HostUser { gate }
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

    /// Connection slots to `host` currently held.
    pub fn in_use(&self, host: &str) -> usize {
        let g = self.gate(host);
        g.cap.load(Ordering::SeqCst).saturating_sub(g.sem.available_permits())
    }

    pub fn cap(&self, host: &str) -> usize {
        self.gate(host).cap.load(Ordering::SeqCst)
    }
}

async fn acquire_on(gate: Arc<Gate>) -> HostPermit {
    struct Waiting<'a>(&'a AtomicUsize);
    impl Drop for Waiting<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    gate.waiting.fetch_add(1, Ordering::SeqCst);
    let w = Waiting(&gate.waiting);
    let permit = gate.sem.clone().acquire_owned().await.expect("semaphore never closed");
    drop(w);
    HostPermit { permit: Some(permit), gate }
}

/// One download's membership of a host's connection pool.
pub struct HostUser {
    gate: Arc<Gate>,
}

impl HostUser {
    /// This download's fair number of connections: the cap split evenly, at least 1.
    pub fn share(&self) -> usize {
        let users = self.gate.users.load(Ordering::SeqCst).max(1);
        (self.gate.cap.load(Ordering::SeqCst) / users).max(1)
    }
    /// Someone (any download) is queued for a connection to this host.
    pub fn contended(&self) -> bool {
        self.gate.waiting.load(Ordering::SeqCst) > 0
    }
    pub async fn acquire(&self) -> HostPermit {
        acquire_on(self.gate.clone()).await
    }
    /// A slot only if one is free right now (never queues, so it never makes others yield).
    pub fn try_acquire(&self) -> Option<HostPermit> {
        let permit = self.gate.sem.clone().try_acquire_owned().ok()?;
        Some(HostPermit { permit: Some(permit), gate: self.gate.clone() })
    }
}

impl Drop for HostUser {
    fn drop(&mut self) {
        self.gate.users.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn host_of(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or("").to_owned()
}
