use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::CoreResult;
use crate::storage::Storage;
use crate::types::CacheStats;

/// Content-addressed persistent cache backed by SQLite `content_cache` table.
/// - ASR key = `sha256(audio_chunk_hash | model | params)`
/// - Translation key = `sha256(source | context | glossary | model | prompt_version)`
#[derive(Clone)]
pub struct ContentCache {
    storage: Storage,
    session_misses: Arc<AtomicU64>,
}

impl ContentCache {
    pub fn new(storage: Storage) -> Self {
        Self {
            storage,
            session_misses: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Deterministic SHA-256 cache key for an ASR chunk result.
    pub fn asr_cache_key(audio_chunk_hash: &str, model: &str, params_signature: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"asr:v1:");
        hasher.update(audio_chunk_hash.as_bytes());
        hasher.update(b"|");
        hasher.update(model.as_bytes());
        hasher.update(b"|");
        hasher.update(params_signature.as_bytes());
        format!("asr_{}", hex::encode(hasher.finalize()))
    }

    /// Deterministic SHA-256 cache key for a translation result.
    pub fn translation_cache_key(
        source_text: &str,
        context: &str,
        glossary_signature: &str,
        model: &str,
        prompt_version: &str,
    ) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"tr:v1:");
        hasher.update(source_text.as_bytes());
        hasher.update(b"|");
        hasher.update(context.as_bytes());
        hasher.update(b"|");
        hasher.update(glossary_signature.as_bytes());
        hasher.update(b"|");
        hasher.update(model.as_bytes());
        hasher.update(b"|");
        hasher.update(prompt_version.as_bytes());
        format!("tr_{}", hex::encode(hasher.finalize()))
    }

    pub fn get<T: DeserializeOwned>(&self, cache_key: &str) -> CoreResult<Option<T>> {
        let now = Utc::now().to_rfc3339();
        let payload: Option<String> = self.storage.with_conn(|conn| {
            let found: Option<String> = conn
                .query_row(
                    "SELECT payload_json FROM content_cache WHERE cache_key = ?1",
                    params![cache_key],
                    |r| r.get(0),
                )
                .optional()?;
            if found.is_some() {
                conn.execute(
                    "UPDATE content_cache SET hit_count = hit_count + 1, last_accessed_at = ?1
                     WHERE cache_key = ?2",
                    params![now, cache_key],
                )?;
            }
            Ok(found)
        })?;

        match payload {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => {
                self.session_misses.fetch_add(1, Ordering::Relaxed);
                Ok(None)
            }
        }
    }

    pub fn put<T: Serialize>(
        &self,
        cache_key: &str,
        namespace: &str,
        value: &T,
        estimated_cost_usd: f64,
    ) -> CoreResult<()> {
        let payload = serde_json::to_string(value)?;
        let size_bytes = payload.len() as i64;
        let now = Utc::now().to_rfc3339();
        self.storage.with_conn(|conn| {
            conn.execute(
                "INSERT INTO content_cache (cache_key, namespace, payload_json, estimated_cost_usd, hit_count, size_bytes, created_at, last_accessed_at)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?6)
                 ON CONFLICT(cache_key) DO UPDATE SET
                    payload_json = excluded.payload_json,
                    estimated_cost_usd = excluded.estimated_cost_usd,
                    size_bytes = excluded.size_bytes,
                    last_accessed_at = excluded.last_accessed_at",
                params![cache_key, namespace, payload, estimated_cost_usd, size_bytes, now],
            )?;
            Ok(())
        })
    }

    pub fn stats(&self) -> CoreResult<CacheStats> {
        let session_misses = self.session_misses.load(Ordering::Relaxed);
        self.storage.with_conn(|conn| {
            let total_entries: i64 =
                conn.query_row("SELECT COUNT(*) FROM content_cache", [], |r| r.get(0))?;
            let total_hits: i64 = conn.query_row(
                "SELECT COALESCE(SUM(hit_count), 0) FROM content_cache",
                [],
                |r| r.get(0),
            )?;
            let estimated_cost_saved_usd: f64 = conn.query_row(
                "SELECT COALESCE(SUM(estimated_cost_usd * hit_count), 0.0) FROM content_cache",
                [],
                |r| r.get(0),
            )?;
            let total_size_bytes: i64 = conn.query_row(
                "SELECT COALESCE(SUM(size_bytes), 0) FROM content_cache",
                [],
                |r| r.get(0),
            )?;
            let total_misses = session_misses.max(total_entries as u64);
            let total_lookups = (total_hits as u64) + total_misses;
            let hit_rate = if total_lookups > 0 {
                (total_hits as f64) / (total_lookups as f64)
            } else {
                0.0
            };

            Ok(CacheStats {
                total_entries: total_entries as u64,
                total_hits: total_hits as u64,
                total_misses,
                hit_rate,
                estimated_cost_saved_usd,
                total_size_bytes: total_size_bytes as u64,
            })
        })
    }

    pub fn clear(&self) -> CoreResult<usize> {
        self.storage.with_conn(|conn| {
            let deleted = conn.execute("DELETE FROM content_cache", [])?;
            Ok(deleted)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_cache_tracks_hits_and_cost_saved() {
        let storage = Storage::open_in_memory().unwrap();
        let cache = ContentCache::new(storage);

        let key = ContentCache::translation_cache_key(
            "Hello world",
            "intro",
            "g1",
            "deepseek-chat",
            "v1",
        );
        assert!(cache.get::<String>(&key).unwrap().is_none());

        cache.put(&key, "translate", &"你好世界".to_string(), 0.002).unwrap();

        let hit1: Option<String> = cache.get(&key).unwrap();
        let hit2: Option<String> = cache.get(&key).unwrap();
        assert_eq!(hit1.as_deref(), Some("你好世界"));
        assert_eq!(hit2.as_deref(), Some("你好世界"));

        let stats = cache.stats().unwrap();
        assert_eq!(stats.total_entries, 1);
        assert_eq!(stats.total_hits, 2);
        assert!((stats.estimated_cost_saved_usd - 0.004).abs() < 1e-6);
        assert!(stats.hit_rate > 0.5);
    }
}
