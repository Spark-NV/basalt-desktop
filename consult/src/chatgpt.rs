//! Signing in with ChatGPT, and asking models on the user's plan. Follows OpenAI's "Sign in with ChatGPT" for open
//! source apps: the app registers itself with the first sign-in, and the browser brings the answer to this computer.
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use basalt_common::loopback::{asked, page};
use basalt_common::util::random_token;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;

use crate::catalog::Model;
use crate::connect::{events, short, unreachable, Answer, Ask};

/// Stands for the app until its first sign-in gives it an id of its own.
const NEW: &str = "dynamic_agent_client";
const NAME: &str = "Basalt Desktop";
/// What the sign-in asks for. The last one is the use of the plan.
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const PLAN: &str = "chatgpt.tokens.use.direct";
const RESOURCE: &str = "https://api.openai.com/v1";
const BACK: &str = "/auth/callback";
/// A token that ends this soon is renewed before it is used.
const AHEAD: u64 = 120;
const ANSWER: Duration = Duration::from_secs(30);
/// How long the user has to finish in the browser.
const PATIENCE: Duration = Duration::from_secs(10 * 60);
const AGAIN: &str = "Sign in to ChatGPT again on the Add-ons page.";

/// Where OpenAI answers.
#[derive(Clone, Debug)]
pub struct Place {
    pub login: String,
    pub api: String,
}

impl Default for Place {
    fn default() -> Self {
        Place { login: "https://auth.openai.com".into(), api: RESOURCE.into() }
    }
}

/// What a sign-in gave. Without a token the user is signed out, and the rest serves the next sign-in.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Login {
    /// This computer, made up once.
    host: String,
    /// The app as this account registered it.
    client: String,
    /// The account.
    subject: String,
    pub email: String,
    id_token: String,
    access: String,
    refresh: String,
    /// In seconds since 1970.
    expires: u64,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A random id in the form of a UUID.
fn uuid() -> String {
    let t = random_token();
    let variant = ["8", "9", "a", "b"][t.as_bytes()[16] as usize % 4];
    format!("{}-{}-4{}-{variant}{}-{}", &t[..8], &t[8..12], &t[13..16], &t[17..20], &t[20..32])
}

impl Login {
    /// Ready for a sign-in: to the same account, or to `another`.
    pub fn prepare(&mut self, another: bool) {
        if another {
            *self = Login { host: std::mem::take(&mut self.host), ..Login::default() };
        }
        if self.host.is_empty() {
            self.host = format!("urn:uuid:{}", uuid());
        }
    }

    pub fn is_in(&self) -> bool {
        !self.access.is_empty()
    }

    /// Whether the app is registered with an account that is signed out.
    pub fn is_known(&self) -> bool {
        !self.client.is_empty()
    }

    /// The token to send, if it still holds.
    pub fn token(&self) -> Option<&str> {
        (self.is_in() && now() + AHEAD < self.expires).then_some(&self.access)
    }

    /// Signed out, with what the next sign-in to the same account needs.
    pub fn out(&self) -> Self {
        let (host, client, subject, email) =
            (self.host.clone(), self.client.clone(), self.subject.clone(), self.email.clone());
        Login { host, client, subject, email, ..Login::default() }
    }

    fn with(mut self, v: &Value) -> Result<Self, String> {
        let get = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        self.access = get("access_token").ok_or("ChatGPT sent no token")?;
        self.refresh = get("refresh_token").unwrap_or(self.refresh);
        self.expires = now() + v["expires_in"].as_u64().unwrap_or(3600);
        Ok(self)
    }
}

/// Why a request to the sign-in was refused, and whether that is for good.
pub struct Refused {
    pub gone: bool,
    pub why: String,
}

async fn tokens(http: &Client, place: &Place, form: &[(&str, &str)]) -> Result<Value, Refused> {
    let mut body = Url::parse("http://form/").expect("an address");
    body.query_pairs_mut().extend_pairs(form);
    let sent = http
        .post(format!("{}/api/accounts/oauth/token", place.login))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body.query().unwrap_or("").to_owned())
        .timeout(ANSWER)
        .send()
        .await;
    let answer = sent.map_err(|e| Refused { gone: false, why: format!("ChatGPT: {}", unreachable(&e)) })?;
    let ok = answer.status().is_success();
    let text = answer.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    if ok {
        return Ok(v);
    }
    let code = v["error"].as_str().or(v["error"]["code"].as_str()).unwrap_or("");
    let gone = matches!(
        code,
        "invalid_grant"
            | "invalid_refresh_token"
            | "token_expired"
            | "refresh_token_expired"
            | "refresh_token_invalidated"
            | "refresh_token_reused"
    );
    let said = v["error_description"].as_str().or(v["error"]["message"].as_str()).unwrap_or(code);
    Err(Refused { gone, why: format!("ChatGPT refused the sign-in. {}", short(said)).trim().to_owned() })
}

/// Put a new token in the place of one that ends.
pub async fn renew(http: &Client, place: &Place, login: &Login) -> Result<Login, Refused> {
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", &login.client),
        ("refresh_token", &login.refresh),
        ("resource", RESOURCE),
    ];
    let v = tokens(http, place, &form).await.map_err(|r| match r.gone {
        true => Refused { why: AGAIN.into(), ..r },
        false => r,
    })?;
    login.clone().with(&v).map_err(|why| Refused { gone: false, why })
}

/// End the session at OpenAI. Err when that could not be confirmed.
pub async fn revoke(http: &Client, place: &Place, login: &Login) -> Result<(), String> {
    let mut body = Url::parse("http://form/").expect("an address");
    body.query_pairs_mut()
        .append_pair("token", &login.refresh)
        .append_pair("token_type_hint", "refresh_token")
        .append_pair("client_id", &login.client);
    let sent = http
        .post(format!("{}/api/accounts/oauth/revoke", place.login))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body.query().unwrap_or("").to_owned())
        .timeout(ANSWER)
        .send()
        .await;
    match sent {
        Ok(r) if r.status().is_success() => Ok(()),
        _ => Err("Basalt has forgotten the sign-in, but could not tell ChatGPT. You can disconnect Basalt in the \
                  settings of ChatGPT."
            .into()),
    }
}

/// What an ID token says, once its signature, sender, receiver, time and `nonce` are right.
fn claims(token: &str, keys: &Value, issuer: &str, client: &str, nonce: &str) -> Option<Value> {
    let part = |s: &str| URL_SAFE_NO_PAD.decode(s).ok();
    let (signed, signature) = token.rsplit_once('.')?;
    let (head, body) = signed.split_once('.')?;
    let head: Value = serde_json::from_slice(&part(head)?).ok()?;
    let key = keys["keys"].as_array()?.iter().find(|k| k["kid"] == head["kid"] && k["kty"] == "RSA")?;
    if head["alg"] != "RS256" {
        return None;
    }
    let public = ring::signature::RsaPublicKeyComponents { n: part(key["n"].as_str()?)?, e: part(key["e"].as_str()?)? };
    let how = &ring::signature::RSA_PKCS1_2048_8192_SHA256;
    public.verify(how, signed.as_bytes(), &part(signature)?).ok()?;
    let v: Value = serde_json::from_slice(&part(body)?).ok()?;
    let to = v["aud"] == client || v["aud"].as_array().is_some_and(|a| a.iter().any(|x| x == client));
    let from = v["iss"].as_str().is_some_and(|i| i.trim_end_matches('/') == issuer);
    let right = to && from && v["nonce"] == nonce && v["exp"].as_u64().is_some_and(|e| e > now());
    (right && v["sub"].as_str().is_some_and(|s| !s.is_empty())).then_some(v)
}

pub struct SignIn {
    /// Where the user signs in.
    pub url: String,
    pub waits: Waits,
}

pub struct Waits {
    http: Client,
    place: Place,
    listener: TcpListener,
    /// What is known of the account so far; empty for a new one.
    login: Login,
    back: String,
    state: String,
    nonce: String,
    verifier: String,
}

/// Begin to sign in, to the account of `login` if the app is registered with one.
pub async fn begin(http: &Client, place: &Place, login: Login) -> Result<SignIn, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let back = format!("http://127.0.0.1:{port}{BACK}");
    let (state, nonce, verifier) = (random_token(), random_token(), random_token());
    let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
    let mut url = Url::parse(&format!("{}/api/accounts/authorize", place.login)).map_err(|e| e.to_string())?;
    {
        let mut q = url.query_pairs_mut();
        if login.is_known() {
            q.append_pair("client_id", &login.client);
            // an ID token names the account; without one the user picks it
            if !login.id_token.is_empty() {
                q.append_pair("id_token_hint", &login.id_token);
            }
        } else {
            q.append_pair("client_id", NEW).append_pair("agent_name_hint", NAME);
        }
        q.append_pair("ext_agent_host_id", &login.host).append_pair("response_type", "code");
        q.append_pair("redirect_uri", &back).append_pair("scope", SCOPE).append_pair("resource", RESOURCE);
        q.append_pair("state", &state).append_pair("nonce", &nonce);
        q.append_pair("code_challenge", &proof).append_pair("code_challenge_method", "S256");
    }
    let waits = Waits { http: http.clone(), place: place.clone(), listener, login, back, state, nonce, verifier };
    Ok(SignIn { url: url.into(), waits })
}

impl Waits {
    /// Wait for the browser to come back. Answers with what the sign-in gives.
    pub async fn end(self) -> Result<Login, String> {
        let wait = async {
            loop {
                let Ok((stream, _)) = self.listener.accept().await else { continue };
                let Some((stream, url)) = asked(stream).await else { continue };
                match self.look(&url) {
                    Some(found) => return (found, stream),
                    None => page(stream, "404 Not Found", "This page is not here", "").await,
                }
            }
        };
        let Ok((found, stream)) = tokio::time::timeout(PATIENCE, wait).await else {
            return Err("The sign-in was not finished in the browser.".into());
        };
        let done = match found {
            Ok((code, client)) => self.finish(&code, client).await,
            Err(e) => Err(e),
        };
        match &done {
            Ok(_) => {
                let about = "Consult can use your ChatGPT plan now. You can close this page.";
                page(stream, "200 OK", "Basalt is signed in to ChatGPT", about).await
            }
            Err(e) => page(stream, "400 Bad Request", "The sign-in did not work", e).await,
        }
        done
    }

    /// The code and the app's id that an address brings, or why it brings none. None for any other address.
    fn look(&self, url: &Url) -> Option<Result<(String, String), String>> {
        let get =
            |k: &str| url.query_pairs().find(|(q, _)| q == k).map(|(_, v)| v.into_owned()).filter(|v| !v.is_empty());
        // any page can send the browser here, so that only the right state counts
        if url.path() != BACK || get("state").as_ref() != Some(&self.state) {
            return None;
        }
        if let Some(error) = get("error") {
            let why = if error == "access_denied" { "You did not allow it.".into() } else { error };
            return Some(Err(get("error_description").unwrap_or(why)));
        }
        if get("iss").is_some_and(|i| i.trim_end_matches('/') != self.place.login) {
            return Some(Err("The answer came from another server than the one that was asked.".into()));
        }
        let known = Some(self.login.client.clone()).filter(|c| !c.is_empty());
        Some(match (get("code"), known, get("client_id")) {
            (None, ..) => Err("ChatGPT sent no code.".into()),
            (_, Some(k), Some(c)) if k != c => Err("ChatGPT answered for another app.".into()),
            (_, None, None) => Err("ChatGPT did not register Basalt.".into()),
            (Some(code), k, c) => Ok((code, k.or(c).unwrap_or_default())),
        })
    }

    async fn finish(&self, code: &str, client: String) -> Result<Login, String> {
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", &client),
            ("code", code),
            ("code_verifier", &self.verifier),
            ("redirect_uri", &self.back),
            ("resource", RESOURCE),
        ];
        let v = tokens(&self.http, &self.place, &form).await.map_err(|r| r.why)?;
        let keys = self.http.get(format!("{}/.well-known/jwks.json", self.place.login)).timeout(ANSWER).send().await;
        let keys: Value = match keys {
            Ok(r) => r.json().await.unwrap_or_default(),
            Err(e) => return Err(format!("ChatGPT: {}", unreachable(&e))),
        };
        let id_token = v["id_token"].as_str().unwrap_or("").to_owned();
        let who = claims(&id_token, &keys, &self.place.login, &client, &self.nonce)
            .ok_or("ChatGPT's answer does not prove who signed in.")?;
        let subject = who["sub"].as_str().unwrap_or("").to_owned();
        if !self.login.subject.is_empty() && self.login.subject != subject {
            return Err("This is another account than before. Use \"Another account\" to change it.".into());
        }
        if !v["scope"].as_str().is_some_and(|s| s.split(' ').any(|w| w == PLAN)) {
            return Err("ChatGPT does not let Basalt use your plan. Sign in again and allow it.".into());
        }
        let email = who["email"].as_str().unwrap_or("").to_owned();
        Login { client, subject, email, id_token, ..self.login.clone() }.with(&v)
    }
}

/// What went wrong, in words the user can act on.
fn refused(status: u16, v: &Value) -> String {
    let code = v["error"]["code"].as_str().unwrap_or("");
    let said = v["error"]["message"].as_str().or(v["detail"].as_str()).map_or_else(String::new, short);
    match (code, status) {
        ("subscription_sharing_usage_limit_exceeded", _) => {
            "Your ChatGPT plan, or its limit for Basalt, is used up for now. See chatgpt.com/settings/usage.".into()
        }
        ("subscription_sharing_user_not_eligible", _) => {
            format!("Your ChatGPT plan cannot be used in other apps. {said}").trim().to_owned()
        }
        ("subscription_sharing_invalid_user", _) | (_, 401) => format!("ChatGPT did not accept the sign-in. {AGAIN}"),
        (_, 503) => "ChatGPT cannot be asked right now. Try again later.".into(),
        _ => format!("ChatGPT answered with an error ({status}). {said}").trim().to_owned(),
    }
}

/// How hard a model can be asked to think, as the API takes it. The list of models also names some that only OpenAI's
/// own apps have.
const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
/// For a model that does not say which of them it has.
const EFFORTS_USUAL: [&str; 3] = ["low", "medium", "high"];

/// The models this account may ask. They cost nothing beside the plan.
pub async fn models(http: &Client, place: &Place, token: &str) -> Result<Vec<Model>, String> {
    let sent = http.get(format!("{}/models", place.api)).bearer_auth(token).timeout(ANSWER).send().await;
    let answer = sent.map_err(|e| format!("ChatGPT's list of models: {}", unreachable(&e)))?;
    let status = answer.status().as_u16();
    let v: Value = answer.json().await.unwrap_or_default();
    if status != 200 {
        return Err(refused(status, &v));
    }
    let shown = v["models"].as_array().ok_or("ChatGPT's list of models could not be read.")?.iter();
    let model = |m: &Value| {
        let id = m["slug"].as_str()?;
        let name = m["display_name"].as_str().unwrap_or(id);
        let (id, name) = (format!("chatgpt:{id}"), format!("ChatGPT: {name}"));
        let levels = m["supported_reasoning_levels"].as_array().into_iter().flatten();
        let named: Vec<&str> = levels.filter_map(|l| l["effort"].as_str().or(l.as_str())).collect();
        let named = if named.is_empty() { EFFORTS_USUAL.to_vec() } else { named };
        let efforts = named.into_iter().filter(|e| EFFORTS.contains(e)).map(str::to_owned).collect();
        let usual_effort = m["default_reasoning_level"].as_str().map(str::to_owned);
        Some(Model { id, name, efforts, usual_effort, ..Model::default() })
    };
    Ok(shown.filter(|m| m["visibility"] == "list").filter_map(model).collect())
}

/// Ask a model on the user's plan. `wrote` hears how many characters there are so far.
pub async fn ask(
    http: &Client,
    place: &Place,
    token: &str,
    ask: &Ask<'_>,
    mut wrote: impl FnMut(usize),
) -> Result<Answer, String> {
    // how much it may write cannot be said here
    let mut body = json!({"model": ask.model, "instructions": ask.role, "input": ask.messages, "store": false,
        "stream": true});
    if let Some(effort) = ask.effort {
        body["reasoning"] = json!({"effort": effort});
    }
    let sent = http.post(format!("{}/responses", place.api)).bearer_auth(token).json(&body).send().await;
    let answer = sent.map_err(|e| unreachable(&e))?;
    if !answer.status().is_success() {
        let status = answer.status().as_u16();
        return Err(refused(status, &answer.json().await.unwrap_or_default()));
    }
    let (mut a, mut ended) = (Answer { cost: Some(0.), ..Answer::default() }, false);
    let read = events(answer, |v| {
        let kind = v["type"].as_str().unwrap_or("");
        match kind {
            "response.output_text.delta" => {
                a.text.push_str(v["delta"].as_str().unwrap_or(""));
                wrote(a.text.len());
            }
            "response.completed" | "response.incomplete" => {
                let used = &v["response"]["usage"];
                a.read = used["input_tokens"].as_u64().unwrap_or(0);
                a.written = used["output_tokens"].as_u64().unwrap_or(0);
                (ended, a.cut) = (true, kind == "response.incomplete");
                return Ok(false);
            }
            "response.failed" => return Err(refused(500, &v["response"])),
            "error" => return Err(refused(500, &json!({"error": v}))),
            _ => {}
        }
        Ok(true)
    });
    read.await?;
    match a.text.trim().is_empty() {
        true => Err("It gave no answer.".into()),
        false if !ended => Err("Its answer broke off.".into()),
        false => Ok(a),
    }
}

#[cfg(test)]
#[path = "chatgpt_tests.rs"]
mod tests;
