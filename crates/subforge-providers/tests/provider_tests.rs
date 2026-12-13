use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use subforge_providers::{
    estimate_cost, estimate_tokens, ping_provider, AimdController, ChatMessage, ChatRequest,
    CircuitBreaker, CircuitState, CostLedger, EncryptedFileSecretStore, FailoverChain,
    InMemorySecretStore, ProviderClient, ProviderConfig, ProviderError, ProviderKind, RateLimiter,
    RetryPolicy, SecretStore, TokenBucket, TokenUsage,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Lightweight deterministic mock HTTP server returning scripted responses per request.
async fn spawn_mock_server<F>(handler: F) -> String
where
    F: Fn(String, usize) -> (u16, Vec<(String, String)>, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counter = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let counter = Arc::clone(&counter);
            let handler = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                // Read headers + body based on Content-Length
                let mut content_length: Option<usize> = None;
                let mut header_end: Option<usize> = None;
                loop {
                    let Ok(n) = socket.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let headers_str = String::from_utf8_lossy(&buf[..pos]);
                            for line in headers_str.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_length = v.trim().parse::<usize>().ok();
                                    }
                                }
                            }
                        }
                    }
                    if let Some(h_end) = header_end {
                        let expected = content_length.unwrap_or(0);
                        if buf.len() >= h_end + expected {
                            break;
                        }
                    }
                }

                let raw_req = String::from_utf8_lossy(&buf).to_string();
                let idx = counter.fetch_add(1, Ordering::SeqCst);
                let (status, headers, body) = handler(raw_req, idx);
                let reason = match status {
                    200 => "OK",
                    401 => "Unauthorized",
                    429 => "Too Many Requests",
                    500 => "Internal Server Error",
                    _ => "Error",
                };

                let mut resp = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                for (k, v) in headers {
                    resp.push_str(&format!("{k}: {v}\r\n"));
                }
                resp.push_str("\r\n");
                resp.push_str(&body);
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });

    format!("http://127.0.0.1:{}", addr.port())
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[tokio::test]
async fn test_aimd_429_and_automatic_failover() {
    let primary_hits = Arc::new(AtomicUsize::new(0));
    let primary_hits_clone = Arc::clone(&primary_hits);

    let primary_url = spawn_mock_server(move |_req, _idx| {
        primary_hits_clone.fetch_add(1, Ordering::SeqCst);
        (
            429,
            vec![("Retry-After".to_string(), "0".to_string())],
            r#"{"error":{"message":"rate limit exceeded"}}"#.to_string(),
        )
    })
    .await;

    let backup_url = spawn_mock_server(move |_req, _idx| {
        (
            200,
            vec![],
            r#"{
                "model": "deepseek-chat",
                "choices": [{"message": {"role": "assistant", "content": "Hello from backup!"}}],
                "usage": {
                    "prompt_tokens": 1000,
                    "prompt_cache_hit_tokens": 800,
                    "completion_tokens": 200,
                    "total_tokens": 1200
                }
            }"#
            .to_string(),
        )
    })
    .await;

    let mut primary = ProviderConfig::new("primary-openai", ProviderKind::OpenAi)
        .with_api_key("test-key-1")
        .with_base_url(primary_url)
        .with_priority(0);
    primary.initial_concurrency = 8;
    primary.max_concurrency = 16;
    primary.max_retries = 2;
    primary.base_retry_delay_ms = 5;

    let mut backup = ProviderConfig::new("backup-deepseek", ProviderKind::DeepSeek)
        .with_api_key("test-key-2")
        .with_base_url(backup_url)
        .with_priority(1);
    backup.base_retry_delay_ms = 5;

    let client = ProviderClient::new(FailoverChain::new(vec![primary, backup])).unwrap();
    let req = ChatRequest::new(vec![
        ChatMessage::system_cached("Fixed brief"),
        ChatMessage::user("Translate hello"),
    ])
    .with_stage("translate");

    let resp = client.chat(&req).await.expect("failover should succeed");
    assert_eq!(resp.provider_id, "backup-deepseek");
    assert_eq!(resp.content, "Hello from backup!");
    assert_eq!(resp.usage.cached_prompt_tokens, 800);
    assert!(resp.cache_savings_usd > 0.0);

    // Primary was hit 1 initial + 2 retries = 3 times; AIMD halved 8 -> 4 -> 2 -> 1!
    assert_eq!(primary_hits.load(Ordering::SeqCst), 3);
    let primary_aimd = client.aimd_for("primary-openai").unwrap();
    assert_eq!(primary_aimd.current_limit(), 1);

    let statuses = client.statuses();
    assert_eq!(statuses.len(), 2);
    assert_eq!(statuses[0].provider_id, "primary-openai");
    assert!(statuses[0].last_error.is_some());
    assert_eq!(statuses[1].provider_id, "backup-deepseek");
    assert_eq!(statuses[1].total_requests, 1);
    assert!(statuses[1].total_cost_usd > 0.0);
}

#[tokio::test]
async fn test_anthropic_claude_prompt_cache_adapter() {
    let seen_cache_header = Arc::new(AtomicUsize::new(0));
    let seen_clone = Arc::clone(&seen_cache_header);

    let url = spawn_mock_server(move |raw_req, _idx| {
        if raw_req.contains("x-api-key: claude-secret")
            && raw_req.contains("anthropic-version: 2023-06-01")
            && raw_req.contains(r#""type":"ephemeral""#)
        {
            seen_clone.fetch_add(1, Ordering::SeqCst);
        }
        (
            200,
            vec![],
            r#"{
                "model": "claude-3-5-sonnet-20241022",
                "content": [{"type": "text", "text": "{\"1\":\"你好\"}"}],
                "usage": {
                    "input_tokens": 200,
                    "cache_read_input_tokens": 1800,
                    "output_tokens": 50
                }
            }"#
            .to_string(),
        )
    })
    .await;

    let cfg = ProviderConfig::new("claude-main", ProviderKind::Claude)
        .with_api_key("claude-secret")
        .with_base_url(url)
        .with_model("claude-3-5-sonnet-20241022");

    let client = ProviderClient::new(FailoverChain::from_single(cfg)).unwrap();
    let req = ChatRequest::new(vec![
        ChatMessage::system_cached("Glossary and brief"),
        ChatMessage::user("Translate {\"1\":\"Hello\"}"),
    ]);

    let resp = client.chat(&req).await.unwrap();
    assert_eq!(seen_cache_header.load(Ordering::SeqCst), 1);
    assert_eq!(resp.content, r#"{"1":"你好"}"#);
    assert_eq!(resp.usage.prompt_tokens, 2000);
    assert_eq!(resp.usage.cached_prompt_tokens, 1800);
    assert!(resp.cache_savings_usd > 0.004); // 1800 cached tokens at $2.70/1M saved = $0.00486
}

#[tokio::test]
async fn test_gemini_adapter_and_ping_provider() {
    let url = spawn_mock_server(move |raw_req, _idx| {
        if raw_req.starts_with("GET ") {
            return (200, vec![], r#"{"models":[]}"#.to_string());
        }
        assert!(raw_req.contains("x-goog-api-key: gemini-key"));
        assert!(raw_req.contains(r#""responseMimeType":"application/json""#));
        (
            200,
            vec![],
            r#"{
                "candidates": [{"content": {"parts": [{"text": "{\"1\":\"世界\"}"}]}}],
                "usageMetadata": {
                    "promptTokenCount": 500,
                    "cachedContentTokenCount": 300,
                    "candidatesTokenCount": 30,
                    "totalTokenCount": 530
                }
            }"#
            .to_string(),
        )
    })
    .await;

    let cfg = ProviderConfig::new("gemini-flash", ProviderKind::Gemini)
        .with_api_key("gemini-key")
        .with_base_url(url)
        .with_model("gemini-2.5-flash");

    let http = reqwest::Client::new();
    let ping = ping_provider(&http, &cfg, None).await;
    assert!(ping.reachable);
    assert_eq!(ping.status_code, Some(200));

    let client = ProviderClient::new(FailoverChain::from_single(cfg)).unwrap();
    let req = ChatRequest::new(vec![
        ChatMessage::system("Translate subtitles"),
        ChatMessage::user("{\"1\":\"World\"}"),
    ])
    .with_json_mode(true);

    let resp = client.chat(&req).await.unwrap();
    assert_eq!(resp.content, r#"{"1":"世界"}"#);
    assert_eq!(resp.usage.cached_prompt_tokens, 300);
}

#[test]
fn test_circuit_breaker_lifecycle() {
    let cb = CircuitBreaker::new(2, Duration::from_millis(30));
    assert_eq!(cb.state(), CircuitState::Closed);
    assert!(cb.allow_request());

    cb.record_failure();
    assert_eq!(cb.state(), CircuitState::Closed);

    cb.record_failure();
    assert_eq!(cb.state(), CircuitState::Open);
    assert!(!cb.allow_request());

    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(cb.state(), CircuitState::HalfOpen);
    assert!(cb.allow_request());
    // Second concurrent probe blocked while first probe in flight
    assert!(!cb.allow_request());

    // Probe succeeds -> circuit closes
    cb.record_success();
    assert_eq!(cb.state(), CircuitState::Closed);
    assert_eq!(cb.consecutive_failures(), 0);
}

#[tokio::test]
async fn test_aimd_additive_increase_and_rate_limiter() {
    let aimd = AimdController::with_threshold(2, 1, 4, 2);
    assert_eq!(aimd.current_limit(), 2);

    // 2 consecutive successes -> additive increase to 3
    aimd.on_success();
    assert_eq!(aimd.current_limit(), 2);
    aimd.on_success();
    assert_eq!(aimd.current_limit(), 3);

    // Hold 2 permits
    let p1 = aimd.acquire_permit().await;
    let p2 = aimd.acquire_permit().await;
    assert_eq!(aimd.in_flight(), 2);
    drop(p1);
    drop(p2);
    assert_eq!(aimd.in_flight(), 0);

    // Rate limit halves 3 -> 1
    assert_eq!(aimd.on_rate_limit(), 1);
    assert_eq!(aimd.on_rate_limit(), 1);

    let bucket = TokenBucket::new(2.0, 100.0);
    assert!(bucket.try_acquire(1.0));
    assert!(bucket.try_acquire(1.0));
    assert!(!bucket.try_acquire(1.0));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(bucket.try_acquire(1.0));

    let rl = RateLimiter::new(120, 10_000);
    assert!(rl.try_acquire(500));
}

#[test]
fn test_cost_estimation_cache_discount_and_budget() {
    let usage = TokenUsage::new(1_000_000, 800_000, 100_000);
    let est = estimate_cost(ProviderKind::DeepSeek, "deepseek-chat", &usage);
    // Uncached: 1M * 0.27 + 0.1M * 1.10 = 0.38
    // Cached: 0.2M * 0.27 + 0.8M * 0.027 + 0.1M * 1.10 = 0.054 + 0.0216 + 0.11 = 0.1856
    assert!((est.uncached_cost_usd - 0.38).abs() < 1e-6);
    assert!((est.cost_usd - 0.1856).abs() < 1e-6);
    assert!(est.cache_savings_usd > 0.19);

    let local = estimate_cost(ProviderKind::Ollama, "qwen2.5:7b", &usage);
    assert_eq!(local.cost_usd, 0.0);

    let ledger = CostLedger::new();
    let err = ledger.check_budget(0.50, Some(0.25)).unwrap_err();
    assert!(matches!(err, ProviderError::BudgetExceeded { .. }));

    assert!(estimate_tokens("你好世界，欢迎使用 SubForge") >= 8);
    let rp = RetryPolicy::new(3, 100, 5000);
    let d0 = rp.delay_for_attempt(0, None);
    assert!(d0.as_millis() >= 75 && d0.as_millis() <= 125);
}

#[tokio::test]
async fn test_secret_store_encryption_and_client_resolution() {
    let vault_path = std::env::temp_dir().join(format!(
        "subforge-vault-test-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&vault_path);

    let store = EncryptedFileSecretStore::new(&vault_path, "master-passphrase");
    store.set_secret("openai", "sk-super-secret-value").unwrap();

    // Ensure plaintext is never stored on disk
    let raw_disk = std::fs::read_to_string(&vault_path).unwrap();
    assert!(!raw_disk.contains("sk-super-secret-value"));

    assert_eq!(
        store.get_secret("openai").unwrap().as_deref(),
        Some("sk-super-secret-value")
    );
    store.delete_secret("openai").unwrap();
    assert_eq!(store.get_secret("openai").unwrap(), None);
    let _ = std::fs::remove_file(&vault_path);

    // Verify ProviderClient resolves API key from InMemorySecretStore when config.api_key is None
    let mem_store = Arc::new(InMemorySecretStore::new());
    mem_store.set_secret("my-secret-ref", "resolved-token").unwrap();

    let url = spawn_mock_server(move |raw_req, _idx| {
        assert!(raw_req.contains("authorization: Bearer resolved-token")
            || raw_req.contains("Authorization: Bearer resolved-token"));
        (
            200,
            vec![],
            r#"{"choices":[{"message":{"content":"ok"}}]}"#.to_string(),
        )
    })
    .await;

    let mut cfg = ProviderConfig::new("openai-ref", ProviderKind::OpenAi).with_base_url(url);
    cfg.api_key_ref = Some("my-secret-ref".to_string());
    let client = ProviderClient::new(FailoverChain::from_single(cfg))
        .unwrap()
        .with_secret_store(mem_store);

    let resp = client
        .chat(&ChatRequest::new(vec![ChatMessage::user("hi")]))
        .await
        .unwrap();
    assert_eq!(resp.content, "ok");
}

#[tokio::test]
async fn test_ollama_includes_keep_alive_15m() {
    let seen_keep_alive = Arc::new(AtomicUsize::new(0));
    let seen_clone = Arc::clone(&seen_keep_alive);

    let url = spawn_mock_server(move |raw_req, _idx| {
        if raw_req.contains(r#""keep_alive":"15m""#) {
            seen_clone.fetch_add(1, Ordering::SeqCst);
        }
        (
            200,
            vec![],
            r#"{
                "model": "hy-mt2",
                "choices": [{"message": {"role": "assistant", "content": "你好"}}],
                "usage": {"prompt_tokens": 50, "completion_tokens": 10, "total_tokens": 60}
            }"#
            .to_string(),
        )
    })
    .await;

    let cfg = ProviderConfig::new("local-ollama", ProviderKind::Ollama)
        .with_base_url(url)
        .with_model("hy-mt2");
    let client = ProviderClient::new(FailoverChain::from_single(cfg)).unwrap();

    let resp = client
        .chat(&ChatRequest::new(vec![ChatMessage::user("hello")]))
        .await
        .unwrap();
    assert_eq!(resp.content, "你好");
    assert_eq!(resp.cost_usd, 0.0);
    assert_eq!(seen_keep_alive.load(Ordering::SeqCst), 1);
}
