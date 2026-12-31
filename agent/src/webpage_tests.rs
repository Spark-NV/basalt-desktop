//! Web pages in a chat: when a model gets the tool, what the user is asked, and what it answers.
use serde_json::{json, Value};

use crate::addons::equip;
use crate::agents::{Agent, Kind};
use crate::loop_tests::{call_reply, rig, text_reply, Rig};
use crate::mcp_tests::{answered, result, yes};
use crate::runloop::{Decision, Mode};

/// The rig with the reader on, a chat's agent, and the address of a site.
async fn ready() -> (Rig, Agent, String) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let site = l.local_addr().unwrap().to_string();
    let page = || async { axum::response::Html("<title>News</title><nav>x</nav><p>It rains.</p>") };
    let app = axum::Router::new().route("/news", axum::routing::get(page));
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let r = rig(vec![]).await;
    assert!(equip(&r.app, None, None, false).is_none());
    r.app.addons.switch_web(true).unwrap();
    let agent = equip(&r.app, None, None, false).unwrap();
    (r, agent, site)
}
fn says(r: &Rig, url: &str) {
    let args = json!({"url": url}).to_string();
    r.script.lock().unwrap().0 = vec![text_reply("done"), call_reply(&[("a", "webfetch", &args)])];
}

#[tokio::test]
async fn a_site_is_asked_for_once_when_it_is_always_allowed() {
    let (r, agent, site) = ready().await;
    let url = format!("http://{site}/news");
    let names: Vec<_> = agent.tools.iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
    assert_eq!((names, &agent.kind), (vec!["read", "webfetch"], &Kind::Talk));
    says(&r, &url);
    let no = answered(&r, &agent, |_| Decision { reason: "not now".into(), ..Decision::no() }).await;
    assert_eq!((&no[0]["kind"], &no[0]["url"], &no[0]["site"]), (&json!("web"), &json!(url), &json!(site)));
    assert_eq!(result(&r, 0)["content"], "The user denied this call: not now");
    says(&r, &url);
    assert_eq!(answered(&r, &agent, |_| Decision { always: true, ..yes() }).await.len(), 1);
    let told = result(&r, 1);
    assert_eq!(told["content"], json!(format!("Title: News\nAddress: {url}\n\nIt rains.")));
    assert_eq!(told["note"], "News");
    says(&r, &url);
    assert!(answered(&r, &agent, |_| Decision::no()).await.is_empty());
    assert_eq!(r.app.addons.web().sites, std::slice::from_ref(&site));
    r.app.addons.allow_site(&site, false).unwrap();
    says(&r, &url);
    assert_eq!(answered(&r, &agent, |_| yes()).await.len(), 1);
    r.ctx.set_mode(Mode::Auto);
    says(&r, &url);
    assert!(answered(&r, &agent, |_| Decision::no()).await.is_empty());
}

#[tokio::test]
async fn nothing_is_read_while_the_internet_is_blocked() {
    let (r, agent, site) = ready().await;
    r.app.settings.patch(&json!({"block_internet": true})).unwrap();
    assert!(equip(&r.app, None, None, false).is_none());
    // a reply that began before
    says(&r, &format!("http://{site}/news"));
    answered(&r, &agent, |_| yes()).await;
    assert!(result(&r, 0)["content"].as_str().unwrap().contains("blocked the internet"));
    r.app.settings.patch(&json!({"block_internet": false})).unwrap();
    says(&r, "file:///etc/passwd");
    let cards: Vec<Value> = answered(&r, &agent, |_| yes()).await;
    assert!(cards.is_empty() && result(&r, 1)["content"].as_str().unwrap().contains("Only http"));
}
