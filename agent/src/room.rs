//! The room a run has in the model's context: before each round, and once more when the engine refuses a request as too
//! long, older turns are summarized and long results cut, so a chat goes on instead of getting stuck.
use std::sync::Arc;

use serde_json::{json, Value};

use crate::agents::Agent;
use crate::app::App;
use crate::attached;
use crate::compact::{
    boundary, chars_of, kept_question, last_marker, plan, summarize, used_now, used_tokens, Head, Plan, Summary,
    CHARS_PER_TOKEN,
};
use crate::model::request;
use crate::runloop::Ctx;
use crate::size;
use crate::turns::Turns;

/// Shorten long tool results from before the latest question when the context holds this share of the model's maximum.
pub const SHORTEN_AT: f64 = 0.7;
/// What a shortened result keeps of its start, in characters.
const KEEP_CHARS: usize = 300;
/// After a request the engine refused as too long, the next one takes this share of the context at most.
const AFTER_REFUSAL: f64 = 0.7;
/// After a summary failed, the next one is tried when the chat has grown by this share of the context.
const TRY_AGAIN: f64 = 0.03;
/// A result is never cut below this many bytes to make room.
const SHORTEST_RESULT: usize = 500;

pub const TOO_SHORT: &str = "There is not enough in this chat to compact yet.";

/// The room one run has in its context, and what was tried to make some.
pub struct Room {
    /// The context in tokens: as the app knows it (0 when the question was sent before the model was loaded), then as
    /// the Manager or the engine says.
    pub context: u64,
    /// The tokens the chat held when a summary failed in this run.
    failed: Option<u64>,
    /// The last request was refused as too long, and the chat was shortened for it.
    refused: bool,
}

impl Room {
    pub fn new(context: u64) -> Self {
        Room { context, failed: None, refused: false }
    }

    /// Before a round: cut the files of a new question to size. When the context is filling up, shorten the results of earlier questions, and when it is nearly
    /// full, summarize the older turns. Answers whether a summary was added.
    pub async fn make(&mut self, ctx: &Arc<Ctx>, turns: &Arc<Turns>, head: Head<'_>) -> bool {
        self.learn(ctx).await;
        if head.agent.is_some_and(Agent::reads) {
            attached::fit_new(&ctx.app, turns, self.context);
        }
        if shorten(&ctx.app, turns, self.context) > 0 {
            // the shortened results show in the next round's count, which decides on a summary
            turns.flush();
            return false;
        }
        let used = turns.read(|t| used_now(t, head.chars()));
        if self.failed.is_some_and(|at| (used as f64) < at as f64 + TRY_AGAIN * self.context as f64) {
            return false;
        }
        match turns.read(|t| plan(t, self.context, head.chars())) {
            Some(plan) => self.summarize(ctx, turns, head, plan, true).await,
            None => false,
        }
    }

    async fn learn(&mut self, ctx: &Arc<Ctx>) {
        if self.context == 0 {
            let state = request(&ctx.app.clients, &ctx.model.ep, reqwest::Method::GET, "/m/v1/state", None);
            self.context = state.await.map_or(0, |s| s["engine"]["max_context"].as_u64().unwrap_or(0));
        }
    }

    /// The user asked for a summary now, however full the context is. What stays word for word is measured against what
    /// the chat holds, so a half empty context gets shorter too.
    pub async fn now(&mut self, ctx: &Arc<Ctx>, turns: &Arc<Turns>, head: Head<'_>) -> Result<(), &'static str> {
        self.learn(ctx).await;
        if self.context == 0 {
            return Err("The model is not ready. Start it, then compact again.");
        }
        let held = turns.read(|t| used_now(t, head.chars())).min(self.context);
        let plan = turns.read(|t| boundary(t, held)).ok_or(TOO_SHORT)?;
        match summarize(ctx, turns, head, plan, self.context, true).await {
            Summary::Added => Ok(()),
            _ if ctx.cancel.is_cancelled() => Err("Compacting was stopped. The chat is as it was."),
            _ => Err("The model gave no usable summary. The chat is as it was."),
        }
    }

    /// A round went through: the next refusal is a new one.
    pub fn fits(&mut self) {
        self.refused = false;
    }

    /// The engine refused the turns as too long (`prompt` tokens for its `context`; 0 when it did not say): summarize
    /// what can be, then cut the longest results and files until the rest fits. Answers whether to send again; one time only.
    pub async fn refused(
        &mut self,
        ctx: &Arc<Ctx>,
        turns: &Arc<Turns>,
        head: Head<'_>,
        prompt: u64,
        context: u64,
    ) -> bool {
        if context > 0 {
            self.context = context;
        }
        if std::mem::replace(&mut self.refused, true) || self.context == 0 {
            return false;
        }
        let sent = |t: &[Value]| {
            let from = last_marker(t);
            let note = from.map_or(0, |i| chars_of(&t[i]) + kept_question(t, i).map_or(0, |q| chars_of(&t[q])));
            head.chars() + note + t[from.map_or(0, |i| i + 1)..].iter().map(chars_of).sum::<usize>()
        };
        // how many characters a token has in this chat, now that the engine has counted it
        let per_token = if prompt > 0 { turns.read(sent) as f64 / prompt as f64 } else { CHARS_PER_TOKEN };
        let summarized = match turns.read(|t| boundary(t, self.context)) {
            // the engine refused the whole chat a moment ago: it is not asked about it again
            Some(plan) => self.summarize(ctx, turns, head, plan, false).await,
            None => false,
        };
        let room = (self.context as f64 * AFTER_REFUSAL * per_token) as usize;
        let all = turns.read(sent);
        let cut = all > room && cut_to_fit(&ctx.app, turns, all, room, head.agent.is_some_and(Agent::reads));
        turns.flush();
        !ctx.cancel.is_cancelled() && (summarized || cut)
    }

    async fn summarize(&mut self, ctx: &Arc<Ctx>, turns: &Arc<Turns>, head: Head<'_>, plan: Plan, whole: bool) -> bool {
        let used = turns.read(|t| used_now(t, head.chars()));
        let how = summarize(ctx, turns, head, plan, self.context, whole).await;
        self.failed = (how == Summary::Failed).then_some(used);
        how == Summary::Added
    }
}

/// Put `cut` in the place of a result, with the way to the rest: a file, a search or a list is asked for again; what a
/// command or a subagent said cannot be had again, so it is kept (`full`).
fn put_cut(app: &App, chat: &str, t: &mut Value, text: &str, cut: &str) {
    let kind = match () {
        _ if t["command"].is_string() => Some("run"),
        _ if t["steps"].is_array() => Some("task"),
        _ => None,
    };
    if let (Some(kind), true) = (kind, t["full"].is_null()) {
        match app.outputs.save(chat, kind, text) {
            Ok(name) => t["full"] = json!(name),
            Err(e) => eprintln!("basalt-agent: a shortened result was not kept: {e}"),
        }
    }
    let rest = match (t["full"].as_str(), kind) {
        (Some(name), _) => format!("read {name} for all of it"),
        (None, None) => "call the tool again for the rest".into(),
        (None, Some(_)) => "the rest is not kept".into(),
    };
    t["content"] = json!(format!("{cut}\n[shortened to save context; {rest}]"));
    t["compacted"] = json!(true);
}

/// Shorten long tool results from before the latest question (a loaded skill stays whole), once, when the last round used more than SHORTEN_AT of
/// the context. Everything after the cut point is sent as before, so the server's cache holds from the next round on.
pub fn shorten(app: &App, turns: &Arc<Turns>, max_context: u64) -> usize {
    // turns before a summary are not sent, and the count from before it no longer holds
    let from = turns.read(|t| last_marker(t).map_or(0, |i| i + 1));
    if max_context == 0 || (turns.read(|t| used_tokens(&t[from..])) as f64) < SHORTEN_AT * max_context as f64 {
        return 0;
    }
    let last_user = turns.read(|t| t.iter().rposition(|x| x["role"] == "user")).unwrap_or(0);
    let chat = turns.chat();
    let mut n = 0;
    turns.each(|i, t| {
        if i < from || i >= last_user || t["role"] != "tool" || t["compacted"] == true || t["skill"].is_string() {
            return false;
        }
        let text = t["content"].as_str().unwrap_or("").to_string();
        // a picture's result is one short line; what goes is the picture, which the step on screen keeps
        if t["image"].as_str().is_some_and(|i| !i.is_empty()) {
            t["content"] = json!(format!(
                "{}\n[picture removed to save context; call view_image again to see it]",
                text.replacen("attached below", "shown earlier", 1)
            ));
            t["compacted"] = json!(true);
        } else {
            if text.chars().count() <= KEEP_CHARS * 2 {
                return false;
            }
            let head: String = text.chars().take(KEEP_CHARS).collect();
            put_cut(app, &chat, t, &text, &head);
        }
        n += 1;
        true
    });
    n
}

/// Cut the longest results and attached files of the next request, the newest included, until its `all` bytes are `room`.
/// A model that cannot read (`reads`) keeps its files whole. Answers whether any was long enough to cut.
fn cut_to_fit(app: &App, turns: &Arc<Turns>, all: usize, room: usize, reads: bool) -> bool {
    let (from, kept) = turns.read(|t| {
        let marker = last_marker(t);
        (marker.map_or(0, |i| i + 1), marker.and_then(|i| kept_question(t, i)))
    });
    let sent = |i: usize| i >= from || Some(i) == kept;
    let len = |t: &Value| t["content"].as_str().map_or(0, str::len);
    let sizes: Vec<usize> = turns.read(|t| {
        let mut out = Vec::new();
        for (_, t) in t.iter().enumerate().filter(|(i, _)| sent(*i)) {
            if t["role"] == "tool" {
                out.push(len(t));
            } else if reads {
                out.extend(t["files"].as_array().into_iter().flatten().map(attached::len));
            }
        }
        out
    });
    let fixed = all.saturating_sub(sizes.iter().sum());
    let limit = size::level(&sizes, room.saturating_sub(fixed)).max(SHORTEST_RESULT);
    let chat = turns.chat();
    let mut any = false;
    turns.each(|i, t| {
        let cut = if !sent(i) {
            false
        } else if t["role"] != "tool" {
            reads && attached::cut_all(app, &chat, t, limit)
        } else if len(t) > limit + 200 {
            // the line about the rest takes some room too
            let text = t["content"].as_str().unwrap_or("").to_string();
            put_cut(app, &chat, t, &text, &crate::work::output::clip(&text, limit, None));
            true
        } else {
            false
        };
        any |= cut;
        cut
    });
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loop_tests::rig;

    #[tokio::test]
    async fn a_context_the_app_did_not_know_is_asked_of_the_manager() {
        let r = rig(vec![]).await;
        let mut room = Room::new(0);
        room.make(&r.ctx, &r.turns, Head { agent: None, state: None }).await;
        assert_eq!(room.context, 131_072);
    }

    #[tokio::test]
    async fn a_failed_summary_is_tried_again_once_the_chat_has_grown() {
        let mut r = rig(vec![]).await;
        let mut model = r.ctx.model.clone();
        model.max_context = 4000;
        r.ctx = Ctx::new(r.app.clone(), model, Default::default());
        r.turns.truncate(0);
        for i in 0..5 {
            let text = format!("FAIL-SUMMARY {}", "word ".repeat(250));
            r.turns.push(json!({"role": "user", "content": text}));
            r.turns
                .push(json!({"role": "assistant", "content": text, "usage": {"prompt": 3450 + i, "completion": 10}}));
        }
        let head = Head { agent: None, state: None };
        let mut room = Room::new(4000);
        let asked = || r.script.lock().unwrap().1.len();
        assert!(!room.make(&r.ctx, &r.turns, head).await);
        let first = asked();
        assert!(first > 0);
        assert!(!room.make(&r.ctx, &r.turns, head).await);
        assert_eq!(asked(), first, "not again at the same size");
        r.turns.edit(9, |t| t["usage"]["prompt"] = json!(3700));
        assert!(!room.make(&r.ctx, &r.turns, head).await);
        assert!(asked() > first, "again after it grew");
    }
}
