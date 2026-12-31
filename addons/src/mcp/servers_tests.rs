use super::super::config::{Protocol, Reach};
use super::super::tools::{answer, contents, Part};
use super::*;

/// Answers every question the same way.
struct Says(Value, Mutex<Vec<Value>>);
impl Asker for Says {
    fn ask<'a>(&'a self, _: &'a str, question: &'a Value) -> futures_util::future::BoxFuture<'a, Value> {
        self.1.lock().unwrap().push(question.clone());
        Box::pin(async { self.0.clone() })
    }
}
fn says(v: Value) -> Arc<Says> {
    Arc::new(Says(v, Mutex::default()))
}

struct World {
    dir: tempfile::TempDir,
    servers: Arc<Servers>,
}
fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let servers = Servers::new("MCP server", dir.path().join("tools.json"), dir.path().to_path_buf());
    World { dir, servers }
}
impl World {
    fn want(&self, how: &str) -> Want {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/src/mcp/test_server.py");
        let command = ["python3", script, how].map(String::from).to_vec();
        let reach = Reach::Local { command, cwd: None, environment: BTreeMap::new() };
        let config = Config { reach, timeout: Default::default(), protocol: Protocol::Auto };
        Want { name: "test".into(), config, dir: self.dir.path().to_path_buf(), offline: false, prepare: None }
    }
    fn status(&self) -> Status {
        self.servers.status("test")
    }
    fn tools(&self, want: &Want) -> Vec<String> {
        let listing = self.servers.listing(&want.name, &want.dir, &want.config);
        listing.map_or(vec![], |l| l.tools.iter().map(|t| t.name.clone()).collect())
    }
    /// What the server was asked.
    fn asked(&self, method: &str) -> usize {
        let text = std::fs::read_to_string(self.dir.path().join("asked")).unwrap_or_default();
        text.lines().filter(|l| *l == method).count()
    }
    async fn call(&self, want: &Want, tool: &str, args: Value) -> Result<String, String> {
        let asker = says(json!({"action": "accept", "content": {"city": "Rome"}}));
        let v = self.servers.call(want.clone(), tool, &args, asker).await?;
        match answer(&v)?.remove(0) {
            Part::Text(t) => Ok(t),
            p => panic!("{p:?}"),
        }
    }
}
async fn until(what: &str, f: impl Fn() -> bool) {
    for _ in 0..300 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never: {what}");
}

#[tokio::test]
async fn servers_of_every_age_connect_and_answer() {
    // how a server takes the question about the newest revision, how often it is asked and started
    for (how, discovers, starts) in [("legacy", 1, 1), ("modern", 1, 0), ("exits", 1, 1), ("strict", 1, 2)] {
        let (w, args) = (world(), json!({"a": [1, "é"]}));
        let want = w.want(how);
        w.servers.start(want.clone(), true).await.unwrap_or_else(|e| panic!("{how}: {e}"));
        assert_eq!(
            (w.status(), w.asked("server/discover"), w.asked("initialize")),
            (Status::Running, discovers, starts)
        );
        assert_eq!(w.tools(&want), ["echo", "where", "ask", "ask_link", "hang", "die", "grow"], "{how}");
        let echo = w.call(&want, "echo", args.clone()).await.unwrap();
        assert_eq!(serde_json::from_str::<Value>(&echo).unwrap(), args);
        let dir = std::fs::canonicalize(w.dir.path()).unwrap();
        assert!(w.call(&want, "where", json!({})).await.unwrap().starts_with(dir.to_str().unwrap()));
        assert_eq!(w.call(&want, "none", json!({})).await, Err("no tool none".into()));
        assert!(w.call(&want, "ask", json!({})).await.unwrap().contains("Rome"), "{how}");
    }
}

#[tokio::test]
async fn a_server_that_says_nothing_to_the_newest_revision_is_asked_for_an_older_one() {
    let w = world();
    let mut want = w.want("silent");
    // the question waits no longer than the start may take
    want.config.timeout.startup = Some(700);
    w.servers.start(want.clone(), true).await.unwrap();
    assert_eq!((w.asked("server/discover"), w.asked("initialize")), (1, 1));
    let w = world();
    let mut want = w.want("legacy");
    want.config.protocol = Protocol::Legacy;
    w.servers.start(want.clone(), true).await.unwrap();
    assert_eq!(w.asked("server/discover"), 0);
    want.config.protocol = Protocol::Modern;
    let e = w.servers.start(want, true).await.unwrap_err();
    assert_eq!(e, "The server does not speak MCP 2026-07-28");
}

#[tokio::test]
async fn a_server_that_cannot_start_says_why_and_is_tried_again_later() {
    let w = world();
    let want = w.want("refuses");
    let why = "The server's program exited with code 1: API_KEY is not set";
    assert_eq!(w.servers.start(want.clone(), false).await, Err(why.into()));
    assert_eq!(w.status(), Status::Failed(why.into()));
    // not at once, but when the user says so
    let begun = Instant::now();
    assert!(w.servers.start(want.clone(), false).await.is_err() && begun.elapsed() < Duration::from_millis(20));
    let e = w.call(&want, "echo", json!({})).await.unwrap_err();
    assert_eq!(e, format!("MCP server \"test\" is not connected: {why}"));
    let begun = Instant::now();
    assert!(w.servers.start(want, true).await.is_err() && begun.elapsed() > Duration::from_millis(20));
    let e = w.servers.start(w.want("ancient"), true).await.unwrap_err();
    assert!(e.contains("not supported: 1999-01-01"), "{e}");
    let mut never = w.want("never");
    never.config.timeout.startup = Some(100);
    assert_eq!(w.servers.start(never, true).await, Err("Request timed out".into()));
}

#[tokio::test]
async fn waits_grow_to_ten_seconds() {
    let mut retry = Retry::default();
    let waits: Vec<u64> = (0..7)
        .map(|_| {
            retry.failed();
            retry.at.unwrap().duration_since(Instant::now()).as_millis().div_ceil(1000) as u64
        })
        .collect();
    assert_eq!(waits, [1, 2, 4, 8, 10, 10, 10]);
}

#[tokio::test]
async fn a_server_that_ends_during_a_call_keeps_its_tools_and_starts_again() {
    let w = world();
    let want = w.want("legacy");
    let e = w.call(&want, "die", json!({})).await.unwrap_err();
    assert!(e.contains("lost its connection before die finished") && e.ends_with("with code 9: out of memory"), "{e}");
    until("it is noted", || matches!(w.status(), Status::Failed(_))).await;
    assert_eq!((w.tools(&want).len(), w.asked("tools/call")), (7, 1));
    tokio::time::sleep(AGAIN.0).await;
    assert_eq!(w.call(&want, "echo", json!({})).await, Ok("{}".into()));
    assert_eq!(w.status(), Status::Running);
}

#[tokio::test]
async fn a_call_that_is_stopped_or_takes_too_long_is_taken_back() {
    let w = world();
    let mut want = w.want("legacy");
    w.servers.start(want.clone(), true).await.unwrap();
    let stopped = tokio::time::timeout(Duration::from_millis(100), w.call(&want, "hang", json!({}))).await;
    assert!(stopped.is_err());
    until("the server is told", || w.asked("notifications/cancelled") == 1).await;
    assert_eq!(w.call(&want, "echo", json!({})).await, Ok("{}".into()));
    want.config.timeout.execution = Some(100);
    assert_eq!(w.call(&want, "hang", json!({})).await, Err("Request timed out".into()));
}

#[tokio::test]
async fn new_tools_show_and_are_kept_for_the_next_start() {
    for how in ["legacy", "modern"] {
        let w = world();
        let want = w.want(how);
        w.call(&want, "grow", json!({})).await.unwrap();
        until("the new tool", || w.tools(&want).contains(&"grown".into())).await;
        w.servers.stop(None).await;
        assert_eq!(w.status(), Status::Off);
        let again = Servers::new("MCP server", w.servers.file.clone(), w.dir.path().into());
        let kept = again.listing("test", w.dir.path(), &want.config).unwrap();
        assert_eq!((kept.tools.len(), kept.instructions.as_deref()), (8, (how == "legacy").then_some("Be kind.")));
        again.keep_only([].into_iter());
        assert!(again.listing("test", w.dir.path(), &want.config).is_none());
    }
}

#[tokio::test]
async fn resources_are_read_only_from_a_server_that_has_them() {
    let w = world();
    let want = w.want("legacy");
    let (r, t) = w.servers.resources(want.clone()).await.unwrap();
    assert_eq!((r.len(), t.len()), (1, 0), "it has no templates and does not say so");
    let v = w.servers.read(want, "docs://a", says(json!({}))).await.unwrap();
    assert_eq!(contents(&v), [Part::Text("[Resource docs://a]\nwords".into())]);
    let w = world();
    assert_eq!(w.servers.resources(w.want("modern")).await.unwrap(), (vec![], vec![]));
    assert_eq!(w.asked("resources/list"), 0);
}

#[tokio::test]
async fn a_changed_server_starts_anew_and_a_stopped_one_is_gone() {
    let w = world();
    let mut want = w.want("legacy");
    let (a, b) = tokio::join!(w.servers.start(want.clone(), false), w.servers.start(want.clone(), false));
    assert_eq!((a, b, w.asked("initialize")), (Ok(()), Ok(()), 1), "it starts once");
    want.offline = true;
    want.prepare = Some(|_| Err("no network here".into()));
    assert_eq!(w.servers.start(want, false).await, Err("no network here".into()));
    w.servers.stop(Some("other")).await;
    assert!(matches!(w.status(), Status::Failed(_)));
    w.servers.stop(Some("test")).await;
    assert_eq!(w.status(), Status::Off);
}

#[tokio::test]
async fn skills_are_read_once_checked_and_follow_the_servers_list() {
    let w = world();
    let want = w.want("skilled");
    w.servers.start(want.clone(), true).await.unwrap();
    let skills = || w.servers.skills("test", &w.servers.listing("test", &want.dir, &want.config).unwrap());
    let deploy = skills().remove(0);
    assert_eq!(
        (deploy.id.as_str(), w.asked("resources/read")),
        ("test:deploy", 0),
        "no file is read before it is used"
    );
    let file = deploy.file("scripts/run.sh").unwrap();
    for _ in 0..2 {
        assert_eq!(*w.servers.skill_file(want.clone(), file).await.unwrap(), b"echo one\necho two\n");
    }
    assert_eq!(w.asked("resources/read"), 1);
    // one it does not list
    let hidden = w.servers.skill(want.clone(), "skill://hidden/SKILL.md").await.unwrap();
    assert_eq!((hidden.id.as_str(), skills().len()), ("test:hidden", 2));
    assert!(w.servers.skill(want.clone(), "skill://none/SKILL.md").await.is_err());
    std::fs::write(w.dir.path().join("changed"), "").unwrap();
    let e = w.servers.skill_file(want.clone(), deploy.file("SKILL.md").unwrap()).await.unwrap_err();
    assert!(e.ends_with("it changed"), "{e}");
    w.call(&want, "grow", json!({})).await.unwrap();
    until("the list is empty", || skills().is_empty()).await;
    // a server without them is not asked
    let w = world();
    w.servers.start(w.want("legacy"), true).await.unwrap();
    assert_eq!((w.asked("skills/list"), w.asked("prompts/list")), (0, 0));
}

#[tokio::test]
async fn prompts_are_listed_and_answer_their_words() {
    let w = world();
    let want = w.want("skilled");
    w.servers.start(want.clone(), true).await.unwrap();
    let listing = w.servers.listing("test", &want.dir, &want.config).unwrap();
    assert_eq!(
        (listing.prompts[0].command("test"), listing.prompts[0].usage()),
        ("test:review".into(), "<path> [focus]".into())
    );
    let v = w.servers.prompt(want, "review", &json!({"path": "a.rs"})).await.unwrap();
    assert_eq!(super::super::prompts::text(&v), r#"Review {"path": "a.rs"}"#);
}
