use rand::Rng;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Exponential backoff with jitter retry policy.
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
    /// Jitter ratio in [0.0, 1.0], e.g. 0.25 applies +/-25% random jitter.
    pub jitter_ratio: f64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            base_delay_ms: 500,
            max_delay_ms: 30_000,
            jitter_ratio: 0.25,
        }
    }
}

impl RetryPolicy {
    pub fn new(max_retries: u32, base_delay_ms: u64, max_delay_ms: u64) -> Self {
        Self {
            max_retries,
            base_delay_ms: base_delay_ms.max(1),
            max_delay_ms: max_delay_ms.max(base_delay_ms.max(1)),
            jitter_ratio: 0.25,
        }
    }

    /// Computes delay for zero-based `attempt` (0 = first retry), respecting optional `Retry-After`.
    pub fn delay_for_attempt(&self, attempt: u32, retry_after_ms: Option<u64>) -> Duration {
        let shift = attempt.min(16);
        let exp_ms = self
            .base_delay_ms
            .saturating_mul(1u64 << shift)
            .min(self.max_delay_ms);

        let jitter = self.jitter_ratio.clamp(0.0, 1.0);
        let jittered_ms = if jitter > 0.0 {
            let mut rng = rand::thread_rng();
            let factor = rng.gen_range((1.0 - jitter)..=(1.0 + jitter));
            ((exp_ms as f64) * factor).round().max(1.0) as u64
        } else {
            exp_ms
        };

        let final_ms = match retry_after_ms {
            Some(ra) => ra.max(jittered_ms).min(self.max_delay_ms),
            None => jittered_ms,
        };
        Duration::from_millis(final_ms)
    }
}

/// Circuit breaker operational state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Debug)]
struct CircuitInner {
    state: CircuitState,
    consecutive_failures: u32,
    failure_threshold: u32,
    recovery_timeout: Duration,
    opened_at: Option<Instant>,
    half_open_in_flight: u32,
    half_open_max_probes: u32,
}

/// Thread-safe circuit breaker supporting Closed -> Open -> HalfOpen recovery probing.
#[derive(Debug, Clone)]
pub struct CircuitBreaker {
    inner: Arc<Mutex<CircuitInner>>,
}

impl CircuitBreaker {
    pub fn new(failure_threshold: u32, recovery_timeout: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(CircuitInner {
                state: CircuitState::Closed,
                consecutive_failures: 0,
                failure_threshold: failure_threshold.max(1),
                recovery_timeout,
                opened_at: None,
                half_open_in_flight: 0,
                half_open_max_probes: 1,
            })),
        }
    }

    /// Checks whether a request may proceed. Transitions `Open -> HalfOpen` once recovery elapses.
    pub fn allow_request(&self) -> bool {
        let mut guard = self.inner.lock().expect("circuit breaker lock poisoned");
        match guard.state {
            CircuitState::Closed => true,
            CircuitState::Open => {
                if let Some(opened) = guard.opened_at {
                    if opened.elapsed() >= guard.recovery_timeout {
                        guard.state = CircuitState::HalfOpen;
                        guard.half_open_in_flight = 1;
                        return true;
                    }
                }
                false
            }
            CircuitState::HalfOpen => {
                if guard.half_open_in_flight < guard.half_open_max_probes {
                    guard.half_open_in_flight += 1;
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Records a successful request, closing the circuit and clearing failures.
    pub fn record_success(&self) {
        let mut guard = self.inner.lock().expect("circuit breaker lock poisoned");
        guard.state = CircuitState::Closed;
        guard.consecutive_failures = 0;
        guard.opened_at = None;
        guard.half_open_in_flight = 0;
    }

    /// Records a failed request, opening the circuit when threshold is reached or a probe fails.
    pub fn record_failure(&self) {
        let mut guard = self.inner.lock().expect("circuit breaker lock poisoned");
        guard.consecutive_failures = guard.consecutive_failures.saturating_add(1);
        match guard.state {
            CircuitState::Closed => {
                if guard.consecutive_failures >= guard.failure_threshold {
                    guard.state = CircuitState::Open;
                    guard.opened_at = Some(Instant::now());
                }
            }
            CircuitState::HalfOpen => {
                guard.state = CircuitState::Open;
                guard.opened_at = Some(Instant::now());
                guard.half_open_in_flight = 0;
            }
            CircuitState::Open => {
                guard.opened_at = Some(Instant::now());
            }
        }
    }

    /// Returns the current circuit state (accounting for elapsed recovery timeout).
    pub fn state(&self) -> CircuitState {
        let guard = self.inner.lock().expect("circuit breaker lock poisoned");
        if guard.state == CircuitState::Open {
            if let Some(opened) = guard.opened_at {
                if opened.elapsed() >= guard.recovery_timeout {
                    return CircuitState::HalfOpen;
                }
            }
        }
        guard.state
    }

    pub fn consecutive_failures(&self) -> u32 {
        self.inner
            .lock()
            .expect("circuit breaker lock poisoned")
            .consecutive_failures
    }
}
