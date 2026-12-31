//! MCP servers (`basalt-addons`) in a chat: the tools a model gets of them, what the user is asked before one runs and
//! while it does, what it answers, and the routes of the Add-ons page for them.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use basalt_addons::mcp::client::Asker;
use basalt_addons::mcp::config::{pasted, Config};
use basalt_addons::mcp::oauth::came_back;
use basalt_addons::mcp::servers::{Listing, Servers, Status, Want};
use basalt_addons::mcp::tools::{self, Part, Tool};
use basalt_addons::skills::guidance;
use basalt_addons::skills::served::{path, Served};
use basalt_addons::store::Added;
use base64::Engine;
use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::process::Command;

use crate::agents::{tool, Agent, Kind};
use crate::app::App;
use crate::folders::Bad;
use crate::runloop::{Ctx, Mode};
use crate::tools::{hold, kept};
use crate::turns::Turns;

type S = State<Arc<App>>;
type R = Result<Json<Value>, Bad>;

/// How long the page waits for a server that starts before it shows it as starting.
const SOON: std::time::Duration = std::time::Duration::from_millis(400);
/// How often a question of a server is put again after an answer that does not fit it.
const TRIES: usize = 5;

/// A server as it is started for a chat in `project`.
pub fn want(app: &App, server: &Added, project: Option<&Path>) -> Want {
    wanted(app, server.name.clone(), server.config.clone(), project)
}

pub fn wanted(app: &App, name: String, config: Config, project: Option<&Path>) -> Want {
    Want {
        name,
        config,
        dir: project.unwrap_or(app.addons.running.home()).to_path_buf(),
        offline: app.settings.get().block_internet,
        prepare: Some(if app.settings.get().block_internet { offline } else { online }),
    }
}

fn online(_cmd: &mut Command) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if let Some(path) = crate::work::process::login_path::known() {
        _cmd.env("PATH", path);
    }
    Ok(())
}
fn offline(cmd: &mut Command) -> Result<(), String> {
    online(cmd)?;
    crate::work::offline::cut_off(cmd)
}

/// Start a server; with `now`, also when it failed a moment ago.
pub async fn start(running: Arc<Servers>, want: Want, now: bool) {
    #[cfg(target_os = "macos")]
    crate::work::process::login_path::get().await;
    // the page and the calls tell what went wrong
    let _ = running.start(want, now).await;
}

/// What the servers that are on offer an agent.
#[derive(Clone, Debug, Default)]
pub struct Offered {
    /// Each server and tool, by the name the model calls it.
    tools: Vec<(String, String, Tool)>,
    /// What servers say about themselves.
    said: Vec<(String, String)>,
    /// Some have documents to read.
    resources: bool,
    /// The model takes images.
    pictures: bool,
    plugins: crate::plugins::Offered,
}

impl Offered {
    /// What there is for a chat in `project`. The servers start meanwhile: a tool that is called waits for its own.
    pub fn to(app: &App, project: Option<&Path>, pictures: bool) -> Offered {
        let plugins = crate::plugins::Offered::to(app, project);
        let mut out = Offered { pictures, plugins, ..Default::default() };
        for server in app.addons.servers().into_iter().filter(|s| s.on) {
            let want = want(app, &server, project);
            if let Some(listing) = app.addons.running.listing(&want.name, &want.dir, &want.config) {
                let Listing { tools, instructions, resources, .. } = &*listing;
                out.tools
                    .extend(tools.iter().map(|t| (tools::name(&server.name, &t.name), server.name.clone(), t.clone())));
                out.resources |= resources;
                if let Some(said) = instructions.clone().filter(|_| !tools.is_empty()) {
                    out.said.push((server.name.clone(), said));
                }
            }
            tokio::spawn(start(app.addons.running.clone(), want, false));
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty() && !self.resources && self.plugins.is_empty()
    }

    pub fn instructions(&self) -> Option<String> {
        tools::instructions(self.said.iter().map(|(server, said)| (server.as_str(), said.as_str())))
    }

    /// Add the tools to an agent. One never takes the name of another.
    pub fn give(mut self, agent: &mut Agent) {
        let words = |d: &str| json!({"type": "string", "description": d});
        if self.resources {
            let server = words(tools::SERVER_DESCRIPTION);
            let list = json!({"server": server});
            agent.tools.push(tool(tools::LIST_RESOURCES, tools::LIST_RESOURCES_DESCRIPTION, list, &[]));
            let read = json!({"server": server, "uri": words(tools::URI_DESCRIPTION)});
            agent.tools.push(tool(tools::READ_RESOURCE, tools::READ_RESOURCE_DESCRIPTION, read, &["server", "uri"]));
        }
        self.tools.retain(|(name, server, t)| {
            let free = !agent.tools.iter().any(|x| x["function"]["name"] == *name);
            if free {
                agent.tools.push(t.told(server));
            }
            free
        });
        self.plugins.give(agent);
        agent.mcp = self;
    }
}

/// Where a call runs and shows.
pub struct Place<'a> {
    pub ctx: &'a Arc<Ctx>,
    turns: &'a Arc<Turns>,
    t: usize,
    pictures: bool,
    max: usize,
}

/// Run a call of a tool of a server or a plugin; None when `name` is none.
pub async fn exec(
    ctx: &Arc<Ctx>,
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
    let place = Place { ctx, turns, t, pictures: agent.mcp.pictures, max };
    let call = async {
        if let Some((_, server, tool)) = agent.mcp.tools.iter().find(|x| x.0 == name) {
            return Some(place.call(project, server, tool, args, agent.kind == Kind::Talk).await);
        }
        if let Some(answer) = agent.mcp.plugins.exec(&place, project, name, args, agent.kind == Kind::Talk).await {
            return Some(answer);
        }
        match name {
            tools::LIST_RESOURCES if agent.mcp.resources => Some(place.list(project, args).await),
            tools::READ_RESOURCE if agent.mcp.resources => Some(place.read(project, args).await),
            _ => None,
        }
    };
    tokio::select! {
        // a call that is none of these goes on to its own tool, which also answers a stop
        biased;
        r = call => r,
        () = ctx.cancel.cancelled() => {
            turns.deny_waiting(t);
            Some(Ok("The user stopped this call.".into()))
        }
    }
}

impl Place<'_> {
    /// The server called `name`, which may have been switched off since the reply began.
    fn server(&self, name: &str) -> Result<Added, String> {
        let servers = self.ctx.app.addons.servers();
        servers.into_iter().find(|s| s.name == name && s.on).ok_or_else(|| format!("MCP server \"{name}\" is not on"))
    }

    fn asker(&self) -> Arc<Questions> {
        Arc::new(Questions { ctx: self.ctx.clone(), turns: self.turns.clone(), t: self.t })
    }

    async fn call(
        &self,
        project: Option<&Path>,
        server: &str,
        tool: &Tool,
        args: &Value,
        talk: bool,
    ) -> Result<String, String> {
        let (app, server) = (&self.ctx.app, self.server(server)?);
        let allow = || app.addons.allow_tool(&server.name, &tool.name, true);
        let allowed = server.allow.contains(&tool.name);
        if let Some(denied) = self.denied(&server.name, tool, args, talk, allowed, allow).await? {
            return Ok(denied);
        }
        let answer = app.addons.running.call(want(app, &server, project), &tool.name, args, self.asker()).await?;
        self.shown(&answer)
    }

    /// Show the call of a tool, and ask the user unless it is `allowed` to run. Answers what the model hears when it
    /// may not; `allow` keeps that the user always allows it.
    pub async fn denied(
        &self,
        of: &str,
        tool: &Tool,
        args: &Value,
        talk: bool,
        allowed: bool,
        allow: impl Fn() -> Result<(), String>,
    ) -> Result<Option<String>, String> {
        self.turns.edit(self.t, |x| x["mcp"] = json!({"server": of, "tool": title(tool)}));
        // a plain chat has no modes
        let mode = if talk { Mode::Ask } else { self.ctx.mode() };
        let free = match mode {
            Mode::Auto => true,
            Mode::Ask => allowed,
            Mode::Plan => allowed && tool.read_only,
        };
        if !free {
            let pending = json!({"id": new_id(), "kind": "mcp", "server": of, "tool": title(tool),
                "args": args, "always": mode == Mode::Ask});
            let d = hold(self.ctx, self.turns, self.t, pending).await?;
            if !d.yes {
                let why = d.reason.trim();
                let colon = if why.is_empty() { "." } else { ": " };
                return Ok(Some(format!("The user denied this call{colon}{why}")));
            }
            if d.always {
                allow()?;
            }
        }
        Ok(None)
    }

    /// The chat, the reply and the call this is, as a plugin gets them.
    pub fn at(&self) -> Value {
        crate::plugins::at(self.turns, self.t)
    }

    /// What a tool answered, as the model gets it.
    pub fn shown(&self, answer: &Value) -> Result<String, String> {
        Ok(self.pieces(tools::answer(answer)?))
    }

    async fn list(&self, project: Option<&Path>, args: &Value) -> Result<String, String> {
        let app = &self.ctx.app;
        let named = args["server"].as_str().filter(|s| !s.is_empty());
        let servers = match named {
            Some(name) => vec![self.server(name)?],
            None => app.addons.servers().into_iter().filter(|s| s.on).collect(),
        };
        let (mut all, mut failed) = (vec![], vec![]);
        for s in servers {
            match app.addons.running.resources(want(app, &s, project)).await {
                Ok((resources, templates)) => all.extend(tools::listed(&s.name, &resources, &templates)),
                Err(e) => failed.push(e),
            }
        }
        self.turns.edit(self.t, |x| x["note"] = json!(crate::results::plural(all.len(), "document", "documents")));
        let lines = all.iter().map(Value::to_string).chain(failed).collect::<Vec<_>>().join("\n");
        let text = if lines.is_empty() { "There are none.".into() } else { lines };
        Ok(kept(self.ctx, self.turns, self.t, "mcp", text, self.max))
    }

    async fn read(&self, project: Option<&Path>, args: &Value) -> Result<String, String> {
        let need = |k: &str| args[k].as_str().ok_or_else(|| format!("{} needs \"{k}\"", tools::READ_RESOURCE));
        let (app, server, uri) = (&self.ctx.app, self.server(need("server")?)?, need("uri")?);
        // the path of a skill's file is Basalt's own, and no address on the server
        let skill = path(uri).and_then(|(id, _)| crate::served::skills(app, project).into_iter().find(|s| s.id == id));
        if let Some(s) = skill {
            return Err(format!(
                "{uri} is a file of skill {}, not an MCP resource. Read it with the read tool at that exact path.",
                s.id
            ));
        }
        let v = app.addons.running.read(want(app, &server, project), uri, self.asker()).await?;
        Ok(self.pieces(tools::contents(&v)))
    }

    /// What an answer is to the model, with its first picture on the turn.
    fn pieces(&self, parts: Vec<Part>) -> String {
        let (mut texts, mut pictures) = (vec![], 0);
        for part in parts {
            texts.push(match part {
                Part::Text(t) => t,
                Part::File { label, mime, bytes } => self.saved(&label, &mime, &bytes),
                Part::Picture { mime, data } => {
                    pictures += 1;
                    self.picture(&mime, &data, pictures)
                }
            });
        }
        let text = texts.join("\n");
        if text.is_empty() {
            return "(It answered nothing.)".into();
        }
        kept(self.ctx, self.turns, self.t, "mcp", text, self.max)
    }

    fn picture(&self, mime: &str, data: &str, n: usize) -> String {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else {
            return "[A picture came damaged]".into();
        };
        if !self.pictures || n > 1 {
            // a result carries one picture, and not every model sees any
            return self.saved("picture", mime, &bytes);
        }
        match crate::work::image::shown(&bytes, "the picture", false) {
            Ok(v) => {
                self.turns.edit(self.t, |x| x["image"] = json!(v.image));
                format!("[Picture attached ({}\u{d7}{})]", v.width, v.height)
            }
            Err(e) => format!("[{e}]"),
        }
    }

    fn saved(&self, label: &str, mime: &str, bytes: &[u8]) -> String {
        let kind = mime.split(';').next().unwrap_or("").rsplit(['/', '+', '.']).next().unwrap_or("");
        let kind: String = kind.chars().filter(char::is_ascii_alphanumeric).take(12).collect();
        let kind = if kind.is_empty() || kind == "stream" { "bin" } else { &kind };
        let what = format!("Binary resource {label} ({mime}, {} bytes)", bytes.len());
        match self.ctx.app.outputs.save_file(&self.turns.chat(), "mcp", kind, bytes) {
            Ok(path) => format!("[{what} saved to {}]", path.display()),
            Err(e) => format!("[{what} could not be saved: {e}]"),
        }
    }
}

fn title(t: &Tool) -> &str {
    t.title.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or(&t.name)
}
fn new_id() -> String {
    format!("a_{}", &basalt_common::util::random_token()[..12])
}

/// Puts what a server asks during a call to the user, on the turn of the call.
struct Questions {
    ctx: Arc<Ctx>,
    turns: Arc<Turns>,
    t: usize,
}

impl Asker for Questions {
    fn ask<'a>(&'a self, server: &'a str, question: &'a Value) -> BoxFuture<'a, Value> {
        Box::pin(async move {
            // the turn shows the call again afterwards, not its last question
            let before = self.turns.read(|ts| [ts[self.t]["pending"].clone(), ts[self.t]["decided"].clone()]);
            let answer = self.put(server, question).await;
            self.turns.edit(self.t, |x| {
                let [pending, decided] = before;
                x["pending"] = pending;
                x["decided"] = decided;
            });
            self.turns.flush();
            answer.unwrap_or_else(|_| json!({"action": "cancel"}))
        })
    }
}

impl Questions {
    async fn hold(&self, mut card: Value) -> Result<Option<String>, String> {
        card["id"] = json!(new_id());
        self.turns.edit(self.t, |x| x["decided"] = Value::Null);
        let d = hold(&self.ctx, &self.turns, self.t, card).await?;
        Ok(d.yes.then_some(d.reason))
    }

    /// The result of `elicitation/create`: an address to open, or the fields of a form one after the other.
    async fn put(&self, server: &str, question: &Value) -> Result<Value, String> {
        let message = question["message"].as_str().unwrap_or("");
        if question["mode"] == "url" {
            let url = question["url"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://"));
            let Some(url) = url else { return Ok(json!({"action": "decline"})) };
            let card = json!({"kind": "visit", "server": server, "message": message, "url": url});
            let action = if self.hold(card).await?.is_some() { "accept" } else { "decline" };
            return Ok(json!({"action": action}));
        }
        let schema = &question["requestedSchema"];
        let fields: Vec<(&String, &Value)> = schema["properties"].as_object().into_iter().flatten().collect();
        let needed = |k: &str| schema["required"].as_array().is_some_and(|r| r.iter().any(|x| x == k));
        let mut content = Map::new();
        if fields.is_empty() {
            let card = json!({"kind": "question", "server": server, "message": message, "confirm": true});
            if self.hold(card).await?.is_none() {
                return Ok(json!({"action": "decline"}));
            }
        }
        for (i, (key, field)) in fields.iter().enumerate() {
            let mut card = json!({"kind": "question", "server": server, "message": message,
                "field": field["title"].as_str().unwrap_or(key), "about": field["description"],
                "options": options(field).iter().map(|o| &o.1).collect::<Vec<_>>(), "optional": !needed(key),
                "several": field["type"] == "array", "start": field["default"], "step": [i + 1, fields.len()]});
            let mut tries = 0;
            let value = loop {
                let Some(said) = self.hold(card.clone()).await? else { return Ok(json!({"action": "decline"})) };
                match value(field, said.trim(), needed(key)) {
                    Ok(v) => break v,
                    Err(e) if tries < TRIES => card["problem"] = json!(e),
                    Err(_) => return Ok(json!({"action": "cancel"})),
                }
                tries += 1;
            };
            content.extend(value.map(|v| ((*key).clone(), v)));
        }
        Ok(json!({"action": "accept", "content": content}))
    }
}

/// The values a field allows, each with the words for it.
fn options(field: &Value) -> Vec<(Value, String)> {
    let field = if field["type"] == "array" { &field["items"] } else { field };
    if field["type"] == "boolean" {
        return vec![(json!(true), "Yes".into()), (json!(false), "No".into())];
    }
    let word = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    if let Some(list) = field["oneOf"].as_array().or(field["anyOf"].as_array()) {
        return list.iter().map(|o| (o["const"].clone(), word(o.get("title").unwrap_or(&o["const"])))).collect();
    }
    let names = field["enumNames"].as_array();
    let name = |i: usize, v: &Value| word(names.and_then(|n| n.get(i)).unwrap_or(v));
    field["enum"].as_array().into_iter().flatten().enumerate().map(|(i, v)| (v.clone(), name(i, v))).collect()
}

/// What the user wrote as the value of a field; None for one that was left empty.
pub(crate) fn value(field: &Value, said: &str, needed: bool) -> Result<Option<Value>, String> {
    if said.is_empty() {
        return if needed { Err("This is needed.".into()) } else { Ok(None) };
    }
    let options = options(field);
    let pick = |s: &str| {
        let found = options.iter().find(|(v, name)| name.eq_ignore_ascii_case(s) || v.as_str() == Some(s));
        found.map(|o| o.0.clone()).ok_or_else(|| format!("{s} is not one of the choices."))
    };
    let number = |v: Option<f64>| {
        let v = v.ok_or("Enter a number.")?;
        let limit = |k: &str| field[k].as_f64();
        match (limit("minimum"), limit("maximum")) {
            (Some(min), _) if v < min => Err(format!("It must be at least {min}.")),
            (_, Some(max)) if v > max => Err(format!("It must be at most {max}.")),
            _ => Ok(()),
        }
    };
    Ok(Some(match field["type"].as_str() {
        Some("array") => {
            let words = said.split(',').map(str::trim).filter(|w| !w.is_empty());
            json!(words
                .map(|w| if options.is_empty() { Ok(json!(w)) } else { pick(w) })
                .collect::<Result<Vec<_>, _>>()?)
        }
        _ if !options.is_empty() => pick(said)?,
        Some("integer") => {
            let n = said.parse::<i64>().map_err(|_| "Enter a whole number.")?;
            number(Some(n as f64))?;
            json!(n)
        }
        Some("number") => {
            let n = said.parse::<f64>().ok().filter(|n| n.is_finite());
            number(n)?;
            json!(n)
        }
        _ => {
            let (n, limit) = (said.chars().count() as u64, |k: &str| field[k].as_u64());
            if limit("minLength").is_some_and(|m| n < m) || limit("maxLength").is_some_and(|m| n > m) {
                return Err(format!("It has {n} characters, which is too few or too many."));
            }
            json!(said)
        }
    }))
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/a/v1/mcp", get(all).post(add))
        .route("/a/v1/mcp/take", post(take))
        .route("/a/v1/mcp/switch", post(switch))
        .route("/a/v1/mcp/start", post(again))
        .route("/a/v1/mcp/sign-in", post(sign_in))
        .route("/a/v1/mcp/sign-in/leave", post(leave))
        .route("/a/v1/mcp/sign-out", post(sign_out))
        .route("/a/v1/mcp/allow", post(allow))
        .route("/a/v1/mcp/remove", post(remove))
}

/// What the page shows: the servers with their tools, and those that other programs have.
fn view(app: &App) -> Value {
    let running = &app.addons.running;
    let one = |s: &Added| {
        let listing = running.listing(&s.name, running.home(), &s.config);
        let tools: Vec<&Tool> = listing.iter().flat_map(|l| &l.tools).collect();
        let skills = listing.as_ref().map(|l| running.skills(&s.name, l)).unwrap_or_default();
        let about = |s: &Served| json!({"name": s.id, "description": s.description});
        let told: Vec<_> = skills.iter().map(Served::told).collect();
        let listed = guidance(told.iter()).map_or(0, |g| g.len());
        let prompts = listing.iter().flat_map(|l| &l.prompts);
        let prompts = prompts.map(|p| json!({"name": p.command(&s.name), "description": p.description}));
        let size: usize = tools.iter().map(|t| t.told(&s.name).to_string().len()).sum();
        let said = listing.as_ref().and_then(|l| l.instructions.as_ref()).map_or(0, String::len);
        let (state, error) = match running.status(&s.name) {
            _ if running.is_signing(&s.name) => ("signing", None),
            Status::SignIn(e) => ("sign_in", Some(e)),
            Status::Failed(e) => ("failed", Some(e)),
            Status::Starting => ("starting", None),
            Status::Running => ("running", None),
            Status::Off => ("off", None),
        };
        let told = |t: &&Tool| {
            json!({"name": t.name, "title": title(t), "description": t.description, "read_only": t.read_only,
                "allowed": s.allow.contains(&t.name)})
        };
        json!({"name": s.name, "on": s.on, "runs": s.config.runs(), "given": s.config.given(), "state": state,
            "remote": s.config.is_remote(), "signed_in": running.is_signed_in(&s.name), "error": error, "tools": tools.iter().map(told).collect::<Vec<_>>(), "size": size + said + listed,
            "skills": skills.iter().map(about).collect::<Vec<_>>(), "prompts": prompts.collect::<Vec<_>>()})
    };
    let mut offered = app.addons.offered(None);
    for f in app.work.folders() {
        let more = app.addons.offered(Some(&f.path));
        offered.extend(more.into_iter().filter(|o| !offered.contains(o)).collect::<Vec<_>>());
    }
    let offered = offered.iter().map(|o| {
        json!({"name": o.server.name, "runs": o.server.config.runs(), "given": o.server.config.given(), "from": o.from})
    });
    json!({"servers": app.addons.servers().iter().map(one).collect::<Vec<_>>(), "offered": offered.collect::<Vec<_>>()})
}

async fn all(State(app): S) -> R {
    Ok(Json(view(&app)))
}

#[derive(Deserialize)]
struct Pasted {
    text: String,
}

/// Add what was pasted; or finish a sign-in, when it is the address the browser ended at.
async fn add(State(app): S, Json(b): Json<Pasted>) -> R {
    if let Some((url, state)) = came_back(&b.text) {
        if !app.addons.running.came_back(url, &state) {
            return Err("This address belongs to a sign-in that is over. Press Sign in again.".to_owned().into());
        }
        return Ok(Json(view(&app)));
    }
    app.addons.add_servers(pasted(&b.text)?)?;
    Ok(Json(view(&app)))
}

#[derive(Deserialize)]
struct Found {
    name: String,
    from: PathBuf,
}

/// Add a server that another program has.
async fn take(State(app): S, Json(b): Json<Found>) -> R {
    let places = std::iter::once(None).chain(app.work.folders().into_iter().map(|f| Some(f.path)));
    let mut all = places.flat_map(|p| app.addons.offered(p.as_deref()));
    let found = all.find(|o| o.server.name == b.name && o.from == b.from);
    let found = found.ok_or_else(|| format!("{} is no longer in {}", b.name, b.from.display()))?;
    app.addons.add_servers(vec![found.server])?;
    Ok(Json(view(&app)))
}

/// Start a server so that the page can show what it has, and wait for it a moment.
async fn show(app: &App, name: &str) {
    if let Some(s) = app.addons.servers().into_iter().find(|s| s.name == name && s.on) {
        let _ = tokio::time::timeout(SOON, start(app.addons.running.clone(), want(app, &s, None), true)).await;
    }
}

#[derive(Deserialize)]
struct Switch {
    name: String,
    on: bool,
}

async fn switch(State(app): S, Json(b): Json<Switch>) -> R {
    app.addons.switch_server(&b.name, b.on).await?;
    show(&app, &b.name).await;
    Ok(Json(view(&app)))
}

#[derive(Deserialize)]
struct Of {
    name: String,
}

async fn again(State(app): S, Json(b): Json<Of>) -> R {
    show(&app, &b.name).await;
    Ok(Json(view(&app)))
}

/// Begin to sign in. The answer has the address to open in the browser as `visit`.
async fn sign_in(State(app): S, Json(b): Json<Of>) -> R {
    let server = app.addons.servers().into_iter().find(|s| s.name == b.name && s.on);
    let server = server.ok_or_else(|| format!("{} is not on", b.name))?;
    let url = app.addons.running.sign_in(want(&app, &server, None)).await?;
    let mut v = view(&app);
    v["visit"] = json!(url);
    Ok(Json(v))
}

async fn leave(State(app): S, Json(b): Json<Of>) -> R {
    app.addons.running.leave(&b.name);
    Ok(Json(view(&app)))
}

async fn sign_out(State(app): S, Json(b): Json<Of>) -> R {
    app.addons.running.sign_out(&b.name).await?;
    show(&app, &b.name).await;
    Ok(Json(view(&app)))
}

async fn remove(State(app): S, Json(b): Json<Of>) -> R {
    app.addons.remove_server(&b.name).await?;
    Ok(Json(view(&app)))
}

#[derive(Deserialize)]
struct Allow {
    name: String,
    tool: String,
    on: bool,
}

async fn allow(State(app): S, Json(b): Json<Allow>) -> R {
    app.addons.allow_tool(&b.name, &b.tool, b.on)?;
    Ok(Json(view(&app)))
}

#[cfg(test)]
pub fn shown_for_test(ctx: &Arc<Ctx>, turns: &Arc<Turns>, t: usize, parts: Vec<Part>, max: usize) -> String {
    Place { ctx, turns, t, pictures: true, max }.pieces(parts)
}
