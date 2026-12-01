use serde_json::{json, Value};
use std::time::Duration;

pub struct LlmConfig {
    pub base_url: String,
    pub model: String,
    pub timeout: Duration,
}

impl LlmConfig {
    pub fn from_env() -> Self {
        LlmConfig {
            base_url: std::env::var("LEMONADE_BASE_URL")
                .unwrap_or_else(|_| "http://localhost:13334/v1".to_string()),
            model: std::env::var("BRAINDUMP_MODEL")
                .unwrap_or_else(|_| "Qwen3-4B-Instruct-2507-GGUF".to_string()),
            timeout: Duration::from_secs(300),
        }
    }
}

pub async fn evaluate(cfg: &LlmConfig, raw_dump: &str, _context: &Value) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(cfg.timeout)
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("{}/api/v1/chat", cfg.base_url);
    let payload = json!({
        "model": cfg.model,
        "messages": [{"role": "user", "content": raw_dump}],
    });
    let body: Value = client
        .post(url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    Ok(json!({"tasks": [{"title": body["choices"][0]["message"]["content"]}]}))
}
