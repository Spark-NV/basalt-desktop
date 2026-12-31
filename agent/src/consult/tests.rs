//! Consultations in a chat, against a scripted local model and a stand-in for the models outside.
use std::sync::{Arc, Mutex};

use axum::routing::{get, post};
use axum::{Json, Router};
use basalt_consult::store::Store;
use serde_json::{json, Value};

use super::{begin, check, handsoff, TOOL};
use crate::agents::{self, Agent};
use crate::app::App;
use crate::loop_tests::{call_reply, fake_model, text_reply, Script};
use crate::paths::Paths;
use crate::runloop::{run, Ctx, Decision, Mode, Model, Outcome};
use crate::settings::Settings;
use crate::turns::Turns;

type Heard = Arc<Mutex<Vec<Value>>>;

struct Rig {
    app: Arc<App>,
    ctx: Arc<Ctx>,
    turns: Arc<Turns>,
    dir: tempfile::TempDir,
    script: Script,
    heard: Heard,
    _data: tempfile::TempDir,
}

/// Two models: `a/good` answers with how many requests there were, `b/bad` fails.
async fn outside() -> (String, Heard) {
    let heard: Heard = Default::default();
    let h = heard.clone();
    let model = |id: &str, name: &str| {
        json!({"id": id, "name": name, "context_length": 200_000,
            "pricing": {"prompt": "0.000001", "completion": "0.000002"}})
    };
    let list = json!({"data": [model("a/good", "Good"), model("b/bad", "Bad"), model("c/other", "Other")]});
    let chat = move |Json(b): Json<Value>| async move {
        let n = {
            let mut h = h.lock().unwrap();
            h.push(b.clone());
            h.len()
        };
        if b["model"] == "b/bad" {
            return "data: {\"error\":{\"code\":502,\"message\":\"down\"}}\n\n".to_owned();
        }
        let v = json!({"choices": [{"delta": {"content": format!("answer {n}")}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5, "cost": 0.25}});
        format!("data: {v}\n\ndata: [DONE]\n\n")
    };
    let app = Router::new()
        .route("/key", get(|| async { "{}" }))
        .route("/models", get(move || async move { Json(list) }))
        .route("/chat/completions", post(chat));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (base, heard)
}

async fn rig(replies: Vec<String>, consult: Value) -> Rig {
    let (ep, script) = fake_model(replies.iter().map(String::as_str).collect()).await;
    let (data, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(dir.path().join("a.txt"), "old\n").unwrap();
    std::fs::write(dir.path().join(".env"), "KEY=1\n").unwrap();
    let (base, heard) = outside().await;
    let mut app = App::new(Paths::new(data.path().to_path_buf(), None), "box".into(), "tok".into()).unwrap();
    let store = Store::at(data.path().join("c.json"), base, Default::default()).unwrap();
    store.set_key("k").await.unwrap();
    store.pick("openrouter:a/good", true).unwrap();
    Arc::get_mut(&mut app).unwrap().consult = Arc::new(store);
    let model = Model { ep, name: "m".into(), think: None, template: None, max_context: 100_000, tz_min: 0 };
    let ctx = Ctx::new(app.clone(), model, Settings::default());
    let turns = Turns::new(vec![json!({"role": "user", "content": "find the bug", "consult": consult})], None);
    Rig { app, ctx, turns, dir, script, heard, _data: data }
}

fn worker(r: &Rig) -> Agent {
    let f = r.app.work.add(r.dir.path().to_str().unwrap()).unwrap();
    agents::work(&f, "box", false, &Settings::default())
}

/// What a reply of the app does, with every card decided by `decide`; answers the cards.
async fn reply(r: &Rig, agent: Option<Agent>, decide: impl Fn(&Value) -> bool) -> (Outcome, Vec<Value>) {
    let (ctx, turns) = (r.ctx.clone(), r.turns.clone());
    let reply = tokio::spawn(async move {
        let agent = begin(&ctx, &turns, agent).await;
        loop {
            let out = run(&ctx, &turns, agent.as_ref(), true).await;
            if !handsoff::goes_on(&turns, &out) {
                return out;
            }
        }
    });
    let mut cards: Vec<Value> = vec![];
    while !reply.is_finished() {
        let waits = |t: &&Value| t["pending"].is_object() && t["decided"].is_null();
        let card = r.turns.read(|ts| ts.iter().find(waits).map(|t| t["pending"].clone()));
        if let Some(card) = card.filter(|c| cards.last() != Some(c)) {
            let d = Decision { yes: decide(&card), ..Decision::no() };
            if r.ctx.decide(card["id"].as_str().unwrap(), d) {
                cards.push(card);
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    (reply.await.unwrap(), cards)
}

fn who(models: &[(&str, &str)]) -> Value {
    json!(models.iter().map(|(m, r)| json!({"model": format!("openrouter:{m}"), "role": r})).collect::<Vec<_>>())
}

fn results(r: &Rig) -> Vec<Value> {
    r.turns.read(|t| t.iter().filter(|t| t["role"] == "tool").cloned().collect())
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

const FOUND: &str = "It is in a.txt:1.\n```files\na.txt\n.env\n```";

#[tokio::test]
async fn a_review_looks_asks_the_user_and_hands_the_answers_over() {
    let o = json!({"workflow": "review", "who": who(&[("a/good", "reviewer"), ("b/bad", "skeptic")])});
    let r = rig(vec![text_reply(FOUND), text_reply("checked")], o).await;
    let (out, cards) = reply(&r, Some(worker(&r)), |_| true).await;
    assert_eq!(out, Outcome::Done);
    let card = &cards[0];
    assert_eq!(
        (cards.len(), &card["kind"], &card["files"]),
        (1, &json!("consult"), &json!([{"path": "a.txt", "size": 4}]))
    );
    assert!(text(&card["left_out"][0]).starts_with(".env"), "{card}");
    assert!(card["about"].as_f64().unwrap() > 0. && card["most"].as_f64().unwrap() <= 1.);
    let heard = r.heard.lock().unwrap().clone();
    let good = heard.iter().find(|h| h["model"] == "a/good").unwrap();
    assert!(text(&good["messages"][0]["content"]).contains("expert code reviewer"));
    let sent = text(&good["messages"][1]["content"]);
    assert!(sent.contains("1\u{2502} old") && sent.contains("find the bug") && sent.contains("It is in a.txt:1."));
    assert!(!good.to_string().contains("KEY=1"));
    let result = &results(&r)[0];
    let said = text(&result["content"]);
    assert!(
        said.contains("<answer from=\"Good as reviewer\">\nanswer") && said.contains("Bad as skeptic did not answer")
    );
    assert!(
        said.contains("Mark it confirmed, wrong or unsure") && said.contains(".env: it may hold a secret"),
        "{said}"
    );
    assert_eq!((&result["note"], &result["consult"]["cost"]), (&json!("1 answer \u{b7} $0.25"), &json!(0.25)));
    let steps = result["steps"].as_array().unwrap();
    assert_eq!((steps.len(), &steps[0]["call"]["function"]["name"]), (3, &json!("task")));
    assert_eq!((&steps[1]["res"]["answered"], &steps[2]["res"]["note"]), (&json!(true), &json!("failed")));
    // the local model reads them as the result of a call it made
    let last = r.script.lock().unwrap().1.last().unwrap().clone();
    let m = last["messages"].as_array().unwrap();
    assert_eq!((&m[2]["tool_calls"][0]["function"]["name"], &m[3]["role"]), (&json!(TOOL), &json!("tool")));
    assert!((r.app.consult.left() - 19.75).abs() < 1e-9);
}

#[tokio::test]
async fn nothing_is_sent_without_a_yes_even_in_auto_mode() {
    let o = json!({"workflow": "ask", "who": who(&[("a/good", "advisor")])});
    let r = rig(vec![text_reply("ok")], o).await;
    r.ctx.set_mode(Mode::Auto);
    let (_, cards) = reply(&r, None, |_| false).await;
    assert_eq!((cards.len(), r.heard.lock().unwrap().len()), (1, 0));
    assert!(text(&results(&r)[0]["content"]).contains("Nothing left this computer"));
}

#[tokio::test]
async fn one_after_another_each_reads_the_answers_before_it_and_a_later_question_goes_on() {
    let o = json!({"workflow": "ask", "in_turn": true, "who": who(&[("a/good", "advisor"), ("c/other", "skeptic")])});
    let more = json!({"ask": "And then?", "who": who(&[("c/other", "skeptic")]), "files": ["a.txt"]}).to_string();
    let r = rig(vec![call_reply(&[("c1", TOOL, &more)]), text_reply("done")], o).await;
    let (_, cards) = reply(&r, Some(worker(&r)), |_| true).await;
    assert_eq!(cards.len(), 2);
    let heard = r.heard.lock().unwrap().clone();
    assert!(!heard[0].to_string().contains("Others answered"));
    assert!(text(&heard[1]["messages"][1]["content"]).contains("<answer from=\"Good as advisor\">\nanswer 1"));
    let m = heard[2]["messages"].as_array().unwrap();
    let roles: Vec<&str> = m.iter().map(|m| text(&m["role"])).collect();
    assert_eq!((roles, &m[2]["content"]), (vec!["system", "user", "assistant", "user"], &json!("answer 2")));
    assert!(text(&m[1]["content"]).starts_with("=== a.txt ===") && m[3]["content"] == "And then?");
}

#[tokio::test]
async fn a_key_in_the_question_and_a_blocked_internet_stop_it() {
    let o = json!({"workflow": "ask", "who": who(&[("a/good", "advisor")])});
    let r = rig(vec![text_reply("ok")], o.clone()).await;
    r.turns.edit(0, |t| t["content"] = json!(format!("use ghp_{}", "a1".repeat(20))));
    let (_, cards) = reply(&r, None, |_| true).await;
    assert!(cards.is_empty() && text(&results(&r)[0]["content"]).contains("looks like a key"));
    assert!(check(&r.app, &o, false).is_ok() && check(&r.app, &o, true).is_err());
    assert!(check(&r.app, &json!({"workflow": "no", "who": o["who"]}), false).is_err());
    assert!(check(&r.app, &json!({"workflow": "ask"}), false).is_err() && check(&r.app, &Value::Null, true).is_ok());
    r.app.settings.patch(&json!({"block_internet": true})).unwrap();
    assert!(check(&r.app, &o, false).is_err() && r.heard.lock().unwrap().is_empty());
}

fn job(limit: f64) -> Value {
    json!({"hands_off": true, "limit": limit, "who": who(&[("a/good", "advisor")])})
}
fn consult() -> String {
    json!({"ask": "Is it right?", "who": [{"model": "Good", "role": "skeptic"}], "files": ["a.txt"]}).to_string()
}
const BRIEF: &str = r#"{"goal":"Fix it","checks":["a.txt says new"],"avoid":["b.txt"]}"#;
fn verified(met: bool) -> String {
    json!({"results": [{"check": 1, "met": met, "evidence": "read it"}]}).to_string()
}

#[tokio::test]
async fn a_hands_off_job_asks_once_builds_and_is_sent_on_until_its_checks_are_met() {
    let edit = r#"{"path":"a.txt","old":"old","new":"new"}"#;
    let yes = verified(true);
    let replies = vec![
        call_reply(&[("1", handsoff::BRIEF, BRIEF)]),
        call_reply(&[("2", TOOL, &consult()), ("3", "edit", edit)]),
        text_reply("I think that is all"),
        call_reply(&[("4", handsoff::VERIFY, &yes)]),
        text_reply("report"),
    ];
    let r = rig(replies, job(2.)).await;
    let (out, cards) = reply(&r, Some(worker(&r)), |_| true).await;
    assert_eq!((out, cards.len()), (Outcome::Done, 1));
    assert_eq!(
        (&cards[0]["kind"], &cards[0]["who"], &cards[0]["limit"]),
        (&json!("brief"), &json!(["Good"]), &json!(2.))
    );
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), "new\n");
    let t = r.turns.snapshot();
    assert_eq!(t.iter().filter(|t| t["pushed"] == true).count(), 1);
    assert_eq!(t.last().unwrap()["content"], "report");
    let said = results(&r);
    assert!(
        text(&said[0]["content"]).contains("You lead this job") && text(&said[2]["content"]).contains("$0.25 of $2.00")
    );
    assert!(text(&said[4]["content"]).contains("Every check is met"));
}

#[tokio::test]
async fn at_the_limit_the_user_is_asked_and_a_check_that_keeps_failing_ends_it() {
    let no = verified(false);
    let replies = vec![
        call_reply(&[("1", handsoff::BRIEF, BRIEF)]),
        call_reply(&[("2", TOOL, &consult())]),
        call_reply(&[("3", handsoff::VERIFY, &no)]),
        call_reply(&[("4", handsoff::VERIFY, &no)]),
        call_reply(&[("5", handsoff::VERIFY, &no)]),
        text_reply("stuck"),
    ];
    let r = rig(replies, job(0.)).await;
    let (_, cards) = reply(&r, Some(worker(&r)), |c| c["kind"] == "brief").await;
    let kinds: Vec<&str> = cards.iter().map(|c| text(&c["kind"])).collect();
    assert_eq!((kinds, r.heard.lock().unwrap().len()), (vec!["brief", "consult"], 0));
    assert!(text(&results(&r)[5]["content"]).contains("failed 3 times"));
    assert!(r.turns.read(|t| t.iter().all(|t| t["pushed"] != true)));
}

#[tokio::test]
async fn without_an_approved_brief_nothing_is_free() {
    let edit = r#"{"path":"a.txt","old":"old","new":"new"}"#;
    let replies = vec![
        call_reply(&[("1", handsoff::BRIEF, BRIEF)]),
        call_reply(&[("2", "edit", edit), ("3", TOOL, &consult())]),
        text_reply("ok"),
    ];
    let r = rig(replies, job(5.)).await;
    let (_, cards) = reply(&r, Some(worker(&r)), |_| false).await;
    let kinds: Vec<&str> = cards.iter().map(|c| text(&c["kind"])).collect();
    assert_eq!(kinds, ["brief", "edit", "consult"]);
    assert_eq!(std::fs::read_to_string(r.dir.path().join("a.txt")).unwrap(), "old\n");
    assert!(r.heard.lock().unwrap().is_empty());
}
