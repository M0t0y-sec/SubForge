use async_trait::async_trait;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use subforge_providers::{ChatMessage, ChatRequest, ProviderClient};

use crate::error::TranslateError;
use crate::prompts::{
    build_batch_user_message, build_cacheable_system_prefix, build_film_brief_messages,
    build_polish_system_prefix, build_polish_user_message, build_single_line_fallback_messages,
};
use crate::types::{
    FilmBrief, TranslateRequest, TranslateResult, TranslatedLine, TranslationLine, TranslationMode,
    Translator,
};
use crate::validation::{extract_json_object, parse_and_validate_id_map};

#[derive(Debug, Default)]
struct RunTelemetry {
    batches_processed: usize,
    binary_splits: usize,
    single_line_fallbacks: usize,
    total_cost_usd: f64,
}

/// Multi-pass LLM subtitle translator powered by `subforge-providers`.
/// - Pass 1: Generates a global `FilmBrief`.
/// - Pass 2: Sliding-window ID-keyed JSON translation with cacheable system prompt prefix,
///           strict validation, automatic binary-split retry, and single-line fallback.
/// - Pass 3 (`Polish` mode): Reflection & reading-speed (CPS) compression pass.
pub struct LlmTranslator {
    client: Arc<ProviderClient>,
    model_override: Option<String>,
}

impl LlmTranslator {
    pub fn new(client: Arc<ProviderClient>) -> Self {
        Self {
            client,
            model_override: None,
        }
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model_override = Some(model.into());
        self
    }

    pub fn client(&self) -> Arc<ProviderClient> {
        Arc::clone(&self.client)
    }

    fn translate_chunk_recursive<'a>(
        &'a self,
        system_prefix: &'a str,
        request: &'a TranslateRequest,
        context: Vec<TranslatedLine>,
        chunk: &'a [TranslationLine],
        telemetry: &'a mut RunTelemetry,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<TranslatedLine>, TranslateError>> + Send + 'a>> {
        Box::pin(async move {
            if chunk.is_empty() {
                return Ok(Vec::new());
            }

            let ctx_window = request.context_window;
            let trimmed_ctx: Vec<TranslatedLine> = if context.len() > ctx_window {
                context[context.len() - ctx_window..].to_vec()
            } else {
                context
            };

            let user_msg = build_batch_user_message(&trimmed_ctx, chunk);
            let mut chat_req = ChatRequest::new(vec![
                ChatMessage::system_cached(system_prefix),
                ChatMessage::user(user_msg),
            ])
            .with_json_mode(true)
            .with_stage("translate");

            if let Some(model) = &self.model_override {
                chat_req.model = Some(model.clone());
            }

            let resp = self.client.chat(&chat_req).await?;
            telemetry.batches_processed += 1;
            telemetry.total_cost_usd += resp.cost_usd;

            match parse_and_validate_id_map(&resp.content, chunk) {
                Ok(map) => {
                    let translated = chunk
                        .iter()
                        .map(|line| TranslatedLine {
                            id: line.id,
                            source_text: line.text.clone(),
                            translated_text: map[&line.id].clone(),
                            polish_applied: false,
                        })
                        .collect();
                    Ok(translated)
                }
                Err(validation_err) => {
                    if chunk.len() > 1 {
                        let mid = chunk.len() / 2;
                        telemetry.binary_splits += 1;
                        tracing::warn!(
                            chunk_len = chunk.len(),
                            error = %validation_err,
                            "translation JSON validation failed; binary-splitting batch"
                        );

                        let (left_slice, right_slice) = chunk.split_at(mid);
                        let mut left_out = self
                            .translate_chunk_recursive(
                                system_prefix,
                                request,
                                trimmed_ctx.clone(),
                                left_slice,
                                telemetry,
                            )
                            .await?;

                        let mut next_ctx = trimmed_ctx;
                        next_ctx.extend(left_out.iter().cloned());
                        let right_out = self
                            .translate_chunk_recursive(
                                system_prefix,
                                request,
                                next_ctx,
                                right_slice,
                                telemetry,
                            )
                            .await?;

                        left_out.extend(right_out);
                        Ok(left_out)
                    } else {
                        // Single-line plain-text fallback
                        let line = &chunk[0];
                        telemetry.single_line_fallbacks += 1;
                        tracing::warn!(
                            id = line.id,
                            error = %validation_err,
                            "single-line JSON validation failed; falling back to plain text translation"
                        );
                        let mut fallback_req = ChatRequest::new(build_single_line_fallback_messages(
                            &request.source_lang,
                            &request.target_lang,
                            &request.style,
                            line,
                        ))
                        .with_json_mode(false)
                        .with_stage("translate_fallback");
                        if let Some(model) = &self.model_override {
                            fallback_req.model = Some(model.clone());
                        }
                        let fb_resp = self.client.chat(&fallback_req).await?;
                        telemetry.total_cost_usd += fb_resp.cost_usd;
                        let cleaned = fb_resp.content.trim().trim_matches('"').trim().to_string();
                        if cleaned.is_empty() {
                            return Err(TranslateError::ValidationFailed(format!(
                                "single-line fallback returned empty text for ID {}",
                                line.id
                            )));
                        }
                        Ok(vec![TranslatedLine {
                            id: line.id,
                            source_text: line.text.clone(),
                            translated_text: cleaned,
                            polish_applied: false,
                        }])
                    }
                }
            }
        })
    }

    async fn run_polish_pass(
        &self,
        request: &TranslateRequest,
        brief: Option<&FilmBrief>,
        drafts: Vec<TranslatedLine>,
        telemetry: &mut RunTelemetry,
    ) -> Result<Vec<TranslatedLine>, TranslateError> {
        let polish_sys = build_polish_system_prefix(
            &request.source_lang,
            &request.target_lang,
            &request.style,
            brief,
            &request.glossary,
            request.max_cps,
        );

        let batch_size = request.batch_size.clamp(1, 100);
        let mut polished_all = Vec::with_capacity(drafts.len());

        for (src_chunk, draft_chunk) in request
            .lines
            .chunks(batch_size)
            .zip(drafts.chunks(batch_size))
        {
            let user_msg = build_polish_user_message(src_chunk, draft_chunk);
            let mut chat_req = ChatRequest::new(vec![
                ChatMessage::system_cached(&polish_sys),
                ChatMessage::user(user_msg),
            ])
            .with_json_mode(true)
            .with_stage("polish");
            if let Some(model) = &self.model_override {
                chat_req.model = Some(model.clone());
            }

            match self.client.chat(&chat_req).await {
                Ok(resp) => {
                    telemetry.batches_processed += 1;
                    telemetry.total_cost_usd += resp.cost_usd;
                    match parse_and_validate_id_map(&resp.content, src_chunk) {
                        Ok(map) => {
                            for draft in draft_chunk {
                                polished_all.push(TranslatedLine {
                                    id: draft.id,
                                    source_text: draft.source_text.clone(),
                                    translated_text: map[&draft.id].clone(),
                                    polish_applied: true,
                                });
                            }
                        }
                        Err(e) => {
                            tracing::warn!(
                                error = %e,
                                "polish pass validation failed for batch; keeping Pass 2 draft"
                            );
                            polished_all.extend_from_slice(draft_chunk);
                        }
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "polish pass request failed for batch; keeping Pass 2 draft"
                    );
                    polished_all.extend_from_slice(draft_chunk);
                }
            }
        }

        Ok(polished_all)
    }
}

#[async_trait]
impl Translator for LlmTranslator {
    fn name(&self) -> &str {
        "llm-translator"
    }

    async fn generate_film_brief(
        &self,
        transcript_sample: &str,
        source_lang: &str,
        target_lang: &str,
    ) -> Result<FilmBrief, TranslateError> {
        let messages = build_film_brief_messages(transcript_sample, source_lang, target_lang);
        let mut req = ChatRequest::new(messages)
            .with_json_mode(true)
            .with_stage("film_brief");
        if let Some(model) = &self.model_override {
            req.model = Some(model.clone());
        }

        let resp = self.client.chat(&req).await?;
        let json_str = extract_json_object(&resp.content)?;
        let brief: FilmBrief = serde_json::from_str(&json_str)
            .map_err(|e| TranslateError::JsonParse(format!("failed to parse FilmBrief: {e}")))?;
        Ok(brief)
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

        let mut telemetry = RunTelemetry::default();

        // Pass 1 (optional auto-generation when requested)
        let film_brief = if request.film_brief.is_some() {
            request.film_brief.clone()
        } else if request.auto_generate_brief && request.mode != TranslationMode::Fast {
            let sample = request
                .lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            match self
                .generate_film_brief(&sample, &request.source_lang, &request.target_lang)
                .await
            {
                Ok(b) => Some(b),
                Err(e) => {
                    tracing::warn!(error = %e, "auto FilmBrief generation failed; proceeding without brief");
                    None
                }
            }
        } else {
            None
        };

        // Pass 2: Sliding-window batch translation with cacheable system prompt prefix
        let system_prefix = build_cacheable_system_prefix(
            &request.source_lang,
            &request.target_lang,
            &request.style,
            film_brief.as_ref(),
            &request.glossary,
        );

        let batch_size = request.batch_size.clamp(1, 100);
        let context_window = request.context_window;
        let mut sliding_context = request.context_lines.clone();
        let mut all_translated = Vec::with_capacity(request.lines.len());

        for chunk in request.lines.chunks(batch_size) {
            let ctx_slice = if sliding_context.len() > context_window {
                sliding_context[sliding_context.len() - context_window..].to_vec()
            } else {
                sliding_context.clone()
            };

            let batch_out = self
                .translate_chunk_recursive(
                    &system_prefix,
                    request,
                    ctx_slice,
                    chunk,
                    &mut telemetry,
                )
                .await?;

            sliding_context.extend(batch_out.iter().cloned());
            if sliding_context.len() > context_window {
                let drain_end = sliding_context.len() - context_window;
                sliding_context.drain(0..drain_end);
            }
            all_translated.extend(batch_out);
        }

        // Pass 3: Reflection & fluency/CPS compression when in Polish mode
        let final_lines = if request.mode == TranslationMode::Polish {
            self.run_polish_pass(request, film_brief.as_ref(), all_translated, &mut telemetry)
                .await?
        } else {
            all_translated
        };

        Ok(TranslateResult {
            lines: final_lines,
            film_brief,
            batches_processed: telemetry.batches_processed,
            binary_splits: telemetry.binary_splits,
            single_line_fallbacks: telemetry.single_line_fallbacks,
            total_cost_usd: telemetry.total_cost_usd,
        })
    }
}
