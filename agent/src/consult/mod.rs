//! Consult (`basalt-consult`) in a chat: models outside this computer are asked, and the local model works with their
//! answers. A consultation is a call of the `consult` tool, so it is kept, shown and read like any other step. The app
//! starts one with a message (`consult` on its turn), and from there on the model can ask further by itself.
//!
//! `asking` holds one consultation, `talk` what a model has heard and said before, `handsoff` the job the local model
//! leads by itself, and `routes` the page of the app.
mod asking;
pub mod handsoff;
mod routes;
mod talk;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use axum::http::StatusCode;
use basalt_consult::store::{Who, MODELS_MAX};
use basalt_consult::workflows;
use serde::Deserialize;
use serde_json::{json, Value};

pub use routes::routes;

use crate::agents::{tool, Agent, Kind};
use crate::api::Bad;
use crate::app::App;
use crate::runloop::Ctx;
use crate::turns::Turns;
use crate::work::Folder;

pub const TOOL: &str = "consult";
const BLOCKED: &str = "The user blocked the internet for you, so no model can be asked.";

/// What the user chose in the app, on the turn of their message.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct Order {
    workflow: String,
    who: Vec<Who>,
    /// One after the other, each with the answers before its own.
    in_turn: bool,
    /// Files the user picked; the local model picks them when there are none.
    files: Vec<String>,
    /// Go on with what was asked before, without looking first.
    again: bool,
    /// The local model leads the whole job, within `limit` dollars.
    hands_off: bool,
    limit: f64,
}

fn order(turn: &Value) -> Option<Order> {
    let v = Some(&turn["consult"]).filter(|v| turn["role"] == "user" && v.is_object())?;
    serde_json::from_value(v.clone()).ok()
}

/// The models the user chose for what the chat is in now.
fn chosen(turns: &[Value]) -> Vec<String> {
    let o = turns.iter().rev().find_map(order).unwrap_or_default();
    o.who.into_iter().map(|w| w.model).collect()
}

/// Refuse a message whose consultation cannot begin.
pub fn check(app: &App, v: &Value, busy: bool) -> Result<(), Bad> {
    if v.is_null() {
        return Ok(());
    }
    let o: Order = serde_json::from_value(v.clone()).map_err(|e| format!("consult: {e}"))?;
    if busy {
        let why = "Wait until the model is ready and has finished its reply.";
        return Err(Bad(StatusCode::CONFLICT, why.into()));
    }
    online(app)?;
    if o.who.is_empty() || o.who.len() > MODELS_MAX {
        return Err(format!("Choose one to {MODELS_MAX} models to ask.").into());
    }
    if !o.hands_off && workflows::of(&o.workflow).is_none() {
        return Err(format!("There is no workflow {}.", o.workflow).into());
    }
    if o.hands_off && !(o.limit.is_finite() && (0. ..=1000.).contains(&o.limit)) {
        return Err("The limit goes from 0 to 1000 dollars.".to_owned().into());
    }
    Ok(())
}

fn online(app: &App) -> Result<(), String> {
    if app.settings.get().block_internet {
        return Err(BLOCKED.into());
    }
    if !app.consult.ready() {
        return Err("Add a connection and choose models on the Add-ons page first.".into());
    }
    Ok(())
}

/// Before a reply: a message that asks for a consultation has it first, and a chat with one lets the model ask further.
pub async fn begin(ctx: &Arc<Ctx>, turns: &Arc<Turns>, agent: Option<Agent>) -> Option<Agent> {
    let Some((o, now)) = turns.read(|t| {
        let at = t.iter().rposition(|x| order(x).is_some())?;
        Some((order(&t[at])?, at + 1 == t.len()))
    }) else {
        return agent;
    };
    let mut agent = agent.unwrap_or_else(crate::addons::plain);
    if online(&ctx.app).is_ok() {
        give(&ctx.app, &mut agent, &o);
    }
    if now {
        start(ctx, turns, &agent, o).await;
    }
    Some(agent)
}

/// The tools for a chat with a consultation.
fn give(app: &App, agent: &mut Agent, o: &Order) {
    let picked = app.consult.picked();
    let models: Vec<&String> =
        o.who.iter().map(|w| &w.model).chain(if o.hands_off { &[][..] } else { &picked }).collect();
    let mut ids: Vec<&String> = vec![];
    models.into_iter().for_each(|m| {
        if !ids.contains(&m) {
            ids.push(m)
        }
    });
    let roles: Vec<String> = app.consult.roles().into_iter().map(|r| r.id).collect();
    let who = json!({"type": "array", "description": "The models to ask, each in a role",
        "items": {"type": "object", "properties": {"model": {"type": "string", "enum": ids},
            "role": {"type": "string", "enum": roles}}, "required": ["model", "role"]}});
    let props = json!({
        "ask": {"type": "string", "description": "What they are to do, with all they need to know"},
        "who": who,
        "files": {"type": "array", "items": {"type": "string"}, "description": "Files of the folder they need to see"},
        "in_turn": {"type": "boolean", "description": "Each also reads the answers of those before it"},
        "fresh": {"type": "boolean", "description": "Start over instead of going on with what each model was told \
        before"},
    });
    agent.tools.push(tool(
        TOOL,
        "Ask stronger models outside this computer. They see only what you write, the files you name, and what they \
         were asked before in this chat. It costs the user money: ask when their judgment is worth it, and check what \
         they say.",
        props,
        &["ask", "who"],
    ));
    if o.hands_off {
        handsoff::give(agent);
    }
    if agent.kind == Kind::Talk && !agent.tools.iter().any(|t| t["function"]["name"] == "read") {
        agent.tools.push(crate::addons::reader());
    }
}

/// What the message asked for, as a call the model made: it then reads the result as its own.
async fn start(ctx: &Arc<Ctx>, turns: &Arc<Turns>, agent: &Agent, o: Order) {
    let id = format!("c_{}", &basalt_common::util::random_token()[..12]);
    let name = if o.hands_off { handsoff::START } else { TOOL };
    let args = if o.hands_off {
        json!({})
    } else {
        {
            let about = workflows::of(&o.workflow).map_or("", |w| w.name);
            json!({"ask": about, "workflow": o.workflow, "who": o.who})
        }
    };
    let call = json!({"id": id, "type": "function", "function": {"name": name, "arguments": args.to_string()}});
    turns.push(json!({"role": "assistant", "content": "", "reasoning": "", "tool_calls": [call]}));
    let t = turns.push(json!({"role": "tool", "tool_call_id": id, "content": ""}));
    turns.flush();
    let max = crate::size::per_result(ctx.model.max_context, 1);
    let work = async {
        if o.hands_off {
            return Ok(handsoff::instructions(o.limit));
        }
        asking::ordered(ctx, folder(agent), turns, t, &o, max).await
    };
    let out = stoppable(ctx, turns, t, work).await.unwrap_or_else(|e| format!("Error: {e}"));
    turns.edit(t, |x| x["content"] = json!(out));
    turns.flush();
    if let Err(e) = turns.checkpoint(&ctx.app) {
        turns.edit(t, |x| x["note"] = json!(e));
    }
}

fn folder(agent: &Agent) -> Option<&Folder> {
    match &agent.kind {
        Kind::Work(f) | Kind::Sub(f) => Some(f),
        Kind::Talk | Kind::Salty => None,
    }
}

/// `work`, unless the user stops the reply first.
async fn stoppable(
    ctx: &Arc<Ctx>,
    turns: &Arc<Turns>,
    t: usize,
    work: impl std::future::Future<Output = Result<String, String>>,
) -> Result<String, String> {
    tokio::select! {
        r = work => r,
        () = ctx.cancel.cancelled() => {
            turns.deny_waiting(t);
            asking::stopped(turns, t);
            Ok("The user stopped this.".into())
        }
    }
}

/// Run a call of a consultation; None when `name` is another tool.
pub async fn exec(
    ctx: &Arc<Ctx>,
    agent: &Agent,
    name: &str,
    args: &Value,
    turns: &Arc<Turns>,
    t: usize,
    max: usize,
) -> Option<Result<String, String>> {
    let mine = matches!(name, TOOL | handsoff::BRIEF | handsoff::VERIFY);
    if !mine || !agent.tools.iter().any(|t| t["function"]["name"] == name) {
        return None;
    }
    let work = async {
        match name {
            handsoff::BRIEF => handsoff::brief(ctx, args, turns, t).await,
            handsoff::VERIFY => handsoff::verify(args, turns, t),
            _ => asking::called(ctx, folder(agent), args, turns, t, max).await,
        }
    };
    Some(stoppable(ctx, turns, t, work).await)
}
