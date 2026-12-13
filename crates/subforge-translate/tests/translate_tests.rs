use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use subforge_providers::{FailoverChain, ProviderClient, ProviderConfig, ProviderKind};
use subforge_translate::{
    build_batch_user_message, build_cacheable_system_prefix, extract_json_object,
    normalize_deepl_lang, parse_and_validate_id_map, DeepLConfig, DeepLTranslator, DemoTranslator,
    FilmBrief, GlossaryEntry, LlmTranslator, StylePreset, TranslateRequest, TranslationLine,
    TranslationMode, Translator,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_mock_llm<F>(handler: F) -> String
where
    F: Fn(Value, usize) -> String + Send + Sync + 'static,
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
                let mut content_length = 0usize;
                let mut header_end = None;
                loop {
                    let Ok(n) = socket.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let hdr = String::from_utf8_lossy(&buf[..pos]);
                            for line in hdr.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_length = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(h_end) = header_end {
                        if buf.len() >= h_end + content_length {
                            break;
                        }
                    }
                }
                let h_end = header_end.unwrap_or(0);
                let body_str = String::from_utf8_lossy(&buf[h_end..]);
                let parsed: Value = serde_json::from_str(&body_str).unwrap_or(Value::Null);
                let idx = counter.fetch_add(1, Ordering::SeqCst);
                let assistant_content = handler(parsed, idx);

                let resp_json = json!({
                    "model": "deepseek-chat",
                    "choices": [{"message": {"role": "assistant", "content": assistant_content}}],
                    "usage": {
                        "prompt_tokens": 300,
                        "prompt_cache_hit_tokens": 200,
                        "completion_tokens": 80,
                        "total_tokens": 380
                    }
                })
                .to_string();

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_json.len(),
                    resp_json
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });

    format!("http://127.0.0.1:{}", addr.port())
}

#[tokio::test]
async fn test_demo_translator_brief_standard_and_polish() {
    let translator = DemoTranslator::new();
    let brief = translator
        .generate_film_brief("Welcome to SubForge.", "en", "zh")
        .await
        .unwrap();
    assert!(!brief.topic.is_empty());
    assert!(!brief.extracted_glossary.is_empty());

    let lines = vec![
        TranslationLine::new(
            1,
            0,
            2500,
            "Welcome to SubForge, the next-generation subtitle engine.",
        ),
        TranslationLine::new(
            2,
            2600,
            5500,
            "Our streaming pipeline processes audio and translation in parallel.",
        ),
    ];

    let mut req = TranslateRequest::new(lines.clone(), "en", "zh");
    req.film_brief = Some(brief);
    req.mode = TranslationMode::Standard;
    let std_res = translator.translate_batch(&req).await.unwrap();
    assert_eq!(std_res.lines.len(), 2);
    assert!(std_res.lines[0].translated_text.contains("SubForge"));
    assert!(!std_res.lines[0].polish_applied);

    req.mode = TranslationMode::Polish;
    let polish_res = translator.translate_batch(&req).await.unwrap();
    assert!(polish_res.lines[0].polish_applied);
    assert!(polish_res.lines[1].translated_text.chars().count()
        <= std_res.lines[1].translated_text.chars().count());
}

#[test]
fn test_validation_rules_and_prompt_prefix_stability() {
    let batch = vec![
        TranslationLine::new(10, 0, 2000, "Hello everyone, welcome back."),
        TranslationLine::new(11, 2000, 4000, "OK"),
    ];

    // Markdown fenced JSON with wrapper object
    let raw_ok = "```json\n{\"translations\": {\"10\": \"大家好，欢迎回来。\", \"11\": \"好的\"}}\n```";
    let map = parse_and_validate_id_map(raw_ok, &batch).unwrap();
    assert_eq!(map[&10], "大家好，欢迎回来。");
    assert_eq!(map[&11], "好的");

    // Missing ID must fail
    let raw_missing = r#"{"10": "大家好，欢迎回来。"}"#;
    assert!(parse_and_validate_id_map(raw_missing, &batch).is_err());

    // Extra ID must fail
    let raw_extra = r#"{"10": "大家好", "11": "好的", "12": "多余"}"#;
    assert!(parse_and_validate_id_map(raw_extra, &batch).is_err());

    // Empty translation must fail
    let raw_empty = r#"{"10": "大家好", "11": "   "}"#;
    assert!(parse_and_validate_id_map(raw_empty, &batch).is_err());

    // Runaway hallucination length ratio must fail
    let runaway = format!(r#"{{"10": "{}", "11": "好"}}"#, "非常长的幻觉文本".repeat(30));
    assert!(parse_and_validate_id_map(&runaway, &batch).is_err());

    // Extract JSON from prose
    let extracted = extract_json_object("Here is your JSON:\n{\"1\": \"hi\"}\nDone!").unwrap();
    assert_eq!(extracted, "{\"1\": \"hi\"}");

    // Cacheable system prompt prefix stays byte-identical across batches
    let brief = FilmBrief {
        topic: "Sci-Fi".into(),
        tone: "Tense".into(),
        summary: "Crew explores Mars.".into(),
        characters: vec![],
        extracted_glossary: vec![GlossaryEntry::new("Ares", "战神号")],
    };
    let p1 = build_cacheable_system_prefix(
        "en",
        "zh",
        &StylePreset::MovieColloquial,
        Some(&brief),
        &[GlossaryEntry::new("SubForge", "SubForge")],
    );
    let p2 = build_cacheable_system_prefix(
        "en",
        "zh",
        &StylePreset::MovieColloquial,
        Some(&brief),
        &[GlossaryEntry::new("SubForge", "SubForge")],
    );
    assert_eq!(p1, p2);
    assert!(p1.contains("Ares => 战神号"));

    let user_msg = build_batch_user_message(&[], &batch);
    assert!(user_msg.contains("\"10\""));
    assert!(user_msg.contains("\"11\""));
}

#[tokio::test]
async fn test_llm_translator_binary_split_and_single_line_fallback() {
    let seen_system_prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let sys_clone = Arc::clone(&seen_system_prompts);

    let url = spawn_mock_llm(move |req_body, _idx| {
        let messages = req_body["messages"].as_array().unwrap();
        let sys = messages[0]["content"].as_str().unwrap_or("").to_string();
        let user = messages[1]["content"].as_str().unwrap_or("");
        let is_json_mode = req_body.get("response_format").is_some();

        if is_json_mode {
            sys_clone.lock().unwrap().push(sys);
        }

        // Plain-text single-line fallback call
        if !is_json_mode {
            return "单行兜底译文".to_string();
        }

        // Parse the ID-keyed JSON embedded inside the user prompt
        let json_part = extract_json_object(user).unwrap();
        let input_map: serde_json::Map<String, Value> = serde_json::from_str(&json_part).unwrap();

        // Simulate LLM dropping IDs whenever batch size >= 4 -> triggers binary split!
        if input_map.len() >= 4 {
            return r#"{"1": "第一行", "2": "第二行"}"#.to_string();
        }

        // Simulate persistent invalid JSON for ID "4" even on a 1-line JSON call -> triggers split + single-line fallback!
        if input_map.contains_key("4") {
            return "NOT VALID JSON AT ALL".to_string();
        }

        // Otherwise return valid exact-ID translations
        let mut out = serde_json::Map::new();
        for (k, _) in input_map {
            out.insert(k.clone(), Value::String(format!("第{k}句译文")));
        }
        Value::Object(out).to_string()
    })
    .await;

    let cfg = ProviderConfig::new("mock-deepseek", ProviderKind::DeepSeek)
        .with_api_key("mock-key")
        .with_base_url(url);
    let client = Arc::new(ProviderClient::new(FailoverChain::from_single(cfg)).unwrap());
    let translator = LlmTranslator::new(client);

    let lines = vec![
        TranslationLine::new(1, 0, 1500, "First line of speech."),
        TranslationLine::new(2, 1600, 3000, "Second line of speech."),
        TranslationLine::new(3, 3100, 4500, "Third line of speech."),
        TranslationLine::new(4, 4600, 6000, "Fourth line of speech."),
    ];
    let mut req = TranslateRequest::new(lines, "en", "zh");
    req.batch_size = 4;

    let res = translator.translate_batch(&req).await.unwrap();
    assert_eq!(res.lines.len(), 4);
    assert_eq!(res.lines[0].translated_text, "第1句译文");
    assert_eq!(res.lines[1].translated_text, "第2句译文");
    assert_eq!(res.lines[2].translated_text, "第3句译文");
    assert_eq!(res.lines[3].translated_text, "单行兜底译文");

    // 4 -> [1,2] + [3,4] (split #1), then [3,4] -> [3] + [4] (split #2), then [4] plain fallback!
    assert_eq!(res.binary_splits, 2);
    assert_eq!(res.single_line_fallbacks, 1);
    assert!(res.total_cost_usd > 0.0);

    // Every JSON-mode call used the exact same cacheable system prompt prefix!
    let prompts = seen_system_prompts.lock().unwrap();
    assert!(prompts.len() >= 4);
    for p in prompts.iter() {
        assert_eq!(p, &prompts[0]);
    }
}

#[tokio::test]
async fn test_llm_translator_three_pass_film_brief_and_polish() {
    let url = spawn_mock_llm(move |req_body, _idx| {
        let user = req_body["messages"][1]["content"].as_str().unwrap_or("");
        if user.contains("Transcript sample:") {
            return json!({
                "topic": "AI Subtitle Engineering",
                "tone": "Technical yet accessible",
                "summary": "Overview of SubForge.",
                "characters": [{"name": "Host", "translated_name": "主持人", "role": "Presenter", "speech_style": "Crisp"}],
                "extracted_glossary": [{"source": "SubForge", "target": "SubForge", "note": "Brand", "case_sensitive": true}]
            })
            .to_string();
        }
        if user.contains("Polish the following draft") {
            return r#"{"1": "欢迎来到 SubForge！", "2": "实时翻译更流畅。"}"#.to_string();
        }
        r#"{"1": "非常欢迎大家来到我们的 SubForge 平台！", "2": "实时的字幕翻译将会更加的流畅。"}"#
            .to_string()
    })
    .await;

    let cfg = ProviderConfig::new("mock-openai", ProviderKind::OpenAi)
        .with_api_key("mock-key")
        .with_base_url(url);
    let client = Arc::new(ProviderClient::new(FailoverChain::from_single(cfg)).unwrap());
    let translator = LlmTranslator::new(client);

    let lines = vec![
        TranslationLine::new(1, 0, 1500, "Welcome everyone to our SubForge platform!"),
        TranslationLine::new(2, 1600, 3000, "Real-time subtitle translation becomes much smoother."),
    ];
    let mut req = TranslateRequest::new(lines, "en", "zh");
    req.mode = TranslationMode::Polish;
    req.auto_generate_brief = true;

    let res = translator.translate_batch(&req).await.unwrap();
    assert!(res.film_brief.is_some());
    assert_eq!(
        res.film_brief.as_ref().unwrap().topic,
        "AI Subtitle Engineering"
    );
    assert_eq!(res.lines.len(), 2);
    assert!(res.lines[0].polish_applied);
    assert_eq!(res.lines[0].translated_text, "欢迎来到 SubForge！");
    assert_eq!(res.lines[1].translated_text, "实时翻译更流畅。");
}

#[tokio::test]
async fn test_deepl_translator_mock_http() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let req_str = String::from_utf8_lossy(&buf[..n]);
        assert!(req_str.contains("DeepL-Auth-Key test-key:fx"));
        assert!(req_str.contains("ZH-HANS"));

        let body = r#"{"translations":[{"text":"你好"},{"text":"再见"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
    });

    assert_eq!(normalize_deepl_lang("zh", true), "ZH-HANS");
    assert_eq!(normalize_deepl_lang("en", true), "EN-US");

    let cfg = DeepLConfig::new("test-key:fx")
        .with_base_url(format!("http://127.0.0.1:{}", addr.port()));
    let translator = DeepLTranslator::new(cfg);

    let req = TranslateRequest::new(
        vec![
            TranslationLine::new(1, 0, 1000, "Hello"),
            TranslationLine::new(2, 1000, 2000, "Goodbye"),
        ],
        "en",
        "zh",
    );
    let res = translator.translate_batch(&req).await.unwrap();
    assert_eq!(res.lines.len(), 2);
    assert_eq!(res.lines[0].translated_text, "你好");
    assert_eq!(res.lines[1].translated_text, "再见");
}
