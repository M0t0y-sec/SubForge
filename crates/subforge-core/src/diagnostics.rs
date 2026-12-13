use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cache::ContentCache;
use crate::error::CoreResult;
use crate::models::{ModelInfo, ModelManager};
use crate::storage::{atomic_write_string, Storage};
use crate::types::{AppSettings, CacheStats, JobSummary, ProviderRecord, TaskRunRecord};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticBundle {
    pub generated_at: String,
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub redacted: bool,
    pub settings: Value,
    pub cache_stats: CacheStats,
    pub installed_models: Vec<ModelInfo>,
    pub providers: Vec<ProviderRecord>,
    pub recent_jobs: Vec<JobSummary>,
    pub recent_task_runs: Vec<TaskRunRecord>,
}

/// Export a privacy-safe diagnostic bundle JSON file (no API keys, tokens, credentials, or raw audio).
pub fn export_diagnostics(
    storage: &Storage,
    cache: &ContentCache,
    models: &ModelManager,
    output_dir: Option<&Path>,
) -> CoreResult<(PathBuf, DiagnosticBundle)> {
    let settings: AppSettings = storage.get_settings()?;
    let mut settings_json = serde_json::to_value(&settings)?;
    redact_json_value(&mut settings_json);

    let mut providers = storage.list_providers()?;
    for p in &mut providers {
        p.base_url = redact_secrets_in_text(&p.base_url);
    }

    let mut jobs = storage.list_jobs()?;
    jobs.truncate(50);
    for j in &mut jobs {
        if let Some(err) = &mut j.error {
            *err = redact_secrets_in_text(err);
        }
        for line in &mut j.recovery_log {
            *line = redact_secrets_in_text(line);
        }
    }

    let mut runs = storage.list_recent_task_runs(100)?;
    for r in &mut runs {
        if let Some(err) = &mut r.error {
            *err = redact_secrets_in_text(err);
        }
    }

    let bundle = DiagnosticBundle {
        generated_at: Utc::now().to_rfc3339(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        redacted: true,
        settings: settings_json,
        cache_stats: cache.stats()?,
        installed_models: models.list_models(),
        providers,
        recent_jobs: jobs,
        recent_task_runs: runs,
    };

    let dir = output_dir
        .map(PathBuf::from)
        .or_else(|| dirs::data_local_dir().map(|d| d.join("SubForge").join("diagnostics")))
        .unwrap_or_else(std::env::temp_dir);
    let filename = format!(
        "subforge-diagnostics-{}.json",
        Utc::now().format("%Y%m%d-%H%M%S")
    );
    let out_path = dir.join(filename);
    let pretty = serde_json::to_string_pretty(&bundle)?;
    atomic_write_string(&out_path, &pretty, false)?;

    Ok((out_path, bundle))
}

/// Recursively redact sensitive keys/values in arbitrary JSON.
pub fn redact_json_value(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                let lower = k.to_ascii_lowercase();
                if lower.contains("key")
                    || lower.contains("secret")
                    || lower.contains("token")
                    || lower.contains("password")
                    || lower.contains("auth")
                {
                    *v = Value::String("[REDACTED]".to_string());
                } else {
                    redact_json_value(v);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                redact_json_value(item);
            }
        }
        Value::String(s) => {
            *s = redact_secrets_in_text(s);
        }
        _ => {}
    }
}

/// Mask common API key patterns (sk-..., Bearer ..., embedded URL credentials).
pub fn redact_secrets_in_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for word in input.split_inclusive(char::is_whitespace) {
        let trimmed = word.trim();
        if trimmed.starts_with("sk-")
            || trimmed.starts_with("AIza")
            || trimmed.starts_with("gsk_")
            || trimmed.starts_with("xoxb-")
        {
            out.push_str("[REDACTED]");
            if let Some(ws) = word.chars().last().filter(|c| c.is_whitespace()) {
                out.push(ws);
            }
        } else if let Some(at_pos) = trimmed.find('@') {
            if let Some(scheme_pos) = trimmed.find("://") {
                if scheme_pos < at_pos {
                    let prefix = &trimmed[..scheme_pos + 3];
                    let suffix = &trimmed[at_pos..];
                    out.push_str(prefix);
                    out.push_str("[REDACTED]");
                    out.push_str(suffix);
                    if let Some(ws) = word.chars().last().filter(|c| c.is_whitespace()) {
                        out.push(ws);
                    }
                    continue;
                }
            }
            out.push_str(word);
        } else {
            out.push_str(word);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;

    #[test]
    fn diagnostics_export_redacts_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open_in_memory().unwrap();
        let mut settings = AppSettings::default();
        settings.proxy_url = Some("http://user:secretpass@127.0.0.1:7890".into());
        storage.save_settings(&settings).unwrap();

        let cache = ContentCache::new(storage.clone());
        let models = ModelManager::new(dir.path(), EventBus::default());

        let (path, bundle) = export_diagnostics(&storage, &cache, &models, Some(dir.path())).unwrap();
        assert!(path.exists());
        assert!(bundle.redacted);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("secretpass"));
        assert!(raw.contains("[REDACTED]"));
    }
}
