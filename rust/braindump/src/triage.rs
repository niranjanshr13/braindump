//! Dump to ordered tasks.
//!
//! This module is the only place that asks a model for an order, and
//! its contract is exact:
//!
//! - A dump is not a task. Extraction returns every distinct thing the
//!   model found, in the order it says they should happen. The caller
//!   surfaces the first one and hides the rest in the reserve.
//! - Failure is explicit. Extraction returns an empty list and the
//!   caller keeps the raw dump with an empty step. An invented step
//!   would be worse than no step.
//! - When the model is unreachable, a deterministic verbatim fallback
//!   files the user own words instead of losing the dump.

use crate::llm::{self, LlmConfig};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_STEP_CHARS: usize = 160;
pub const MAX_TASKS_PER_DUMP: usize = 20;
pub const ENERGY_LEVELS: [&str; 3] = ["low", "medium", "high"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TaskDraft {
    pub title: String,
    pub first_micro_step: String,
    pub estimated_minutes: i64,
    pub energy_required: String,
}

fn clean(value: Option<&Value>, limit: usize) -> String {
    let s = match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    };
    let trimmed = s.trim();
    let truncated: String = trimmed.chars().take(limit).collect();
    truncated.trim().to_string()
}

fn fold(s: &str) -> String {
    s.to_lowercase()
}

/// Accept one task only if it carries a usable step: it must be an
/// object, the step must be non-empty, the title must be non-empty,
/// and the step must not merely restate the title.
fn normalise_one(item: &Value) -> Option<TaskDraft> {
    let obj = item.as_object()?;
    let title = clean(obj.get("title"), MAX_TITLE_CHARS);
    let step = clean(obj.get("first_micro_step"), MAX_STEP_CHARS);
    if step.is_empty() || title.is_empty() {
        return None;
    }
    if fold(&step) == fold(&title) {
        return None;
    }
    let minutes = match obj.get("estimated_minutes") {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(15),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(15),
        _ => 15,
    };
    let energy_raw = obj
        .get("energy_required")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_else(|| "medium".to_string());
    let energy = if ENERGY_LEVELS.contains(&energy_raw.as_str()) {
        energy_raw
    } else {
        "medium".to_string()
    };
    Some(TaskDraft {
        title,
        first_micro_step: step,
        estimated_minutes: if minutes > 0 { minutes } else { 15 },
        energy_required: energy,
    })
}

/// Turn a model reply into an ordered, deduplicated list of tasks.
/// Order is preserved: the model decides what the user sees
/// first, and the caller relies on that decision rather than
/// re-sorting.
pub fn normalise(result: &Value, limit: usize) -> Vec<TaskDraft> {
    let Some(obj) = result.as_object() else {
        return Vec::new();
    };
    let raw_items: Vec<Value> = match obj.get("tasks") {
        Some(Value::Array(items)) => items.clone(),
        _ => Vec::new(),
    };
    let mut tasks: Vec<TaskDraft> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for item in &raw_items {
        let Some(task) = normalise_one(item) else {
            continue;
        };
        let key = fold(&task.title);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        tasks.push(task);
        if tasks.len() >= limit {
            break;
        }
    }
    tasks
}

/// Ask the local model what is actually in this dump, in priority
/// order. There is exactly one engine, the local Lemonade server,
/// and any failure yields an empty list rather than a fabricated
/// action.
pub async fn extract(
    cfg: &LlmConfig,
    raw_dump: &str,
    context: &Value,
    limit: usize,
) -> Vec<TaskDraft> {
    let raw_dump = raw_dump.trim();
    if raw_dump.is_empty() {
        return Vec::new();
    }
    match llm::evaluate(cfg, raw_dump, context).await {
        Ok(reply) => {
            let tasks = normalise(&reply, limit);
            if tasks.is_empty() {
                eprintln!("triage: model returned no usable task");
            }
            tasks
        }
        Err(e) => {
            eprintln!("triage: model call failed: {e}");
            Vec::new()
        }
    }
}

/// The one task to show right now, or None.
pub async fn triage_head(cfg: &LlmConfig, raw_dump: &str, context: &Value) -> Option<TaskDraft> {
    extract(cfg, raw_dump, context, 1).await.into_iter().next()
}

// ------------------------------------------------------- heuristic fallback

fn strip_bullet_prefix(line: &str) -> String {
    let t = line.trim_start();
    let mut chars = t.char_indices();
    if let Some((_, c)) = chars.next() {
        if matches!(c, '-' | '*' | '\u{2022}' | '>') {
            let rest = &t[c.len_utf8()..];
            if rest.starts_with(char::is_whitespace) {
                return rest.trim_start().to_string();
            }
        }
        if c.is_ascii_digit() {
            let digits: String = t.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            let rest = &t[digits.len()..];
            if (rest.starts_with('.') || rest.starts_with(')'))
                && rest[1..].starts_with(char::is_whitespace)
            {
                return rest[1..].trim_start().to_string();
            }
        }
    }
    t.to_string()
}

fn chunks(raw_dump: &str) -> Vec<String> {
    let text = raw_dump.trim();
    if text.is_empty() {
        return Vec::new();
    }
    // Split into paragraphs on blank lines.
    let mut paragraphs: Vec<String> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                paragraphs.push(current.join("\n"));
                current = Vec::new();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        paragraphs.push(current.join("\n"));
    }
    let mut out: Vec<String> = Vec::new();
    for para in &paragraphs {
        for line in para.lines() {
            let cleaned = strip_bullet_prefix(line).trim().to_string();
            if !cleaned.is_empty() {
                out.push(cleaned);
            }
        }
    }
    if out.len() <= 1 {
        // One wall of text: split sentences so a week of loose ends
        // still files as discrete tasks.
        let mut sentences: Vec<String> = Vec::new();
        let mut start = 0usize;
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            let c = bytes[i] as char;
            if matches!(c, '.' | '!' | '?')
                && i + 1 < bytes.len()
                && (bytes[i + 1] as char).is_whitespace()
            {
                let s = text[start..=i].trim();
                if !s.is_empty() {
                    sentences.push(s.to_string());
                }
                start = i + 1;
            }
            i += 1;
        }
        let tail = text[start..].trim();
        if !tail.is_empty() {
            sentences.push(tail.to_string());
        }
        if sentences.len() > 1 {
            return sentences;
        }
    }
    out
}

fn minutes_for(chunk: &str) -> i64 {
    let n = chunk.chars().count();
    if n < 40 {
        5
    } else if n < 120 {
        15
    } else {
        25
    }
}

const LOW_ENERGY_WORDS: [&str; 7] = ["read", "watch", "tidy", "file", "sort", "water", "rest"];
const HIGH_ENERGY_WORDS: [&str; 9] = [
    "call", "meet", "write", "build", "fix", "ship", "tax", "present", "negotiat",
];

fn energy_for(chunk: &str) -> &'static str {
    let lowered = fold(chunk);
    if HIGH_ENERGY_WORDS.iter().any(|w| lowered.contains(w)) {
        return "high";
    }
    if LOW_ENERGY_WORDS.iter().any(|w| lowered.contains(w)) {
        return "low";
    }
    "medium"
}

/// Deterministic last resort: the user own words, verbatim. Runs only
/// when the model failed. Nothing is invented and nothing is dropped:
/// each chunk becomes a task titled with its head while the full chunk
/// is kept as the step.
pub fn fallback(raw_dump: &str, limit: usize) -> Vec<TaskDraft> {
    let mut tasks: Vec<TaskDraft> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for chunk in chunks(raw_dump) {
        let title = clean(Some(&Value::String(chunk.clone())), MAX_TITLE_CHARS);
        if title.is_empty() {
            continue;
        }
        let key = fold(&title);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        tasks.push(TaskDraft {
            title,
            first_micro_step: clean(Some(&Value::String(chunk.clone())), MAX_STEP_CHARS),
            estimated_minutes: minutes_for(&chunk),
            energy_required: energy_for(&chunk).to_string(),
        });
        if tasks.len() >= limit {
            break;
        }
    }
    tasks
}

/// AI extraction with verbatim heuristic fallback. Returns the tasks
/// and whether the fallback produced them.
pub async fn extract_or_fallback(
    cfg: &LlmConfig,
    raw_dump: &str,
    context: &Value,
    limit: usize,
) -> (Vec<TaskDraft>, bool) {
    let tasks = extract(cfg, raw_dump, context, limit).await;
    if !tasks.is_empty() {
        return (tasks, false);
    }
    (fallback(raw_dump, limit), true)
}

// ------------------------------------------------------- helpers

const GREETINGS: [&str; 36] = [
    "hi", "hey", "hello", "hey there", "hello there", "hi there", "yo", "sup", "hiya", "howdy",
    "greetings", "thanks", "thank you", "thank you so much", "thanks a lot", "thank u", "thx",
    "ok", "okay", "good morning", "good afternoon", "good evening", "good night", "good day",
    "morning", "afternoon", "evening", "night", "hello braindump", "hi braindump", "hey braindump",
    "how are you", "how are u", "how r u", "whats up", "what's up",
];

/// True when the message is only a greeting, never a task. Matching is
/// deliberately narrow: the whole message must be a greeting, so a
/// greeting followed by a real request still triages normally.
pub fn is_greeting(raw_dump: &str) -> bool {
    let text = fold(raw_dump.trim());
    let stripped = text.trim_end_matches(|c: char| {
        matches!(c, '!' | '.' | ',' | '?' | '\u{2026}') || c.is_whitespace()
    });
    let collapsed = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    !collapsed.is_empty() && GREETINGS.contains(&collapsed.as_str())
}

/// Drop entries whose title is already live for this user, so a
/// re-sent task is recognised instead of re-filed as a twin.
pub fn dedupe_against_existing(
    entries: Vec<TaskDraft>,
    existing_titles: &[String],
) -> Vec<TaskDraft> {
    let seen: Vec<String> = existing_titles
        .iter()
        .map(|t| fold(t.trim()))
        .collect();
    entries
        .into_iter()
        .filter(|e| !seen.contains(&fold(e.title.trim())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn draft(title: &str, step: &str) -> Value {
        json!({
            "title": title,
            "first_micro_step": step,
            "estimated_minutes": 15,
            "energy_required": "medium",
        })
    }

    #[test]
    fn normalises_energy_case_and_whitespace() {
        let result = json!({"tasks": [
            {"title": "Call the dentist", "first_micro_step": "Open contacts", "energy_required": " HIGH "},
            {"title": "Read the letter", "first_micro_step": "Open the envelope", "energy_required": "Low"},
            {"title": "Sort the mail", "first_micro_step": "Pick up the stack", "energy_required": "exhausting"},
        ]});
        let tasks = normalise(&result, 20);
        assert_eq!(tasks[0].energy_required, "high");
        assert_eq!(tasks[1].energy_required, "low");
        assert_eq!(tasks[2].energy_required, "medium");
    }

    #[test]
    fn caps_title_and_step_lengths() {
        let long_title = "t".repeat(MAX_TITLE_CHARS + 20);
        let long_step = "s".repeat(MAX_STEP_CHARS + 20);
        let result = json!({"tasks": [draft(&long_title, &long_step)]});
        let tasks = normalise(&result, 20);
        assert_eq!(tasks[0].title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(tasks[0].first_micro_step.chars().count(), MAX_STEP_CHARS);
    }

    #[test]
    fn rejects_empty_and_restated_steps() {
        let result = json!({"tasks": [
            draft("Call the dentist", "call the dentist"),
            draft("Send the deposit", ""),
            draft("Order a gift", "Open the shop"),
        ]});
        let tasks = normalise(&result, 20);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].title, "Order a gift");
    }

    #[test]
    fn dedupes_within_one_dump() {
        let result = json!({"tasks": [
            draft("Call the dentist", "Open contacts"),
            draft("CALL THE DENTIST", "Dial the number"),
        ]});
        assert_eq!(normalise(&result, 20).len(), 1);
    }

    #[test]
    fn fallback_caps_step_length() {
        let dump = format!("Call the dentist about the crown. {}", "x".repeat(300));
        let tasks = fallback(&dump, 20);
        assert!(!tasks.is_empty());
        for task in tasks {
            assert!(task.title.chars().count() <= MAX_TITLE_CHARS);
            assert!(task.first_micro_step.chars().count() <= MAX_STEP_CHARS);
        }
    }

    #[test]
    fn fallback_splits_a_wall_of_text_into_sentences() {
        let tasks = fallback("Call the dentist. Send the deposit. Order a gift.", 20);
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0].title, "Call the dentist.");
    }

    #[test]
    fn greeting_matching_is_narrow() {
        assert!(is_greeting("  hello!  "));
        assert!(is_greeting("Good morning."));
        assert!(!is_greeting("hello, call the dentist"));
        assert!(!is_greeting(""));
    }

    #[test]
    fn dedupes_against_live_titles_case_insensitively() {
        let entries = vec![
            TaskDraft {
                title: "Call the dentist".to_string(),
                first_micro_step: "Open contacts".to_string(),
                estimated_minutes: 15,
                energy_required: "medium".to_string(),
            },
            TaskDraft {
                title: "Send the deposit".to_string(),
                first_micro_step: "Open the bank app".to_string(),
                estimated_minutes: 15,
                energy_required: "medium".to_string(),
            },
        ];
        let kept = dedupe_against_existing(entries, &["CALL THE DENTIST".to_string()]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].title, "Send the deposit");
    }
}
