//! The add-ons (`basalt-addons`) in a chat: what a model is told of them, the tools it gets for them, what `/name` in a
//! message does, and the routes of the Add-ons page.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use basalt_addons::skills::served::Served;
use basalt_addons::skills::{self, Skill};
use basalt_addons::store::Store;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agents::{tool, Agent, Kind};
use crate::app::App;
use crate::folders::Bad;
use crate::results::describe;
use crate::turns::Turns;
use crate::work::fs;

type S = State<Arc<App>>;
type R = Result<Json<Value>, Bad>;

const READS_FULL_PATHS: &str = "The files of a skill are read, listed and searched by their full path.";

/// The agent of a plain chat, which has only what is added to it.
pub fn plain() -> Agent {
    Agent {
        name: "The assistant",
        prompt: String::new(),
        tools: vec![],
        max_rounds: 0,
        serial_tasks: false,
        last_round: "",
        kind: Kind::Talk,
        mcp: Default::default(),
    }
}

/// `read` for a plain chat: skills, and what is kept of a long result.
pub fn reader() -> Value {
    tool(
        "read",
        "Read a text file of a skill, or a result that was cut. Lines come numbered; read long files in parts.",
        json!({"path": {"type": "string", "description": "Full path"},
            "from": {"type": "integer", "description": "First line, from 1"},
            "limit": {"type": "integer", "description": "How many lines"}}),
        &["path"],
    )
}

/// `agent` with the add-ons that are on for a chat in `project`. A plain chat, whose model may have no agent, gets one.
/// `pictures` when the model takes images.
pub fn equip(app: &App, agent: Option<Agent>, project: Option<&Path>, pictures: bool) -> Option<Agent> {
    let active = app.addons.active(project);
    let servers = crate::mcp::Offered::to(app, project, pictures);
    let web = crate::webpage::is_on(app);
    let served = crate::served::skills(app, project);
    let skilled = !active.is_empty() || !served.is_empty();
    if !skilled && servers.is_empty() && !web {
        return agent;
    }
    let mut agent = agent.unwrap_or_else(plain);
    let mut parts = vec![std::mem::take(&mut agent.prompt)];
    let told: Vec<Skill> = active.iter().cloned().chain(served.iter().map(Served::told)).collect();
    parts.extend(skills::guidance(told.iter()));
    if !active.is_empty() {
        parts.push(READS_FULL_PATHS.into());
    }
    if !served.is_empty() {
        parts.push(crate::served::READS.into());
    }
    parts.extend(servers.instructions());
    agent.prompt = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n");
    let words = |d: &str| json!({"type": "string", "description": d});
    if skilled {
        let id = json!({"id": words(skills::ID_DESCRIPTION)});
        agent.tools.push(tool(skills::TOOL, skills::TOOL_DESCRIPTION, id, &["id"]));
    }
    if agent.kind == Kind::Talk {
        // also for what is kept of a long result
        agent.tools.push(reader());
        if skilled {
            let list = "List the files and subfolders of a skill.";
            agent.tools.push(tool("list", list, json!({"path": words("Full path")}), &["path"]));
        }
    }
    if web {
        crate::webpage::give(&mut agent);
    }
    servers.give(&mut agent);
    Some(agent)
}

/// Run a call that is about add-ons; None when it is not, and the chat's other tools answer it.
pub fn exec(
    app: &App,
    agent: &Agent,
    name: &str,
    args: &Value,
    turns: &Arc<Turns>,
    t: usize,
    max: usize,
) -> Option<Result<String, String>> {
    let project = match &agent.kind {
        Kind::Work(f) | Kind::Sub(f) => Some(f.path.as_path()),
        Kind::Talk => None,
        Kind::Salty => return None,
    };
    if !agent.tools.iter().any(|t| t["function"]["name"] == name) {
        return None;
    }
    let path = args["path"].as_str().unwrap_or("");
    if name == skills::TOOL {
        let id = args["id"].as_str().unwrap_or("");
        let Some(skill) = app.addons.active(project).into_iter().find(|s| s.id == id) else {
            return Some(Err(format!("Unable to load skill {id}")));
        };
        turns.edit(t, |x| x["skill"] = json!(skill.id));
        return Some(Ok(skill.text()));
    }
    if !matches!(name, "read" | "list" | "search") || path.starts_with(crate::outputs::PREFIX) {
        return None;
    }
    let found = Path::new(path).is_absolute().then(|| Store::inside(&app.addons.active(project), path)).flatten();
    let Some(file) = found else {
        let nowhere = || Err(format!("{path}: only the files of the skills that are on can be read here"));
        return (agent.kind == Kind::Talk).then(nowhere);
    };
    Some(look(name, path, &file, args, max).map(|r| noted(name, &r, turns, t, max)))
}

/// What `look` found, as the model gets it, with its size on the turn.
pub fn noted(name: &str, found: &Value, turns: &Arc<Turns>, t: usize, max: usize) -> String {
    let (text, note) = describe(name, found, max);
    turns.edit(t, |x| x["note"] = json!(note));
    text
}

/// `read`, `list` or `search` of a skill's file or folder, which the model calls `path`.
pub fn look(name: &str, path: &str, file: &Path, args: &Value, max: usize) -> Result<Value, String> {
    let n = |k: &str| args[k].as_u64().map(|v| v as usize);
    if name == "read" {
        return fs::read_part(file, path, n("from").unwrap_or(1), n("limit"), max).map(|r| json!(r));
    }
    let (mut result, key) = if name == "list" {
        (json!({"entries": fs::tree(file, "", n("depth").unwrap_or(2))?}), "entries")
    } else {
        let query = args["query"].as_str().ok_or("search needs \"query\"")?;
        let literal = args["literal"] == true;
        if file.is_file() {
            return fs::search_in([(file.to_path_buf(), path.to_owned())], query, literal).map(|f| json!(f));
        }
        (json!(fs::search(file, "", query, literal)?), "hits")
    };
    for e in result[key].as_array_mut().into_iter().flatten() {
        e["path"] = json!(format!("{}/{}", path.trim_end_matches('/'), e["path"].as_str().unwrap_or("")));
    }
    Ok(result)
}

/// The skill a message starts with (`/name`, then a space or nothing more), the longest name that fits.
pub fn named<'a>(message: &str, skills: &'a [Skill]) -> Option<&'a Skill> {
    let rest = message.strip_prefix('/')?;
    let fits = |s: &&Skill| {
        rest.strip_prefix(s.id.as_str()).is_some_and(|r| r.is_empty() || r.starts_with(char::is_whitespace))
    };
    skills.iter().filter(fits).max_by_key(|s| s.id.len())
}

/// A question joins chat `id`: the skill it starts with goes along with it, as it is now.
pub fn asked(app: &App, id: &str, turn: &mut Value) {
    let message = turn["content"].as_str().unwrap_or("").to_owned();
    if turn["role"] != "user" || !message.starts_with('/') || turn["skill"].is_object() {
        return;
    }
    let Some(s) = app.session(id).filter(|s| !s.ephemeral) else { return };
    let folder = crate::projects::path(&s.folder.lock().unwrap()).map(Path::to_path_buf);
    if let Some(skill) = named(&message, &app.addons.active(folder.as_deref())) {
        turn["skill"] = json!({"id": skill.id, "name": skill.name, "text": skill.text()});
    }
}

/// The words of a question as the model gets them: the skill it started goes before them, and a prompt in their place.
pub fn words(turn: &Value) -> String {
    let content = turn["content"].as_str().unwrap_or("");
    match turn["skill"]["text"].as_str() {
        Some(prompt) if turn["skill"]["instead"] == true => prompt.into(),
        Some(skill) => format!("{skill}\n\n{content}"),
        None => content.into(),
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/a/v1/addons", get(all))
        .route("/a/v1/addons/names", get(names))
        .route("/a/v1/addons/skills", post(switch))
        .route("/a/v1/addons/sources", post(add))
        .route("/a/v1/addons/sources/remove", post(remove))
        .route("/a/v1/addons/refresh", post(refresh))
}

/// What the Add-ons page shows: every skill of this computer and of the open projects, and the added places.
pub fn view(app: &App) -> Value {
    let mut list: Vec<Value> = Vec::new();
    let mut add = |project: Option<&crate::work::Folder>| {
        for f in app.addons.skills(project.map(|p| p.path.as_path())) {
            let s = f.skill;
            if list.iter().any(|x| x["path"] == json!(s.path)) {
                continue;
            }
            let told = skills::guidance(std::iter::once(&s))
                .map_or(0, |_| s.id.len() + s.name.len() + s.description.as_deref().map_or(0, str::len));
            list.push(json!({"id": s.id, "name": s.name, "description": s.description, "path": s.path, "on": f.on,
                "offered": s.offered(), "listed": told, "size": s.content.len(), "project": project.map(|p| &p.name)}));
        }
    };
    add(None);
    app.work.folders().iter().for_each(|p| add(Some(p)));
    list.sort_by_key(|s| s["id"].as_str().unwrap_or("").to_lowercase());
    json!({"skills": list, "sources": app.addons.sources(), "own": app.addons.own(), "web": app.addons.web()})
}

async fn all(State(app): S) -> R {
    Ok(Json(view(&app)))
}

#[derive(Deserialize)]
struct Of {
    /// The id of the chat's project.
    folder: Option<String>,
}

/// What `/` offers in a chat.
async fn names(State(app): S, Query(q): Query<Of>) -> R {
    let folder = q.folder.map(|id| app.work.folder(&id)).transpose()?;
    let project = folder.as_ref().map(|f| f.path.as_path());
    let active = app.addons.active(project);
    let mut list: Vec<Value> = active.iter().map(|s| json!({"id": s.id, "description": s.description})).collect();
    let more = crate::commands::names(&app, project);
    list.retain(|s| !more.iter().any(|c| c["id"] == s["id"]));
    list.extend(more);
    Ok(Json(json!({"skills": list})))
}

#[derive(Deserialize)]
struct Switch {
    paths: Vec<PathBuf>,
    on: bool,
}

async fn switch(State(app): S, Json(b): Json<Switch>) -> R {
    app.addons.switch_skills(&b.paths, b.on)?;
    Ok(Json(view(&app)))
}

#[derive(Deserialize)]
struct Place {
    source: String,
}

/// The page with what could not be fetched.
fn with_failed(app: &App, failed: Vec<String>) -> R {
    let mut v = view(app);
    v["failed"] = json!(failed);
    Ok(Json(v))
}

fn online(app: &App) -> Result<(), String> {
    if app.settings.get().block_internet {
        return Err("The internet is blocked. Allow it to fetch skills from the web.".into());
    }
    Ok(())
}

async fn add(State(app): S, Json(b): Json<Place>) -> R {
    if b.source.trim().starts_with("http") {
        online(&app)?;
    }
    let failed = app.addons.add_source(&b.source).await?;
    with_failed(&app, failed)
}

async fn remove(State(app): S, Json(b): Json<Place>) -> R {
    app.addons.remove_source(&b.source)?;
    Ok(Json(view(&app)))
}

async fn refresh(State(app): S) -> R {
    online(&app)?;
    let failed = app.addons.refresh().await;
    with_failed(&app, failed)
}
