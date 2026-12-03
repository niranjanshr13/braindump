//! BrainDump: a dump becomes an ordered set of filed tasks, exactly
//! one is ever on the surface, the rest stay a hidden reserve count.
//! The model runs locally through Lemonade by AMD, so the dump never
//! leaves the machine.
//!
//! Routes:
//!   GET  /api/v1/health
//!   GET  /api/v1/focus
//!   POST /api/v1/tasks            {title?, dump?, first_micro_step?,
//!                                  estimated_minutes?, energy_required?}
//!   POST /api/v1/tasks/image      {image (data URI or base64),
//!                                  image_base64?, media_type?}
//!   POST /api/v1/tasks/{id}/derive
//!   POST /api/v1/tasks/{id}/complete
//!   POST /api/v1/tasks/{id}/skip?mode=reserve|archive
//!
//! Photo intake: the image is transcribed verbatim by a local vision
//! model (Lemonade again), and the transcription enters the exact
//! same dump path as typed text — same extraction contract, same
//! guards. A photo with no readable tasks files nothing.
//!
//! Identity seam: the X-Phone-Number header names the caller;
//! absent, the caller is "demo".
//!
//! Context: {available_minutes, energy, time_of_day} — time_of_day
//! comes from the local clock and the other two from optional
//! headers X-Available-Minutes and X-Energy (defaults 30 / medium).
//!
//! CLI:
//!   braindump                    serve (default, PORT env or 8080)
//!   braindump demo "dump text"   one-shot triage, prints the
//!                                        ordered list and the one
//!                                        next step

mod llm;
mod store;
mod triage;

use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::{get, post},
    Json, Router,
};
use base64::Engine;
use llm::LlmConfig;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use store::{Store, TaskStatus};
use triage::TaskDraft;

struct AppState {
    store: Mutex<Store>,
    llm: LlmConfig,
}

fn user_id(headers: &HeaderMap) -> String {
    headers
        .get("x-phone-number")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "demo".to_string())
}

fn context_from(headers: &HeaderMap) -> Value {
    let minutes: i64 = headers
        .get("x-available-minutes")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse().ok())
        .filter(|m: &i64| *m > 0)
        .unwrap_or(30);
    let energy = headers
        .get("x-energy")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_lowercase())
        .filter(|s| triage::ENERGY_LEVELS.contains(&s.as_str()))
        .unwrap_or_else(|| "medium".to_string());
    let hour = chrono::Local::now().format("%H").to_string();
    let h: u32 = hour.parse().unwrap_or(12);
    let time_of_day = match h {
        5..=11 => "morning",
        12..=16 => "afternoon",
        17..=21 => "evening",
        _ => "night",
    };
    json!({
        "available_minutes": minutes,
        "energy": energy,
        "time_of_day": time_of_day,
    })
}

fn err(status: StatusCode, detail: &str) -> (StatusCode, Json<Value>) {
    (status, Json(json!({"detail": detail})))
}

async fn health(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({
        "status": "ok",
        "engine": "lemonade",
        "model": state.llm.model,
        "vision_model": state.llm.vision_model,
        "base_url": state.llm.base_url,
    }))
}

async fn read_focus(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Json<Value> {
    let user = user_id(&headers);
    let store = state.store.lock().unwrap();
    let active = store.get_active(&user);
    Json(json!({
        "selected_task": active.as_ref().map(|t| t.out()),
        "queued_backlog_count": store.reserve_count(&user),
    }))
}

#[derive(Deserialize)]
struct TaskCreate {
    title: Option<String>,
    dump: Option<String>,
    first_micro_step: Option<String>,
    estimated_minutes: Option<i64>,
    energy_required: Option<String>,
}

/// File a whole dump for the caller: greetings refused, extraction
/// with the verbatim fallback, dedupe against live titles, persist,
/// and the shared 201 body. Typed dumps and photo transcriptions
/// both land here, so a photo gets exactly the guards typing gets.
async fn file_dump(
    state: &Arc<AppState>,
    headers: &HeaderMap,
    title: &str,
    dump: &str,
    typed_step: &str,
) -> Result<(StatusCode, Value), (StatusCode, Json<Value>)> {
    let user = user_id(headers);
    let context = context_from(headers);
    // A greeting is not a task.
    if title.is_empty() && triage::is_greeting(dump) {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "That looks like a greeting, not a task. Send something to do.",
        ));
    }
    let full_text = if title.is_empty() {
        dump.to_string()
    } else {
        format!("{title}\n\n{dump}")
    };
    let (mut found, used_fallback) = triage::extract_or_fallback(
        &state.llm,
        &full_text,
        &context,
        triage::MAX_TASKS_PER_DUMP,
    )
    .await;
    if found.is_empty() {
        return Err(err(
            StatusCode::SERVICE_UNAVAILABLE,
            "The engine could not read this dump. Nothing was filed.",
        ));
    }
    {
        let store = state.store.lock().unwrap();
        let live = store.live_titles(&user);
        found = triage::dedupe_against_existing(found, &live);
    }
    if found.is_empty() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "Those are already on your surface. Nothing new filed.",
        ));
    }
    let step_source = if !typed_step.is_empty() {
        found[0].first_micro_step = typed_step.to_string();
        "user"
    } else if used_fallback {
        "heuristic"
    } else {
        "engine"
    };
    let mut store = state.store.lock().unwrap();
    let (filed, active, activated) = store.persist_filed(&user, found);
    let filed_count = filed.len();
    Ok((
        StatusCode::CREATED,
        json!({
            "task": filed[0].out(),
            "active_task": active.as_ref().map(|t| t.out()),
            "queued_backlog_count": store.reserve_count(&user),
            "activated": activated,
            "step_source": step_source,
            "filed_count": filed_count,
            "stashed_count": filed_count - if activated { 1 } else { 0 },
        }),
    ))
}

async fn create_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<TaskCreate>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    if payload.title.is_none() && payload.dump.is_none() {
        return Err(err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Provide either a title or a dump",
        ));
    }
    let title = payload.title.clone().unwrap_or_default().trim().to_string();
    let dump = payload.dump.clone().unwrap_or_default().trim().to_string();
    let typed_step = payload
        .first_micro_step
        .clone()
        .unwrap_or_default()
        .trim()
        .to_string();
    if title.is_empty() && dump.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "Title must not be blank"));
    }

    if !dump.is_empty() {
        let (status, body) = file_dump(&state, &headers, &title, &dump, &typed_step).await?;
        return Ok((status, Json(body)));
    }

    let user = user_id(&headers);
    let context = context_from(&headers);
    let mut step_source = "none";
    let entries: Vec<TaskDraft>;

    if !typed_step.is_empty() {
        entries = vec![TaskDraft {
            title: title.clone(),
            first_micro_step: typed_step.clone(),
            estimated_minutes: payload.estimated_minutes.filter(|m| *m > 0).unwrap_or(15),
            energy_required: payload
                .energy_required
                .clone()
                .filter(|e| triage::ENERGY_LEVELS.contains(&e.as_str()))
                .unwrap_or_else(|| "medium".to_string()),
        }];
        step_source = "user";
    } else {
        match triage::triage_head(&state.llm, &title, &context).await {
            Some(derived) => {
                entries = vec![derived];
                step_source = "engine";
            }
            None => {
                entries = vec![TaskDraft {
                    title: title.clone(),
                    first_micro_step: String::new(),
                    estimated_minutes: payload
                        .estimated_minutes
                        .filter(|m| *m > 0)
                        .unwrap_or(15),
                    energy_required: payload
                        .energy_required
                        .clone()
                        .filter(|e| triage::ENERGY_LEVELS.contains(&e.as_str()))
                        .unwrap_or_else(|| "medium".to_string()),
                }];
            }
        }
    }

    let mut store = state.store.lock().unwrap();
    let (filed, active, activated) = store.persist_filed(&user, entries);
    let filed_count = filed.len();
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "task": filed[0].out(),
            "active_task": active.as_ref().map(|t| t.out()),
            "queued_backlog_count": store.reserve_count(&user),
            "activated": activated,
            "step_source": step_source,
            "filed_count": filed_count,
            "stashed_count": filed_count - if activated { 1 } else { 0 },
        })),
    ))
}

async fn complete_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<u64>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user = user_id(&headers);
    let context = context_from(&headers);
    let mut store = state.store.lock().unwrap();
    match store.complete(&user, id) {
        Ok((task, next, already)) => Ok(Json(json!({
            "task": task.out(),
            "next_task": next.as_ref().map(|t| t.out()),
            "queued_backlog_count": store.reserve_count(&user),
            "already_completed": already,
            "rhythm": context,
        }))),
        Err(msg) => {
            let status = if msg == "task not found" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            Err(err(status, &msg))
        }
    }
}

async fn skip_task(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<u64>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user = user_id(&headers);
    let mode = params
        .get("mode")
        .map(|s| s.as_str())
        .filter(|m| *m == "archive" || *m == "reserve")
        .unwrap_or("reserve")
        .to_string();
    let mut store = state.store.lock().unwrap();
    match store.skip(&user, id, &mode) {
        Ok((task, next, already_archived)) => Ok(Json(json!({
            "task": task.out(),
            "next_task": next.as_ref().map(|t| t.out()),
            "queued_backlog_count": store.reserve_count(&user),
            "already_archived": already_archived,
            "mode": mode,
        }))),
        Err(msg) => {
            let status = if msg == "task not found" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            Err(err(status, &msg))
        }
    }
}

async fn run_demo(dump: &str) {
    let cfg = LlmConfig::from_env();
    let context = json!({"available_minutes": 30, "energy": "medium", "time_of_day": "afternoon"});
    println!("engine: lemonade at {} (model {})", cfg.base_url, cfg.model);
    let (tasks, used_fallback) = triage::extract_or_fallback(
        &cfg,
        dump,
        &context,
        triage::MAX_TASKS_PER_DUMP,
    )
    .await;
    if tasks.is_empty() {
        println!("no tasks extracted");
        return;
    }
    println!(
        "filed {} task(s){}\n",
        tasks.len(),
        if used_fallback { " (verbatim fallback — model unreachable)" } else { "" }
    );
    for (i, t) in tasks.iter().enumerate() {
        println!(
            "{}. {} [~{} min, {} energy]",
            i + 1,
            t.title,
            t.estimated_minutes,
            t.energy_required
        );
        println!("   first step: {}", t.first_micro_step);
    }
    let one = &tasks[0];
    println!(
        "\nYOUR NEXT STEP: {}\n  -> {}",
        one.title, one.first_micro_step
    );
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "demo" {
        run_demo(&args[2..].join(" ")).await;
        return;
    }
    if args.len() >= 2 && args[1] == "--help" {
        println!("usage: braindump [serve] | demo \"<dump>\"");
        println!("env: LEMONADE_BASE_URL (default http://localhost:13334/v1)");
        println!("     BRAINDUMP_MODEL, BRAINDUMP_VISION_MODEL, MODEL_TIMEOUT_SECONDS, PORT (default 8080)");
        println!("     BRAINDUMP_STATE_FILE (optional JSON snapshot path)");
        return;
    }
    let state = Arc::new(AppState {
        store: Mutex::new(Store::load()),
        llm: LlmConfig::from_env(),
    });
    let app = Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/focus", get(read_focus))
        .route("/api/v1/tasks", post(create_task))
        .route("/api/v1/tasks/{id}/complete", post(complete_task))
        .route("/api/v1/tasks/{id}/skip", post(skip_task))
        .with_state(state.clone());
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8080);
    let addr = format!("0.0.0.0:{port}");
    println!(
        "braindump listening on {addr} (lemonade: {}, model {})",
        state.llm.base_url, state.llm.model
    );
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
