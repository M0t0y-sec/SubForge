use std::net::SocketAddr;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tower_http::cors::CorsLayer;

use crate::engine::SubForgeEngine;
use crate::error::CoreError;
use crate::types::{
    AppSettings, CreateJobRequest, ExportRequest, GlossaryTermRecord, PlayheadUpdateRequest,
    ProviderRecord, SegmentRecord,
};

pub const DEFAULT_SERVER_ADDR: &str = "127.0.0.1:47823";

#[derive(Clone)]
struct ServerState {
    engine: SubForgeEngine,
}

struct ApiError(CoreError);

impl From<CoreError> for ApiError {
    fn from(value: CoreError) -> Self {
        Self(value)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            CoreError::NotFound(_) => StatusCode::NOT_FOUND,
            CoreError::InvalidArgument(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(json!({
                "error": self.0.to_string(),
            })),
        )
            .into_response()
    }
}

/// Local Axum HTTP + WebSocket API server (default `127.0.0.1:47823`)
/// shared by mpv/PotPlayer plugins, CLI tools, and browser/HTTP frontend mode.
pub struct LocalServer {
    engine: SubForgeEngine,
}

impl LocalServer {
    pub fn new(engine: SubForgeEngine) -> Self {
        Self { engine }
    }

    pub fn router(&self) -> Router {
        let state = ServerState {
            engine: self.engine.clone(),
        };

        Router::new()
            .route("/api/health", get(health))
            .route("/api/hardware", get(hardware))
            .route("/api/stats", get(stats))
            .route("/api/projects", get(list_projects))
            .route("/api/projects/:id", delete(delete_project))
            .route("/api/jobs", get(list_jobs).post(create_job))
            .route("/api/jobs/clear", post(clear_finished_jobs))
            .route("/api/jobs/:id", get(get_job).delete(delete_job))
            .route("/api/jobs/:id/pause", post(pause_job))
            .route("/api/jobs/:id/resume", post(resume_job))
            .route("/api/jobs/:id/cancel", post(cancel_job))
            .route("/api/jobs/:id/segments", get(list_segments).put(update_segment))
            .route("/api/jobs/:id/export", post(export_job))
            .route("/api/watch/playhead", post(watch_playhead))
            .route("/api/models", get(list_models))
            .route("/api/models/rescan", post(rescan_models))
            .route("/api/models/validate-whisper-cli", post(validate_whisper_cli))
            .route("/api/models/install-whisper-cli", post(install_whisper_cli))
            .route("/api/models/:id/download", post(download_model))
            .route("/api/models/:id", delete(delete_model))
            .route("/api/providers", get(list_providers).post(save_provider))
            .route("/api/providers/:id/test", post(test_provider))
            .route("/api/glossary", get(list_glossary).post(upsert_glossary))
            .route("/api/glossary/:id", delete(delete_glossary))
            .route("/api/settings", get(get_settings).put(save_settings).post(save_settings))
            .route("/api/diagnostics", post(export_diagnostics))
            .route("/ws/events", get(ws_events))
            .layer(CorsLayer::permissive())
            .with_state(state)
    }

    /// Bind and serve HTTP + WebSocket traffic until shutdown.
    pub async fn serve(self, addr: SocketAddr) -> Result<(), std::io::Error> {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        tracing::info!("SubForge LocalServer listening on http://{}", addr);
        axum::serve(listener, self.router()).await
    }

    /// Spawn the server on a background tokio task and return the bound address + join handle.
    pub async fn spawn(
        self,
        addr: SocketAddr,
    ) -> Result<(SocketAddr, tokio::task::JoinHandle<Result<(), std::io::Error>>), std::io::Error>
    {
        let listener = tokio::net::TcpListener::bind(addr).await?;
        let bound = listener.local_addr()?;
        let router = self.router();
        tracing::info!("SubForge LocalServer spawned on http://{}", bound);
        let handle = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok((bound, handle))
    }
}

async fn health(State(state): State<ServerState>) -> Json<Value> {
    let stats = state.engine.get_dashboard_stats().ok();
    Json(json!({
        "ok": true,
        "service": "subforge",
        "version": env!("CARGO_PKG_VERSION"),
        "active_jobs": stats.map(|s| s.active_jobs).unwrap_or(0),
        "recovered_jobs": state.engine.recovered_job_ids(),
    }))
}

async fn hardware(State(state): State<ServerState>) -> Json<Value> {
    let report = state.engine.detect_hardware();
    Json(json!(report))
}

async fn stats(State(state): State<ServerState>) -> Result<Json<Value>, ApiError> {
    let dash = state.engine.get_dashboard_stats()?;
    let cache = state.engine.cache_stats()?;
    Ok(Json(json!({
        "dashboard": dash,
        "cache": cache,
    })))
}

async fn list_projects(State(state): State<ServerState>) -> Result<Json<Value>, ApiError> {
    let projects = state.engine.list_projects()?;
    Ok(Json(json!(projects)))
}

async fn delete_project(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let deleted = state.engine.delete_project(&id)?;
    Ok(Json(json!({ "deleted": deleted })))
}

async fn list_jobs(State(state): State<ServerState>) -> Result<Json<Value>, ApiError> {
    let jobs = state.engine.list_jobs()?;
    Ok(Json(json!(jobs)))
}

async fn create_job(
    State(state): State<ServerState>,
    Json(req): Json<CreateJobRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let job = state.engine.create_job(req)?;
    Ok((StatusCode::CREATED, Json(json!(job))))
}

async fn get_job(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let job = state
        .engine
        .get_job(&id)?
        .ok_or_else(|| CoreError::NotFound(format!("Job '{}'", id)))?;
    Ok(Json(json!(job)))
}

async fn delete_job(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let deleted = state.engine.delete_job(&id)?;
    Ok(Json(json!({
        "deleted": deleted,
        "job_id": id,
    })))
}

async fn clear_finished_jobs(State(state): State<ServerState>) -> Result<Json<Value>, ApiError> {
    let deleted_count = state.engine.clear_finished_jobs()?;
    Ok(Json(json!({
        "deleted_count": deleted_count,
    })))
}

async fn pause_job(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let job = state.engine.pause_job(&id)?;
    Ok(Json(json!(job)))
}

async fn resume_job(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let job = state.engine.resume_job(&id)?;
    Ok(Json(json!(job)))
}

async fn cancel_job(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let job = state.engine.cancel_job(&id)?;
    Ok(Json(json!(job)))
}

async fn list_segments(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let (media, segments) = state.engine.list_segments(&id)?;
    Ok(Json(json!({
        "media": media,
        "segments": segments,
    })))
}

async fn update_segment(
    State(state): State<ServerState>,
    AxumPath(_id): AxumPath<String>,
    Json(segment): Json<SegmentRecord>,
) -> Result<Json<Value>, ApiError> {
    let updated = state.engine.update_segment(segment)?;
    Ok(Json(json!(updated)))
}

async fn export_job(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ExportRequest>,
) -> Result<Json<Value>, ApiError> {
    let res = state.engine.export_subtitles(&id, req).await?;
    Ok(Json(json!(res)))
}

async fn watch_playhead(
    State(state): State<ServerState>,
    Json(req): Json<PlayheadUpdateRequest>,
) -> Result<Json<Value>, ApiError> {
    let res = state.engine.prioritize_playhead(req)?;
    Ok(Json(json!(res)))
}

async fn list_models(State(state): State<ServerState>) -> Json<Value> {
    let models = state.engine.list_models();
    Json(json!(models))
}

async fn rescan_models(State(state): State<ServerState>) -> Result<Json<Value>, ApiError> {
    let models = state.engine.rescan_models()?;
    Ok(Json(json!(models)))
}

#[derive(Debug, Deserialize)]
struct ValidateWhisperCliBody {
    path: String,
}

async fn validate_whisper_cli(
    State(state): State<ServerState>,
    Json(body): Json<ValidateWhisperCliBody>,
) -> Json<Value> {
    let check = state.engine.validate_whisper_cli(&body.path);
    Json(json!(check))
}

#[derive(Debug, Deserialize)]
struct InstallWhisperCliBody {
    #[serde(default)]
    backend: Option<String>,
}

async fn install_whisper_cli(
    State(state): State<ServerState>,
    body: Option<Json<InstallWhisperCliBody>>,
) -> Result<Json<Value>, ApiError> {
    let backend = body.and_then(|b| b.0.backend);
    let check = state
        .engine
        .install_whisper_cli(backend.as_deref())
        .await?;
    Ok(Json(json!(check)))
}

#[derive(Debug, Deserialize)]
struct DownloadModelBody {
    #[serde(default)]
    mirror: Option<String>,
}

async fn download_model(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<DownloadModelBody>>,
) -> Result<Json<Value>, ApiError> {
    let mirror = body.and_then(|b| b.0.mirror);
    let engine = state.engine.clone();
    let model_id = id.clone();
    tokio::spawn(async move {
        if let Err(err) = engine.download_model(&model_id, mirror.as_deref()).await {
            tracing::error!(model_id = %model_id, error = %err, "Model download failed");
        }
    });
    Ok(Json(json!({
        "model_id": id,
        "status": "started",
    })))
}

async fn delete_model(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let deleted = state.engine.delete_model(&id)?;
    Ok(Json(json!({ "deleted": deleted })))
}

async fn list_providers(State(state): State<ServerState>) -> Result<Json<Value>, ApiError> {
    let providers = state.engine.list_providers()?;
    let enriched: Vec<Value> = providers
        .into_iter()
        .map(|p| {
            let has_key = state.engine.has_provider_api_key(&p.id);
            let mut v = json!(p);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("has_api_key".to_string(), json!(has_key));
            }
            v
        })
        .collect();
    Ok(Json(json!(enriched)))
}

#[derive(Debug, Deserialize, Serialize)]
struct SaveProviderPayload {
    #[serde(flatten)]
    provider: ProviderRecord,
    #[serde(default)]
    api_key: Option<String>,
}

async fn save_provider(
    State(state): State<ServerState>,
    Json(payload): Json<SaveProviderPayload>,
) -> Result<Json<Value>, ApiError> {
    let saved = state
        .engine
        .save_provider(payload.provider, payload.api_key)?;
    Ok(Json(json!(saved)))
}

async fn test_provider(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let res = state.engine.test_provider(&id).await?;
    Ok(Json(json!(res)))
}

#[derive(Debug, Deserialize)]
struct GlossaryQuery {
    project_id: Option<String>,
}

async fn list_glossary(
    State(state): State<ServerState>,
    Query(q): Query<GlossaryQuery>,
) -> Result<Json<Value>, ApiError> {
    let terms = state.engine.list_glossary(q.project_id.as_deref())?;
    Ok(Json(json!(terms)))
}

async fn upsert_glossary(
    State(state): State<ServerState>,
    Json(term): Json<GlossaryTermRecord>,
) -> Result<Json<Value>, ApiError> {
    let saved = state.engine.upsert_glossary_term(term)?;
    Ok(Json(json!(saved)))
}

async fn delete_glossary(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    let deleted = state.engine.delete_glossary_term(&id)?;
    Ok(Json(json!({ "deleted": deleted })))
}

async fn get_settings(State(state): State<ServerState>) -> Result<Json<AppSettings>, ApiError> {
    Ok(Json(state.engine.get_settings()?))
}

async fn save_settings(
    State(state): State<ServerState>,
    Json(settings): Json<AppSettings>,
) -> Result<Json<AppSettings>, ApiError> {
    Ok(Json(state.engine.save_settings(settings)?))
}

async fn export_diagnostics(State(state): State<ServerState>) -> Result<Json<Value>, ApiError> {
    let (path, bundle) = state.engine.export_diagnostics(None)?;
    Ok(Json(json!({
        "path": path.to_string_lossy(),
        "generated_at": bundle.generated_at,
        "redacted": bundle.redacted,
    })))
}

async fn ws_events(
    ws: WebSocketUpgrade,
    State(state): State<ServerState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws_connection(socket, state))
}

async fn handle_ws_connection(socket: WebSocket, state: ServerState) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.engine.subscribe();

    let send_task = tokio::spawn(async move {
        while let Ok(event) = rx.recv().await {
            if let Ok(json_str) = serde_json::to_string(&event) {
                if sender.send(Message::Text(json_str)).await.is_err() {
                    break;
                }
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if matches!(msg, Message::Close(_)) {
            break;
        }
    }

    send_task.abort();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_server_health_and_models_endpoints_work() {
        let dir = tempfile::tempdir().unwrap();
        let engine = SubForgeEngine::open_in_memory(dir.path()).unwrap();
        let server = LocalServer::new(engine);
        let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let (bound, handle) = server.spawn(addr).await.unwrap();

        let client = reqwest::Client::new();
        let health: Value = client
            .get(format!("http://{bound}/api/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(health["ok"], true);

        let models: Vec<Value> = client
            .get(format!("http://{bound}/api/models"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(models.len() >= 6);

        let rescanned: Vec<Value> = client
            .post(format!("http://{bound}/api/models/rescan"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(rescanned.len() >= 6);

        let cli_check: Value = client
            .post(format!("http://{bound}/api/models/validate-whisper-cli"))
            .json(&json!({ "path": "C:\\nonexistent\\whisper-cli.exe" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cli_check["valid"], false);
        assert_eq!(cli_check["exists"], false);

        let del_missing: Value = client
            .delete(format!("http://{bound}/api/jobs/nonexistent_job"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(del_missing["deleted"], false);
        assert_eq!(del_missing["job_id"], "nonexistent_job");

        let cleared: Value = client
            .post(format!("http://{bound}/api/jobs/clear"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cleared["deleted_count"], 0);

        let settings: AppSettings = client
            .get(format!("http://{bound}/api/settings"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(settings.local_server_port, 47823);

        handle.abort();
    }
}
