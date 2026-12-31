//! opencode's plugins (`basalt-addons`, `plugins`) in a chat: the tools and commands they bring, what their hooks change,
//! and the routes of the Add-ons page for them. A plugin that does not run changes nothing.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use basalt_addons::mcp::prompts::{self, Prompt};
use basalt_addons::mcp::servers::{Status, Want};
use basalt_addons::mcp::tools::Tool;
use basalt_addons::plugins::{About, Plugin, NEEDS_PARTS, PARTS};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::agents::{Agent, Kind};
use crate::app::App;
use crate::folders::Bad;
use crate::mcp::{start, wanted, Place};
use crate::runloop::Ctx;
use crate::turns::Turns;

type S = State<Arc<App>>;
type R = Result<Json<Value>, Bad>;

/// How long a message waits for plugins that start, so that they are there for it.
const READY: Duration = Duration::from_secs(20);
/// How long a hook may take.
const HOOK: Duration = Duration::from_secs(60);

fn want(app: &App, plugin: &Plugin, project: Option<&Path>) -> Result<Want, String> {
    Ok(wanted(app, plugin.target.clone(), app.addons.plugins.config(plugin)?, project))
}

/// Start the plugins that are on, for a chat in `project`.
pub async fn ready(app: &App, project: Option<&Path>) {
    let plugins = &app.addons.plugins;
    let all = plugins.on().into_iter().filter_map(|p| want(app, &p, project).ok());
    let all = futures_util::future::join_all(all.map(|w| start(plugins.running.clone(), w, false)));
    let _ = tokio::time::timeout(READY, all).await;
}

/// What the plugins that are on offer an agent: each with its tools, by the names the model calls them.
#[derive(Clone, Debug, Default)]
pub struct Offered(Vec<(Plugin, Tool)>);

impl Offered {
    pub fn to(app: &App, project: Option<&Path>) -> Self {
        let plugins = &app.addons.plugins;
        let of = |p: Plugin| {
            let tools = plugins.listing(&p, project).map(|l| l.tools.clone()).unwrap_or_default();
            tools.into_iter().map(move |t| (p.clone(), t))
        };
        Offered(plugins.on().into_iter().flat_map(of).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Add the tools to an agent. One never takes the name of another.
    pub fn give(&mut self, agent: &mut Agent) {
        self.0.retain(|(_, t)| {
            let free = !agent.tools.iter().any(|x| x["function"]["name"] == t.name);
            if free {
                agent.tools.push(told(t));
            }
            free
        });
    }

    /// Run a call of one of the tools; None when `name` is none.
    pub async fn exec(
        &self,
        place: &Place<'_>,
        project: Option<&Path>,
        name: &str,
        args: &Value,
        talk: bool,
    ) -> Option<Result<String, String>> {
        let (plugin, tool) = self.0.iter().find(|(_, t)| t.name == name)?;
        Some(self.call(place, project, plugin, tool, args, talk).await)
    }

    async fn call(
        &self,
        place: &Place<'_>,
        project: Option<&Path>,
        plugin: &Plugin,
        tool: &Tool,
        args: &Value,
        talk: bool,
    ) -> Result<String, String> {
        let (app, target) = (&place.ctx.app, &plugin.target);
        let plugins = &app.addons.plugins;
        // it may have been switched off, or allowed, since the reply began
        let plugin = plugins.on().into_iter().find(|p| p.target == *target);
        let plugin = plugin.ok_or_else(|| format!("Plugin \"{target}\" is not on"))?;
        let allow = || plugins.allow(target, &tool.name, true);
        let allowed = plugin.allow.contains(&tool.name);
        let name = id(app, &plugin, project);
        if let Some(denied) = place.denied(&name, tool, args, talk, allowed, allow).await? {
            return Ok(denied);
        }
        let params = json!({"name": tool.name, "arguments": args, "_meta": place.at()});
        let answer = plugins.running.own(want(app, &plugin, project)?, "tools/call", &params).await?;
        place.shown(&answer)
    }
}

fn told(t: &Tool) -> Value {
    json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.input}})
}

/// What a plugin calls itself, or where it is until it ran.
fn id(app: &App, plugin: &Plugin, project: Option<&Path>) -> String {
    let about = app.addons.plugins.listing(plugin, project).map(|l| About::of(&l).id);
    about.filter(|id| !id.is_empty()).unwrap_or_else(|| plugin.target.clone())
}

/// The chat, the reply and the call of turn `t`, as a plugin gets them.
pub fn at(turns: &Arc<Turns>, t: usize) -> Value {
    let call = turns.read(|ts| ts[t]["tool_call_id"].clone());
    json!({"session": turns.chat(), "call": call, "message": format!("{}-{t}", turns.chat())})
}

/// Let one plugin after the other change `event`, with what `took` makes of each answer. One that fails is passed over.
async fn each(
    app: &App,
    project: Option<&Path>,
    hook: &str,
    mut event: Value,
    mut took: impl FnMut(&mut Value, Value),
) -> Value {
    let plugins = &app.addons.plugins;
    for p in plugins.on() {
        let Ok(want) = want(app, &p, project) else { continue };
        // it has no such hook: nothing has to be sent
        let has = |l: &About| l.id.is_empty() || l.hooks.iter().any(|h| h == hook);
        if !plugins.listing(&p, project).is_none_or(|l| has(&About::of(&l))) {
            continue;
        }
        let params = json!({"name": hook, "event": event});
        match tokio::time::timeout(HOOK, plugins.running.own(want, "plugin/hook", &params)).await {
            Ok(Ok(answer)) if answer.as_object().is_some_and(|a| !a.is_empty()) => took(&mut event, answer),
            Ok(Ok(_)) => {}
            Ok(Err(e)) => eprintln!("basalt-agent: {hook}: {e}"),
            Err(_) => eprintln!("basalt-agent: {hook}: plugin {} took too long", p.target),
        }
    }
    event
}

/// Put what a plugin answered in the place of what it was sent.
fn merge(event: &mut Value, answer: Value) {
    for (k, v) in answer.as_object().into_iter().flatten() {
        event[k] = v.clone();
    }
}

fn project(agent: &Agent) -> Option<&Path> {
    match &agent.kind {
        Kind::Work(f) | Kind::Sub(f) => Some(f.path.as_path()),
        Kind::Talk | Kind::Salty => None,
    }
}

/// Run call `c` as the plugins want it: they may change it or refuse it, and change what it answered.
pub async fn call(
    ctx: &Arc<Ctx>,
    agent: &Agent,
    c: &Value,
    turns: &Arc<Turns>,
    t: usize,
    max: usize,
) -> Result<String, String> {
    let (app, name) = (&ctx.app, &c["function"]["name"]);
    let args = c["function"]["arguments"].as_str().filter(|s| !s.is_empty()).unwrap_or("{}");
    let args = serde_json::from_str::<Value>(args).ok().filter(Value::is_object);
    let (Some(args), true) = (args, agent.kind != Kind::Salty && !app.addons.plugins.on().is_empty()) else {
        return crate::tools::exec(ctx, agent, c, turns, t, max).await;
    };
    let project = project(agent);
    let mut event = at(turns, t);
    event["tool"] = name.clone();
    event["input"] = args.clone();
    let change = |event: &mut Value, answer: Value| {
        if event["refused"].is_null() {
            merge(event, answer);
        }
    };
    let mut event = tokio::select! {
        e = each(app, project, "tool.execute.before", event, change) => e,
        () = ctx.cancel.cancelled() => return Ok("The user stopped this call.".into()),
    };
    if let Some(why) = event["refused"].as_str() {
        return Err(why.to_owned());
    }
    let mut c = c.clone();
    if event["tool"] != *name || event["input"] != args {
        c["function"] = json!({"name": event["tool"], "arguments": event["input"].to_string()});
    }
    let done = crate::tools::exec(ctx, agent, &c, turns, t, max).await;
    // a question to the user has no answer yet
    if done.as_ref().is_ok_and(String::is_empty) {
        return done;
    }
    let (text, failed) = match &done {
        Ok(text) => (text, false),
        Err(e) => (e, true),
    };
    event["text"] = json!(text);
    event["failed"] = json!(failed);
    let event = tokio::select! {
        e = each(app, project, "tool.execute.after", event, merge) => e,
        () = ctx.cancel.cancelled() => return done,
    };
    let text = event["text"].as_str().unwrap_or("").to_owned();
    if failed {
        Err(text)
    } else {
        Ok(text)
    }
}

/// Let the plugins change the request for turn `m`. Answers the agent with the tools they left it, if they changed them.
pub async fn context(
    ctx: &Arc<Ctx>,
    turns: &Arc<Turns>,
    m: usize,
    agent: Option<&Agent>,
    sent: &mut Vec<Value>,
) -> Option<Agent> {
    let app = &ctx.app;
    if app.addons.plugins.on().is_empty() || agent.is_some_and(|a| a.kind == Kind::Salty) {
        return None;
    }
    let tools = json!(agent.map(|a| a.tools.as_slice()).unwrap_or_default());
    let mut event = at(turns, m);
    event["model"] = json!(ctx.model.name);
    event["tools"] = tools.clone();
    event["messages"] = json!(sent);
    let mut event = tokio::select! {
        e = each(app, agent.and_then(project), "session.context", event, merge) => e,
        () = ctx.cancel.cancelled() => return None,
    };
    if let Value::Array(messages) = event["messages"].take() {
        *sent = messages;
    }
    let left = event["tools"].take();
    let agent = agent.filter(|_| left != tools)?;
    Some(Agent { tools: serde_json::from_value(left).ok()?, ..agent.clone() })
}

/// The variables the plugins give a command.
pub async fn shell(app: &App, dir: &Path, command: &str, turns: &Arc<Turns>, t: usize) -> Vec<(String, String)> {
    if app.addons.plugins.on().is_empty() {
        return vec![];
    }
    let mut event = at(turns, t);
    event["command"] = json!(command);
    event["cwd"] = json!(dir);
    event["all"] = json!({});
    let more = |event: &mut Value, answer: Value| merge(&mut event["all"], answer["env"].clone());
    let event = each(app, Some(dir), "shell.create.before", event, more).await;
    let all = event["all"].as_object().into_iter().flatten();
    // a name that is none would keep the command from starting
    let fits = |k: &str| !k.is_empty() && !k.contains(['=', '\0']);
    all.filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
        .filter(|(k, v)| fits(k) && !v.contains('\0'))
        .collect()
}

/// What the plugins make of a message, as its turn keeps it; null when they leave it as it is.
pub async fn prompt(app: &App, project: Option<&Path>, chat: &str, message: &str) -> Value {
    let event = json!({"session": chat, "text": message});
    let event = each(app, project, "session.prompt", event, merge).await;
    match event["text"].as_str() {
        Some(text) if text != message => json!({"id": "plugin", "text": text, "instead": true}),
        _ => Value::Null,
    }
}

/// The commands of the plugins that are on.
pub fn commands(app: &App, project: Option<&Path>) -> Vec<(Plugin, Prompt)> {
    let plugins = &app.addons.plugins;
    let of = |p: Plugin| {
        let all = plugins.listing(&p, project).map(|l| l.prompts.clone()).unwrap_or_default();
        all.into_iter().map(move |c| (p.clone(), c))
    };
    plugins.on().into_iter().flat_map(of).collect()
}

/// What the command called `name` asks; None when no plugin has it.
pub async fn command(
    app: &App,
    project: Option<&Path>,
    chat: &str,
    name: &str,
    typed: &str,
) -> Option<Result<String, String>> {
    let (plugin, _) = commands(app, project).into_iter().find(|(_, c)| c.name == name)?;
    let params = json!({"name": name, "arguments": {"text": typed.trim(), "session": chat}});
    let run = async {
        let want = want(app, &plugin, project)?;
        let answer = app.addons.plugins.running.own(want, "prompts/get", &params).await;
        let text = prompts::text(&answer.map_err(|e| format!("/{name} failed: {e}"))?);
        if text.is_empty() {
            return Err(format!("/{name} is done. It has nothing to ask the model."));
        }
        Ok(text)
    };
    Some(run.await)
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/a/v1/plugins", get(all).post(add))
        .route("/a/v1/plugins/take", post(take))
        .route("/a/v1/plugins/switch", post(switch))
        .route("/a/v1/plugins/start", post(again))
        .route("/a/v1/plugins/update", post(update))
        .route("/a/v1/plugins/parts", post(parts))
        .route("/a/v1/plugins/allow", post(allow))
        .route("/a/v1/plugins/remove", post(remove))
}

/// What the page shows: the plugins with what they have, and those opencode has.
fn view(app: &App) -> Value {
    let plugins = &app.addons.plugins;
    let one = |p: &Plugin| {
        let listing = plugins.listing(p, None).unwrap_or_default();
        let about = About::of(&listing);
        let (state, error) = match plugins.running.status(&p.target) {
            Status::Failed(e) | Status::SignIn(e) => ("failed", Some(e)),
            Status::Starting => ("starting", None),
            Status::Running => ("running", None),
            Status::Off => ("off", None),
        };
        let needs = !plugins.has_parts() && error.as_ref().is_some_and(|e| e.contains(NEEDS_PARTS));
        let tools = listing.tools.iter().map(|t| {
            json!({"name": t.name, "title": t.name, "description": t.description, "allowed": p.allow.contains(&t.name)})
        });
        let size: usize = listing.tools.iter().map(|t| told(t).to_string().len()).sum();
        let commands = listing.prompts.iter().map(|c| json!({"name": c.name, "description": c.description}));
        let skills = listing.skills.iter().map(|s| json!({"name": s["id"], "description": s["description"]}));
        json!({"target": p.target, "name": if about.id.is_empty() { &p.target } else { &about.id }, "on": p.on,
            "package": p.is_package(), "state": state, "error": error, "needs_parts": needs, "size": size,
            "tools": tools.collect::<Vec<_>>(), "prompts": commands.collect::<Vec<_>>(),
            "skills": skills.collect::<Vec<_>>(), "hooks": about.hooks, "missing": about.missing})
    };
    let mut offered = plugins.offered(None);
    for f in app.work.folders() {
        let more = plugins.offered(Some(&f.path)).into_iter().filter(|o| !offered.contains(o));
        offered.extend(more.collect::<Vec<_>>());
    }
    let offered = offered.iter().map(|o| json!({"target": o.plugin.target, "from": o.from}));
    json!({"plugins": plugins.all().iter().map(one).collect::<Vec<_>>(), "offered": offered.collect::<Vec<_>>(),
        "parts": PARTS})
}

async fn all(State(app): S) -> R {
    Ok(Json(view(&app)))
}

fn online(app: &App) -> Result<(), String> {
    let blocked = app.settings.get().block_internet;
    (!blocked).then_some(()).ok_or_else(|| "The internet is blocked. Allow it to fetch plugins.".into())
}

async fn put(app: &App, plugin: Plugin) -> R {
    if plugin.is_package() {
        online(app)?;
    }
    app.addons.plugins.add(plugin).await?;
    Ok(Json(view(app)))
}

#[derive(Deserialize)]
struct Pasted {
    text: String,
}

async fn add(State(app): S, Json(b): Json<Pasted>) -> R {
    let plugin = app.addons.plugins.pasted(&b.text)?;
    put(&app, plugin).await
}

#[derive(Deserialize)]
struct Found {
    target: String,
    from: PathBuf,
}

/// Add a plugin that opencode has.
async fn take(State(app): S, Json(b): Json<Found>) -> R {
    let places = std::iter::once(None).chain(app.work.folders().into_iter().map(|f| Some(f.path)));
    let mut all = places.flat_map(|p| app.addons.plugins.offered(p.as_deref()));
    let found = all.find(|o| o.plugin.target == b.target && o.from == b.from);
    let found = found.ok_or_else(|| format!("{} is no longer in {}", b.target, b.from.display()))?;
    put(&app, found.plugin).await
}

/// Start a plugin so that the page can show what it has.
fn show(app: &App, target: &str) {
    if let Some(p) = app.addons.plugins.on().into_iter().find(|p| p.target == target) {
        if let Ok(want) = want(app, &p, None) {
            tokio::spawn(start(app.addons.plugins.running.clone(), want, true));
        }
    }
}

/// The page once a plugin that starts had a moment for it.
async fn soon(app: &App) -> R {
    tokio::time::sleep(Duration::from_millis(400)).await;
    Ok(Json(view(app)))
}

#[derive(Deserialize)]
struct Switch {
    target: String,
    on: bool,
}

async fn switch(State(app): S, Json(b): Json<Switch>) -> R {
    app.addons.plugins.switch(&b.target, b.on).await?;
    show(&app, &b.target);
    soon(&app).await
}

#[derive(Deserialize)]
struct Of {
    target: String,
}

async fn again(State(app): S, Json(b): Json<Of>) -> R {
    show(&app, &b.target);
    soon(&app).await
}

async fn update(State(app): S, Json(b): Json<Of>) -> R {
    online(&app)?;
    app.addons.plugins.update(&b.target).await?;
    show(&app, &b.target);
    soon(&app).await
}

/// Fetch opencode's own packages, which some plugins need.
async fn parts(State(app): S) -> R {
    online(&app)?;
    app.addons.plugins.fetch_parts().await?;
    app.addons.plugins.on().iter().for_each(|p| show(&app, &p.target));
    soon(&app).await
}

async fn remove(State(app): S, Json(b): Json<Of>) -> R {
    app.addons.plugins.remove(&b.target).await?;
    Ok(Json(view(&app)))
}

#[derive(Deserialize)]
struct Allow {
    target: String,
    tool: String,
    on: bool,
}

async fn allow(State(app): S, Json(b): Json<Allow>) -> R {
    app.addons.plugins.allow(&b.target, &b.tool, b.on)?;
    Ok(Json(view(&app)))
}

#[cfg(all(test, unix))]
#[path = "plugins_tests.rs"]
mod tests;
