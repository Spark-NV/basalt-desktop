//! The conversation with one server: which revision of MCP it speaks, what it offers, and calls to it. Follows
//! opencode's `core/src/mcp/client.ts`, and the MCP SDK under it for the handshake.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, oneshot, Notify};
use tokio_util::sync::CancellationToken;

use super::config::{Config, Protocol, Reach, Timeout};
use super::stdio::{Event, Launch, Prepare, Program};
use super::tools::Tool;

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
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Fault::Timeout => f.write_str("Request timed out"),
            Fault::Closed(m) | Fault::Said { message: m, .. } | Fault::Other(m) => f.write_str(m),
        }
    }
}

/// Puts a server's question to the user while a call runs. Takes the parameters of `elicitation/create` and answers its
/// result.
pub trait Asker: Send + Sync {
    fn ask<'a>(&'a self, server: &'a str, question: &'a Value) -> BoxFuture<'a, Value>;
}

struct Shared {
    name: String,
    program: Program,
    next: AtomicI64,
    waiting: Mutex<HashMap<i64, oneshot::Sender<Result<Value, Fault>>>>,
    /// Why the connection is over.
    ended: Mutex<Option<String>>,
    over: CancellationToken,
    root: PathBuf,
    /// Those of the calls that run, the latest last.
    askers: Mutex<Vec<(i64, Arc<dyn Asker>)>>,
    /// The list of tools changed.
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
        self.shared.program.stop();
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
            self.shared.program.send(&json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": params}));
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
        if self.over.is_cancelled() || !self.program.send(&message) {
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
        Fault::Closed(self.ended.lock().unwrap().clone().unwrap_or_else(|| "Connection closed".into()))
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
            if method == "notifications/tools/list_changed" {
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
            shared.program.send(&reply);
        });
    }

    async fn listen(self: Arc<Self>, mut events: mpsc::UnboundedReceiver<Event>) {
        while let Some(event) = events.recv().await {
            match event {
                Event::Message(m) => self.got(m),
                Event::Closed(why) => {
                    *self.ended.lock().unwrap() = Some(why);
                    break;
                }
            }
        }
        self.over.cancel();
        self.waiting.lock().unwrap().drain().for_each(|(_, tx)| {
            let _ = tx.send(Err(self.closed()));
        });
    }
}

fn info() -> Value {
    json!({"name": "basalt", "title": "Basalt", "version": env!("CARGO_PKG_VERSION")})
}
fn abilities(modern: bool) -> Value {
    let mut c = json!({"elicitation": {"form": {}, "url": {}}});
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
}

/// How an attempt to connect failed.
enum Refused {
    /// The program is worth starting again in this way.
    Again(Protocol),
    Failed(Fault),
}

fn ms(n: Option<u64>, or: Duration) -> Duration {
    n.map_or(or, Duration::from_millis)
}

impl Client {
    /// Start the server and agree on a revision. A server that ends or refuses when it is asked for the newest one is
    /// started again and asked for an older one.
    pub async fn connect(start: Start<'_>) -> Result<Client, String> {
        let protocol = start.config.protocol;
        match Self::attempt(&start, protocol).await {
            Ok(c) => Ok(c),
            Err(Refused::Failed(f)) => Err(f.to_string()),
            Err(Refused::Again(p)) => Self::attempt(&start, p).await.map_err(|r| match r {
                Refused::Failed(f) => f.to_string(),
                Refused::Again(_) => "The server does not finish its start".into(),
            }),
        }
    }

    async fn attempt(start: &Start<'_>, protocol: Protocol) -> Result<Client, Refused> {
        let Reach::Local { command, cwd, environment } = &start.config.reach;
        let dir = match cwd.as_deref().filter(|c| !c.is_empty()) {
            None => start.dir.to_path_buf(),
            Some("~") => start.home.to_path_buf(),
            Some(c) => c.strip_prefix("~/").map_or_else(|| start.dir.join(c), |rest| start.home.join(rest)),
        };
        let environment = environment.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let launch = Launch { command, dir: &dir, environment, prepare: start.prepare };
        let (program, events) = Program::start(launch).map_err(|e| Refused::Failed(Fault::Other(e)))?;
        let shared = Arc::new(Shared {
            name: start.name.to_owned(),
            program,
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
        client.agree(protocol).await
    }

    async fn agree(mut self, protocol: Protocol) -> Result<Client, Refused> {
        let startup = ms(self.timeout.startup, STARTUP);
        if protocol != Protocol::Legacy {
            let limit = if protocol == Protocol::Auto { PROBE.min(startup) } else { startup };
            let asked = self.shared.request("server/discover", json!({"_meta": context()}), Some(limit)).await;
            match asked {
                Ok(v) if v["supportedVersions"].as_array().is_some_and(|a| a.contains(&json!(MODERN))) => {
                    self.modern = true;
                    self.told(&v);
                    return Ok(self);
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
        let v = match self.shared.request("initialize", hello, Some(startup)).await {
            Ok(v) => v,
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
        self.shared.program.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        Ok(self)
    }

    fn told(&mut self, v: &Value) {
        self.capabilities = v["capabilities"].clone();
        self.instructions = v["instructions"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        if self.modern && self.capabilities["tools"]["listChanged"] == true {
            tokio::spawn(follow(self.shared.clone()));
        }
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
    pub fn why_over(&self) -> String {
        self.shared.closed().to_string()
    }

    /// Told when the server says that its tools changed.
    pub fn changes(&self) -> Arc<Notify> {
        self.shared.changed.clone()
    }

    pub async fn close(&self) {
        self.shared.program.close().await;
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
            let mut v = self.request(what, params, ms(self.timeout.catalog, CATALOG)).await?;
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
        Ok(self.list("tools/list", "tools").await?.iter().filter_map(Tool::read).collect())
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

    pub async fn call(&self, tool: &str, args: &Value, asker: Arc<dyn Asker>) -> Result<Value, Fault> {
        self.asking("tools/call", json!({"name": tool, "arguments": args}), asker).await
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
async fn follow(shared: Arc<Shared>) {
    let mut wait = LISTEN_AGAIN.0;
    loop {
        let params = json!({"_meta": context(), "notifications": {"toolsListChanged": true}});
        let over = shared.over.clone();
        let ended = tokio::select! {
            r = shared.request("subscriptions/listen", params, None) => r,
            () = over.cancelled() => return,
        };
        if matches!(ended, Err(Fault::Said { .. })) {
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
