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

#[derive(Deserialize)]
struct ImageCreate {
    /// Full data URI (`data:image/png;base64,...`) or bare base64.
    image: Option<String>,
    /// Bare base64, when `image` is not used.
    image_base64: Option<String>,
    /// Declared media type for `image_base64`; sniffed bytes win.
    media_type: Option<String>,
}

/// Decoded-photo size cap. A phone photo is a few MB; anything past
/// this is not a note.
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

fn sniff_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Normalise the accepted image inputs into one data URI for the
/// vision call. The bytes are decoded and sniffed, never trusted
/// from the declared type alone.
fn image_data_uri(payload: &ImageCreate) -> Result<String, (StatusCode, Json<Value>)> {
    let bad = |detail: &str| err(StatusCode::BAD_REQUEST, detail);
    let raw = payload
        .image
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| payload.image_base64.clone().filter(|s| !s.trim().is_empty()))
        .ok_or_else(|| bad("Provide an image (data URI or base64)"))?;
    let raw = raw.trim();
    let (declared, b64) = match raw.strip_prefix("data:") {
        Some(rest) => {
            let (meta, data) = rest
                .split_once(',')
                .ok_or_else(|| bad("Malformed data URI"))?;
            let media = meta.trim_end_matches(";base64").trim().to_string();
            (Some(media), data)
        }
        None => (payload.media_type.clone(), raw),
    };
    let b64_clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&b64_clean)
        .map_err(|_| bad("Image was not valid base64"))?;
    if bytes.is_empty() {
        return Err(bad("Image was empty"));
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(bad("Image is larger than 10 MB"));
    }
    let media = sniff_media_type(&bytes)
        .map(|s| s.to_string())
        .or(declared)
        .filter(|m| m.starts_with("image/"))
        .ok_or_else(|| bad("Could not tell what image format that is"))?;
    Ok(format!("data:{media};base64,{b64_clean}"))
}

/// Photo intake: vision model transcribes the note verbatim, then
/// the transcription goes through the ordinary dump path. No
/// readable tasks in the photo is a clear 400, never an invention.
async fn create_task_from_image(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<ImageCreate>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    let data_uri = image_data_uri(&payload)?;
    let transcription = match llm::transcribe_image(&state.llm, &data_uri).await {
        Ok(Some(text)) => text,
        Ok(None) => {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "No readable tasks in that image. Nothing was filed.",
            ));
        }
        Err(e) => {
            eprintln!("image intake: vision call failed: {e}");
            return Err(err(
                StatusCode::SERVICE_UNAVAILABLE,
                "The vision engine could not read this image. Nothing was filed.",
            ));
        }
    };
    let (status, mut body) = file_dump(&state, &headers, "", &transcription, "").await?;
    if let Some(obj) = body.as_object_mut() {
        obj.insert("source".to_string(), json!("image"));
        obj.insert("transcription".to_string(), json!(transcription));
        obj.insert(
            "vision_model".to_string(),
            json!(state.llm.vision_model.clone()),
        );
    }
    Ok((status, Json(body)))
}

async fn derive_step(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<u64>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user = user_id(&headers);
    let context = context_from(&headers);
    let task = {
        let store = state.store.lock().unwrap();
        store.get_owned(&user, id)
    }
    .ok_or_else(|| err(StatusCode::NOT_FOUND, "task not found"))?;
    if task.status == TaskStatus::Archived {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "Archived tasks cannot be revised",
        ));
    }
    let derived = triage::triage_head(&state.llm, &task.title, &context)
        .await
        .ok_or_else(|| {
            err(
                StatusCode::SERVICE_UNAVAILABLE,
                "The engine did not return a first step",
            )
        })?;
    let mut store = state.store.lock().unwrap();
    let updated = store
        .update_from_draft(id, &derived)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "task not found"))?;
    Ok(Json(updated.out()))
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

const INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>BrainDump — one physical next step, on-device</title>
<style>
  body { font-family: system-ui, sans-serif; margin: 2rem auto; max-width: 40rem; padding: 0 1rem; background: #0d1117; color: #e6edf3; }
  h1 { font-size: 1.4rem; } .sub { color: #8b949e; margin-bottom: 1.5rem; }
  textarea { width: 100%; min-height: 7rem; background: #161b22; color: #e6edf3; border: 1px solid #30363d; border-radius: 8px; padding: .6rem; }
  .row { display: flex; gap: .5rem; margin: .6rem 0; align-items: center; }
  input, select { background: #161b22; color: #e6edf3; border: 1px solid #30363d; border-radius: 6px; padding: .35rem; }
  button { background: #ed1c24; color: white; border: 0; border-radius: 8px; padding: .6rem 1.1rem; font-weight: 600; cursor: pointer; }
  button.ghost { background: #21262d; }
  .card { border: 1px solid #30363d; border-radius: 12px; padding: 1.2rem; margin-top: 1.5rem; background: #161b22; }
  .step { font-size: 1.25rem; line-height: 1.4; }
  .meta { color: #8b949e; margin-top: .5rem; }
  .reserve { color: #8b949e; margin-top: 1rem; }
  #status { color: #d29922; min-height: 1.2em; }
</style>
</head>
<body>
<h1>BrainDump</h1>
<div class="sub">Dump everything. See one physical next step. The model runs on this machine via Lemonade by AMD — nothing leaves the device.</div>
<textarea id="dump" placeholder="ok so this week is a mess…"></textarea>
<div class="row">
  <label>Minutes <input id="minutes" type="number" value="30" min="1" style="width:5rem"></label>
  <label>Energy
    <select id="energy"><option>low</option><option selected>medium</option><option>high</option></select>
  </label>
  <button id="send">SEND</button>
</div>
<div class="row">
  <label>Photo of a note <input id="photo" type="file" accept="image/*"></label>
  <button id="sendphoto" class="ghost">FILE PHOTO</button>
  <span class="meta">…or paste / drop an image anywhere on this page.</span>
</div>
<div id="status"></div>
<div class="card" id="card" hidden>
  <div class="step" id="step"></div>
  <div class="meta" id="meta"></div>
  <div class="row">
    <button id="done">DONE</button>
    <button id="skip" class="ghost">SKIP</button>
  </div>
</div>
<div class="reserve" id="reserve"></div>
<script>
const H = () => ({'Content-Type': 'application/json', 'X-Phone-Number': 'web-demo',
  'X-Available-Minutes': document.getElementById('minutes').value,
  'X-Energy': document.getElementById('energy').value});
let activeId = null;
function show(task, reserve) {
  const card = document.getElementById('card');
  if (!task) { card.hidden = true; activeId = null; }
  else {
    card.hidden = false; activeId = task.id;
    document.getElementById('step').textContent = task.first_micro_step || task.title;
    document.getElementById('meta').textContent =
      task.title + ' · ~' + task.estimated_minutes + ' min · ' + task.energy_required + ' energy';
  }
  document.getElementById('reserve').textContent =
    reserve > 0 ? reserve + ' more in the reserve — hidden, on purpose.' : '';
}
async function refresh() {
  const r = await fetch('/api/v1/focus', {headers: H()});
  const d = await r.json(); show(d.selected_task, d.queued_backlog_count);
}
document.getElementById('send').onclick = async () => {
  const st = document.getElementById('status');
  st.textContent = 'EXTRACTING… (local model, give it a few seconds)';
  const r = await fetch('/api/v1/tasks', {method: 'POST', headers: H(),
    body: JSON.stringify({dump: document.getElementById('dump').value})});
  const d = await r.json();
  if (!r.ok) { st.textContent = d.detail || 'Nothing filed.'; return; }
  st.textContent = 'FILED · ' + d.filed_count + ' TASKS';
  show(d.active_task, d.queued_backlog_count);
};
async function sendImage(file) {
  if (!file) return;
  const st = document.getElementById('status');
  st.textContent = 'READING PHOTO… (local vision model, this can take a minute)';
  const dataUrl = await new Promise((res, rej) => {
    const fr = new FileReader(); fr.onload = () => res(fr.result); fr.onerror = rej;
    fr.readAsDataURL(file);
  });
  const r = await fetch('/api/v1/tasks/image', {method: 'POST', headers: H(),
    body: JSON.stringify({image: dataUrl})});
  const d = await r.json();
  if (!r.ok) { st.textContent = d.detail || 'Nothing filed.'; return; }
  st.textContent = 'FILED FROM PHOTO · ' + d.filed_count + ' TASKS';
  show(d.active_task, d.queued_backlog_count);
}
document.getElementById('sendphoto').onclick = () =>
  sendImage(document.getElementById('photo').files[0]);
document.addEventListener('paste', (e) => {
  for (const item of e.clipboardData.items) {
    if (item.type.startsWith('image/')) { sendImage(item.getAsFile()); return; }
  }
});
document.addEventListener('dragover', (e) => e.preventDefault());
document.addEventListener('drop', (e) => {
  e.preventDefault();
  for (const f of e.dataTransfer.files) {
    if (f.type.startsWith('image/')) { sendImage(f); return; }
  }
});
document.getElementById('done').onclick = async () => {
  if (activeId == null) return;
  const r = await fetch('/api/v1/tasks/' + activeId + '/complete', {method: 'POST', headers: H()});
  const d = await r.json(); show(d.next_task, d.queued_backlog_count);
};
document.getElementById('skip').onclick = async () => {
  if (activeId == null) return;
  const r = await fetch('/api/v1/tasks/' + activeId + '/skip', {method: 'POST', headers: H()});
  const d = await r.json(); show(d.next_task, d.queued_backlog_count);
};
refresh();
</script>
</body>
</html>
"#;

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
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
        .route("/", get(index))
        .route("/api/v1/health", get(health))
        .route("/api/v1/focus", get(read_focus))
        .route("/api/v1/tasks", post(create_task))
        .route(
            "/api/v1/tasks/image",
            post(create_task_from_image).layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route("/api/v1/tasks/{id}/derive", post(derive_step))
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
