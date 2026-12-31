//! The conversation with one server: which revision of MCP it speaks, what it offers, and calls to it. Follows
//! opencode's `core/src/mcp/client.ts`, and the MCP SDK under it for the handshake.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, oneshot, Notify};
use tokio_util::sync::CancellationToken;

use super::config::{Config, Protocol, Reach, SignIn, Timeout};
use super::oauth::{Login, Logins};
use super::prompts::Prompt;
use super::servers::Listing;
use super::stdio::{Event, Launch, Prepare, Program};
use super::tools::Tool;
use super::web::{self, Web};
use crate::skills::served;

const STARTUP: Duration = Duration::from_secs(30);
const CATALOG: Duration = Duration::from_secs(30);
const EXECUTION: Duration = Duration::from_secs(12 * 60 * 60);
/// How long a server has to say whether it speaks the newest revision before it is taken for an older one.
const PROBE: Duration = Duration::from_secs(5);
const MODERN: &str = "2026-07-28";
/// The revisions with a handshake, the newest first.
const LEGACY: [&str; 5] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05", "2024-10-07"];
/// How often a call may come back asking for more before it is given up.
const ROUNDS: usize = 10;
const PAGES: usize = 100;
/// How long to wait before a question is asked again.
const WAITS: [Duration; 2] = [Duration::from_millis(250), Duration::from_secs(1)];
/// The code for headers that do not say the same as the message.
const HEADERS: i64 = -32020;
/// What a server may have lists of, and tell when they change. A list of skills changes with that of the documents.
const KINDS: [&str; 3] = ["tools", "prompts", "resources"];
/// How long to wait before listening for changes again, doubled each time.
const LISTEN_AGAIN: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(30));

/// Why a request failed.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    Timeout,
    /// The connection ended before the answer.
    Closed(String),
    /// The server answered with an error.
    Said {
        code: i64,
        message: String,
    },
    Other(String),
    /// The server could not be asked at all.
    Unreachable(String),
    Http {
        status: u16,
        message: String,
    },
    /// Only the user can go on, by signing in.
    SignIn(String),
    /// The sign-in does not reach this far.
    Scope(String),
    /// The server no longer knows this connection. What was asked was not done.
    Expired,
}

impl Fault {
    /// Whether the same question may be answered in a moment.
    fn passes(&self) -> bool {
        match self {
            Fault::Unreachable(_) => true,
            Fault::Http { status, .. } => matches!(status, 408 | 429 | 500 | 502..=599),
            _ => false,
        }
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Fault::Timeout => f.write_str("Request timed out"),
            Fault::Expired => f.write_str("The server ended the session"),
            Fault::Closed(m) | Fault::Other(m) | Fault::Unreachable(m) | Fault::SignIn(m) | Fault::Scope(m) => {
                f.write_str(m)
            }
            Fault::Said { message: m, .. } | Fault::Http { message: m, .. } => f.write_str(m),
        }
    }
}

/// Puts a server's question to the user while a call runs. Takes the parameters of `elicitation/create` and answers its
/// result.
pub trait Asker: Send + Sync {
    fn ask<'a>(&'a self, server: &'a str, question: &'a Value) -> BoxFuture<'a, Value>;
}

/// What carries the messages.
enum Wire {
    Program(Program),
    Web(Web),
}

impl Wire {
    fn send(&self, message: &Value) -> bool {
        match self {
            Wire::Program(p) => p.send(message),
            Wire::Web(w) => w.send(message),
        }
    }
    fn stop(&self) {
        match self {
            Wire::Program(p) => p.stop(),
            Wire::Web(w) => w.stop(),
        }
    }
    async fn close(&self) {
        match self {
            Wire::Program(p) => p.close().await,
            Wire::Web(w) => w.close().await,
        }
    }
}

struct Shared {
    name: String,
    wire: Wire,
    next: AtomicI64,
    waiting: Mutex<HashMap<i64, oneshot::Sender<Result<Value, Fault>>>>,
    /// Why the connection is over.
    ended: Mutex<Option<Fault>>,
    over: CancellationToken,
    root: PathBuf,
    /// Those of the calls that run, the latest last.
    askers: Mutex<Vec<(i64, Arc<dyn Asker>)>>,
    /// The list of tools, prompts or documents changed.
    changed: Arc<Notify>,
}

pub struct Client {
    shared: Arc<Shared>,
    modern: bool,
    capabilities: Value,
    pub instructions: Option<String>,
    timeout: Timeout,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.shared.over.cancel();
        self.shared.wire.stop();
    }
}

/// Takes a request back when its caller no longer waits for it.
struct Asked<'a> {
    shared: &'a Shared,
    id: i64,
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        if self.shared.waiting.lock().unwrap().remove(&self.id).is_some() {
            let params = json!({"requestId": self.id, "reason": "The user stopped it"});
            self.shared.wire.send(&json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": params}));
        }
    }
}

impl Shared {
    async fn request(&self, method: &str, params: Value, limit: Option<Duration>) -> Result<Value, Fault> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        let _asked = Asked { shared: self, id };
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if self.over.is_cancelled() || !self.wire.send(&message) {
            self.waiting.lock().unwrap().remove(&id);
            return Err(self.closed());
        }
        let answer = async { rx.await.unwrap_or_else(|_| Err(self.closed())) };
        match limit {
            Some(limit) => tokio::time::timeout(limit, answer).await.unwrap_or(Err(Fault::Timeout)),
            None => answer.await,
        }
    }

    fn closed(&self) -> Fault {
        self.ended.lock().unwrap().clone().unwrap_or_else(|| Fault::Closed("Connection closed".into()))
    }

    fn roots(&self) -> Value {
        const PLAIN: percent_encoding::AsciiSet = percent_encoding::NON_ALPHANUMERIC
            .remove(b'/')
            .remove(b':')
            .remove(b'-')
            .remove(b'_')
            .remove(b'.')
            .remove(b'~');
        let path = self.root.to_string_lossy().replace('\\', "/");
        let path = percent_encoding::utf8_percent_encode(path.trim_start_matches('/'), &PLAIN).to_string();
        json!({"roots": [{"uri": format!("file:///{path}")}]})
    }

    /// What the server asks for: the folder it works in, or something of the user.
    async fn answer(&self, method: &str, params: &Value) -> Result<Value, Value> {
        match method {
            "ping" => Ok(json!({})),
            "roots/list" => Ok(self.roots()),
            "elicitation/create" => {
                let asker = self.askers.lock().unwrap().last().map(|(_, a)| a.clone());
                match asker {
                    Some(a) => Ok(a.ask(&self.name, params).await),
                    None => Ok(json!({"action": "cancel"})),
                }
            }
            _ => Err(json!({"code": -32601, "message": "Method not found"})),
        }
    }

    fn got(self: &Arc<Self>, m: Value) {
        let Some(method) = m["method"].as_str() else {
            let Some(tx) = m["id"].as_i64().and_then(|id| self.waiting.lock().unwrap().remove(&id)) else { return };
            let answer = match m.get("error").filter(|e| !e.is_null()) {
                Some(e) => {
                    let message = e["message"].as_str().unwrap_or("The server answered with an error").to_owned();
                    Err(Fault::Said { code: e["code"].as_i64().unwrap_or(0), message })
                }
                None => Ok(m["result"].clone()),
            };
            let _ = tx.send(answer);
            return;
        };
        let Some(id) = m.get("id").cloned() else {
            if KINDS.iter().any(|k| method == format!("notifications/{k}/list_changed")) {
                self.changed.notify_one();
            }
            return;
        };
        let (shared, method, params) = (self.clone(), method.to_owned(), m["params"].clone());
        tokio::spawn(async move {
            let answer = tokio::select! {
                a = shared.answer(&method, &params) => a,
                () = shared.over.cancelled() => return,
            };
            let mut reply = json!({"jsonrpc": "2.0", "id": id});
            match answer {
                Ok(v) => reply["result"] = v,
                Err(e) => reply["error"] = e,
            }
            shared.wire.send(&reply);
        });
    }

    async fn listen(self: Arc<Self>, mut events: mpsc::UnboundedReceiver<Event>) {
        while let Some(event) = events.recv().await {
            match event {
                Event::Message(m) => self.got(m),
                Event::Failed(id, fault) => {
                    let asked = self.waiting.lock().unwrap().remove(&id);
                    if let Fault::SignIn(_) = fault {
                        *self.ended.lock().unwrap() = Some(fault.clone());
                    }
                    let signed_out = matches!(fault, Fault::SignIn(_));
                    asked.map(|tx| tx.send(Err(fault)));
                    if signed_out {
                        break;
                    }
                }
                Event::Closed(why) => {
                    *self.ended.lock().unwrap() = Some(Fault::Closed(why));
                    break;
                }
                Event::Refused(fault) => {
                    *self.ended.lock().unwrap() = Some(fault);
                    // the request that found out has its own answer
                    if let Some(Event::Failed(id, fault)) = events.recv().await {
                        self.waiting.lock().unwrap().remove(&id).map(|tx| tx.send(Err(fault)));
                    }
                    break;
                }
            }
        }
        self.over.cancel();
        // the others may have been done
        let why = self.closed().to_string();
        self.waiting.lock().unwrap().drain().for_each(|(_, tx)| {
            let _ = tx.send(Err(Fault::Closed(why.clone())));
        });
    }
}

fn info() -> Value {
    json!({"name": "basalt", "title": "Basalt", "version": env!("CARGO_PKG_VERSION")})
}
fn abilities(modern: bool) -> Value {
    let mut c = json!({"elicitation": {"form": {}, "url": {}}, "extensions": {served::EXTENSION: {}}});
    if !modern {
        c["roots"] = json!({});
    }
    c
}

/// What every request of the newest revision carries.
fn context() -> Map<String, Value> {
    let about = |k: &str| format!("io.modelcontextprotocol/{k}");
    Map::from_iter([
        (about("protocolVersion"), json!(MODERN)),
        (about("clientInfo"), info()),
        (about("clientCapabilities"), abilities(true)),
    ])
}

/// How to start a server.
pub struct Start<'a> {
    pub name: &'a str,
    /// With its settings filled in.
    pub config: &'a Config,
    /// The folder it works in, and what a relative `cwd` starts from.
    pub dir: &'a Path,
    pub home: &'a Path,
    pub prepare: Option<Prepare>,
    pub logins: &'a Arc<Logins>,
}

/// How an attempt to connect failed.
enum Refused {
    /// The program is worth starting again in this way.
    Again(Protocol),
    Failed(Fault),
}

/// A sign-in that does not reach as far as the server itself is of no use: only a new one helps.
fn signing(f: Fault) -> Fault {
    match f {
        Fault::Scope(why) => Fault::SignIn(why),
        f => f,
    }
}

fn ms(n: Option<u64>, or: Duration) -> Duration {
    n.map_or(or, Duration::from_millis)
}

impl Client {
    /// Start the server and agree on a revision. A server that ends or refuses when it is asked for the newest one is
    /// started again and asked for an older one.
    pub async fn connect(start: Start<'_>) -> Result<Client, Fault> {
        let startup = ms(start.config.timeout.startup, STARTUP);
        let (begun, mut waits) = (Instant::now(), WAITS.iter());
        let mut protocol = start.config.protocol;
        loop {
            // a program starts anew each time, and a server on the web shares the time among the tries
            let left = if start.config.is_remote() { startup.saturating_sub(begun.elapsed()) } else { startup };
            match Self::attempt(&start, protocol, left).await {
                Ok(c) => return Ok(c),
                Err(Refused::Again(p)) if p != protocol => protocol = p,
                Err(Refused::Again(_)) => return Err(Fault::Other("The server does not finish its start".into())),
                Err(Refused::Failed(f)) => match waits.next().filter(|_| f.passes()) {
                    Some(wait) if begun.elapsed() + *wait < startup => tokio::time::sleep(*wait).await,
                    _ => return Err(f),
                },
            }
        }
    }

    fn reach(start: &Start<'_>) -> Result<(Wire, mpsc::UnboundedReceiver<Event>), String> {
        let (command, cwd, environment) = match &start.config.reach {
            Reach::Local { command, cwd, environment } => (command, cwd, environment),
            Reach::Remote { url, headers, oauth } => {
                let url = reqwest::Url::parse(url).map_err(|e| format!("{url} is not a web address: {e}"))?;
                let headers = web::headers(headers)?;
                let login = match oauth {
                    // the user gave a key instead
                    _ if headers.contains_key("authorization") => None,
                    SignIn::Never(_) => None,
                    SignIn::With(o) => {
                        Some(Login::new(start.logins.clone(), start.name, &url, o.clone(), headers.clone()))
                    }
                };
                let (web, events) = Web::new(url, headers, login);
                return Ok((Wire::Web(web), events));
            }
        };
        let dir = match cwd.as_deref().filter(|c| !c.is_empty()) {
            None => start.dir.to_path_buf(),
            Some("~") => start.home.to_path_buf(),
            Some(c) => c.strip_prefix("~/").map_or_else(|| start.dir.join(c), |rest| start.home.join(rest)),
        };
        let environment = environment.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let launch = Launch { command, dir: &dir, environment, prepare: start.prepare };
        Program::start(launch).map(|(p, events)| (Wire::Program(p), events))
    }

    async fn attempt(start: &Start<'_>, protocol: Protocol, startup: Duration) -> Result<Client, Refused> {
        let (wire, events) = Self::reach(start).map_err(|e| Refused::Failed(Fault::Other(e)))?;
        let shared = Arc::new(Shared {
            name: start.name.to_owned(),
            wire,
            next: AtomicI64::new(1),
            waiting: Mutex::default(),
            ended: Mutex::default(),
            over: CancellationToken::new(),
            root: start.dir.to_path_buf(),
            askers: Mutex::default(),
            changed: Arc::default(),
        });
        tokio::spawn(shared.clone().listen(events));
        let timeout = start.config.timeout;
        // dropped on every way out but success, which ends the program
        let client = Client { shared, modern: false, capabilities: Value::Null, instructions: None, timeout };
        client.agree(protocol, startup).await
    }

    async fn agree(mut self, protocol: Protocol, startup: Duration) -> Result<Client, Refused> {
        let begun = Instant::now();
        if protocol != Protocol::Legacy {
            let limit = if protocol == Protocol::Auto { PROBE.min(startup) } else { startup };
            let asked = self.shared.request("server/discover", json!({"_meta": context()}), Some(limit)).await;
            match asked {
                Ok(v) if v["supportedVersions"].as_array().is_some_and(|a| a.contains(&json!(MODERN))) => {
                    self.modern = true;
                    self.told(&v);
                    return Ok(self);
                }
                Err(f @ (Fault::SignIn(_) | Fault::Scope(_) | Fault::Unreachable(_))) => {
                    return Err(Refused::Failed(signing(f)));
                }
                Ok(_) | Err(Fault::Said { .. }) if protocol == Protocol::Modern => {
                    let why = format!("The server does not speak MCP {MODERN}");
                    return Err(Refused::Failed(Fault::Other(why)));
                }
                Err(f) if protocol == Protocol::Modern => return Err(Refused::Failed(f)),
                // some older servers end when they are asked something they do not know
                Err(Fault::Closed(_)) => return Err(Refused::Again(Protocol::Legacy)),
                _ => {}
            }
        }
        let hello = json!({"protocolVersion": LEGACY[0], "capabilities": abilities(false), "clientInfo": info()});
        // a program that is asked late still gets its whole time
        let web = matches!(self.shared.wire, Wire::Web(_));
        let limit = if web { startup.saturating_sub(begun.elapsed()) } else { startup };
        let v = match self.shared.request("initialize", hello, Some(limit)).await {
            Ok(v) => v,
            Err(f) if web => return Err(Refused::Failed(signing(f))),
            // it took the question about the newest revision for its handshake
            Err(Fault::Said { .. }) if protocol == Protocol::Auto => return Err(Refused::Again(Protocol::Legacy)),
            Err(f) => return Err(Refused::Failed(f)),
        };
        let version = v["protocolVersion"].as_str().unwrap_or("");
        if !LEGACY.contains(&version) {
            let why = format!("The server speaks a version of MCP that is not supported: {version}");
            return Err(Refused::Failed(Fault::Other(why)));
        }
        self.told(&v);
        self.shared.wire.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        Ok(self)
    }

    fn told(&mut self, v: &Value) {
        self.capabilities = v["capabilities"].clone();
        self.instructions = v["instructions"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let tells = KINDS.iter().filter(|k| self.capabilities[**k]["listChanged"] == true);
        let wanted: Map<_, _> = tells.map(|k| (format!("{k}ListChanged"), json!(true))).collect();
        if self.modern && !wanted.is_empty() {
            tokio::spawn(follow(self.shared.clone(), wanted.into()));
        }
    }

    /// Ask again what changes nothing, when it failed for a reason that passes.
    async fn again(&self, method: &str, params: Value, limit: Duration) -> Result<Value, Fault> {
        for wait in WAITS {
            match self.request(method, params.clone(), limit).await {
                Err(f) if f.passes() || (matches!(f, Fault::Closed(_)) && !self.is_over()) => {
                    tokio::time::sleep(wait).await;
                }
                r => return r,
            }
        }
        self.request(method, params, limit).await
    }

    pub fn has(&self, what: &str) -> bool {
        self.capabilities[what].is_object()
    }

    /// Cancelled when the connection is over.
    pub fn ended(&self) -> CancellationToken {
        self.shared.over.clone()
    }

    pub fn is_over(&self) -> bool {
        self.shared.over.is_cancelled()
    }

    /// Why the connection is over.
    pub fn why_over(&self) -> Fault {
        self.shared.closed()
    }

    /// Told when the server says that what it offers changed.
    pub fn changes(&self) -> Arc<Notify> {
        self.shared.changed.clone()
    }

    pub async fn close(&self) {
        self.shared.wire.close().await;
    }

    async fn request(&self, method: &str, mut params: Value, limit: Duration) -> Result<Value, Fault> {
        if self.modern {
            let mut meta = context();
            meta.extend(params["_meta"].as_object().cloned().unwrap_or_default());
            params["_meta"] = json!(meta);
        }
        self.shared.request(method, params, Some(limit)).await
    }

    /// All entries of a list the server gives in pages.
    async fn list(&self, what: &str, key: &str) -> Result<Vec<Value>, Fault> {
        let (mut all, mut cursor) = (vec![], None);
        for _ in 0..PAGES {
            let params = cursor.map_or_else(|| json!({}), |c: Value| json!({"cursor": c}));
            let mut v = self.again(what, params, ms(self.timeout.catalog, CATALOG)).await?;
            match v[key].take() {
                Value::Array(a) => all.extend(a),
                _ => return Err(Fault::Other(format!("The server sent an invalid answer to {what}"))),
            }
            cursor = v.get("nextCursor").filter(|c| c.is_string()).cloned();
            if cursor.is_none() {
                break;
            }
        }
        Ok(all)
    }

    /// The tools it offers. One that cannot be used does not hide the others.
    pub async fn tools(&self) -> Result<Vec<Tool>, Fault> {
        if !self.has("tools") {
            return Ok(vec![]);
        }
        let mut tools: Vec<Tool> = self.list("tools/list", "tools").await?.iter().filter_map(Tool::read).collect();
        if let (Wire::Web(web), true) = (&self.shared.wire, self.modern) {
            let mut marks = HashMap::new();
            // what a tool marks wrongly cannot be sent as the server wants it
            tools.retain(|t| web::mirrored(&t.input).map(|m| marks.insert(t.name.clone(), m)).is_ok());
            web.mirror(marks);
        }
        Ok(tools)
    }

    /// Everything it offers. What `before` had stays where a list cannot be read now; without its tools it is of no use.
    pub async fn listing(&self, before: &Listing) -> Result<Listing, Fault> {
        let (tools, prompts, skills) = tokio::join!(self.tools(), self.prompts(), self.skills());
        Ok(Listing {
            tools: tools?,
            instructions: self.instructions.clone(),
            resources: self.has("resources"),
            prompts: prompts.unwrap_or_else(|_| before.prompts.clone()),
            skills: skills.unwrap_or_else(|_| before.skills.clone()),
        })
    }

    async fn prompts(&self) -> Result<Vec<Prompt>, Fault> {
        if !self.has("prompts") {
            return Ok(vec![]);
        }
        Ok(self.list("prompts/list", "prompts").await?.iter().filter_map(Prompt::read).collect())
    }

    pub async fn prompt(&self, name: &str, args: &Value, asker: Arc<dyn Asker>) -> Result<Value, Fault> {
        self.asking("prompts/get", json!({"name": name, "arguments": args}), asker).await
    }

    fn has_skills(&self) -> bool {
        self.has("resources") && self.capabilities["extensions"][served::EXTENSION].is_object()
    }

    /// The skills it lists, as it lists them.
    async fn skills(&self) -> Result<Vec<Value>, Fault> {
        if self.has_skills() {
            self.list("skills/list", "skills").await
        } else {
            Ok(vec![])
        }
    }

    /// The skill at `uri`, which it may not list.
    pub async fn skill(&self, uri: &str) -> Result<Value, Fault> {
        if !self.has_skills() {
            return Err(Fault::Other(format!("MCP server \"{}\" does not offer skills", self.shared.name)));
        }
        let mut v = self.again("skills/get", json!({"uri": uri}), ms(self.timeout.catalog, CATALOG)).await?;
        match v["skill"].take() {
            s if s["uri"] == uri => Ok(s),
            _ => Err(Fault::Other("The server sent an invalid answer to skills/get".into())),
        }
    }

    /// What there is to read: `{resources, templates}`. Not every server that has resources has templates.
    pub async fn resources(&self) -> Result<(Vec<Value>, Vec<Value>), Fault> {
        if !self.has("resources") {
            return Ok((vec![], vec![]));
        }
        let templates = self.list("resources/templates/list", "resourceTemplates");
        let (resources, templates) = tokio::join!(self.list("resources/list", "resources"), templates);
        Ok((resources?, templates.unwrap_or_default()))
    }

    pub async fn read(&self, uri: &str, asker: Arc<dyn Asker>) -> Result<Value, Fault> {
        self.asking("resources/read", json!({"uri": uri}), asker).await
    }

    /// Ask something that is not part of MCP, of a server that is Basalt's own.
    pub async fn own(&self, method: &str, params: Value) -> Result<Value, Fault> {
        self.request(method, params, ms(self.timeout.execution, EXECUTION)).await
    }

    pub async fn call(&self, tool: &str, args: &Value, asker: Arc<dyn Asker>) -> Result<Value, Fault> {
        let params = json!({"name": tool, "arguments": args});
        match self.asking("tools/call", params.clone(), asker.clone()).await {
            // the tool changed what it wants as headers
            Err(Fault::Said { code: HEADERS, .. }) if matches!(self.shared.wire, Wire::Web(_)) => {
                self.tools().await?;
                self.asking("tools/call", params, asker).await
            }
            r => r,
        }
    }

    /// A request during which the server may ask the user something.
    async fn asking(&self, method: &str, mut params: Value, asker: Arc<dyn Asker>) -> Result<Value, Fault> {
        let mine = self.shared.next.fetch_add(1, Ordering::Relaxed);
        self.shared.askers.lock().unwrap().push((mine, asker.clone()));
        let _done = Asking { shared: &self.shared, id: mine };
        // progress keeps a long call from looking dead to what is between; nobody else reads it
        params["_meta"] = json!({"progressToken": mine});
        for _ in 0..ROUNDS {
            let v = self.request(method, params.clone(), ms(self.timeout.execution, EXECUTION)).await?;
            if v["resultType"] != "input_required" {
                return Ok(v);
            }
            let mut answers = Map::new();
            for (key, q) in v["inputRequests"].as_object().into_iter().flatten() {
                let answer = match q["method"].as_str() {
                    Some("elicitation/create") => asker.ask(&self.shared.name, &q["params"]).await,
                    Some("roots/list") => self.shared.roots(),
                    other => {
                        let what = other.unwrap_or("something unknown");
                        return Err(Fault::Other(format!("The server asks for {what}, which Basalt does not offer")));
                    }
                };
                answers.insert(key.clone(), answer);
            }
            params["inputResponses"] = json!(answers);
            match v.get("requestState") {
                Some(state) => params["requestState"] = state.clone(),
                None => drop(params.as_object_mut().and_then(|p| p.remove("requestState"))),
            }
        }
        Err(Fault::Other(format!("The server asked for more {ROUNDS} times without finishing")))
    }
}

struct Asking<'a> {
    shared: &'a Shared,
    id: i64,
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.shared.askers.lock().unwrap().retain(|(id, _)| *id != self.id);
    }
}

/// Hold the request on which a server of the newest revision tells of changes, and ask again when it ends.
async fn follow(shared: Arc<Shared>, wanted: Value) {
    let mut wait = LISTEN_AGAIN.0;
    loop {
        let params = json!({"_meta": context(), "notifications": wanted});
        let over = shared.over.clone();
        let ended = tokio::select! {
            r = shared.request("subscriptions/listen", params, None) => r,
            () = over.cancelled() => return,
        };
        if matches!(ended, Err(Fault::Said { .. } | Fault::Http { .. } | Fault::Scope(_))) {
            return;
        }
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = over.cancelled() => return,
        }
        wait = (wait * 2).min(LISTEN_AGAIN.1);
        // what changed meanwhile was not told
        shared.changed.notify_one();
    }
}
