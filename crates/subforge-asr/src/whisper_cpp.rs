use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::error::AsrError;
use crate::types::{AsrEngine, AsrOptions, AsrResult, AsrWord, AudioInput, RawAsrSegment};
use crate::wav::{compute_compression_ratio, encode_wav_pcm16};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Suppresses console window creation on Windows for background CLI worker subprocesses.
pub(crate) fn configure_hidden_tokio_command(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Suppresses console window creation on Windows for synchronous probe commands (`powershell`, `nvidia-smi`).
pub(crate) fn configure_hidden_std_command(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Sets working directory to the executable's parent directory if it exists, ensuring sibling
/// shared libraries (e.g. `ggml-hip.dll`, `amdhip64_7.dll`, `whisper.dll`) resolve reliably.
pub(crate) fn apply_exe_current_dir(cmd: &mut tokio::process::Command, binary_path: &Path) {
    if let Some(dir) = binary_path.parent() {
        if !dir.as_os_str().is_empty() && dir.exists() {
            cmd.current_dir(dir);
        }
    }
}

/// Execution tier in the OOM auto-fallback chain for `whisper.cpp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OomFallbackLevel {
    GpuDefault,
    GpuReducedThreadsBeam,
    CpuFallback,
}

impl OomFallbackLevel {
    pub fn next(self) -> Option<Self> {
        match self {
            Self::GpuDefault => Some(Self::GpuReducedThreadsBeam),
            Self::GpuReducedThreadsBeam => Some(Self::CpuFallback),
            Self::CpuFallback => None,
        }
    }
}

/// Configuration for isolated `whisper.cpp` (`whisper-cli` / `main.exe`) subprocess execution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhisperCppConfig {
    pub binary_path: PathBuf,
    pub model_path: PathBuf,
    #[serde(default = "default_true")]
    pub use_gpu: bool,
    #[serde(default = "default_threads")]
    pub threads: u32,
    #[serde(default = "default_beam")]
    pub beam_size: u32,
    /// Maximum silence between worker stdout/stderr heartbeats before killing the worker.
    #[serde(default = "default_heartbeat_ms")]
    pub heartbeat_timeout_ms: u64,
    /// Absolute wall-clock timeout per chunk invocation.
    #[serde(default = "default_total_timeout_ms")]
    pub total_timeout_ms: u64,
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
fn default_beam() -> u32 {
    5
}
fn default_heartbeat_ms() -> u64 {
    45_000
}
fn default_total_timeout_ms() -> u64 {
    180_000
}

impl WhisperCppConfig {
    pub fn new(binary_path: impl Into<PathBuf>, model_path: impl Into<PathBuf>) -> Self {
        Self {
            binary_path: binary_path.into(),
            model_path: model_path.into(),
            use_gpu: true,
            threads: default_threads(),
            beam_size: default_beam(),
            heartbeat_timeout_ms: default_heartbeat_ms(),
            total_timeout_ms: default_total_timeout_ms(),
            extra_args: Vec::new(),
        }
    }
}

/// Process-isolated `whisper.cpp` ASR worker with heartbeat watchdog and OOM auto-fallback.
#[derive(Debug, Clone)]
pub struct WhisperCppEngine {
    config: WhisperCppConfig,
}

impl WhisperCppEngine {
    pub fn new(config: WhisperCppConfig) -> Self {
        Self { config }
    }

    /// Builds CLI arguments for a given fallback tier and output prefix.
    pub fn build_args(
        &self,
        wav_path: &Path,
        out_prefix: &Path,
        options: &AsrOptions,
        level: OomFallbackLevel,
    ) -> Vec<String> {
        let base_threads = options.threads.unwrap_or(self.config.threads).max(1);
        let base_beam = options.beam_size.max(1);

        let (use_gpu, threads, beam) = match level {
            OomFallbackLevel::GpuDefault => (self.config.use_gpu, base_threads, base_beam),
            OomFallbackLevel::GpuReducedThreadsBeam => {
                (self.config.use_gpu, (base_threads / 2).max(1), 1)
            }
            OomFallbackLevel::CpuFallback => (false, (base_threads / 2).max(2), 1),
        };

        let mut args = vec![
            "-m".to_string(),
            self.config.model_path.to_string_lossy().to_string(),
            "-f".to_string(),
            wav_path.to_string_lossy().to_string(),
            "-of".to_string(),
            out_prefix.to_string_lossy().to_string(),
            "-ojf".to_string(), // full JSON output with token probabilities & timestamps
            "-t".to_string(),
            threads.to_string(),
            "-bs".to_string(),
            beam.to_string(),
            "-tp".to_string(),
            format!("{:.2}", options.temperature),
        ];

        if !use_gpu {
            args.push("-ng".to_string());
        }

        if let Some(lang) = &options.language {
            if !lang.is_empty() && lang != "auto" {
                args.push("-l".to_string());
                args.push(lang.clone());
            }
        } else {
            args.push("-l".to_string());
            args.push("auto".to_string());
        }

        if let Some(prompt) = &options.initial_prompt {
            if !prompt.trim().is_empty() {
                args.push("--prompt".to_string());
                args.push(prompt.clone());
            }
        }

        args.extend(self.config.extra_args.clone());
        args
    }

    async fn run_once(
        &self,
        wav_path: &Path,
        out_prefix: &Path,
        options: &AsrOptions,
        level: OomFallbackLevel,
    ) -> Result<String, AsrError> {
        let args = self.build_args(wav_path, out_prefix, options, level);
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

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (hb_tx, mut hb_rx) = tokio::sync::mpsc::unbounded_channel::<()>();

        let stderr_task = tokio::spawn(async move {
            let mut collected = String::new();
            if let Some(stream) = stderr {
                let mut reader = BufReader::new(stream);
                let mut line_buf = Vec::with_capacity(256);
                loop {
                    line_buf.clear();
                    match reader.read_until(b'\n', &mut line_buf).await {
                        Ok(0) => break,
                        Ok(_) => {
                            let _ = hb_tx.send(());
                            if collected.len() < 16_384 {
                                let line = String::from_utf8_lossy(&line_buf);
                                collected.push_str(&line);
                                if !line.ends_with('\n') {
                                    collected.push('\n');
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
            collected
        });

        let stdout_task = tokio::spawn(async move {
            let mut collected = String::new();
            if let Some(stream) = stdout {
                let mut reader = BufReader::new(stream);
                let mut line_buf = Vec::with_capacity(256);
                loop {
                    line_buf.clear();
                    match reader.read_until(b'\n', &mut line_buf).await {
                        Ok(0) => break,
                        Ok(_) => {
                            if collected.len() < 16_384 {
                                let line = String::from_utf8_lossy(&line_buf);
                                collected.push_str(&line);
                                if !line.ends_with('\n') {
                                    collected.push('\n');
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
            collected
        });

        let total_timeout_ms = options
            .timeout_ms
            .min(self.config.total_timeout_ms)
            .max(1_000);
        let heartbeat_timeout_ms = self.config.heartbeat_timeout_ms.max(1_000);
        let deadline = tokio::time::Instant::now() + Duration::from_millis(total_timeout_ms);
        let mut last_beat = tokio::time::Instant::now();

        let status = loop {
            let hb_deadline = last_beat + Duration::from_millis(heartbeat_timeout_ms);
            let next_timeout = hb_deadline.min(deadline);

            tokio::select! {
                res = child.wait() => {
                    break res?;
                }
                maybe_beat = hb_rx.recv() => {
                    if maybe_beat.is_some() {
                        last_beat = tokio::time::Instant::now();
                    } else {
                        // stderr closed; wait for exit up to total deadline.
                        match tokio::time::timeout_at(deadline, child.wait()).await {
                            Ok(res) => break res?,
                            Err(_) => {
                                let _ = child.kill().await;
                                return Err(AsrError::Timeout {
                                    kind: "total",
                                    timeout_ms: total_timeout_ms,
                                });
                            }
                        }
                    }
                }
                _ = tokio::time::sleep_until(next_timeout) => {
                    let _ = child.kill().await;
                    let now = tokio::time::Instant::now();
                    if now >= deadline {
                        return Err(AsrError::Timeout {
                            kind: "total",
                            timeout_ms: total_timeout_ms,
                        });
                    } else {
                        return Err(AsrError::Timeout {
                            kind: "heartbeat",
                            timeout_ms: heartbeat_timeout_ms,
                        });
                    }
                }
            }
        };

        let stderr_text = stderr_task.await.unwrap_or_default();
        let _stdout_text = stdout_task.await.unwrap_or_default();

        if !status.success() {
            if is_oom_error(&stderr_text, status.code()) {
                return Err(AsrError::OutOfMemory(stderr_text));
            }
            return Err(AsrError::ProcessFailed {
                code: status.code(),
                stderr: stderr_text,
            });
        }

        let json_path = PathBuf::from(format!("{}.json", out_prefix.display()));
        let raw_bytes = tokio::fs::read(&json_path).await.map_err(|e| {
            AsrError::InvalidOutput(format!(
                "whisper.cpp succeeded but failed to read JSON at '{}': {e}",
                json_path.display()
            ))
        })?;
        Ok(decode_whisper_json_bytes(&raw_bytes))
    }
}

#[async_trait]
impl AsrEngine for WhisperCppEngine {
    fn name(&self) -> &str {
        "whisper-cpp"
    }

    async fn transcribe(
        &self,
        audio: &AudioInput,
        options: &AsrOptions,
    ) -> Result<AsrResult, AsrError> {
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

        let started = Instant::now();
        let temp_guard = ScopedTempDir::new("subforge-whisper")?;
        let wav_path = temp_guard.path.join("chunk.wav");
        let out_prefix = temp_guard.path.join("out");

        let wav_bytes = encode_wav_pcm16(&audio.samples, audio.sample_rate);
        tokio::fs::write(&wav_path, wav_bytes).await?;

        let mut level = if self.config.use_gpu {
            OomFallbackLevel::GpuDefault
        } else {
            OomFallbackLevel::CpuFallback
        };

        let json_str = loop {
            match self.run_once(&wav_path, &out_prefix, options, level).await {
                Ok(json) => break json,
                Err(AsrError::OutOfMemory(msg)) => {
                    if let Some(next_level) = level.next() {
                        tracing::warn!(
                            from = ?level,
                            to = ?next_level,
                            "whisper.cpp OOM detected; stepping down fallback chain"
                        );
                        level = next_level;
                        continue;
                    }
                    return Err(AsrError::OutOfMemory(msg));
                }
                Err(e) => return Err(e),
            }
        };

        let mut result = parse_whisper_cpp_json(&json_str, audio.offset_ms)?;
        result.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(result)
    }
}

/// Detects GPU/CPU out-of-memory signatures from whisper.cpp stderr output.
pub fn is_oom_error(stderr: &str, exit_code: Option<i32>) -> bool {
    let lower = stderr.to_ascii_lowercase();
    let oom_markers = [
        "out of memory",
        "cuda_error_out_of_memory",
        "vk_error_out_of_device_memory",
        "failed to allocate",
        "std::bad_alloc",
        "bad_alloc",
        "not enough memory",
        "ggml_backend_cuda_buffer_type_alloc_buffer",
    ];
    if oom_markers.iter().any(|m| lower.contains(m)) {
        return true;
    }
    // Exit code 137 (SIGKILL OOM killer on Linux) or Windows STATUS_NO_MEMORY (0xC0000017)
    matches!(exit_code, Some(137) | Some(-1073741801))
}

/// Decodes raw `whisper.cpp` JSON bytes safely, stripping an optional UTF-8 BOM and
/// falling back to lossy UTF-8 decoding when individual BPE token entries contain
/// incomplete multi-byte UTF-8 fragments (common on Japanese/Chinese/Korean audio).
pub fn decode_whisper_json_bytes(raw: &[u8]) -> String {
    let stripped = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    match std::str::from_utf8(stripped) {
        Ok(valid) => valid.to_string(),
        Err(_) => String::from_utf8_lossy(stripped).into_owned(),
    }
}

/// Escapes any unescaped ASCII control characters (`0x00..=0x1F`) inside JSON string literals
/// while leaving structural JSON whitespace outside strings untouched.
pub fn sanitize_whisper_json(input: &str) -> String {
    let trimmed = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let mut out = String::with_capacity(trimmed.len());
    let mut in_string = false;
    let mut escaped = false;

    for ch in trimmed.chars() {
        if !in_string {
            if ch == '"' {
                in_string = true;
            }
            out.push(ch);
            continue;
        }

        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }

        match ch {
            '\\' => {
                out.push('\\');
                escaped = true;
            }
            '"' => {
                out.push('"');
                in_string = false;
            }
            '\u{0000}'..='\u{001F}' => match ch {
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{0008}' => out.push_str("\\b"),
                '\u{000C}' => out.push_str("\\f"),
                other => {
                    use std::fmt::Write;
                    let _ = write!(out, "\\u{:04x}", other as u32);
                }
            },
            _ => out.push(ch),
        }
    }

    out
}

/// Parses raw `whisper.cpp` `-oj` / `-ojf` JSON bytes (tolerating BOM, invalid split UTF-8
/// BPE token bytes, and raw ASCII control chars inside string literals).
pub fn parse_whisper_cpp_json_bytes(raw: &[u8], offset_ms: u64) -> Result<AsrResult, AsrError> {
    let decoded = decode_whisper_json_bytes(raw);
    parse_whisper_cpp_json(&decoded, offset_ms)
}

/// Parses `whisper.cpp` `-oj` / `-ojf` JSON output into a normalized `AsrResult`.
pub fn parse_whisper_cpp_json(json_str: &str, offset_ms: u64) -> Result<AsrResult, AsrError> {
    let sanitized = sanitize_whisper_json(json_str);
    let root: Value = serde_json::from_str(&sanitized)
        .map_err(|e| AsrError::InvalidOutput(format!("failed to parse whisper.cpp JSON: {e}")))?;

    let language = root
        .pointer("/result/language")
        .and_then(Value::as_str)
        .unwrap_or("en")
        .to_string();

    let items = root
        .get("transcription")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AsrError::InvalidOutput("missing 'transcription' array in whisper.cpp JSON".into())
        })?;

    let mut segments = Vec::with_capacity(items.len());
    for item in items {
        let text: String = item
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .filter(|&c| c != '\u{FFFD}' && (!c.is_control() || c.is_whitespace()))
            .collect::<String>()
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }

        let start_ms = item
            .pointer("/offsets/from")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            + offset_ms;
        let end_ms = item
            .pointer("/offsets/to")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            + offset_ms;

        let mut words = Vec::new();
        let mut prob_sum = 0.0f32;
        let mut prob_count = 0u32;

        if let Some(tokens) = item.get("tokens").and_then(Value::as_array) {
            for tok in tokens {
                let tok_text = tok.get("text").and_then(Value::as_str).unwrap_or("");
                let trimmed_raw = tok_text.trim();
                // Skip special control tokens like [_BEG_], [_TT_123], etc.
                if trimmed_raw.is_empty()
                    || (trimmed_raw.starts_with('[') && trimmed_raw.ends_with(']'))
                {
                    continue;
                }
                let p = tok.get("p").and_then(Value::as_f64).unwrap_or(0.9) as f32;
                let clamped_p = p.clamp(1e-6, 1.0);
                prob_sum += clamped_p.ln();
                prob_count += 1;

                // Strip U+FFFD replacement chars (partial multi-byte BPE byte fragments) and
                // stray control characters so corrupted fragments never pollute word timings.
                let cleaned_word: String = trimmed_raw
                    .chars()
                    .filter(|&c| c != '\u{FFFD}' && !c.is_control())
                    .collect();
                let cleaned_word = cleaned_word.trim();
                if cleaned_word.is_empty() {
                    continue;
                }

                let w_start = tok
                    .pointer("/offsets/from")
                    .and_then(Value::as_u64)
                    .map(|v| v + offset_ms)
                    .unwrap_or(start_ms);
                let w_end = tok
                    .pointer("/offsets/to")
                    .and_then(Value::as_u64)
                    .map(|v| v + offset_ms)
                    .unwrap_or(end_ms);

                // Merge sub-word BPE fragments that do not start with leading whitespace.
                if !tok_text.starts_with(' ') && !words.is_empty() {
                    if let Some(last) = words.last_mut() {
                        let last: &mut AsrWord = last;
                        last.word.push_str(cleaned_word);
                        last.end_ms = last.end_ms.max(w_end);
                        last.probability = (last.probability + clamped_p) * 0.5;
                        continue;
                    }
                }
                words.push(AsrWord {
                    word: cleaned_word.to_string(),
                    start_ms: w_start,
                    end_ms: w_end.max(w_start),
                    probability: clamped_p,
                });
            }
        }

        let avg_logprob = if prob_count > 0 {
            prob_sum / prob_count as f32
        } else {
            -0.25
        };
        let no_speech_prob = item
            .get("no_speech_prob")
            .and_then(Value::as_f64)
            .unwrap_or(0.05) as f32;
        let compression_ratio = compute_compression_ratio(&text);

        segments.push(RawAsrSegment {
            start_ms,
            end_ms: end_ms.max(start_ms),
            text,
            words,
            avg_logprob,
            no_speech_prob,
            compression_ratio,
            speaker: None,
        });
    }

    Ok(AsrResult {
        language,
        language_probability: None,
        segments,
        engine_name: "whisper-cpp".to_string(),
        elapsed_ms: 0,
    })
}

pub(crate) struct ScopedTempDir {
    pub path: PathBuf,
}

impl ScopedTempDir {
    pub fn new(prefix: &str) -> Result<Self, AsrError> {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("{prefix}-{pid}-{seq}"));
        std::fs::create_dir_all(&dir)?;
        Ok(Self { path: dir })
    }
}

impl Drop for ScopedTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
