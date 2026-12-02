use crate::llm::{self, LlmConfig};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TaskDraft {
    pub title: String,
    pub first_micro_step: String,
    pub estimated_minutes: i64,
    pub energy_required: String,
}

pub async fn extract(
    cfg: &LlmConfig,
    raw_dump: &str,
    context: &Value,
    limit: usize,
) -> Vec<TaskDraft> {
    let _ = llm::evaluate(cfg, raw_dump, context).await;
    let mut tasks = Vec::new();
    for word in raw_dump.split_whitespace() {
        tasks.push(TaskDraft {
            title: word.to_string(),
            first_micro_step: word.to_string(),
            estimated_minutes: 15,
            energy_required: "medium".to_string(),
        });
        if tasks.len() >= limit {
            break;
        }
    }
    tasks
}

pub fn fallback(raw_dump: &str, limit: usize) -> Vec<TaskDraft> {
    let mut out = Vec::new();
    for line in raw_dump.lines() {
        let cleaned = line.trim().trim_start_matches(['-', '*', ' ']).trim();
        if cleaned.is_empty() {
            continue;
        }
        out.push(TaskDraft {
            title: cleaned.to_string(),
            first_micro_step: cleaned.to_string(),
            estimated_minutes: 15,
            energy_required: "medium".to_string(),
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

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
