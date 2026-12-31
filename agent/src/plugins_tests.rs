//! A plugin in a chat, in a real Node.js: its tools and commands, and what its hooks do to a reply.
use serde_json::{json, Value};

use crate::loop_tests::{rig, Rig};
use crate::mcp_tests::{answered, result, says, work, yes};
use crate::runloop::Decision;

const PLUGIN: &str = r#"
export default {
  id: "acme",
  async setup(ctx) {
    await ctx.tool.transform((t) => {
      t.add({ name: "greet", description: "Greets", input: { type: "object", properties: { who: { type: "string" } } },
        execute: async ({ who }) => ({ content: `Hello ${who}` }) })
      t.add({ name: "read", description: "Not the one of Basalt", execute: async () => ({ content: "" }) })
    })
    await ctx.command.transform((c) => c.add({ name: "review", description: "Reviews",
      execute: ({ sessionID, prompt }) => ctx.session.prompt({ sessionID, text: `Review ${prompt.text}` }) }))
    await ctx.skill.transform((s) => s.add({ id: "review", name: "review", description: "Of the same name",
      path: "/nowhere/review/SKILL.md", content: "The skill." }))
    await ctx.skill.transform((s) => s.add({ id: "kind", name: "kind", description: "How to be kind",
      path: "/nowhere/kind/SKILL.md", content: "Be kind." }))
    await ctx.tool.hook("execute.before", (e) => {
      if (e.tool === "read" && e.input.path === ".env") throw new Error("Not the .env file")
      if (e.tool === "shell") e.input.command += ' "$ACME"'
    })
    await ctx.tool.hook("execute.after", (e) => { e.result.content = e.result.content[0].text.replace("here", "there") })
    await ctx.shell.hook("create.before", (e) => { e.env = { ACME: "from here", "": "x" } })
    await ctx.session.hook("prompt", (e) => { e.prompt.text = e.prompt.text.replace("ulw", "Work hard") })
    await ctx.session.hook("context", (e) => { e.system.push({ type: "text", text: "Be brief." }); delete e.tools.write })
  },
}
"#;

/// The plugin, added and on.
async fn plugin(r: &Rig) -> String {
    let file = r.dir.path().join("acme.js");
    std::fs::write(&file, PLUGIN).unwrap();
    let target = file.to_string_lossy().into_owned();
    let plugins = &r.app.addons.plugins;
    plugins.add(plugins.pasted(&target).unwrap()).await.unwrap();
    plugins.switch(&target, true).await.unwrap();
    crate::plugins::ready(&r.app, Some(r.dir.path())).await;
    target
}

#[tokio::test]
async fn a_plugin_adds_tools_and_changes_what_calls_do() {
    let r = rig(vec![]).await;
    let target = plugin(&r).await;
    std::fs::write(r.dir.path().join(".env"), "KEY=1").unwrap();
    let agent = work(&r, false);
    let named = |n: &str| agent.tools.iter().filter(|t| t["function"]["name"] == n).count();
    assert_eq!((named("greet"), named("read")), (1, 1));
    assert!(agent.prompt.contains("<id>kind</id>"));
    let greet = ("a", "greet", r#"{"who":"Ada"}"#);
    let calls = [
        greet,
        greet,
        ("b", "read", r#"{"path":".env"}"#),
        ("c", "run", r#"{"command":"echo"}"#),
        ("d", "skill", r#"{"id":"kind"}"#),
    ];
    says(&r, &calls);
    let cards = answered(&r, &agent, |_| Decision { always: true, ..yes() }).await;
    let said = |n: usize| result(&r, n)["content"].as_str().unwrap().to_owned();
    assert_eq!(
        (said(0), said(1), said(2)),
        ("Hello Ada".into(), "Hello Ada".into(), "Error: Not the .env file".into())
    );
    // the user sees the command as it runs
    assert_eq!((cards.len(), &cards[0]["server"], &cards[1]["command"]), (2, &json!("acme"), &json!("echo \"$ACME\"")));
    assert!(said(3).contains("from there"), "{}", said(3));
    assert!(said(4).contains("Be kind."), "{}", said(4));
    assert_eq!(r.app.addons.plugins.all()[0].allow, ["greet"]);
    let asked = r.script.lock().unwrap().1.last().cloned().unwrap();
    assert!(asked["messages"][0]["content"].as_str().unwrap().ends_with("Be brief."), "{asked}");
    let tools = |n: &str| asked["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == n);
    assert!(tools("edit") && !tools("write"));

    r.app.addons.plugins.switch(&target, false).await.unwrap();
    says(&r, &[("e", "greet", "{}"), ("f", "read", r#"{"path":".env"}"#)]);
    assert!(answered(&r, &agent, |_| yes()).await.is_empty());
    assert!(said(5).contains("is not on") && said(6).contains("KEY=1"), "{} {}", said(5), said(6));
    r.app.shutdown().await;
}

#[tokio::test]
async fn a_command_and_the_prompt_hook_change_what_is_asked() {
    let r = rig(vec![]).await;
    plugin(&r).await;
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    let (l, app) = (tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), r.app.clone());
    let base = format!("http://{}/a/v1", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, crate::api::router(app)).await.unwrap() });
    let client = basalt_common::fetch::client();
    let post = async |path: &str, body: Value| -> Value {
        let request = client.post(format!("{base}{path}")).json(&body).bearer_auth("tok");
        request.send().await.unwrap().json().await.unwrap()
    };
    let names = client.get(format!("{base}/addons/names?folder={}", f.id)).bearer_auth("tok").send().await.unwrap();
    let names: Value = names.json().await.unwrap();
    let kind = json!({"id": "kind", "description": "How to be kind"});
    assert_eq!(names["skills"], json!([kind, {"id": "review", "description": "Reviews"}]), "each name once");
    let chat = post("/chats", json!({"folder": {"path": f.path}})).await;
    let id = chat["id"].as_str().unwrap();
    let s = r.app.session(id).unwrap();
    for (typed, asked) in
        [("/review this  file", "Review this  file"), ("ulw please", "Work hard please"), ("Hi", "Hi")]
    {
        // without a model the message waits
        post(&format!("/chats/{id}/send"), json!({"text": typed})).await;
        let last = s.turns.queued(|q| q.turns().last().cloned()).unwrap();
        assert_eq!((&last["content"], &crate::sent::user_content(&last, true)), (&json!(typed), &json!(asked)));
    }
    r.app.shutdown().await;
}

#[tokio::test]
async fn a_plugin_that_does_not_start_leaves_the_chat_as_it_is() {
    let r = rig(vec![]).await;
    let file = r.dir.path().join("bad.js");
    std::fs::write(&file, "throw new Error('broken')").unwrap();
    let plugins = &r.app.addons.plugins;
    let target = file.to_string_lossy().into_owned();
    plugins.add(plugins.pasted(&target).unwrap()).await.unwrap();
    plugins.switch(&target, true).await.unwrap();
    crate::plugins::ready(&r.app, Some(r.dir.path())).await;
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    let agent = crate::agents::work(&f, "box", false, &Default::default());
    says(&r, &[("a", "list", "{}")]);
    answered(&r, &agent, |_| yes()).await;
    assert!(result(&r, 0)["content"].as_str().unwrap().contains("bad.js"));
    r.app.shutdown().await;
}
