//! The web page reader (`basalt-addons`, `web`) in a chat: the tool, what the user is asked before a site is read, and
//! the route of the Add-ons page for it.
use std::sync::Arc;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use basalt_addons::web::{fetch, DESCRIPTION, TOOL};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agents::{tool, Agent};
use crate::app::App;
use crate::folders::Bad;
use crate::runloop::{Ctx, Mode};
use crate::tools::{hold, kept};
use crate::turns::Turns;

const BLOCKED: &str = "The user blocked the internet for you.";

/// Whether models may read pages now.
pub fn is_on(app: &App) -> bool {
    app.addons.web().on && !app.settings.get().block_internet
}

pub fn give(agent: &mut Agent) {
    let url = json!({"url": {"type": "string", "description": "Full address, with https://"}});
    agent.tools.push(tool(TOOL, DESCRIPTION, url, &["url"]));
}

/// Run a call of the reader; None when `name` is another tool.
pub async fn exec(
    ctx: &Arc<Ctx>,
    agent: &Agent,
    name: &str,
    args: &Value,
    turns: &Arc<Turns>,
    t: usize,
    max: usize,
) -> Option<Result<String, String>> {
    if name != TOOL || !agent.tools.iter().any(|t| t["function"]["name"] == TOOL) {
        return None;
    }
    tokio::select! {
        r = read(ctx, args, turns, t, max) => Some(r),
        () = ctx.cancel.cancelled() => {
            turns.deny_waiting(t);
            Some(Ok("The user stopped this call.".into()))
        }
    }
}

async fn read(ctx: &Arc<Ctx>, args: &Value, turns: &Arc<Turns>, t: usize, max: usize) -> Result<String, String> {
    let app = &ctx.app;
    let url = fetch::address(args["url"].as_str().unwrap_or(""))?;
    let site = fetch::site(&url);
    // reading changes nothing, so plan mode asks like any other
    if ctx.mode() != Mode::Auto && !app.addons.web().sites.contains(&site) {
        let id = format!("a_{}", &basalt_common::util::random_token()[..12]);
        let card = json!({"id": id, "kind": "web", "url": url.as_str(), "site": site, "always": true});
        let d = hold(ctx, turns, t, card).await?;
        if !d.yes {
            let why = d.reason.trim();
            let colon = if why.is_empty() { "." } else { ": " };
            return Ok(format!("The user denied this call{colon}{why}"));
        }
        if d.always {
            app.addons.allow_site(&site, true)?;
        }
    }
    // it may have changed while the card waited
    if app.settings.get().block_internet {
        return Err(BLOCKED.into());
    }
    let page = fetch::page(url).await?;
    turns.edit(t, |x| x["note"] = json!(page.title));
    let title = page.title.map(|t| format!("Title: {t}\n")).unwrap_or_default();
    let words = if page.text.trim().is_empty() { "(The page has no words.)" } else { &page.text };
    Ok(kept(ctx, turns, t, "web", format!("{title}Address: {}\n\n{words}", page.url), max))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/a/v1/addons/web", post(change))
}

/// Switches the reader, or a site that is read without asking.
#[derive(Deserialize)]
struct Change {
    site: Option<String>,
    on: bool,
}

async fn change(State(app): State<Arc<App>>, Json(b): Json<Change>) -> Result<Json<Value>, Bad> {
    match b.site {
        Some(site) => app.addons.allow_site(&site, b.on)?,
        None => app.addons.switch_web(b.on)?,
    }
    Ok(Json(crate::addons::view(&app)))
}
