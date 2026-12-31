//! Asking one model: the request, and its answer as it is written.
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::{Client, Response};
use serde_json::{json, Value};

use crate::providers::Via;

/// A model that sends nothing for this long is given up. One that thinks hard can be silent for many minutes.
const SILENT: Duration = Duration::from_secs(1200);
const ERROR_MAX: usize = 300;

/// Where OpenRouter answers.
pub const OPENROUTER: &str = "https://openrouter.ai/api/v1";

pub struct Ask<'a> {
    pub model: &'a str,
    /// Who the model is to be.
    pub role: &'a str,
    /// The conversation: `{role, content}`, the newest last.
    pub messages: &'a [Value],
    /// The most tokens it may write.
    pub write: u64,
    /// Only providers that neither keep the text nor train on it.
    pub private: bool,
    /// Who is to run the model, on OpenRouter.
    pub via: Via,
    /// How hard it is to think, on the ChatGPT plan; None leaves it to the model.
    pub effort: Option<&'a str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub text: String,
    pub read: u64,
    pub written: u64,
    /// In dollars, as the connection counts it.
    pub cost: Option<f64>,
    /// It reached the limit before it was done.
    pub cut: bool,
}

/// A client without a limit for the whole answer: a long one takes minutes.
pub fn client() -> Client {
    basalt_common::fetch::install_tls_provider();
    let agent = concat!("basalt-desktop/", env!("CARGO_PKG_VERSION"));
    let b = Client::builder().user_agent(agent).connect_timeout(Duration::from_secs(20)).read_timeout(SILENT);
    let b = b.tcp_keepalive(Duration::from_secs(60));
    b.redirect(reqwest::redirect::Policy::none()).build().expect("TLS client")
}

pub(crate) fn short(text: &str) -> String {
    text.chars().take(ERROR_MAX).collect()
}

/// What went wrong, in words the user can act on. The key is in no part of it.
fn refused(status: u16, body: &str) -> String {
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let said = v["error"]["message"].as_str().or(v["error"].as_str()).map_or_else(|| short(body), short);
    let why = match status {
        401 => "OpenRouter does not accept the key. Enter it again on the Add-ons page.".into(),
        402 => format!("There is not enough credit on OpenRouter for this. {said}"),
        404 => format!("OpenRouter has no provider for this model that fits your choices on the Add-ons page. {said}"),
        429 => format!("The model is busy. {said}"),
        _ => format!("OpenRouter answered with an error ({status}). {said}"),
    };
    why.trim().to_owned()
}

pub(crate) fn unreachable(e: &reqwest::Error) -> String {
    if e.is_timeout() { "It took too long to answer." } else { "It could not be reached." }.into()
}

/// The `data:` payloads of a stream, handed to `each` until it answers false.
pub(crate) async fn events(
    answer: Response,
    mut each: impl FnMut(&Value) -> Result<bool, String>,
) -> Result<(), String> {
    let (mut bytes, mut held) = (answer.bytes_stream(), Vec::<u8>::new());
    while let Some(piece) = bytes.next().await {
        held.extend_from_slice(&piece.map_err(|e| unreachable(&e))?);
        while let Some(end) = held.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = held.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim_end().strip_prefix("data:").map(str::trim) else { continue };
            if data == "[DONE]" {
                return Ok(());
            }
            let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
            if !each(&v)? {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Ask a model on OpenRouter. `wrote` hears how many characters there are so far.
pub async fn openrouter(
    http: &Client,
    base: &str,
    key: &str,
    ask: &Ask<'_>,
    mut wrote: impl FnMut(usize),
) -> Result<Answer, String> {
    let mut messages = vec![json!({"role": "system", "content": ask.role})];
    messages.extend(ask.messages.iter().cloned());
    let mut body = json!({"model": ask.model, "messages": messages, "stream": true, "max_tokens": ask.write});
    let wish = ask.via.wish(ask.private);
    if !wish.is_null() {
        body["provider"] = wish;
    }
    let sent = http.post(format!("{base}/chat/completions")).bearer_auth(key).json(&body).send().await;
    let answer = sent.map_err(|e| unreachable(&e))?;
    if !answer.status().is_success() {
        let status = answer.status().as_u16();
        return Err(refused(status, &answer.text().await.unwrap_or_default()));
    }
    let (mut a, mut ended) = (Answer::default(), false);
    let read = events(answer, |v| {
        if !v["error"].is_null() {
            let code = v["error"]["code"].as_u64().unwrap_or(500);
            return Err(refused(code as u16, &v.to_string()));
        }
        if let Some(u) = v["usage"].as_object() {
            let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
            (a.read, a.written) = (n("prompt_tokens"), n("completion_tokens"));
            a.cost = u.get("cost").and_then(Value::as_f64);
        }
        let choice = &v["choices"][0];
        if let Some(t) = choice["delta"]["content"].as_str().filter(|t| !t.is_empty()) {
            a.text.push_str(t);
            wrote(a.text.len());
        }
        if let Some(why) = choice["finish_reason"].as_str() {
            (ended, a.cut) = (true, why == "length");
        }
        Ok(true)
    });
    read.await?;
    match a.text.trim().is_empty() {
        true if a.cut => Err("It used up its room for thinking and wrote no answer.".into()),
        true => Err("It gave no answer.".into()),
        false if !ended => Err("Its answer broke off.".into()),
        false => Ok(a),
    }
}

/// OpenRouter's models. They are public: no key goes along.
pub async fn openrouter_models(http: &Client, base: &str) -> Result<Value, String> {
    let sent = http.get(format!("{base}/models")).timeout(Duration::from_secs(30)).send().await;
    let answer = sent.map_err(|e| format!("OpenRouter's list of models: {}", unreachable(&e)))?;
    let status = answer.status().as_u16();
    if status != 200 {
        return Err(refused(status, &answer.text().await.unwrap_or_default()));
    }
    answer.json().await.map_err(|_| "OpenRouter's list of models could not be read.".into())
}

/// Who offers a model. The list is public, but how fast each one is is only told to those with a key.
pub async fn openrouter_providers(http: &Client, base: &str, key: &str, model: &str) -> Result<Value, String> {
    let ask = || http.get(format!("{base}/models/{model}/endpoints")).timeout(Duration::from_secs(30));
    let failed = |e: reqwest::Error| format!("OpenRouter's list of providers: {}", unreachable(&e));
    let mut answer = ask().bearer_auth(key).send().await.map_err(failed)?;
    if matches!(answer.status().as_u16(), 401 | 403) {
        answer = ask().send().await.map_err(failed)?;
    }
    match answer.status().as_u16() {
        200 => answer.json().await.map_err(|_| "OpenRouter's list of providers could not be read.".into()),
        status => Err(refused(status, &answer.text().await.unwrap_or_default())),
    }
}

/// Whether OpenRouter takes the key.
pub async fn openrouter_key(http: &Client, base: &str, key: &str) -> Result<(), String> {
    let sent = http.get(format!("{base}/key")).bearer_auth(key).timeout(Duration::from_secs(30)).send().await;
    let answer = sent.map_err(|e| format!("OpenRouter: {}", unreachable(&e)))?;
    match answer.status().as_u16() {
        200 => Ok(()),
        status => Err(refused(status, &answer.text().await.unwrap_or_default())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use axum::{http::StatusCode, Json, Router};
    use std::sync::{Arc, Mutex};

    async fn serve(app: Router) -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        base
    }

    fn line(v: Value) -> String {
        format!("data: {v}\n\n")
    }

    async fn asked(stream: String, private: bool) -> (Result<Answer, String>, Value) {
        let seen = Arc::new(Mutex::new(Value::Null));
        let kept = seen.clone();
        let chat = post(move |Json(b): Json<Value>| async move {
            *kept.lock().unwrap() = b;
            stream
        });
        let base = serve(Router::new().route("/chat/completions", chat)).await;
        let messages = [json!({"role": "user", "content": "why"})];
        let ask = Ask {
            model: "a/b",
            role: "You review.",
            messages: &messages,
            write: 50,
            private,
            via: Via::Automatic,
            effort: None,
        };
        let r = openrouter(&client(), &base, "secret-key", &ask, |_| {}).await;
        let sent = seen.lock().unwrap().clone();
        (r, sent)
    }

    #[tokio::test]
    async fn an_answer_comes_with_its_cost_and_the_wish_for_privacy_goes_along() {
        let stream = [
            ": OPENROUTER PROCESSING\n\n".to_owned(),
            line(json!({"choices": [{"delta": {"content": "Be"}}]})),
            line(json!({"choices": [{"delta": {"content": "cause"}, "finish_reason": "stop"}]})),
            line(json!({"choices": [], "usage": {"prompt_tokens": 9, "completion_tokens": 2, "cost": 0.5}})),
            "data: [DONE]\n\n".to_owned(),
        ];
        let (r, sent) = asked(stream.concat(), true).await;
        let want = Answer { text: "Because".into(), read: 9, written: 2, cost: Some(0.5), cut: false };
        assert_eq!(r.unwrap(), want);
        assert_eq!(sent["provider"], json!({"data_collection": "deny"}));
        assert_eq!((&sent["messages"][0]["role"], &sent["max_tokens"]), (&json!("system"), &json!(50)));
        assert!(asked(String::new(), false).await.1["provider"].is_null());
    }

    #[tokio::test]
    async fn a_half_or_empty_answer_is_no_answer() {
        let half = line(json!({"choices": [{"delta": {"content": "Be"}}]}));
        assert_eq!(asked(half, false).await.0.unwrap_err(), "Its answer broke off.");
        let thought = line(json!({"choices": [{"delta": {}, "finish_reason": "length"}]}));
        assert!(asked(thought, false).await.0.unwrap_err().contains("room for thinking"));
        let failed = line(json!({"error": {"code": 429, "message": "slow down"}}));
        assert_eq!(asked(failed, false).await.0.unwrap_err(), "The model is busy. slow down");
    }

    #[tokio::test]
    async fn a_refused_key_is_said_without_the_key() {
        let no = get(|| async { (StatusCode::UNAUTHORIZED, Json(json!({"error": {"message": "secret-key"}}))) });
        let base = serve(Router::new().route("/key", no)).await;
        let e = openrouter_key(&client(), &base, "secret-key").await.unwrap_err();
        assert!(e.contains("does not accept the key") && !e.contains("secret-key"), "{e}");
    }
}
