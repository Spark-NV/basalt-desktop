use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::client::Asker;
use super::config::{Config, Protocol, Reach, SignIn};
use super::fake::Fake;
use super::servers::{Servers, Status, Want};

struct Nobody;
impl Asker for Nobody {
    fn ask<'a>(&'a self, _: &'a str, _: &'a Value) -> futures_util::future::BoxFuture<'a, Value> {
        Box::pin(async { json!({"action": "cancel"}) })
    }
}

fn servers() -> (tempfile::TempDir, Arc<Servers>) {
    let dir = tempfile::tempdir().unwrap();
    let servers = Servers::new("MCP server", dir.path().join("tools.json"), dir.path().to_path_buf());
    (dir, servers)
}

fn want(url: &str, headers: &[(&str, &str)]) -> Want {
    let headers: BTreeMap<_, _> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let reach = Reach::Remote { url: url.into(), headers, oauth: SignIn::default() };
    let config = Config { reach, timeout: Default::default(), protocol: Protocol::Auto };
    Want { name: "test".into(), config, dir: PathBuf::from("/"), offline: false, prepare: None }
}

async fn call(servers: &Arc<Servers>, want: &Want, tool: &str, args: Value) -> Result<String, String> {
    let v = servers.call(want.clone(), tool, &args, Arc::new(Nobody)).await?;
    Ok(v["content"][0]["text"].as_str().unwrap_or("").to_owned())
}

#[tokio::test]
async fn servers_of_both_ages_connect_and_answer() {
    for (modern, streams) in [(false, false), (false, true), (true, false), (true, true)] {
        let (fake, (_dir, servers)) = (Fake::start().await, servers());
        (fake.world().modern, fake.world().streams) = (modern, streams);
        let want = want(&fake.url(), &[("X-Key", "abc")]);
        let args = json!({"region": "eu"});
        assert_eq!(call(&servers, &want, "echo", args.clone()).await, Ok(args.to_string()));
        assert_eq!(servers.status("test"), Status::Running);
        let order: Vec<_> =
            fake.got("/mcp").iter().map(|g| g.body["method"].as_str().unwrap_or("").to_owned()).collect();
        let at = |m: &str| order.iter().position(|x| x == m);
        assert!(modern || at("notifications/initialized") < at("tools/list"), "{order:?}");
        let sent = &fake.got("tools/call")[0];
        assert_eq!((sent.header("x-key"), sent.header("authorization")), ("abc", ""));
        assert!(sent.header("accept").contains("application/json") && sent.header("accept").contains("event-stream"));
        let listing = servers.listing("test", &want.dir, &want.config).unwrap();
        let tools: Vec<_> = listing.tools.iter().map(|t| t.name.as_str()).collect();
        if modern {
            let about = ["mcp-protocol-version", "mcp-method", "mcp-name", "mcp-param-region", "mcp-session-id"];
            assert_eq!(about.map(|h| sent.header(h)), ["2026-07-28", "tools/call", "echo", "eu", ""]);
            assert_eq!(tools, ["echo", "hang"], "one whose marks are wrong cannot be called");
        } else {
            assert_eq!((sent.header("mcp-session-id"), sent.header("mcp-protocol-version")), ("one", "2025-06-18"));
            assert_eq!(tools, ["echo", "hang", "bad"]);
        }
        servers.stop(None).await;
        let ends = fake.got("DELETE");
        assert_eq!(
            ends.iter().map(|g| g.header("mcp-session-id")).collect::<Vec<_>>(),
            if modern { vec![] } else { vec!["one"] }
        );
    }
}

#[tokio::test]
async fn a_server_that_is_busy_is_asked_again_but_never_to_call_a_tool() {
    let (fake, (_dir, servers)) = (Fake::start().await, servers());
    // twice the question about the newest revision, with a start between them
    fake.world().fails.extend([503, 503, 429]);
    let want = want(&fake.url(), &[]);
    servers.start(want.clone(), true).await.unwrap();
    assert_eq!((fake.got("server/discover").len(), fake.got("initialize").len()), (2, 2));
    fake.world().fails.push_back(503);
    let e = call(&servers, &want, "echo", json!({})).await.unwrap_err();
    assert!(e.contains("HTTP 503 Service Unavailable: busy"), "{e}");
    assert_eq!(fake.got("tools/call").len(), 1);
    assert!(call(&servers, &want, "echo", json!({})).await.is_ok(), "the connection is still there");
    assert_eq!(fake.got("initialize").len(), 2);
}

#[tokio::test]
async fn a_forgotten_session_is_opened_again_and_the_call_done_once() {
    let (fake, (_dir, servers)) = (Fake::start().await, servers());
    let want = want(&fake.url(), &[]);
    servers.start(want.clone(), true).await.unwrap();
    fake.world().session = "two".into();
    assert_eq!(call(&servers, &want, "echo", json!({"a": 1})).await, Ok(r#"{"a":1}"#.into()));
    let sessions: Vec<_> = fake.got("tools/call").iter().map(|g| g.header("mcp-session-id").to_owned()).collect();
    assert_eq!(sessions, ["one", "two"]);
}

#[tokio::test]
async fn an_answer_that_was_cut_off_is_picked_up_later() {
    let (fake, (_dir, servers)) = (Fake::start().await, servers());
    let want = want(&fake.url(), &[]);
    assert_eq!(call(&servers, &want, "cut", json!({})).await, Ok("late".into()));
    assert_eq!(fake.got("tools/call").len(), 1);
}

#[tokio::test]
async fn failures_of_one_call_say_why_and_keep_the_connection() {
    let (fake, (_dir, servers)) = (Fake::start().await, servers());
    let mut want = want(&fake.url(), &[]);
    want.config.timeout.execution = Some(1000);
    for (tool, why) in [("scope", "more rights"), ("huge", "too large"), ("hang", "timed out")] {
        let e = call(&servers, &want, tool, json!({})).await.unwrap_err();
        assert!(e.contains(why), "{tool}: {e}");
    }
    assert_eq!((servers.status("test"), fake.got("initialize").len()), (Status::Running, 1));
}

#[tokio::test]
async fn a_server_that_is_not_there_says_so() {
    let (_dir, servers) = servers();
    let e = servers.start(want("http://127.0.0.1:9/mcp", &[]), true).await.unwrap_err();
    assert!(e.starts_with("127.0.0.1 cannot be reached"), "{e}");
    let mut away = want("https://mcp.example.com/mcp", &[]);
    away.offline = true;
    let begun = Instant::now();
    let e = servers.start(away.clone(), true).await.unwrap_err();
    assert!(e.contains("which is blocked") && begun.elapsed() < Duration::from_millis(200), "{e}");
    assert!(servers.sign_in(away).await.unwrap_err().contains("internet is blocked"));
    let fake = Fake::start().await;
    let mut here = want(&fake.url(), &[]);
    here.offline = true;
    servers.start(here, true).await.unwrap();
}

#[tokio::test]
async fn a_key_the_user_gave_is_used_in_place_of_a_sign_in() {
    let (fake, (_dir, servers)) = (Fake::start().await, servers());
    fake.world().token = Some("key".into());
    servers.start(want(&fake.url(), &[("Authorization", "Bearer key")]), true).await.unwrap();
    let e = servers.start(want(&fake.url(), &[("Authorization", "Bearer old")]), true).await.unwrap_err();
    assert!(e.contains("HTTP 401"), "{e}");
    assert!(matches!(servers.status("test"), Status::Failed(_)));
}
