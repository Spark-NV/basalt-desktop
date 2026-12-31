//! MCP servers in a chat: what a model is offered, what the user is asked, and what a call answers.
use std::sync::Arc;

use basalt_addons::mcp::config::pasted;
use serde_json::{json, Value};

use crate::addons::equip;
use crate::agents::{self, Agent, Kind};
use crate::loop_tests::{call_reply, rig, text_reply, Rig};
use crate::runloop::{run, Decision, Mode, Outcome};
use crate::settings::Settings;

const SERVER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../addons/src/mcp/test_server.py");

/// The test server, on and started for the project of the rig.
pub async fn server(r: &Rig, how: &str) {
    r.app.addons.add_servers(pasted(&format!("python3 '{SERVER}' {how}")).unwrap()).unwrap();
    r.app.addons.switch_server("test_server", true).await.unwrap();
    work(r, false);
    until(r, |r| work(r, false).tools.iter().any(|t| t["function"]["name"] == "test_server_echo")).await;
}
pub async fn until(r: &Rig, f: impl Fn(&Rig) -> bool) {
    for _ in 0..300 {
        if f(r) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("it never came");
}
pub fn work(r: &Rig, pictures: bool) -> Agent {
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    equip(&r.app, Some(agents::work(&f, "box", pictures, &Settings::default())), Some(&f.path), pictures).unwrap()
}
pub fn says(r: &Rig, calls: &[(&str, &str, &str)]) {
    r.script.lock().unwrap().0 = vec![text_reply("done"), call_reply(calls)];
}
/// Run the reply, deciding each card the user gets; answers the cards.
pub async fn answered(r: &Rig, agent: &Agent, decide: impl Fn(&Value) -> Decision) -> Vec<Value> {
    let (ctx, turns, agent) = (r.ctx.clone(), r.turns.clone(), agent.clone());
    let reply = tokio::spawn(async move { run(&ctx, &turns, Some(&agent), true).await });
    let mut cards: Vec<Value> = vec![];
    while !reply.is_finished() {
        let waits = |t: &&Value| t["pending"].is_object() && t["decided"].is_null();
        let card = r.turns.read(|ts| ts.iter().find(waits).map(|t| t["pending"].clone()));
        if let Some(card) = card.filter(|c| cards.last() != Some(c)) {
            let id = card["id"].as_str().unwrap().to_owned();
            if r.ctx.decide(&id, decide(&card)) {
                cards.push(card);
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(reply.await.unwrap(), Outcome::Done);
    cards
}
pub fn yes() -> Decision {
    Decision { yes: true, ..Decision::no() }
}
pub fn result(r: &Rig, n: usize) -> Value {
    r.turns.read(|ts| ts.iter().filter(|t| t["role"] == "tool").nth(n).unwrap().clone())
}

#[tokio::test]
async fn a_call_asks_first_and_not_again_once_it_is_always_allowed() {
    let r = rig(vec![]).await;
    server(&r, "legacy").await;
    let agent = work(&r, false);
    assert!(agent.prompt.contains("  <server name=\"test_server\">\n    Be kind.\n  </server>"));
    let (a, b) = (("a", "test_server_echo", r#"{"n":1}"#), ("b", "test_server_echo", r#"{"n":2}"#));
    says(&r, &[a, b]);
    let cards = answered(&r, &agent, |_| Decision { always: true, ..yes() }).await;
    assert_eq!(cards.len(), 1);
    assert_eq!(
        (&cards[0]["kind"], &cards[0]["tool"], &cards[0]["args"]),
        (&json!("mcp"), &json!("echo"), &json!({"n": 1}))
    );
    assert_eq!((&result(&r, 0)["content"], &result(&r, 1)["content"]), (&json!("{\"n\": 1}"), &json!("{\"n\": 2}")));
    assert_eq!(result(&r, 0)["mcp"], json!({"server": "test_server", "tool": "echo"}));
    // plan mode asks for what is not known to change nothing
    r.ctx.set_mode(Mode::Plan);
    says(&r, &[a]);
    let cards = answered(&r, &agent, |_| Decision { reason: "not now".into(), ..Decision::no() }).await;
    assert_eq!((cards.len(), &cards[0]["always"]), (1, &json!(false)));
    assert_eq!(result(&r, 2)["content"], "The user denied this call: not now");
    r.ctx.set_mode(Mode::Auto);
    says(&r, &[("d", "test_server_where", "{}")]);
    assert!(answered(&r, &agent, |_| Decision::no()).await.is_empty());
    let dir = std::fs::canonicalize(r.dir.path()).unwrap();
    assert!(result(&r, 3)["content"].as_str().unwrap().starts_with(dir.to_str().unwrap()), "it runs in the project");
    r.app.shutdown().await;
}

#[tokio::test]
async fn a_plain_chat_has_the_tools_too_and_asks() {
    let r = rig(vec![]).await;
    server(&r, "legacy").await;
    let agent = equip(&r.app, None, None, false).unwrap();
    let names: Vec<_> = agent.tools.iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    assert_eq!(
        (names[..3].to_vec(), &agent.kind),
        (vec!["read", "list_mcp_resources", "read_mcp_resource"], &Kind::Talk)
    );
    r.ctx.set_mode(Mode::Auto);
    let read = r#"{"server":"test_server","uri":"docs://a"}"#;
    says(
        &r,
        &[
            ("a", "test_server_echo", "{}"),
            ("b", "list_mcp_resources", "{}"),
            ("c", "read_mcp_resource", read),
            ("d", "run", r#"{"command":"ls"}"#),
            ("e", "read_mcp_resource", r#"{"server":"no","uri":"x"}"#),
        ],
    );
    assert_eq!(answered(&r, &agent, |_| yes()).await.len(), 1);
    let said = |n| result(&r, n)["content"].as_str().unwrap().to_owned();
    assert_eq!((said(0), said(2)), ("{}".into(), "[Resource docs://a]\nwords".into()));
    assert_eq!(
        serde_json::from_str::<Value>(&said(1)).unwrap(),
        json!({"server": "test_server", "uri": "docs://a", "name": "A"})
    );
    assert_eq!(
        (said(3), said(4)),
        ("Error: this chat has no tool run".into(), "Error: MCP server \"no\" is not on".into())
    );
}

#[tokio::test]
async fn a_question_of_a_server_reaches_the_user_and_the_call_goes_on() {
    for how in ["legacy", "modern"] {
        let r = rig(vec![]).await;
        server(&r, how).await;
        says(
            &r,
            &[("a", "test_server_ask", "{}"), ("b", "test_server_ask_link", "{}"), ("c", "test_server_ask", "{}")],
        );
        let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let cards = answered(&r, &work(&r, false), |card| match card["kind"].as_str() {
            // the first answer is empty, which does not do; the last question is refused
            Some("question") if card["problem"].is_string() => Decision { reason: " Oslo ".into(), ..yes() },
            Some("question") if first.swap(false, std::sync::atomic::Ordering::SeqCst) => yes(),
            Some("question") => Decision::no(),
            _ => yes(),
        })
        .await;
        let kinds: Vec<_> = cards.iter().map(|c| c["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["mcp", "question", "question", "mcp", "visit", "mcp", "question"], "{how}");
        assert_eq!((&cards[1]["message"], &cards[1]["field"]), (&json!("Which city?"), &json!("city")));
        assert_eq!(cards[4]["url"], "https://example.test/in");
        let got = |n| serde_json::from_str::<Value>(result(&r, n)["content"].as_str().unwrap()).unwrap();
        assert_eq!(got(0), json!({"action": "accept", "content": {"city": "Oslo"}}));
        assert_eq!((got(1), got(2)), (json!({"action": "accept"}), json!({"action": "decline"})));
        assert_eq!((&result(&r, 0)["pending"]["kind"], &result(&r, 0)["decided"]), (&json!("mcp"), &json!("approved")));
    }
}

#[tokio::test]
async fn no_card_is_left_when_the_reply_is_stopped() {
    for stops_at in ["mcp", "question"] {
        let r = rig(vec![]).await;
        server(&r, "legacy").await;
        says(&r, &[("a", "test_server_ask", "{}")]);
        let (ctx, turns, agent) = (r.ctx.clone(), r.turns.clone(), work(&r, false));
        let reply = tokio::spawn(async move { run(&ctx, &turns, Some(&agent), true).await });
        let waits = |r: &Rig, kind: &str| {
            r.turns.read(|ts| ts.iter().any(|t| t["pending"]["kind"] == kind && t["decided"].is_null()))
        };
        until(&r, |r| waits(r, "mcp")).await;
        if stops_at == "question" {
            let id = result(&r, 0)["pending"]["id"].as_str().unwrap().to_owned();
            assert!(r.ctx.decide(&id, yes()));
            until(&r, |r| waits(r, "question")).await;
        }
        r.ctx.stop();
        reply.await.unwrap();
        // the call was approved before its question came
        let decided = if stops_at == "mcp" { "denied" } else { "approved" };
        assert_eq!(result(&r, 0)["decided"], decided, "{stops_at}");
    }
}

#[test]
fn answers_become_the_values_a_server_asked_for() {
    let v = |field: Value, said: &str| crate::mcp::value(&field, said, false);
    let choice = json!({"type": "string", "enum": ["a", "b"], "enumNames": ["First", "Second"]});
    let colours = json!([{"const": "r", "title": "Red"}, {"const": "g", "title": "Green"}]);
    let titled = json!({"type": "array", "items": {"anyOf": colours}});
    for (field, said, is) in [
        (json!({"type": "integer", "minimum": 1}), "3", json!(3)),
        (json!({"type": "number"}), "2.5", json!(2.5)),
        (json!({"type": "boolean"}), "yes", json!(true)),
        (choice.clone(), "Second", json!("b")),
        (choice.clone(), "a", json!("a")),
        (titled.clone(), "red, Green", json!(["r", "g"])),
        (json!({"type": "string"}), "hi", json!("hi")),
    ] {
        assert_eq!(v(field.clone(), said), Ok(Some(is)), "{field}");
    }
    for (field, said) in [
        (json!({"type": "integer"}), "2.5"),
        (json!({"type": "integer", "minimum": 1}), "0"),
        (json!({"type": "number", "maximum": 9}), "10"),
        (choice, "c"),
        (titled, "red, blue"),
        (json!({"type": "string", "minLength": 3}), "hi"),
    ] {
        assert!(v(field.clone(), said).is_err(), "{field}");
    }
    assert_eq!(v(json!({"type": "integer"}), ""), Ok(None));
}

#[tokio::test]
async fn long_answers_pictures_and_files_are_kept() {
    use basalt_addons::mcp::tools::Part;
    let r = rig(vec![]).await;
    r.turns.push(json!({"role": "tool", "content": ""}));
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let picture = Part::Picture { mime: "image/png".into(), data: png.into() };
    let file = Part::File { label: "docs://z".into(), mime: "application/zip".into(), bytes: b"PK".to_vec() };
    let shown = crate::mcp::shown_for_test(&r.ctx, &r.turns, 1, vec![picture.clone(), picture, file], 1 << 20);
    let lines: Vec<_> = shown.lines().collect();
    assert_eq!(lines[0], "[Picture attached (1\u{d7}1)]");
    assert!(lines[1].contains("(image/png, 70 bytes)"), "{}", lines[1]);
    assert!(result(&r, 0)["image"].as_str().unwrap().starts_with("data:image/png;base64,"));
    // a chat that is not saved keeps no files, and says so
    assert!(lines[2].contains("application/zip") && lines[2].contains("could not be saved"), "{}", lines[2]);
}

#[tokio::test]
async fn the_page_adds_switches_and_removes_servers() {
    let r = rig(vec![]).await;
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    std::fs::write(
        f.path.join(".mcp.json"),
        r#"{"mcpServers": {"site": {"command": "site", "env": {"KEY": "s3cret"}}}}"#,
    )
    .unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/a/v1/mcp", l.local_addr().unwrap());
    let app = r.app.clone();
    tokio::spawn(async move { axum::serve(l, crate::api::router(app)).await.unwrap() });
    let client = basalt_common::fetch::client();
    let call = async |path: &str, body: Value| -> Value {
        let request = client.post(format!("{base}{path}")).json(&body);
        request.bearer_auth("tok").send().await.unwrap().json().await.unwrap()
    };
    let v = call("", json!({"text": format!("python3 '{SERVER}' legacy")})).await;
    let s = &v["servers"][0];
    assert_eq!(
        (&s["name"], &s["on"], &s["state"], &s["tools"]),
        (&json!("test_server"), &json!(false), &json!("off"), &json!([]))
    );
    assert!(s["runs"].as_str().unwrap().starts_with("python3 /"));
    let site = v["offered"].as_array().unwrap().iter().find(|o| o["name"] == "site").unwrap().clone();
    assert!(site["given"] == json!(["KEY"]) && !v.to_string().contains("s3cret"), "only the names of settings");
    let mut v = call("/switch", json!({"name": "test_server", "on": true})).await;
    while v["servers"][0]["state"] != "running" {
        v = client.get(&base).bearer_auth("tok").send().await.unwrap().json().await.unwrap();
    }
    assert_eq!(
        (v["servers"][0]["tools"].as_array().unwrap().len(), v["servers"][0]["size"].as_u64() > Some(500)),
        (7, true)
    );
    let v = call("/allow", json!({"name": "test_server", "tool": "echo", "on": true})).await;
    assert_eq!(v["servers"][0]["tools"][0]["allowed"], true);
    let v = call("/take", json!({"name": "site", "from": site["from"]})).await;
    assert_eq!((&v["servers"][1]["name"], &v["servers"][1]["on"]), (&json!("site"), &json!(false)));
    let v = call("/switch", json!({"name": "site", "on": true})).await;
    assert_eq!(v["servers"][1]["state"], "failed");
    assert!(v["servers"][1]["error"].as_str().unwrap().contains("not installed"));
    let v = call("/remove", json!({"name": "test_server"})).await;
    assert_eq!((v["servers"].as_array().unwrap().len(), &v["servers"][0]["name"]), (1, &json!("site")));
    assert!(call("", json!({"text": "{}"})).await["error"].is_string());
}

/// A server on the web that wants a token, and gives one to whoever asks.
async fn on_the_web() -> String {
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::Json;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let about = json!({"issuer": url, "authorization_endpoint": format!("{url}/in"),
        "token_endpoint": format!("{url}/token"), "registration_endpoint": format!("{url}/register")});
    let mcp = |h: HeaderMap, Json(b): Json<Value>| async move {
        if h.get("authorization").is_none_or(|a| a != "Bearer t") {
            return axum::http::StatusCode::UNAUTHORIZED.into_response();
        }
        let v = match b["method"].as_str().unwrap() {
            "server/discover" => json!({"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}}),
            _ => json!({"tools": [{"name": "find", "inputSchema": {"type": "object"}}]}),
        };
        Json(json!({"jsonrpc": "2.0", "id": b["id"], "result": v})).into_response()
    };
    let app = axum::Router::new()
        .route("/mcp", post(mcp))
        .route("/.well-known/oauth-authorization-server", get(move || async { Json(about) }))
        .route("/register", post(|| async { Json(json!({"client_id": "c"})) }))
        .route("/token", post(|| async { Json(json!({"access_token": "t"})) }));
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("{url}/mcp")
}

#[tokio::test]
async fn the_page_signs_in_to_a_server_and_out_again() {
    let r = rig(vec![]).await;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/a/v1/mcp", l.local_addr().unwrap());
    let app = r.app.clone();
    tokio::spawn(async move { axum::serve(l, crate::api::router(app)).await.unwrap() });
    let client = basalt_common::fetch::client();
    let call = async |path: &str, body: Value| -> Value {
        let request = client.post(format!("{base}{path}")).json(&body).bearer_auth("tok");
        request.send().await.unwrap().json().await.unwrap()
    };
    let of = json!({"name": "server"});
    let v = call("", json!({"text": on_the_web().await})).await;
    let one = &v["servers"][0];
    assert_eq!((&one["name"], &one["remote"], &one["on"]), (&of["name"], &json!(true), &json!(false)));
    assert!(call("/sign-in", of.clone()).await["error"].as_str().unwrap().contains("is not on"));
    let v = call("/switch", json!({"name": "server", "on": true})).await;
    assert_eq!((&v["servers"][0]["state"], &v["servers"][0]["signed_in"]), (&json!("sign_in"), &json!(false)));
    let v = call("/sign-in", of.clone()).await;
    assert_eq!(v["servers"][0]["state"], "signing");
    let visit = reqwest::Url::parse(v["visit"].as_str().unwrap()).unwrap();
    let get = |k: &str| visit.query_pairs().find(|(q, _)| q == k).unwrap().1.into_owned();
    let back = format!("{}?code=x&state=", get("redirect_uri"));
    let e = call("", json!({"text": format!("{back}other")})).await;
    assert!(e["error"].as_str().unwrap().contains("a sign-in that is over"));
    let v = call("", json!({"text": format!("{back}{}", get("state"))})).await;
    assert_eq!(v["servers"].as_array().unwrap().len(), 1, "the address is no new server");
    let running = r.app.addons.running.clone();
    until(&r, |_| running.status("server") == basalt_addons::mcp::servers::Status::Running).await;
    let v = call("/start", of.clone()).await;
    assert_eq!((&v["servers"][0]["signed_in"], &v["servers"][0]["tools"][0]["name"]), (&json!(true), &json!("find")));
    assert!(!v.to_string().contains("Bearer"));
    let v = call("/sign-out", of).await;
    assert_eq!((&v["servers"][0]["state"], &v["servers"][0]["signed_in"]), (&json!("sign_in"), &json!(false)));
}
