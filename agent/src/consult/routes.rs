//! The routes of the app's page and popup for Consult.
use std::sync::Arc;

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use basalt_consult::providers::Via;
use basalt_consult::store::Group;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::Bad;
use crate::app::App;

type S = State<Arc<App>>;
type R = Result<Json<Value>, Bad>;

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/a/v1/consult", get(all))
        .route("/a/v1/consult/models", get(models))
        .route("/a/v1/consult/key", post(key))
        .route("/a/v1/consult/sign-in", post(sign_in))
        .route("/a/v1/consult/sign-in/leave", post(leave))
        .route("/a/v1/consult/sign-out", post(sign_out))
        .route("/a/v1/consult/pick", post(pick))
        .route("/a/v1/consult/providers", post(providers))
        .route("/a/v1/consult/via", post(via))
        .route("/a/v1/consult/effort", post(effort))
        .route("/a/v1/consult/limits", post(limits))
        .route("/a/v1/consult/role", post(role))
        .route("/a/v1/consult/group", post(group))
}

fn view(app: &App) -> R {
    let mut v = app.consult.view();
    v["blocked"] = json!(app.settings.get().block_internet);
    Ok(Json(v))
}

fn online(app: &App) -> Result<(), String> {
    match app.settings.get().block_internet {
        true => Err("The internet is blocked for the models.".into()),
        false => Ok(()),
    }
}

/// The names and prices come from the network, so without it the rest is still shown, with what went wrong.
async fn all(State(app): S) -> R {
    let problems = if online(&app).is_ok() { app.consult.all_models().await.1 } else { vec![] };
    let Json(mut v) = view(&app)?;
    if !problems.is_empty() {
        v["problem"] = json!(problems.join("\n"));
    }
    Ok(Json(v))
}

async fn models(State(app): S) -> R {
    online(&app)?;
    Ok(Json(json!(app.consult.models().await?)))
}

#[derive(Deserialize)]
struct Key {
    key: String,
}

async fn key(State(app): S, Json(b): Json<Key>) -> R {
    if !b.key.trim().is_empty() {
        online(&app)?;
    }
    app.consult.set_key(&b.key).await?;
    view(&app)
}

#[derive(Deserialize)]
struct Account {
    #[serde(default)]
    another: bool,
}

/// Begin to sign in to ChatGPT. The answer has the address to open in the browser as `visit`.
async fn sign_in(State(app): S, Json(b): Json<Account>) -> R {
    online(&app)?;
    let url = app.consult.sign_in(b.another).await?;
    let Json(mut v) = view(&app)?;
    v["visit"] = json!(url);
    Ok(Json(v))
}

async fn leave(State(app): S) -> R {
    app.consult.leave();
    view(&app)
}

async fn sign_out(State(app): S) -> R {
    app.consult.sign_out().await?;
    view(&app)
}

#[derive(Deserialize)]
struct Pick {
    model: String,
    on: bool,
}

async fn pick(State(app): S, Json(b): Json<Pick>) -> R {
    if b.on {
        app.consult.model(&b.model).await?;
    }
    app.consult.pick(&b.model, b.on)?;
    view(&app)
}

#[derive(Deserialize)]
struct Of {
    model: String,
}

/// Who offers a model.
async fn providers(State(app): S, Json(b): Json<Of>) -> R {
    online(&app)?;
    Ok(Json(json!(*app.consult.providers(&b.model).await?)))
}

#[derive(Deserialize)]
struct Choice {
    model: String,
    via: Via,
}

async fn via(State(app): S, Json(b): Json<Choice>) -> R {
    if b.via.needs_list() {
        online(&app)?;
    }
    app.consult.set_via(&b.model, b.via).await?;
    view(&app)
}

#[derive(Deserialize)]
struct Effort {
    model: String,
    effort: String,
}

async fn effort(State(app): S, Json(b): Json<Effort>) -> R {
    if !b.effort.is_empty() {
        online(&app)?;
    }
    app.consult.set_effort(&b.model, &b.effort).await?;
    view(&app)
}

#[derive(Deserialize)]
struct Limits {
    once: Option<f64>,
    month: Option<f64>,
    private: Option<bool>,
}

async fn limits(State(app): S, Json(b): Json<Limits>) -> R {
    app.consult.limits(b.once, b.month, b.private)?;
    view(&app)
}

#[derive(Deserialize)]
struct NewRole {
    name: String,
    #[serde(default)]
    about: String,
}

async fn role(State(app): S, Json(b): Json<NewRole>) -> R {
    app.consult.set_role(&b.name, &b.about)?;
    view(&app)
}

async fn group(State(app): S, Json(b): Json<Group>) -> R {
    app.consult.set_group(b)?;
    view(&app)
}
