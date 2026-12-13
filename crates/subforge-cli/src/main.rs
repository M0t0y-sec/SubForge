use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use subforge_core::{
    CreateJobRequest, EngineEvent, ExportRequest, LocalServer, SubForgeEngine, TaskPriority,
};

#[derive(Parser, Debug)]
#[command(
    name = "subforge",
    version,
    about = "SubForge - High-performance video subtitle transcription & translation CLI"
)]
struct Cli {
    /// Custom SubForge data directory (SQLite WAL db + models). Defaults to OS local app data.
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,

    /// Emit machine-readable JSON output where supported.
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Transcribe and translate a video/audio file into subtitles
    Translate {
        /// Path to input video or audio file
        input: PathBuf,

        /// Target language code (e.g. zh, en, ja, ko)
        #[arg(long, default_value = "zh")]
        target: String,

        /// Source language code (omit for automatic detection)
        #[arg(long)]
        source: Option<String>,

        /// ASR backend: demo, whisper-cpp, sherpa-onnx, openai, groq
        #[arg(long, default_value = "demo")]
        asr: String,

        /// Optional ASR model ID or path
        #[arg(long)]
        asr_model: Option<String>,

        /// Translator backend: demo, deepseek, openai, gemini, claude, qwen, deepl, ollama
        #[arg(long, default_value = "demo")]
        translator: String,

        /// Optional translator model override
        #[arg(long)]
        translator_model: Option<String>,

        /// Translation mode: fast, standard, polish
        #[arg(long, default_value = "standard")]
        mode: String,

        /// Style preset: movie_colloquial, documentary, tech_lecture, anime, news
        #[arg(long, default_value = "movie_colloquial")]
        style: String,

        /// Output subtitle format: srt, ass, vtt, lrc, txt
        #[arg(long, default_value = "srt")]
        format: String,

        /// Output bilingual subtitles (target + source)
        #[arg(long, default_value_t = false)]
        bilingual: bool,

        /// Explicit output subtitle path (defaults to sidecar <video>.<lang>.<fmt>)
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Soft-mux generated subtitles into an MKV container without re-encoding
        #[arg(long, default_value_t = false)]
        soft_mux: bool,

        /// Hard-burn subtitles into an MP4 video using hardware encoding if available
        #[arg(long, default_value_t = false)]
        hard_burn: bool,

        /// Extract and translate existing embedded subtitle track instead of running ASR
        #[arg(long, default_value_t = false)]
        use_embedded: bool,

        /// Run transcription only (skip translation)
        #[arg(long, default_value_t = false)]
        skip_translation: bool,
    },

    /// Inspect video, audio, and embedded subtitle streams using ffprobe
    Probe {
        /// Path to media file
        input: PathBuf,
    },

    /// Detect GPU, VRAM, CUDA, CPU, RAM and print recommended ASR/LLM settings
    Hardware,

    /// Manage local ASR, translation, and VAD models
    Models {
        #[command(subcommand)]
        action: ModelCommands,
    },

    /// Start the local HTTP + WebSocket API server (for mpv/PotPlayer plugins and UI)
    Serve {
        /// Bind host address
        #[arg(long, default_value = "127.0.0.1")]
        host: String,

        /// Bind TCP port
        #[arg(long, default_value_t = 47823)]
        port: u16,
    },

    /// Export subtitles from a stored project or job ID
    Export {
        /// Project ID, Job ID, or Media ID
        project_id: String,

        /// Output format: srt, ass, vtt, lrc, txt
        #[arg(long, default_value = "srt")]
        format: String,

        /// Output bilingual subtitles
        #[arg(long, default_value_t = true)]
        bilingual: bool,

        /// Explicit output path
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Soft-mux into MKV
        #[arg(long, default_value_t = false)]
        soft_mux: bool,

        /// Hard-burn into MP4
        #[arg(long, default_value_t = false)]
        hard_burn: bool,
    },

    /// Resume a paused, failed, or crash-recovered job from its last SQLite checkpoint
    Resume {
        /// Job ID to resume
        job_id: String,
    },

    /// List persisted jobs and their status
    Jobs,
}

#[derive(Subcommand, Debug)]
enum ModelCommands {
    /// List recommended models and local installation status
    List,

    /// Download a model with multi-mirror fallback and HTTP Range resume
    Download {
        /// Model ID (e.g. whisper-large-v3-turbo, sensevoice-small, silero-vad-v5)
        model_id: String,

        /// Preferred mirror: hf-mirror, HuggingFace, ModelScope
        #[arg(long)]
        mirror: Option<String>,
    },

    /// Delete a locally installed model file
    Delete {
        /// Model ID to delete
        model_id: String,
    },

    /// Validate whether a whisper-cli executable is a valid console CUI binary (not a GUI app)
    ValidateCli {
        /// Path to whisper-cli.exe
        path: PathBuf,
    },

    /// One-click download & install official whisper.cpp CLI (whisper-cli.exe + DLLs)
    InstallCli {
        /// Preferred backend: auto, vulkan, cuda, cpu
        #[arg(long, default_value = "auto")]
        backend: String,
    },
}

fn open_engine(data_dir: Option<PathBuf>) -> Result<SubForgeEngine, Box<dyn std::error::Error>> {
    match data_dir {
        Some(dir) => Ok(SubForgeEngine::open(dir)?),
        None => Ok(SubForgeEngine::open_default()?),
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    if let Err(err) = run().await {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let engine = open_engine(cli.data_dir)?;

    match cli.command {
        Commands::Translate {
            input,
            target,
            source,
            asr,
            asr_model,
            translator,
            translator_model,
            mode,
            style,
            format,
            bilingual,
            output,
            soft_mux,
            hard_burn,
            use_embedded,
            skip_translation,
        } => {
            let mut rx = engine.subscribe();
            let json_mode = cli.json;
            let progress_task = tokio::spawn(async move {
                while let Ok(ev) = rx.recv().await {
                    if json_mode {
                        continue;
                    }
                    match ev {
                        EngineEvent::JobProgress {
                            stage,
                            progress,
                            completed_chunks,
                            total_chunks,
                            realtime_factor,
                            ..
                        } => {
                            eprintln!(
                                "[SubForge] {:>9} {:5.1}% | chunks {}/{} | {:.1}x realtime",
                                stage.as_str(),
                                progress * 100.0,
                                completed_chunks,
                                total_chunks,
                                realtime_factor
                            );
                        }
                        EngineEvent::RecoveryNotice { message, .. } => {
                            eprintln!("[SubForge] [auto-recovery] {message}");
                        }
                        _ => {}
                    }
                }
            });

            let req = CreateJobRequest {
                input_path: input.to_string_lossy().to_string(),
                source_lang: source,
                target_lang: target,
                asr_engine: asr,
                asr_model,
                translator,
                translator_model,
                translation_mode: mode,
                style_preset: style,
                output_format: format,
                bilingual,
                output_path: output.map(|p| p.to_string_lossy().to_string()),
                priority: TaskPriority::Foreground,
                use_embedded_subtitles: use_embedded,
                skip_translation,
                soft_mux,
                hard_burn,
                ..Default::default()
            };

            let summary = engine.run_job_to_completion(req).await?;
            progress_task.abort();

            if cli.json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!("Completed job {}", summary.job_id);
                println!("  Project:  {}", summary.project_id);
                println!("  Segments: {}", summary.segment_count);
                println!("  Speed:    {:.1}x realtime", summary.realtime_factor);
                if let Some(out) = &summary.output_path {
                    println!("  Output:   {}", out);
                }
            }
        }

        Commands::Probe { input } => {
            let info = engine.probe_media(&input).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&info)?);
            } else {
                println!("File:     {}", info.path.display());
                println!("Format:   {}", info.format_name);
                println!("Duration: {:.2}s", info.duration_ms as f64 / 1000.0);
                println!("Size:     {} bytes", info.size_bytes);
                println!("Video streams ({}):", info.video_streams.len());
                for v in &info.video_streams {
                    println!(
                        "  #{} {} {}x{} fps={:?}",
                        v.index, v.codec, v.width, v.height, v.fps
                    );
                }
                println!("Audio streams ({}):", info.audio_streams.len());
                for a in &info.audio_streams {
                    println!(
                        "  #{} {} {}Hz {}ch lang={:?}",
                        a.index, a.codec, a.sample_rate, a.channels, a.language
                    );
                }
                println!("Subtitle streams ({}):", info.subtitle_streams.len());
                for s in &info.subtitle_streams {
                    println!(
                        "  #{} {} lang={:?} text_based={}",
                        s.index, s.codec, s.language, s.is_text_based
                    );
                }
            }
        }

        Commands::Hardware => {
            let report = engine.detect_hardware();
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                let hw = &report.hardware;
                let rec = &report.recommendation;
                println!("OS / Arch: {} / {}", hw.os, hw.arch);
                println!("CPU:       {} ({} cores)", hw.cpu_brand, hw.cpu_cores);
                println!("RAM:       {} MB", hw.total_ram_mb);
                println!("CUDA:      {}", hw.cuda_available);
                if hw.gpus.is_empty() {
                    println!("GPUs:      none detected");
                } else {
                    println!("GPUs:");
                    for gpu in &hw.gpus {
                        println!(
                            "  - {} ({:?}, {} MB VRAM, cuda={})",
                            gpu.name, gpu.vendor, gpu.vram_mb, gpu.cuda_available
                        );
                    }
                }
                println!("\nRecommendation:");
                println!("  ASR Engine:  {}", rec.recommended_asr_engine);
                println!("  ASR Model:   {} ({})", rec.recommended_asr_model, rec.recommended_quantization);
                println!("  Translator:  {}", rec.recommended_translator);
                println!("  Speed Est.:  ~{:.1}x realtime", rec.estimated_speed_multiplier);
                println!("  Reason:      {}", rec.reason);
            }
        }

        Commands::Models { action } => match action {
            ModelCommands::List => {
                let models = engine.list_models();
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&models)?);
                } else {
                    println!(
                        "{:<26} {:<10} {:<10} {:<10} {}",
                        "ID", "CATEGORY", "SIZE", "STATUS", "DESCRIPTION"
                    );
                    for m in models {
                        let status = if m.installed { "installed" } else { "available" };
                        let cat = format!("{:?}", m.category).to_lowercase();
                        println!(
                            "{:<26} {:<10} {:<10} {:<10} {}",
                            m.id,
                            cat,
                            format!("{} MB", m.size_mb),
                            status,
                            m.description
                        );
                    }
                }
            }
            ModelCommands::Download { model_id, mirror } => {
                let mut rx = engine.subscribe();
                let progress = tokio::spawn(async move {
                    while let Ok(EngineEvent::ModelDownloadProgress {
                        model_id,
                        mirror,
                        downloaded_bytes,
                        total_bytes,
                        status,
                        ..
                    }) = rx.recv().await
                    {
                        if let Some(tot) = total_bytes {
                            let pct = (downloaded_bytes as f64 / tot.max(1) as f64) * 100.0;
                            eprintln!(
                                "[SubForge] {model_id} ({mirror}): {pct:5.1}% ({downloaded_bytes}/{tot} B) [{status}]"
                            );
                        } else {
                            eprintln!(
                                "[SubForge] {model_id} ({mirror}): {downloaded_bytes} B [{status}]"
                            );
                        }
                    }
                });
                let path = engine.download_model(&model_id, mirror.as_deref()).await?;
                progress.abort();
                println!("Downloaded {} -> {}", model_id, path.display());
            }
            ModelCommands::Delete { model_id } => {
                let deleted = engine.delete_model(&model_id)?;
                println!(
                    "{}",
                    if deleted {
                        format!("Deleted model '{model_id}'")
                    } else {
                        format!("Model '{model_id}' was not installed")
                    }
                );
            }
            ModelCommands::ValidateCli { path } => {
                let check = engine.validate_whisper_cli(&path.to_string_lossy());
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&check)?);
                } else {
                    println!(
                        "[{}] {}",
                        if check.valid { "VALID CLI" } else { "INVALID" },
                        check.message
                    );
                }
            }
            ModelCommands::InstallCli { backend } => {
                let mut rx = engine.subscribe();
                let progress = tokio::spawn(async move {
                    while let Ok(EngineEvent::ModelDownloadProgress {
                        model_id,
                        mirror,
                        downloaded_bytes,
                        total_bytes,
                        status,
                        ..
                    }) = rx.recv().await
                    {
                        if let Some(tot) = total_bytes {
                            let pct = (downloaded_bytes as f64 / tot.max(1) as f64) * 100.0;
                            eprintln!(
                                "[SubForge] {model_id} ({mirror}): {pct:5.1}% ({downloaded_bytes}/{tot} B) [{status}]"
                            );
                        } else {
                            eprintln!(
                                "[SubForge] {model_id} ({mirror}): {downloaded_bytes} B [{status}]"
                            );
                        }
                    }
                });
                let check = engine.install_whisper_cli(Some(&backend)).await?;
                progress.abort();
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&check)?);
                } else {
                    println!("Installed whisper-cli: {}", check.path);
                    println!("  Status: {}", check.message);
                }
            }
        },

        Commands::Serve { host, port } => {
            let addr: SocketAddr = format!("{host}:{port}").parse()?;
            println!("SubForge LocalServer starting on http://{addr}");
            println!("  Health:    http://{addr}/api/health");
            println!("  WebSocket: ws://{addr}/ws/events");
            LocalServer::new(engine).serve(addr).await?;
        }

        Commands::Export {
            project_id,
            format,
            bilingual,
            output,
            soft_mux,
            hard_burn,
        } => {
            let res = engine
                .export_subtitles(
                    &project_id,
                    ExportRequest {
                        format,
                        output_path: output.map(|p| p.to_string_lossy().to_string()),
                        bilingual,
                        bilingual_mode: if bilingual {
                            "bilingual_top_target".to_string()
                        } else {
                            "target_only".to_string()
                        },
                        soft_mux,
                        hard_burn,
                        hardware_encoder: None,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Exported {} segments ({}) -> {}",
                    res.segment_count, res.format, res.subtitle_path
                );
                if let Some(muxed) = res.muxed_video_path {
                    println!("Muxed video -> {muxed}");
                }
            }
        }

        Commands::Resume { job_id } => {
            let summary = engine.resume_job_to_completion(&job_id).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!(
                    "Resumed and completed job {} ({} segments) -> {:?}",
                    summary.job_id, summary.segment_count, summary.output_path
                );
            }
        }

        Commands::Jobs => {
            let jobs = engine.list_jobs()?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&jobs)?);
            } else if jobs.is_empty() {
                println!("No jobs recorded.");
            } else {
                println!(
                    "{:<38} {:<10} {:<8} {:<10} {}",
                    "JOB ID", "STATUS", "PROG", "SEGMENTS", "NAME"
                );
                for j in jobs {
                    println!(
                        "{:<38} {:<10} {:>6.1}% {:<10} {}",
                        j.job_id,
                        j.status.as_str(),
                        j.progress * 100.0,
                        j.segment_count,
                        j.name
                    );
                }
            }
        }
    }

    Ok(())
}
