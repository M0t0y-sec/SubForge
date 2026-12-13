use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::resilience::CircuitState;

/// Supported LLM, local inference, and machine translation providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenAi,
    DeepSeek,
    Gemini,
    Claude,
    Qwen,
    Groq,
    DeepL,
    Ollama,
    LmStudio,
    CustomOpenAi,
}

impl ProviderKind {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::DeepSeek => "DeepSeek",
            Self::Gemini => "Google Gemini",
            Self::Claude => "Anthropic Claude",
            Self::Qwen => "Qwen (DashScope)",
            Self::Groq => "Groq",
            Self::DeepL => "DeepL",
            Self::Ollama => "Ollama (Local)",
            Self::LmStudio => "LM Studio (Local)",
            Self::CustomOpenAi => "Custom OpenAI-Compatible",
        }
    }

    pub fn default_base_url(&self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com/v1",
            Self::DeepSeek => "https://api.deepseek.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta",
            Self::Claude => "https://api.anthropic.com/v1",
            Self::Qwen => "https://dashscope.aliyuncs.com/compatible-mode/v1",
            Self::Groq => "https://api.groq.com/openai/v1",
            Self::DeepL => "https://api-free.deepl.com",
            Self::Ollama => "http://127.0.0.1:11434/v1",
            Self::LmStudio => "http://127.0.0.1:1234/v1",
            Self::CustomOpenAi => "http://127.0.0.1:8000/v1",
        }
    }

    pub fn default_model(&self) -> &'static str {
        match self {
            Self::OpenAi => "gpt-4o-mini",
            Self::DeepSeek => "deepseek-chat",
            Self::Gemini => "gemini-2.5-flash",
            Self::Claude => "claude-3-5-haiku-latest",
            Self::Qwen => "qwen-plus",
            Self::Groq => "llama-3.3-70b-versatile",
            Self::DeepL => "deepl-default",
            Self::Ollama => "qwen2.5:7b",
            Self::LmStudio => "local-model",
            Self::CustomOpenAi => "gpt-4o-mini",
        }
    }

    pub fn requires_api_key(&self) -> bool {
        !matches!(self, Self::Ollama | Self::LmStudio)
    }

    pub fn is_openai_compatible(&self) -> bool {
        matches!(
            self,
            Self::OpenAi
                | Self::DeepSeek
                | Self::Qwen
                | Self::Groq
                | Self::Ollama
                | Self::LmStudio
                | Self::CustomOpenAi
        )
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::Ollama | Self::LmStudio)
    }
}

/// Configuration for a single provider endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Key name in the OS secret store (used if `api_key` is None).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_ref: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Lower priority value is attempted first in a failover chain.
    #[serde(default)]
    pub priority: u32,
    /// Requests per minute token bucket capacity/refill.
    #[serde(default = "default_rpm")]
    pub rpm_limit: u32,
    /// Tokens per minute token bucket capacity/refill.
    #[serde(default = "default_tpm")]
    pub tpm_limit: u32,
    /// Initial AIMD concurrency window.
    #[serde(default = "default_initial_concurrency")]
    pub initial_concurrency: usize,
    /// Maximum AIMD concurrency window.
    #[serde(default = "default_max_concurrency")]
    pub max_concurrency: usize,
    /// Per-request HTTP timeout in milliseconds.
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    /// Maximum retry attempts on retryable errors before failing over.
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
    /// Base backoff delay in milliseconds for retry policy.
    #[serde(default = "default_base_retry_delay_ms")]
    pub base_retry_delay_ms: u64,
    /// Consecutive failures before tripping the circuit breaker.
    #[serde(default = "default_circuit_failure_threshold")]
    pub circuit_failure_threshold: u32,
    /// Circuit breaker open duration before probing in half-open state.
    #[serde(default = "default_circuit_recovery_ms")]
    pub circuit_recovery_ms: u64,
    #[serde(default)]
    pub extra_headers: HashMap<String, String>,
}

fn default_true() -> bool {
    true
}
fn default_rpm() -> u32 {
    60
}
fn default_tpm() -> u32 {
    120_000
}
fn default_initial_concurrency() -> usize {
    4
}
fn default_max_concurrency() -> usize {
    16
}
fn default_timeout_ms() -> u64 {
    60_000
}
fn default_max_retries() -> u32 {
    3
}
fn default_base_retry_delay_ms() -> u64 {
    500
}
fn default_circuit_failure_threshold() -> u32 {
    5
}
fn default_circuit_recovery_ms() -> u64 {
    30_000
}

impl ProviderConfig {
    pub fn new(id: impl Into<String>, kind: ProviderKind) -> Self {
        let id = id.into();
        Self {
            name: kind.display_name().to_string(),
            id,
            kind,
            base_url: kind.default_base_url().to_string(),
            model: kind.default_model().to_string(),
            api_key: None,
            api_key_ref: None,
            enabled: true,
            priority: 0,
            rpm_limit: default_rpm(),
            tpm_limit: default_tpm(),
            initial_concurrency: default_initial_concurrency(),
            max_concurrency: default_max_concurrency(),
            timeout_ms: default_timeout_ms(),
            max_retries: default_max_retries(),
            base_retry_delay_ms: default_base_retry_delay_ms(),
            circuit_failure_threshold: default_circuit_failure_threshold(),
            circuit_recovery_ms: default_circuit_recovery_ms(),
            extra_headers: HashMap::new(),
        }
    }

    pub fn with_api_key(mut self, key: impl Into<String>) -> Self {
        self.api_key = Some(key.into());
        self
    }

    pub fn with_base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into().trim_end_matches('/').to_string();
        self
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = model.into();
        self
    }

    pub fn with_priority(mut self, priority: u32) -> Self {
        self.priority = priority;
        self
    }
}

/// Live health, concurrency, and cost snapshot of a configured provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderStatus {
    pub provider_id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub model: String,
    pub enabled: bool,
    pub healthy: bool,
    pub circuit_state: CircuitState,
    pub current_concurrency_limit: usize,
    pub max_concurrency_limit: usize,
    pub in_flight: usize,
    pub consecutive_failures: u32,
    pub last_latency_ms: Option<u64>,
    pub last_error: Option<String>,
    pub total_requests: u64,
    pub total_cost_usd: f64,
}

/// Ordered failover chain of providers plus optional session cost budget.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailoverChain {
    pub providers: Vec<ProviderConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_limit_usd: Option<f64>,
}

impl FailoverChain {
    pub fn new(mut providers: Vec<ProviderConfig>) -> Self {
        providers.sort_by_key(|p| p.priority);
        Self {
            providers,
            budget_limit_usd: None,
        }
    }

    pub fn from_single(config: ProviderConfig) -> Self {
        Self {
            providers: vec![config],
            budget_limit_usd: None,
        }
    }

    pub fn with_budget_limit(mut self, usd: f64) -> Self {
        self.budget_limit_usd = Some(usd);
        self
    }

    pub fn enabled_providers(&self) -> Vec<&ProviderConfig> {
        let mut enabled: Vec<&ProviderConfig> =
            self.providers.iter().filter(|p| p.enabled).collect();
        enabled.sort_by_key(|p| p.priority);
        enabled
    }
}
