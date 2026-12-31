use std::sync::{Arc, Mutex};

use axum::extract::Form;
use axum::routing::{get, post};
use axum::{http::StatusCode, Json, Router};
use ring::rsa::{KeyPair, KeyPairComponents, PublicKeyComponents};
use std::collections::BTreeMap;

use super::*;
use crate::connect::client;
use crate::store::Store;

/// The example key of RFC 7515, A.2: n, e, d, p, q, dp, dq, qi.
const KEY: [&str; 8] = [
    "ofgWCuLjybRlzo0tZWJjNiuSfb4p4fAkd_wWJcyQoTbji9k0l8W26mPddxHmfHQp-Vaw-4qPCJrcS2mJPMEzP1Pt0Bm4d4QlL-yR\
     T-SFd2lZS-pCgNMsD1W_YpRPEwOWvG6b32690r2jZ47soMZo9wGzjb_7OMg0LOL-bSf63kpaSHSXndS5z5rexMdbBYUsLA9e-KXB\
     dQOS-UTo7WTBEMa2R2CapHg665xsmtdVMTBQY4uDZlxvb3qCo5ZwKh9kG4LT6_I5IhlJH7aGhyxXFvUK-DWNmoudF8NAco9_h9ia\
     GNj8q2ethFkMLs91kzk2PAcDTW9gb54h4FRWyuXpoQ",
    "AQAB",
    "Eq5xpGnNCivDflJsRQBXHx1hdR1k6Ulwe2JZD50LpXyWPEAeP88vLNO97IjlA7_GQ5sLKMgvfTeXZx9SE-7YwVol2NXOoAJe46su\
     i395IW_GO-pWJ1O0BkTGoVEn2bKVRUCgu-GjBVaYLU6f3l9kJfFNS3E0QbVdxzubSu3Mkqzjkn439X0M_V51gfpRLI9JYanrC4D4\
     qAdGcopV_0ZHHzQlBjudU2QvXt4ehNYTCBr6XCLQUShb1juUO1ZdiYoFaFQT5Tw8bGUl_x_jTj3ccPDVZFD9pIuhLhBOneufuBiB\
     4cS98l2SR_RQyGWSeWjnczT0QU91p1DhOVRuOopznQ",
    "4BzEEOtIpmVdVEZNCqS7baC4crd0pqnRH_5IB3jw3bcxGn6QLvnEtfdUdiYrqBdss1l58BQ3KhooKeQTa9AB0Hw_Py5PJdTJNPY8\
     cQn7ouZ2KKDcmnPGBY5t7yLc1QlQ5xHdwW1VhvKn-nXqhJTBgIPgtldC-KDV5z-y2XDwGUc",
    "uQPEfgmVtjL0Uyyx88GZFF1fOunH3-7cepKmtH4pxhtCoHqpWmT8YAmZxaewHgHAjLYsp1ZSe7zFYHj7C6ul7TjeLQeZD_YwD66t\
     62wDmpe_HlB-TnBA-njbglfIsRLtXlnDzQkv5dTltRJ11BKBBypeeF6689rjcJIDEz9RWdc",
    "BwKfV3Akq5_MFZDFZCnW-wzl-CCo83WoZvnLQwCTeDv8uzluRSnm71I3QCLdhrqE2e9YkxvuxdBfpT_PI7Yz-FOKnu1R6HsJeDCj\
     n12Sk3vmAktV2zb34MCdy7cpdTh_YVr7tss2u6vneTwrA86rZtu5Mbr1C1XsmvkxHQAdYo0",
    "h_96-mK1R_7glhsum81dZxjTnYynPbZpHziZjeeHcXYsXaaMwkOlODsWa7I9xXDoRwbKgB719rrmI2oKr6N3Do9U0ajaHF-NKJnw\
     gjMd2w9cjz3_-kyNlxAr2v4IKhGNpmM5iIgOS1VZnOZ68m6_pbLBSp3nssTdlqvd0tIiTHU",
    "IYd7DHOhrWvxkwPQsRM2tOgrjbcrfvtQJipd-DlcxyVuuM9sQLdgjVk2oy26F0EmpScGLq2MowX7fhd_QJQ3ydy5cY7YIBi87w93\
     IKLEdfnbJtoOPLUW0ITrJReOgo1cq9SbsxYawBgfp_gh6A5603k2-ZQwVK0JKSHuLFkuQ3U",
];

fn signed(claims: &Value) -> String {
    let [n, e, d, p, q, dp, dq, qi] = KEY.map(|k| URL_SAFE_NO_PAD.decode(k).unwrap());
    let public_key = PublicKeyComponents { n, e };
    let key = KeyPair::from_components(&KeyPairComponents { public_key, d, p, q, dP: dp, dQ: dq, qInv: qi }).unwrap();
    let part = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
    let text = format!("{}.{}", part(&json!({"alg": "RS256", "kid": "k1"})), part(claims));
    let mut signature = vec![0; key.public().modulus_len()];
    let random = ring::rand::SystemRandom::new();
    key.sign(&ring::signature::RSA_PKCS1_SHA256, &random, text.as_bytes(), &mut signature).unwrap();
    format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn keys() -> Value {
    json!({"keys": [{"kid": "k1", "kty": "RSA", "n": KEY[0], "e": KEY[1]}]})
}

#[derive(Default)]
struct Openai {
    /// What came to the token and revoke pages, and the last question.
    forms: Vec<BTreeMap<String, String>>,
    question: Value,
    /// What it answers next.
    nonce: String,
    subject: String,
    scope: String,
    lasts: u64,
    refuse: String,
    stream: String,
}

struct World {
    store: Arc<Store>,
    openai: Arc<Mutex<Openai>>,
    dir: tempfile::TempDir,
    place: Place,
}

async fn world() -> World {
    let openai = Openai { subject: "u1".into(), scope: SCOPE.into(), lasts: 3600, ..Openai::default() };
    let openai = Arc::new(Mutex::new(openai));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let (o, issuer) = (openai.clone(), base.clone());
    let token = move |Form(f): Form<BTreeMap<String, String>>| async move {
        let mut o = o.lock().unwrap();
        let client = f["client_id"].clone();
        o.forms.push(f);
        if !o.refuse.is_empty() {
            return (StatusCode::BAD_REQUEST, Json(json!({"error": o.refuse})));
        }
        let id = signed(&json!({"iss": issuer, "aud": [client], "sub": o.subject, "nonce": o.nonce,
            "exp": now() + 600, "email": "someone@example.com"}));
        let n = o.forms.len();
        (
            StatusCode::OK,
            Json(json!({"access_token": format!("access-{n}"), "refresh_token": format!("refresh-{n}"),
            "id_token": id, "expires_in": o.lasts, "scope": o.scope})),
        )
    };
    let (o, r) = (openai.clone(), openai.clone());
    let answer = move |Json(b): Json<Value>| async move {
        let mut o = o.lock().unwrap();
        o.question = b;
        o.stream.clone()
    };
    let revoke = move |Form(f): Form<BTreeMap<String, String>>| async move { r.lock().unwrap().forms.push(f) };
    let list = json!({"models": [{"slug": "big", "display_name": "Big", "visibility": "list",
        "default_reasoning_level": "medium", "supported_reasoning_levels": [{"effort": "low"}, {"effort": "max"},
            {"effort": "ultra"}]},
        {"slug": "hidden", "visibility": "hide"}]});
    let app = Router::new()
        .route("/api/accounts/oauth/token", post(token))
        .route("/api/accounts/oauth/revoke", post(revoke))
        .route("/.well-known/jwks.json", get(|| async { Json(keys()) }))
        .route("/v1/models", get(move || async move { Json(list) }))
        .route("/v1/responses", post(answer));
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let place = Place { login: base.clone(), api: format!("{base}/v1") };
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::at(dir.path().join("c.json"), String::new(), place.clone()).unwrap());
    World { store, openai, dir, place }
}

fn part(url: &str, key: &str) -> String {
    let url = Url::parse(url).unwrap();
    let found = url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
    found.unwrap_or_default()
}

impl World {
    /// Sign in; the browser comes back with `more`. Answers the page's address and what the browser shows.
    async fn sign_in(&self, another: bool, more: &str) -> (String, String) {
        let url = self.store.sign_in(another).await.unwrap();
        self.openai.lock().unwrap().nonce = part(&url, "nonce");
        let back = format!("{}?state={}&{more}", part(&url, "redirect_uri"), part(&url, "state"));
        let shown = client().get(back).send().await.unwrap().text().await.unwrap();
        for _ in 0..100 {
            if self.store.view()["chatgpt"]["signing"] == false {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        (url, shown)
    }

    async fn ask(&self, stream: Vec<Value>) -> Result<Answer, String> {
        self.openai.lock().unwrap().stream = stream.iter().map(|v| format!("event: x\ndata: {v}\n\n")).collect();
        self.store.ask("chatgpt:big", "You review.", &[json!({"role": "user", "content": "why"})], 9, |_| {}).await
    }
}

fn done() -> Vec<Value> {
    vec![
        json!({"type": "response.output_text.delta", "delta": "Because"}),
        json!({"type": "response.completed", "response": {"usage": {"input_tokens": 3, "output_tokens": 1}}}),
    ]
}

#[tokio::test]
async fn the_first_sign_in_registers_the_app_and_the_next_one_uses_it() {
    let w = world().await;
    let (url, shown) = w.sign_in(false, "code=c1&client_id=mine").await;
    assert!(shown.contains("signed in to ChatGPT"), "{shown}");
    assert_eq!((part(&url, "client_id"), part(&url, "agent_name_hint")), (NEW.into(), NAME.into()));
    assert!(part(&url, "redirect_uri").starts_with("http://127.0.0.1:") && part(&url, "scope").contains(PLAN));
    let host = part(&url, "ext_agent_host_id");
    assert!(host.starts_with("urn:uuid:") && host.len() == 45 && host.as_bytes()[23] == b'4', "{host}");
    {
        let o = w.openai.lock().unwrap();
        let f = &o.forms[0];
        assert_eq!((f["client_id"].as_str(), f["code"].as_str()), ("mine", "c1"));
        assert_eq!(f["redirect_uri"], part(&url, "redirect_uri"));
        assert_eq!(URL_SAFE_NO_PAD.encode(Sha256::digest(&f["code_verifier"])), part(&url, "code_challenge"));
    }
    let v = w.store.view();
    assert_eq!((&v["chatgpt"]["on"], &v["chatgpt"]["email"]), (&json!(true), &json!("someone@example.com")));
    assert!(!v.to_string().contains("access-1") && !v.to_string().contains("refresh-1"));
    // the model answers on the plan
    assert_eq!(w.store.models().await.unwrap()[0].name, "ChatGPT: Big");
    w.store.pick("chatgpt:big", true).unwrap();
    let a = w.ask(done()).await.unwrap();
    assert_eq!((a.text.as_str(), a.read, a.cost), ("Because", 3, Some(0.)));
    let q = w.openai.lock().unwrap().question.clone();
    assert_eq!((&q["store"], &q["stream"], &q["instructions"]), (&json!(false), &json!(true), &json!("You review.")));
    assert!(q["max_output_tokens"].is_null() && q["reasoning"].is_null());
    // it thinks as hard as the user chose, among the levels it has
    assert_eq!(w.store.view()["models"][0]["efforts"], json!(["low", "max"]));
    assert!(w.store.set_effort("chatgpt:big", "ultra").await.is_err());
    w.store.set_effort("chatgpt:big", "max").await.unwrap();
    w.ask(done()).await.unwrap();
    assert_eq!(w.openai.lock().unwrap().question["reasoning"], json!({"effort": "max"}));
    w.store.set_effort("chatgpt:big", "").await.unwrap();
    assert!(w.store.view()["models"][0]["effort"].is_null());
    // signed out, the account is known and its models are not offered
    w.store.sign_out().await.unwrap();
    assert_eq!(w.openai.lock().unwrap().forms.last().unwrap()["token"], "refresh-1");
    assert!(!w.store.ready() && w.store.view()["chatgpt"]["known"] == true);
    assert!(!std::fs::read_to_string(w.dir.path().join("c.json")).unwrap().contains("access-1"));
    let (again, _) = w.sign_in(false, "code=c2").await;
    assert_eq!((part(&again, "client_id"), part(&again, "agent_name_hint")), ("mine".into(), String::new()));
    assert_eq!(part(&again, "ext_agent_host_id"), host);
    assert!(w.store.ready());
}

#[tokio::test]
async fn what_the_browser_brings_is_checked() {
    let w = world().await;
    let (_, shown) = w.sign_in(false, "error=access_denied").await;
    assert!(shown.contains("did not allow") && w.store.view()["problem"] == "You did not allow it.");
    assert!(w.sign_in(false, "code=c").await.1.contains("did not register"));
    w.openai.lock().unwrap().scope = "openid".into();
    assert!(w.sign_in(false, "code=c&client_id=mine").await.1.contains("use your plan"));
    w.openai.lock().unwrap().scope = SCOPE.into();
    assert!(w.store.view()["chatgpt"]["on"] == false);
    w.sign_in(false, "code=c&client_id=mine").await;
    assert!(w.sign_in(false, "code=c&client_id=other").await.1.contains("another app"));
    w.openai.lock().unwrap().subject = "u2".into();
    assert!(w.sign_in(false, "code=c").await.1.contains("another account"));
    assert!(w.sign_in(true, "code=c&client_id=theirs").await.1.contains("signed in"));
    // another state is not this sign-in, and it goes on waiting
    let url = w.store.sign_in(false).await.unwrap();
    let r = client().get(format!("{}?state=x&code=c", part(&url, "redirect_uri"))).send().await.unwrap();
    assert!(r.status() == 404 && w.store.view()["chatgpt"]["signing"] == true);
    w.store.leave();
    assert!(w.store.view()["chatgpt"]["signing"] == false);
}

#[test]
fn an_id_token_counts_only_when_all_of_it_is_right() {
    let good = json!({"iss": "https://i", "aud": "me", "sub": "u", "nonce": "n", "exp": now() + 60});
    let of = |token: &str| claims(token, &keys(), "https://i", "me", "n");
    assert!(of(&signed(&good)).is_some());
    let wrong = [
        ("iss", json!("https://j")),
        ("aud", json!("you")),
        ("nonce", json!("m")),
        ("exp", json!(9)),
        ("sub", json!("")),
    ];
    for (k, v) in wrong {
        let mut c = good.clone();
        c[k] = v;
        assert!(of(&signed(&c)).is_none(), "{k}");
    }
    let token = signed(&good);
    let other = URL_SAFE_NO_PAD.encode(good.to_string().replace("\"u\"", "\"x\""));
    let parts: Vec<&str> = token.split('.').collect();
    assert!(of(&format!("{}.{other}.{}", parts[0], parts[2])).is_none());
}

#[tokio::test]
async fn a_token_is_renewed_once_and_a_dead_one_signs_out() {
    let w = world().await;
    w.openai.lock().unwrap().lasts = 1;
    w.sign_in(false, "code=c&client_id=mine").await;
    w.store.pick("chatgpt:big", true).unwrap();
    w.openai.lock().unwrap().lasts = 3600;
    let (a, b) = tokio::join!(w.ask(done()), w.ask(done()));
    assert!(a.is_ok() && b.is_ok());
    {
        let o = w.openai.lock().unwrap();
        assert_eq!(o.forms.len(), 2);
        assert_eq!((o.forms[1]["refresh_token"].as_str(), o.forms[1]["client_id"].as_str()), ("refresh-1", "mine"));
    }
    // it is read back by the next start, and a refusal for good ends it
    w.openai.lock().unwrap().lasts = 1;
    w.sign_in(false, "code=c").await;
    let file = w.dir.path().join("c.json");
    let next = Store::at(file, String::new(), w.place.clone()).unwrap();
    assert!(next.ready());
    w.openai.lock().unwrap().refuse = "temporarily_unavailable".into();
    assert!(next.models().await.is_err() && next.ready());
    w.openai.lock().unwrap().refuse = "refresh_token_reused".into();
    assert!(next.models().await.unwrap_err().contains("Sign in to ChatGPT again") && !next.ready());
}

#[tokio::test]
async fn only_a_finished_answer_counts() {
    let w = world().await;
    w.sign_in(false, "code=c&client_id=mine").await;
    let mut half = done();
    half.pop();
    assert_eq!(w.ask(half).await.unwrap_err(), "Its answer broke off.");
    let error = json!({"code": "subscription_sharing_usage_limit_exceeded", "message": "no"});
    let failed = json!({"type": "response.failed", "response": {"error": error}});
    assert!(w.ask(vec![failed]).await.unwrap_err().contains("used up"));
    assert!(refused(403, &json!({"detail": "not here"})).contains("(403). not here"));
    assert!(refused(401, &Value::Null).contains("Sign in to ChatGPT again"));
}
