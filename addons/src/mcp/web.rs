//! A server on the web, spoken to with Streamable HTTP: every message is a POST, and its answer is one JSON or a stream
//! of events. Follows the MCP SDK under opencode's `core/src/mcp/client.ts`.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use base64::Engine;
use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, Response, StatusCode, Url};
use serde_json::Value;
use tokio::sync::{mpsc, RwLock};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use super::client::Fault;
use super::oauth::{Challenge, Login};
use super::stdio::Event;

/// The largest message a server may send.
const MAX: usize = 16 << 20;
/// How often a stream that ended before its answer is taken up again without anything new.
const RESUMES: u32 = 2;
/// How long the server has to forget the session.
const FORGET: Duration = Duration::from_secs(1);
const AGAIN: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(30));

const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");
const VERSION: HeaderName = HeaderName::from_static("mcp-protocol-version");

/// The arguments of a tool that go along as headers: where each is, and its header.
pub type Mirrored = Vec<(Vec<String>, String)>;

pub struct Web {
    inner: Arc<Inner>,
}

struct Inner {
    http: reqwest::Client,
    url: Url,
    /// Set up by the user; they win over all others.
    headers: HeaderMap,
    login: Option<Login>,
    session: Mutex<Option<String>>,
    /// The revision agreed on with a handshake.
    version: Mutex<Option<String>>,
    events: mpsc::UnboundedSender<Event>,
    running: Mutex<HashMap<i64, AbortHandle>>,
    mirrored: Mutex<HashMap<String, Mirrored>>,
    /// Held until the server knows that the handshake is done: nothing else may reach it before.
    ready: Arc<RwLock<()>>,
    stop: CancellationToken,
}

/// A client for servers and their sign-in. It follows a redirect only on the same host, so that a key set up for one
/// server never reaches another.
pub fn client() -> reqwest::Client {
    basalt_common::fetch::install_tls_provider();
    let same = reqwest::redirect::Policy::custom(|to| {
        let from = to.previous().last();
        let same = from.is_some_and(|f| {
            f.host() == to.url().host() && (f.scheme() == to.url().scheme() || to.url().scheme() == "https")
        });
        if same && to.previous().len() < 10 {
            to.follow()
        } else {
            to.stop()
        }
    });
    reqwest::Client::builder()
        .redirect(same)
        .user_agent(concat!("basalt/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .build()
        .expect("TLS client")
}

/// Whether an address is on this computer.
pub fn is_here(url: &Url) -> bool {
    let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
    host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Why a request came to nothing.
pub fn unreachable(e: &reqwest::Error, url: &Url) -> Fault {
    let mut why: &dyn std::error::Error = e;
    while let Some(deeper) = why.source() {
        why = deeper;
    }
    let host = url.host_str().unwrap_or("the server");
    match e.is_connect() {
        true => Fault::Unreachable(format!("{host} cannot be reached: {why}")),
        false => Fault::Closed(format!("The connection to {host} broke: {why}")),
    }
}

pub fn headers(given: &std::collections::BTreeMap<String, String>) -> Result<HeaderMap, String> {
    let one = |(k, v): (&String, &String)| {
        let name = HeaderName::try_from(k.trim()).map_err(|_| format!("{k} is not the name of a header"))?;
        let value =
            HeaderValue::try_from(v.trim()).map_err(|_| format!("The value of the header {k} cannot be sent"))?;
        Ok((name, value))
    };
    given.iter().map(one).collect()
}

/// A text as the value of a header: as it is, or coded when a header cannot carry it.
fn carried(text: &str) -> String {
    let coded = text.starts_with("=?base64?") && text.ends_with("?=");
    let plain = !text.is_empty() && text == text.trim() && text.chars().all(|c| c == '\t' || (' '..='~').contains(&c));
    if plain && !coded {
        return text.to_owned();
    }
    format!("=?base64?{}?=", base64::engine::general_purpose::STANDARD.encode(text))
}

/// The arguments a tool's schema marks with `x-mcp-header`, or why its marks are invalid.
pub fn mirrored(schema: &Value) -> Result<Mirrored, String> {
    const INSIDE: [&str; 18] = [
        "items",
        "prefixItems",
        "contains",
        "additionalProperties",
        "unevaluatedProperties",
        "unevaluatedItems",
        "propertyNames",
        "patternProperties",
        "dependentSchemas",
        "oneOf",
        "anyOf",
        "allOf",
        "not",
        "if",
        "then",
        "else",
        "$defs",
        "definitions",
    ];
    fn visit(node: &Value, path: &[String], direct: bool, out: &mut Mirrored) -> Result<(), String> {
        if let Some(list) = node.as_array() {
            return list.iter().try_for_each(|n| visit(n, path, false, out));
        }
        let Some(map) = node.as_object() else { return Ok(()) };
        if let Some(header) = map.get("x-mcp-header") {
            let named = header.as_str().filter(|h| HeaderName::try_from(*h).is_ok());
            let kind = matches!(node["type"].as_str(), Some("string" | "integer" | "boolean"));
            let (Some(name), true, true, false) = (named, kind, direct, path.is_empty()) else {
                return Err(format!("{}: x-mcp-header is not valid here", path.join(".")));
            };
            if out.iter().any(|(_, h)| h.eq_ignore_ascii_case(name)) {
                return Err(format!("x-mcp-header {name} is there twice"));
            }
            out.push((path.to_vec(), name.to_owned()));
        }
        for (key, child) in node["properties"].as_object().into_iter().flatten() {
            visit(child, &[path, std::slice::from_ref(key)].concat(), direct, out)?;
        }
        for (key, child) in map.iter().filter(|(k, _)| INSIDE.contains(&k.as_str())) {
            let named = matches!(key.as_str(), "patternProperties" | "dependentSchemas" | "$defs" | "definitions");
            match child.as_object().filter(|_| named) {
                Some(all) => all.values().try_for_each(|c| visit(c, path, false, out))?,
                None => visit(child, path, false, out)?,
            }
        }
        Ok(())
    }
    let mut out = vec![];
    visit(schema, &[], true, &mut out)?;
    Ok(out)
}

/// What the headers of a request of the newest revision say about it.
fn about(message: &Value, mirrored: &HashMap<String, Mirrored>) -> Vec<(String, String)> {
    let (method, params) = (message["method"].as_str().unwrap_or(""), &message["params"]);
    let mut out = vec![("mcp-method".to_owned(), method.to_owned())];
    let name = params["name"].as_str().or(params["uri"].as_str());
    out.extend(name.map(|n| ("mcp-name".to_owned(), carried(n))));
    let marks = name.filter(|_| method == "tools/call").and_then(|n| mirrored.get(n));
    for (path, header) in marks.into_iter().flatten() {
        let value = path.iter().fold(&params["arguments"], |v, k| &v[k]);
        let text = match value {
            Value::String(s) => s.clone(),
            Value::Bool(_) | Value::Number(_) => value.to_string(),
            _ => continue,
        };
        out.push((format!("mcp-param-{header}"), carried(&text)));
    }
    out
}

/// The events of a stream, as they come in.
#[derive(Default)]
struct Events {
    held: Vec<u8>,
    data: String,
    /// The last event that has one, to go on from.
    id: Option<String>,
    /// How long to wait before that, if the server says so.
    pause: Option<Duration>,
}

impl Events {
    /// The data of the events that are whole with `bytes`.
    fn take(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        self.held.extend_from_slice(bytes);
        let mut out = vec![];
        let mut at = 0;
        while let Some(n) = self.held[at..].iter().position(|b| matches!(b, b'\n' | b'\r')) {
            let end = at + n;
            if self.held[end] == b'\r' && end + 1 == self.held.len() {
                break; // the other half of its line end may follow
            }
            let next = if self.held[end..].starts_with(b"\r\n") { end + 2 } else { end + 1 };
            let line = String::from_utf8_lossy(&self.held[at..end]).into_owned();
            at = next;
            if line.is_empty() {
                let data = std::mem::take(&mut self.data);
                out.extend(data.strip_suffix('\n').filter(|d| !d.trim().is_empty()).map(str::to_owned));
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((&line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field.trim_start_matches('\u{feff}') {
                "data" => {
                    self.data.push_str(value);
                    self.data.push('\n');
                }
                "id" if !value.contains('\0') => self.id = Some(value.to_owned()).filter(|v| !v.is_empty()),
                "retry" => self.pause = value.parse().ok().map(Duration::from_millis),
                _ => {}
            }
        }
        self.held.drain(..at);
        match self.held.len() + self.data.len() > MAX {
            true => Err("The server sent a message that is too large".into()),
            false => Ok(out),
        }
    }
}

/// How a stream ended.
enum Ended {
    /// With the answer that was waited for.
    Answered,
    Early,
    Failed(Fault),
}

impl Web {
    pub fn new(url: Url, headers: HeaderMap, login: Option<Login>) -> (Web, mpsc::UnboundedReceiver<Event>) {
        let (events, rx) = mpsc::unbounded_channel();
        let inner = Inner {
            http: client(),
            url,
            headers,
            login,
            session: Mutex::default(),
            version: Mutex::default(),
            events,
            running: Mutex::default(),
            mirrored: Mutex::default(),
            ready: Arc::default(),
            stop: CancellationToken::new(),
        };
        (Web { inner: Arc::new(inner) }, rx)
    }

    /// Which arguments of which tools go along as headers.
    pub fn mirror(&self, tools: HashMap<String, Mirrored>) {
        *self.inner.mirrored.lock().unwrap() = tools;
    }

    /// Send a message. What comes of a request arrives as an event.
    pub fn send(&self, message: &Value) -> bool {
        let inner = &self.inner;
        if inner.stop.is_cancelled() {
            return false;
        }
        let message = message.clone();
        if message["method"] == "notifications/cancelled" {
            let id = message["params"]["requestId"].as_i64();
            let run = id.and_then(|id| inner.running.lock().unwrap().remove(&id));
            run.inspect(AbortHandle::abort);
            // the end of its connection tells a server of the newest revision
            if inner.version.lock().unwrap().is_none() {
                return true;
            }
        }
        let id = message.get("method").and(message["id"].as_i64());
        let (this, stop) = (inner.clone(), inner.stop.clone());
        let first = message["method"] == "notifications/initialized";
        let first = first.then(|| inner.ready.clone().try_write_owned().ok()).flatten();
        let mut running = inner.running.lock().unwrap();
        let task = tokio::spawn(async move {
            let deliver = async {
                if first.is_none() {
                    drop(this.ready.read().await);
                }
                this.clone().deliver(message, id).await;
            };
            tokio::select! {
                () = deliver => {}
                () = stop.cancelled() => {}
            }
            if let Some(id) = id {
                this.running.lock().unwrap().remove(&id);
            }
        });
        if let Some(id) = id {
            running.insert(id, task.abort_handle());
        }
        true
    }

    pub fn stop(&self) {
        self.inner.stop.cancel();
        let _ = self.inner.events.send(Event::Closed("The connection was closed".into()));
    }

    /// End the connection, and the session the server keeps for it.
    pub async fn close(&self) {
        let session = self.inner.session.lock().unwrap().take();
        if let Some(session) = session.and_then(|s| HeaderValue::try_from(s).ok()) {
            // with the token used last: asking for one could start to renew it
            let token = self.inner.login.as_ref().and_then(Login::held);
            let request = self.inner.request(Method::DELETE, token.as_deref()).header(SESSION, session);
            let _ = tokio::time::timeout(FORGET, request.send()).await;
        }
        self.stop();
    }
}

impl Inner {
    fn request(&self, method: Method, token: Option<&str>) -> reqwest::RequestBuilder {
        let mut headers = HeaderMap::new();
        if let Some(t) = token.and_then(|t| HeaderValue::try_from(format!("Bearer {t}")).ok()) {
            headers.insert(reqwest::header::AUTHORIZATION, t);
        }
        let value = |v: &Mutex<Option<String>>| v.lock().unwrap().as_deref().and_then(|v| v.try_into().ok());
        headers.extend(value(&self.session).map(|v: HeaderValue| (SESSION, v)));
        headers.extend(value(&self.version).map(|v: HeaderValue| (VERSION, v)));
        self.http.request(method, self.url.clone()).headers(headers).headers(self.headers.clone())
    }

    /// Send a request, and once more when a new token makes it pass.
    async fn sent(&self, build: impl Fn(Option<&str>) -> reqwest::RequestBuilder) -> Result<Response, Fault> {
        for last in [false, true] {
            let token = match &self.login {
                Some(l) => l.token().await,
                None => None,
            };
            let r = build(token.as_deref()).send().await.map_err(|e| unreachable(&e, &self.url))?;
            if r.status() != StatusCode::UNAUTHORIZED {
                return Ok(r);
            }
            let Some(login) = &self.login else {
                let why = "The server refuses the access that its settings give (HTTP 401)";
                return Err(Fault::Http { status: 401, message: why.into() });
            };
            if last {
                break;
            }
            login.refused(token, Challenge::of(&r)).await?;
        }
        Err(Fault::SignIn("The server asks you to sign in".into()))
    }

    fn fail(&self, id: Option<i64>, fault: Fault) {
        if let Some(id) = id {
            let _ = self.events.send(Event::Failed(id, fault));
        }
    }

    async fn deliver(self: Arc<Self>, message: Value, id: Option<i64>) {
        let handshake = message["method"] == "initialize";
        let modern = message["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"].as_str();
        let mut extra = HeaderMap::new();
        if let Some(version) = modern {
            let mut told = about(&message, &self.mirrored.lock().unwrap());
            told.push(("mcp-protocol-version".to_owned(), version.to_owned()));
            extra.extend(
                told.into_iter().filter_map(|(k, v)| Some((HeaderName::try_from(k).ok()?, v.try_into().ok()?))),
            );
        }
        let post = |token: Option<&str>| {
            let accept = "application/json, text/event-stream";
            self.request(Method::POST, token).header("accept", accept).headers(extra.clone()).json(&message)
        };
        let r = match self.sent(post).await {
            Ok(r) => r,
            Err(f) => return self.fail(id, f),
        };
        if !r.status().is_success() {
            let fault = self.refusal(r).await;
            if fault == Fault::Expired {
                let _ = self.events.send(Event::Refused(Fault::Expired));
            }
            return self.fail(id, fault);
        }
        if let (true, Some(s)) = (modern.is_none(), r.headers().get(SESSION).and_then(|s| s.to_str().ok())) {
            *self.session.lock().unwrap() = Some(s.to_owned());
        }
        if message["method"] == "notifications/initialized" {
            // where the server tells what belongs to no request
            tokio::spawn(hear(Arc::downgrade(&self), self.stop.clone()));
        }
        let Some(id) = id else { return };
        if is_stream(&r) {
            return self.follow(r, id, handshake).await;
        }
        let mut body = vec![];
        let mut stream = r.bytes_stream();
        while let Some(part) = stream.next().await {
            match part {
                Ok(p) if body.len() + p.len() <= MAX => body.extend_from_slice(&p),
                Ok(_) => return self.fail(Some(id), Fault::Other("The server's answer is too large".into())),
                Err(e) => return self.fail(Some(id), unreachable(&e, &self.url)),
            }
        }
        let answered = match serde_json::from_slice(&body) {
            Ok(Value::Array(all)) => all.into_iter().filter(|m| self.got(m.clone(), Some(id), handshake)).count() > 0,
            Ok(m) => self.got(m, Some(id), handshake),
            Err(_) => false,
        };
        if !answered {
            self.fail(Some(id), Fault::Other("The server sent an answer that is not MCP".into()));
        }
    }

    /// Hand a message on. True when it answers the request `id`.
    fn got(&self, m: Value, id: Option<i64>, handshake: bool) -> bool {
        let answers = id.is_some() && m.get("method").is_none() && m["id"].as_i64() == id;
        if answers && handshake {
            *self.version.lock().unwrap() = m["result"]["protocolVersion"].as_str().map(str::to_owned);
        }
        let _ = self.events.send(Event::Message(m));
        answers
    }

    /// Read a stream until it answers `id`, or to its end.
    async fn read(&self, r: Response, events: &mut Events, id: Option<i64>, handshake: bool) -> Ended {
        let mut stream = r.bytes_stream();
        while let Some(part) = stream.next().await {
            let Ok(part) = part else { return Ended::Early };
            let whole = match events.take(&part) {
                Ok(w) => w,
                Err(e) => return Ended::Failed(Fault::Other(e)),
            };
            for data in whole {
                if serde_json::from_str(&data).is_ok_and(|m| self.got(m, id, handshake)) {
                    return Ended::Answered;
                }
            }
        }
        Ended::Early
    }

    /// The stream that answers a request. One that ends too early is taken up where it ended, if the server can do that.
    async fn follow(&self, mut r: Response, id: i64, handshake: bool) {
        let (mut events, mut tries) = (Events::default(), 0);
        loop {
            let before = events.id.clone();
            match self.read(r, &mut events, Some(id), handshake).await {
                Ended::Answered => return,
                Ended::Failed(f) => return self.fail(Some(id), f),
                Ended::Early => {}
            }
            tries = if events.id == before { tries + 1 } else { 0 };
            let lost = || Fault::Closed("The server ended the connection without an answer.".into());
            let Some(last) = events.id.clone().filter(|_| tries < RESUMES) else { return self.fail(Some(id), lost()) };
            (events.held, events.data) = Default::default();
            tokio::time::sleep(events.pause.unwrap_or(AGAIN.0).min(AGAIN.1)).await;
            r = match self.sent(|token| self.listen(token, Some(&last))).await {
                Ok(r) if r.status().is_success() && is_stream(&r) => r,
                _ => return self.fail(Some(id), lost()),
            };
        }
    }

    fn listen(&self, token: Option<&str>, last: Option<&str>) -> reqwest::RequestBuilder {
        let request = self.request(Method::GET, token).header("accept", "text/event-stream");
        match last {
            Some(id) => request.header("last-event-id", id),
            None => request,
        }
    }

    /// What an answer that is no success says.
    async fn refusal(&self, r: Response) -> Fault {
        let (status, challenge) = (r.status(), Challenge::of(&r));
        let mut body = vec![];
        let mut stream = r.bytes_stream();
        while let Some(Ok(part)) = stream.next().await {
            body.extend_from_slice(&part);
            if body.len() > 1 << 16 {
                break;
            }
        }
        let text = String::from_utf8_lossy(&body);
        let said = serde_json::from_str::<Value>(&text).unwrap_or_default();
        let error = said["error"]["code"].as_i64().map(|code| {
            let message = said["error"]["message"].as_str().unwrap_or("The server answered with an error");
            Fault::Said { code, message: message.to_owned() }
        });
        if self.session.lock().unwrap().is_some() {
            let unknown = said["error"]["code"] == -32601;
            let forgot = ["Bad Request: Server not initialized", "No valid session ID provided"];
            let forgot = status == StatusCode::BAD_REQUEST && forgot.iter().any(|f| text.contains(f));
            if (status == StatusCode::NOT_FOUND && !unknown) || forgot {
                return Fault::Expired;
            }
        }
        if challenge.error.as_deref() == Some("insufficient_scope") {
            return Fault::Scope("The server wants more rights than your sign-in gave".into());
        }
        let text = text.trim();
        let short = !text.is_empty() && text.len() <= 200 && !text.starts_with(['<', '{', '[']);
        let mut message = format!("The server answered HTTP {status}");
        if short {
            message.push_str(&format!(": {text}"));
        }
        error.unwrap_or(Fault::Http { status: status.as_u16(), message })
    }
}

fn is_stream(r: &Response) -> bool {
    let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok());
    kind.is_some_and(|k| k.to_ascii_lowercase().starts_with("text/event-stream"))
}

/// Hold the stream on which a server with a session tells of changes. Not every server has one.
async fn hear(inner: Weak<Inner>, stop: CancellationToken) {
    let (mut wait, mut events) = (AGAIN.0, Events::default());
    let run = async {
        loop {
            let Some(this) = inner.upgrade() else { return };
            let last = events.id.clone();
            match this.sent(|token| this.listen(token, last.as_deref())).await {
                Ok(r) if r.status().is_success() && is_stream(&r) => {
                    this.read(r, &mut events, None, false).await;
                    (events.held, events.data) = Default::default();
                }
                Err(Fault::Unreachable(_) | Fault::Closed(_)) => {}
                _ => return,
            }
            drop(this);
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(AGAIN.1);
        }
    };
    tokio::select! {
        () = run => {}
        () = stop.cancelled() => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn events_are_put_together_from_any_pieces() {
        let text =
            "\u{feff}id: 1\ndata: {\"a\":\ndata: 1}\n\n: hi\r\nretry: 50\r\ndata:x\r\n\r\nid: 2\ndata: \n\ndata: rest";
        for size in [1, 2, 7, 500] {
            let mut e = Events::default();
            let got: Vec<_> = text.as_bytes().chunks(size).flat_map(|c| e.take(c).unwrap()).collect();
            assert_eq!(got, ["{\"a\":\n1}", "x"], "{size}");
            assert_eq!((e.id.as_deref(), e.pause), (Some("2"), Some(Duration::from_millis(50))));
        }
    }

    #[test]
    fn marked_arguments_go_along_as_headers() {
        let schema = json!({"type": "object", "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "deep": {"properties": {"n": {"type": "integer", "x-mcp-header": "N"}}},
            "none": {"type": "boolean", "x-mcp-header": "None"}}});
        let marks = HashMap::from([("t".to_owned(), mirrored(&schema).unwrap())]);
        let call =
            json!({"method": "tools/call", "params": {"name": "t", "arguments": {"region": "é", "deep": {"n": 5}}}});
        let sent = about(&call, &marks);
        let mut sent: Vec<_> = sent.iter().map(|(k, v)| format!("{k}={v}")).collect();
        sent.sort();
        let mut wanted = vec!["mcp-method=tools/call", "mcp-name=t"];
        wanted.extend(["mcp-param-N=5", "mcp-param-Region==?base64?w6k=?="]);
        assert_eq!(sent, wanted);
        let mark = json!({"type": "string", "x-mcp-header": "A"});
        for bad in [
            json!({"items": mark}),
            json!({"properties": {"a": mark, "b": {"type": "string", "x-mcp-header": "a"}}}),
            json!({"properties": {"a": {"type": "object", "x-mcp-header": "A"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "no good"}}}),
            json!({"$defs": {"x": {"properties": {"a": mark}}}}),
        ] {
            assert!(mirrored(&bad).is_err(), "{bad}");
        }
        assert_eq!((carried(" a").as_str(), carried("a b").as_str()), ("=?base64?IGE=?=", "a b"));
    }
}
