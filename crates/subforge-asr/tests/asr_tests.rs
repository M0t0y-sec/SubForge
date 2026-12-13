use std::path::PathBuf;
use subforge_asr::{
    classify_vendor, compute_compression_ratio, decode_whisper_json_bytes, detect_hardware,
    encode_wav_pcm16, find_sibling_whisper_server, is_oom_error, parse_nvidia_smi_csv,
    parse_sherpa_output, parse_verbose_json, parse_whisper_cpp_json, parse_whisper_cpp_json_bytes,
    parse_whisper_server_response, parse_windows_cim_json, recommend_for_hardware,
    sanitize_whisper_json, AsrEngine, AsrOptions, AudioInput, CloudWhisperConfig,
    CloudWhisperEngine, DemoAsrEngine, GpuInfo, GpuVendor, HardwareDetector, HardwareInfo,
    OomFallbackLevel, SherpaOnnxConfig, SherpaOnnxEngine, WhisperCppConfig, WhisperCppEngine,
    WhisperServerConfig, WhisperServerEngine,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[tokio::test]
async fn test_demo_asr_engine_deterministic_and_offset_shifted() {
    let engine = DemoAsrEngine::new();
    // 8 seconds at 16 kHz mono
    let samples = vec![0.05f32; 16_000 * 8];
    let audio = AudioInput::new(samples, 16_000, 5_000);
    let res = engine
        .transcribe(&audio, &AsrOptions::default())
        .await
        .unwrap();

    assert_eq!(res.language, "en");
    assert_eq!(res.engine_name, "demo-asr");
    assert!(res.segments.len() >= 2);

    for seg in &res.segments {
        assert!(seg.start_ms >= 5_000);
        assert!(seg.end_ms <= 13_000);
        assert!(seg.end_ms > seg.start_ms);
        assert!(!seg.text.is_empty());
        assert!(!seg.words.is_empty());
        assert!(seg.avg_logprob > -1.0);
        assert!(seg.no_speech_prob < 0.6);
        assert!(seg.compression_ratio < 2.4);
    }

    // Empty audio should return empty segments gracefully
    let empty = engine
        .transcribe(&AudioInput::new(vec![], 16_000, 0), &AsrOptions::default())
        .await
        .unwrap();
    assert!(empty.segments.is_empty());
}

#[test]
fn test_wav_encoding_and_compression_ratio() {
    let samples = vec![-1.5, -1.0, 0.0, 0.5, 1.0, 1.5];
    let wav = encode_wav_pcm16(&samples, 16_000);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    assert_eq!(&wav[12..16], b"fmt ");
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(wav.len(), 44 + samples.len() * 2);

    let normal_ratio =
        compute_compression_ratio("Our streaming pipeline processes audio and translation.");
    assert!(normal_ratio > 0.5 && normal_ratio < 2.2);

    let hallucination = "Thank you for watching! ".repeat(40);
    let hall_ratio = compute_compression_ratio(&hallucination);
    assert!(
        hall_ratio > 2.4,
        "expected repetitive loop compression ratio > 2.4, got {hall_ratio}"
    );
}

#[tokio::test]
async fn test_cloud_whisper_multipart_upload_and_verbose_json() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let mut content_length = 0usize;
        let mut header_end = None;
        loop {
            let n = socket.read(&mut tmp).await.unwrap();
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

        // Verify multipart upload contains RIFF WAV header & verbose_json field
        assert!(buf.windows(4).any(|w| w == b"RIFF"));
        let req_str = String::from_utf8_lossy(&buf);
        assert!(req_str.contains("verbose_json"));
        assert!(req_str.contains("Bearer test-cloud-key"));

        let body = r#"{
            "language": "english",
            "duration": 2.5,
            "text": "Hello SubForge.",
            "words": [
                {"word": "Hello", "start": 0.1, "end": 0.6},
                {"word": "SubForge.", "start": 0.7, "end": 1.4}
            ],
            "segments": [
                {
                    "id": 0,
                    "start": 0.1,
                    "end": 1.4,
                    "text": " Hello SubForge.",
                    "avg_logprob": -0.22,
                    "no_speech_prob": 0.01,
                    "compression_ratio": 1.15
                }
            ]
        }"#;

        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
    });

    let mut cfg = CloudWhisperConfig::openai("test-cloud-key");
    cfg.base_url = format!("http://127.0.0.1:{}", addr.port());
    let engine = CloudWhisperEngine::new(cfg);

    let audio = AudioInput::new(vec![0.1f32; 16_000], 16_000, 2_000);
    let res = engine
        .transcribe(&audio, &AsrOptions::default())
        .await
        .unwrap();

    assert_eq!(res.language, "english");
    assert_eq!(res.segments.len(), 1);
    let seg = &res.segments[0];
    assert_eq!(seg.text, "Hello SubForge.");
    assert_eq!(seg.start_ms, 2_100);
    assert_eq!(seg.end_ms, 3_400);
    assert_eq!(seg.words.len(), 2);
    assert_eq!(seg.words[0].word, "Hello");
    assert_eq!(seg.words[0].start_ms, 2_100);
}

#[test]
fn test_whisper_cpp_json_parser_and_oom_fallback_args() {
    let sample_json = r#"{
        "result": { "language": "en" },
        "transcription": [
            {
                "offsets": { "from": 500, "to": 2500 },
                "text": " SubForge rocks!",
                "tokens": [
                    { "text": "[_BEG_]", "offsets": { "from": 500, "to": 500 }, "p": 1.0 },
                    { "text": " Sub", "offsets": { "from": 500, "to": 900 }, "p": 0.92 },
                    { "text": "Forge", "offsets": { "from": 900, "to": 1400 }, "p": 0.96 },
                    { "text": " rocks!", "offsets": { "from": 1500, "to": 2500 }, "p": 0.94 }
                ]
            }
        ]
    }"#;

    let res = parse_whisper_cpp_json(sample_json, 10_000).unwrap();
    assert_eq!(res.language, "en");
    assert_eq!(res.segments.len(), 1);
    let seg = &res.segments[0];
    assert_eq!(seg.text, "SubForge rocks!");
    assert_eq!(seg.start_ms, 10_500);
    assert_eq!(seg.end_ms, 12_500);
    // " Sub" + "Forge" merged into single word "SubForge"
    assert_eq!(seg.words.len(), 2);
    assert_eq!(seg.words[0].word, "SubForge");
    assert_eq!(seg.words[1].word, "rocks!");

    assert!(is_oom_error("CUDA out of memory while allocating buffer", Some(1)));
    assert!(is_oom_error("std::bad_alloc", None));
    assert!(!is_oom_error("invalid argument", Some(1)));

    let cfg = WhisperCppConfig::new("whisper-cli.exe", "ggml-large-v3-turbo.bin");
    let engine = WhisperCppEngine::new(cfg);
    let opts = AsrOptions {
        threads: Some(8),
        beam_size: 5,
        ..Default::default()
    };

    let gpu_args = engine.build_args(
        &PathBuf::from("in.wav"),
        &PathBuf::from("out"),
        &opts,
        OomFallbackLevel::GpuDefault,
    );
    assert!(!gpu_args.contains(&"-ng".to_string()));
    assert!(gpu_args.contains(&"8".to_string()));

    let reduced_args = engine.build_args(
        &PathBuf::from("in.wav"),
        &PathBuf::from("out"),
        &opts,
        OomFallbackLevel::GpuReducedThreadsBeam,
    );
    assert!(!reduced_args.contains(&"-ng".to_string()));
    assert!(reduced_args.contains(&"4".to_string()));
    assert!(reduced_args.contains(&"1".to_string()));

    let cpu_args = engine.build_args(
        &PathBuf::from("in.wav"),
        &PathBuf::from("out"),
        &opts,
        OomFallbackLevel::CpuFallback,
    );
    assert!(cpu_args.contains(&"-ng".to_string()));
}

#[cfg(target_os = "windows")]
#[tokio::test]
async fn test_whisper_cpp_subprocess_oom_fallback_to_cpu() {
    // Create a mock .cmd worker that simulates GPU OOM unless `-ng` (CPU fallback) is passed.
    let dir = std::env::temp_dir().join(format!("subforge-mock-whisper-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script_path = dir.join("mock_whisper.cmd");
    let model_path = dir.join("fake.bin");
    std::fs::write(&model_path, b"mock-model").unwrap();

    let script = r#"@echo off
setlocal enabledelayedexpansion
set "OUT="
set "HAS_NG=0"
:loop
if "%~1"=="" goto done
if "%~1"=="-of" (
  set "OUT=%~2"
  shift
)
if "%~1"=="-ng" (
  set "HAS_NG=1"
)
shift
goto loop
:done
if "%HAS_NG%"=="0" (
  echo CUDA out of memory 1>&2
  exit /b 1
)
echo {"result":{"language":"en"},"transcription":[{"offsets":{"from":0,"to":1200},"text":"Recovered on CPU"}]} > "%OUT%.json"
exit /b 0
"#;
    std::fs::write(&script_path, script).unwrap();

    let cfg = WhisperCppConfig::new(&script_path, &model_path);
    let engine = WhisperCppEngine::new(cfg);
    let audio = AudioInput::new(vec![0.0f32; 8_000], 16_000, 1_000);
    let res = engine
        .transcribe(&audio, &AsrOptions::default())
        .await
        .expect("should auto-fallback from GPU OOM to CPU");

    assert_eq!(res.segments.len(), 1);
    assert_eq!(res.segments[0].text, "Recovered on CPU");
    assert_eq!(res.segments[0].start_ms, 1_000);
    assert_eq!(res.segments[0].end_ms, 2_200);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_sherpa_onnx_parser_and_args() {
    let stdout = r#"
Creating recognizer...
{"text": "你好世界", "tokens": ["你", "好", "世", "界"], "timestamps": [0.1, 0.3, 0.5, 0.8], "lang": "<|zh|>"}
"#;
    let res = parse_sherpa_output(stdout, "", 3_000, 1_500, "sherpa-onnx-sensevoice").unwrap();
    assert_eq!(res.language, "zh");
    assert_eq!(res.segments.len(), 1);
    assert_eq!(res.segments[0].text, "你好世界");
    assert_eq!(res.segments[0].words.len(), 4);
    assert_eq!(res.segments[0].words[0].start_ms, 3_100);

    let cfg = SherpaOnnxConfig::sense_voice("sherpa-onnx-offline.exe", "models/sensevoice");
    let engine = SherpaOnnxEngine::new(cfg);
    let args = engine.build_args(&PathBuf::from("test.wav"), &AsrOptions::default());
    assert!(args.iter().any(|a| a.starts_with("--sense-voice-model=")));
    assert!(args.iter().any(|a| a == "--sense-voice-use-itn=true"));
}

#[test]
fn test_hardware_detection_and_tier_recommendations() {
    // Live host probe
    let report = HardwareDetector::detect();
    assert!(report.hardware.cpu_cores >= 1);
    assert!(report.hardware.total_ram_mb >= 512);
    assert!(!report.recommendation.recommended_asr_model.is_empty());
    assert!(report.recommendation.estimated_speed_multiplier >= 1.0);
    let _ = detect_hardware();

    // Parse nvidia-smi CSV
    let parsed = parse_nvidia_smi_csv("NVIDIA GeForce RTX 4060, 8188, 560.81\n");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].vendor, GpuVendor::Nvidia);
    assert_eq!(parsed[0].vram_mb, 8188);
    assert!(parsed[0].cuda_available);
    assert_eq!(classify_vendor("AMD Radeon RX 7800 XT"), GpuVendor::Amd);

    // RTX 4090 tier
    let rtx4090 = HardwareInfo {
        os: "windows".into(),
        arch: "x86_64".into(),
        cpu_cores: 16,
        cpu_brand: "Ryzen 9".into(),
        total_ram_mb: 65536,
        gpus: vec![GpuInfo {
            name: "RTX 4090".into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: 24576,
            cuda_available: true,
            driver_version: Some("560.0".into()),
        }],
        primary_gpu: Some(GpuInfo {
            name: "RTX 4090".into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: 24576,
            cuda_available: true,
            driver_version: Some("560.0".into()),
        }),
        cuda_available: true,
    };
    let rec_4090 = recommend_for_hardware(&rtx4090);
    assert_eq!(rec_4090.recommended_asr_model, "large-v3");
    assert_eq!(rec_4090.recommended_quantization, "fp16");

    // RTX 4060 8GB tier
    let rtx4060 = HardwareInfo {
        primary_gpu: Some(parsed[0].clone()),
        gpus: parsed,
        ..rtx4090.clone()
    };
    let rec_4060 = recommend_for_hardware(&rtx4060);
    assert_eq!(rec_4060.recommended_asr_model, "large-v3-turbo");

    // CPU-only 8-core 16GB tier
    let cpu_only = HardwareInfo {
        os: "windows".into(),
        arch: "x86_64".into(),
        cpu_cores: 8,
        cpu_brand: "Intel i7".into(),
        total_ram_mb: 16384,
        gpus: vec![],
        primary_gpu: None,
        cuda_available: false,
    };
    let rec_cpu = recommend_for_hardware(&cpu_only);
    assert_eq!(rec_cpu.recommended_asr_engine, "sherpa-onnx-sensevoice");

    // Verify parse_verbose_json direct call
    let v = serde_json::json!({"language": "ja", "text": "こんにちは", "duration": 1.0});
    let r = parse_verbose_json(&v, 0, "openai-whisper").unwrap();
    assert_eq!(r.segments[0].text, "こんにちは");
}

#[test]
fn test_whisper_cpp_json_invalid_utf8_japanese_bpe_tokens() {
    // Simulate whisper.cpp `-ojf` on Japanese audio where segment-level `text` is valid UTF-8
    // ("こんにちは、世界！") while individual BPE token entries contain split UTF-8 bytes
    // (e.g. 0xE3 0x81 without the trailing byte, followed by 0x93).
    let mut raw: Vec<u8> = Vec::new();
    raw.extend_from_slice(
        br#"{"result":{"language":"ja"},"transcription":[{"offsets":{"from":100,"to":2400},"text":" "#,
    );
    raw.extend_from_slice("こんにちは、世界！".as_bytes());
    raw.extend_from_slice(br#"","tokens":[{"text":"[_BEG_]","offsets":{"from":100,"to":100},"p":1.0},{"text":""#);
    // Incomplete UTF-8 prefix bytes for 'こ' (0xE3 0x81 0x93)
    raw.extend_from_slice(&[0xE3, 0x81]);
    raw.extend_from_slice(br#"","offsets":{"from":100,"to":400},"p":0.91},{"text":""#);
    // Orphan continuation byte 0x93
    raw.extend_from_slice(&[0x93]);
    raw.extend_from_slice(br#"","offsets":{"from":400,"to":700},"p":0.93},{"text":" "#);
    raw.extend_from_slice("世界".as_bytes());
    raw.extend_from_slice(
        br#"","offsets":{"from":1200,"to":2200},"p":0.97}]}]}"#,
    );

    // Raw bytes are genuinely invalid UTF-8
    assert!(std::str::from_utf8(&raw).is_err());

    let res = parse_whisper_cpp_json_bytes(&raw, 5_000).expect("lossy UTF-8 JSON should parse");
    assert_eq!(res.language, "ja");
    assert_eq!(res.segments.len(), 1);
    let seg = &res.segments[0];
    assert_eq!(seg.text, "こんにちは、世界！");
    assert_eq!(seg.start_ms, 5_100);
    assert_eq!(seg.end_ms, 7_400);
    // Pure U+FFFD partial BPE tokens must not pollute `words`, while valid tokens remain intact
    assert_eq!(seg.words.len(), 1);
    assert_eq!(seg.words[0].word, "世界");
    assert!(!seg.words.iter().any(|w| w.word.contains('\u{FFFD}')));
    assert!(seg.avg_logprob > -0.5 && seg.avg_logprob < 0.0);
}

#[test]
fn test_whisper_cpp_json_bom_and_raw_control_chars() {
    // Prefix with UTF-8 BOM (EF BB BF), structural newlines/tabs outside strings,
    // and raw unescaped ASCII control bytes (0x0B vertical tab, 0x00 NUL, 0x0A newline) inside token strings.
    let mut raw: Vec<u8> = vec![0xEF, 0xBB, 0xBF];
    raw.extend_from_slice(b"{\n\t\"result\": { \"language\": \"ja\" },\n\t\"transcription\": [\n\t\t{\n");
    raw.extend_from_slice(b"\t\t\t\"offsets\": { \"from\": 0, \"to\": 1500 },\n");
    raw.extend_from_slice(b"\t\t\t\"text\": \"");
    raw.extend_from_slice("テスト字幕".as_bytes());
    raw.extend_from_slice(&[0x00]); // stray NUL inside segment text
    raw.extend_from_slice(b"\",\n\t\t\t\"tokens\": [\n");
    raw.extend_from_slice(b"\t\t\t\t{ \"text\": \"");
    raw.extend_from_slice(&[0x0B, 0x00]); // pure raw control bytes token
    raw.extend_from_slice(b"\", \"offsets\": { \"from\": 0, \"to\": 200 }, \"p\": 0.85 },\n");
    raw.extend_from_slice(b"\t\t\t\t{ \"text\": \" ");
    raw.extend_from_slice("テスト".as_bytes());
    raw.extend_from_slice(&[0x0B]); // raw vertical tab inside word token
    raw.extend_from_slice(b"\", \"offsets\": { \"from\": 200, \"to\": 1500 }, \"p\": 0.95 }\n");
    raw.extend_from_slice(b"\t\t\t]\n\t\t}\n\t]\n}\n");

    let decoded = decode_whisper_json_bytes(&raw);
    assert!(!decoded.starts_with('\u{FEFF}'));
    let sanitized = sanitize_whisper_json(&decoded);
    assert!(sanitized.contains("\\u000b"));
    assert!(sanitized.contains("\\u0000"));
    // Structural whitespace outside strings preserved
    assert!(sanitized.contains("{\n\t\"result\""));

    let res = parse_whisper_cpp_json_bytes(&raw, 0).expect("BOM + control chars JSON should parse");
    assert_eq!(res.language, "ja");
    assert_eq!(res.segments.len(), 1);
    assert_eq!(res.segments[0].text, "テスト字幕");
    assert_eq!(res.segments[0].words.len(), 1);
    assert_eq!(res.segments[0].words[0].word, "テスト");
}

#[cfg(target_os = "windows")]
#[tokio::test]
async fn test_whisper_cpp_engine_reads_raw_invalid_utf8_json_file() {
    let dir = std::env::temp_dir().join(format!(
        "subforge-mock-whisper-utf8-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let script_path = dir.join("mock_whisper_ja.cmd");
    let model_path = dir.join("fake_ja.bin");
    let fixture_json = dir.join("fixture_raw.json");
    std::fs::write(&model_path, b"mock-model").unwrap();

    // Build a real binary out.json fixture containing UTF-8 BOM + valid Japanese text + invalid split BPE bytes + raw 0x0B
    let mut raw_fixture: Vec<u8> = vec![0xEF, 0xBB, 0xBF];
    raw_fixture.extend_from_slice(
        br#"{"result":{"language":"ja"},"transcription":[{"offsets":{"from":250,"to":1800},"text":""#,
    );
    raw_fixture.extend_from_slice("おはようございます".as_bytes());
    raw_fixture.extend_from_slice(br#"","tokens":[{"text":""#);
    raw_fixture.extend_from_slice(&[0xE3, 0x81, 0x0B]);
    raw_fixture.extend_from_slice(br#"","offsets":{"from":250,"to":600},"p":0.92},{"text":" "#);
    raw_fixture.extend_from_slice("おはよう".as_bytes());
    raw_fixture.extend_from_slice(br#"","offsets":{"from":600,"to":1800},"p":0.96}]}]}"#);
    std::fs::write(&fixture_json, &raw_fixture).unwrap();

    let script = format!(
        r#"@echo off
setlocal enabledelayedexpansion
set "OUT="
:loop
if "%~1"=="" goto done
if "%~1"=="-of" (
  set "OUT=%~2"
  shift
)
shift
goto loop
:done
copy /y "{}" "%OUT%.json" >nul
exit /b 0
"#,
        fixture_json.display()
    );
    std::fs::write(&script_path, script).unwrap();

    let mut cfg = WhisperCppConfig::new(&script_path, &model_path);
    cfg.use_gpu = false;
    let engine = WhisperCppEngine::new(cfg);
    let audio = AudioInput::new(vec![0.0f32; 16_000], 16_000, 3_000);
    let res = engine
        .transcribe(&audio, &AsrOptions::default())
        .await
        .expect("WhisperCppEngine should read raw bytes with invalid UTF-8 BPE tokens cleanly");

    assert_eq!(res.language, "ja");
    assert_eq!(res.segments.len(), 1);
    assert_eq!(res.segments[0].text, "おはようございます");
    assert_eq!(res.segments[0].start_ms, 3_250);
    assert_eq!(res.segments[0].end_ms, 4_800);
    assert_eq!(res.segments[0].words.len(), 1);
    assert_eq!(res.segments[0].words[0].word, "おはよう");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_windows_cim_64bit_vram_enrichment_and_stale_gpu_filtering() {
    // Simulates a Windows machine with an active 16 GB AMD Radeon RX 9070 XT whose WMI
    // AdapterRAM is capped at uint32 (~4 GB), an active 512 MB iGPU, an active virtual adapter,
    // an active fallback-only GPU without a registry qwMemorySize entry, plus a stale uninstalled
    // NVIDIA RTX 4060 entry lingering in the registry class key.
    let sample = r#"{
        "cpu": "AMD Ryzen 7 9800X3D 8-Core Processor",
        "ram_mb": 32768,
        "gpus": [
            { "name": "GameViewer Virtual Display Adapter", "adapter_ram_bytes": null, "driver": "15.6.5.199" },
            { "name": "AMD Radeon RX 9070 XT", "adapter_ram_bytes": 4293918720, "driver": "32.0.32029.2010" },
            { "name": "AMD Radeon(TM) Graphics", "adapter_ram_bytes": 536870912, "driver": "32.0.21045.29003" },
            { "name": "Intel(R) Arc(TM) A380 Graphics", "adapter_ram_bytes": 2147483648, "driver": "31.0.101" }
        ],
        "reg": [
            { "desc": "AMD Radeon(TM) Graphics", "qw_bytes": 536870912 },
            { "desc": "NVIDIA GeForce RTX 4060", "qw_bytes": 8585740288 },
            { "desc": "amd radeon rx 9070 xt", "qw_bytes": 4293918720 },
            { "desc": "AMD Radeon RX 9070 XT", "qw_bytes": 17095983104 },
            { "desc": "GameViewer Virtual Display Adapter", "qw_bytes": null }
        ]
    }"#;

    let (cpu, ram_mb, mut gpus) =
        parse_windows_cim_json(sample).expect("CIM + registry JSON should parse");
    assert_eq!(cpu, "AMD Ryzen 7 9800X3D 8-Core Processor");
    assert_eq!(ram_mb, 32768);
    // Stale RTX 4060 must NOT be included
    assert_eq!(gpus.len(), 4);
    assert!(
        !gpus.iter().any(|g| g.name.contains("4060")),
        "stale registry GPU must not appear in active GPU list"
    );

    // Verify RX 9070 XT got the 64-bit max qwMemorySize (17095983104 bytes = 16304 MB)
    let rx = gpus
        .iter()
        .find(|g| g.name == "AMD Radeon RX 9070 XT")
        .expect("RX 9070 XT present");
    assert_eq!(rx.vram_mb, 16_304);
    assert_eq!(rx.vendor, GpuVendor::Amd);
    assert!(!rx.cuda_available);

    // Verify fallback to AdapterRAM when registry has no qw_bytes for that adapter
    let arc = gpus
        .iter()
        .find(|g| g.name.contains("Arc"))
        .expect("Arc GPU present");
    assert_eq!(arc.vram_mb, 2048);

    // Sort with same priority as detect_hardware(): discrete 16 GB GPU beats 512 MB iGPU
    gpus.sort_by(|a, b| {
        b.cuda_available
            .cmp(&a.cuda_available)
            .then_with(|| b.vram_mb.cmp(&a.vram_mb))
    });
    assert_eq!(gpus[0].name, "AMD Radeon RX 9070 XT");
    assert_eq!(gpus[0].vram_mb, 16_304);

    let info = HardwareInfo {
        os: "windows".into(),
        arch: "x86_64".into(),
        cpu_cores: 16,
        cpu_brand: cpu,
        total_ram_mb: ram_mb,
        primary_gpu: Some(gpus[0].clone()),
        gpus,
        cuda_available: false,
    };
    let rec = recommend_for_hardware(&info);
    assert_eq!(rec.recommended_asr_engine, "whisper-cpp-vulkan");
    assert_eq!(rec.recommended_asr_model, "large-v3-turbo");
}

#[test]
fn test_find_sibling_whisper_server_and_args() {
    let dir = std::env::temp_dir().join(format!("subforge-sibling-srv-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let cli_path = dir.join("whisper-cli.exe");
    std::fs::write(&cli_path, b"cli").unwrap();
    // No sibling server yet
    assert!(find_sibling_whisper_server(&cli_path).is_none());

    // Add sibling whisper-server.exe
    let srv_path = dir.join("whisper-server.exe");
    std::fs::write(&srv_path, b"server").unwrap();
    assert_eq!(find_sibling_whisper_server(&cli_path), Some(srv_path.clone()));
    // Direct server path returns itself
    assert_eq!(find_sibling_whisper_server(&srv_path), Some(srv_path.clone()));

    let mut cfg = WhisperServerConfig::new(&srv_path, dir.join("ggml-large-v3-turbo.bin"));
    cfg.threads = 6;
    cfg.use_gpu = false;
    let engine = WhisperServerEngine::new(cfg);
    let args = engine.build_server_args(48123);
    assert!(args.contains(&"--host".to_string()));
    assert!(args.contains(&"127.0.0.1".to_string()));
    assert!(args.contains(&"--port".to_string()));
    assert!(args.contains(&"48123".to_string()));
    assert!(args.contains(&"-t".to_string()));
    assert!(args.contains(&"6".to_string()));
    assert!(args.contains(&"-ng".to_string()));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_whisper_server_engine_inference_with_invalid_utf8_japanese_bpe() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let mut content_length = 0usize;
        let mut header_end = None;
        loop {
            let n = socket.read(&mut tmp).await.unwrap();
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

        // Verify POST /inference with multipart WAV + verbose_json
        let req_head = String::from_utf8_lossy(&buf[..header_end.unwrap_or(buf.len())]);
        assert!(req_head.starts_with("POST /inference "));
        assert!(buf.windows(4).any(|w| w == b"RIFF"));
        let req_all = String::from_utf8_lossy(&buf);
        assert!(req_all.contains("verbose_json"));

        // Respond with UTF-8 BOM + verbose_json containing valid Japanese segment text
        // plus invalid split BPE bytes (0xE3 0x81) & raw control char (0x0B) inside words.
        let mut body: Vec<u8> = vec![0xEF, 0xBB, 0xBF];
        body.extend_from_slice(br#"{"language":"ja","duration":2.0,"segments":[{"id":0,"start":0.2,"end":1.8,"text":" "#);
        body.extend_from_slice("今日はいい天気ですね".as_bytes());
        body.extend_from_slice(br#"","avg_logprob":-0.19,"no_speech_prob":0.01,"words":[{"word":""#);
        body.extend_from_slice(&[0xE3, 0x81, 0x0B]);
        body.extend_from_slice(br#"","start":0.2,"end":0.5},{"word":""#);
        body.extend_from_slice("天気".as_bytes());
        body.extend_from_slice(br#"","start":0.8,"end":1.4}]}]}"#);

        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(header.as_bytes()).await.unwrap();
        socket.write_all(&body).await.unwrap();
    });

    let cfg = WhisperServerConfig::new("whisper-server.exe", "ggml-large-v3-turbo.bin");
    let engine =
        WhisperServerEngine::with_base_url(cfg, format!("http://127.0.0.1:{}", addr.port()));

    let audio = AudioInput::new(vec![0.05f32; 16_000 * 2], 16_000, 10_000);
    let res = engine
        .transcribe(&audio, &AsrOptions::default())
        .await
        .expect("WhisperServerEngine /inference should succeed with lossy UTF-8 JSON");

    assert_eq!(res.engine_name, "whisper-server");
    assert_eq!(res.language, "ja");
    assert_eq!(res.segments.len(), 1);
    assert_eq!(res.segments[0].text, "今日はいい天気ですね");
    assert_eq!(res.segments[0].start_ms, 10_200);
    assert_eq!(res.segments[0].end_ms, 11_800);
    // Corrupted split BPE word stripped, valid word kept with shifted offset_ms
    assert_eq!(res.segments[0].words.len(), 1);
    assert_eq!(res.segments[0].words[0].word, "天気");
    assert_eq!(res.segments[0].words[0].start_ms, 10_800);

    // Also verify whisper.cpp `transcription` JSON layout works through `parse_whisper_server_response`
    let oj_bytes = br#"{"result":{"language":"en"},"transcription":[{"offsets":{"from":100,"to":900},"text":" Resident server works"}]}"#;
    let oj_res = parse_whisper_server_response(oj_bytes, 2_000).unwrap();
    assert_eq!(oj_res.engine_name, "whisper-server");
    assert_eq!(oj_res.segments[0].text, "Resident server works");
    assert_eq!(oj_res.segments[0].start_ms, 2_100);
}
