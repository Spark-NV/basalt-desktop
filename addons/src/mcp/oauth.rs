//! Signing in to a server on the web: finding where, registering Basalt there, the way through the browser and back, and
//! renewing what it gave. Follows opencode's `core/src/mcp/oauth.ts` and the MCP SDK under it.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use reqwest::header::HeaderMap;
use reqwest::{Response, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use super::client::Fault;
use super::config::OAuth;
use super::web::{client, is_here, unreachable};

/// A token that ends this soon is renewed before it is sent.
const AHEAD: u64 = 30;
/// How long one question to a server of the sign-in may take.
const ANSWER: Duration = Duration::from_secs(20);
/// How long the user has to finish in the browser.
const PATIENCE: Duration = Duration::from_secs(10 * 60);

/// What a sign-in gave, as it is kept.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Kept {
    access: String,
    refresh: String,
    /// In seconds since 1970; 0 when the server did not say.
    expires: u64,
    scope: Option<String>,
    issuer: String,
    /// Where the sign-in was, and what for.
    at: String,
    resource: String,
    /// The app as the server registered it.
    client: Value,
}

/// The sign-ins of all servers, in one file that only the user can read.
pub struct Logins {
    file: PathBuf,
    kept: Mutex<BTreeMap<String, Kept>>,
    /// Held while a token is renewed: a server may take the old one back at once.
    renewing: tokio::sync::Mutex<()>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Logins {
    pub fn load(file: PathBuf) -> Arc<Self> {
        let kept = std::fs::read(&file).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        Arc::new(Logins { file, kept: Mutex::new(kept), renewing: Default::default() })
    }

    /// A sign-in belongs to a server's name and address: a new address never gets the token of the old one.
    fn key(name: &str, url: &Url) -> String {
        format!("{name} {url}")
    }

    /// Whether a key is one of the server `name`. An address has no spaces, but a name may.
    fn is_of(key: &str, name: &str) -> bool {
        key.rsplit_once(' ').is_some_and(|(n, _)| n == name)
    }

    fn get(&self, key: &str) -> Option<Kept> {
        self.kept.lock().unwrap().get(key).cloned()
    }

    fn change(&self, f: impl FnOnce(&mut BTreeMap<String, Kept>)) -> Result<(), String> {
        let mut kept = self.kept.lock().unwrap();
        f(&mut kept);
        let text = serde_json::to_vec(&*kept).map_err(|e| e.to_string())?;
        basalt_common::util::write_private(&self.file, &text)
    }

    pub fn is_in(&self, name: &str) -> bool {
        self.kept.lock().unwrap().iter().any(|(k, v)| Self::is_of(k, name) && !v.access.is_empty())
    }

    /// Forget the sign-in of a server.
    pub fn forget(&self, name: &str) -> Result<(), String> {
        self.change(|all| all.retain(|k, _| !Self::is_of(k, name)))
    }
}

/// What a server says when it refuses a request.
#[derive(Default, Debug, PartialEq)]
pub struct Challenge {
    metadata: Option<Url>,
    scope: Option<String>,
    pub error: Option<String>,
}

impl Challenge {
    pub fn of(r: &Response) -> Self {
        let all = r.headers().get_all("www-authenticate").iter().filter_map(|v| v.to_str().ok());
        Self::read(&all.collect::<Vec<_>>().join(", "))
    }

    fn read(text: &str) -> Self {
        static PART: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new(r#"(\w+)\s*=\s*(?:"([^"]*)"|([^\s,"]+))"#).unwrap());
        let get = |name: &str| {
            let mut found = PART.captures_iter(text).filter(|c| c[1].eq_ignore_ascii_case(name));
            found.find_map(|c| c.get(2).or(c.get(3)).map(|m| m.as_str().to_owned()))
        };
        let metadata = get("resource_metadata").and_then(|u| Url::parse(&u).ok());
        Challenge { metadata, scope: get("scope"), error: get("error") }
    }
}

/// How a request to a server of the sign-in failed.
#[derive(Debug)]
enum Denied {
    /// The server refuses what was sent, by the code it gives.
    Code(String, String),
    Other(String),
}

impl std::fmt::Display for Denied {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Denied::Code(code, about) if about.is_empty() => f.write_str(code),
            Denied::Code(_, about) | Denied::Other(about) => f.write_str(about),
        }
    }
}
impl From<String> for Denied {
    fn from(e: String) -> Self {
        Denied::Other(e)
    }
}

/// Where to sign in, and for what.
struct Place {
    /// The address of the server of the sign-in, as it was found.
    at: String,
    metadata: Value,
    resource: String,
    scopes: Option<String>,
}

impl Place {
    fn issuer(&self) -> &str {
        self.metadata["issuer"].as_str().unwrap_or(&self.at)
    }

    /// An address of the sign-in: from what it published, or where older servers have it.
    fn endpoint(&self, key: &str, usual: &str) -> Result<Url, String> {
        let url = match self.metadata[key].as_str() {
            Some(u) => Url::parse(u).ok(),
            None => Url::parse(&self.at).and_then(|u| u.join(usual)).ok(),
        };
        let url = url.ok_or_else(|| format!("The server names no valid address to sign in ({key})"))?;
        let safe = url.scheme() == "https" || (url.scheme() == "http" && is_here(&url));
        safe.then_some(()).ok_or_else(|| format!("{url} is not a safe address to sign in"))?;
        Ok(url)
    }
}

fn plain(issuer: &str) -> &str {
    issuer.strip_suffix('/').unwrap_or(issuer)
}

/// Whether the issuer a server names is the one that was asked. Microsoft names a template for all of its tenants.
fn is_issuer(asked: &str, named: &str) -> bool {
    if plain(asked) == plain(named) {
        return true;
    }
    let Ok(url) = Url::parse(asked) else { return false };
    let mut parts: Vec<&str> = url.path().split('/').collect();
    if parts.get(1).is_none_or(|p| p.is_empty()) || url.query().is_some() {
        return false;
    }
    parts[1] = "{tenantid}";
    named == format!("{}{}", url.origin().ascii_serialization(), parts.join("/"))
}

/// One server and its sign-in.
#[derive(Clone)]
pub struct Login {
    logins: Arc<Logins>,
    key: String,
    name: String,
    url: Url,
    settings: OAuth,
    /// Sent along to the server's own address only.
    headers: HeaderMap,
    http: reqwest::Client,
    /// The refresh token that was refused while the token still held.
    spent: Arc<Mutex<Option<String>>>,
    last: Arc<Mutex<Option<String>>>,
}

impl Login {
    pub fn new(logins: Arc<Logins>, name: &str, url: &Url, settings: OAuth, headers: HeaderMap) -> Self {
        let key = Logins::key(name, url);
        let (spent, last) = Default::default();
        Login { logins, key, name: name.to_owned(), url: url.clone(), settings, headers, http: client(), spent, last }
    }

    /// The token sent last.
    pub fn held(&self) -> Option<String> {
        self.last.lock().unwrap().clone()
    }

    /// The token to send, renewed when it is about to end.
    pub async fn token(&self) -> Option<String> {
        // a renewal that is cut off could lose the token the server just gave
        let this = self.clone();
        tokio::spawn(async move { this.current().await }).await.ok().flatten()
    }

    async fn current(&self) -> Option<String> {
        let mut kept = self.logins.get(&self.key)?;
        let due = |k: &Kept| k.expires > 0 && k.expires <= now() + AHEAD && !k.refresh.is_empty();
        if due(&kept) && self.spent.lock().unwrap().as_ref() != Some(&kept.refresh) {
            let _one = self.logins.renewing.lock().await;
            kept = self.logins.get(&self.key)?;
            if due(&kept) {
                match self.renewed(&kept, None).await {
                    Ok(new) => kept = new,
                    // the token may still hold: the server decides
                    Err(Denied::Code(..)) => *self.spent.lock().unwrap() = Some(kept.refresh.clone()),
                    Err(Denied::Other(_)) => {}
                }
            }
        }
        let token = Some(kept.access).filter(|t| !t.is_empty());
        self.last.lock().unwrap().clone_from(&token);
        token
    }

    /// The server refused `sent`. Fine when there is a new token now; otherwise the user has to sign in.
    pub async fn refused(&self, sent: Option<String>, challenge: Challenge) -> Result<(), Fault> {
        let this = self.clone();
        let renewed = tokio::spawn(async move { this.renew(sent.as_deref(), &challenge).await });
        renewed.await.unwrap_or_else(|e| Err(Fault::Other(e.to_string())))
    }

    async fn renew(&self, sent: Option<&str>, challenge: &Challenge) -> Result<(), Fault> {
        let sign_in = || Fault::SignIn("The server asks you to sign in".into());
        let _one = self.logins.renewing.lock().await;
        let Some(kept) = self.logins.get(&self.key) else { return Err(sign_in()) };
        if !kept.access.is_empty() && sent != Some(&kept.access) {
            return Ok(());
        }
        if kept.refresh.is_empty() {
            return Err(sign_in());
        }
        match self.renewed(&kept, challenge.metadata.as_ref()).await {
            Ok(_) => Ok(()),
            Err(Denied::Code(code, _))
                if ["invalid_grant", "invalid_client", "unauthorized_client"].contains(&&*code) =>
            {
                let of_app = code != "invalid_grant";
                let saved = self.logins.change(|all| {
                    if let Some(k) = all.get_mut(&self.key) {
                        (k.access, k.refresh) = Default::default();
                        if of_app {
                            k.client = Value::Null;
                        }
                    }
                });
                saved.map_err(Fault::Other)?;
                Err(sign_in())
            }
            // the sign-in is not lost: the next try may do
            Err(e) => {
                let why = if let Denied::Code(code, _) = &e { code.clone() } else { e.to_string() };
                Err(Fault::Other(format!("The sign-in could not be renewed: {why}")))
            }
        }
    }

    async fn renewed(&self, kept: &Kept, metadata: Option<&Url>) -> Result<Kept, Denied> {
        let app = self.settings.app().unwrap_or_else(|| kept.client.clone());
        if app["client_id"].as_str().is_none() {
            return Err(Denied::Code("invalid_client".into(), String::new()));
        }
        let place = if self.settings.auth_server_metadata_url.is_none() && !kept.at.is_empty() {
            let metadata = self.metadata(&kept.at).await?.unwrap_or_default();
            Place { at: kept.at.clone(), metadata, resource: kept.resource.clone(), scopes: None }
        } else {
            self.find(metadata).await?
        };
        if !kept.issuer.is_empty() && plain(place.issuer()) != plain(&kept.issuer) {
            // the token of one server is never sent to another
            return Err(Denied::Code("invalid_grant".into(), String::new()));
        }
        let scope = kept.scope.clone().or_else(|| self.settings.scope.clone());
        let ask = async |scope: Option<&str>| {
            let mut form = vec![("grant_type", "refresh_token"), ("refresh_token", &kept.refresh)];
            form.push(("resource", &place.resource));
            form.extend(scope.map(|s| ("scope", s)));
            self.tokens(&place, &app, form).await
        };
        let v = match ask(scope.as_deref()).await {
            Err(Denied::Code(c, _)) if c == "invalid_scope" && scope.is_some() => ask(None).await?,
            r => r?,
        };
        let new = keep(&v, &place, kept.client.clone(), scope, &kept.refresh)?;
        self.logins.change(|all| drop(all.insert(self.key.clone(), new.clone())))?;
        Ok(new)
    }

    /// Get a document; None when it is not there.
    async fn document(&self, url: &Url) -> Result<Option<Value>, Denied> {
        let mut request = self.http.get(url.clone()).header("accept", "application/json").timeout(ANSWER);
        if url.origin() == self.url.origin() {
            request = request.headers(self.headers.clone());
        }
        let r = request.send().await.map_err(|e| unreachable(&e, url).to_string())?;
        if r.status().is_server_error() {
            return Err(Denied::Other(format!("{url} answered HTTP {}", r.status())));
        }
        Ok(if r.status().is_success() { r.json().await.ok().filter(Value::is_object) } else { None })
    }

    /// What the server of a sign-in at `at` publishes about itself; None when it publishes nothing.
    async fn metadata(&self, at: &str) -> Result<Option<Value>, Denied> {
        let url = Url::parse(at).map_err(|_| format!("{at} is not an address to sign in"))?;
        let path = plain(url.path());
        let mut places = vec![
            format!("/.well-known/oauth-authorization-server{path}"),
            format!("/.well-known/openid-configuration{path}"),
        ];
        if !path.is_empty() {
            places.push(format!("{path}/.well-known/openid-configuration"));
        }
        for place in places {
            let Some(v) = self.document(&url.join(&place).map_err(|e| e.to_string())?).await? else { continue };
            let named = v["issuer"].as_str().unwrap_or("");
            if !is_issuer(at, named) {
                return Err(Denied::Other(format!("{at} says that it is {named}")));
            }
            return Ok(Some(v));
        }
        Ok(None)
    }

    /// Find where to sign in.
    async fn find(&self, told: Option<&Url>) -> Result<Place, Denied> {
        let mut own = self.url.clone();
        own.set_fragment(None);
        if let Some(at) = &self.settings.auth_server_metadata_url {
            let url = Url::parse(at).map_err(|_| format!("{at} is not an address"))?;
            let metadata = self.document(&url).await?.ok_or_else(|| format!("There is nothing at {url}"))?;
            let at = metadata["issuer"].as_str().ok_or_else(|| format!("{url} names no issuer"))?.to_owned();
            return Ok(Place { at, metadata, resource: own.into(), scopes: None });
        }
        let path = plain(own.path());
        let usual =
            [format!("/.well-known/oauth-protected-resource{path}"), "/.well-known/oauth-protected-resource".into()];
        let mut places: Vec<Url> = told.cloned().into_iter().collect();
        if places.is_empty() {
            places.extend(usual.iter().filter_map(|p| own.join(p).ok()));
        }
        let mut about = Value::Null;
        for url in places {
            if let Some(v) = self.document(&url).await? {
                about = v;
                break;
            }
        }
        let resource = match about["resource"].as_str() {
            Some(r) => {
                let covers = Url::parse(r).is_ok_and(|r| {
                    let folder = |p: &str| format!("{}/", plain(p));
                    r.origin() == own.origin() && folder(own.path()).starts_with(&folder(r.path()))
                });
                covers.then(|| r.to_owned()).ok_or_else(|| format!("The server says that it is {r}, not {own}"))?
            }
            None => own.to_string(),
        };
        let words =
            about["scopes_supported"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>());
        let scopes = words.map(|w| w.join(" ")).filter(|s| !s.is_empty());
        // an older server has its sign-in at its own address
        let at = about["authorization_servers"][0].as_str().map(str::to_owned);
        let at = at.unwrap_or_else(|| format!("{}/", own.origin().ascii_serialization()));
        let metadata = self.metadata(&at).await?.unwrap_or_default();
        Ok(Place { at, metadata, resource, scopes })
    }

    /// Ask for tokens as `app`.
    async fn tokens(&self, place: &Place, app: &Value, mut form: Vec<(&str, &str)>) -> Result<Value, Denied> {
        let url = place.endpoint("token_endpoint", "/token")?;
        let (id, secret) = (app["client_id"].as_str().unwrap_or(""), app["client_secret"].as_str());
        let ways = place.metadata["token_endpoint_auth_methods_supported"].as_array();
        let takes = |way: &str| ways.is_some_and(|w| w.iter().any(|x| x == way));
        let own = app["token_endpoint_auth_method"].as_str().filter(|w| ways.is_none() || takes(w));
        let way = match (secret, own) {
            (None, _) => "none",
            (Some(_), Some(own)) => own,
            (Some(_), None) if ways.is_none() || takes("client_secret_basic") => "client_secret_basic",
            (Some(_), None) => "client_secret_post",
        };
        let mut request = self.http.post(url.clone()).header("accept", "application/json").timeout(ANSWER);
        if url.origin() == self.url.origin() {
            request = request.headers(self.headers.clone());
        }
        if way == "client_secret_basic" {
            let pair = STANDARD.encode(format!("{id}:{}", secret.unwrap_or("")));
            request = request.header("authorization", format!("Basic {pair}"));
        } else {
            form.push(("client_id", id));
            form.extend(secret.filter(|_| way == "client_secret_post").map(|s| ("client_secret", s)));
        }
        let body = Url::parse_with_params("http://form/", form).map_err(|e| e.to_string())?;
        let form = "application/x-www-form-urlencoded";
        let request = request.header("content-type", form).body(body.query().unwrap_or("").to_owned());
        said(request.send().await.map_err(|e| unreachable(&e, &url).to_string())?).await
    }

    /// Register Basalt with the server of the sign-in.
    async fn register(&self, place: &Place, back: &[String], scope: Option<&str>) -> Result<Value, Denied> {
        if !place.metadata.is_null() && place.metadata["registration_endpoint"].as_str().is_none() {
            return Err(Denied::Other(
                "This server does not let apps register by themselves. Create an app on its website, and add its ID to \
                 the server's settings: \"oauth\": {\"client_id\": \"…\"}"
                    .into(),
            ));
        }
        let url = place.endpoint("registration_endpoint", "/register")?;
        let mut app = json!({"client_name": "Basalt", "redirect_uris": back, "application_type": "native",
            "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"],
            "token_endpoint_auth_method": "none"});
        if let Some(scope) = scope {
            app["scope"] = json!(scope);
        }
        let mut request = self.http.post(url.clone()).timeout(ANSWER).json(&app);
        if url.origin() == self.url.origin() {
            request = request.headers(self.headers.clone());
        }
        let mut v = said(request.send().await.map_err(|e| unreachable(&e, &url).to_string())?).await?;
        if v["client_id"].as_str().is_none() {
            return Err(Denied::Other("The server registered Basalt without an ID".into()));
        }
        if v["redirect_uris"].is_null() {
            v["redirect_uris"] = json!(back);
        }
        Ok(v)
    }

    /// Ask the server the first question of MCP, for what it says when it refuses.
    async fn challenge(&self) -> Challenge {
        let hello = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "basalt", "version": "1"}}});
        let request = self.http.post(self.url.clone()).headers(self.headers.clone());
        let request = request.header("accept", "application/json, text/event-stream").json(&hello);
        let answer = request.timeout(Duration::from_secs(5)).send().await;
        answer.map(|r| Challenge::of(&r)).unwrap_or_default()
    }

    /// Begin to sign in: the way through the browser, and what waits for its end.
    pub async fn begin(self) -> Result<SignIn, String> {
        let before = self.logins.get(&self.key).map(|k| (k.client, k.issuer));
        let fixed = self.settings.redirect_uri.as_deref().map(Url::parse).transpose();
        let fixed = fixed.map_err(|_| "The redirect_uri in the server's settings is not an address")?;
        let path = fixed.as_ref().map_or("/callback", |u| u.path()).to_owned();
        let pinned = self.settings.callback_port.or(fixed.as_ref().and_then(Url::port));
        // the port an earlier sign-in registered
        let earlier = before.as_ref().and_then(|(c, _)| {
            let all = c["redirect_uris"].as_array()?.iter().filter_map(|u| Url::parse(u.as_str()?).ok());
            all.filter(|u| u.host_str() == Some("127.0.0.1") && u.path() == path).find_map(|u| u.port())
        });
        let listener = match (pinned, earlier) {
            (Some(p), _) => {
                TcpListener::bind(("127.0.0.1", p)).await.map_err(|e| format!("Port {p} is in use: {e}"))?
            }
            (None, earlier) => match TcpListener::bind(("127.0.0.1", earlier.unwrap_or(0))).await {
                Ok(l) => l,
                Err(_) => TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| e.to_string())?,
            },
        };
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let challenge = self.challenge().await;
        let place = self.find(challenge.metadata.as_ref()).await.map_err(|e| e.to_string())?;
        let ways = place.metadata["code_challenge_methods_supported"].as_array();
        if ways.is_some_and(|w| !w.contains(&json!("S256"))) {
            return Err("The server's sign-in is of a kind that is not safe (it has no S256)".into());
        }
        // some servers send the browser back to localhost where they were given 127.0.0.1
        let loopback = |host: &str| format!("http://{host}:{port}{path}");
        let back = match &self.settings.redirect_uri {
            Some(u) => vec![u.clone()],
            None => vec![loopback("127.0.0.1"), loopback("localhost")],
        };
        let mut scope = self.settings.scope.clone().or(challenge.scope).or_else(|| place.scopes.clone());
        let lasts = |v: &Value| v.as_array().is_some_and(|a| a.contains(&json!("offline_access")));
        if let Some(s) = scope.as_mut().filter(|s| !s.split(' ').any(|w| w == "offline_access")) {
            if lasts(&place.metadata["scopes_supported"]) {
                s.push_str(" offline_access");
            }
        }
        let covers =
            |c: &Value| c["redirect_uris"].as_array().is_some_and(|a| back.iter().all(|b| a.contains(&json!(b))));
        let known = before
            .filter(|(c, issuer)| c["client_id"].is_string() && covers(c) && plain(issuer) == plain(place.issuer()));
        let app = match (self.settings.app(), known) {
            (Some(app), _) => app,
            (None, Some((app, _))) => app,
            (None, None) => self.register(&place, &back, scope.as_deref()).await.map_err(|e| e.to_string())?,
        };
        let random = || URL_SAFE_NO_PAD.encode(Sha256::digest(basalt_common::util::random_token()));
        let (state, verifier) = (random(), random());
        let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
        let mut url = place.endpoint("authorization_endpoint", "/authorize")?;
        let google =
            url.host_str() == Some("accounts.google.com") && !url.query_pairs().any(|(k, _)| k == "access_type");
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("response_type", "code").append_pair("client_id", app["client_id"].as_str().unwrap_or(""));
            q.append_pair("code_challenge", &proof).append_pair("code_challenge_method", "S256");
            q.append_pair("redirect_uri", &back[0]).append_pair("state", &state);
            scope.as_deref().map(|s| q.append_pair("scope", s));
            q.append_pair("resource", &place.resource);
            if google {
                q.append_pair("access_type", "offline");
            }
        }
        let (paste, pasted) = oneshot::channel();
        let sign_in =
            Waits { login: self, listener, path, place, app, scope, state: state.clone(), verifier, back, pasted };
        Ok(SignIn { url: url.into(), state, paste, waits: sign_in })
    }
}

/// The answer to a request for tokens or a registration.
async fn said(r: Response) -> Result<Value, Denied> {
    let status = r.status();
    let v: Value = r.json().await.unwrap_or_default();
    if status.is_success() && v.is_object() {
        return Ok(v);
    }
    // some servers name the error in another field
    let code = v["error"].as_str().or(v["code"].as_str().filter(|_| v["error"].is_null()));
    match code.filter(|_| status.is_client_error() && status.as_u16() != 429) {
        Some(code) => {
            let about = v["error_description"].as_str().or(v["description"].as_str()).unwrap_or("");
            Err(Denied::Code(code.to_owned(), about.to_owned()))
        }
        None => Err(Denied::Other(format!("The server of the sign-in answered HTTP {status}"))),
    }
}

fn keep(v: &Value, place: &Place, client: Value, scope: Option<String>, refresh: &str) -> Result<Kept, String> {
    let access = v["access_token"].as_str().filter(|t| !t.is_empty()).ok_or("The server gave no token")?;
    let lasts = v["expires_in"].as_u64().or_else(|| v["expires_in"].as_str()?.parse().ok()).unwrap_or(0);
    Ok(Kept {
        access: access.to_owned(),
        refresh: v["refresh_token"].as_str().unwrap_or(refresh).to_owned(),
        expires: if lasts > 0 { now() + lasts } else { 0 },
        scope: v["scope"].as_str().map(str::to_owned).or(scope),
        issuer: place.issuer().to_owned(),
        at: place.at.clone(),
        resource: place.resource.clone(),
        client,
    })
}

/// A sign-in that began.
pub struct SignIn {
    /// Where the user signs in.
    pub url: String,
    pub state: String,
    /// Takes the address the browser ended at, when it cannot reach this computer.
    pub paste: oneshot::Sender<Url>,
    pub waits: Waits,
}

pub struct Waits {
    login: Login,
    listener: TcpListener,
    path: String,
    place: Place,
    app: Value,
    scope: Option<String>,
    state: String,
    verifier: String,
    back: Vec<String>,
    pasted: oneshot::Receiver<Url>,
}

/// The address a browser came back to, from what the user pasted; None for any other text.
pub fn came_back(text: &str) -> Option<(Url, String)> {
    let text = text.trim();
    let whole = if text.contains("://") { text.to_owned() } else { format!("http://{text}") };
    let url = Url::parse(&whole).ok().filter(|_| !text.contains(char::is_whitespace))?;
    let get = |k: &str| url.query_pairs().find(|(q, _)| q == k).map(|(_, v)| v.into_owned());
    let state = get("state").filter(|_| get("code").or(get("error")).is_some())?;
    Some((url, state))
}

impl Waits {
    /// Wait for the browser to come back, and keep what the sign-in gives.
    pub async fn end(mut self) -> Result<(), String> {
        let wait = async {
            loop {
                tokio::select! {
                    // a request that never ends must not hold up the others
                    Ok((stream, _)) = self.listener.accept() => {
                        let Some((stream, url)) = asked(stream).await else { continue };
                        match self.look(&url) {
                            Some(found) => return (found, url, Some(stream)),
                            None => page(stream, "404 Not Found", "This page is not here", "").await,
                        }
                    }
                    Ok(url) = &mut self.pasted => {
                        let found = self.look(&url).unwrap_or(Err("This is not the address of the sign-in".into()));
                        return (found, url, None);
                    }
                }
            }
        };
        let Ok((found, url, stream)) = tokio::time::timeout(PATIENCE, wait).await else {
            return Err("The sign-in was not finished in the browser".into());
        };
        let done = match found {
            Ok(code) => self.finish(&code, &url).await,
            Err(e) => Err(e),
        };
        if let Some(stream) = stream {
            match &done {
                Ok(()) => {
                    let title = format!("Basalt is signed in to {}", self.login.name);
                    page(stream, "200 OK", &title, "You can close this page.").await;
                }
                Err(e) => page(stream, "400 Bad Request", "The sign-in did not work", e).await,
            }
        }
        done
    }

    /// The code an address brings, or why it brings none. None for an address that is not the end of this sign-in.
    fn look(&self, url: &Url) -> Option<Result<String, String>> {
        let get =
            |k: &str| url.query_pairs().find(|(q, _)| q == k).map(|(_, v)| v.into_owned()).filter(|v| !v.is_empty());
        // any page can send the browser here, so that only the right state counts
        if url.path() != self.path || get("state").as_deref() != Some(&self.state) {
            return None;
        }
        if let Some(error) = get("error") {
            let why = if error == "access_denied" { "You did not allow it".into() } else { error };
            return Some(Err(get("error_description").unwrap_or(why)));
        }
        let (issuer, named) = (get("iss"), &self.place.metadata["authorization_response_iss_parameter_supported"]);
        if issuer.as_deref().map_or(*named == true, |i| plain(i) != plain(self.place.issuer())) {
            return Some(Err("The answer came from another server than the one that was asked".into()));
        }
        get("code").map(Ok)
    }

    async fn finish(&self, code: &str, url: &Url) -> Result<(), String> {
        // the server gave the code for the address it sent the browser to
        let to_localhost = url.host_str() == Some("localhost") && self.back.len() > 1;
        let back = &self.back[usize::from(to_localhost)];
        let form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", &self.verifier),
            ("redirect_uri", back),
            ("resource", &self.place.resource),
        ];
        let v = self.login.tokens(&self.place, &self.app, form).await.map_err(|e| e.to_string())?;
        let client = if self.login.settings.app().is_some() { Value::Null } else { self.app.clone() };
        let kept = keep(&v, &self.place, client, self.scope.clone(), "")?;
        self.login.logins.change(|all| drop(all.insert(self.login.key.clone(), kept)))
    }
}

/// The address a browser asks for.
async fn asked(mut stream: TcpStream) -> Option<(TcpStream, Url)> {
    let mut head = vec![];
    let read = async {
        let mut part = [0; 2048];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 1 << 15 {
            match stream.read(&mut part).await {
                Ok(n) if n > 0 => head.extend_from_slice(&part[..n]),
                _ => return,
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.ok()?;
    let head = String::from_utf8_lossy(&head);
    let mut lines = head.lines();
    let target = lines.next()?.strip_prefix("GET ")?.split(' ').next()?;
    let host = lines.filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("host"));
    let host = host.map_or("127.0.0.1", |(_, v)| v.trim());
    let url = Url::parse(&format!("http://{host}{target}")).ok()?;
    Some((stream, url))
}

async fn page(mut stream: TcpStream, status: &str, title: &str, about: &str) {
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Basalt</title><style>body{{background:#101113;color:#e9eaec;\
         font:16px system-ui;display:grid;place-content:center;height:90vh;text-align:center}}p{{color:#9a9da4}}</style>\
         <h2>{}</h2><p>{}</p>",
        safe(title),
        safe(about)
    );
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\
         cache-control: no-store\r\nreferrer-policy: no-referrer\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all((head + &body).as_bytes()).await;
    let _ = stream.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_says_where_to_look() {
        let c = Challenge::read(
            r#"Bearer error="insufficient_scope", scope="a b", resource_metadata="https://x.test/.well-known/r?a=1,2""#,
        );
        assert_eq!((c.scope.as_deref(), c.error.as_deref()), (Some("a b"), Some("insufficient_scope")));
        assert_eq!(c.metadata.unwrap().as_str(), "https://x.test/.well-known/r?a=1,2");
        assert_eq!(Challenge::read("Basic realm=x"), Challenge::default());
    }

    #[test]
    fn only_the_issuer_that_was_asked_counts() {
        let entra = "https://login.test/common/v2.0";
        assert!(is_issuer("https://a.test/", "https://a.test") && is_issuer("https://a.test/x", "https://a.test/x/"));
        assert!(is_issuer(entra, "https://login.test/{tenantid}/v2.0"));
        for (asked, named) in [
            ("https://a.test", "https://b.test"),
            ("https://a.test/x", "https://a.test"),
            (entra, "https://evil.test/{tenantid}/v2.0"),
            ("https://login.test", "https://login.test/{tenantid}"),
        ] {
            assert!(!is_issuer(asked, named), "{asked} {named}");
        }
    }

    #[test]
    fn a_sign_in_belongs_to_one_name() {
        let dir = tempfile::tempdir().unwrap();
        let logins = Logins::load(dir.path().join("l.json"));
        let url = Url::parse("https://a.test/").unwrap();
        let kept = Kept { access: "t".into(), ..Kept::default() };
        logins.change(|all| drop(all.insert(Logins::key("a b", &url), kept))).unwrap();
        logins.forget("a").unwrap();
        assert!(logins.is_in("a b") && !logins.is_in("a"));
        logins.forget("a b").unwrap();
        assert!(!Logins::load(dir.path().join("l.json")).is_in("a b"));
    }

    #[test]
    fn an_address_of_a_sign_in_is_told_from_other_texts() {
        let back = |t| came_back(t).map(|x| x.1);
        assert_eq!(back(" http://127.0.0.1:5/callback?code=a&state=s\n").as_deref(), Some("s"));
        assert_eq!(back("localhost:5/callback?error=no&state=s").as_deref(), Some("s"));
        for other in ["https://mcp.test/?state=s", "npx server ?code=a&state=s", "{}", ""] {
            assert_eq!(back(other), None, "{other}");
        }
    }
}
