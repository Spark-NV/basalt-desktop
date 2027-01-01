//! "Compact now": the user has a chat summarized at once. A reply that runs is stopped first, and the chat waits for the
//! next message afterwards.
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::Value;

use crate::api::{self, Bad, Send};
use crate::app::App;
use crate::compact::{boundary, used_now, Head};
use crate::interrupted::Keeper;
use crate::room::{Room, TOO_SHORT};
use crate::turns::End;

/// How long a reply may take to stop.
const STOP: Duration = Duration::from_secs(20);

/// Answers when the summary is in the chat, or why there is none. The body is a send's without its text.
pub async fn compact_now(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(b): Json<Send>,
) -> Result<Json<Value>, Bad> {
    let conflict = |why: &str| Bad(StatusCode::CONFLICT, why.into());
    let s = api::session(&app, &id)?;
    let running = s.running.lock().unwrap().clone();
    // a reply is not stopped for nothing
    let waits = |t: &Value| t["pending"].is_object() && t["decided"].is_null();
    if s.turns.read(|t| !t.iter().any(waits) && boundary(t, used_now(t, 0)).is_none()) {
        return Err(conflict(TOO_SHORT));
    }
    let (ctx, agent) = api::who(&app, &s, &b)?;
    if let Some(reply) = running {
        reply.stop();
        let over = async {
            while s.running.lock().unwrap().is_some() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(STOP, over).await.map_err(|_| conflict("The reply did not stop in time. Try again."))?;
    }
    let (tell, told) = tokio::sync::oneshot::channel();
    {
        let mut registration = app.replies.lock().unwrap();
        let replies =
            registration.as_mut().ok_or_else(|| Bad(StatusCode::SERVICE_UNAVAILABLE, "Agent is closing".into()))?;
        if s.running.lock().unwrap().is_some() {
            return Err(conflict("a reply is already running in this chat"));
        }
        s.turns.status(true, false, || *s.running.lock().unwrap() = Some(ctx.clone()));
        let mut keeper = Keeper::start(&app, &s);
        let (app, s) = (app.clone(), s.clone());
        replies.spawn(async move {
            let head = Head { agent: agent.as_ref(), state: None };
            let done = Room::new(ctx.model.max_context).now(&ctx, &s.turns, head).await;
            s.turns.flush();
            let saved = app.save(&s);
            if let Some(k) = keeper.take() {
                k.end(saved.is_ok());
            }
            let end = End { goes_on: false, failed: true, stopped: done.is_err() };
            s.turns.finish(end, |_| false, || *s.running.lock().unwrap() = None);
            let _ = tell.send(done.map_err(String::from).and(saved));
        });
    }
    told.await.map_err(|_| conflict("Compacting was stopped."))?.map_err(|e| conflict(&e))?;
    Ok(Json(api::view_head(&app, &s)))
}

#[cfg(test)]
mod tests {
    use reqwest::Method;
    use serde_json::json;

    use crate::queue_tests::Rig;

    #[tokio::test]
    async fn a_running_reply_is_stopped_and_the_chat_summarized() {
        let r = Rig::new().await;
        let long = "word ".repeat(1500);
        for n in 1..=4 {
            r.say(&format!("Q{n} {long}")).await;
            r.replying(n).await;
            if n < 4 {
                r.model.send(crate::loop_tests::text_reply("done")).unwrap();
                r.until("the end", |v| v["streaming"] == false).await;
            }
        }
        let body = json!({"agent": "work", "model": "m", "max_context": 100_000, "mode": "ask", "endpoint": r.ep});
        r.ok(Method::POST, &format!("/chats/{}/compact", r.id), body.clone()).await;
        let v = r.view().await;
        assert_eq!(v["streaming"], false, "it stays stopped");
        let turns = v["turns"].as_array().unwrap();
        let at = turns.iter().position(|t| t["role"] == "summary").unwrap();
        assert_eq!(turns[at]["content"], "Title");
        assert!(turns[at + 1..].iter().all(|t| t["usage"].is_null()));
        assert!(turns.iter().any(|t| t["content"].as_str().unwrap().starts_with("Q1")), "every message is still there");
        // the next message goes out with the summary in the place of what it covers
        r.say("go on").await;
        r.replying(5).await;
        let sent = json!(r.request(4)).to_string();
        assert!(sent.contains("Title") && !sent.contains("Q1 "));
    }

    #[tokio::test]
    async fn a_short_chat_is_left_alone_and_its_reply_runs_on() {
        let r = Rig::new().await;
        r.say("hi").await;
        r.replying(1).await;
        let body = json!({"agent": "work", "model": "m", "max_context": 8192, "mode": "ask", "endpoint": r.ep});
        let (code, v) = r.call(Method::POST, &format!("/chats/{}/compact", r.id), body).await;
        assert_eq!(code, 409, "{v}");
        assert_eq!(r.view().await["streaming"], true);
    }
}
