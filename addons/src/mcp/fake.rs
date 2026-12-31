//! A server on the web for the tests: MCP, and the sign-in to it, at one address.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{json, Value};

/// A request the server got.
#[derive(Clone, Debug)]
pub struct Got {
    pub method: String,
    pub path: String,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Got {
    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", |v| v.to_str().unwrap())
    }
}

#[derive(Default)]
pub struct World {
    pub url: String,
    pub got: Vec<Got>,
    /// Speaks the newest revision.
    pub modern: bool,
    /// Answers with streams.
    pub streams: bool,
    /// Knows the sessions with this name only.
    pub session: String,
    /// The call whose stream was cut off.
    cut: Value,
    /// How the next requests to the server fail, before anything else is looked at.
    pub fails: VecDeque<u16>,
    /// The token it wants, when it wants one.
    pub token: Option<String>,
    /// What the server of the sign-in answers to the next requests for tokens. Otherwise it gives the token wanted.
    pub answers: VecDeque<(u16, Value)>,
    /// What the server and that of the sign-in publish.
    pub resource: Value,
    pub metadata: Value,
}

#[derive(Clone)]
pub struct Fake(Arc<Mutex<World>>);

impl Fake {
    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let world = World {
            session: "one".into(),
            resource: json!({"resource": format!("{url}/mcp"), "authorization_servers": [url]}),
            metadata: json!({"issuer": url, "authorization_endpoint": format!("{url}/authorize"),
                "token_endpoint": format!("{url}/token"), "registration_endpoint": format!("{url}/register"),
                "code_challenge_methods_supported": ["S256"]}),
            url,
            ..World::default()
        };
        let fake = Fake(Arc::new(Mutex::new(world)));
        let app = axum::Router::new().fallback(answer).with_state(fake.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        fake
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }

    pub fn url(&self) -> String {
        format!("{}/mcp", self.world().url)
    }

    /// The requests to `path`, or with this MCP method.
    pub fn got(&self, what: &str) -> Vec<Got> {
        let all = self.world().got.clone();
        all.into_iter().filter(|g| g.path == what || g.method == what || g.body["method"] == what).collect()
    }
}

fn say(status: u16, v: Value) -> Response {
    (StatusCode::from_u16(status).unwrap(), axum::Json(v)).into_response()
}

fn stream(text: String) -> Response {
    ([("content-type", "text/event-stream")], text).into_response()
}

async fn answer(State(fake): State<Fake>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let text = to_bytes(body, 1 << 20).await.unwrap();
    let form = || {
        let url = reqwest::Url::parse(&format!("http://x/?{}", String::from_utf8_lossy(&text))).unwrap();
        url.query_pairs().map(|(k, v)| (k.into_owned(), json!(v))).collect::<serde_json::Map<_, _>>().into()
    };
    let body: Value = serde_json::from_slice(&text).unwrap_or_else(|_| form());
    let path = parts.uri.path().to_owned();
    let got = Got { method: parts.method.to_string(), path, headers: parts.headers, body };
    let (modern, streams, session, cut) = match plain(&fake, &got) {
        Ok(to) => to,
        Err(answer) => return *answer,
    };
    mcp(&got, modern, streams, &session, &cut).await
}

/// What is answered without MCP; otherwise how to speak it.
fn plain(fake: &Fake, got: &Got) -> Result<(bool, bool, String, Value), Box<Response>> {
    let mut w = fake.world();
    w.got.push(got.clone());
    let answer = match got.path.as_str() {
        "/mcp" => match refused(&mut w, got) {
            Some(answer) => answer,
            None => return Ok((w.modern, w.streams, w.session.clone(), w.cut.clone())),
        },
        "/.well-known/oauth-protected-resource/mcp" if !w.resource.is_null() => say(200, w.resource.clone()),
        "/.well-known/oauth-authorization-server" | "/configured" if !w.metadata.is_null() => {
            say(200, w.metadata.clone())
        }
        "/register" => {
            let mut app = got.body.clone();
            app["client_id"] = json!("registered");
            say(201, app)
        }
        "/token" => {
            let usual =
                json!({"access_token": w.token, "token_type": "Bearer", "refresh_token": "r2", "expires_in": 3600});
            let (status, v) = w.answers.pop_front().unwrap_or((200, usual));
            say(status, v)
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    };
    Err(Box::new(answer))
}

fn refused(w: &mut World, got: &Got) -> Option<Response> {
    if let Some(status) = w.fails.pop_front() {
        return Some((StatusCode::from_u16(status).unwrap(), "busy").into_response());
    }
    let wrong = |t: &String| got.header("authorization") != format!("Bearer {t}");
    if w.token.as_ref().is_some_and(wrong) {
        let place = format!("{}/.well-known/oauth-protected-resource/mcp", w.url);
        let why = format!(r#"Bearer error="invalid_token", scope="read", resource_metadata="{place}""#);
        return Some((StatusCode::UNAUTHORIZED, [("www-authenticate", why)]).into_response());
    }
    if got.body["params"]["name"] == "cut" {
        w.cut = got.body["id"].clone();
    }
    None
}

async fn mcp(got: &Got, modern: bool, streams: bool, session: &str, cut: &Value) -> Response {
    let (id, method) = (&got.body["id"], got.body["method"].as_str().unwrap_or(""));
    let of = |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
    let fail = |status, code: i64, message: &str| {
        say(status, json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
    };
    let known = got.header("mcp-session-id") == session;
    match got.method.as_str() {
        "DELETE" => return StatusCode::OK.into_response(),
        "GET" if got.header("last-event-id") == "7" => {
            let done = json!({"content": [{"type": "text", "text": "late"}]});
            return stream(format!("data: {}\n\n", json!({"jsonrpc": "2.0", "id": cut, "result": done})));
        }
        "GET" => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
        _ => {}
    }
    let v = match method {
        "server/discover" if modern => {
            let meta = json!({"io.modelcontextprotocol/serverInfo": {"name": "fake", "version": "1"}});
            json!({"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}, "_meta": meta})
        }
        "server/discover" => return fail(400, -32000, "Bad Request: Server not initialized"),
        "initialize" => {
            let info = json!({"name": "fake", "version": "1"});
            let v = of(json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": info}));
            return ([("mcp-session-id", session.to_owned())], say(200, v)).into_response();
        }
        _ if !modern && !known => return fail(404, -32001, "Session not found"),
        "tools/list" => {
            let region = json!({"type": "string", "x-mcp-header": "Region"});
            let tool = |name: &str, p: Value| json!({"name": name, "inputSchema": {"type": "object", "properties": p}});
            let bad = json!({"a": {"type": "object", "x-mcp-header": "A"}});
            json!({"tools": [tool("echo", json!({"region": region})), tool("hang", json!({})), tool("bad", bad)]})
        }
        "tools/call" => match got.body["params"]["name"].as_str() {
            Some("hang") => {
                tokio::time::sleep(Duration::from_secs(30)).await;
                Value::Null
            }
            Some("cut") => return stream("id: 7\nretry: 10\ndata: \n\n".into()),
            Some("scope") => {
                let why = r#"Bearer error="insufficient_scope", scope="write""#;
                return (StatusCode::FORBIDDEN, [("www-authenticate", why)]).into_response();
            }
            Some("huge") => return Response::new(Body::from(vec![b' '; (16 << 20) + 1])),
            _ => {
                let text = got.body["params"]["arguments"].to_string();
                json!({"content": [{"type": "text", "text": text}]})
            }
        },
        _ => return StatusCode::ACCEPTED.into_response(),
    };
    match streams {
        true => stream(format!(": hello\n\nevent: message\ndata: {}\n\n", of(v))),
        false => say(200, of(v)),
    }
}

/// Go through the sign-in in place of the user: what the browser would end at.
pub fn allowed(url: &str, extra: &[(&str, &str)]) -> reqwest::Url {
    let get = |k: &str| {
        let url = reqwest::Url::parse(url).unwrap();
        let v = url.query_pairs().find(|(q, _)| q == k).map(|(_, v)| v.into_owned());
        v.unwrap_or_default()
    };
    let mut back = reqwest::Url::parse(&get("redirect_uri")).unwrap();
    back.query_pairs_mut().append_pair("state", &get("state")).extend_pairs(extra);
    back
}
