use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::config::{Config, OAuth, Protocol, Reach, SignIn};
use super::fake::{allowed, Fake};
use super::servers::{Servers, Status, Want};

struct World {
    fake: Fake,
    dir: tempfile::TempDir,
    servers: Arc<Servers>,
}

async fn world() -> World {
    let (fake, dir) = (Fake::start().await, tempfile::tempdir().unwrap());
    fake.world().token = Some("t1".into());
    let servers = Servers::new("MCP server", dir.path().join("tools.json"), dir.path().to_path_buf());
    World { fake, dir, servers }
}

fn asked(url: &str, key: &str) -> String {
    let url = reqwest::Url::parse(url).unwrap();
    let found = url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
    found.unwrap_or_default()
}

impl World {
    fn want(&self, oauth: OAuth) -> Want {
        let reach = Reach::Remote { url: self.fake.url(), headers: Default::default(), oauth: SignIn::With(oauth) };
        let config = Config { reach, timeout: Default::default(), protocol: Protocol::Legacy };
        Want { name: "test".into(), config, dir: PathBuf::from("/"), offline: false, prepare: None }
    }

    async fn ended(&self) -> Status {
        for _ in 0..300 {
            let status = self.servers.status("test");
            if !self.servers.is_signing("test") && !matches!(status, Status::Starting | Status::Off) {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the sign-in never ended");
    }

    /// Sign in as `want` says, and answer the address the user was sent to.
    async fn sign_in(&self, want: &Want) -> String {
        let url = self.servers.sign_in(want.clone()).await.unwrap();
        let page = reqwest::get(allowed(&url, &[("code", "c1")])).await.unwrap();
        let page = page.text().await.unwrap();
        assert!(page.contains("Basalt is signed in to test"), "{page}");
        assert_eq!(self.ended().await, Status::Running);
        url
    }

    /// The sign-in as it is kept, changed by `f` and read anew.
    async fn changed(&mut self, f: impl FnOnce(&mut Value)) {
        self.servers.stop(None).await;
        let file = self.dir.path().join("mcp-logins.json");
        let mut kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        f(kept.as_object_mut().unwrap().values_mut().next().unwrap());
        std::fs::write(&file, kept.to_string()).unwrap();
        self.servers = Servers::new("MCP server", self.dir.path().join("tools.json"), self.dir.path().to_path_buf());
        self.fake.world().got.clear();
    }

    fn tokens(&self) -> Vec<Value> {
        self.fake.got("/token").into_iter().map(|g| g.body).collect()
    }
}

#[tokio::test]
async fn the_user_signs_in_through_the_browser() {
    let w = world().await;
    let want = w.want(OAuth::default());
    assert!(w.servers.start(want.clone(), true).await.is_err());
    assert!(matches!(w.servers.status("test"), Status::SignIn(_)) && !w.servers.is_signed_in("test"));
    assert!(w.fake.got("/register").is_empty(), "it never signs in by itself");

    let url = w.servers.sign_in(want.clone()).await.unwrap();
    assert!(w.servers.is_signing("test"));
    let back = asked(&url, "redirect_uri");
    assert!(
        url.starts_with(&w.fake.world().url) && back.starts_with("http://127.0.0.1:") && back.ends_with("/callback")
    );
    let query = ["response_type", "code_challenge_method", "client_id", "scope"].map(|k| asked(&url, k));
    assert_eq!(query, ["code", "S256", "registered", "read"]);
    assert_eq!(asked(&url, "resource"), w.fake.url());
    let app = &w.fake.got("/register")[0].body;
    assert_eq!((&app["client_name"], &app["token_endpoint_auth_method"]), (&json!("Basalt"), &json!("none")));
    assert_eq!(app["redirect_uris"], json!([back, back.replace("127.0.0.1", "localhost")]));

    // others that come by change nothing
    for other in ["/", "/callback", "/callback?code=c&state=other", "/callback?error=no"] {
        let to = back.replace("/callback", other);
        assert_eq!(reqwest::get(to).await.unwrap().status(), 404, "{other}");
    }
    let page = reqwest::get(allowed(&url, &[("code", "c1")])).await.unwrap();
    assert_eq!(page.status(), 200);
    assert_eq!(w.ended().await, Status::Running);
    let sent = &w.tokens()[0];
    use base64::Engine;
    let proof = <sha2::Sha256 as sha2::Digest>::digest(sent["code_verifier"].as_str().unwrap());
    let proof = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(proof);
    assert_eq!(asked(&url, "code_challenge"), proof);
    assert_eq!(
        (&sent["code"], &sent["redirect_uri"], &sent["client_id"]),
        (&json!("c1"), &json!(back), &json!("registered"))
    );
    assert!(w.servers.is_signed_in("test"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = std::fs::metadata(w.dir.path().join("mcp-logins.json")).unwrap();
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
    }

    w.servers.sign_out("test").await.unwrap();
    assert!(!w.servers.is_signed_in("test") && w.servers.status("test") == Status::Off);
    assert!(w.servers.start(want, true).await.is_err());
}

#[tokio::test]
async fn the_address_can_be_pasted_when_the_browser_is_elsewhere() {
    let w = world().await;
    let url = w.servers.sign_in(w.want(OAuth::default())).await.unwrap();
    let text = allowed(&url, &[("code", "c1")]).to_string().replace("127.0.0.1", "localhost");
    let (back, state) = super::oauth::came_back(&text).unwrap();
    assert!(!w.servers.came_back(back.clone(), "another"));
    assert!(w.servers.came_back(back, &state));
    assert_eq!(w.ended().await, Status::Running);
    let sent = w.tokens()[0]["redirect_uri"].clone();
    assert!(sent.as_str().unwrap().starts_with("http://localhost:"), "the server gave the code for this one");
}

#[tokio::test]
async fn a_sign_in_that_fails_says_why() {
    let refused = (400, json!({"error": "invalid_grant", "error_description": "code <b> is old"}));
    for (extra, answer, why) in [
        (vec![("error", "access_denied"), ("error_description", "")], None, "You did not allow it"),
        (vec![("error", "server_error"), ("error_description", "Try later")], None, "Try later"),
        (vec![("code", "c"), ("iss", "https://evil.test")], None, "another server"),
        (vec![("code", "c")], Some(refused), "code <b> is old"),
        (vec![("code", "c")], Some((200, json!({}))), "gave no token"),
    ] {
        let w = world().await;
        w.fake.world().answers.extend(answer);
        let url = w.servers.sign_in(w.want(OAuth::default())).await.unwrap();
        let page = reqwest::get(allowed(&url, &extra)).await.unwrap();
        assert_eq!(page.status(), 400);
        assert!(!page.text().await.unwrap().contains("<b>"));
        match w.ended().await {
            Status::SignIn(e) => assert!(e.contains(why), "{e}"),
            s => panic!("{why}: {s:?}"),
        }
    }
}

#[tokio::test]
async fn what_a_server_publishes_wrongly_ends_the_sign_in() {
    type Change = fn(&mut Value, &mut Value);
    let cases: [(Change, &str); 6] = [
        (|r, _| r["resource"] = json!("https://other.test/mcp"), "says that it is https://other.test/mcp"),
        (|_, m| m["issuer"] = json!("https://other.test"), "says that it is https://other.test"),
        (|_, m| m["authorization_endpoint"] = json!("javascript:alert(1)"), "not a safe address"),
        (|_, m| m["authorization_endpoint"] = json!("http://other.test/a"), "not a safe address"),
        (|_, m| m["code_challenge_methods_supported"] = json!(["plain"]), "not safe"),
        (|_, m| m["registration_endpoint"] = Value::Null, "\"client_id\""),
    ];
    for (change, why) in cases {
        let w = world().await;
        {
            let world = &mut *w.fake.world();
            change(&mut world.resource, &mut world.metadata);
        }
        let e = w.servers.sign_in(w.want(OAuth::default())).await.unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
        assert!(!w.servers.is_signing("test"));
    }
}

#[tokio::test]
async fn settings_of_the_user_are_used() {
    let w = world().await;
    w.fake.world().resource = Value::Null;
    let url = w.fake.world().url.clone();
    w.fake.world().metadata["scopes_supported"] = json!(["offline_access"]);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let want = w.want(OAuth {
        client_id: Some("mine".into()),
        client_secret: Some("s".into()),
        scope: Some("a b".into()),
        redirect_uri: Some(format!("http://127.0.0.1:{port}/my/end")),
        auth_server_metadata_url: Some(format!("{url}/configured")),
        ..OAuth::default()
    });
    let sent = w.sign_in(&want).await;
    assert_eq!((asked(&sent, "client_id"), asked(&sent, "scope")), ("mine".into(), "a b offline_access".into()));
    assert_eq!(
        (asked(&sent, "redirect_uri"), asked(&sent, "resource")),
        (format!("http://127.0.0.1:{port}/my/end"), w.fake.url())
    );
    assert_eq!(w.fake.got("/token")[0].header("authorization"), "Basic bWluZTpz");
    assert!(w.fake.got("/register").is_empty() && w.tokens()[0].get("client_secret").is_none());
}

#[tokio::test]
async fn an_older_server_has_its_sign_in_at_usual_places() {
    let w = world().await;
    (w.fake.world().resource, w.fake.world().metadata) = (Value::Null, Value::Null);
    let url = w.sign_in(&w.want(OAuth::default())).await;
    assert!(url.contains("/authorize?") && w.fake.got("/register").len() == 1);
}

#[tokio::test]
async fn the_app_is_registered_once_and_its_port_kept() {
    let mut w = world().await;
    let want = w.want(OAuth::default());
    let first = w.sign_in(&want).await;
    w.changed(|_| {}).await;
    let again = w.sign_in(&want).await;
    assert_eq!(asked(&first, "redirect_uri"), asked(&again, "redirect_uri"));
    assert!(w.fake.got("/register").is_empty());
    let port = reqwest::Url::parse(&asked(&first, "redirect_uri")).unwrap().port().unwrap();
    let _taken = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    w.sign_in(&want).await;
    assert_eq!(w.fake.got("/register").len(), 1, "with another port it is another app");
}

#[tokio::test]
async fn a_token_that_ends_is_renewed() {
    let mut w = world().await;
    let want = w.want(OAuth::default());
    w.sign_in(&want).await;

    // soon: before it is sent
    w.changed(|k| k["expires"] = json!(1)).await;
    w.fake.world().token = Some("t2".into());
    w.servers.start(want.clone(), true).await.unwrap();
    let sent = w.tokens();
    assert_eq!((sent.len(), &sent[0]["refresh_token"], &sent[0]["scope"]), (1, &json!("r2"), &json!("read")));
    assert_eq!(sent[0]["resource"], json!(w.fake.url()));
    assert_eq!(w.fake.got("initialize")[0].header("authorization"), "Bearer t2");

    // when the server refuses it: once for all that wait
    w.fake.world().token = Some("t3".into());
    w.fake.world().got.clear();
    let say = || w.servers.start(want.clone(), true);
    w.servers.stop(None).await;
    say().await.unwrap();
    assert_eq!((w.tokens().len(), w.fake.got("initialize").len()), (1, 2));

    // one that is refused early is not sent again while the token holds
    w.changed(|k| k["expires"] = json!(1)).await;
    w.fake.world().answers.push_back((400, json!({"error": "invalid_grant"})));
    w.servers.start(want.clone(), true).await.unwrap();
    assert_eq!(w.tokens().len(), 1);
}

#[tokio::test]
async fn only_a_refused_renewal_ends_the_sign_in() {
    let error = |code: &str| (400, json!({"error": code}));
    // the answers, whether the sign-in is lost, and whether the app is registered anew
    for (answers, lost, anew) in [
        (vec![error("invalid_grant")], true, false),
        (vec![(401, json!({"code": "invalid_grant"}))], true, false),
        (vec![error("invalid_client")], true, true),
        (vec![(503, json!({}))], false, false),
        (vec![(429, json!({"error": "invalid_grant"}))], false, false),
        (vec![error("invalid_scope")], false, false),
    ] {
        let (mut w, scoped) = (world().await, answers == [error("invalid_scope")]);
        let want = w.want(OAuth::default());
        w.sign_in(&want).await;
        w.changed(|_| {}).await;
        w.fake.world().token = Some("t2".into());
        w.fake.world().answers.extend(answers.clone());
        let started = w.servers.start(want.clone(), true).await;
        assert_eq!(started.is_ok(), scoped, "{answers:?}: {started:?}");
        assert_eq!(matches!(w.servers.status("test"), Status::SignIn(_)), lost, "{answers:?}");
        assert_eq!(w.servers.is_signed_in("test"), !lost);
        if scoped {
            assert!(w.tokens()[1].get("scope").is_none());
        }
        if lost {
            w.sign_in(&want).await;
            assert_eq!(w.fake.got("/register").len(), usize::from(anew));
        }
    }
}

#[tokio::test]
async fn a_token_goes_only_to_the_server_that_gave_it() {
    let mut w = world().await;
    let want = w.want(OAuth::default());
    w.sign_in(&want).await;
    w.changed(|k| k["issuer"] = json!("https://before.test")).await;
    w.fake.world().token = Some("t2".into());
    assert!(w.servers.start(want.clone(), true).await.is_err());
    assert!(w.tokens().is_empty() && !w.servers.is_signed_in("test"));

    // nor to another address with the same name
    let other = Fake::start().await;
    let mut moved = want;
    moved.config.reach = Reach::Remote { url: other.url(), headers: Default::default(), oauth: SignIn::default() };
    w.servers.start(moved, true).await.unwrap();
    assert!(other.got("POST").iter().all(|g| g.header("authorization").is_empty()));
}
