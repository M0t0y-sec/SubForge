use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tokio::time::{Duration, Instant};

#[derive(Debug)]
struct BucketState {
    capacity: f64,
    tokens: f64,
    refill_per_sec: f64,
    last_refill: Instant,
}

/// Async token-bucket rate limiter supporting fractional refill rates.
#[derive(Debug, Clone)]
pub struct TokenBucket {
    state: Arc<Mutex<BucketState>>,
}

impl TokenBucket {
    /// Creates a token bucket refilling `per_minute` tokens every 60 seconds.
    pub fn per_minute(per_minute: u32) -> Self {
        let cap = (per_minute.max(1)) as f64;
        Self::new(cap, cap / 60.0)
    }

    pub fn new(capacity: f64, refill_per_sec: f64) -> Self {
        let cap = capacity.max(1.0);
        let rate = refill_per_sec.max(0.0001);
        Self {
            state: Arc::new(Mutex::new(BucketState {
                capacity: cap,
                tokens: cap,
                refill_per_sec: rate,
                last_refill: Instant::now(),
            })),
        }
    }

    fn refill_locked(state: &mut BucketState, now: Instant) {
        let elapsed = now.saturating_duration_since(state.last_refill).as_secs_f64();
        if elapsed > 0.0 {
            state.tokens = (state.tokens + elapsed * state.refill_per_sec).min(state.capacity);
            state.last_refill = now;
        }
    }

    /// Attempts to consume `amount` tokens immediately without waiting.
    pub fn try_acquire(&self, amount: f64) -> bool {
        let mut guard = self.state.lock().expect("token bucket lock poisoned");
        let now = Instant::now();
        Self::refill_locked(&mut guard, now);
        let needed = amount.max(0.0).min(guard.capacity);
        if guard.tokens >= needed {
            guard.tokens -= needed;
            true
        } else {
            false
        }
    }

    /// Waits until `amount` tokens are available and consumes them.
    pub async fn acquire(&self, amount: f64) {
        loop {
            let wait_duration = {
                let mut guard = self.state.lock().expect("token bucket lock poisoned");
                let now = Instant::now();
                Self::refill_locked(&mut guard, now);
                let needed = amount.max(0.0).min(guard.capacity);
                if guard.tokens >= needed {
                    guard.tokens -= needed;
                    return;
                }
                let deficit = needed - guard.tokens;
                let secs = (deficit / guard.refill_per_sec).max(0.005);
                Duration::from_secs_f64(secs)
            };
            tokio::time::sleep(wait_duration).await;
        }
    }

    /// Returns currently available tokens after applying refill.
    pub fn available_tokens(&self) -> f64 {
        let mut guard = self.state.lock().expect("token bucket lock poisoned");
        Self::refill_locked(&mut guard, Instant::now());
        guard.tokens
    }
}

/// Dual token-bucket rate limiter enforcing both RPM (requests/min) and TPM (tokens/min).
#[derive(Debug, Clone)]
pub struct RateLimiter {
    rpm: TokenBucket,
    tpm: TokenBucket,
}

impl RateLimiter {
    pub fn new(rpm_limit: u32, tpm_limit: u32) -> Self {
        Self {
            rpm: TokenBucket::per_minute(rpm_limit),
            tpm: TokenBucket::per_minute(tpm_limit),
        }
    }

    pub async fn acquire(&self, estimated_tokens: u32) {
        self.rpm.acquire(1.0).await;
        if estimated_tokens > 0 {
            self.tpm.acquire(estimated_tokens as f64).await;
        }
    }

    pub fn try_acquire(&self, estimated_tokens: u32) -> bool {
        if !self.rpm.try_acquire(1.0) {
            return false;
        }
        if estimated_tokens > 0 && !self.tpm.try_acquire(estimated_tokens as f64) {
            return false;
        }
        true
    }
}

#[derive(Debug)]
struct AimdState {
    current_limit: usize,
    min_limit: usize,
    max_limit: usize,
    in_flight: usize,
    consecutive_successes: u32,
    additive_threshold: u32,
}

#[derive(Debug)]
struct AimdInner {
    state: Mutex<AimdState>,
    notify: Notify,
}

/// RAII permit representing one active in-flight request slot.
#[derive(Debug)]
pub struct ConcurrencyPermit {
    inner: Arc<AimdInner>,
}

impl Drop for ConcurrencyPermit {
    fn drop(&mut self) {
        {
            let mut guard = self.inner.state.lock().expect("AIMD lock poisoned");
            guard.in_flight = guard.in_flight.saturating_sub(1);
        }
        self.inner.notify.notify_one();
    }
}

/// AIMD (Additive Increase / Multiplicative Decrease) adaptive concurrency controller.
/// Halves concurrency on HTTP 429 rate-limit signals and increments by 1 after a streak of successes.
#[derive(Debug, Clone)]
pub struct AimdController {
    inner: Arc<AimdInner>,
}

impl AimdController {
    pub fn new(initial_limit: usize, max_limit: usize) -> Self {
        Self::with_threshold(initial_limit, 1, max_limit, 5)
    }

    pub fn with_threshold(
        initial_limit: usize,
        min_limit: usize,
        max_limit: usize,
        additive_threshold: u32,
    ) -> Self {
        let min_l = min_limit.max(1);
        let max_l = max_limit.max(min_l);
        let init_l = initial_limit.clamp(min_l, max_l);
        Self {
            inner: Arc::new(AimdInner {
                state: Mutex::new(AimdState {
                    current_limit: init_l,
                    min_limit: min_l,
                    max_limit: max_l,
                    in_flight: 0,
                    consecutive_successes: 0,
                    additive_threshold: additive_threshold.max(1),
                }),
                notify: Notify::new(),
            }),
        }
    }

    /// Acquires an execution slot, waiting asynchronously if at the current concurrency ceiling.
    pub async fn acquire_permit(&self) -> ConcurrencyPermit {
        loop {
            let notified = self.inner.notify.notified();
            {
                let mut guard = self.inner.state.lock().expect("AIMD lock poisoned");
                if guard.in_flight < guard.current_limit {
                    guard.in_flight += 1;
                    return ConcurrencyPermit {
                        inner: Arc::clone(&self.inner),
                    };
                }
            }
            notified.await;
        }
    }

    /// Records a successful API call; additively increases concurrency after reaching threshold.
    pub fn on_success(&self) -> usize {
        let (new_limit, increased) = {
            let mut guard = self.inner.state.lock().expect("AIMD lock poisoned");
            guard.consecutive_successes += 1;
            if guard.consecutive_successes >= guard.additive_threshold {
                guard.consecutive_successes = 0;
                if guard.current_limit < guard.max_limit {
                    guard.current_limit += 1;
                    (guard.current_limit, true)
                } else {
                    (guard.current_limit, false)
                }
            } else {
                (guard.current_limit, false)
            }
        };
        if increased {
            self.inner.notify.notify_one();
        }
        new_limit
    }

    /// Multiplicatively halves the concurrency limit on a 429 rate-limit response.
    pub fn on_rate_limit(&self) -> usize {
        let mut guard = self.inner.state.lock().expect("AIMD lock poisoned");
        guard.consecutive_successes = 0;
        guard.current_limit = (guard.current_limit / 2).max(guard.min_limit);
        guard.current_limit
    }

    pub fn current_limit(&self) -> usize {
        self.inner
            .state
            .lock()
            .expect("AIMD lock poisoned")
            .current_limit
    }

    pub fn max_limit(&self) -> usize {
        self.inner
            .state
            .lock()
            .expect("AIMD lock poisoned")
            .max_limit
    }

    pub fn in_flight(&self) -> usize {
        self.inner
            .state
            .lock()
            .expect("AIMD lock poisoned")
            .in_flight
    }
}
