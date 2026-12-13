use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::error::{CoreError, CoreResult};
use crate::events::{EngineEvent, EventBus};

const MAX_SCAN_DEPTH: usize = 4;
const SKIP_DIR_NAMES: &[&str] = &[
    "temp",
    "tmp",
    "blobs",
    ".locks",
    "xet",
    "node_modules",
    ".git",
    "__pycache__",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelCategory {
    Asr,
    Translate,
    Vad,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelMirror {
    pub name: String,
    pub url: String,
}

fn default_model_source() -> String {
    "catalog".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub category: ModelCategory,
    pub engine: String,
    pub filename: String,
    pub size_mb: u64,
    pub vram_mb: u64,
    pub speed_hint: String,
    pub languages: String,
    pub description: String,
    pub recommended: bool,
    pub sha256: Option<String>,
    pub mirrors: Vec<ModelMirror>,
    pub installed: bool,
    pub local_path: Option<String>,
    pub disk_size_bytes: Option<u64>,
    #[serde(default = "default_model_source")]
    pub source: String,
}

/// Validation result for a user-configured `whisper-cli.exe` executable path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhisperCliCheck {
    pub path: String,
    pub exists: bool,
    pub is_console_cli: bool,
    pub valid: bool,
    pub message: String,
}

/// Validate that `path` points to a real console CLI executable (`IMAGE_SUBSYSTEM_WINDOWS_CUI` = 3)
/// rather than a Windows GUI desktop application (`IMAGE_SUBSYSTEM_WINDOWS_GUI` = 2) that would hang when spawned.
pub fn validate_whisper_cli(path: &str) -> WhisperCliCheck {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return WhisperCliCheck {
            path: String::new(),
            exists: false,
            is_console_cli: false,
            valid: false,
            message: "No whisper-cli path configured. Point to whisper-cli.exe from an official whisper.cpp release (Vulkan or CUDA build).".to_string(),
        };
    }

    let p = Path::new(trimmed);
    if !p.exists() || !p.is_file() {
        return WhisperCliCheck {
            path: trimmed.to_string(),
            exists: false,
            is_console_cli: false,
            valid: false,
            message: format!(
                "Executable not found at '{}'. Download official whisper.cpp release (Vulkan build for AMD/Intel/NVIDIA GPUs) and select whisper-cli.exe.",
                trimmed
            ),
        };
    }

    match inspect_pe_subsystem(p) {
        Ok(Some(3)) => WhisperCliCheck {
            path: trimmed.to_string(),
            exists: true,
            is_console_cli: true,
            valid: true,
            message: "Valid whisper.cpp console CLI executable (Windows CUI subsystem).".to_string(),
        },
        Ok(Some(2)) => WhisperCliCheck {
            path: trimmed.to_string(),
            exists: true,
            is_console_cli: false,
            valid: false,
            message: format!(
                "'{}' is a Windows GUI desktop application (PE Subsystem: WINDOWS_GUI), NOT the command-line whisper-cli.exe. Spawning it would hang waiting for GUI interaction. Please download official whisper.cpp Vulkan/CUDA release and select whisper-cli.exe.",
                trimmed
            ),
        },
        Ok(Some(other)) => WhisperCliCheck {
            path: trimmed.to_string(),
            exists: true,
            is_console_cli: false,
            valid: false,
            message: format!(
                "'{}' has unsupported PE subsystem code ({other}); expected Windows Console CUI (3) whisper-cli.exe.",
                trimmed
            ),
        },
        Ok(None) => {
            #[cfg(target_os = "windows")]
            {
                WhisperCliCheck {
                    path: trimmed.to_string(),
                    exists: true,
                    is_console_cli: false,
                    valid: false,
                    message: format!(
                        "'{}' is not a valid Windows PE executable. Please select whisper-cli.exe from an official whisper.cpp release.",
                        trimmed
                    ),
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                WhisperCliCheck {
                    path: trimmed.to_string(),
                    exists: true,
                    is_console_cli: true,
                    valid: true,
                    message: "Found executable binary.".to_string(),
                }
            }
        }
        Err(err) => WhisperCliCheck {
            path: trimmed.to_string(),
            exists: true,
            is_console_cli: false,
            valid: false,
            message: format!("Unable to inspect executable header for '{}': {}", trimmed, err),
        },
    }
}

/// Inspects a Windows PE file header and returns its OptionalHeader `Subsystem` u16:
/// - `2` = `IMAGE_SUBSYSTEM_WINDOWS_GUI`
/// - `3` = `IMAGE_SUBSYSTEM_WINDOWS_CUI`
/// Returns `Ok(None)` if the file is not a PE image.
pub fn inspect_pe_subsystem(path: &Path) -> std::io::Result<Option<u16>> {
    let mut file = std::fs::File::open(path)?;
    let mut dos_header = [0u8; 64];
    if file.read_exact(&mut dos_header).is_err() {
        return Ok(None);
    }
    if &dos_header[0..2] != b"MZ" {
        return Ok(None);
    }
    let e_lfanew = u32::from_le_bytes([
        dos_header[60],
        dos_header[61],
        dos_header[62],
        dos_header[63],
    ]) as u64;

    if file.seek(SeekFrom::Start(e_lfanew)).is_err() {
        return Ok(None);
    }
    // PE signature (4) + COFF FileHeader (20) + OptionalHeader up through Subsystem (offset 68 + 2 = 70) = 94 bytes
    let mut pe_buf = [0u8; 94];
    if file.read_exact(&mut pe_buf).is_err() {
        return Ok(None);
    }
    if &pe_buf[0..4] != b"PE\0\0" {
        return Ok(None);
    }
    let opt = &pe_buf[24..];
    let magic = u16::from_le_bytes([opt[0], opt[1]]);
    if magic != 0x010b && magic != 0x020b {
        return Ok(None);
    }
    let subsystem = u16::from_le_bytes([opt[68], opt[69]]);
    Ok(Some(subsystem))
}

/// Manages local model catalog, recursive external model directory discovery,
/// Ollama local/live model discovery, disk presence checks, SHA-256 verification,
/// and multi-mirror resumable HTTP downloads (HuggingFace / hf-mirror / ModelScope).
#[derive(Clone)]
pub struct ModelManager {
    models_dir: PathBuf,
    event_bus: EventBus,
    http: reqwest::Client,
}

impl ModelManager {
    pub fn new<P: AsRef<Path>>(models_dir: P, event_bus: EventBus) -> Self {
        let http = reqwest::Client::builder()
            .user_agent("SubForge/0.1.0")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            models_dir: models_dir.as_ref().to_path_buf(),
            event_bus,
            http,
        }
    }

    pub fn models_dir(&self) -> &Path {
        &self.models_dir
    }

    /// Directory where managed `whisper.cpp` CLI binaries & sibling DLLs are installed
    /// (`<data_dir>/bin/whisper-cpp`).
    pub fn whisper_cli_install_dir(&self) -> PathBuf {
        self.models_dir
            .parent()
            .unwrap_or(&self.models_dir)
            .join("bin")
            .join("whisper-cpp")
    }

    /// Auto-detect a valid installed `whisper-cli.exe` inside `<data_dir>/bin/whisper-cpp/`
    /// or `<data_dir>/bin/`.
    pub fn auto_detect_whisper_cli(&self) -> Option<PathBuf> {
        let install_dir = self.whisper_cli_install_dir();
        let bin_dir = self
            .models_dir
            .parent()
            .unwrap_or(&self.models_dir)
            .join("bin");
        let candidates = [
            install_dir.join("whisper-cli.exe"),
            install_dir.join("whisper-cli"),
            install_dir.join("main.exe"),
            bin_dir.join("whisper-cli.exe"),
            bin_dir.join("whisper-cli"),
        ];
        for cand in candidates {
            if cand.is_file() {
                if validate_whisper_cli(&cand.to_string_lossy()).valid {
                    return Some(cand);
                }
            }
        }
        None
    }

    /// Download and install an official `whisper.cpp` Windows x64 CLI release into
    /// `<data_dir>/bin/whisper-cpp/`, extracting `whisper-cli.exe` and all sibling `.dll` files,
    /// emitting `EngineEvent::ModelDownloadProgress` (`model_id: "runtime:whisper-cli"`),
    /// and verifying the PE CUI subsystem before returning.
    pub async fn install_whisper_cli(
        &self,
        preferred_backend: Option<&str>,
    ) -> CoreResult<WhisperCliCheck> {
        let install_dir = self.whisper_cli_install_dir();
        let mirrors = self
            .resolve_whisper_cpp_mirrors(preferred_backend)
            .await;
        self.install_whisper_cli_from_mirrors(&mirrors, &install_dir)
            .await
    }

    /// Internal/testable installer that downloads a whisper.cpp zip from `mirrors`,
    /// extracts `whisper-cli.exe` + `.dll`s into `install_dir`, and validates PE CUI subsystem.
    pub async fn install_whisper_cli_from_mirrors(
        &self,
        mirrors: &[ModelMirror],
        install_dir: &Path,
    ) -> CoreResult<WhisperCliCheck> {
        std::fs::create_dir_all(install_dir)?;
        let zip_path = install_dir.join("whisper-cpp.zip.part");

        let mut last_err: Option<CoreError> = None;
        for mirror in mirrors {
            match self
                .download_zip_from_mirror("runtime:whisper-cli", mirror, &zip_path)
                .await
            {
                Ok(downloaded_bytes) => {
                    self.event_bus.publish(EngineEvent::ModelDownloadProgress {
                        model_id: "runtime:whisper-cli".to_string(),
                        mirror: mirror.name.clone(),
                        downloaded_bytes,
                        total_bytes: Some(downloaded_bytes),
                        speed_bytes_per_sec: 0,
                        status: "extracting".to_string(),
                    });

                    let extracted_exe = extract_whisper_cli_zip(&zip_path, install_dir)?;
                    let _ = std::fs::remove_file(&zip_path);
                    let check = validate_whisper_cli(&extracted_exe.to_string_lossy());
                    if !check.valid {
                        return Err(CoreError::ModelDownload(check.message));
                    }

                    self.event_bus.publish(EngineEvent::ModelDownloadProgress {
                        model_id: "runtime:whisper-cli".to_string(),
                        mirror: mirror.name.clone(),
                        downloaded_bytes,
                        total_bytes: Some(downloaded_bytes),
                        speed_bytes_per_sec: 0,
                        status: "completed".to_string(),
                    });
                    return Ok(check);
                }
                Err(err) => {
                    tracing::warn!(
                        mirror = %mirror.name,
                        error = %err,
                        "whisper.cpp CLI mirror download failed; trying next mirror"
                    );
                    last_err = Some(err);
                }
            }
        }

        let err = last_err.unwrap_or_else(|| {
            CoreError::ModelDownload("No whisper.cpp download mirrors succeeded.".to_string())
        });
        self.event_bus.publish(EngineEvent::ModelDownloadProgress {
            model_id: "runtime:whisper-cli".to_string(),
            mirror: "none".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            speed_bytes_per_sec: 0,
            status: "failed".to_string(),
        });
        Err(err)
    }

    async fn resolve_whisper_cpp_mirrors(&self, preferred_backend: Option<&str>) -> Vec<ModelMirror> {
        let backend = preferred_backend
            .unwrap_or("auto")
            .trim()
            .to_ascii_lowercase();

        let mut base_urls: Vec<String> = Vec::new();
        if let Ok(resp) = self
            .http
            .get("https://api.github.com/repos/ggml-org/whisper.cpp/releases?per_page=10")
            .timeout(Duration::from_secs(8))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(releases) = resp.json::<Vec<serde_json::Value>>().await {
                    if let Some(urls) = select_whisper_release_assets(&releases, &backend) {
                        base_urls.extend(urls);
                    }
                }
            }
        }

        // Known-good fallback URLs from ggml-org/whisper.cpp b5907 in case GitHub API is rate-limited.
        let fallbacks: &[&str] = if backend == "cuda" {
            &[
                "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-win-cuda-12.4.0-x64.zip",
                "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-blas-bin-x64.zip",
                "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip",
            ]
        } else {
            &[
                "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-blas-bin-x64.zip",
                "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip",
            ]
        };
        for fb in fallbacks {
            if !base_urls.iter().any(|u| u == fb) {
                base_urls.push((*fb).to_string());
            }
        }

        // Expand each release asset across direct GitHub + China-friendly GitHub proxy mirrors.
        let mut mirrors = Vec::new();
        for url in base_urls {
            mirrors.push(ModelMirror {
                name: "ghfast.top".to_string(),
                url: format!("https://ghfast.top/{url}"),
            });
            mirrors.push(ModelMirror {
                name: "gh-proxy".to_string(),
                url: format!("https://gh-proxy.com/{url}"),
            });
            mirrors.push(ModelMirror {
                name: "GitHub".to_string(),
                url,
            });
        }
        mirrors
    }

    async fn download_zip_from_mirror(
        &self,
        model_id: &str,
        mirror: &ModelMirror,
        zip_path: &Path,
    ) -> CoreResult<u64> {
        let resp = self
            .http
            .get(&mirror.url)
            .timeout(Duration::from_secs(180))
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            return Err(CoreError::ModelDownload(format!(
                "HTTP {} from mirror {}",
                status, mirror.name
            )));
        }

        let total_bytes = resp.content_length();
        let mut file = tokio::fs::File::create(zip_path).await?;
        let started = Instant::now();
        let mut downloaded = 0u64;
        let mut last_emit = Instant::now();
        let mut stream = resp.bytes_stream();

        self.event_bus.publish(EngineEvent::ModelDownloadProgress {
            model_id: model_id.to_string(),
            mirror: mirror.name.clone(),
            downloaded_bytes: 0,
            total_bytes,
            speed_bytes_per_sec: 0,
            status: "downloading".to_string(),
        });

        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            file.write_all(&bytes).await?;
            downloaded += bytes.len() as u64;
            if last_emit.elapsed().as_millis() >= 200 {
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                let speed = (downloaded as f64 / elapsed) as u64;
                self.event_bus.publish(EngineEvent::ModelDownloadProgress {
                    model_id: model_id.to_string(),
                    mirror: mirror.name.clone(),
                    downloaded_bytes: downloaded,
                    total_bytes,
                    speed_bytes_per_sec: speed,
                    status: "downloading".to_string(),
                });
                last_emit = Instant::now();
            }
        }
        file.flush().await?;
        Ok(downloaded)
    }

    /// Return the recommended catalog enriched with local installation status inside `models_dir`.
    pub fn list_models(&self) -> Vec<ModelInfo> {
        self.list_models_with_discovery(&[], "")
    }

    /// Return the full catalog plus any local models discovered recursively in `models_dir` and
    /// `extra_dirs` (max depth 4) as well as Ollama models (via live `/api/tags` + local manifests).
    pub fn list_models_with_discovery(
        &self,
        extra_dirs: &[String],
        ollama_base_url: &str,
    ) -> Vec<ModelInfo> {
        let mut catalog = default_model_catalog();
        let mut discovered_files: Vec<(PathBuf, u64)> = Vec::new();

        // Collect unique search roots (app models_dir first, then user extra_dirs).
        let mut roots: Vec<PathBuf> = Vec::new();
        let mut seen_roots: HashSet<String> = HashSet::new();
        let mut push_root = |p: PathBuf| {
            let norm = p.to_string_lossy().to_ascii_lowercase();
            if !norm.is_empty() && seen_roots.insert(norm) && p.is_dir() {
                roots.push(p);
            }
        };
        push_root(self.models_dir.clone());
        for dir in extra_dirs {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                push_root(PathBuf::from(trimmed));
            }
        }

        for root in &roots {
            scan_dir_recursive(root, 0, &mut discovered_files);
        }

        let mut extra_models: Vec<ModelInfo> = Vec::new();
        let mut seen_extra_ids: HashSet<String> = HashSet::new();

        for (path, size_bytes) in &discovered_files {
            if *size_bytes == 0 {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let lower = file_name.to_ascii_lowercase();
            if lower.ends_with(".part") || lower.ends_with(".tmp") {
                continue;
            }

            // 1. Try flexible catalog matching first.
            if let Some(matched_id) = match_catalog_model_id(&lower) {
                if let Some(entry) = catalog.iter_mut().find(|m| m.id == matched_id) {
                    if !entry.installed {
                        entry.installed = true;
                        entry.local_path = Some(path.to_string_lossy().to_string());
                        entry.disk_size_bytes = Some(*size_bytes);
                        entry.size_mb = (*size_bytes / (1024 * 1024)).max(1);
                    }
                    continue;
                }
            }

            // 2. Emit additional discovered local models (.bin whisper, .gguf, .onnx).
            if let Some(extra) = build_discovered_local_model(path, file_name, &lower, *size_bytes) {
                if seen_extra_ids.insert(extra.id.to_ascii_lowercase()) {
                    extra_models.push(extra);
                }
            }
        }

        // 3. Discover Ollama models (live HTTP /api/tags + local manifest directories).
        let ollama_models = discover_ollama_models(extra_dirs, ollama_base_url);

        catalog.extend(extra_models);
        catalog.extend(ollama_models);
        catalog
    }

    pub fn get_model(&self, model_id: &str) -> Option<ModelInfo> {
        self.list_models().into_iter().find(|m| m.id == model_id)
    }

    pub fn get_model_with_discovery(
        &self,
        model_id: &str,
        extra_dirs: &[String],
        ollama_base_url: &str,
    ) -> Option<ModelInfo> {
        self.list_models_with_discovery(extra_dirs, ollama_base_url)
            .into_iter()
            .find(|m| m.id.eq_ignore_ascii_case(model_id))
    }

    pub fn model_path(&self, model_id: &str) -> Option<PathBuf> {
        self.get_model(model_id)
            .map(|m| self.models_dir.join(m.filename))
    }

    pub fn delete_model(&self, model_id: &str) -> CoreResult<bool> {
        let model = self
            .get_model(model_id)
            .ok_or_else(|| CoreError::NotFound(format!("Model '{}'", model_id)))?;
        let path = self.models_dir.join(&model.filename);
        let part_path = self.models_dir.join(format!("{}.part", model.filename));
        let mut deleted = false;
        if path.exists() {
            std::fs::remove_file(&path)?;
            deleted = true;
        }
        if part_path.exists() {
            let _ = std::fs::remove_file(&part_path);
        }
        Ok(deleted)
    }

    /// Download a model with HTTP Range resume support and automatic mirror failover.
    pub async fn download_model(
        &self,
        model_id: &str,
        preferred_mirror: Option<&str>,
    ) -> CoreResult<PathBuf> {
        let model = self
            .get_model(model_id)
            .ok_or_else(|| CoreError::NotFound(format!("Model '{}'", model_id)))?;
        std::fs::create_dir_all(&self.models_dir)?;

        let final_path = self.models_dir.join(&model.filename);
        let part_path = self.models_dir.join(format!("{}.part", model.filename));

        if final_path.exists() {
            if let Some(expected) = &model.sha256 {
                let actual = compute_file_sha256(&final_path).await?;
                if actual.eq_ignore_ascii_case(expected) {
                    return Ok(final_path);
                }
            } else if std::fs::metadata(&final_path)?.len() > 0 {
                return Ok(final_path);
            }
        }

        let mut mirrors = model.mirrors.clone();
        if let Some(pref) = preferred_mirror {
            mirrors.sort_by_key(|m| if m.name.eq_ignore_ascii_case(pref) { 0 } else { 1 });
        }

        let mut last_err: Option<CoreError> = None;
        for mirror in mirrors {
            match self
                .download_from_mirror(&model, &mirror, &part_path, &final_path)
                .await
            {
                Ok(path) => return Ok(path),
                Err(err) => {
                    tracing::warn!(
                        model_id = %model.id,
                        mirror = %mirror.name,
                        error = %err,
                        "Mirror download failed; trying next mirror"
                    );
                    last_err = Some(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            CoreError::ModelDownload(format!("No mirrors available for model '{}'", model_id))
        }))
    }

    async fn download_from_mirror(
        &self,
        model: &ModelInfo,
        mirror: &ModelMirror,
        part_path: &Path,
        final_path: &Path,
    ) -> CoreResult<PathBuf> {
        let mut existing_len: u64 = if part_path.exists() {
            tokio::fs::metadata(part_path).await?.len()
        } else {
            0
        };

        let mut req = self.http.get(&mirror.url);
        if existing_len > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={}-", existing_len));
        }

        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(CoreError::ModelDownload(format!(
                "HTTP {} from mirror {}",
                status, mirror.name
            )));
        }

        let append = status == reqwest::StatusCode::PARTIAL_CONTENT && existing_len > 0;
        if !append {
            existing_len = 0;
        }

        let total_bytes = resp.content_length().map(|len| len + existing_len);
        let mut file = if append {
            tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(part_path)
                .await?
        } else {
            tokio::fs::File::create(part_path).await?
        };

        let started = Instant::now();
        let mut downloaded = existing_len;
        let mut session_bytes = 0u64;
        let mut last_emit = Instant::now();
        let mut stream = resp.bytes_stream();

        self.event_bus.publish(EngineEvent::ModelDownloadProgress {
            model_id: model.id.clone(),
            mirror: mirror.name.clone(),
            downloaded_bytes: downloaded,
            total_bytes,
            speed_bytes_per_sec: 0,
            status: "downloading".to_string(),
        });

        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            file.write_all(&bytes).await?;
            downloaded += bytes.len() as u64;
            session_bytes += bytes.len() as u64;

            if last_emit.elapsed().as_millis() >= 250 {
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                let speed = (session_bytes as f64 / elapsed) as u64;
                self.event_bus.publish(EngineEvent::ModelDownloadProgress {
                    model_id: model.id.clone(),
                    mirror: mirror.name.clone(),
                    downloaded_bytes: downloaded,
                    total_bytes,
                    speed_bytes_per_sec: speed,
                    status: "downloading".to_string(),
                });
                last_emit = Instant::now();
            }
        }
        file.flush().await?;
        drop(file);

        if let Some(expected) = &model.sha256 {
            let actual = compute_file_sha256(part_path).await?;
            if !actual.eq_ignore_ascii_case(expected) {
                let _ = tokio::fs::remove_file(part_path).await;
                return Err(CoreError::ChecksumMismatch {
                    expected: expected.clone(),
                    actual,
                });
            }
        }

        if final_path.exists() {
            let _ = tokio::fs::remove_file(final_path).await;
        }
        tokio::fs::rename(part_path, final_path).await?;

        let elapsed = started.elapsed().as_secs_f64().max(0.001);
        self.event_bus.publish(EngineEvent::ModelDownloadProgress {
            model_id: model.id.clone(),
            mirror: mirror.name.clone(),
            downloaded_bytes: downloaded,
            total_bytes: total_bytes.or(Some(downloaded)),
            speed_bytes_per_sec: (session_bytes as f64 / elapsed) as u64,
            status: "completed".to_string(),
        });

        Ok(final_path.to_path_buf())
    }
}

fn select_whisper_release_assets(
    releases: &[serde_json::Value],
    backend: &str,
) -> Option<Vec<String>> {
    for rel in releases {
        let Some(assets) = rel.get("assets").and_then(|v| v.as_array()) else {
            continue;
        };
        if assets.is_empty() {
            continue;
        }
        let zip_assets: Vec<(String, String)> = assets
            .iter()
            .filter_map(|a| {
                let name = a.get("name")?.as_str()?.to_string();
                let url = a.get("browser_download_url")?.as_str()?.to_string();
                if name.to_ascii_lowercase().ends_with(".zip") {
                    Some((name, url))
                } else {
                    None
                }
            })
            .collect();
        if zip_assets.is_empty() {
            continue;
        }

        let find_match = |pred: &dyn Fn(&str) -> bool| -> Option<String> {
            zip_assets
                .iter()
                .find(|(name, _)| pred(&name.to_ascii_lowercase()))
                .map(|(_, url)| url.clone())
        };

        let mut picked = Vec::new();
        if backend == "cuda" {
            if let Some(u) = find_match(&|n| n.contains("cuda") && n.contains("12") && n.contains("x64")) {
                picked.push(u);
            }
            if let Some(u) = find_match(&|n| (n.contains("cuda") || n.contains("cublas")) && n.contains("x64")) {
                if !picked.contains(&u) {
                    picked.push(u);
                }
            }
        } else if backend == "vulkan" {
            if let Some(u) = find_match(&|n| n.contains("vulkan") && n.contains("x64")) {
                picked.push(u);
            }
        }

        // OpenBLAS x64 build (fast on AMD/Intel CPUs, ~21 MB) and standard x64 build (~9 MB)
        if let Some(u) = find_match(&|n| n.contains("blas") && n.contains("x64") && !n.contains("cublas")) {
            if !picked.contains(&u) {
                picked.push(u);
            }
        }
        if let Some(u) = find_match(&|n| n == "whisper-bin-x64.zip" || (n.contains("bin") && n.contains("x64") && !n.contains("cuda") && !n.contains("cublas") && !n.contains("ubuntu"))) {
            if !picked.contains(&u) {
                picked.push(u);
            }
        }

        if !picked.is_empty() {
            return Some(picked);
        }
    }
    None
}

/// Extract `whisper-cli.exe` (or `main.exe`) and all sibling `.dll` files flat into `dest_dir`.
pub fn extract_whisper_cli_zip(zip_path: &Path, dest_dir: &Path) -> CoreResult<PathBuf> {
    std::fs::create_dir_all(dest_dir)?;
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| CoreError::ModelDownload(format!("Invalid whisper.cpp zip archive: {e}")))?;

    let mut whisper_cli_path: Option<PathBuf> = None;
    let mut main_exe_path: Option<PathBuf> = None;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| CoreError::ModelDownload(format!("Failed reading zip entry: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name().map(PathBuf::from) else {
            continue;
        };
        let Some(file_name) = enclosed.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = file_name.to_ascii_lowercase();
        let should_extract = lower == "whisper-cli.exe"
            || lower == "whisper-cli"
            || lower == "main.exe"
            || lower.ends_with(".dll");
        if !should_extract {
            continue;
        }

        let target = dest_dir.join(file_name);
        let mut out = std::fs::File::create(&target)?;
        std::io::copy(&mut entry, &mut out)?;
        out.flush()?;

        if lower == "whisper-cli.exe" || lower == "whisper-cli" {
            whisper_cli_path = Some(target);
        } else if lower == "main.exe" {
            main_exe_path = Some(target);
        }
    }

    whisper_cli_path.or(main_exe_path).ok_or_else(|| {
        CoreError::ModelDownload(
            "whisper-cli.exe was not found inside the downloaded whisper.cpp archive.".to_string(),
        )
    })
}

fn scan_dir_recursive(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, u64)>) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|ent| ent.path()))
        .collect();
    items.sort();

    for path in items {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            let name_lower = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if SKIP_DIR_NAMES.iter().any(|skip| *skip == name_lower) {
                continue;
            }
            // Skip Ollama internal manifest trees during generic binary scan (handled separately)
            if name_lower == "manifests" {
                continue;
            }
            scan_dir_recursive(&path, depth + 1, out);
        } else if meta.is_file() {
            out.push((path, meta.len()));
        }
    }
}

fn match_catalog_model_id(lower_filename: &str) -> Option<&'static str> {
    if lower_filename == "ggml-large-v3-turbo.bin"
        || (lower_filename.starts_with("ggml-large-v3-turbo-") && lower_filename.ends_with(".bin"))
    {
        return Some("whisper-large-v3-turbo");
    }
    if lower_filename == "ggml-large-v3.bin"
        || (lower_filename.starts_with("ggml-large-v3-")
            && !lower_filename.contains("turbo")
            && lower_filename.ends_with(".bin"))
    {
        return Some("whisper-large-v3");
    }
    if lower_filename.contains("sense-voice") && lower_filename.ends_with(".onnx") {
        return Some("sensevoice-small");
    }
    if lower_filename == "qwen3-8b-q4_k_m.gguf" {
        return Some("qwen3-8b-q4km");
    }
    if lower_filename.starts_with("nllb-200") && lower_filename.ends_with(".bin") {
        return Some("nllb-200-distilled-600m");
    }
    if (lower_filename == "silero_vad_v5.onnx" || lower_filename == "silero_vad.onnx")
        && lower_filename.ends_with(".onnx")
    {
        return Some("silero-vad-v5");
    }
    None
}

fn build_discovered_local_model(
    path: &Path,
    file_name: &str,
    lower: &str,
    size_bytes: u64,
) -> Option<ModelInfo> {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(file_name);
    let size_mb = (size_bytes / (1024 * 1024)).max(1);

    if (lower.starts_with("ggml-") || lower.contains("whisper")) && lower.ends_with(".bin") {
        return Some(ModelInfo {
            id: format!("local:{}", stem),
            name: format!("Whisper · {}", stem),
            category: ModelCategory::Asr,
            engine: "whisper-cpp".to_string(),
            filename: file_name.to_string(),
            size_mb,
            vram_mb: (size_mb as f64 * 1.4) as u64 + 256,
            speed_hint: "Local whisper.cpp".to_string(),
            languages: "99 languages".to_string(),
            description: format!("Discovered local Whisper model ({})", path.display()),
            recommended: false,
            sha256: None,
            mirrors: Vec::new(),
            installed: true,
            local_path: Some(path.to_string_lossy().to_string()),
            disk_size_bytes: Some(size_bytes),
            source: "local_scan".to_string(),
        });
    }

    if lower.ends_with(".gguf") {
        if lower.contains("mmproj")
            || lower.contains("z-image")
            || is_embedding_model_name(lower)
        {
            return None;
        }
        return Some(ModelInfo {
            id: format!("local:{}", stem),
            name: stem.to_string(),
            category: ModelCategory::Translate,
            engine: "llama-cpp".to_string(),
            filename: file_name.to_string(),
            size_mb,
            vram_mb: size_mb + 512,
            speed_hint: "Local GGUF LLM".to_string(),
            languages: "100+ languages".to_string(),
            description: format!("Discovered local GGUF model ({})", path.display()),
            recommended: lower.contains("hy-mt"),
            sha256: None,
            mirrors: Vec::new(),
            installed: true,
            local_path: Some(path.to_string_lossy().to_string()),
            disk_size_bytes: Some(size_bytes),
            source: "local_scan".to_string(),
        });
    }

    if lower.ends_with(".onnx") {
        if lower.contains("vad") || lower.contains("silero") {
            return Some(ModelInfo {
                id: format!("local:{}", stem),
                name: format!("VAD · {}", stem),
                category: ModelCategory::Vad,
                engine: "onnx".to_string(),
                filename: file_name.to_string(),
                size_mb,
                vram_mb: 64,
                speed_hint: "CPU realtime".to_string(),
                languages: "Language-agnostic".to_string(),
                description: format!("Discovered local ONNX VAD model ({})", path.display()),
                recommended: false,
                sha256: None,
                mirrors: Vec::new(),
                installed: true,
                local_path: Some(path.to_string_lossy().to_string()),
                disk_size_bytes: Some(size_bytes),
                source: "local_scan".to_string(),
            });
        }
        if lower.contains("sense")
            || lower.contains("paraformer")
            || lower.contains("whisper")
            || lower.contains("asr")
            || lower.contains("sherpa")
        {
            return Some(ModelInfo {
                id: format!("local:{}", stem),
                name: format!("ONNX ASR · {}", stem),
                category: ModelCategory::Asr,
                engine: "sherpa-onnx".to_string(),
                filename: file_name.to_string(),
                size_mb,
                vram_mb: 512,
                speed_hint: "Local sherpa-onnx".to_string(),
                languages: "Multilingual".to_string(),
                description: format!("Discovered local ONNX ASR model ({})", path.display()),
                recommended: false,
                sha256: None,
                mirrors: Vec::new(),
                installed: true,
                local_path: Some(path.to_string_lossy().to_string()),
                disk_size_bytes: Some(size_bytes),
                source: "local_scan".to_string(),
            });
        }
    }

    None
}

fn is_embedding_model_name(lower: &str) -> bool {
    lower.contains("embed")
        || lower.contains("bge-m3")
        || lower.contains("bge-large")
        || lower.contains("bge-small")
        || lower.contains("bge-base")
        || lower.contains("rerank")
        || lower.contains("all-minilm")
        || lower.contains("e5-large")
        || lower.contains("e5-base")
}

struct DiscoveredOllama {
    display_name: String,
    size_bytes: u64,
    local_path: String,
    from_live_api: bool,
}

fn discover_ollama_models(extra_dirs: &[String], ollama_base_url: &str) -> Vec<ModelInfo> {
    let mut found: HashMap<String, DiscoveredOllama> = HashMap::new();

    // 1. Live HTTP GET {ollama_base_url}/api/tags (800ms timeout, non-blocking fallback if stopped)
    if !ollama_base_url.trim().is_empty() {
        for (raw_name, size) in fetch_ollama_tags_blocking(ollama_base_url, Duration::from_millis(800)) {
            let display = normalize_ollama_model_name(&raw_name);
            let lower = display.to_ascii_lowercase();
            if display.is_empty() || is_embedding_model_name(&lower) {
                continue;
            }
            found.insert(
                lower,
                DiscoveredOllama {
                    display_name: display,
                    size_bytes: size,
                    local_path: format!("{}/api/tags", ollama_base_url.trim_end_matches('/')),
                    from_live_api: true,
                },
            );
        }
    }

    // 2. Local Ollama manifests under extra_dirs, %OLLAMA_MODELS%, and ~/.ollama/models
    let mut manifest_roots: Vec<PathBuf> = Vec::new();
    for dir in extra_dirs {
        let trimmed = dir.trim();
        if trimmed.is_empty() {
            continue;
        }
        let base = PathBuf::from(trimmed);
        manifest_roots.push(
            base.join("ollama")
                .join("manifests")
                .join("registry.ollama.ai")
                .join("library"),
        );
        manifest_roots.push(
            base.join("manifests")
                .join("registry.ollama.ai")
                .join("library"),
        );
    }
    if let Ok(env_models) = std::env::var("OLLAMA_MODELS") {
        let trimmed = env_models.trim();
        if !trimmed.is_empty() {
            manifest_roots.push(
                PathBuf::from(trimmed)
                    .join("manifests")
                    .join("registry.ollama.ai")
                    .join("library"),
            );
        }
    }
    if let Some(home) = dirs::home_dir() {
        manifest_roots.push(
            home.join(".ollama")
                .join("models")
                .join("manifests")
                .join("registry.ollama.ai")
                .join("library"),
        );
    }

    let mut seen_manifest_roots: HashSet<String> = HashSet::new();
    for lib_root in manifest_roots {
        let key = lib_root.to_string_lossy().to_ascii_lowercase();
        if !seen_manifest_roots.insert(key) || !lib_root.is_dir() {
            continue;
        }
        let Ok(model_dirs) = std::fs::read_dir(&lib_root) else {
            continue;
        };
        for model_entry in model_dirs.flatten() {
            let model_dir = model_entry.path();
            if !model_dir.is_dir() {
                continue;
            }
            let Some(model_name) = model_dir.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(tags) = std::fs::read_dir(&model_dir) else {
                continue;
            };
            for tag_entry in tags.flatten() {
                let tag_path = tag_entry.path();
                if !tag_path.is_file() {
                    continue;
                }
                let Some(tag) = tag_path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                let display = if tag.eq_ignore_ascii_case("latest") {
                    model_name.to_string()
                } else {
                    format!("{}:{}", model_name, tag)
                };
                let lower = display.to_ascii_lowercase();
                if is_embedding_model_name(&lower) {
                    continue;
                }
                let manifest_size = parse_ollama_manifest_size(&tag_path).unwrap_or(0);
                let manifest_path_str = tag_path.to_string_lossy().to_string();

                found
                    .entry(lower)
                    .and_modify(|existing| {
                        if existing.size_bytes == 0 && manifest_size > 0 {
                            existing.size_bytes = manifest_size;
                        }
                        if existing.from_live_api {
                            existing.local_path = manifest_path_str.clone();
                        }
                    })
                    .or_insert(DiscoveredOllama {
                        display_name: display,
                        size_bytes: manifest_size,
                        local_path: manifest_path_str,
                        from_live_api: false,
                    });
            }
        }
    }

    let mut out: Vec<ModelInfo> = found
        .into_values()
        .map(|item| {
            let is_recommended = item.display_name.to_ascii_lowercase().contains("hy-mt");
            let size_mb = if item.size_bytes > 0 {
                (item.size_bytes / (1024 * 1024)).max(1)
            } else {
                0
            };
            let desc = if is_recommended {
                format!(
                    "Local Ollama translation model '{}' (specialized for subtitle translation).",
                    item.display_name
                )
            } else {
                format!(
                    "Discovered local Ollama model '{}' available via OpenAI-compatible API.",
                    item.display_name
                )
            };
            ModelInfo {
                id: format!("ollama:{}", item.display_name),
                name: format!("Ollama · {}", item.display_name),
                category: ModelCategory::Translate,
                engine: "ollama".to_string(),
                filename: item.display_name.clone(),
                size_mb,
                vram_mb: size_mb,
                speed_hint: if item.from_live_api {
                    "Ollama (Online)".to_string()
                } else {
                    "Ollama (Local manifest)".to_string()
                },
                languages: "100+ languages".to_string(),
                description: desc,
                recommended: is_recommended,
                sha256: None,
                mirrors: Vec::new(),
                installed: true,
                local_path: Some(item.local_path),
                disk_size_bytes: if item.size_bytes > 0 {
                    Some(item.size_bytes)
                } else {
                    None
                },
                source: "ollama".to_string(),
            }
        })
        .collect();

    // Sort recommended (Hy-MT*) first, then alphabetically.
    out.sort_by(|a, b| {
        b.recommended
            .cmp(&a.recommended)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    out
}

fn normalize_ollama_model_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(stripped) = trimmed.strip_suffix(":latest") {
        stripped.to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_ollama_manifest_size(path: &Path) -> Option<u64> {
    let raw = std::fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let mut total = 0u64;
    if let Some(layers) = val.get("layers").and_then(|v| v.as_array()) {
        for layer in layers {
            if let Some(sz) = layer.get("size").and_then(|v| v.as_u64()) {
                total = total.saturating_add(sz);
            }
        }
    }
    if total == 0 {
        if let Some(sz) = val.pointer("/config/size").and_then(|v| v.as_u64()) {
            total = sz;
        }
    }
    Some(total)
}

/// Fast, runtime-agnostic HTTP/1.1 GET `{base_url}/api/tags` with strict timeout
/// so it works inside both synchronous functions and Tokio async contexts.
fn fetch_ollama_tags_blocking(base_url: &str, timeout: Duration) -> Vec<(String, u64)> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let (host_port, base_path) = match without_scheme.find('/') {
        Some(idx) => (&without_scheme[..idx], &without_scheme[idx..]),
        None => (without_scheme, ""),
    };
    let host_port_with_default = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:11434")
    };
    let Ok(mut addrs) = host_port_with_default.to_socket_addrs() else {
        return Vec::new();
    };
    let Some(addr) = addrs.next() else {
        return Vec::new();
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, timeout) else {
        return Vec::new();
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let path = format!("{}/api/tags", base_path.trim_end_matches('/'));
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\nAccept: application/json\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return Vec::new();
    }
    let mut raw = Vec::new();
    if stream.read_to_end(&mut raw).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&raw);
    let Some((headers, body)) = text.split_once("\r\n\r\n") else {
        return Vec::new();
    };
    if !headers.starts_with("HTTP/1.1 200") && !headers.starts_with("HTTP/1.0 200") {
        return Vec::new();
    }
    let decoded_body = if headers.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        decode_http_chunked(body)
    } else {
        body.to_string()
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&decoded_body) else {
        return Vec::new();
    };
    let Some(models) = val.get("models").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    models
        .iter()
        .filter_map(|m| {
            let name = m.get("name").and_then(|v| v.as_str())?.to_string();
            let size = m.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            Some((name, size))
        })
        .collect()
}

fn decode_http_chunked(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some((size_line, after_size)) = rest.split_once("\r\n") {
        let hex_str = size_line.split(';').next().unwrap_or("").trim();
        let Ok(len) = usize::from_str_radix(hex_str, 16) else {
            break;
        };
        if len == 0 || after_size.len() < len {
            break;
        }
        out.push_str(&after_size[..len]);
        rest = after_size[len..].strip_prefix("\r\n").unwrap_or("");
    }
    if out.is_empty() {
        body.to_string()
    } else {
        out
    }
}

pub async fn compute_file_sha256(path: &Path) -> CoreResult<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn default_model_catalog() -> Vec<ModelInfo> {
    vec![
        ModelInfo {
            id: "whisper-large-v3-turbo".to_string(),
            name: "Whisper large-v3-turbo (Q8_0)".to_string(),
            category: ModelCategory::Asr,
            engine: "whisper-cpp".to_string(),
            filename: "ggml-large-v3-turbo-q8_0.bin".to_string(),
            size_mb: 874,
            vram_mb: 2400,
            speed_hint: "~25x realtime (RTX 4060)".to_string(),
            languages: "99 languages".to_string(),
            description: "Best balance of speed and accuracy for multilingual video transcription."
                .to_string(),
            recommended: true,
            sha256: None,
            mirrors: vec![
                ModelMirror {
                    name: "hf-mirror".to_string(),
                    url: "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin".to_string(),
                },
                ModelMirror {
                    name: "HuggingFace".to_string(),
                    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin".to_string(),
                },
                ModelMirror {
                    name: "ModelScope".to_string(),
                    url: "https://modelscope.cn/models/AI-ModelScope/whisper.cpp/resolve/master/ggml-large-v3-turbo-q8_0.bin".to_string(),
                },
            ],
            installed: false,
            local_path: None,
            disk_size_bytes: None,
            source: "catalog".to_string(),
        },
        ModelInfo {
            id: "sensevoice-small".to_string(),
            name: "SenseVoice Small (INT8 ONNX)".to_string(),
            category: ModelCategory::Asr,
            engine: "sherpa-onnx".to_string(),
            filename: "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8.onnx".to_string(),
            size_mb: 228,
            vram_mb: 512,
            speed_hint: "~60x realtime (CPU/GPU)".to_string(),
            languages: "ZH / EN / JA / KO / YUE".to_string(),
            description: "Ultra-fast CJK + English ASR via sherpa-onnx, runs at real-time speed even on CPU.".to_string(),
            recommended: true,
            sha256: None,
            mirrors: vec![
                ModelMirror {
                    name: "hf-mirror".to_string(),
                    url: "https://hf-mirror.com/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main/model.int8.onnx".to_string(),
                },
                ModelMirror {
                    name: "HuggingFace".to_string(),
                    url: "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main/model.int8.onnx".to_string(),
                },
                ModelMirror {
                    name: "ModelScope".to_string(),
                    url: "https://modelscope.cn/models/iic/SenseVoiceSmall/resolve/master/model.int8.onnx".to_string(),
                },
            ],
            installed: false,
            local_path: None,
            disk_size_bytes: None,
            source: "catalog".to_string(),
        },
        ModelInfo {
            id: "whisper-large-v3".to_string(),
            name: "Whisper large-v3 (Q5_0)".to_string(),
            category: ModelCategory::Asr,
            engine: "whisper-cpp".to_string(),
            filename: "ggml-large-v3-q5_0.bin".to_string(),
            size_mb: 1080,
            vram_mb: 3800,
            speed_hint: "~12x realtime (RTX 4060)".to_string(),
            languages: "99 languages".to_string(),
            description: "Maximum multilingual accuracy for challenging accents and noisy audio.".to_string(),
            recommended: false,
            sha256: None,
            mirrors: vec![
                ModelMirror {
                    name: "hf-mirror".to_string(),
                    url: "https://hf-mirror.com/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin".to_string(),
                },
                ModelMirror {
                    name: "HuggingFace".to_string(),
                    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin".to_string(),
                },
                ModelMirror {
                    name: "ModelScope".to_string(),
                    url: "https://modelscope.cn/models/AI-ModelScope/whisper.cpp/resolve/master/ggml-large-v3-q5_0.bin".to_string(),
                },
            ],
            installed: false,
            local_path: None,
            disk_size_bytes: None,
            source: "catalog".to_string(),
        },
        ModelInfo {
            id: "qwen3-8b-q4km".to_string(),
            name: "Qwen3-8B (Q4_K_M GGUF)".to_string(),
            category: ModelCategory::Translate,
            engine: "llama-cpp".to_string(),
            filename: "Qwen3-8B-Q4_K_M.gguf".to_string(),
            size_mb: 4920,
            vram_mb: 5800,
            speed_hint: "~45 tok/s (8GB VRAM)".to_string(),
            languages: "100+ languages".to_string(),
            description: "High-quality local LLM for offline context-aware subtitle translation and polishing.".to_string(),
            recommended: true,
            sha256: None,
            mirrors: vec![
                ModelMirror {
                    name: "hf-mirror".to_string(),
                    url: "https://hf-mirror.com/Qwen/Qwen3-8B-GGUF/resolve/main/Qwen3-8B-Q4_K_M.gguf".to_string(),
                },
                ModelMirror {
                    name: "HuggingFace".to_string(),
                    url: "https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/main/Qwen3-8B-Q4_K_M.gguf".to_string(),
                },
                ModelMirror {
                    name: "ModelScope".to_string(),
                    url: "https://modelscope.cn/models/Qwen/Qwen3-8B-GGUF/resolve/master/Qwen3-8B-Q4_K_M.gguf".to_string(),
                },
            ],
            installed: false,
            local_path: None,
            disk_size_bytes: None,
            source: "catalog".to_string(),
        },
        ModelInfo {
            id: "nllb-200-distilled-600m".to_string(),
            name: "NLLB-200 Distilled 600M (CT2 INT8)".to_string(),
            category: ModelCategory::Translate,
            engine: "ctranslate2".to_string(),
            filename: "nllb-200-distilled-600m-int8.bin".to_string(),
            size_mb: 615,
            vram_mb: 1200,
            speed_hint: "Millisecond-level fast MT".to_string(),
            languages: "200 languages".to_string(),
            description: "Ultra-fast offline neural machine translation for low-latency watch-and-translate.".to_string(),
            recommended: false,
            sha256: None,
            mirrors: vec![
                ModelMirror {
                    name: "hf-mirror".to_string(),
                    url: "https://hf-mirror.com/JustFrederik/nllb-200-distilled-600M-ct2-int8/resolve/main/model.bin".to_string(),
                },
                ModelMirror {
                    name: "HuggingFace".to_string(),
                    url: "https://huggingface.co/JustFrederik/nllb-200-distilled-600M-ct2-int8/resolve/main/model.bin".to_string(),
                },
                ModelMirror {
                    name: "ModelScope".to_string(),
                    url: "https://modelscope.cn/models/AI-ModelScope/nllb-200-distilled-600M/resolve/master/model.bin".to_string(),
                },
            ],
            installed: false,
            local_path: None,
            disk_size_bytes: None,
            source: "catalog".to_string(),
        },
        ModelInfo {
            id: "silero-vad-v5".to_string(),
            name: "Silero VAD v5 (ONNX)".to_string(),
            category: ModelCategory::Vad,
            engine: "onnx".to_string(),
            filename: "silero_vad_v5.onnx".to_string(),
            size_mb: 2,
            vram_mb: 64,
            speed_hint: ">200x realtime (CPU)".to_string(),
            languages: "Language-agnostic".to_string(),
            description: "Accurate voice activity detection to split at natural pauses and prevent Whisper hallucinations.".to_string(),
            recommended: true,
            sha256: None,
            mirrors: vec![
                ModelMirror {
                    name: "hf-mirror".to_string(),
                    url: "https://hf-mirror.com/snakers4/silero-vad/resolve/master/src/silero_vad/data/silero_vad.onnx".to_string(),
                },
                ModelMirror {
                    name: "HuggingFace".to_string(),
                    url: "https://huggingface.co/snakers4/silero-vad/resolve/master/src/silero_vad/data/silero_vad.onnx".to_string(),
                },
                ModelMirror {
                    name: "ModelScope".to_string(),
                    url: "https://modelscope.cn/models/AI-ModelScope/silero-vad/resolve/master/silero_vad.onnx".to_string(),
                },
            ],
            installed: false,
            local_path: None,
            disk_size_bytes: None,
            source: "catalog".to_string(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_synthetic_pe(subsystem: u16) -> Vec<u8> {
        let mut buf = vec![0u8; 256];
        buf[0] = b'M';
        buf[1] = b'Z';
        let pe_offset: u32 = 0x80;
        buf[60..64].copy_from_slice(&pe_offset.to_le_bytes());
        let p = pe_offset as usize;
        buf[p..p + 4].copy_from_slice(b"PE\0\0");
        // OptionalHeader starts at p + 24; magic = 0x020b (PE32+)
        buf[p + 24..p + 26].copy_from_slice(&0x020bu16.to_le_bytes());
        // Subsystem u16 at OptionalHeader + 68 = p + 92
        buf[p + 92..p + 94].copy_from_slice(&subsystem.to_le_bytes());
        buf
    }

    #[tokio::test]
    async fn detects_installed_models_and_computes_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let bus = EventBus::default();
        let mgr = ModelManager::new(dir.path(), bus);

        let before = mgr.list_models();
        assert_eq!(before.len(), 6);
        assert!(before.iter().all(|m| !m.installed));

        let vad_file = dir.path().join("silero_vad_v5.onnx");
        std::fs::write(&vad_file, b"onnx-mock-bytes").unwrap();

        let after = mgr.get_model("silero-vad-v5").unwrap();
        assert!(after.installed);
        assert_eq!(after.disk_size_bytes, Some(15));

        let hash = compute_file_sha256(&vad_file).await.unwrap();
        assert_eq!(hash.len(), 64);

        assert!(mgr.delete_model("silero-vad-v5").unwrap());
        assert!(!mgr.get_model("silero-vad-v5").unwrap().installed);
    }

    #[test]
    fn recursive_scan_matches_whisper_and_ollama_manifests_and_skips_noise() {
        let app_models = tempfile::tempdir().unwrap();
        let external = tempfile::tempdir().unwrap();

        // Simulate D:\ai\models layout
        let whisper_dir = external.path().join("whisper-models");
        std::fs::create_dir_all(&whisper_dir).unwrap();
        let turbo_bin = whisper_dir.join("ggml-large-v3-turbo.bin");
        std::fs::write(&turbo_bin, vec![1u8; 4096]).unwrap();
        let small_bin = whisper_dir.join("ggml-small.bin");
        std::fs::write(&small_bin, vec![2u8; 2048]).unwrap();

        // Skipped noise dirs & GGUF models
        let skipped_temp = external.path().join("temp");
        std::fs::create_dir_all(&skipped_temp).unwrap();
        std::fs::write(skipped_temp.join("ggml-medium.bin"), vec![3u8; 1024]).unwrap();

        let gguf_dir = external.path().join("gguf");
        std::fs::create_dir_all(&gguf_dir).unwrap();
        std::fs::write(gguf_dir.join("Sakura-14B-Q4_K_M.gguf"), vec![4u8; 2048]).unwrap();
        std::fs::write(gguf_dir.join("mmproj-model-f16.gguf"), vec![5u8; 1024]).unwrap();
        std::fs::write(gguf_dir.join("z-image-turbo.gguf"), vec![6u8; 1024]).unwrap();

        // Simulate Ollama manifests
        let ollama_lib = external
            .path()
            .join("ollama")
            .join("manifests")
            .join("registry.ollama.ai")
            .join("library");
        for (name, tag, size) in [
            ("Hy-MT2", "latest", 5_000_000_000u64),
            ("Sakura", "latest", 8_000_000_000u64),
            ("Qwen3.8-27b", "latest", 16_000_000_000u64),
            ("bge-m3", "latest", 1_200_000_000u64),
            ("nomic-embed-text", "latest", 300_000_000u64),
        ] {
            let dir = ollama_lib.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let manifest = serde_json::json!({
                "layers": [{ "size": size }]
            });
            std::fs::write(dir.join(tag), manifest.to_string()).unwrap();
        }

        let mgr = ModelManager::new(app_models.path(), EventBus::default());
        let extra = vec![external.path().to_string_lossy().to_string()];
        let models = mgr.list_models_with_discovery(&extra, "");

        // 1. Catalog whisper-large-v3-turbo matched ggml-large-v3-turbo.bin
        let turbo = models
            .iter()
            .find(|m| m.id == "whisper-large-v3-turbo")
            .unwrap();
        assert!(turbo.installed);
        assert_eq!(
            turbo.local_path.as_deref(),
            Some(turbo_bin.to_string_lossy().as_ref())
        );

        // 2. Extra ggml-small.bin & Sakura GGUF discovered; temp/, mmproj, z-image skipped
        assert!(models.iter().any(|m| m.id == "local:ggml-small" && m.installed));
        assert!(models
            .iter()
            .any(|m| m.id == "local:Sakura-14B-Q4_K_M" && m.source == "local_scan"));
        assert!(!models.iter().any(|m| m.id.contains("ggml-medium")));
        assert!(!models.iter().any(|m| m.id.contains("mmproj")));
        assert!(!models.iter().any(|m| m.id.contains("z-image")));

        // 3. Ollama Hy-MT2, Sakura, Qwen3.8-27b discovered; bge-m3 & nomic-embed-text skipped
        let hymt = models.iter().find(|m| m.id == "ollama:Hy-MT2").unwrap();
        assert!(hymt.installed);
        assert!(hymt.recommended);
        assert_eq!(hymt.engine, "ollama");
        assert_eq!(hymt.source, "ollama");
        assert_eq!(hymt.category, ModelCategory::Translate);
        assert!(models.iter().any(|m| m.id == "ollama:Sakura"));
        assert!(models.iter().any(|m| m.id == "ollama:Qwen3.8-27b"));
        assert!(!models.iter().any(|m| m.id.contains("bge-m3")));
        assert!(!models.iter().any(|m| m.id.contains("nomic-embed-text")));
    }

    #[test]
    fn pe_subsystem_validation_distinguishes_cui_and_gui_executables() {
        let dir = tempfile::tempdir().unwrap();
        let cli_path = dir.path().join("whisper-cli.exe");
        let gui_path = dir.path().join("whisper.exe");
        let missing_path = dir.path().join("nonexistent.exe");

        std::fs::write(&cli_path, make_synthetic_pe(3)).unwrap();
        std::fs::write(&gui_path, make_synthetic_pe(2)).unwrap();

        let ok = validate_whisper_cli(&cli_path.to_string_lossy());
        assert!(ok.exists);
        assert!(ok.is_console_cli);
        assert!(ok.valid);

        let gui = validate_whisper_cli(&gui_path.to_string_lossy());
        assert!(gui.exists);
        assert!(!gui.is_console_cli);
        assert!(!gui.valid);
        assert!(gui.message.contains("GUI"));
        assert!(gui.message.contains("whisper-cli.exe"));

        let missing = validate_whisper_cli(&missing_path.to_string_lossy());
        assert!(!missing.exists);
        assert!(!missing.valid);
    }

    #[test]
    fn extract_whisper_cli_zip_and_auto_detect_in_data_bin() {
        let data_dir = tempfile::tempdir().unwrap();
        let models_dir = data_dir.path().join("models");
        std::fs::create_dir_all(&models_dir).unwrap();
        let mgr = ModelManager::new(&models_dir, EventBus::default());

        assert!(mgr.auto_detect_whisper_cli().is_none());

        // Build a synthetic whisper.cpp release zip containing Release/whisper-cli.exe (CUI PE) + Release/ggml.dll
        let zip_path = data_dir.path().join("mock-whisper-bin-x64.zip");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            writer.start_file("Release/whisper-cli.exe", opts).unwrap();
            writer.write_all(&make_synthetic_pe(3)).unwrap();
            writer.start_file("Release/ggml-base.dll", opts).unwrap();
            writer.write_all(b"mock-dll-bytes").unwrap();
            writer.start_file("Release/README.txt", opts).unwrap();
            writer.write_all(b"ignored").unwrap();
            writer.finish().unwrap();
        }

        let install_dir = mgr.whisper_cli_install_dir();
        let extracted = extract_whisper_cli_zip(&zip_path, &install_dir).unwrap();
        assert_eq!(extracted, install_dir.join("whisper-cli.exe"));
        assert!(install_dir.join("ggml-base.dll").is_file());
        assert!(!install_dir.join("README.txt").exists());

        let check = validate_whisper_cli(&extracted.to_string_lossy());
        assert!(check.valid);
        assert!(check.is_console_cli);

        let auto = mgr.auto_detect_whisper_cli().expect("should auto-detect installed whisper-cli.exe");
        assert_eq!(auto, extracted);
    }

    #[test]
    fn select_whisper_release_assets_skips_empty_source_tags() {
        let releases = vec![
            serde_json::json!({ "tag_name": "v1.9.6", "assets": [] }),
            serde_json::json!({
                "tag_name": "b5907",
                "assets": [
                    { "name": "whisper-bin-x64.zip", "browser_download_url": "https://example.com/whisper-bin-x64.zip" },
                    { "name": "whisper-blas-bin-x64.zip", "browser_download_url": "https://example.com/whisper-blas-bin-x64.zip" },
                    { "name": "whisper-bin-win-cuda-12.4.0-x64.zip", "browser_download_url": "https://example.com/whisper-cuda.zip" }
                ]
            }),
        ];

        let vulkan_urls = select_whisper_release_assets(&releases, "vulkan").unwrap();
        assert_eq!(vulkan_urls[0], "https://example.com/whisper-blas-bin-x64.zip");
        assert_eq!(vulkan_urls[1], "https://example.com/whisper-bin-x64.zip");

        let cuda_urls = select_whisper_release_assets(&releases, "cuda").unwrap();
        assert_eq!(cuda_urls[0], "https://example.com/whisper-cuda.zip");
    }
}
