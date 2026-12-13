use serde::{Deserialize, Serialize};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::ProviderKind;
use crate::error::ProviderError;

/// Per-1M-token pricing in USD, including prompt-cache read discount.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ModelPricing {
    pub input_per_1m_usd: f64,
    pub cached_input_per_1m_usd: f64,
    pub output_per_1m_usd: f64,
}

impl ModelPricing {
    pub const FREE: Self = Self {
        input_per_1m_usd: 0.0,
        cached_input_per_1m_usd: 0.0,
        output_per_1m_usd: 0.0,
    };
}

/// Token consumption reported by (or estimated for) a provider request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: u32,
    pub cached_prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

impl TokenUsage {
    pub fn new(prompt_tokens: u32, cached_prompt_tokens: u32, completion_tokens: u32) -> Self {
        let cached = cached_prompt_tokens.min(prompt_tokens);
        Self {
            prompt_tokens,
            cached_prompt_tokens: cached,
            completion_tokens,
            total_tokens: prompt_tokens.saturating_add(completion_tokens),
        }
    }

    pub fn uncached_prompt_tokens(&self) -> u32 {
        self.prompt_tokens.saturating_sub(self.cached_prompt_tokens)
    }
}

/// Result of computing cost with and without prompt caching.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CostEstimate {
    pub cost_usd: f64,
    pub uncached_cost_usd: f64,
    pub cache_savings_usd: f64,
}

/// Single persisted/in-memory billing entry for a provider call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageRecord {
    pub timestamp_ms: u64,
    pub provider_id: String,
    pub kind: ProviderKind,
    pub model: String,
    pub stage: String,
    pub usage: TokenUsage,
    pub cost_usd: f64,
    pub cache_savings_usd: f64,
    pub latency_ms: u64,
}

/// Heuristic token estimator supporting mixed CJK and Latin text without external tokenizer files.
pub fn estimate_tokens(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    let mut cjk_chars = 0usize;
    let mut other_chars = 0usize;
    for ch in text.chars() {
        if is_cjk(ch) {
            cjk_chars += 1;
        } else {
            other_chars += 1;
        }
    }
    // CJK characters average ~1.2 tokens; Latin/ASCII text averages ~0.25 tokens per char.
    let est = (cjk_chars as f64 * 1.2) + (other_chars as f64 / 4.0);
    est.ceil().max(1.0) as u32
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF // Hiragana / Katakana
            | 0x3400..=0x4DBF // CJK Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xAC00..=0xD7AF // Hangul
            | 0xF900..=0xFAFF // CJK Compatibility
    )
}

/// Looks up realistic per-1M-token USD pricing for known models, including prompt-cache discounts.
pub fn lookup_pricing(kind: ProviderKind, model: &str) -> ModelPricing {
    if kind.is_local() {
        return ModelPricing::FREE;
    }
    let m = model.to_ascii_lowercase();
    match kind {
        ProviderKind::OpenAi | ProviderKind::CustomOpenAi => {
            if m.contains("gpt-4o-mini") || m.contains("gpt-4.1-mini") {
                ModelPricing {
                    input_per_1m_usd: 0.15,
                    cached_input_per_1m_usd: 0.075,
                    output_per_1m_usd: 0.60,
                }
            } else if m.contains("gpt-4.1-nano") {
                ModelPricing {
                    input_per_1m_usd: 0.10,
                    cached_input_per_1m_usd: 0.025,
                    output_per_1m_usd: 0.40,
                }
            } else if m.contains("gpt-4o") || m.contains("gpt-4.1") {
                ModelPricing {
                    input_per_1m_usd: 2.50,
                    cached_input_per_1m_usd: 1.25,
                    output_per_1m_usd: 10.00,
                }
            } else {
                ModelPricing {
                    input_per_1m_usd: 0.50,
                    cached_input_per_1m_usd: 0.25,
                    output_per_1m_usd: 1.50,
                }
            }
        }
        ProviderKind::DeepSeek => {
            if m.contains("reasoner") || m.contains("r1") {
                ModelPricing {
                    input_per_1m_usd: 0.55,
                    cached_input_per_1m_usd: 0.14,
                    output_per_1m_usd: 2.19,
                }
            } else {
                // DeepSeek V3/chat: ~90% discount on cache hits
                ModelPricing {
                    input_per_1m_usd: 0.27,
                    cached_input_per_1m_usd: 0.027,
                    output_per_1m_usd: 1.10,
                }
            }
        }
        ProviderKind::Claude => {
            if m.contains("haiku") {
                ModelPricing {
                    input_per_1m_usd: 0.80,
                    cached_input_per_1m_usd: 0.08,
                    output_per_1m_usd: 4.00,
                }
            } else if m.contains("opus") {
                ModelPricing {
                    input_per_1m_usd: 15.00,
                    cached_input_per_1m_usd: 1.50,
                    output_per_1m_usd: 75.00,
                }
            } else {
                // Sonnet family: 90% discount on cache reads
                ModelPricing {
                    input_per_1m_usd: 3.00,
                    cached_input_per_1m_usd: 0.30,
                    output_per_1m_usd: 15.00,
                }
            }
        }
        ProviderKind::Gemini => {
            if m.contains("pro") {
                ModelPricing {
                    input_per_1m_usd: 1.25,
                    cached_input_per_1m_usd: 0.3125,
                    output_per_1m_usd: 5.00,
                }
            } else {
                // Gemini Flash family
                ModelPricing {
                    input_per_1m_usd: 0.15,
                    cached_input_per_1m_usd: 0.0375,
                    output_per_1m_usd: 0.60,
                }
            }
        }
        ProviderKind::Qwen => {
            if m.contains("max") {
                ModelPricing {
                    input_per_1m_usd: 1.60,
                    cached_input_per_1m_usd: 0.40,
                    output_per_1m_usd: 6.40,
                }
            } else if m.contains("turbo") {
                ModelPricing {
                    input_per_1m_usd: 0.05,
                    cached_input_per_1m_usd: 0.015,
                    output_per_1m_usd: 0.20,
                }
            } else {
                ModelPricing {
                    input_per_1m_usd: 0.40,
                    cached_input_per_1m_usd: 0.10,
                    output_per_1m_usd: 1.20,
                }
            }
        }
        ProviderKind::Groq => ModelPricing {
            input_per_1m_usd: 0.59,
            cached_input_per_1m_usd: 0.59,
            output_per_1m_usd: 0.79,
        },
        ProviderKind::DeepL => ModelPricing {
            // DeepL ~$25 per 1M characters, approximated in token units
            input_per_1m_usd: 25.0,
            cached_input_per_1m_usd: 25.0,
            output_per_1m_usd: 0.0,
        },
        ProviderKind::Ollama | ProviderKind::LmStudio => ModelPricing::FREE,
    }
}

/// Calculates USD cost and prompt-cache savings for a given provider/model and token usage.
pub fn estimate_cost(kind: ProviderKind, model: &str, usage: &TokenUsage) -> CostEstimate {
    let pricing = lookup_pricing(kind, model);
    let uncached_prompt = usage.uncached_prompt_tokens() as f64;
    let cached_prompt = usage.cached_prompt_tokens.min(usage.prompt_tokens) as f64;
    let total_prompt = usage.prompt_tokens as f64;
    let completion = usage.completion_tokens as f64;

    let input_cost = (uncached_prompt * pricing.input_per_1m_usd
        + cached_prompt * pricing.cached_input_per_1m_usd)
        / 1_000_000.0;
    let output_cost = (completion * pricing.output_per_1m_usd) / 1_000_000.0;
    let cost_usd = input_cost + output_cost;

    let uncached_cost_usd =
        (total_prompt * pricing.input_per_1m_usd + completion * pricing.output_per_1m_usd)
            / 1_000_000.0;
    let cache_savings_usd = (uncached_cost_usd - cost_usd).max(0.0);

    CostEstimate {
        cost_usd,
        uncached_cost_usd,
        cache_savings_usd,
    }
}

/// Thread-safe ledger accumulating token usage, cost, and prompt-cache savings.
#[derive(Debug, Default)]
pub struct CostLedger {
    records: RwLock<Vec<UsageRecord>>,
}

impl CostLedger {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn record(&self, record: UsageRecord) {
        let mut guard = self.records.write().expect("cost ledger lock poisoned");
        guard.push(record);
    }

    pub fn records(&self) -> Vec<UsageRecord> {
        self.records
            .read()
            .expect("cost ledger lock poisoned")
            .clone()
    }

    pub fn total_cost_usd(&self) -> f64 {
        self.records
            .read()
            .expect("cost ledger lock poisoned")
            .iter()
            .map(|r| r.cost_usd)
            .sum()
    }

    pub fn total_cache_savings_usd(&self) -> f64 {
        self.records
            .read()
            .expect("cost ledger lock poisoned")
            .iter()
            .map(|r| r.cache_savings_usd)
            .sum()
    }

    pub fn total_tokens(&self) -> u64 {
        self.records
            .read()
            .expect("cost ledger lock poisoned")
            .iter()
            .map(|r| r.usage.total_tokens as u64)
            .sum()
    }

    /// Checks whether adding `additional_usd` would exceed `budget_limit_usd`.
    pub fn check_budget(
        &self,
        additional_usd: f64,
        budget_limit_usd: Option<f64>,
    ) -> Result<(), ProviderError> {
        if let Some(limit) = budget_limit_usd {
            let projected = self.total_cost_usd() + additional_usd;
            if projected > limit {
                return Err(ProviderError::BudgetExceeded {
                    estimated_usd: projected,
                    budget_usd: limit,
                });
            }
        }
        Ok(())
    }
}

pub(crate) fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
