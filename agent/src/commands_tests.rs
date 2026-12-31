//! Skills and prompts of an MCP server in a chat: what a model loads and reads of them, and what `/name` sends.
use serde_json::{json, Value};

use crate::loop_tests::rig;
use crate::mcp_tests::{answered, result, says, server, work, yes};

#[tokio::test]
async fn a_model_loads_a_skill_of_a_server_and_reads_its_files() {
    let r = rig(vec![]).await;
    server(&r, "skilled").await;
    let agent = work(&r, false);
    assert!(agent.prompt.contains("<id>test_server:deploy</id>") && agent.prompt.contains(crate::served::READS));
    let run = r#"{"path":"skill://test_server:deploy/scripts/run.sh","from":2}"#;
    says(
        &r,
        &[
            ("a", "skill", r#"{"id":"test_server:deploy"}"#),
            ("b", "read", run),
            ("c", "list", r#"{"path":"skill://test_server:deploy"}"#),
            ("d", "skill", r#"{"id":"test_server:skill://hidden/SKILL.md"}"#),
            ("e", "skill", r#"{"id":"test_server:none"}"#),
            ("f", "read", r#"{"path":"skill://test_server:deploy/other"}"#),
            ("g", "read_mcp_resource", r#"{"server":"test_server","uri":"skill://test_server:deploy/scripts/run.sh"}"#),
        ],
    );
    let cards = answered(&r, &agent, |_| yes()).await;
    assert!(cards.is_empty(), "loading asks nothing: {cards:?}");
    let said = |n: usize| result(&r, n)["content"].as_str().unwrap().to_owned();
    assert!(said(0).contains("# Deploy") && said(0).contains("<file>skill://test_server:deploy/scripts/run.sh</file>"));
    assert_eq!(result(&r, 0)["skill"], "test_server:deploy");
    assert!(said(1).ends_with("lines 2-2 of 2\n2\techo two"), "{}", said(1));
    assert_eq!(said(2), "skill://test_server:deploy/SKILL.md\nskill://test_server:deploy/scripts/run.sh");
    assert!(said(3).contains("Psst."), "{}", said(3));
    assert_eq!(said(4), "Error: Unable to load skill test_server:none");
    assert!(said(5).contains("has no file other"), "{}", said(5));
    assert!(said(6).contains("Read it with the read tool"), "{}", said(6));
}

#[tokio::test]
async fn a_slash_starts_a_prompt_or_a_skill_of_a_server() {
    let r = rig(vec![]).await;
    server(&r, "skilled").await;
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/a/v1", l.local_addr().unwrap());
    let app = r.app.clone();
    tokio::spawn(async move { axum::serve(l, crate::api::router(app)).await.unwrap() });
    let client = basalt_common::fetch::client();
    let call = async |path: &str, body: Option<Value>| -> Value {
        let url = format!("{base}{path}");
        let request = body.map_or_else(|| client.get(&url), |b| client.post(&url).json(&b));
        request.bearer_auth("tok").send().await.unwrap().json().await.unwrap()
    };
    let named = call(&format!("/addons/names?folder={}", f.id), None).await;
    assert_eq!(
        named["skills"],
        json!([{"id": "test_server:deploy", "description": "Puts it online"},
            {"id": "test_server:review", "description": "<path> [focus]  Looks it over"}])
    );
    let chat = call("/chats", Some(json!({"folder": {"path": f.path}}))).await;
    let id = chat["id"].as_str().unwrap_or_else(|| panic!("{chat}")).to_owned();
    // without a model the message waits
    let send = async |text: &str| call(&format!("/chats/{id}/send"), Some(json!({"text": text}))).await;
    let s = r.app.session(&id).unwrap();
    let last = || s.turns.queued(|q| q.turns().last().cloned());
    let v = send("/test_server:review").await;
    assert!(v["error"].as_str().unwrap_or("").contains("needs path. Usage: /test_server:review <path>"), "{v}");
    assert!(last().is_none(), "it stays with the user");
    send("/test_server:review 'my file.rs' tests").await;
    let sent = crate::sent::user_content(&last().unwrap(), true);
    assert_eq!(sent, r#"Review {"focus": "tests", "path": "my file.rs"}"#);
    assert_eq!(last().unwrap()["content"], "/test_server:review 'my file.rs' tests");
    send("/test_server:deploy now").await;
    let sent = crate::sent::user_content(&last().unwrap(), true);
    assert!(sent.as_str().unwrap().contains("# Deploy"), "{sent}");
    assert!(sent.as_str().unwrap().ends_with("</skill_content>\n\n/test_server:deploy now"), "{sent}");
    send("/home/me/file: what is it").await;
    assert!(last().unwrap()["skill"].is_null());
}
