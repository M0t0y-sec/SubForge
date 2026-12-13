use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex as AsyncMutex;

use crate::cloud_whisper::parse_verbose_json;
use crate::error::AsrError;
use crate::types::{AsrEngine, AsrOptions, AsrResult, AudioInput};
use crate::wav::encode_wav_pcm16;
use crate::whisper_cpp::{
    apply_exe_current_dir, configure_hidden_tokio_command, decode_whisper_json_bytes, is_oom_error,
    parse_whisper_cpp_json, sanitize_whisper_json,
};

/// Searches for a sibling `whisper-server.exe` / `whisper-server` executable alongside `cli_path`.
/// If `cli_path` itself already points to `whisper-server(.exe)`, returns it directly.
pub fn find_sibling_whisper_server(cli_path: &Path) -> Option<PathBuf> {
    if let Some(stem) = cli_path.file_stem().and_then(|s| s.to_str()) {
        if stem.eq_ignore_ascii_case("whisper-server") && cli_path.is_file() {
            return Some(cli_path.to_path_buf());
        }
    }
    let dir = cli_path.parent()?;
    for candidate in ["whisper-server.exe", "whisper-server"] {
        let path = dir.join(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

/// Configuration for a persistent resident `whisper-server` subprocess that keeps the GGML
/// model hot in GPU VRAM across all audio chunks and consecutive jobs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhisperServerConfig {
    pub binary_path: PathBuf,
    pub model_path: PathBuf,
    #[serde(default = "default_true")]
    pub use_gpu: bool,
    #[serde(default = "default_threads")]
    pub threads: u32,
    /// Maximum time to wait for `whisper-server` to load the model and start listening.
    #[serde(default = "default_startup_timeout_ms")]
    pub startup_timeout_ms: u64,
    /// Per-chunk HTTP `/inference` timeout.
    #[serde(default = "default_request_timeout_ms")]
    pub request_timeout_ms: u64,
    #[serde(default)]
    pub extra_args: Vec<String>,
}

fn default_true() -> bool {
    true
}
fn default_threads() -> u32 {
    std::thread::available_parallelism()
        .map(|n| (n.get() as u32).clamp(2, 8))
        .unwrap_or(4)
}
fn default_startup_timeout_ms() -> u64 {
    60_000
}
fn default_request_timeout_ms() -> u64 {
    180_000
}

impl WhisperServerConfig {
    pub fn new(binary_path: impl Into<PathBuf>, model_path: impl Into<PathBuf>) -> Self {
        Self {
            binary_path: binary_path.into(),
            model_path: model_path.into(),
            use_gpu: true,
            threads: default_threads(),
            startup_timeout_ms: default_startup_timeout_ms(),
            request_timeout_ms: default_request_timeout_ms(),
            extra_args: Vec::new(),
        }
    }
}

struct RunningServer {
    child: Child,
    port: u16,
    base_url: String,
    stderr_buf: Arc<StdMutex<String>>,
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// Persistent resident `whisper-server` ASR engine.
///
/// Spawns one hidden (`CREATE_NO_WINDOW`) `whisper-server` process lazily on first transcription,
/// keeps the model loaded in GPU VRAM for all subsequent chunks/jobs (eliminating repeated
/// multi-GB VRAM reloads and GPU fan pulsing), and automatically restarts once if the server
/// crashes mid-job.
#[derive(Clone)]
pub struct WhisperServerEngine {
    config: WhisperServerConfig,
    http: reqwest::Client,
    state: Arc<AsyncMutex<Option<RunningServer>>>,
    override_base_url: Option<String>,
}

impl std::fmt::Debug for WhisperServerEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WhisperServerEngine")
            .field("config", &self.config)
            .field("override_base_url", &self.override_base_url)
            .finish()
    }
}

impl WhisperServerEngine {
    pub fn new(config: WhisperServerConfig) -> Self {
        let http = reqwest::Client::builder()
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Some(Duration::from_secs(30)))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            config,
            http,
            state: Arc::new(AsyncMutex::new(None)),
            override_base_url: None,
        }
    }

    /// Creates an engine targeting an already-running server URL (primarily for mock HTTP tests).
    pub fn with_base_url(config: WhisperServerConfig, base_url: impl Into<String>) -> Self {
        let mut engine = Self::new(config);
        engine.override_base_url = Some(base_url.into().trim_end_matches('/').to_string());
        engine
    }

    pub fn config(&self) -> &WhisperServerConfig {
        &self.config
    }

    /// Builds CLI arguments for launching `whisper-server` on the given localhost port.
    pub fn build_server_args(&self, port: u16) -> Vec<String> {
        let threads = self.config.threads.max(1);
        let mut args = vec![
            "-m".to_string(),
            self.config.model_path.to_string_lossy().to_string(),
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            port.to_string(),
            "-t".to_string(),
            threads.to_string(),
        ];
        if !self.config.use_gpu {
            args.push("-ng".to_string());
        }
        args.extend(self.config.extra_args.clone());
        args
    }

    /// Explicitly terminates any running resident `whisper-server` subprocess.
    pub async fn shutdown(&self) {
        let mut guard = self.state.lock().await;
        if let Some(mut srv) = guard.take() {
            let _ = srv.child.kill().await;
        }
    }

    /// Ensures the resident `whisper-server` process is running and accepting HTTP requests.
    async fn ensure_running(&self) -> Result<String, AsrError> {
        if let Some(url) = &self.override_base_url {
            return Ok(url.clone());
        }

        if !self.config.binary_path.exists() {
            return Err(AsrError::BinaryNotFound(
                self.config.binary_path.display().to_string(),
            ));
        }
        if !self.config.model_path.exists() {
            return Err(AsrError::ModelNotFound(
                self.config.model_path.display().to_string(),
            ));
        }

        let mut guard = self.state.lock().await;
        if let Some(existing) = guard.as_mut() {
            match existing.child.try_wait() {
                Ok(None) => return Ok(existing.base_url.clone()),
                Ok(Some(status)) => {
                    let stderr_tail = existing
                        .stderr_buf
                        .lock()
                        .map(|s| s.clone())
                        .unwrap_or_default();
                    tracing::warn!(
                        port = existing.port,
                        code = ?status.code(),
                        stderr = %stderr_tail.trim(),
                        "resident whisper-server exited unexpectedly; respawning"
                    );
                    *guard = None;
                }
                Err(_) => {
                    *guard = None;
                }
            }
        }

        let port = reserve_free_port()?;
        let base_url = format!("http://127.0.0.1:{port}");
        let args = self.build_server_args(port);

        let mut cmd = Command::new(&self.config.binary_path);
        configure_hidden_tokio_command(&mut cmd);
        apply_exe_current_dir(&mut cmd, &self.config.binary_path);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                AsrError::BinaryNotFound(self.config.binary_path.display().to_string())
            } else {
                AsrError::Io(e)
            }
        })?;

        let stderr_buf = Arc::new(StdMutex::new(String::new()));
        if let Some(stderr) = child.stderr.take() {
            let buf_clone = Arc::clone(&stderr_buf);
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr);
                let mut line_buf = Vec::with_capacity(256);
                loop {
                    line_buf.clear();
                    match reader.read_until(b'\n', &mut line_buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&line_buf);
                            if let Ok(mut s) = buf_clone.lock() {
                                if s.len() < 16_384 {
                                    s.push_str(&line);
                                }
                            }
                        }
                    }
                }
            });
        }
        if let Some(stdout) = child.stdout.take() {
            tokio::spawn(async move {
                let mut reader = BufReader::new(stdout);
                let mut line_buf = Vec::with_capacity(256);
                loop {
                    line_buf.clear();
                    match reader.read_until(b'\n', &mut line_buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
            });
        }

        let startup_timeout_ms = self.config.startup_timeout_ms.max(2_000);
        let deadline = tokio::time::Instant::now() + Duration::from_millis(startup_timeout_ms);
        let health_url = format!("{base_url}/");

        loop {
            if let Ok(Some(status)) = child.try_wait() {
                // Give stderr reader a tiny slice to flush final error lines
                tokio::time::sleep(Duration::from_millis(30)).await;
                let stderr_text = stderr_buf
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_default();
                if is_oom_error(&stderr_text, status.code()) {
                    return Err(AsrError::OutOfMemory(stderr_text));
                }
                return Err(AsrError::ProcessFailed {
                    code: status.code(),
                    stderr: stderr_text,
                });
            }

            if let Ok(resp) = self
                .http
                .get(&health_url)
                .timeout(Duration::from_millis(1_000))
                .send()
                .await
            {
                if resp.status().as_u16() < 500 {
                    tracing::info!(
                        port,
                        model = %self.config.model_path.display(),
                        "resident whisper-server ready"
                    );
                    *guard = Some(RunningServer {
                        child,
                        port,
                        base_url: base_url.clone(),
                        stderr_buf,
                    });
                    return Ok(base_url);
                }
            }

            if tokio::time::Instant::now() >= deadline {
                let _ = child.kill().await;
                return Err(AsrError::Timeout {
                    kind: "whisper-server startup",
                    timeout_ms: startup_timeout_ms,
                });
            }

            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    async fn invalidate_server(&self) {
        let mut guard = self.state.lock().await;
        if let Some(mut srv) = guard.take() {
            let _ = srv.child.kill().await;
        }
    }

    async fn send_inference(
        &self,
        base_url: &str,
        wav_bytes: Vec<u8>,
        offset_ms: u64,
        options: &AsrOptions,
    ) -> Result<AsrResult, AsrError> {
        let file_part = Part::bytes(wav_bytes)
            .file_name("chunk.wav")
            .mime_str("audio/wav")
            .map_err(|e| AsrError::InvalidOutput(e.to_string()))?;

        let language = options
            .language
            .as_deref()
            .filter(|l| !l.trim().is_empty())
            .unwrap_or("auto")
            .to_string();

        let mut form = Form::new()
            .part("file", file_part)
            .text("response_format", "verbose_json")
            .text("temperature", format!("{:.2}", options.temperature))
            .text("language", language);

        if let Some(prompt) = &options.initial_prompt {
            if !prompt.trim().is_empty() {
                form = form.text("prompt", prompt.clone());
            }
        }

        let url = format!("{}/inference", base_url.trim_end_matches('/'));
        let timeout_ms = options
            .timeout_ms
            .min(self.config.request_timeout_ms)
            .max(1_000);

        let resp = self
            .http
            .post(&url)
            .timeout(Duration::from_millis(timeout_ms))
            .multipart(form)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    AsrError::Timeout {
                        kind: "whisper-server inference",
                        timeout_ms,
                    }
                } else {
                    AsrError::ApiError {
                        status: 0,
                        message: e.to_string(),
                    }
                }
            })?;

        let status = resp.status();
        let raw_bytes = resp.bytes().await.map_err(|e| AsrError::ApiError {
            status: status.as_u16(),
            message: format!("failed to read whisper-server response body: {e}"),
        })?;

        if !status.is_success() {
            let msg = decode_whisper_json_bytes(&raw_bytes);
            if is_oom_error(&msg, None) {
                return Err(AsrError::OutOfMemory(msg));
            }
            return Err(AsrError::ApiError {
                status: status.as_u16(),
                message: msg,
            });
        }

        parse_whisper_server_response(&raw_bytes, offset_ms)
    }
}

#[async_trait]
impl AsrEngine for WhisperServerEngine {
    fn name(&self) -> &str {
        "whisper-server"
    }

    async fn transcribe(
        &self,
        audio: &AudioInput,
        options: &AsrOptions,
    ) -> Result<AsrResult, AsrError> {
        let started = Instant::now();
        let wav_bytes = encode_wav_pcm16(&audio.samples, audio.sample_rate);

        let mut last_err: Option<AsrError> = None;
        let max_attempts = if self.override_base_url.is_some() {
            1
        } else {
            2
        };

        for attempt in 0..max_attempts {
            let base_url = self.ensure_running().await?;
            match self
                .send_inference(&base_url, wav_bytes.clone(), audio.offset_ms, options)
                .await
            {
                Ok(mut result) => {
                    result.elapsed_ms = started.elapsed().as_millis() as u64;
                    return Ok(result);
                }
                Err(err) => {
                    let is_transport_crash = matches!(
                        &err,
                        AsrError::ApiError { status: 0, .. }
                            | AsrError::ApiError { status: 500..=599, .. }
                    );
                    if attempt + 1 < max_attempts && is_transport_crash {
                        tracing::warn!(
                            error = %err,
                            "whisper-server connection failed mid-job; restarting server and retrying chunk once"
                        );
                        self.invalidate_server().await;
                        last_err = Some(err);
                        continue;
                    }
                    return Err(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            AsrError::InvalidOutput("whisper-server failed without error".into())
        }))
    }
}

/// Parses raw bytes returned by `whisper-server` `/inference` (`verbose_json` or `whisper.cpp`
/// JSON layout), applying UTF-8 lossy decoding, BOM stripping, and control-character sanitization.
pub fn parse_whisper_server_response(
    raw_bytes: &[u8],
    offset_ms: u64,
) -> Result<AsrResult, AsrError> {
    let decoded = decode_whisper_json_bytes(raw_bytes);
    let sanitized = sanitize_whisper_json(&decoded);
    let payload: Value = serde_json::from_str(&sanitized).map_err(|e| {
        AsrError::InvalidOutput(format!("failed to parse whisper-server JSON: {e}"))
    })?;

    // Support both whisper.cpp `-oj` (`transcription` array) and OpenAI-style `verbose_json`.
    let mut res = if payload.get("transcription").is_some() {
        let mut r = parse_whisper_cpp_json(&sanitized, offset_ms)?;
        r.engine_name = "whisper-server".to_string();
        r
    } else {
        parse_verbose_json(&payload, offset_ms, "whisper-server")?
    };

    // Strip any stray U+FFFD or non-whitespace control chars from segment text and word tokens
    // so partial multi-byte CJK/Japanese BPE fragments never pollute subtitles.
    for seg in &mut res.segments {
        seg.text = seg
            .text
            .chars()
            .filter(|&c| c != '\u{FFFD}' && (!c.is_control() || c.is_whitespace()))
            .collect::<String>()
            .trim()
            .to_string();

        seg.words.retain_mut(|w| {
            w.word = w
                .word
                .chars()
                .filter(|&c| c != '\u{FFFD}' && !c.is_control())
                .collect::<String>()
                .trim()
                .to_string();
            !w.word.is_empty()
        });
    }
    res.segments.retain(|seg| !seg.text.is_empty());

    Ok(res)
}

fn reserve_free_port() -> Result<u16, AsrError> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}
