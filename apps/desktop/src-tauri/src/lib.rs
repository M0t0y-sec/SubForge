//! SubForge Tauri 2 desktop host library.
//!
//! Responsibilities:
//! - Open persistent `SubForgeEngine` (SQLite WAL + automatic crash recovery).
//! - Spawn embedded `LocalServer` HTTP/WebSocket API on `127.0.0.1:47823` for mpv/PotPlayer plugins.
//! - Forward `EngineEvent`s from `subforge-core` to Tauri window events (`engine:event`) with throttling.
//! - Expose all 30 typed `#[tauri::command]` handlers consumed by `apps/desktop/src/lib/bridge.ts`.

pub mod adapters;
pub mod commands;
pub mod events;
pub mod native;
pub mod types;

use std::net::SocketAddr;

use commands::AppState;
use subforge_core::{LocalServer, SubForgeEngine};
use tauri::Manager;
use tracing_subscriber::EnvFilter;

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,subforge_desktop=debug,subforge_core=info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    let engine = SubForgeEngine::open_default().unwrap_or_else(|err| {
        tracing::warn!(
            error = %err,
            "Failed to open default SubForge data dir; falling back to temp directory"
        );
        let fallback_dir = std::env::temp_dir().join("SubForge");
        SubForgeEngine::open(fallback_dir).expect("failed to initialize SubForgeEngine")
    });

    let server_port = engine
        .get_settings()
        .map(|s| s.local_server_port)
        .unwrap_or(47823);

    let app_state = AppState::new(engine.clone(), server_port);
    let downloads_tracker = app_state.model_downloads.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .manage(app_state)
        .setup(move |app| {
            // 1. Bridge subforge-core broadcast events -> Tauri `engine:event` channel.
            events::spawn_engine_event_bridge(
                app.handle().clone(),
                engine.clone(),
                downloads_tracker.clone(),
            );

            // 2. Spawn embedded local HTTP/WS server (default 127.0.0.1:47823) for mpv/PotPlayer.
            let server_engine = engine.clone();
            tauri::async_runtime::spawn(async move {
                let addr: SocketAddr = ([127, 0, 0, 1], server_port).into();
                match LocalServer::new(server_engine).spawn(addr).await {
                    Ok((bound, _handle)) => {
                        tracing::info!(
                            "Embedded SubForge LocalServer listening on http://{bound}"
                        );
                    }
                    Err(err) => {
                        tracing::warn!(
                            port = server_port,
                            error = %err,
                            "Embedded LocalServer could not bind (another SubForge instance may already be serving)"
                        );
                    }
                }
            });

            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title("SubForge");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_host_status,
            commands::detect_hardware,
            commands::list_projects,
            commands::create_job,
            commands::pause_job,
            commands::resume_job,
            commands::cancel_job,
            commands::delete_job,
            commands::clear_finished_jobs,
            commands::get_job_detail,
            commands::list_segments,
            commands::update_segment,
            commands::retranslate_segment,
            commands::split_segment,
            commands::merge_segments,
            commands::export_subtitles,
            commands::list_models,
            commands::rescan_models,
            commands::validate_whisper_cli,
            commands::install_whisper_cli,
            commands::download_model,
            commands::delete_model,
            commands::set_default_model,
            commands::list_providers,
            commands::save_provider,
            commands::test_provider,
            commands::update_failover_order,
            commands::list_glossary,
            commands::upsert_glossary_term,
            commands::delete_glossary_term,
            commands::import_glossary_csv,
            commands::get_settings,
            commands::update_settings,
            commands::pick_media_files,
            commands::pick_directory,
            commands::pick_executable_file,
            commands::open_in_player,
            commands::reveal_in_folder,
            commands::export_diagnostics,
        ])
        .run(tauri::generate_context!())
        .expect("error while running SubForge Tauri application");
}
