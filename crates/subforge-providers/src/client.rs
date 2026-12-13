use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config::{FailoverChain, ProviderConfig, ProviderKind, ProviderStatus};
use crate::cost::{estimate_cost, estimate_tokens, now_epoch_ms, CostLedger, TokenUsage, UsageRecord};
use crate::error::ProviderError;
use crate::rate_limit::{AimdController, RateLimiter};
use crate::resilience::{CircuitBreaker, CircuitState, RetryPolicy};
use crate::secrets::SecretStore;

/// Role of a chat message in a unified LLM request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    System,
    User,
    Assistant,
}

/// A single chat message with optional prompt-caching hint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
    /// When true, provider adapters that support explicit prompt caching (e.g. Anthropic)
    /// attach cache-control directives to this block.
    #[serde(default)]
    pub cache_control: bool,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::System,
            content: content.into(),
            cache_control: false,
        }
    }

    pub fn system_cached(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::System,
            content: content.into(),
            cache_control: true,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::User,
            content: content.into(),
            cache_control: false,
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Assistant,
            content: content.into(),
            cache_control: false,
        }
    }
}

/// Unified async chat completion request across OpenAI-compatible, Claude, and Gemini APIs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub json_mode: bool,
    /// Pipeline stage label recorded in the cost ledger (e.g. "film_brief", "translate", "polish").
    #[serde(default = "default_stage")]
    pub stage: String,
}

fn default_stage() -> String {
    "chat".to_string()
}

impl ChatRequest {
    pub fn new(messages: Vec<ChatMessage>) -> Self {
        Self {
            messages,
            model: None,
            temperature: Some(0.2),
            max_tokens: None,
            json_mode: false,
            stage: default_stage(),
        }
    }

    pub fn with_json_mode(mut self, enabled: bool) -> Self {
        self.json_mode = enabled;
        self
    }

    pub fn with_stage(mut self, stage: impl Into<String>) -> Self {
        self.stage = stage.into();
        self
    }

    pub fn with_temperature(mut self, temperature: f32) -> Self {
        self.temperature = Some(temperature);
        self
    }

    pub fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = Some(max_tokens);
        self
    }

    pub fn estimated_prompt_tokens(&self) -> u32 {
        self.messages
            .iter()
            .map(|m| estimate_tokens(&m.content) + 4)
            .sum()
    }
}

/// Unified chat completion response with usage & cost attribution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatResponse {
    pub content: String,
    pub model: String,
    pub provider_id: String,
    pub usage: TokenUsage,
    pub cost_usd: f64,
    pub cache_savings_usd: f64,
    pub latency_ms: u64,
}

/// Result of testing connectivity and latency for a provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PingResult {
    pub provider_id: String,
    pub reachable: bool,
    pub latency_ms: u64,
    pub status_code: Option<u16>,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
struct ProviderStats {
    last_latency_ms: Option<u64>,
    last_error: Option<String>,
    total_requests: u64,
    total_cost_usd: f64,
}

struct ProviderRuntime {
    config: ProviderConfig,
    rate_limiter: RateLimiter,
    aimd: AimdController,
    circuit_breaker: CircuitBreaker,
    retry_policy: RetryPolicy,
    stats: Mutex<ProviderStats>,
}

impl ProviderRuntime {
    fn new(config: ProviderConfig) -> Self {
        let rate_limiter = RateLimiter::new(config.rpm_limit, config.tpm_limit);
        let aimd = AimdController::new(config.initial_concurrency, config.max_concurrency);
        let circuit_breaker = CircuitBreaker::new(
            config.circuit_failure_threshold,
            Duration::from_millis(config.circuit_recovery_ms),
        );
        let retry_policy = RetryPolicy::new(config.max_retries, config.base_retry_delay_ms, 30_000);
        Self {
            config,
            rate_limiter,
            aimd,
            circuit_breaker,
            retry_policy,
            stats: Mutex::new(ProviderStats::default()),
        }
    }

    fn status(&self) -> ProviderStatus {
        let circuit_state = self.circuit_breaker.state();
        let stats = self.stats.lock().expect("provider stats poisoned");
        ProviderStatus {
            provider_id: self.config.id.clone(),
            name: self.config.name.clone(),
            kind: self.config.kind,
            model: self.config.model.clone(),
            enabled: self.config.enabled,
            healthy: self.config.enabled && circuit_state != CircuitState::Open,
            circuit_state,
            current_concurrency_limit: self.aimd.current_limit(),
            max_concurrency_limit: self.aimd.max_limit(),
            in_flight: self.aimd.in_flight(),
            consecutive_failures: self.circuit_breaker.consecutive_failures(),
            last_latency_ms: stats.last_latency_ms,
            last_error: stats.last_error.clone(),
            total_requests: stats.total_requests,
            total_cost_usd: stats.total_cost_usd,
        }
    }
}

/// Resilient multi-provider LLM client with per-provider rate limiting, AIMD concurrency,
/// exponential backoff + jitter retries, circuit breakers, automatic failover, and cost tracking.
pub struct ProviderClient {
    http: reqwest::Client,
    runtimes: Vec<Arc<ProviderRuntime>>,
    budget_limit_usd: Option<f64>,
    ledger: Arc<CostLedger>,
    secret_store: Option<Arc<dyn SecretStore>>,
}

impl ProviderClient {
    pub fn new(chain: FailoverChain) -> Result<Self, ProviderError> {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(16)
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Some(Duration::from_secs(30)))
            .build()
            .map_err(|e| ProviderError::Config(format!("failed to build HTTP client: {e}")))?;

        let mut providers = chain.providers;
        providers.sort_by_key(|p| p.priority);
        let runtimes = providers
            .into_iter()
            .map(|cfg| Arc::new(ProviderRuntime::new(cfg)))
            .collect();

        Ok(Self {
            http,
            runtimes,
            budget_limit_usd: chain.budget_limit_usd,
            ledger: CostLedger::new(),
            secret_store: None,
        })
    }

    pub fn with_secret_store(mut self, store: Arc<dyn SecretStore>) -> Self {
        self.secret_store = Some(store);
        self
    }

    pub fn with_ledger(mut self, ledger: Arc<CostLedger>) -> Self {
        self.ledger = ledger;
        self
    }

    pub fn ledger(&self) -> Arc<CostLedger> {
        Arc::clone(&self.ledger)
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    pub fn statuses(&self) -> Vec<ProviderStatus> {
        self.runtimes.iter().map(|rt| rt.status()).collect()
    }

    /// Returns the AIMD controller for a provider ID (useful for telemetry and tests).
    pub fn aimd_for(&self, provider_id: &str) -> Option<AimdController> {
        self.runtimes
            .iter()
            .find(|rt| rt.config.id == provider_id)
            .map(|rt| rt.aimd.clone())
    }

    fn resolve_api_key(&self, config: &ProviderConfig) -> Result<Option<String>, ProviderError> {
        if let Some(key) = &config.api_key {
            if !key.trim().is_empty() {
                return Ok(Some(key.clone()));
            }
        }
        if let Some(store) = &self.secret_store {
            let lookup_key = config.api_key_ref.as_deref().unwrap_or(&config.id);
            if let Some(secret) = store.get_secret(lookup_key)? {
                if !secret.trim().is_empty() {
                    return Ok(Some(secret));
                }
            }
        }
        if config.kind.requires_api_key() {
            Ok(None)
        } else {
            Ok(None)
        }
    }

    /// Executes a unified chat completion request across the configured failover chain.
    pub async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse, ProviderError> {
        let enabled: Vec<Arc<ProviderRuntime>> = self
            .runtimes
            .iter()
            .filter(|rt| rt.config.enabled)
            .cloned()
            .collect();

        if enabled.is_empty() {
            return Err(ProviderError::Config(
                "no enabled providers in failover chain".into(),
            ));
        }

        let estimated_prompt = request.estimated_prompt_tokens();
        let estimated_completion = request.max_tokens.unwrap_or(estimated_prompt.min(1024));

        // Pre-flight budget check against the primary enabled provider.
        if let Some(primary) = enabled.first() {
            let model = request.model.as_deref().unwrap_or(&primary.config.model);
            let pre_usage = TokenUsage::new(estimated_prompt, 0, estimated_completion);
            let pre_cost = estimate_cost(primary.config.kind, model, &pre_usage);
            self.ledger
                .check_budget(pre_cost.cost_usd, self.budget_limit_usd)?;
        }

        let mut errors = Vec::new();

        for rt in enabled {
            if !rt.circuit_breaker.allow_request() {
                let err = ProviderError::CircuitOpen {
                    provider: rt.config.id.clone(),
                };
                tracing::warn!(provider = %rt.config.id, "skipping provider with open circuit breaker");
                errors.push(err.to_string());
                continue;
            }

            let api_key = match self.resolve_api_key(&rt.config) {
                Ok(key) => key,
                Err(e) => {
                    errors.push(e.to_string());
                    continue;
                }
            };

            if rt.config.kind.requires_api_key() && api_key.is_none() {
                let err = ProviderError::Unauthorized {
                    provider: rt.config.id.clone(),
                    message: "missing API key".into(),
                };
                errors.push(err.to_string());
                continue;
            }

            match self
                .execute_with_retries(&rt, request, api_key.as_deref(), estimated_prompt)
                .await
            {
                Ok(response) => return Ok(response),
                Err(err) => {
                    tracing::warn!(
                        provider = %rt.config.id,
                        error = %err,
                        "provider failed; attempting failover if available"
                    );
                    {
                        let mut stats = rt.stats.lock().expect("provider stats poisoned");
                        stats.last_error = Some(err.to_string());
                    }
                    errors.push(err.to_string());
                }
            }
        }

        Err(ProviderError::AllProvidersFailed { errors })
    }

    async fn execute_with_retries(
        &self,
        rt: &ProviderRuntime,
        request: &ChatRequest,
        api_key: Option<&str>,
        estimated_prompt: u32,
    ) -> Result<ChatResponse, ProviderError> {
        let mut attempt: u32 = 0;

        loop {
            let _permit = rt.aimd.acquire_permit().await;
            rt.rate_limiter.acquire(estimated_prompt).await;

            let started = Instant::now();
            let result = self.dispatch_single(&rt.config, request, api_key).await;
            let elapsed_ms = started.elapsed().as_millis() as u64;

            match result {
                Ok((content, model, usage)) => {
                    rt.aimd.on_success();
                    rt.circuit_breaker.record_success();

                    let cost = estimate_cost(rt.config.kind, &model, &usage);
                    self.ledger.record(UsageRecord {
                        timestamp_ms: now_epoch_ms(),
                        provider_id: rt.config.id.clone(),
                        kind: rt.config.kind,
                        model: model.clone(),
                        stage: request.stage.clone(),
                        usage,
                        cost_usd: cost.cost_usd,
                        cache_savings_usd: cost.cache_savings_usd,
                        latency_ms: elapsed_ms,
                    });

                    {
                        let mut stats = rt.stats.lock().expect("provider stats poisoned");
                        stats.last_latency_ms = Some(elapsed_ms);
                        stats.last_error = None;
                        stats.total_requests += 1;
                        stats.total_cost_usd += cost.cost_usd;
                    }

                    return Ok(ChatResponse {
                        content,
                        model,
                        provider_id: rt.config.id.clone(),
                        usage,
                        cost_usd: cost.cost_usd,
                        cache_savings_usd: cost.cache_savings_usd,
                        latency_ms: elapsed_ms,
                    });
                }
                Err(err) => {
                    if err.is_rate_limit() {
                        let new_limit = rt.aimd.on_rate_limit();
                        tracing::warn!(
                            provider = %rt.config.id,
                            new_concurrency = new_limit,
                            attempt,
                            "429 rate limit received; AIMD halved concurrency"
                        );
                    }

                    // Drop permit before sleeping so other requests aren't blocked needlessly.
                    drop(_permit);

                    if err.is_retryable() && attempt < rt.retry_policy.max_retries {
                        let delay = rt
                            .retry_policy
                            .delay_for_attempt(attempt, err.retry_after_ms());
                        tracing::debug!(
                            provider = %rt.config.id,
                            attempt,
                            delay_ms = delay.as_millis() as u64,
                            "backing off before retry"
                        );
                        tokio::time::sleep(delay).await;
                        attempt += 1;
                        continue;
                    }

                    // Exhausted retries or non-retryable failure -> trip/advance circuit breaker.
                    rt.circuit_breaker.record_failure();
                    return Err(err);
                }
            }
        }
    }

    async fn dispatch_single(
        &self,
        config: &ProviderConfig,
        request: &ChatRequest,
        api_key: Option<&str>,
    ) -> Result<(String, String, TokenUsage), ProviderError> {
        let model = request
            .model
            .clone()
            .unwrap_or_else(|| config.model.clone());
        let timeout = Duration::from_millis(config.timeout_ms.max(1_000));

        match config.kind {
            ProviderKind::Claude => {
                self.dispatch_anthropic(config, &model, request, api_key, timeout)
                    .await
            }
            ProviderKind::Gemini => {
                self.dispatch_gemini(config, &model, request, api_key, timeout)
                    .await
            }
            ProviderKind::DeepL => Err(ProviderError::Config(
                "DeepL does not support chat completions; use DeepLTranslator".into(),
            )),
            _ => {
                self.dispatch_openai_compat(config, &model, request, api_key, timeout)
                    .await
            }
        }
    }

    async fn dispatch_openai_compat(
        &self,
        config: &ProviderConfig,
        model: &str,
        request: &ChatRequest,
        api_key: Option<&str>,
        timeout: Duration,
    ) -> Result<(String, String, TokenUsage), ProviderError> {
        let base = config.base_url.trim_end_matches('/');
        let url = format!("{base}/chat/completions");

        let messages: Vec<Value> = request
            .messages
            .iter()
            .map(|m| {
                let role = match m.role {
                    ChatRole::System => "system",
                    ChatRole::User => "user",
                    ChatRole::Assistant => "assistant",
                };
                json!({ "role": role, "content": m.content })
            })
            .collect();

        let mut body = json!({
            "model": model,
            "messages": messages,
        });
        if let Some(temp) = request.temperature {
            body["temperature"] = json!(temp);
        }
        if let Some(max_tokens) = request.max_tokens {
            body["max_tokens"] = json!(max_tokens);
        }
        if request.json_mode {
            body["response_format"] = json!({ "type": "json_object" });
        }
        if config.kind == ProviderKind::Ollama {
            // Keep the local Ollama model hot in VRAM across batches/jobs (no unload/reload thrash).
            body["keep_alive"] = json!("15m");
        }

        let mut req_builder = self.http.post(&url).timeout(timeout).json(&body);
        if let Some(key) = api_key {
            req_builder = req_builder.bearer_auth(key);
        }
        req_builder = apply_extra_headers(req_builder, &config.extra_headers);

        let resp = send_checked(&config.id, req_builder, config.timeout_ms).await?;
        let payload: Value = resp.json().await.map_err(|e| ProviderError::InvalidResponse {
            provider: config.id.clone(),
            message: format!("failed to decode JSON: {e}"),
        })?;

        let content = payload
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::InvalidResponse {
                provider: config.id.clone(),
                message: "missing choices[0].message.content".into(),
            })?
            .to_string();

        let resp_model = payload
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or(model)
            .to_string();

        let prompt_tokens = payload
            .pointer("/usage/prompt_tokens")
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .unwrap_or_else(|| request.estimated_prompt_tokens());
        let completion_tokens = payload
            .pointer("/usage/completion_tokens")
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .unwrap_or_else(|| estimate_tokens(&content));
        // Support both OpenAI (`prompt_tokens_details.cached_tokens`) and DeepSeek (`prompt_cache_hit_tokens`).
        let cached_tokens = payload
            .pointer("/usage/prompt_tokens_details/cached_tokens")
            .or_else(|| payload.pointer("/usage/prompt_cache_hit_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;

        let usage = TokenUsage::new(prompt_tokens, cached_tokens, completion_tokens);
        Ok((content, resp_model, usage))
    }

    async fn dispatch_anthropic(
        &self,
        config: &ProviderConfig,
        model: &str,
        request: &ChatRequest,
        api_key: Option<&str>,
        timeout: Duration,
    ) -> Result<(String, String, TokenUsage), ProviderError> {
        let base = config.base_url.trim_end_matches('/');
        let url = format!("{base}/messages");

        let mut system_blocks = Vec::new();
        let mut messages = Vec::new();

        for m in &request.messages {
            match m.role {
                ChatRole::System => {
                    let mut block = json!({
                        "type": "text",
                        "text": m.content,
                    });
                    if m.cache_control {
                        block["cache_control"] = json!({ "type": "ephemeral" });
                    }
                    system_blocks.push(block);
                }
                ChatRole::User => {
                    messages.push(json!({ "role": "user", "content": m.content }));
                }
                ChatRole::Assistant => {
                    messages.push(json!({ "role": "assistant", "content": m.content }));
                }
            }
        }

        let mut body = json!({
            "model": model,
            "max_tokens": request.max_tokens.unwrap_or(4096),
            "messages": messages,
        });
        if !system_blocks.is_empty() {
            body["system"] = Value::Array(system_blocks);
        }
        if let Some(temp) = request.temperature {
            body["temperature"] = json!(temp);
        }

        let mut req_builder = self
            .http
            .post(&url)
            .timeout(timeout)
            .header("anthropic-version", "2023-06-01")
            .json(&body);
        if let Some(key) = api_key {
            req_builder = req_builder.header("x-api-key", key);
        }
        req_builder = apply_extra_headers(req_builder, &config.extra_headers);

        let resp = send_checked(&config.id, req_builder, config.timeout_ms).await?;
        let payload: Value = resp.json().await.map_err(|e| ProviderError::InvalidResponse {
            provider: config.id.clone(),
            message: format!("failed to decode Anthropic JSON: {e}"),
        })?;

        let content = payload
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|b| b.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("")
            })
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ProviderError::InvalidResponse {
                provider: config.id.clone(),
                message: "missing text blocks in Anthropic response".into(),
            })?;

        let resp_model = payload
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or(model)
            .to_string();

        let input_tokens = payload
            .pointer("/usage/input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let cached_read = payload
            .pointer("/usage/cache_read_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let output_tokens = payload
            .pointer("/usage/output_tokens")
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .unwrap_or_else(|| estimate_tokens(&content));

        // Anthropic reports `input_tokens` as uncached input + `cache_read_input_tokens` separately.
        let total_prompt = input_tokens.saturating_add(cached_read);
        let usage = TokenUsage::new(total_prompt, cached_read, output_tokens);
        Ok((content, resp_model, usage))
    }

    async fn dispatch_gemini(
        &self,
        config: &ProviderConfig,
        model: &str,
        request: &ChatRequest,
        api_key: Option<&str>,
        timeout: Duration,
    ) -> Result<(String, String, TokenUsage), ProviderError> {
        let base = config.base_url.trim_end_matches('/');
        let url = format!("{base}/models/{model}:generateContent");

        let mut system_parts = Vec::new();
        let mut contents = Vec::new();
        for m in &request.messages {
            match m.role {
                ChatRole::System => system_parts.push(json!({ "text": m.content })),
                ChatRole::User => contents.push(json!({
                    "role": "user",
                    "parts": [{ "text": m.content }]
                })),
                ChatRole::Assistant => contents.push(json!({
                    "role": "model",
                    "parts": [{ "text": m.content }]
                })),
            }
        }

        let mut gen_config = serde_json::Map::new();
        if let Some(temp) = request.temperature {
            gen_config.insert("temperature".into(), json!(temp));
        }
        if let Some(max_tokens) = request.max_tokens {
            gen_config.insert("maxOutputTokens".into(), json!(max_tokens));
        }
        if request.json_mode {
            gen_config.insert("responseMimeType".into(), json!("application/json"));
        }

        let mut body = json!({
            "contents": contents,
            "generationConfig": Value::Object(gen_config),
        });
        if !system_parts.is_empty() {
            body["systemInstruction"] = json!({ "parts": system_parts });
        }

        let mut req_builder = self.http.post(&url).timeout(timeout).json(&body);
        if let Some(key) = api_key {
            req_builder = req_builder.header("x-goog-api-key", key);
        }
        req_builder = apply_extra_headers(req_builder, &config.extra_headers);

        let resp = send_checked(&config.id, req_builder, config.timeout_ms).await?;
        let payload: Value = resp.json().await.map_err(|e| ProviderError::InvalidResponse {
            provider: config.id.clone(),
            message: format!("failed to decode Gemini JSON: {e}"),
        })?;

        let content = payload
            .pointer("/candidates/0/content/parts")
            .and_then(Value::as_array)
            .map(|parts| {
                parts
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("")
            })
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ProviderError::InvalidResponse {
                provider: config.id.clone(),
                message: "missing candidates[0].content.parts text in Gemini response".into(),
            })?;

        let prompt_tokens = payload
            .pointer("/usageMetadata/promptTokenCount")
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .unwrap_or_else(|| request.estimated_prompt_tokens());
        let cached_tokens = payload
            .pointer("/usageMetadata/cachedContentTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let completion_tokens = payload
            .pointer("/usageMetadata/candidatesTokenCount")
            .and_then(Value::as_u64)
            .map(|v| v as u32)
            .unwrap_or_else(|| estimate_tokens(&content));

        let usage = TokenUsage::new(prompt_tokens, cached_tokens, completion_tokens);
        Ok((content, model.to_string(), usage))
    }

    /// Tests connectivity and round-trip latency for a provider config.
    pub async fn ping(&self, config: &ProviderConfig) -> PingResult {
        let api_key = self.resolve_api_key(config).ok().flatten();
        ping_provider(&self.http, config, api_key.as_deref()).await
    }
}

/// Standalone latency & reachability probe for any `ProviderConfig`.
pub async fn ping_provider(
    client: &reqwest::Client,
    config: &ProviderConfig,
    api_key: Option<&str>,
) -> PingResult {
    let base = config.base_url.trim_end_matches('/');
    let timeout = Duration::from_millis(config.timeout_ms.clamp(1_000, 15_000));
    let key = api_key.or(config.api_key.as_deref());

    let (url, builder) = match config.kind {
        ProviderKind::Claude => {
            let url = format!("{base}/models");
            let mut b = client
                .get(&url)
                .timeout(timeout)
                .header("anthropic-version", "2023-06-01");
            if let Some(k) = key {
                b = b.header("x-api-key", k);
            }
            (url, b)
        }
        ProviderKind::Gemini => {
            let url = format!("{base}/models");
            let mut b = client.get(&url).timeout(timeout);
            if let Some(k) = key {
                b = b.header("x-goog-api-key", k);
            }
            (url, b)
        }
        ProviderKind::DeepL => {
            let url = format!("{base}/v2/usage");
            let mut b = client.get(&url).timeout(timeout);
            if let Some(k) = key {
                b = b.header("Authorization", format!("DeepL-Auth-Key {k}"));
            }
            (url, b)
        }
        _ => {
            let url = format!("{base}/models");
            let mut b = client.get(&url).timeout(timeout);
            if let Some(k) = key {
                b = b.bearer_auth(k);
            }
            (url, b)
        }
    };

    let builder = apply_extra_headers(builder, &config.extra_headers);
    let started = Instant::now();
    match builder.send().await {
        Ok(resp) => {
            let latency_ms = started.elapsed().as_millis() as u64;
            let status = resp.status().as_u16();
            let reachable = resp.status().is_success();
            let error = if reachable {
                None
            } else {
                let body = resp.text().await.unwrap_or_default();
                Some(format!("HTTP {status} from {url}: {}", truncate(&body, 200)))
            };
            PingResult {
                provider_id: config.id.clone(),
                reachable,
                latency_ms,
                status_code: Some(status),
                error,
            }
        }
        Err(e) => PingResult {
            provider_id: config.id.clone(),
            reachable: false,
            latency_ms: started.elapsed().as_millis() as u64,
            status_code: None,
            error: Some(e.to_string()),
        },
    }
}

fn apply_extra_headers(
    mut builder: reqwest::RequestBuilder,
    extra: &HashMap<String, String>,
) -> reqwest::RequestBuilder {
    if extra.is_empty() {
        return builder;
    }
    let mut map = HeaderMap::new();
    for (k, v) in extra {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            map.insert(name, val);
        }
    }
    builder = builder.headers(map);
    builder
}

async fn send_checked(
    provider_id: &str,
    builder: reqwest::RequestBuilder,
    timeout_ms: u64,
) -> Result<reqwest::Response, ProviderError> {
    let resp = builder.send().await.map_err(|e| {
        if e.is_timeout() {
            ProviderError::Timeout {
                provider: provider_id.to_string(),
                timeout_ms,
            }
        } else {
            ProviderError::Network {
                provider: provider_id.to_string(),
                message: e.to_string(),
            }
        }
    })?;

    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }

    let retry_after_ms = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|secs| secs.saturating_mul(1_000));

    let code = status.as_u16();
    let body = resp.text().await.unwrap_or_default();
    let msg = truncate(&body, 300);

    match code {
        401 | 403 => Err(ProviderError::Unauthorized {
            provider: provider_id.to_string(),
            message: msg,
        }),
        429 => Err(ProviderError::RateLimited {
            provider: provider_id.to_string(),
            retry_after_ms,
            message: msg,
        }),
        _ => Err(ProviderError::ApiError {
            provider: provider_id.to_string(),
            status: code,
            message: msg,
        }),
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push_str("...");
        out
    }
}
