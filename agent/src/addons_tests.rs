//! Skills in a chat: what the model is told, loads and reads, and what `/name` sends.
use serde_json::{json, Value};

use crate::addons::equip;
use crate::agents::{self, Kind};
use crate::loop_tests::{call_reply, rig, text_reply, Rig};
use crate::queue::{ask, Waiting};
use crate::runloop::{run, Mode, Outcome};
use crate::settings::Settings;

/// A skill of the rig's data folder, or of its project.
fn skill(dir: &std::path::Path, name: &str, header: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let dir = std::fs::canonicalize(dir).unwrap().join(name);
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("SKILL.md"), format!("---\n{header}\n---\nDo {name} in steps.")).unwrap();
    std::fs::write(dir.join("docs/more.md"), "first\nsecond line\n").unwrap();
    dir
}
fn own(r: &Rig) -> std::path::PathBuf {
    std::fs::create_dir_all(r.app.addons.own()).unwrap();
    r.app.addons.own().to_path_buf()
}
fn on(r: &Rig, dir: &std::path::Path) {
    let found = r.app.addons.skills(Some(r.dir.path())).into_iter().map(|f| f.skill.path);
    let path = found.into_iter().find(|p| std::fs::canonicalize(p).unwrap() == dir.join("SKILL.md")).unwrap();
    r.app.addons.switch_skills(&[path], true).unwrap();
}
fn names(v: &Value) -> Vec<&str> {
    v.as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn a_model_is_told_of_a_skill_loads_it_and_reads_its_files() {
    let r = rig(vec![]).await;
    let dir = skill(&own(&r), "deploy", "description: Puts it online");
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    let agent = || Some(agents::work(&f, "box", false, &Settings::default()));
    let off = equip(&r.app, agent(), Some(&f.path), false).unwrap();
    assert_eq!((off.tools.len(), off.prompt), (9, agent().unwrap().prompt), "one that is off changes nothing");
    on(&r, &dir);
    let docs = dir.join("docs");
    let more = json!({"path": docs.join("more.md"), "from": 2}).to_string();
    let find = json!({"path": docs, "query": "FIRST"}).to_string();
    let list = json!({"path": dir}).to_string();
    let out = json!({"path": r.app.paths.root.join("addons.json")}).to_string();
    let first = call_reply(&[("a", "skill", r#"{"id":"deploy"}"#), ("b", "skill", r#"{"id":"none"}"#)]);
    let then = call_reply(&[("c", "read", &more), ("d", "search", &find), ("e", "list", &list), ("f", "read", &out)]);
    r.script.lock().unwrap().0 = vec![text_reply("done"), then, first];
    r.ctx.set_mode(Mode::Plan);
    let agent = equip(&r.app, agent(), Some(&f.path), false).unwrap();
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let t = r.turns.snapshot();
    let said = |i: usize| t[i]["content"].as_str().unwrap();
    assert!(said(2).starts_with("<skill_content name=\"deploy\">") && said(2).contains("Do deploy in steps."));
    assert!(said(2).contains(&format!("<file>{}</file>", docs.join("more.md").display())));
    assert_eq!((&t[2]["skill"], said(3)), (&json!("deploy"), "Error: Unable to load skill none"));
    assert_eq!(said(5), format!("{} lines 2-2 of 2\n2\tsecond line", docs.join("more.md").display()));
    assert_eq!(said(6), format!("{}:1: first", docs.join("more.md").display()));
    assert_eq!(said(7), format!("{0}/docs/\n{0}/docs/more.md\n{0}/SKILL.md", dir.display()));
    assert!(said(8).starts_with("Error"), "only skills are read outside the folder: {}", said(8));
    let sent = r.script.lock().unwrap().1.clone();
    assert!(names(&sent[0]["tools"]).contains(&"skill"));
    let system = sent[0]["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("    <id>deploy</id>\n") && system.contains("Puts it online"));
}

#[tokio::test]
async fn a_plain_chat_gets_the_skill_and_its_files_and_nothing_else() {
    let r = rig(vec![]).await;
    assert!(equip(&r.app, None, None, false).is_none());
    let dir = skill(&own(&r), "deploy", "description: Puts it online");
    on(&r, &dir);
    let agent = equip(&r.app, None, None, false).unwrap();
    assert_eq!((names(&json!(agent.tools)), &agent.kind), (vec!["skill", "read", "list"], &Kind::Talk));
    let more = json!({"path": dir.join("docs/more.md")}).to_string();
    let calls = call_reply(&[("a", "read", &more), ("b", "read", r#"{"path":"/etc/hostname"}"#), ("c", "run", "{}")]);
    r.script.lock().unwrap().0 = vec![text_reply("done"), calls];
    assert_eq!(run(&r.ctx, &r.turns, Some(&agent), true).await, Outcome::Done);
    let t = r.turns.snapshot();
    assert!(t[2]["content"].as_str().unwrap().contains("second line"), "{}", t[2]["content"]);
    assert!(t[3]["content"].as_str().unwrap().contains("only the files of the skills"), "{}", t[3]["content"]);
    assert_eq!(t[4]["content"], "Error: this chat has no tool run");
}

#[tokio::test]
async fn a_message_that_starts_with_a_skill_takes_it_along() {
    let r = rig(vec![]).await;
    let own = own(&r);
    for (name, header) in [("pr", "description: d"), ("pr review", "disable-model-invocation: true"), ("off", "{}")] {
        let dir = skill(&own, name, header);
        if name != "off" {
            on(&r, &dir);
        }
    }
    let id = crate::chats::new_id();
    let s = std::sync::Arc::new(crate::app::Sess {
        turns: crate::turns::Turns::new(vec![], Some((r.app.events.clone(), id.clone()))),
        id: id.clone(),
        folder: Default::default(),
        title: Default::default(),
        named: Default::default(),
        ephemeral: false,
        running: Default::default(),
        saved: Default::default(),
        mode: Default::default(),
    });
    r.app.sessions.lock().unwrap().insert(id, s.clone());
    let say = |text: &str| {
        let w = Waiting::new(json!({"role": "user", "content": text}), "m".into(), None);
        assert!(ask(&r.app, &s, Some((w, false)), Mode::Ask).unwrap());
        s.turns.read(|t| t.last().unwrap().clone())
    };
    let t = say("/pr review now");
    assert_eq!((t["skill"]["id"].as_str(), t["content"].as_str()), (Some("pr review"), Some("/pr review now")));
    let sent = crate::sent::user_content(&t, true);
    let sent = sent.as_str().unwrap();
    assert!(
        sent.starts_with("<skill_content name=\"pr review\">") && sent.ends_with("</skill_content>\n\n/pr review now")
    );
    assert!(crate::compact::chars_of(&t) >= sent.len() - 2);
    assert_eq!(say("/pr")["skill"]["id"], "pr");
    for plain in ["/prx", "/off", "see /pr", "/home/me/file is broken"] {
        assert!(say(plain)["skill"].is_null(), "{plain}");
    }
}

#[tokio::test]
async fn the_page_lists_switches_and_adds_skills() {
    let r = rig(vec![]).await;
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    let theirs = skill(&f.path.join(".agents/skills"), "check", "description: Checks it");
    let more = tempfile::tempdir().unwrap();
    skill(more.path(), "deploy", "{}");
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/a/v1/addons", l.local_addr().unwrap());
    let app = r.app.clone();
    tokio::spawn(async move { axum::serve(l, crate::api::router(app)).await.unwrap() });
    let client = basalt_common::fetch::client();
    let call = async |path: &str, body: Option<Value>| -> Value {
        let url = format!("{base}{path}");
        let request = body.map_or_else(|| client.get(&url), |b| client.post(&url).json(&b));
        request.bearer_auth("tok").send().await.unwrap().json().await.unwrap()
    };
    let pick = |v: &Value, id: &str| v["skills"].as_array().unwrap().iter().find(|s| s["id"] == id).cloned();
    let check = pick(&call("", None).await, "check").unwrap();
    assert_eq!((&check["on"], &check["project"]), (&json!(false), &json!(f.name)));
    let v = call("/skills", Some(json!({"paths": [theirs.join("SKILL.md")], "on": true}))).await;
    assert_eq!(pick(&v, "check").unwrap()["on"], true);
    let named = call(&format!("/names?folder={}", f.id), None).await;
    assert_eq!(named, json!({"skills": [{"id": "check", "description": "Checks it"}]}));
    assert_eq!(call("/names", None).await, json!({"skills": []}));
    let v = call("/sources", Some(json!({"source": more.path()}))).await;
    assert_eq!((&v["failed"], &v["sources"][0]["skills"]), (&json!([]), &json!(1)));
    assert_eq!(pick(&v, "deploy").unwrap()["offered"], false);
    let v = call("/sources/remove", Some(json!({"source": more.path()}))).await;
    assert!(pick(&v, "deploy").is_none());
    r.app.settings.patch(&json!({"block_internet": true})).unwrap();
    let v = call("/sources", Some(json!({"source": "https://skills.example"}))).await;
    assert!(v["error"].as_str().unwrap().contains("internet is blocked"));
}
