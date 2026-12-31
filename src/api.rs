//! HTTP surface: JSON in, SSE out. One endpoint per frontend feature.

use crate::db::{Job, MemoryRow, MemoryText};
use crate::error::{LibraError, LibraResult};
use crate::pipeline::{AskRequest, GeoFix};
use crate::search::types::{SearchKind, SearchQuery};
use crate::state::{App, Event};
use axum::extract::{Multipart, Path, Query, Request, State};
use axum::http::StatusCode;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Digest as _;
use std::convert::Infallible;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedReceiver;
use tower_http::services::{ServeDir, ServeFile};

pub fn router(app: Arc<App>) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/models", get(models))
        .route("/providers/models", post(provider_models))
        .route("/chats", get(list_chats).post(create_chat))
        .route(
            "/chats/{id}",
            get(get_chat).delete(delete_chat).patch(rename_chat),
        )
        .route("/chats/{id}/stop", post(stop_chat))
        .route("/chats/{id}/location", post(provide_location))
        .route("/ask", post(ask))
        // axum caps every request body at 2 MB, and `Multipart` keeps that cap, so a
        // 3 MB file 400s ("Error parsing `multipart/form-data`") long before the
        // MAX_UPLOAD_MB check runs. Raise the cap on this route only. The number is
        // read at startup, so a live MAX_UPLOAD_MB change takes effect on restart.
        .route(
            "/upload",
            post(upload).layer(axum::extract::DefaultBodyLimit::max(
                app.settings.get().max_upload_mb * 1024 * 1024,
            )),
        )
        .route("/files/{id}/content", get(file_content))
        .route("/files/{id}", axum::routing::delete(delete_file))
        .route("/search", get(search))
        .route("/search/agent-reach", get(agent_reach_status))
        .route("/suggestions", get(suggestions))
        .route("/discover", get(discover))
        .route("/generate/image", post(generate_image))
        .route("/stocks/{symbol}", get(stock_chart))
        .route(
            "/memories",
            get(list_memories)
                .post(create_memory)
                .delete(clear_memories),
        )
        .route("/memories/reindex", post(reindex_memories))
        .route(
            "/memories/{id}",
            get(get_memory).patch(update_memory).delete(delete_memory),
        )
        // The Automator's schedules: CRUD, run now, and run history.
        .route("/jobs", get(list_jobs).post(create_job))
        // The AI helper: one sentence in, a saved job out.
        .route("/jobs/from-text", post(job_from_text))
        .route(
            "/jobs/{id}",
            get(get_job).put(update_job).delete(delete_job),
        )
        .route("/jobs/{id}/run", post(run_job))
        .route("/jobs/{id}/runs", get(list_job_runs))
        // Telegram setup: find the chat ID, then prove the bot can post to it.
        .route("/notifications/telegram/chats", post(telegram_chats))
        .route("/notifications/telegram/test", post(telegram_test))
        .with_state(app.clone())
        .layer(axum::middleware::from_fn_with_state(
            app.clone(),
            require_token,
        ));

    // The Next.js build is a static export; serve it straight from the binary.
    let static_dir = app.settings.get().static_dir.clone();
    let index = std::path::Path::new(&static_dir).join("index.html");
    let fallback = ServeDir::new(&static_dir).fallback(ServeFile::new(index));
    let origins = app.settings.get().allowed_origins.clone();

    Router::new()
        .nest("/api", api)
        .fallback_service(fallback)
        .layer(cors_layer(&origins))
}

/// `LIBRA_AUTH_TOKEN` turns the API from "open on my LAN" into "needs the token".
/// The static UI stays public — it is just an app shell; every route that reads or
/// writes data lives under /api and is gated here.
#[allow(clippy::result_large_err)]
async fn require_token(
    State(app): State<Arc<App>>,
    req: Request,
    next: axum::middleware::Next,
) -> Result<Response, Response> {
    let expected = app.settings.get().auth_token.clone();
    if expected.is_empty() || token_matches(req.headers().get(AUTHORIZATION), &expected) {
        return Ok(next.run(req).await);
    }
    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": { "code": "unauthorized", "message": "a valid access token is required" } })),
    )
        .into_response())
}

fn token_matches(header: Option<&HeaderValue>, expected: &str) -> bool {
    let Some(raw) = header.and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let given = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))
        .unwrap_or(raw)
        .trim();
    // Both sides are hashed first so the compare cannot leak the token's length.
    let (given, expected) = (
        sha2::Sha256::digest(given.as_bytes()),
        sha2::Sha256::digest(expected.as_bytes()),
    );
    given == expected
}

/// Same-origin by default. `LIBRA_ALLOWED_ORIGINS=*` restores the wide-open dev layer.
fn cors_layer(origins: &[String]) -> tower_http::cors::CorsLayer {
    use tower_http::cors::{AllowOrigin, Any};
    if origins.iter().any(|o| o == "*") {
        return tower_http::cors::CorsLayer::new()
            .allow_origin(Any)
            .allow_methods(Any)
            .allow_headers(Any);
    }
    let allowed: Vec<HeaderValue> = origins
        .iter()
        .filter_map(|o| HeaderValue::from_str(o.trim()).ok())
        .collect();
    if allowed.is_empty() {
        return tower_http::cors::CorsLayer::new();
    }
    tower_http::cors::CorsLayer::new()
        .allow_origin(AllowOrigin::list(allowed))
        .allow_methods(Any)
        .allow_headers(Any)
}

async fn health(State(app): State<Arc<App>>) -> Json<Value> {
    let cfg = app.settings.get();
    Json(json!({
        "status": "ok",
        "redis": app.cache.enabled(),
        "searchProviders": app.search.provider_names(),
        "pageReader": crate::fetch::reader_kind(&cfg),
        "models": cfg.model_options(),
    }))
}

// ---------------------------------------------------------------- settings

async fn get_settings(State(app): State<Arc<App>>) -> Json<Value> {
    Json(app.settings.get().settings_json())
}

async fn put_settings(
    State(app): State<Arc<App>>,
    Json(patch): Json<Value>,
) -> LibraResult<Json<Value>> {
    let saved =
        crate::settings::apply_patch(&app.settings, &patch, std::path::Path::new(&app.db.path))?;
    Ok(Json(saved))
}

async fn models(State(app): State<Arc<App>>) -> Json<Value> {
    Json(app.settings.get().model_options())
}

/// Settings form: list what an OpenAI-compatible provider actually serves.
/// Blank `base_url` / `api_key` fall back to the saved provider of the same id,
/// so a stored key never has to be retyped just to refresh the list.
#[derive(Deserialize, Default)]
struct ProviderModelsBody {
    #[serde(default)]
    id: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    api_key: String,
}

fn parse_provider_kind(raw: &str) -> LibraResult<crate::config::ProviderKind> {
    serde_json::from_value(Value::String(raw.to_string()))
        .map_err(|_| LibraError::BadRequest(format!("unknown provider type '{raw}'")))
}

async fn provider_models(
    State(app): State<Arc<App>>,
    Json(body): Json<ProviderModelsBody>,
) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    let saved = cfg.provider(body.id.trim());
    let kind = if body.kind.trim().is_empty() {
        saved
            .map(|p| p.kind)
            .unwrap_or(crate::config::ProviderKind::OpenAiCompatible)
    } else {
        parse_provider_kind(body.kind.trim())?
    };
    if !crate::llm::openai::lists_openai_models(kind) {
        return Err(LibraError::BadRequest(
            "this provider type does not list models over /v1/models".into(),
        ));
    }
    let saved_base = saved.map(|p| p.base_url.as_str()).unwrap_or("");
    let saved_key = saved.map(|p| p.api_key.as_str()).unwrap_or("");
    let mut base = choose(&body.base_url, saved_base);
    if base.is_empty() {
        base = crate::llm::default_base(kind);
    }
    let key = choose(&body.api_key, saved_key);
    let models = crate::llm::openai::list_models(&app.http, &base, &key).await?;
    Ok(Json(json!({ "models": models })))
}

// ----------------------------------------------------------------- memory

#[derive(Deserialize, Default)]
struct MemoryListQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    status: String,
}

async fn list_memories(
    State(app): State<Arc<App>>,
    Query(q): Query<MemoryListQuery>,
) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    let rows = app
        .db
        .list_memories(&q.q, &q.kind, &q.status, &cfg.default_embedding_model)
        .await?;
    let unindexed = rows.iter().filter(|m| m.embedding.is_empty()).count();
    let stale_model = rows
        .iter()
        .filter(|m| {
            !m.embedding.is_empty()
                && !cfg.default_embedding_model.is_empty()
                && m.embedding_model != cfg.default_embedding_model
        })
        .count();
    Ok(Json(json!({
        "memories": rows,
        "stats": {
            "total": rows.len(),
            "unindexed": unindexed,
            "stale_model": stale_model,
            "active_embedding_model": cfg.default_embedding_model,
        }
    })))
}

#[derive(Deserialize)]
struct MemoryCreate {
    #[serde(default = "fact_kind")]
    kind: String,
    #[serde(default)]
    title: String,
    content: String,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    source_chat_id: String,
    #[serde(default)]
    source_message_id: String,
}

fn fact_kind() -> String {
    "fact".into()
}

async fn create_memory(
    State(app): State<Arc<App>>,
    Json(body): Json<MemoryCreate>,
) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    let (title, content) = crate::memory::validate_fact(&body.kind, &body.title, &body.content)?;
    let (embedding, embedding_model) =
        crate::memory::embed_memory(&cfg, &app.http, &title, &content).await?;
    let memory = MemoryRow {
        title,
        content,
        pinned: body.pinned,
        source_chat_id: body.source_chat_id,
        source_message_id: body.source_message_id,
        embedding,
        embedding_model,
        ..MemoryRow::new("fact", cfg.now())
    };
    app.db.save_memory(&memory).await?;
    Ok(Json(json!(memory)))
}

#[derive(Deserialize)]
struct MemoryPatch {
    title: Option<String>,
    content: Option<String>,
    pinned: Option<bool>,
    enabled: Option<bool>,
}

async fn update_memory(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(patch): Json<MemoryPatch>,
) -> LibraResult<Json<Value>> {
    let Some(memory) = app.db.get_memory(&id).await? else {
        return Err(LibraError::NotFound(format!("memory {id}")));
    };
    let (title, content) = crate::memory::validate_text(
        patch.title.as_deref().unwrap_or(&memory.title),
        patch.content.as_deref().unwrap_or(&memory.content),
    )?;
    let text = if title != memory.title || content != memory.content {
        let cfg = app.settings.get();
        let (embedding, embedding_model) =
            crate::memory::embed_memory(&cfg, &app.http, &title, &content).await?;
        Some(MemoryText {
            title,
            content,
            embedding,
            embedding_model,
        })
    } else {
        None
    };
    let updated = app
        .db
        .patch_memory(
            &memory,
            text,
            patch.pinned,
            patch.enabled,
            &app.settings.get().now(),
        )
        .await?;
    match updated {
        Some(row) => Ok(Json(json!(row))),
        None if app.db.get_memory(&id).await?.is_some() => Err(LibraError::BadRequest(
            "This memory changed while you were editing. Reload and try again.".into(),
        )),
        None => Err(LibraError::NotFound(format!("memory {id}"))),
    }
}

async fn get_memory(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> LibraResult<Json<Value>> {
    let Some(memory) = app.db.get_memory(&id).await? else {
        return Err(LibraError::NotFound(format!("memory {id}")));
    };
    Ok(Json(json!(memory)))
}

async fn delete_memory(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> LibraResult<StatusCode> {
    if !app.db.delete_memory(&id).await? {
        return Err(LibraError::NotFound(format!("memory {id}")));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn clear_memories(State(app): State<Arc<App>>) -> LibraResult<Json<Value>> {
    let deleted = app.db.clear_memories().await?;
    Ok(Json(json!({ "deleted": deleted })))
}

async fn reindex_memories(State(app): State<Arc<App>>) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    if cfg.default_embedding_model.trim().is_empty() {
        return Err(LibraError::BadRequest(
            "pick an embedding model in Settings → Answering before re-indexing memory".into(),
        ));
    }
    let rows = app
        .db
        .list_memories("", "", "", &cfg.default_embedding_model)
        .await?;
    let targets: Vec<MemoryRow> = rows
        .into_iter()
        .filter(|m| m.embedding.is_empty() || m.embedding_model != cfg.default_embedding_model)
        .collect();
    let total = targets.len();
    let mut updated = 0usize;
    for memory in targets {
        let (embedding, model) =
            crate::memory::embed_memory(&cfg, &app.http, &memory.title, &memory.content).await?;
        if app.db.reindex_memory(&memory, &embedding, &model).await? {
            updated += 1;
        }
    }
    Ok(Json(
        json!({ "reindexed": updated, "updated": updated, "total": total }),
    ))
}

// ------------------------------------------------------------------- chats

#[derive(Deserialize)]
struct ChatQuery {
    #[serde(default)]
    chat_id: Option<String>,
}

async fn list_chats(State(app): State<Arc<App>>) -> LibraResult<Json<Value>> {
    let chats = app.db.list_chats(100).await?;
    Ok(Json(json!(chats)))
}

async fn create_chat(
    State(app): State<Arc<App>>,
    Query(q): Query<ChatQuery>,
) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    let id = q
        .chat_id
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let chat = app.db.create_chat(&id, &cfg.now()).await?;
    Ok(Json(json!(chat)))
}

async fn get_chat(State(app): State<Arc<App>>, Path(id): Path<String>) -> LibraResult<Json<Value>> {
    let Some(chat) = app.db.get_chat(&id).await? else {
        return Err(LibraError::NotFound(format!("chat {id}")));
    };
    let messages = app.db.get_messages(&id).await?;
    Ok(Json(json!({ "chat": chat, "messages": messages })))
}

async fn delete_chat(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> LibraResult<StatusCode> {
    app.db.delete_chat(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stop_chat(State(app): State<Arc<App>>, Path(id): Path<String>) -> LibraResult<StatusCode> {
    app.pipeline.runs.cancel(&id);
    app.db.mark_stopped(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct LocationBody {
    #[serde(default)]
    latitude: Option<f64>,
    #[serde(default)]
    longitude: Option<f64>,
    #[serde(default)]
    timezone: String,
    #[serde(default)]
    denied: bool,
}

/// The browser's answer to a location request on the ask stream.
async fn provide_location(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(body): Json<LocationBody>,
) -> StatusCode {
    app.pipeline.provide_location(
        &id,
        GeoFix {
            latitude: body.latitude.unwrap_or(f64::NAN),
            longitude: body.longitude.unwrap_or(f64::NAN),
            timezone: body.timezone,
            denied: body.denied,
        },
    );
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct RenameBody {
    title: String,
    #[serde(default)]
    emoji: String,
}

async fn rename_chat(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(body): Json<RenameBody>,
) -> LibraResult<StatusCode> {
    app.db.rename_chat(&id, &body.title, &body.emoji).await?;
    Ok(StatusCode::NO_CONTENT)
}

// --------------------------------------------------------------------- ask

/// Runs the pipeline on its own task and streams events as SSE.
async fn ask(State(app): State<Arc<App>>, Json(body): Json<Value>) -> Response {
    let req: AskRequest = match serde_json::from_value(body) {
        Ok(r) => r,
        Err(e) => return sse_error(&format!("invalid request body: {e}")),
    };
    if req.query.trim().is_empty() {
        return sse_error("query is required");
    }
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
    let pipeline = app.pipeline.clone();
    tokio::spawn(async move {
        pipeline.ask(req, tx.clone()).await;
        drop(tx);
    });
    stream_events(rx)
}

fn sse_error(message: &str) -> Response {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
    let _ = tx.send(Event::Close(Some(message.to_string())));
    stream_events(rx)
}

/// Shared SSE plumbing: pipeline events -> `data: {...}` frames.
fn stream_events(rx: UnboundedReceiver<Event>) -> Response {
    let stream = tokio_stream::wrappers::UnboundedReceiverStream::new(rx).map(|event| {
        let payload = serde_json::to_string(&event.to_json()).unwrap_or_default();
        Ok::<_, Infallible>(SseEvent::default().data(payload))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default().interval(std::time::Duration::from_secs(10)))
        .into_response()
}

// ------------------------------------------------------------------- stocks

#[derive(Deserialize)]
struct StockQuery {
    #[serde(default)]
    range: String,
}

async fn stock_chart(
    State(app): State<Arc<App>>,
    Path(symbol): Path<String>,
    Query(q): Query<StockQuery>,
) -> LibraResult<Json<Value>> {
    let range = if q.range.is_empty() {
        "1d"
    } else {
        q.range.as_str()
    };
    match crate::widgets::stocks::chart(&app.http, &symbol, range).await {
        Ok(body) => Ok(Json(body)),
        Err(crate::widgets::stocks::ChartError::Rejected) => {
            Err(LibraError::BadRequest("unknown symbol or range".into()))
        }
        Err(crate::widgets::stocks::ChartError::Unavailable) => {
            Err(LibraError::NotFound(format!("no chart for {symbol}")))
        }
    }
}

// ------------------------------------------------------------------ upload

async fn upload(State(app): State<Arc<App>>, mut multipart: Multipart) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    let mut chat_id = String::new();
    let mut files: Vec<(String, String, Vec<u8>)> = Vec::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| LibraError::BadRequest(format!("multipart: {e}")))?
    {
        let name = field.name().unwrap_or_default().to_string();
        if name == "chatId" || name == "chat_id" {
            chat_id = field.text().await.unwrap_or_default();
            continue;
        }
        if name != "files" {
            continue;
        }
        let filename = field.file_name().unwrap_or("upload.txt").to_string();
        let bytes = field
            .bytes()
            .await
            .map_err(|e| LibraError::BadRequest(format!("read upload: {e}")))?;
        if bytes.len() > cfg.max_upload_mb * 1024 * 1024 {
            return Err(LibraError::BadRequest(format!(
                "{} is larger than the {max} MB limit",
                filename,
                max = cfg.max_upload_mb
            )));
        }
        files.push((uuid::Uuid::new_v4().to_string(), filename, bytes.to_vec()));
    }

    if chat_id.trim().is_empty() {
        return Err(LibraError::BadRequest("chatId is required".into()));
    }

    let mut out = Vec::new();
    for (file_id, filename, bytes) in files {
        let mime = crate::uploads::image_mime(&bytes).unwrap_or("");
        let kind = if mime.is_empty() { "text" } else { "image" };
        let chunks = app
            .uploads
            .ingest(&chat_id, &file_id, &filename, &bytes)
            .await?;
        out.push(json!({ "id": file_id, "name": filename, "chunks": chunks, "kind": kind, "mime": mime }));
    }
    Ok(Json(json!({ "files": out })))
}

async fn file_content(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> LibraResult<Response> {
    let Some((mime, data)) = app.db.image_content(&id).await? else {
        return Err(LibraError::NotFound(format!("image {id}")));
    };
    let mut response = Response::new(axum::body::Body::from(data));
    if let Ok(value) = HeaderValue::from_str(&mime) {
        response.headers_mut().insert(CONTENT_TYPE, value);
    }
    Ok(response)
}

async fn delete_file(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> LibraResult<StatusCode> {
    if app.db.file_is_referenced(&id).await? {
        return Err(LibraError::BadRequest(
            "that image is already part of the thread history".into(),
        ));
    }
    if !app.db.delete_file(&id).await? {
        return Err(LibraError::NotFound(format!("file {id}")));
    }
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ search

#[derive(Deserialize)]
struct SearchParams {
    q: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    num_results: Option<usize>,
    #[serde(default)]
    country: Option<String>,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    freshness: Option<String>,
    #[serde(default)]
    page: Option<usize>,
}

async fn agent_reach_status(State(app): State<Arc<App>>) -> Json<Value> {
    let cfg = app.settings.get();
    let status = crate::search::agent_reach::availability(&cfg.agent_reach_bin).await;
    Json(json!({ "status": status }))
}

async fn search(
    State(app): State<Arc<App>>,
    Query(p): Query<SearchParams>,
) -> LibraResult<Json<Value>> {
    let kind = SearchKind::parse(p.kind.as_deref().unwrap_or("web"));
    let mut query = SearchQuery {
        query: p.q,
        num_results: p.num_results.unwrap_or(10),
        country: p.country,
        language: p.language,
        freshness: p.freshness,
        page: p.page.map(|p| p as u32),
        ..Default::default()
    };
    let response = app.search.run(kind, &mut query).await;
    Ok(Json(
        serde_json::to_value(response).map_err(LibraError::any)?,
    ))
}

// ------------------------------------------------------- suggestions & co

#[derive(Deserialize)]
struct Q {
    q: String,
}

async fn suggestions(State(app): State<Arc<App>>, Query(p): Query<Q>) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    let items = crate::suggestions::suggestions(&app.http, &cfg, &p.q).await?;
    Ok(Json(json!(items)))
}

#[derive(Deserialize)]
struct DiscoverQuery {
    #[serde(default)]
    topic: Option<String>,
}

async fn discover(State(app): State<Arc<App>>, Query(p): Query<DiscoverQuery>) -> Json<Value> {
    let topic = p.topic.as_deref().unwrap_or("tech");
    Json(crate::discover::articles(&app.search, &app.cache, topic).await)
}

#[derive(Deserialize)]
struct ImageBody {
    prompt: String,
}

async fn generate_image(
    State(app): State<Arc<App>>,
    Json(b): Json<ImageBody>,
) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    let v = crate::media::generate(&app.http, &cfg, &b.prompt).await?;
    Ok(Json(v))
}

// ------------------------------------------------------------------ automator

#[derive(Deserialize)]
struct RunsQuery {
    #[serde(default)]
    limit: Option<i64>,
}

async fn list_jobs(State(app): State<Arc<App>>) -> LibraResult<Json<Value>> {
    Ok(Json(json!(app.db.list_jobs().await?)))
}

#[derive(Deserialize)]
struct JobIdea {
    text: String,
}

/// Turn one sentence into a job and store it, switched on. The helper only drafts, so
/// the schedule and timezone go through exactly the checks the hand-written form gets.
async fn job_from_text(
    State(app): State<Arc<App>>,
    Json(body): Json<JobIdea>,
) -> LibraResult<Json<Value>> {
    let plan = crate::automator::plan(&app, &body.text).await?;
    let job = checked_job(&app, plan.job, None)?;
    app.db.save_job(&job).await?;
    Ok(Json(
        json!({ "job": job, "why": plan.why, "notes": plan.notes }),
    ))
}

/// What the Settings form sends for both Telegram helpers: either value may be blank, in
/// which case the saved one is used, so saving the token once is enough.
#[derive(Deserialize)]
struct TelegramBody {
    #[serde(default)]
    bot_token: String,
    #[serde(default)]
    chat_id: String,
}

fn choose(sent: &str, saved: &str) -> String {
    let sent = sent.trim();
    if sent.is_empty() {
        saved.trim().to_string()
    } else {
        sent.to_string()
    }
}

/// The chats that have written to this bot, newest first. Telegram gives no way to look a
/// chat ID up by hand, so the form asks the bot instead.
async fn telegram_chats(
    State(app): State<Arc<App>>,
    Json(body): Json<TelegramBody>,
) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    let token = choose(&body.bot_token, &cfg.telegram_bot_token);
    let chats = crate::notify::chats(&app.http, &cfg.telegram_api_url, &token).await?;
    Ok(Json(json!({ "chats": chats })))
}

/// One message to the chat, so a saved token is known to work before a job depends on it.
async fn telegram_test(
    State(app): State<Arc<App>>,
    Json(body): Json<TelegramBody>,
) -> LibraResult<Json<Value>> {
    let cfg = app.settings.get();
    let token = choose(&body.bot_token, &cfg.telegram_bot_token);
    let chat = choose(&body.chat_id, &cfg.telegram_chat_id);
    crate::notify::send(
        &app.http,
        &cfg.telegram_api_url,
        &token,
        &chat,
        "Libra can reach you here.",
    )
    .await?;
    Ok(Json(json!({ "sent": true })))
}

async fn get_job(State(app): State<Arc<App>>, Path(id): Path<String>) -> LibraResult<Json<Value>> {
    let job = app
        .db
        .get_job(&id)
        .await?
        .ok_or_else(|| LibraError::NotFound(format!("job {id}")))?;
    Ok(Json(json!(job)))
}

async fn create_job(
    State(app): State<Arc<App>>,
    Json(body): Json<Job>,
) -> LibraResult<Json<Value>> {
    let job = checked_job(&app, body, None)?;
    app.db.save_job(&job).await?;
    Ok(Json(json!(job)))
}

async fn update_job(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(body): Json<Job>,
) -> LibraResult<Json<Value>> {
    let existing = app
        .db
        .get_job(&id)
        .await?
        .ok_or_else(|| LibraError::NotFound(format!("job {id}")))?;
    let job = checked_job(&app, body, Some(&existing))?;
    app.db.save_job(&job).await?;
    Ok(Json(json!(job)))
}

async fn delete_job(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> LibraResult<StatusCode> {
    if !app.db.delete_job(&id).await? {
        return Err(LibraError::NotFound(format!("job {id}")));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Start a job outside its schedule. The run lands in the same history as a timed one.
async fn run_job(State(app): State<Arc<App>>, Path(id): Path<String>) -> LibraResult<Json<Value>> {
    let job = app
        .db
        .get_job(&id)
        .await?
        .ok_or_else(|| LibraError::NotFound(format!("job {id}")))?;
    let run_id = crate::automator::run_now(&app, &job).await?;
    Ok(Json(json!({ "runId": run_id })))
}

async fn list_job_runs(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(q): Query<RunsQuery>,
) -> LibraResult<Json<Value>> {
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    Ok(Json(json!(app.db.list_job_runs(&id, limit).await?)))
}

/// Fill in what the form leaves out, and refuse a job that could never run — a typo in
/// the schedule should be a 400, not a silent never-fires.
fn checked_notify_url(raw: &str) -> LibraResult<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(String::new());
    }
    crate::fetch::public_http_url(raw)
        .ok_or_else(|| LibraError::BadRequest("notify_url must be a public http(s) URL".into()))
}

fn checked_job(app: &Arc<App>, body: Job, existing: Option<&Job>) -> LibraResult<Job> {
    let cfg = app.settings.get();
    let id = if !body.id.trim().is_empty() {
        body.id.trim().to_string()
    } else {
        existing
            .map(|j| j.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
    };
    let name = body.name.trim().to_string();
    if name.is_empty() {
        return Err(LibraError::BadRequest("a job needs a name".into()));
    }
    if !matches!(body.kind.as_str(), "command" | "prompt") {
        return Err(LibraError::BadRequest(
            "kind is either command or prompt".into(),
        ));
    }
    let (what, needs) = if body.kind == "prompt" {
        (&body.prompt, "a prompt job needs a question")
    } else {
        (&body.command, "a command job needs something to run")
    };
    if what.trim().is_empty() {
        return Err(LibraError::BadRequest(needs.into()));
    }
    let timezone = body.timezone.trim().to_string();
    if !timezone.is_empty() && timezone.parse::<chrono_tz::Tz>().is_err() {
        return Err(LibraError::BadRequest(format!(
            "'{timezone}' is not a timezone I recognise — try 'Europe/London', or leave it blank for the server's own"
        )));
    }
    let cron = crate::automator::normalize_cron(&body.cron)?;
    let next_run_at = crate::automator::next_run(&cron, &timezone, chrono::Utc::now())
        .ok_or_else(|| LibraError::BadRequest(format!("'{cron}' never fires")))?;
    Ok(Job {
        id,
        name,
        kind: body.kind.clone(),
        cron,
        timezone,
        enabled: body.enabled,
        image: body.image.trim().to_string(),
        command: body.command.clone(),
        prompt: body.prompt.clone(),
        memory: body.memory.trim().to_string(),
        // A schedule may not hold the machine hostage; microsandbox caps the VM anyway, and
        // a prompt job has a floor of its own because a search-backed answer takes minutes.
        max_duration_secs: crate::automator::clamp_duration(&body.kind, body.max_duration_secs),
        notify_url: checked_notify_url(&body.notify_url)?,
        // Editing a job must not reset its history or pretend it is new.
        created_at: existing
            .map(|j| j.created_at.clone())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| cfg.now()),
        next_run_at,
        last_run_at: existing.map(|j| j.last_run_at.clone()).unwrap_or_default(),
        last_status: existing.map(|j| j.last_status.clone()).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Cache;
    use crate::config::{Config, SettingsHandle};
    use crate::db::Db;
    use axum::body::Body;
    use axum::http::Request as HttpRequest;
    use tower::ServiceExt;

    fn header(v: &str) -> HeaderValue {
        HeaderValue::from_str(v).unwrap()
    }

    async fn test_app(max_upload_mb: usize) -> Arc<App> {
        let mut cfg = Config::defaults(&std::env::temp_dir());
        cfg.max_upload_mb = max_upload_mb;
        let db_path =
            std::env::temp_dir().join(format!("libra-api-{}.sqlite", uuid::Uuid::new_v4()));
        let db = Arc::new(Db::connect(db_path.to_str().unwrap()).await.unwrap());
        let cache = Cache::new("redis://127.0.0.1:6379", false).await;
        Arc::new(App::new(SettingsHandle::new(cfg), db, cache).unwrap())
    }

    async fn local_model_app() -> (Arc<App>, tokio::net::TcpListener) {
        let app = test_app(25).await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = (*app.settings.get()).clone();
        cfg.providers.push(crate::config::Provider {
            id: "test".into(),
            name: "Test".into(),
            kind: crate::config::ProviderKind::OpenAiCompatible,
            base_url: format!("http://{}/v1", listener.local_addr().unwrap()),
            api_key: String::new(),
            models: vec!["answer".into(), "light".into()],
            embedding_models: vec!["embed".into()],
        });
        cfg.default_model = "test/answer".into();
        cfg.default_light_model = "test/light".into();
        cfg.default_embedding_model = "test/embed".into();
        app.settings.set(cfg);
        (app, listener)
    }

    // Exercise real asks, SSE, JSON calls and embeddings against a loopback provider.
    // Only the model's decisions are scripted; the provider records what each stage saw.
    async fn memory_app(
        decide: fn(&Value) -> Value,
    ) -> (Arc<App>, std::sync::mpsc::Receiver<Value>) {
        let (app, listener) = local_model_app().await;
        let (record, calls) = std::sync::mpsc::channel();
        let db = app.db.clone();
        let chat = move |Json(mut req): Json<Value>| {
            let db = db.clone();
            let record = record.clone();
            async move {
                let system = req["messages"][0]["content"].as_str().unwrap();
                let content = if system.starts_with(crate::prompts::EXTRACT_MEMORY_SYSTEM) {
                    let input: Value =
                        serde_json::from_str(req["messages"][1]["content"].as_str().unwrap())
                            .unwrap();
                    req["status"] = json!(db.get_chat("c").await.unwrap().unwrap().status);
                    req["input"] = input;
                    decide(&req["input"]).to_string()
                } else {
                    "{}".into() // classify without search, no widgets or suggestions
                };
                let streaming = req["stream"] == true;
                let _ = record.send(req);
                if streaming {
                    return "data: {\"choices\":[{\"delta\":{\"content\":\"Sure.\"}}]}\n\ndata: [DONE]\n\n".into_response();
                }
                Json(json!({"choices":[{"message":{"content":content}}]})).into_response()
            }
        };
        let embed = |Json(req): Json<Value>| async move {
            let vector = if req["input"][0].as_str().unwrap().contains("French") {
                [0.0, 1.0]
            } else {
                [1.0, 0.0]
            };
            Json(json!({"data":[{"embedding":vector}]}))
        };
        let provider = Router::new()
            .route("/v1/chat/completions", post(chat))
            .route("/v1/embeddings", post(embed));
        tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
        (app, calls)
    }

    async fn memory_ask(app: &Arc<App>, query: &str, use_memory: Option<bool>) -> String {
        ask_stream(
            app,
            json!({"id":"c", "query":query, "use_memory":use_memory}),
        )
        .await
    }

    async fn ask_stream(app: &Arc<App>, body: Value) -> String {
        let req = HttpRequest::builder()
            .method("POST")
            .uri("/api/ask")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = router(app.clone()).oneshot(req).await.unwrap();
        let body = axum::body::to_bytes(res.into_body(), 64 * 1024)
            .await
            .unwrap();
        let stream = String::from_utf8(body.to_vec()).unwrap();
        assert!(
            stream.contains("Sure.") && stream.contains(r#""type":"e""#),
            "{stream}"
        );
        stream
    }

    #[tokio::test]
    async fn memory_turns_save_update_and_recall_before_close() {
        let (app, calls) = memory_app(|input| match input["query"].as_str().unwrap() {
            "Always reply in French." => json!({"memories":[
                {"action":"save","title":"Reply language","content":"Prefers French."}
            ]}),
            "Switch to English from now on." => json!({"memories":[
                {"action":"update","id":input["existing"][0]["id"],"title":"Response language","content":"Prefers English."}
            ]}),
            _ => json!({"memories":[]}),
        }).await;
        memory_ask(&app, "Always reply in French.", None).await;
        let first = app.db.enabled_memories().await.unwrap().pop().unwrap();
        assert_eq!(first.kind, "auto");
        assert_eq!(first.content, "Prefers French.");
        assert_eq!(first.embedding, [0.0, 1.0]);
        assert_eq!(first.source_chat_id, "c");
        assert_eq!(
            first.source_message_id,
            app.db.get_messages("c").await.unwrap()[1].id
        );

        memory_ask(&app, "Switch to English from now on.", None).await;
        let rows = app.db.enabled_memories().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, first.id);
        assert_eq!(rows[0].created_at, first.created_at);
        assert_ne!(rows[0].source_message_id, first.source_message_id);
        assert_eq!(rows[0].content, "Prefers English.");
        assert_eq!(rows[0].embedding, [1.0, 0.0]);
        let extractions: Vec<_> = calls
            .try_iter()
            .filter(|r| r.get("input").is_some())
            .collect();
        assert_eq!(extractions.len(), 2);
        assert!(
            extractions
                .iter()
                .all(|r| r["status"] == "done" && r["model"] == "light")
        );
        assert_eq!(
            extractions[1]["input"]["existing"],
            json!([{
                "id":first.id, "kind":"auto", "title":first.title, "content":first.content
            }])
        );

        let stream = memory_ask(&app, "Which language do I prefer?", None).await;
        assert!(stream.contains("Prefers English."));
        let requests: Vec<_> = calls.try_iter().collect();
        for req in &requests {
            if req["stream"] == false && req.get("input").is_none() {
                assert!(!req["messages"].to_string().contains("Prefers English."));
            }
        }
        let writer = requests.iter().find(|r| r["stream"] == true).unwrap();
        let prompt = writer["messages"][1]["content"].as_str().unwrap();
        assert!(prompt.contains("[M1]") && prompt.contains("Prefers English."));
        memory_ask(&app, "What is the capital of Spain?", None).await;
        assert_eq!(app.db.enabled_memories().await.unwrap().len(), 1);
        app.db.delete_chat("c").await.unwrap();
        let row = app.db.get_memory(&first.id).await.unwrap().unwrap();
        assert!(row.source_chat_id.is_empty() && row.source_message_id.is_empty());
    }

    #[tokio::test]
    async fn memory_opt_out_and_secrets_skip_the_extractor() {
        let (app, calls) = memory_app(|_| {
            json!({"memories":[
                {"action":"save","title":"Units","content":"Prefers metric."}
            ]})
        })
        .await;
        memory_ask(&app, "I prefer metric.", Some(false)).await;
        memory_ask(&app, "My password=notarealcredential", None).await;
        let mut cfg = (*app.settings.get()).clone();
        cfg.memory_enabled = false;
        app.settings.set(cfg);
        memory_ask(&app, "I prefer metric.", Some(true)).await;
        assert!(!calls.try_iter().any(|r| r.get("input").is_some()));
        assert!(app.db.enabled_memories().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn document_turn_skips_memory_recall_and_extraction_even_when_requested() {
        let (app, calls) = memory_app(
            |_| json!({"memories":[{"action":"save","title":"Units","content":"Prefers metric."}]}),
        )
        .await;
        let mut pinned = MemoryRow::new("fact", "t1".into());
        pinned.pinned = true;
        pinned.content = "Prefers concise replies.".into();
        app.db.save_memory(&pinned).await.unwrap();
        app.uploads
            .ingest("c", "doc", "notes.txt", b"Document-only context.")
            .await
            .unwrap();
        let stream = ask_stream(&app, json!({
            "id":"c", "query":"I prefer metric. Summarize my notes.", "files":["doc"], "use_memory":true
        })).await;
        assert!(!stream.contains(&pinned.content));
        let requests: Vec<_> = calls.try_iter().collect();
        let writer = requests.iter().find(|r| r["stream"] == true).unwrap();
        let prompt = writer["messages"].to_string();
        assert!(prompt.contains("Document-only context."));
        assert!(!prompt.contains(&pinned.content));
        assert!(requests.iter().all(|r| r.get("input").is_none()));
        let rows = app.db.enabled_memories().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].content, pinned.content);
    }

    #[tokio::test]
    async fn memory_semantic_update_keeps_manual_origin_and_can_be_deleted() {
        let (app, _calls) = memory_app(|_| {
            json!({"memories":[
                {"action":"save","title":"Reply language","content":"Prefers French."}
            ]})
        })
        .await;
        let body = serde_json::from_value(json!({
            "title":"Communication", "content":"Usually wants French.", "pinned":true
        }))
        .unwrap();
        let Json(manual) = create_memory(State(app.clone()), Json(body)).await.unwrap();
        memory_ask(&app, "Always reply in French.", None).await;
        let rows = app.db.enabled_memories().await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, manual["id"]);
        assert_eq!(rows[0].kind, "fact");
        assert_eq!(rows[0].content, "Prefers French.");
        assert!(rows[0].pinned);
        let status = delete_memory(State(app.clone()), Path(rows[0].id.clone()))
            .await
            .unwrap();
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(app.db.enabled_memories().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn memory_clear_wins_over_pending_reindex_and_patch() {
        let (app, listener) = local_model_app().await;
        let db = app.db.clone();
        // Clear after the handler reads the row, before the embedding response arrives.
        let embed = move || {
            let db = db.clone();
            async move {
                assert_eq!(db.clear_memories().await.unwrap(), 1);
                Json(json!({"data":[{"embedding":[1.0, 0.0]}]}))
            }
        };
        let provider = Router::new().route("/v1/embeddings", post(embed));
        tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
        let mut row = MemoryRow::new("auto", "t1".into());
        row.content = "Prefers metric.".into();
        app.db.save_memory(&row).await.unwrap();
        let Json(stats) = reindex_memories(State(app.clone())).await.unwrap();
        assert_eq!(stats, json!({"total":1, "updated":0, "reindexed":0}));
        assert!(app.db.get_memory(&row.id).await.unwrap().is_none());

        app.db.save_memory(&row).await.unwrap();
        let patch = serde_json::from_value(json!({"content":"Prefers imperial units."})).unwrap();
        let result = update_memory(State(app.clone()), Path(row.id.clone()), Json(patch)).await;
        assert!(matches!(result, Err(LibraError::NotFound(_))));
        assert!(app.db.get_memory(&row.id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn memory_create_and_edit_refuse_split_credential_labels() {
        let app = test_app(25).await;
        let draft = json!({"title":"Password","content":"notarealcredential"});
        let body = serde_json::from_value(draft.clone()).unwrap();
        assert!(matches!(
            create_memory(State(app.clone()), Json(body)).await,
            Err(LibraError::BadRequest(_))
        ));
        let mut row = MemoryRow::new("auto", "t1".into());
        row.content = "Uses Linux.".into();
        app.db.save_memory(&row).await.unwrap();
        let patch = serde_json::from_value(draft).unwrap();
        let result = update_memory(State(app.clone()), Path(row.id.clone()), Json(patch)).await;
        assert!(matches!(result, Err(LibraError::BadRequest(_))));
        assert_eq!(
            app.db.get_memory(&row.id).await.unwrap().unwrap().content,
            row.content
        );
    }

    #[tokio::test]
    async fn memory_api_preserves_origin_and_user_controls() {
        let (app, _calls) = memory_app(|_| {
            json!({"memories":[
                {"action":"save","title":" reply LANGUAGE ","content":"Prefers French."}
            ]})
        })
        .await;
        let mut cfg = (*app.settings.get()).clone();
        cfg.default_embedding_model.clear();
        app.settings.set(cfg.clone());
        memory_ask(&app, "Always reply in French.", None).await;
        let Json(list) = list_memories(State(app.clone()), Query(MemoryListQuery::default()))
            .await
            .unwrap();
        assert_eq!(list["stats"]["unindexed"], 1);
        let id = list["memories"][0]["id"].as_str().unwrap().to_string();
        let patch = serde_json::from_value(json!({
            "title":"Reply language","content":"Prefers English.","enabled":false,"pinned":true
        }))
        .unwrap();
        let Json(edited) = update_memory(State(app.clone()), Path(id.clone()), Json(patch))
            .await
            .unwrap();
        assert_eq!(edited["kind"], "auto");
        assert_eq!(
            app.db.get_memory(&id).await.unwrap().unwrap().content,
            "Prefers English."
        );
        memory_ask(&app, "Always reply in French.", None).await;
        let paused = app.db.list_memories("", "", "", "").await.unwrap();
        assert_eq!(paused.len(), 1);
        assert_eq!(paused[0].id, id);
        assert_eq!(paused[0].content, "Prefers French.");
        assert!(paused[0].pinned && !paused[0].enabled);
        assert!(app.db.enabled_memories().await.unwrap().is_empty());

        cfg.default_embedding_model = "test/embed".into();
        app.settings.set(cfg);
        let Json(stats) = reindex_memories(State(app.clone())).await.unwrap();
        assert_eq!(stats["reindexed"], 1);
        assert_eq!(
            app.db.get_memory(&id).await.unwrap().unwrap().embedding,
            [0.0, 1.0]
        );
        let body = serde_json::from_value(json!({"content":"Uses Linux."})).unwrap();
        let Json(manual) = create_memory(State(app.clone()), Json(body)).await.unwrap();
        assert_eq!(manual["kind"], "fact");
        let Json(stats) = clear_memories(State(app.clone())).await.unwrap();
        assert_eq!(stats["deleted"], 2);
        assert!(
            app.db
                .list_memories("", "", "", "")
                .await
                .unwrap()
                .is_empty()
        );
    }

    /// One `chatId` field and one `files` field, like the upload form posts.
    fn multipart_body(filename: &str, content: &[u8]) -> Vec<u8> {
        const BOUNDARY: &str = "----libratest";
        let mut body = Vec::new();
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"chatId\"\r\n\r\nchat-1\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(content);
        body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        body
    }

    fn upload_request(body: Vec<u8>) -> HttpRequest<Body> {
        HttpRequest::builder()
            .method("POST")
            .uri("/api/upload")
            .header(
                "content-type",
                "multipart/form-data; boundary=----libratest",
            )
            .body(Body::from(body))
            .unwrap()
    }

    #[tokio::test]
    async fn a_three_megabyte_upload_reaches_the_handler() {
        // axum's own body cap is 2,097,152 bytes and it sat in front of MAX_UPLOAD_MB,
        // so a 3 MB file failed while the body was read. A file the handler actually
        // read ends up in ingest, which without a configured provider answers 412.
        let app = test_app(25).await;
        let content = vec![b'a'; 3 * 1024 * 1024];
        let body = multipart_body("notes.txt", &content);
        let res = router(app).oneshot(upload_request(body)).await.unwrap();
        assert_eq!(
            res.status(),
            StatusCode::PRECONDITION_FAILED,
            "a 3 MB upload never reached the handler; axum's 2 MB body cap stopped it"
        );
    }

    #[tokio::test]
    async fn an_upload_over_the_configured_limit_is_rejected() {
        // The route cap must follow MAX_UPLOAD_MB, not just be disabled.
        let app = test_app(1).await;
        let content = vec![b'a'; 2 * 1024 * 1024];
        let body = multipart_body("notes.txt", &content);
        let res = router(app).oneshot(upload_request(body)).await.unwrap();
        assert_eq!(
            res.status(),
            StatusCode::BAD_REQUEST,
            "a 2 MB upload was not stopped by MAX_UPLOAD_MB=1"
        );
    }

    #[tokio::test]
    async fn other_routes_keep_axums_default_cap() {
        // Raising the cap must be scoped to /api/upload.
        let app = test_app(25).await;
        let request = HttpRequest::builder()
            .method("PUT")
            .uri("/api/settings")
            .header("content-type", "application/json")
            .body(Body::from(vec![b'\"'; 3 * 1024 * 1024]))
            .unwrap();
        let res = router(app).oneshot(request).await.unwrap();
        assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[test]
    fn a_bearer_token_is_required_to_match() {
        assert!(token_matches(Some(&header("Bearer secret")), "secret"));
        assert!(token_matches(Some(&header("bearer secret")), "secret"));
        assert!(token_matches(Some(&header("secret")), "secret"));
        assert!(!token_matches(Some(&header("Bearer wrong")), "secret"));
        assert!(!token_matches(Some(&header("secret")), ""));
        assert!(!token_matches(None, "secret"));
    }

    #[test]
    fn notify_urls_must_be_public_before_a_job_is_saved() {
        for url in [
            "http://127.0.0.1:9999/",
            "http://192.168.1.20/",
            "http://169.254.169.254/latest/meta-data/",
        ] {
            let err = checked_notify_url(url).unwrap_err().to_string();
            assert!(
                err.contains("notify_url") && err.contains("public"),
                "{err}"
            );
        }
        assert_eq!(checked_notify_url("").unwrap(), "");
        assert_eq!(
            checked_notify_url("https://example.com/hook").unwrap(),
            "https://example.com/hook"
        );
    }

    async fn serve_provider_models(body: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = vec![0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}/v1")
    }

    #[tokio::test]
    async fn provider_models_proxies_a_mocked_openai_list() {
        let base = serve_provider_models(
            r#"{"object":"list","data":[{"id":"mock-chat"},{"id":"mock-embed"},{"id":"vendor/42"}]}"#,
        )
        .await;
        let app = test_app(25).await;
        let payload = json!({
            "type": "open_ai_compatible",
            "base_url": base,
            "api_key": "secret-should-not-come-back"
        });
        let request = HttpRequest::builder()
            .method("POST")
            .uri("/api/providers/models")
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap();
        let res = router(app).oneshot(request).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value,
            json!({"models": ["mock-chat", "mock-embed", "vendor/42"]})
        );
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            !text.contains("secret-should-not-come-back"),
            "the proxy must not echo the API key: {text}"
        );
    }

    fn sse_blocks(stream: &str) -> Vec<Value> {
        stream
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .filter_map(|payload| serde_json::from_str::<Value>(payload).ok())
            .filter(|event| event["type"] == "b")
            .map(|event| event["block"].clone())
            .collect()
    }

    fn source_titles(block: &Value) -> Vec<String> {
        block["data"]["web"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|hit| hit["title"].as_str().map(str::to_string))
            .collect()
    }

    async fn search_test_app() -> Arc<App> {
        let (app, model) = local_model_app().await;
        let search = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let search_addr = search.local_addr().unwrap();
        let hits = json!({
            "results": [
                {"title": "Alpha", "url": "https://example.com/a", "content": "alpha"},
                {"title": "Beta", "url": "https://example.com/b", "content": "beta"},
                {"title": "Gamma", "url": "https://example.com/c", "content": "gamma"},
                {"title": "Delta", "url": "https://example.com/d", "content": "delta"}
            ]
        });
        let search_app = Router::new()
            .route(
                "/empty/search",
                get(|| async { Json(json!({"results":[]})) }),
            )
            .route(
                "/fail/search",
                get(|| async { (StatusCode::BAD_GATEWAY, "private diagnostic") }),
            )
            .route(
                "/search",
                get(move || {
                    let hits = hits.clone();
                    async move { Json(hits) }
                }),
            );
        tokio::spawn(async move { axum::serve(search, search_app).await.unwrap() });

        let chat = |Json(req): Json<Value>| async move {
            let system = req["messages"][0]["content"].as_str().unwrap_or("");
            let user = req["messages"]
                .as_array()
                .and_then(|m| m.last())
                .and_then(|m| m["content"].as_str())
                .unwrap_or("");
            let content = if system.contains("categorizing user questions") {
                json!({
                    "type": "normal",
                    "need_web_search": true,
                    "needs_image_results": false,
                    "needs_video_results": false
                })
                .to_string()
            } else if system.contains("widget selection") {
                json!({"widgets": [], "needs_location": false}).to_string()
            } else if system.contains("plan web searches") {
                if user.contains("Round 2") {
                    json!({"queries": [], "enough": true, "note": "enough"}).to_string()
                } else {
                    json!({"queries": ["balance search"], "enough": false, "note": "look it up"})
                        .to_string()
                }
            } else if system.contains("drop search results") {
                json!({"keep": [1, 2, 3]}).to_string()
            } else if system.contains("relevance judge") {
                json!({"selected": [3, 1, 2]}).to_string()
            } else if system.contains("short, descriptive titles") {
                json!({"title": "Balance search", "emoji": "🔎"}).to_string()
            } else {
                json!({"questions": []}).to_string()
            };
            if req["stream"] == true {
                let payload = if system.contains("plan web searches")
                    || system.contains("drop search results")
                    || system.contains("relevance judge")
                {
                    content
                } else {
                    "Cited sources.".into()
                };
                let delta = json!({"choices":[{"delta":{"content": payload}}]});
                format!("data: {delta}\n\ndata: [DONE]\n\n").into_response()
            } else {
                Json(json!({"choices":[{"message":{"content": content}}]})).into_response()
            }
        };
        let provider = Router::new().route("/v1/chat/completions", post(chat));
        tokio::spawn(async move { axum::serve(model, provider).await.unwrap() });

        let mut cfg = (*app.settings.get()).clone();
        cfg.searxng_url = format!("http://{search_addr}");
        cfg.agent_reach_bin = "/nonexistent/libra-test-agent-reach".into();
        cfg.enabled_providers = vec!["agent-reach".into(), "searxng".into()];
        cfg.search_order_web = cfg.enabled_providers.clone();
        cfg.search_order_news = vec!["searxng".into()];
        cfg.enable_fresh_search = false;
        cfg.enable_image_search = false;
        cfg.enable_video_search = false;
        cfg.read_pages = false;
        cfg.memory_enabled = false;
        cfg.search_cache_ttl_secs = 0;
        app.settings.set(cfg);
        app
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn agent_reach_timeout_hands_the_same_search_to_the_next_provider() {
        use std::os::unix::fs::PermissionsExt;
        let app = search_test_app().await;
        let dir = tempfile::tempdir().unwrap();
        let cli = dir.path().join("agent-reach");
        std::fs::write(&cli, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut cfg = (*app.settings.get()).clone();
        cfg.agent_reach_bin = cli.to_string_lossy().into();
        cfg.request_timeout_secs = 1;
        app.settings.set(cfg);
        let mut query = SearchQuery {
            query: "public pages".into(),
            num_results: 4,
            ..Default::default()
        };
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            app.search.run(SearchKind::Web, &mut query),
        )
        .await
        .unwrap();
        assert_eq!(response.provider, "searxng");
        assert_eq!(response.results.len(), 4);
        assert!(response.results.iter().all(|r| r.channel.is_none()));
    }

    #[tokio::test]
    async fn retrieval_terminal_is_streamed_once_and_restored_without_fake_references() {
        let app = search_test_app().await;
        let base = app.settings.get();
        for (state, path, query) in [
            ("empty", "/empty", "No matches"),
            ("failed", "/fail", "Server down"),
            ("unavailable", "", "No eligible providers"),
            (
                "unreadable",
                "/empty",
                "Read https://libra-test.invalid/missing",
            ),
        ] {
            let mut cfg = (*base).clone();
            if state == "unavailable" {
                cfg.enabled_providers = vec!["agent-reach".into()];
            }
            cfg.read_pages = state == "unreadable";
            cfg.searxng_url.push_str(path);
            app.settings.set(cfg);
            let req = HttpRequest::builder()
                .method("POST")
                .uri("/api/ask")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"id":state,"query":query,"depth":"fast","use_memory":false}).to_string(),
                ))
                .unwrap();
            let res = router(app.clone()).oneshot(req).await.unwrap();
            let body = axum::body::to_bytes(res.into_body(), 256 * 1024)
                .await
                .unwrap();
            let stream = std::str::from_utf8(&body).unwrap();
            assert!(!stream.contains("private diagnostic") && !stream.contains("nonexistent"));
            let blocks = sse_blocks(stream);
            let refs: Vec<_> = blocks
                .iter()
                .filter(|b| b["type"] == "references")
                .collect();
            assert_eq!(refs.len(), 1);
            assert_eq!(refs[0]["data"]["terminal"], state);
            assert_eq!(refs[0]["data"]["web"], json!([]));
            if state == "unreadable" {
                assert_eq!(
                    refs[0]["data"]["links"][0]["url"],
                    "https://libra-test.invalid/missing"
                );
            }
            let stored = app.db.get_messages(state).await.unwrap();
            let reply = stored.iter().find(|m| m.role == "assistant").unwrap();
            assert_eq!(reply.status, "done");
            assert!(reply.content.is_empty());
            assert_eq!(&reply.blocks.last().unwrap().to_value(), refs[0]);
        }
    }

    #[tokio::test]
    async fn web_search_streams_source_snapshots_before_references() {
        let app = search_test_app().await;

        let req = HttpRequest::builder()
            .method("POST")
            .uri("/api/ask")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"id":"search-live", "query":"What is a balance search?", "depth":"balance", "use_memory": false})
                    .to_string(),
            ))
            .unwrap();
        let res = router(app.clone()).oneshot(req).await.unwrap();
        let body = axum::body::to_bytes(res.into_body(), 256 * 1024)
            .await
            .unwrap();
        let stream = String::from_utf8(body.to_vec()).unwrap();
        assert!(stream.contains(r#""type":"e""#), "{stream}");

        let blocks = sse_blocks(&stream);
        let sources_at = blocks
            .iter()
            .position(|b| b["type"] == "sources")
            .expect("a sources snapshot should stream during retrieval");
        let refs_at = blocks
            .iter()
            .position(|b| b["type"] == "references")
            .expect("the final references block must still be emitted");
        assert!(
            sources_at < refs_at,
            "preview must arrive before references: {blocks:?}"
        );
        let first = source_titles(&blocks[sources_at]);
        assert!(
            first.iter().any(|title| title == "Alpha"),
            "first snapshot should carry search hits: {first:?}"
        );
        let filtered = blocks
            .iter()
            .find(|b| b["type"] == "sources" && b["data"]["step"] == "filter")
            .map(source_titles)
            .expect("filter should replace the candidate list");
        assert_eq!(filtered, vec!["Alpha", "Beta", "Gamma"]);
        let ranked = blocks
            .iter()
            .rev()
            .find(|b| b["type"] == "sources" && b["data"]["step"] == "rerank")
            .map(source_titles)
            .expect("rerank should stream the ordered list before reading");
        assert_eq!(ranked, vec!["Gamma", "Alpha", "Beta"]);
        let refs = source_titles(&blocks[refs_at]);
        assert_eq!(refs, ranked);
        assert_eq!(blocks[refs_at]["data"]["web"][1]["provider"], "searxng");
        assert!(blocks[refs_at]["data"]["web"][1]["channel"].is_null());
        assert!(!stream.contains("nonexistent"));

        let stored = app.db.get_messages("search-live").await.unwrap();
        let assistant = stored.iter().find(|m| m.role == "assistant").unwrap();
        let stored_types: Vec<_> = assistant
            .blocks
            .iter()
            .map(|b| match b.block_type {
                crate::blocks::BlockType::Sources => "sources",
                crate::blocks::BlockType::References => "references",
                _ => "other",
            })
            .collect();
        assert!(stored_types.contains(&"sources"), "{stored_types:?}");
        assert!(stored_types.contains(&"references"), "{stored_types:?}");
        let stored_refs = assistant
            .blocks
            .iter()
            .find(|b| b.block_type == crate::blocks::BlockType::References)
            .unwrap();
        assert_eq!(
            source_titles(&stored_refs.to_value()),
            vec!["Gamma", "Alpha", "Beta"]
        );
    }

    #[tokio::test]
    async fn provider_models_rejects_anthropic() {
        let app = test_app(25).await;
        let request = HttpRequest::builder()
            .method("POST")
            .uri("/api/providers/models")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"type": "anthropic", "base_url": "https://api.anthropic.com"}).to_string(),
            ))
            .unwrap();
        let res = router(app).oneshot(request).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }
}
