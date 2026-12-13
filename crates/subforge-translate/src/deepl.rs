use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

use crate::error::TranslateError;
use crate::types::{
    FilmBrief, TranslateRequest, TranslateResult, TranslatedLine, Translator,
};

/// Configuration for DeepL fast-path machine translation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeepLConfig {
    pub api_key: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formality: Option<String>,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_timeout_ms() -> u64 {
    30_000
}

impl DeepLConfig {
    pub fn new(api_key: impl Into<String>) -> Self {
        let api_key = api_key.into();
        let base_url = if api_key.ends_with(":fx") {
            "https://api-free.deepl.com".to_string()
        } else {
            "https://api.deepl.com".to_string()
        };
        Self {
            api_key,
            base_url,
            formality: None,
            timeout_ms: default_timeout_ms(),
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_string();
        self
    }
}

/// Traditional MT fast-path translator backed by DeepL `/v2/translate`.
#[derive(Debug, Clone)]
pub struct DeepLTranslator {
    config: DeepLConfig,
    http: reqwest::Client,
}

impl DeepLTranslator {
    pub fn new(config: DeepLConfig) -> Self {
        Self {
            config,
            http: reqwest::Client::new(),
        }
    }

    pub fn with_http_client(mut self, http: reqwest::Client) -> Self {
        self.http = http;
        self
    }
}

/// Normalizes ISO language tags into DeepL API codes.
pub fn normalize_deepl_lang(code: &str, is_target: bool) -> String {
    let lower = code.trim().to_ascii_lowercase();
    match lower.as_str() {
        "zh" | "zh-cn" | "zh-hans" => {
            if is_target {
                "ZH-HANS".to_string()
            } else {
                "ZH".to_string()
            }
        }
        "zh-tw" | "zh-hant" => {
            if is_target {
                "ZH-HANT".to_string()
            } else {
                "ZH".to_string()
            }
        }
        "en" => {
            if is_target {
                "EN-US".to_string()
            } else {
                "EN".to_string()
            }
        }
        "pt" => {
            if is_target {
                "PT-BR".to_string()
            } else {
                "PT".to_string()
            }
        }
        other => other.to_ascii_uppercase(),
    }
}

#[async_trait]
impl Translator for DeepLTranslator {
    fn name(&self) -> &str {
        "deepl"
    }

    async fn generate_film_brief(
        &self,
        _transcript_sample: &str,
        source_lang: &str,
        target_lang: &str,
    ) -> Result<FilmBrief, TranslateError> {
        // Traditional MT does not generate LLM narrative briefs; return a lightweight stub.
        Ok(FilmBrief {
            topic: format!("Fast MT ({source_lang} -> {target_lang})"),
            tone: "neutral".to_string(),
            summary: String::new(),
            characters: Vec::new(),
            extracted_glossary: Vec::new(),
        })
    }

    async fn translate_batch(
        &self,
        request: &TranslateRequest,
    ) -> Result<TranslateResult, TranslateError> {
        if request.lines.is_empty() {
            return Ok(TranslateResult {
                lines: Vec::new(),
                film_brief: request.film_brief.clone(),
                batches_processed: 0,
                binary_splits: 0,
                single_line_fallbacks: 0,
                total_cost_usd: 0.0,
            });
        }

        let url = format!("{}/v2/translate", self.config.base_url.trim_end_matches('/'));
        let target_lang = normalize_deepl_lang(&request.target_lang, true);
        let source_lang = if request.source_lang.is_empty() || request.source_lang == "auto" {
            None
        } else {
            Some(normalize_deepl_lang(&request.source_lang, false))
        };

        // DeepL accepts up to 50 text items per request.
        let chunk_size = request.batch_size.clamp(1, 50);
        let mut results = Vec::with_capacity(request.lines.len());
        let mut batches_processed = 0usize;
        let mut total_chars = 0usize;

        for chunk in request.lines.chunks(chunk_size) {
            let texts: Vec<&str> = chunk.iter().map(|l| l.text.as_str()).collect();
            total_chars += texts.iter().map(|t| t.chars().count()).sum::<usize>();

            let mut body = json!({
                "text": texts,
                "target_lang": target_lang,
            });
            if let Some(src) = &source_lang {
                body["source_lang"] = json!(src);
            }
            if let Some(formality) = &self.config.formality {
                body["formality"] = json!(formality);
            }

            let resp = self
                .http
                .post(&url)
                .header("Authorization", format!("DeepL-Auth-Key {}", self.config.api_key))
                .timeout(Duration::from_millis(self.config.timeout_ms.max(1_000)))
                .json(&body)
                .send()
                .await
                .map_err(|e| TranslateError::ApiError {
                    status: 0,
                    message: e.to_string(),
                })?;

            let status = resp.status();
            if !status.is_success() {
                let err_body = resp.text().await.unwrap_or_default();
                return Err(TranslateError::ApiError {
                    status: status.as_u16(),
                    message: err_body,
                });
            }

            let payload: Value = resp
                .json()
                .await
                .map_err(|e| TranslateError::JsonParse(format!("DeepL JSON parse failed: {e}")))?;

            let translations = payload
                .get("translations")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    TranslateError::JsonParse("missing 'translations' array in DeepL response".into())
                })?;

            if translations.len() != chunk.len() {
                return Err(TranslateError::ValidationFailed(format!(
                    "DeepL returned {} translations for {} input lines",
                    translations.len(),
                    chunk.len()
                )));
            }

            for (line, tr) in chunk.iter().zip(translations.iter()) {
                let translated_text = tr
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                results.push(TranslatedLine {
                    id: line.id,
                    source_text: line.text.clone(),
                    translated_text,
                    polish_applied: false,
                });
            }
            batches_processed += 1;
        }

        // DeepL Pro list price is ~$25 per 1M characters.
        let estimated_cost = (total_chars as f64 / 1_000_000.0) * 25.0;

        Ok(TranslateResult {
            lines: results,
            film_brief: request.film_brief.clone(),
            batches_processed,
            binary_splits: 0,
            single_line_fallbacks: 0,
            total_cost_usd: estimated_cost,
        })
    }
}
