//! What waits to reach the model of a chat: messages the user sent while a reply ran (or before a model was there),
//! and notices of the agent itself, such as the end of a command in the background.
//!
//! Every new message goes through here. A running reply takes what waits before its next round, never while a tool
//! runs; without one the chat is `due`, and the app starts a reply with the model of that moment. After Stop or an
//! error the queue is paused: nothing goes out until the user sends again. It is saved with the chat, and paused when
//! it is read back.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::app::{App, Sess};
use crate::runloop::{Ctx, Mode, Model, Think};
use crate::turns::Turns;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Waiting {
    pub id: String,
    /// The turn it becomes: `{"role": "user", "content", "files"}` or a notice of the agent.
    pub turn: Value,
    /// The model it was asked of, and how long that should think. A reply of another model does not take it.
    pub model: String,
    #[serde(skip)]
    think: Option<Think>,
    /// The chat template it is asked with.
    #[serde(skip)]
    template: Option<String>,
    /// The user is changing it: it does not go out meanwhile.
    #[serde(skip)]
    pub held: bool,
    /// The user wants it to go before the others, and alone.
    #[serde(skip)]
    now: bool,
    /// A notice that goes along with what is asked next, but is no reason to ask.
    #[serde(skip)]
    quiet: bool,
}

impl Waiting {
    pub fn new(turn: Value, model: String, think: Option<Think>) -> Self {
        let id = format!("q_{}", &basalt_common::util::random_token()[..12]);
        Waiting { id, turn, model, think, ..Default::default() }
    }

    pub fn with(self, template: Option<String>) -> Self {
        Waiting { template, ..self }
    }

    /// Whether a reply of `model` takes it. In the middle of a task it joins however long the model thinks; as a
    /// question of its own (`end`) it is asked the way it was sent.
    pub fn fits(&self, model: &Model, end: bool) -> bool {
        let same = self.think == model.think && self.template == model.template;
        (self.model.is_empty() || self.model == model.name) && (!end || self.notice() || same)
    }

    /// Its turn, asked in `mode` (Salty's messages have none).
    fn asked(self, mode: Mode) -> Value {
        let mut turn = self.turn;
        if !turn["mode"].is_null() {
            turn["mode"] = json!(mode);
        }
        turn
    }

    fn notice(&self) -> bool {
        self.turn["role"] == "notice"
    }

    /// As the app shows it: its files by name, kind and size, not what is in them.
    fn view(&self) -> Value {
        let files: Vec<Value> = self.turn["files"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| json!({"name": f["name"], "size": f["size"], "image": f["image"].is_string()}))
            .collect();
        json!({"id": self.id, "text": self.turn["content"], "files": files, "model": self.model, "held": self.held})
    }
}

/// What the user changes about a waiting message.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Change {
    pub text: Option<String>,
    /// What the new text starts on an MCP server.
    #[serde(skip)]
    pub skill: Value,
    held: Option<bool>,
    /// Its new place among the messages the user sees.
    at: Option<usize>,
    /// Send it now: before the others, and a paused queue goes on.
    pub now: bool,
}

pub const GONE: &str = "This message was already sent.";

#[derive(Default)]
pub struct Queue {
    items: Vec<Waiting>,
    pub paused: bool,
}

impl Queue {
    /// The queue of a saved chat: nothing of it goes out before the user says so.
    pub fn read_back(items: Vec<Waiting>) -> Self {
        Queue { paused: !items.is_empty(), items }
    }

    pub fn saved(&self) -> Vec<Waiting> {
        self.items.clone()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Whether the user sees something in it.
    pub fn shows(&self) -> bool {
        self.items.iter().any(|w| !w.notice())
    }

    /// The end of the chat was cut off: what the notices about commands of that part tell goes with it.
    pub fn cut_back(&mut self, kept: &[Value]) {
        self.items.retain(|w| !w.notice() || kept.iter().any(|t| !t["job"].is_null() && t["job"] == w.turn["job"]));
    }

    /// The turns that wait, for what a chat holds in all.
    pub fn turns(&self) -> impl Iterator<Item = &Value> {
        self.items.iter().map(|w| &w.turn)
    }

    /// A message of the user, last in line. One that sends again wants the chat to go on.
    fn push(&mut self, w: Waiting) {
        self.paused = false;
        self.items.push(w);
    }

    fn add(&mut self, w: Waiting, first: bool) {
        if first {
            self.first(w)
        } else {
            self.push(w)
        }
    }

    /// A message that goes before the others, and alone: "Send now", or the answer to a question of the model.
    fn first(&mut self, mut w: Waiting) {
        self.paused = false;
        w.now = true;
        self.items.insert(0, w);
    }

    /// A notice of the agent. It waits like a message, but does not end a pause; one that does not `wake` never starts
    /// a reply either.
    pub fn notice(&mut self, turn: Value, wakes: bool) {
        self.items.push(Waiting { quiet: !wakes, ..Waiting::new(turn, String::new(), None) });
    }

    pub fn change(&mut self, id: &str, c: Change) -> Result<(), String> {
        let i = self.items.iter().position(|w| w.id == id && !w.notice()).ok_or(GONE)?;
        let w = &mut self.items[i];
        if let Some(text) = &c.text {
            let text = text.trim();
            if text.is_empty() && w.turn["files"].as_array().is_none_or(Vec::is_empty) {
                return Err("Write a message, or delete it.".into());
            }
            w.turn["content"] = json!(text);
            w.turn["skill"] = c.skill;
        }
        w.held = c.held.unwrap_or(w.held);
        if c.now {
            let mut w = self.items.remove(i);
            w.held = false;
            self.first(w);
        } else if let Some(at) = c.at {
            let w = self.items.remove(i);
            // the place among the messages, which is all the user sees of the queue
            let mine = (0..self.items.len()).filter(|i| !self.items[*i].notice()).nth(at);
            self.items.insert(mine.unwrap_or(self.items.len()), w);
        }
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        let i = self.items.iter().position(|w| w.id == id && !w.notice()).ok_or(GONE)?;
        self.items.remove(i);
        Ok(())
    }

    /// Take what goes out next, in order: the one to send now alone, else everything that `fits` and is not held.
    pub fn take(&mut self, fits: impl Fn(&Waiting) -> bool) -> Vec<Waiting> {
        if self.paused {
            return Vec::new();
        }
        let goes = |w: &Waiting| !w.held && fits(w);
        if let Some(i) = self.items.iter().position(|w| w.now && goes(w)) {
            return vec![self.items.remove(i)];
        }
        let (go, stay) = std::mem::take(&mut self.items).into_iter().partition(goes);
        self.items = stay;
        go
    }

    /// Whether something is waiting that `fits` and asks for an answer.
    pub fn ready(&self, fits: impl Fn(&Waiting) -> bool) -> bool {
        !self.paused && self.items.iter().any(|w| !w.held && !w.quiet && fits(w))
    }

    /// Whether the user sent something that could go out.
    pub fn has_message(&self) -> bool {
        self.ready(|w| !w.notice())
    }

    /// The model to start a reply of, when something waits and the chat is not `busy` (`turns::busy`); empty when it was
    /// asked of none.
    pub fn due(&self, busy: bool) -> Option<&str> {
        if self.paused || busy {
            return None;
        }
        let asked = self.items.iter().filter(|w| !w.held && !w.quiet).map(|w| w.model.as_str());
        asked.clone().find(|m| !m.is_empty()).or(asked.clone().next())
    }

    /// The queue as the app shows it: the event, whose fields the chat carries too.
    pub fn view(&self, busy: bool) -> Value {
        let mine: Vec<Value> = self.items.iter().filter(|w| !w.notice()).map(Waiting::view).collect();
        json!({"type": "queue", "queue": mine, "paused": self.paused, "due": self.due(busy)})
    }
}

/// Before a round, and when a reply is done (`end`): what waits joins the conversation, each message a question of its
/// own. Answers whether any did.
pub fn join(ctx: &Ctx, turns: &Arc<Turns>, end: bool) -> Result<bool, String> {
    let fits = |w: &Waiting| w.fits(&ctx.model, end);
    if turns.queued(Queue::is_empty) || end && !turns.queued(|q| q.ready(fits)) {
        return Ok(false);
    }
    let joined = turns.queue(|q| q.take(fits));
    if joined.is_empty() {
        return Ok(false);
    }
    ctx.lap(turns);
    for w in joined {
        let mut turn = w.asked(ctx.mode());
        crate::addons::asked(&ctx.app, &turns.chat(), &mut turn);
        turns.push(turn);
    }
    ctx.asks();
    turns.flush();
    // saved at once: a message is in the queue or in the chat, never in both and never in none
    turns.checkpoint(&ctx.app)?;
    Ok(true)
}

/// Without a running reply: what waits becomes the end of the conversation, asked in `mode`, with `new` last or first.
/// Answers whether anything did; when the chat cannot be saved, everything is as it was and `new` is refused.
pub fn ask(app: &App, s: &Sess, new: Option<(Waiting, bool)>, mode: Mode) -> Result<bool, String> {
    let id = new.as_ref().map(|(w, _)| w.id.clone());
    let asked = s.turns.queue(|q| {
        if let Some((w, first)) = new {
            q.add(w, first);
        }
        q.take(|_| true)
    });
    if asked.is_empty() {
        return Ok(false);
    }
    let from = s.turns.read(<[Value]>::len);
    for w in &asked {
        let mut turn = w.clone().asked(mode);
        crate::addons::asked(app, &s.id, &mut turn);
        s.turns.push(turn);
    }
    s.turns.flush();
    if let Err(e) = app.save(s) {
        s.turns.truncate(from);
        s.turns.flush();
        s.turns.queue(|q| {
            q.items.splice(..0, asked.into_iter().filter(|w| Some(&w.id) != id.as_ref()));
            // nothing starts by itself while the chat cannot be saved
            q.paused = !q.items.is_empty();
        });
        return Err(e);
    }
    Ok(true)
}

/// Leave a message for the running reply, or for the model to come.
pub fn add(app: &App, s: &Sess, w: Waiting, first: bool) -> Result<(), String> {
    let id = w.id.clone();
    s.turns.queue(|q| q.add(w, first));
    app.save(s).inspect_err(|_| {
        s.turns.queue(|q| q.items.retain(|w| w.id != id));
    })
}

/// Tell the model of chat `s` something of the agent's own, such as the end of a command. It joins at the next step;
/// without a reply it makes the chat due when it `wakes`, and else goes along with the next question.
pub fn notice(app: &App, s: &Sess, turn: Value, wakes: bool) -> Result<(), String> {
    s.turns.queue(|q| q.notice(turn, wakes));
    app.save(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str) -> Waiting {
        Waiting::new(json!({"role": "user", "content": text}), "m".into(), None)
    }
    fn of(model: &'static str) -> impl Fn(&Waiting) -> bool {
        move |w| w.model.is_empty() || w.model == model
    }
    fn queue(texts: &[&str]) -> Queue {
        let mut q = Queue::default();
        texts.iter().for_each(|t| q.push(message(t)));
        q
    }
    fn texts(taken: Vec<Waiting>) -> Vec<String> {
        taken.iter().map(|w| w.turn["content"].as_str().unwrap().to_string()).collect()
    }
    fn seen(q: &Queue) -> Vec<String> {
        let v = q.view(true);
        v["queue"].as_array().unwrap().iter().map(|w| w["text"].as_str().unwrap().to_string()).collect()
    }
    fn id(q: &Queue, i: usize) -> String {
        q.items[i].id.clone()
    }

    #[test]
    fn everything_goes_in_order_except_what_is_being_changed() {
        let mut q = queue(&["one", "two", "three"]);
        let two = id(&q, 1);
        q.change(&two, Change { held: Some(true), ..Default::default() }).unwrap();
        assert_eq!(texts(q.take(of("m"))), ["one", "three"]);
        assert!(!q.ready(|_| true) && !q.is_empty());
        q.change(&two, Change { text: Some(" zwei ".into()), held: Some(false), ..Default::default() }).unwrap();
        assert!(q.ready(|_| true));
        assert_eq!(texts(q.take(of("m"))), ["zwei"]);
        assert_eq!(q.change(&two, Change::default()), Err(GONE.into()));
        assert_eq!(q.remove(&two), Err(GONE.into()));
    }

    #[test]
    fn send_now_goes_alone_and_ends_a_pause() {
        let mut q = queue(&["one", "two", "three"]);
        q.paused = true;
        assert!(q.take(|_| true).is_empty() && !q.ready(|_| true));
        let three = id(&q, 2);
        q.change(&three, Change { now: true, ..Default::default() }).unwrap();
        assert_eq!(seen(&q), ["three", "one", "two"]);
        assert_eq!(texts(q.take(of("m"))), ["three"]);
        assert_eq!(texts(q.take(of("m"))), ["one", "two"]);
    }

    #[test]
    fn a_message_moves_deletes_and_is_never_empty() {
        let mut q = queue(&["one", "two", "three"]);
        q.notice(json!({"role": "notice", "content": "ended"}), true);
        q.items.swap(0, 3);
        // the notice is not seen and does not count as a place
        assert_eq!(seen(&q), ["two", "three", "one"]);
        let one = id(&q, 3);
        q.change(&one, Change { at: Some(0), ..Default::default() }).unwrap();
        assert_eq!(seen(&q), ["one", "two", "three"]);
        q.change(&one, Change { at: Some(2), ..Default::default() }).unwrap();
        assert_eq!(seen(&q), ["two", "three", "one"]);
        assert!(q.change(&one, Change { text: Some("  ".into()), ..Default::default() }).is_err());
        q.remove(&one).unwrap();
        assert_eq!(seen(&q), ["two", "three"]);
        let hidden = id(&q, 0);
        assert!(q.remove(&hidden).is_err(), "a notice is not the user's to delete");
    }

    #[test]
    fn a_reply_takes_only_what_was_asked_of_its_model() {
        let mut q = queue(&["one"]);
        q.push(Waiting::new(json!({"role": "user", "content": "other"}), "n".into(), None));
        q.notice(json!({"role": "notice", "content": "ended"}), true);
        assert_eq!(texts(q.take(of("m"))), ["one", "ended"]);
        assert_eq!(texts(q.take(|_| true)), ["other"]);
    }

    #[test]
    fn a_quiet_notice_goes_along_but_starts_nothing() {
        let mut q = Queue::default();
        q.notice(json!({"role": "notice", "content": "stopped"}), false);
        assert!(!q.ready(|_| true) && q.due(false).is_none());
        q.push(message("one"));
        assert!(q.has_message() && q.due(false) == Some("m"));
        assert_eq!(texts(q.take(|_| true)), ["stopped", "one"]);
        q.notice(json!({"role": "notice", "content": "ended"}), true);
        assert_eq!((q.has_message(), q.due(false), q.due(true)), (false, Some(""), None));
        q.push(message("two"));
        assert_eq!(q.due(false), Some("m"), "the model a message was asked of counts, not the notice before it");
    }

    #[test]
    fn a_cut_chat_loses_the_notices_of_its_cut_part_only() {
        let mut q = queue(&["one"]);
        assert!(q.shows());
        q.remove(&id(&q, 0)).unwrap();
        for job in ["run-1", "run-2"] {
            q.notice(json!({"role": "notice", "content": job, "job": job}), false);
        }
        assert!(!q.shows() && !q.is_empty());
        q.cut_back(&[json!({"role": "user"}), json!({"role": "tool", "job": "run-1"})]);
        assert_eq!(texts(q.take(|_| true)), ["run-1"]);
    }

    #[test]
    fn the_app_sees_names_not_contents_and_a_saved_queue_waits() {
        let mut q = Queue::default();
        let files = json!([{"name": "a.png", "size": 3, "image": "data:image/png;base64,AAAA"}, {"name": "b.txt", "size": 2, "text": "hi"}]);
        q.push(Waiting::new(json!({"role": "user", "content": "look", "files": files}), "m".into(), None));
        let v = q.view(false);
        assert_eq!(
            v["queue"][0]["files"],
            json!([{"name": "a.png", "size": 3, "image": true}, {"name": "b.txt", "size": 2, "image": false}])
        );
        assert_eq!((&v["due"], &v["paused"]), (&json!("m"), &json!(false)));
        assert_eq!(q.view(true)["due"], Value::Null);
        let saved = serde_json::to_string(&q.saved()).unwrap();
        let back = Queue::read_back(serde_json::from_str(&saved).unwrap());
        assert_eq!(back.items[0].turn["files"], files);
        assert_eq!((back.paused, back.due(false)), (true, None));
        assert!(!Queue::read_back(vec![]).paused);
    }
}
