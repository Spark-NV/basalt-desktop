//! A conversation's turns as the loop edits them, and the patches that tell the app what changed.
//!
//! A turn is one JSON object in the OpenAI message shape plus display fields (reasoning, stats, pending, ...), the same
//! shape the chat files hold. Edits mark the first turn they touched; a patch carries everything from there on, at
//! most every 30 ms while a reply streams.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use basalt_common::writing::Writing;
use serde_json::{json, Value};
use tokio::sync::broadcast;

use crate::queue::Queue;

pub const PATCH_EVERY: Duration = Duration::from_millis(30);

pub struct Turns {
    v: Mutex<Vec<Value>>,
    dirty: Mutex<Option<usize>>,
    scheduled: AtomicBool,
    /// Where patches go, and the chat they belong to. A subagent's are events of a chat of its own (`subagents`).
    emit: Option<(broadcast::Sender<Value>, String)>,
    /// A subagent's turns show their tool steps on the task turn of the chat they belong to: (that chat's turns, the turn).
    follow: Option<(Arc<Turns>, usize)>,
    /// The number of the last event this chat sent (turn patches and status changes), counted while the turns are
    /// locked: what a snapshot read under the same lock has seen is exactly the events up to its number. The app
    /// drops an event it has already seen and reads the chat again when one is missing.
    seq: AtomicU64,
    /// Whether a reply runs, as the last status event said.
    live: AtomicBool,
    /// What waits to join the turns. Locked after them.
    queue: Mutex<Queue>,
    /// Wakes who waits for the queue to change.
    requeued: tokio::sync::Notify,
    /// Counts the changes, for who looks now and then whether there were any.
    changes: AtomicU64,
    /// Locked after the turns.
    writing: Mutex<Files>,
}

/// The files being written.
#[derive(Default)]
struct Files {
    now: Writing,
    /// The pieces no event has carried yet.
    news: Writing,
    /// The turns that ended since the last event: no reader knows yet.
    gone: Vec<usize>,
}

/// How much of a step's result a task turn keeps for the screen: the full text stays with the subagent.
const STEP_TEXT: usize = 1500;
const STEP_OUTPUT: usize = 4000;

fn tail(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut cut = s.len() - max;
    while !s.is_char_boundary(cut) {
        cut += 1;
    }
    s[cut..].to_string()
}

fn head(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// The tool steps of a subagent's turns: each call with its result turn (null while it has none), as the chat draws steps.
pub fn steps_of(v: &[Value]) -> Vec<Value> {
    let mut results = HashMap::new();
    for r in v.iter().filter(|r| r["role"] == "tool") {
        results.entry(r["tool_call_id"].as_str()).or_insert(r);
    }
    let mut out = Vec::new();
    for t in v.iter().filter(|t| t["role"] == "assistant") {
        for c in t["tool_calls"].as_array().into_iter().flatten() {
            let res = results.get(&c["id"].as_str()).map(|r| {
                let mut s = json!({"role": "tool", "tool_call_id": r["tool_call_id"], "content": head(r["content"].as_str().unwrap_or(""), STEP_TEXT)});
                for k in ["note", "pending", "decided", "edit", "command", "exit"] {
                    if !r[k].is_null() {
                        s[k] = r[k].clone();
                    }
                }
                if let Some(o) = r["output"].as_str() {
                    s["output"] = json!(tail(o, STEP_OUTPUT));
                }
                s
            });
            out.push(json!({"call": {"id": c["id"], "type": "function", "function": c["function"]}, "res": res}));
        }
    }
    out
}

/// Whether the chat waits for the user: while a reply runs, an edit or a command of the latest question (or of a
/// subagent working on it); when none runs, a question of the model.
pub fn waiting(turns: &[Value], live: bool) -> bool {
    if !live {
        return !crate::ask::open(turns).is_empty();
    }
    let held = |t: &Value| t["pending"].is_object() && t["decided"].is_null();
    turns
        .iter()
        .rev()
        .take_while(|t| t["role"] != "user")
        .any(|t| held(t) || t["steps"].as_array().is_some_and(|s| s.iter().any(|s| held(&s["res"]))))
}

/// Whether nothing may start in the chat now: a reply runs, or a question of the model waits for its answer.
pub fn busy(turns: &[Value], live: bool) -> bool {
    live || !crate::ask::open(turns).is_empty()
}

/// How a reply ended.
pub struct End {
    /// It answered: what was sent for it meanwhile is next.
    pub goes_on: bool,
    /// It was stopped or broke off: the queue pauses.
    pub failed: bool,
    /// The user stopped it.
    pub stopped: bool,
}

impl Turns {
    pub fn new(initial: Vec<Value>, emit: Option<(broadcast::Sender<Value>, String)>) -> Arc<Self> {
        Arc::new(Turns {
            v: Mutex::new(initial),
            dirty: Mutex::new(None),
            scheduled: AtomicBool::new(false),
            emit,
            follow: None,
            seq: AtomicU64::new(0),
            live: AtomicBool::new(false),
            queue: Default::default(),
            requeued: Default::default(),
            changes: AtomicU64::new(0),
            writing: Default::default(),
        })
    }

    /// A subagent's turns: their tool steps appear on turn `at` of `parent`, as they happen.
    pub fn following(initial: Vec<Value>, parent: &Arc<Turns>, at: usize) -> Arc<Self> {
        let call = parent.read(|v| v[at]["tool_call_id"].as_str().unwrap_or("").to_string());
        let emit = parent.emit.as_ref().map(|(tx, chat)| (tx.clone(), crate::subagents::name(chat, &call)));
        // the steps, none so far, say that it works
        parent.edit(at, |t| t["steps"] = json!([]));
        Arc::new(Turns {
            v: Mutex::new(initial),
            dirty: Mutex::new(None),
            scheduled: AtomicBool::new(false),
            emit,
            follow: Some((parent.clone(), at)),
            seq: AtomicU64::new(0),
            live: AtomicBool::new(false),
            queue: Default::default(),
            requeued: Default::default(),
            changes: AtomicU64::new(0),
            writing: Default::default(),
        })
    }

    /// A subagent's steps are already mirrored on the parent chat.
    pub fn checkpoint(&self, app: &crate::app::App) -> Result<(), String> {
        if let Some((parent, _)) = &self.follow {
            return parent.checkpoint(app);
        }
        if let Some((_, id)) = &self.emit {
            let session = app.session(id).ok_or("This chat was deleted.")?;
            return app.save(&session);
        }
        Ok(())
    }

    /// The chat these turns belong to, a subagent's through its parent; empty in a test without one.
    pub fn chat(&self) -> String {
        match (&self.follow, &self.emit) {
            (Some((parent, _)), _) => parent.chat(),
            (None, Some((_, id))) => id.clone(),
            (None, None) => String::new(),
        }
    }

    /// How often the turns changed.
    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::SeqCst)
    }

    pub fn snapshot(&self) -> Vec<Value> {
        self.v.lock().unwrap().clone()
    }

    /// Run `f` on the turns without marking anything changed.
    pub fn read<T>(&self, f: impl FnOnce(&[Value]) -> T) -> T {
        f(&self.v.lock().unwrap())
    }

    /// Run `f` on the turns, and answer with the number of the last event sent up to this state: an event numbered
    /// above it is news to the reader, one at or below it is already in what `f` saw. `f` may take the chat's other
    /// locks (they are never held while waiting for the turns).
    pub fn observe<T>(&self, f: impl FnOnce(&[Value]) -> T) -> (T, u64) {
        let v = self.v.lock().unwrap();
        (f(&v), self.seq.load(Ordering::SeqCst))
    }

    /// Send `event` (its `type` and what is its own) as the chat's next one: with the chat, its number, and how the
    /// chat stands after it. The caller holds the turns, so a snapshot has seen it or has not, never half.
    fn send(&self, v: &[Value], mut event: Value) {
        let Some((tx, chat)) = &self.emit else { return };
        let live = self.live.load(Ordering::SeqCst);
        event["chat"] = json!(chat);
        if let Some((parent, _)) = &self.follow {
            event["of"] = json!(parent.chat());
        }
        event["seq"] = json!(self.seq.fetch_add(1, Ordering::SeqCst) + 1);
        event["streaming"] = json!(live);
        event["waiting"] = json!(waiting(v, live));
        let mut w = self.writing.lock().unwrap();
        w.gone.clear();
        if !w.now.is_empty() {
            event["writing"] = w.now.named();
        }
        let _ = tx.send(event);
    }

    /// Whether these are a chat's own turns, not a subagent's.
    pub fn is_chat(&self) -> bool {
        self.follow.is_none()
    }

    /// Send an event about something of the chat that is not in its turns.
    pub fn event(&self, event: Value) {
        let v = self.v.lock().unwrap();
        self.send(&v, event);
    }

    /// Change what a status event reports (`change`, under the same lock a snapshot takes) and send the event.
    pub fn status(&self, streaming: bool, stopped: bool, change: impl FnOnce()) {
        let v = self.v.lock().unwrap();
        change();
        self.live.store(streaming, Ordering::SeqCst);
        self.send(&v, json!({"type": "status", "stopped": stopped}));
    }

    /// Change what waits to join the turns, and tell the app how the queue stands.
    pub fn queue<T>(&self, change: impl FnOnce(&mut Queue) -> T) -> T {
        let v = self.v.lock().unwrap();
        let mut queue = self.queue.lock().unwrap();
        let done = change(&mut queue);
        self.send(&v, queue.view(busy(&v, self.live.load(Ordering::SeqCst))));
        self.requeued.notify_waiters();
        done
    }

    /// Run `f` on what waits, changing nothing.
    pub fn queued<T>(&self, f: impl FnOnce(&Queue) -> T) -> T {
        f(&self.queue.lock().unwrap())
    }

    /// Ends when a message of the user waits to join: what holds up a reply without need gives way to it.
    pub async fn message_waits(&self) {
        loop {
            let mut changed = std::pin::pin!(self.requeued.notified());
            changed.as_mut().enable();
            if self.queued(Queue::has_message) {
                return;
            }
            changed.await;
        }
    }

    /// End the reply. When it goes on and `more` says that something in the queue is still for it, nothing ends and
    /// this answers false: a message is either seen here or finds no reply running.
    pub fn finish(&self, end: End, more: impl FnOnce(&Queue) -> bool, change: impl FnOnce()) -> bool {
        let v = self.v.lock().unwrap();
        let mut queue = self.queue.lock().unwrap();
        if end.goes_on && more(&queue) {
            return false;
        }
        queue.paused |= end.failed && !queue.is_empty();
        change();
        self.live.store(false, Ordering::SeqCst);
        self.send(&v, json!({"type": "status", "stopped": end.stopped}));
        if !queue.is_empty() {
            self.send(&v, queue.view(busy(&v, false)));
        }
        true
    }

    /// Add a turn; answers its index.
    pub fn push(self: &Arc<Self>, t: Value) -> usize {
        let i = {
            let mut v = self.v.lock().unwrap();
            v.push(t);
            v.len() - 1
        };
        self.touch(i);
        i
    }

    /// A call that is over leaves no card behind: what turn `i` still waits for was not allowed.
    pub fn deny_waiting(self: &Arc<Self>, i: usize) {
        self.edit(i, |x| {
            if x["pending"].is_object() && x["decided"].is_null() {
                x["decided"] = json!("denied");
            }
        });
    }

    /// Change turn `i`.
    pub fn edit(self: &Arc<Self>, i: usize, f: impl FnOnce(&mut Value)) {
        {
            let mut v = self.v.lock().unwrap();
            if let Some(t) = v.get_mut(i) {
                f(t);
            }
        }
        self.touch(i);
    }

    /// Add pieces to the files turn `i` writes. They go out by themselves: with the turns, a long file would be sent
    /// again for every few words of it. What a subagent writes shows on its task.
    pub fn write(self: &Arc<Self>, i: usize, pieces: Vec<Value>) {
        if let Some((parent, at)) = &self.follow {
            return parent.write(*at, pieces);
        }
        if pieces.is_empty() {
            return;
        }
        // the turn starts over: its earlier files go first
        if self.writing.lock().unwrap().gone.contains(&i) {
            self.touch(i);
            self.flush();
        }
        {
            let _turns = self.v.lock().unwrap();
            let mut w = self.writing.lock().unwrap();
            w.now.grow(i, &pieces);
            w.news.join(i, pieces);
        }
        self.schedule();
    }

    /// Turn `i` writes no more. To be called in the edit that puts its calls or its end on the turn: the same event
    /// then takes the file away and shows what comes after it.
    pub fn written(&self, i: usize) {
        if let Some((parent, at)) = &self.follow {
            return parent.written(*at);
        }
        let mut w = self.writing.lock().unwrap();
        if w.now.end(i) {
            w.news.end(i);
            w.gone.push(i);
        }
    }

    /// The files being written, as a reader of the chat gets them; to be read inside `observe`.
    pub fn writing(&self) -> Value {
        self.writing.lock().unwrap().now.read()
    }

    /// Put a turn at `at`, before the one now there (the summary that stands for the turns before it).
    pub fn insert(self: &Arc<Self>, at: usize, t: Value) {
        {
            let mut v = self.v.lock().unwrap();
            let at = at.min(v.len());
            v.insert(at, t);
        }
        self.touch(at);
    }

    /// Drop every turn from `len` on.
    pub fn truncate(self: &Arc<Self>, len: usize) {
        self.v.lock().unwrap().truncate(len);
        self.touch(len);
    }

    /// Change every turn (compaction); marks the first one that did.
    pub fn each(self: &Arc<Self>, mut f: impl FnMut(usize, &mut Value) -> bool) {
        let mut first = None;
        for (i, t) in self.v.lock().unwrap().iter_mut().enumerate() {
            if f(i, t) && first.is_none() {
                first = Some(i);
            }
        }
        if let Some(i) = first {
            self.touch(i);
        }
    }

    fn touch(self: &Arc<Self>, i: usize) {
        self.changes.fetch_add(1, Ordering::SeqCst);
        if let Some((parent, at)) = &self.follow {
            self.mirror(parent, *at, i);
        }
        if self.emit.is_none() {
            return;
        }
        {
            let mut d = self.dirty.lock().unwrap();
            *d = Some(d.map_or(i, |x| x.min(i)));
        }
        self.schedule();
    }

    /// Show on turn `at` of `parent` what a change of turn `i` did to the steps. The task's turn goes out whole with
    /// every change of it, so the words of a reply, which come many times a second, leave it alone.
    fn mirror(&self, parent: &Arc<Turns>, at: usize, i: usize) {
        let (steps, retry) = {
            let v = self.v.lock().unwrap();
            let words = i + 1 == v.len() && v[i]["role"] == "assistant" && !v[i]["tool_calls"].is_array();
            let retry = v.last().map_or(Value::Null, |t| t["retry"].clone());
            let retry = if retry["waiting"] == true { retry } else { Value::Null };
            ((!words).then(|| json!(steps_of(&v))), retry)
        };
        let same = parent.read(|v| {
            v.get(at).is_none_or(|t| t["retry"] == retry && steps.as_ref().is_none_or(|steps| t["steps"] == *steps))
        });
        if same {
            return;
        }
        parent.edit(at, |t| {
            if let Some(steps) = steps {
                t["steps"] = steps;
            }
            // why the subagent waits shows on its step
            if !retry.is_null() {
                t["retry"] = retry;
            } else if let Some(o) = t.as_object_mut() {
                o.remove("retry");
            }
        });
    }

    fn schedule(self: &Arc<Self>) {
        if self.emit.is_none() {
            return;
        }
        if !self.scheduled.swap(true, Ordering::SeqCst) {
            let me = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep(PATCH_EVERY).await;
                me.flush();
            });
        }
    }

    /// Send the pending patch now.
    pub fn flush(&self) {
        self.scheduled.store(false, Ordering::SeqCst);
        let v = self.v.lock().unwrap();
        if let Some(from) = self.dirty.lock().unwrap().take() {
            let from = from.min(v.len());
            self.send(&v, json!({"type": "turns", "from": from, "len": v.len(), "turns": &v[from..]}));
        }
        let news = std::mem::take(&mut self.writing.lock().unwrap().news);
        for (turn, calls) in news.turns() {
            self.send(&v, json!({"type": "writing", "turn": turn, "calls": calls}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_subagents_words_go_to_its_own_reader_and_only_its_steps_to_the_chat() {
        let (tx, mut rx) = broadcast::channel(64);
        let task = json!({"role": "tool", "tool_call_id": "t", "content": ""});
        let parent = Turns::new(vec![task], Some((tx, "c".into())));
        let sub = Turns::following(vec![json!({"role": "user", "content": "look"})], &parent, 0);
        assert_eq!(parent.snapshot()[0]["steps"], json!([]));
        let m = sub.push(json!({"role": "assistant", "content": ""}));
        parent.flush();
        let before = parent.changes();
        for _ in 0..50 {
            sub.edit(m, |t| t["content"] = json!("more words"));
        }
        assert_eq!(parent.changes(), before, "words change nothing in the chat");
        let call = json!([{"id": "r", "function": {"name": "read", "arguments": "{}"}}]);
        sub.edit(m, |t| t["tool_calls"] = call);
        sub.push(json!({"role": "tool", "tool_call_id": "r", "content": "text"}));
        assert_eq!(parent.snapshot()[0]["steps"][0]["res"]["content"], "text");
        sub.flush();
        let own = std::iter::from_fn(|| rx.try_recv().ok()).find(|e| e["chat"] == "c/t").unwrap();
        assert_eq!(
            (&own["of"], &own["type"], own["turns"].as_array().unwrap().len()),
            (&json!("c"), &json!("turns"), 2)
        );
    }

    #[tokio::test]
    async fn patches_start_at_the_first_changed_turn_and_cut_to_length() {
        let (tx, mut rx) = broadcast::channel(16);
        let t = Turns::new(vec![json!({"role": "user", "content": "a"})], Some((tx, "c".into())));
        let i = t.push(json!({"role": "assistant", "content": ""}));
        t.edit(i, |m| m["content"] = json!("hi"));
        let p = rx.recv().await.unwrap();
        assert_eq!((p["from"].as_u64(), p["len"].as_u64()), (Some(1), Some(2)));
        assert_eq!(p["turns"][0]["content"], "hi");
        t.truncate(1);
        let p = rx.recv().await.unwrap();
        assert_eq!(
            (p["from"].as_u64(), p["len"].as_u64(), p["turns"].as_array().unwrap().len()),
            (Some(1), Some(1), 0)
        );
    }
    #[tokio::test]
    async fn every_event_has_the_next_number_and_a_read_says_where_they_stand() {
        let (tx, mut rx) = broadcast::channel(16);
        let t = Turns::new(vec![], Some((tx, "c".into())));
        assert_eq!(t.observe(|v| v.len()), (0, 0));
        let i = t.push(json!({"role": "assistant", "content": "a"}));
        t.flush();
        let running = std::sync::Mutex::new(false);
        t.status(true, false, || *running.lock().unwrap() = true);
        t.edit(i, |m| m["content"] = json!("ab"));
        // the read sees the edit, which no event has carried yet, and the two events sent so far
        assert_eq!(t.observe(|v| (v[0]["content"].clone(), *running.lock().unwrap())), ((json!("ab"), true), 2));
        t.flush();
        t.status(false, true, || *running.lock().unwrap() = false);
        let seen: Vec<_> = (0..4).map(|_| rx.try_recv().unwrap()).collect();
        let order: Vec<_> = seen.iter().map(|e| (e["type"].as_str().unwrap(), e["seq"].as_u64().unwrap())).collect();
        assert_eq!(order, [("turns", 1), ("status", 2), ("turns", 3), ("status", 4)]);
        assert_eq!((seen[1]["streaming"].clone(), seen[3]["stopped"].clone()), (json!(true), json!(true)));
    }
}
