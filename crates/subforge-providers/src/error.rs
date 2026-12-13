use thiserror::Error;

/// Unified error type for provider requests, rate limiting, circuit breaking, and secret storage.
#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("provider '{provider}' rate limited (retry_after_ms={retry_after_ms:?}): {message}")]
    RateLimited {
        provider: String,
        retry_after_ms: Option<u64>,
        message: String,
    },

    #[error("provider '{provider}' authentication failed: {message}")]
    Unauthorized { provider: String, message: String },

    #[error("provider '{provider}' circuit breaker is open")]
    CircuitOpen { provider: String },

    #[error("provider '{provider}' request timed out after {timeout_ms}ms")]
    Timeout { provider: String, timeout_ms: u64 },

    #[error("provider '{provider}' network error: {message}")]
    Network { provider: String, message: String },

    #[error("provider '{provider}' API error (HTTP {status}): {message}")]
    ApiError {
        provider: String,
        status: u16,
        message: String,
    },

    #[error("provider '{provider}' returned invalid response: {message}")]
    InvalidResponse { provider: String, message: String },

    #[error("all configured providers failed: {}", errors.join("; "))]
    AllProvidersFailed { errors: Vec<String> },

    #[error("estimated cost ${estimated_usd:.4} would exceed budget limit ${budget_usd:.4}")]
    BudgetExceeded { estimated_usd: f64, budget_usd: f64 },

    #[error("secret store error: {0}")]
    SecretStore(String),

    #[error("invalid provider configuration: {0}")]
    Config(String),
}

impl ProviderError {
    /// Returns true if retrying the same provider after backoff makes sense.
    pub fn is_retryable(&self) -> bool {
        match self {
            ProviderError::RateLimited { .. }
            | ProviderError::Timeout { .. }
            | ProviderError::Network { .. } => true,
            ProviderError::ApiError { status, .. } => {
                *status == 408 || *status == 429 || (*status >= 500 && *status < 600)
            }
            _ => false,
        }
    }

    pub fn is_rate_limit(&self) -> bool {
        matches!(self, ProviderError::RateLimited { .. })
            || matches!(self, ProviderError::ApiError { status: 429, .. })
    }

    pub fn retry_after_ms(&self) -> Option<u64> {
        match self {
            ProviderError::RateLimited { retry_after_ms, .. } => *retry_after_ms,
            _ => None,
        }
    }
}
