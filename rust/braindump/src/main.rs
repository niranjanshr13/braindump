mod llm;
mod store;
mod triage;

use axum::{routing::get, Json, Router};
use serde_json::{json, Value};

async fn health() -> Json<Value> {
    Json(json!({"status": "ok", "engine": "lemonade"}))
}

#[tokio::main]
async fn main() {
    let app = Router::new().route("/api/v1/health", get(health));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:8080").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
