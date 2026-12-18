use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Token-bucket speed limiter shared by all tasks of a download (or globally).
/// `rate` is bytes per second; 0 means unlimited. Burst is a quarter second.
#[derive(Debug)]
pub struct Limiter {
    rate: AtomicU64,
    state: Mutex<(f64, Instant)>,
}

impl Limiter {
    pub fn new(bytes_per_sec: u64) -> Self {
        Self { rate: AtomicU64::new(bytes_per_sec), state: Mutex::new((0.0, Instant::now())) }
    }
    pub fn set_rate(&self, bytes_per_sec: u64) {
        self.rate.store(bytes_per_sec, Ordering::SeqCst);
    }
    pub fn rate(&self) -> u64 {
        self.rate.load(Ordering::SeqCst)
    }
    /// How long the caller must wait after taking `n` bytes.
    fn take(&self, n: u64) -> Duration {
        let rate = self.rate() as f64;
        if rate <= 0.0 {
            return Duration::ZERO;
        }
        let mut st = self.state.lock().unwrap();
        let now = Instant::now();
        let elapsed = now.duration_since(st.1).as_secs_f64();
        st.1 = now;
        st.0 = (st.0 + elapsed * rate).min(rate / 4.0) - n as f64;
        if st.0 < 0.0 {
            Duration::from_secs_f64(-st.0 / rate)
        } else {
            Duration::ZERO
        }
    }
    pub async fn acquire(&self, n: u64) {
        let wait = self.take(n);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }
}
