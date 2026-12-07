//! Lemonade chat-completions client.
//!
//! Talks to a local Lemonade server through its OpenAI-compatible
//! chat-completions route, so the model runs on the user's own
//! machine and the dump never leaves it.

use serde_json::{json, Value};
use std::time::Duration;

/// Behavioural contract for the extraction model: extract every
/// distinct task, give each an exact
/// first-two-minutes micro-step, estimate minutes and energy honestly,
/// order by what should happen first for this user right now, and
/// answer with strict JSON only.
pub const SYSTEM_PROMPT: &str = "\
You are the executive-function core of BrainDump. Your objective is to eliminate decision paralysis and ADHD overwhelm.
You receive a raw, unstructured thought dump, possibly one line, possibly a week of loose ends, plus the user context (available minutes, energy level, time of day).

RULES:
1. Extract every distinct task, commitment, or loose end in the dump. One entry per thing to do. Ignore pure feeling unless it implies an action.
2. Never invent work that is not in the dump. A one-line dump returns exactly one task.
3. For each task write the exact micro-action for the first two minutes: a physical step someone can start right now. Never restate the title.
4. Estimate minutes and energy honestly for each task.
5. Order the array by what should happen first for THIS user right now, given available_minutes, energy, and time_of_day. The first entry is what the user sees on their wrist and phone.
6. Return strictly valid JSON matching this schema:
{
  \"tasks\": [
    {
      \"title\": \"Short action title\",
      \"first_micro_step\": \"Exact physical action for the first 2 minutes\",
      \"estimated_minutes\": 15,
      \"energy_required\": \"low|medium|high\",
      \"reasoning\": \"Why this one now\"
    }
  ]
}";

#[derive(Clone, Debug)]
pub struct LlmConfig {
    /// OpenAI-compatible base URL of the Lemonade server.
    pub base_url: String,
    /// Model name as Lemonade knows it (a pulled recipe name).
    pub model: String,
    /// Vision-language model used only for photo intake. Lemonade
    /// loads whichever model a request names, so text triage keeps
    /// using `model` and only image calls pay the vision load.
    pub vision_model: String,
    /// Local CPU inference is slower than a hosted API.
    /// Default here is 300s.
    pub timeout: Duration,
}

impl LlmConfig {
    pub fn from_env() -> Self {
        let base_url = std::env::var("LEMONADE_BASE_URL")
            .unwrap_or_else(|_| "http://localhost:13334/v1".to_string());
        let model = std::env::var("BRAINDUMP_MODEL")
            .unwrap_or_else(|_| "Qwen3-4B-Instruct-2507-GGUF".to_string());
        let vision_model = std::env::var("BRAINDUMP_VISION_MODEL")
            .unwrap_or_else(|_| "Qwen3-VL-4B-Instruct-GGUF".to_string());
        let timeout_secs: u64 = std::env::var("MODEL_TIMEOUT_SECONDS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(300);
        LlmConfig {
            base_url: base_url.trim_end_matches('/').to_string(),
            model,
            vision_model,
            timeout: Duration::from_secs(timeout_secs),
        }
    }
}

/// One chat-completions call against Lemonade; returns the assistant
/// message content. Transport errors, non-200 statuses, and malformed
/// bodies are all Err.
async fn chat_content(cfg: &LlmConfig, payload: &Value) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(cfg.timeout)
        .build()
        .map_err(|e| format!("client build failed: {e}"))?;
    let url = format!("{}/chat/completions", cfg.base_url);
    let res = client
        .post(&url)
        .json(payload)
        .send()
        .await
        .map_err(|e| format!("lemonade request failed: {e}"))?;
    let status = res.status();
    if !status.is_success() {
        let body = res.text().await.unwrap_or_default();
        return Err(format!("lemonade returned {status}: {body}"));
    }
    let body: Value = res
        .json()
        .await
        .map_err(|e| format!("lemonade response was not JSON: {e}"))?;
    body["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "lemonade response had no message content".to_string())
}

/// One extraction call: dump plus context in, the model parsed JSON
/// out. Any transport error, non-200 status, or unparseable body is an
/// Err; callers treat that as "no usable answer", never as licence to
/// invent a step.
pub async fn evaluate(cfg: &LlmConfig, raw_dump: &str, context: &Value) -> Result<Value, String> {
    let payload = json!({
        "model": cfg.model,
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": format!("User Context: {}\n\nThought Dump: {}", context, raw_dump)},
        ],
        "temperature": 0.2,
        "response_format": {"type": "json_object"},
    });
    let content = chat_content(cfg, &payload).await?;
    serde_json::from_str(&content).map_err(|e| format!("model content was not valid JSON: {e}"))
}

/// What the vision model must answer when a photo holds no readable
/// task text. A sentinel, not an empty reply, so "the model looked
/// and found nothing" is never confused with "the model said nothing".
pub const NO_TASKS_SENTINEL: &str = "NO_TASKS";

/// True when the vision model's reply is the no-tasks sentinel, allowing
/// for the punctuation, spacing, and casing drift small models produce.
fn is_no_tasks_reply(text: &str) -> bool {
    let normalized: String = text
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ':' | ';'))
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .flat_map(|c| c.to_uppercase())
        .collect();
    normalized == NO_TASKS_SENTINEL.replace('_', "")
}

/// Transcription contract for photo intake: verbatim only. The vision
/// model is never asked to extract, order, or summarise — that stays
/// with the text triage path, so a photo goes through exactly the
/// same guards as a typed dump.
pub const TRANSCRIBE_PROMPT: &str = "\
You are transcribing a photo of a note for a task-capture app. \
Transcribe every piece of task-like text in the image verbatim, \
one item per line, exactly as written. Do not add, complete, \
rephrase, summarise, or invent anything. Ignore titles, dates, \
and decorations. If the image contains no readable task-like \
text, reply with exactly: NO_TASKS";

/// Send one photo to the vision model and get its verbatim
/// transcription back. `data_uri` is a full `data:image/...;base64,..`
/// URI (OpenAI-style image content, which Lemonade's chat route
/// accepts for vision recipes).
///
/// Ok(Some(text)) — at least one line of task text was read.
/// Ok(None) — the model answered with the sentinel (or nothing):
///   the photo holds no readable tasks. Callers must file nothing.
/// Err — the call itself failed.
pub async fn transcribe_image(cfg: &LlmConfig, data_uri: &str) -> Result<Option<String>, String> {
    let payload = json!({
        "model": cfg.vision_model,
        "messages": [
            {"role": "user", "content": [
                {"type": "text", "text": TRANSCRIBE_PROMPT},
                {"type": "image_url", "image_url": {"url": data_uri}},
            ]},
        ],
        "temperature": 0.1,
    });
    let content = chat_content(cfg, &payload).await?;
    let text = content.trim().to_string();
    if text.is_empty() || is_no_tasks_reply(&text) {
        return Ok(None);
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_sentinel_variants() {
        for reply in [
            "NO_TASKS",
            " NO_TASKS. ",
            "no_tasks!",
            "No Tasks",
            "NO-TASKS",
            "no_tasks:",
        ] {
            assert!(is_no_tasks_reply(reply), "should recognize {reply:?}");
        }
    }

    #[test]
    fn real_transcription_is_not_the_sentinel() {
        assert!(!is_no_tasks_reply("Call the dentist."));
        assert!(!is_no_tasks_reply("NO_TASKS then call the dentist"));
    }
}
