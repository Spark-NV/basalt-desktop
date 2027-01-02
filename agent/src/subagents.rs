//! The subagents at work, each to be read like a chat of its own while it works. Its turns go out as events of the chat
//! `<chat>/<call>`, where `call` is the task's tool call; what it did in short stays on the task's turn.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::api::Bad;
use crate::app::App;
use crate::turns::Turns;

#[derive(Default)]
pub struct Subagents(Mutex<HashMap<String, Arc<Turns>>>);

pub fn name(chat: &str, call: &str) -> String {
    format!("{chat}/{call}")
}

/// Keeps a subagent readable until it is dropped.
pub struct Shown {
    app: Arc<App>,
    name: String,
}

impl Shown {
    pub fn new(app: &Arc<App>, name: String, turns: &Arc<Turns>) -> Self {
        app.subagents.0.lock().unwrap().insert(name.clone(), turns.clone());
        Shown { app: app.clone(), name }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.app.subagents.0.lock().unwrap().remove(&self.name);
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/a/v1/chats/{id}/subagents/{call}", get(read))
}

async fn read(State(app): State<Arc<App>>, Path((id, call)): Path<(String, String)>) -> Result<Json<Value>, Bad> {
    let found = app.subagents.0.lock().unwrap().get(&name(&id, &call)).cloned();
    let turns = found.ok_or_else(|| Bad(StatusCode::NOT_FOUND, "This sub-agent is done.".into()))?;
    let (turns, seq) = turns.observe(<[Value]>::to_vec);
    Ok(Json(json!({"turns": turns, "seq": seq})))
}
