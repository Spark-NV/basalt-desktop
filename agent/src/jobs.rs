//! The commands of every chat. A command runs beside the reply that asked for it: the reply waits for a while, then the
//! command goes on in the background and its end reaches the model as a notice. It ends by itself, at its time limit,
//! when the user or the model stops it, with its chat, and with the Agent.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Notify;
use tokio::time::{sleep_until, Instant};
use tokio_util::sync::CancellationToken;

use crate::app::App;
use crate::outputs::PREFIX;
use crate::runloop::Ctx;
use crate::settings::Settings;
use crate::turns::Turns;
use crate::work::offline::NOTE;
use crate::work::output::{File, Output};
use crate::work::process::{end_left, Life, Process};

/// How many commands one chat may start in the background at once.
const BACKGROUND_MAX: usize = 8;
/// How long a command that starts in the background is watched first: one that fails at once says so in the result, and
/// a server has said its address.
const FIRST_LOOK: Duration = Duration::from_secs(3);
/// How often the window hears about new output, of a command the reply waits for and of one in the background.
const LIVE_EVERY: Duration = Duration::from_millis(100);
const SHOW_EVERY: Duration = Duration::from_millis(250);
/// How much of a waited command's output its step shows.
const LIVE_MAX: usize = 32 << 10;
/// The last lines in a notice and in the list of commands: a small context has to hold them.
const NOTICE: (usize, usize) = (20, 2000);
const LISTED: (usize, usize) = (3, 300);
/// The last lines the window shows of a command in the background.
const SHOWN: (usize, usize) = (12, 2000);
/// How long the model may wait for a command in one call.
const WAIT: (u64, u64) = (60, 600);

/// What a notice starts with: it reaches the model as a message in the user's place.
const NOT_THE_USER: &str = "[Not from the user]";
/// The note on a step whose command goes on. `orphaned` knows a step by it.
const ASIDE: &str = "in the background";

/// Why a command ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    Itself,
    User,
    Model,
    Limit,
    /// Its chat is gone, or the part of it that started the command, or the Agent closes: nobody is told.
    Gone,
}

#[derive(Default)]
struct State {
    background: bool,
    /// Whoever stopped it first.
    stopped: Option<Why>,
    /// Calls of the model that wait for its end: their results tell it, so no notice does.
    waited: usize,
    /// How long it ran, once it ended.
    ran: Option<Duration>,
}

pub struct Job {
    n: u64,
    chat: String,
    /// The tool call that started it.
    call: String,
    command: String,
    began: Instant,
    /// Milliseconds since the epoch, for the window's clock.
    started: u64,
    limit: Option<Limit>,
    process: Process,
    /// The name of its output, once that has a file: `run-3`. It is what the model and the user call the command by.
    name: Arc<OnceLock<String>>,
    state: Mutex<State>,
    /// The window's list has to change.
    changed: Notify,
    /// The user wants the reply to go on without it.
    aside: Notify,
    /// It ended, and everybody was told.
    over: CancellationToken,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Limit {
    after: Duration,
    /// From the settings, not from the call.
    default: bool,
}

/// What a command of an Agent that crashed is found by.
#[derive(Serialize, Deserialize, Clone)]
struct Record {
    pid: u32,
    start: u64,
    mark: String,
}

pub struct Jobs {
    file: PathBuf,
    /// The start of every mark of this Agent.
    run: String,
    count: AtomicU64,
    list: Mutex<Vec<Arc<Job>>>,
    showing: Mutex<()>,
    /// What an earlier Agent left, until it is ended.
    left: Mutex<Vec<Record>>,
}

impl File for crate::outputs::Output {
    fn append(&mut self, piece: &str) {
        crate::outputs::Output::append(self, piece);
    }
}

/// A time as people say it: "30 s", "10 min", "2 h".
fn spoken(d: Duration) -> String {
    match d.as_secs() {
        s if s >= 3600 && s % 3600 == 0 => format!("{} h", s / 3600),
        s if s >= 60 && s % 60 == 0 => format!("{} min", s / 60),
        s => format!("{s} s"),
    }
}

/// A short line for a finished command: the test count when its output reports one ("12 passed"), else how it ended.
fn summary(output: &str, exit: Option<i32>, why: Why) -> String {
    let passed = last_count(output, "passed");
    let failed = last_count(output, "failed").filter(|n| *n > 0);
    match (why, passed, failed, exit) {
        (Why::Limit, ..) => "stopped at the time limit".into(),
        (Why::User | Why::Model | Why::Gone, ..) => "stopped".into(),
        (_, _, Some(f), _) => format!("{f} failed"),
        (_, Some(p), None, Some(0)) => format!("{p} passed"),
        (.., Some(c)) => format!("exit {c}"),
        _ => "ended by a signal".into(),
    }
}

/// The number before the last `word` in `text` ("12 passed;" in cargo, "Tests: 3 passed" in jest, "5 passed" in pytest).
/// A number that belongs to the word before it is no count: "part 40 failed".
fn last_count(text: &str, word: &str) -> Option<u64> {
    let at = text.rmatch_indices(word).find_map(|(i, _)| {
        let before = text[..i].trim_end();
        let digits: String = before.chars().rev().take_while(char::is_ascii_digit).collect();
        let line = before[..before.len() - digits.len()].rsplit('\n').next().unwrap_or_default();
        let named = line.split_whitespace().next_back().is_some_and(|w| {
            line.ends_with(char::is_whitespace)
                && w.ends_with(char::is_alphanumeric)
                && !w.eq_ignore_ascii_case("tests")
        });
        (!digits.is_empty() && before.len() < i && !named).then(|| digits.chars().rev().collect::<String>())
    })?;
    at.parse().ok()
}

/// The command on one line, short.
fn title(command: &str) -> String {
    let line = command.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(120) {
        Some((cut, _)) => format!("{}\u{2026}", &line[..cut]),
        None => line,
    }
}

impl Job {
    /// What the model and the user call it by; empty until it has a name.
    pub fn name(&self) -> &str {
        self.name.get().map_or("", String::as_str)
    }

    fn running(&self) -> bool {
        self.state.lock().unwrap().ran.is_none()
    }

    fn output<T>(&self, f: impl FnOnce(&Output) -> T) -> T {
        f(&self.process.output.lock().unwrap())
    }

    /// The time limit that counts now. A command that serves pages on this computer goes on past the limit of the
    /// settings: the user may be looking at them.
    fn limit(&self) -> Option<Limit> {
        self.limit.filter(|l| !l.default || self.output(|o| o.url.is_none()))
    }

    async fn stop(&self, why: Why) {
        self.state.lock().unwrap().stopped.get_or_insert(why);
        self.changed.notify_one();
        self.process.stop().await;
    }

    fn why(&self) -> Why {
        self.state.lock().unwrap().stopped.unwrap_or(Why::Itself)
    }

    /// The shell's exit code. None when a signal ended it, or somebody stopped it: then a code says nothing.
    fn exit(&self) -> Option<i32> {
        match self.process.life() {
            Life::Over(exit) | Life::Leaves(exit) => exit.filter(|_| self.why() == Why::Itself),
            Life::Runs => None,
        }
    }

    /// How it ended, or how long it has run: the first line of what the model reads.
    fn how(&self) -> String {
        let ran = self.state.lock().unwrap().ran;
        let Some(ran) = ran else { return format!("running after {:.0} s", self.began.elapsed().as_secs_f64()) };
        let end = match (self.why(), self.exit()) {
            (Why::Itself, Some(c)) => format!("exit {c}"),
            (Why::Itself, None) => "ended by a signal".into(),
            (Why::Limit, _) => "stopped at the time limit".into(),
            (Why::Model, _) => "stopped".into(),
            (Why::User | Why::Gone, _) => "stopped by the user".into(),
        };
        format!("{end} after {:.1} s", ran.as_secs_f64())
    }

    /// The output in at most `max` bytes, with the name of its file where something is left out.
    fn printed(&self, max: usize) -> String {
        let full = self.name.get().map(|n| format!("{PREFIX}{n}"));
        self.output(|o| o.text(max, full.as_deref()))
    }

    /// What the model reads of it, and the note on its step.
    fn told(&self, max: usize) -> (String, String) {
        let out = self.printed(max);
        let note = match self.running() {
            true => "still running".into(),
            false => summary(&out, self.exit(), self.why()),
        };
        let mut text = format!("{}\n{out}", self.how());
        if self.process.offline && !self.running() && self.exit() != Some(0) {
            text = format!("{}\n{NOTE}", text.trim_end());
        }
        (text, note)
    }

    /// As the window lists it.
    fn view(&self) -> Value {
        let stopping = self.state.lock().unwrap().stopped.is_some();
        let (tail, url, bytes) = self.output(|o| (o.last(SHOWN.0, SHOWN.1), o.url.clone(), o.bytes()));
        json!({"id": self.name(), "command": self.command, "started": self.started, "tail": tail, "url": url,
               "bytes": bytes, "limit": self.limit().map(|l| l.after.as_secs()), "stopping": stopping})
    }

    /// Whoever waits for it is told by the result of the call.
    async fn tell_by_result(&self, wait: impl std::future::Future<Output = ()>) {
        self.state.lock().unwrap().waited += 1;
        wait.await;
        self.state.lock().unwrap().waited -= 1;
    }
}

/// What a command is started with.
struct Ask<'a> {
    chat: &'a str,
    call: &'a str,
    dir: &'a Path,
    command: &'a str,
    /// More variables it gets.
    env: Vec<(String, String)>,
    limit: Option<Limit>,
    /// Longer output goes to a file.
    keep: usize,
}

impl Jobs {
    /// The registry, and the end of whatever an Agent that crashed left running.
    pub fn load(file: PathBuf) -> Arc<Self> {
        let left: Vec<Record> =
            std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let jobs = Arc::new(Jobs {
            file,
            run: basalt_common::util::random_token()[..24].to_string(),
            count: AtomicU64::new(1),
            list: Mutex::default(),
            showing: Mutex::default(),
            left: Mutex::new(left.clone()),
        });
        if !left.is_empty() {
            let me = jobs.clone();
            // a tree that ignores the polite signal takes its time: the app does not wait for it
            std::thread::spawn(move || {
                for r in left {
                    if end_left(r.pid, r.start, &r.mark) {
                        eprintln!("basalt-agent: ended a command an earlier run left (pid {})", r.pid);
                    }
                    me.left.lock().unwrap().retain(|l| l.mark != r.mark);
                    me.write();
                }
            });
        }
        jobs
    }

    /// Keep on the disk what runs. A list that cannot be written only matters after a crash.
    fn write(&self) {
        let list = self.list.lock().unwrap();
        let mut all = self.left.lock().unwrap().clone();
        all.extend(list.iter().map(|j| Record { pid: j.process.pid, start: j.process.start, mark: self.mark(j.n) }));
        let r = if all.is_empty() {
            match std::fs::remove_file(&self.file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            }
        } else {
            basalt_common::util::write_atomic(&self.file, json!(all).to_string().as_bytes())
        };
        if let Err(e) = r {
            eprintln!("basalt-agent: {}: {e}", self.file.display());
        }
    }

    fn mark(&self, n: u64) -> String {
        format!("{}-{n}", self.run)
    }

    fn all(&self) -> Vec<Arc<Job>> {
        self.list.lock().unwrap().clone()
    }

    /// The commands of `chat` that run in the background, the oldest first.
    fn background(&self, chat: &str) -> Vec<Arc<Job>> {
        let on = |j: &Arc<Job>| {
            let s = j.state.lock().unwrap();
            j.chat == chat && s.background && s.ran.is_none()
        };
        self.all().into_iter().filter(on).collect()
    }

    /// The list of a chat as the window shows it.
    pub fn view(&self, chat: &str) -> Vec<Value> {
        self.background(chat).iter().map(|j| j.view()).collect()
    }

    /// The same in short, for the list of chats.
    pub fn names(&self, chat: &str) -> Vec<Value> {
        self.background(chat).iter().map(|j| json!({"id": j.name(), "command": j.command})).collect()
    }

    fn show(&self, app: &App, chat: &str) {
        // each command reports for all of its chat: a list made earlier must not go out later
        let _one = self.showing.lock().unwrap();
        if let Some(s) = app.session(chat) {
            s.turns.event(json!({"type": "jobs", "jobs": self.view(chat)}));
        }
    }

    async fn start(&self, app: &Arc<App>, ask: Ask<'_>) -> Result<Arc<Job>, String> {
        let n = self.count.fetch_add(1, Ordering::Relaxed);
        let name = Arc::new(OnceLock::new());
        let (slot, a, chat) = (name.clone(), app.clone(), ask.chat.to_string());
        let open = move || -> Option<Box<dyn File>> {
            match a.outputs.open(&chat, "run") {
                Ok(o) => {
                    let _ = slot.set(o.name.trim_start_matches(PREFIX).to_string());
                    Some(Box::new(o))
                }
                // the command goes on: its start and end are in memory
                Err(e) => {
                    eprintln!("basalt-agent: {e}");
                    None
                }
            }
        };
        // as it is now, not when the question was sent
        let offline = app.settings.get().block_internet;
        let process = Process::start(
            ask.dir,
            ask.command,
            &self.mark(n),
            Output::new(ask.keep, Box::new(open)),
            offline,
            &ask.env,
        )
        .await?;
        let job = Arc::new(Job {
            n,
            chat: ask.chat.into(),
            call: ask.call.into(),
            command: ask.command.into(),
            began: Instant::now(),
            started: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64),
            limit: ask.limit,
            process,
            name,
            state: Mutex::default(),
            changed: Notify::new(),
            aside: Notify::new(),
            over: CancellationToken::new(),
        });
        self.list.lock().unwrap().push(job.clone());
        self.write();
        tokio::spawn(follow(app.clone(), job.clone()));
        Ok(job)
    }

    /// Let the command of turn `t` go on in the background. The step says so first, so an end that comes at once finds
    /// it. False when it ended before it could.
    fn put_aside(&self, app: &App, job: &Job, turns: &Arc<Turns>, t: usize) -> bool {
        job.process.output.lock().unwrap().save();
        // the disk is full: it needs a name all the same
        let _ = job.name.set(format!("job-{}", job.n));
        turns.edit(t, |x| {
            (x["job"], x["note"]) = (json!(job.name()), json!(ASIDE));
            x.as_object_mut().map(|o| o.remove("started"));
        });
        {
            let mut s = job.state.lock().unwrap();
            s.background = s.ran.is_none() && !matches!(job.process.life(), Life::Over(_));
            if !s.background {
                return false;
            }
        }
        self.show(app, &job.chat);
        true
    }

    /// What the user does with a command: stop it, or let the reply go on without it. It is named by its id, or by the
    /// call that waits for it.
    pub async fn act(&self, chat: &str, act: &Act) {
        let is = |j: &Job| match (act.id.as_deref(), act.call.as_deref()) {
            (Some(id), _) => j.name() == id,
            (None, Some(call)) => j.call == call,
            _ => false,
        };
        // one that just ended by itself is what the user wanted
        let Some(job) = self.all().into_iter().find(|j| j.chat == chat && j.running() && is(j)) else { return };
        match act.action {
            Action::Stop => job.stop(Why::User).await,
            Action::Background => job.aside.notify_one(),
        }
    }

    /// End the commands of a chat that `which` names, without a word to the model.
    async fn end(&self, which: impl Fn(&Job) -> bool) {
        let jobs: Vec<_> = self.all().into_iter().filter(|j| which(j)).collect();
        futures_util::future::join_all(jobs.iter().map(|j| async move {
            j.stop(Why::Gone).await;
            j.over.cancelled().await;
        }))
        .await;
    }

    /// The Agent closes. What a reply waits for ends with the reply.
    pub async fn close(&self) {
        self.end(|j| j.state.lock().unwrap().background).await;
    }

    /// The chat is deleted: its commands end, and what they printed goes.
    pub fn forget(app: &Arc<App>, chat: &str) {
        let (app, chat) = (app.clone(), chat.to_string());
        tokio::spawn(async move {
            app.jobs.end(|j| j.chat == chat).await;
            app.outputs.remove(&chat);
        });
    }

    /// The end of a chat was removed, to be answered anew: what it had started ends.
    pub fn keep_only(app: &Arc<App>, chat: &str, turns: &[Value]) {
        let there = |j: &Job| turns.iter().any(|t| t["role"] == "tool" && t["job"] == j.name());
        let gone: Vec<u64> = app.jobs.background(chat).iter().filter(|j| !there(j)).map(|j| j.n).collect();
        if !gone.is_empty() {
            let app = app.clone();
            tokio::spawn(async move { app.jobs.end(|j| gone.contains(&j.n)).await });
        }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Stop,
    Background,
}

#[derive(Deserialize)]
pub struct Act {
    id: Option<String>,
    call: Option<String>,
    action: Action,
}

/// Follow a command to its end: keep its time limit, tell the window what it prints, and the model how it ended.
async fn follow(app: Arc<App>, job: Arc<Job>) {
    let far = Duration::from_secs(365 * 86_400);
    let (mut next, mut new) = (Instant::now(), false);
    loop {
        let limit = job.limit().map(|l| job.began + l.after);
        let background = job.state.lock().unwrap().background;
        tokio::select! {
            biased;
            _ = job.process.wait(true) => break,
            _ = job.changed.notified() => (next, new) = (Instant::now(), true),
            _ = sleep_until(limit.unwrap_or(job.began + far)), if limit.is_some() => {
                // its address may have come with its last words
                if job.limit().is_some() {
                    job.stop(Why::Limit).await;
                }
            }
            _ = sleep_until(next), if new => {
                if background {
                    app.jobs.show(&app, &job.chat);
                }
                (next, new) = (Instant::now() + SHOW_EVERY, false);
            }
            _ = job.process.printed.notified(), if !new => new = true,
        }
    }
    let (background, waited) = {
        let mut s = job.state.lock().unwrap();
        s.ran = Some(job.began.elapsed());
        (s.background, s.waited > 0)
    };
    app.jobs.list.lock().unwrap().retain(|j| j.n != job.n);
    app.jobs.write();
    if background {
        app.jobs.show(&app, &job.chat);
        if job.why() != Why::Gone {
            tell(&app, &job, waited);
        }
    }
    job.over.cancel();
}

/// Write the end of a command that ran in the background on its step, and tell the model, unless the result of a call
/// does (`told`).
fn tell(app: &App, job: &Job, told: bool) {
    let Some(s) = app.session(&job.chat) else { return };
    let (out, (_, note)) = (job.printed(LIVE_MAX), job.told(LIVE_MAX));
    s.turns.each(|_, t| {
        let mine = t["role"] == "tool" && t["job"] == job.name();
        if mine {
            t["output"] = json!(out);
            t["exit"] = json!(job.exit());
            t["note"] = json!(note);
        }
        mine
    });
    let done = if told {
        app.save(&s)
    } else {
        let notice = json!({"role": "notice", "content": notice(job), "job": job.name(), "command": job.command,
                            "exit": job.exit(), "note": note});
        crate::queue::notice(app, &s, notice, job.why() != Why::User)
    };
    if let Err(e) = done {
        eprintln!("basalt-agent: {e}");
    }
}

/// The end of a command as the model reads it.
fn notice(job: &Job) -> String {
    let last = job.output(|o| o.last(NOTICE.0, NOTICE.1));
    let more = if job.output(Output::bytes) > last.len() + 2 {
        format!(" (all of it: read {PREFIX}{})", job.name())
    } else {
        String::new()
    };
    let last = if last.is_empty() { "It printed nothing.".into() } else { format!("Its last lines{more}:\n{last}") };
    format!("{NOT_THE_USER} The command {} ({}) is over: {}.\n{last}", job.name(), title(&job.command), job.how())
}

/// The time limit of a call: what it asked for, held to the longest allowed, or the user's. A command the model itself
/// starts in the background has none unless it asks for one.
fn limit(args: &Value, background: bool, st: &Settings) -> Option<Limit> {
    // models write numbers as text now and then
    let asked = args["timeout"].as_f64().or_else(|| args["timeout"].as_str()?.trim().parse().ok());
    if let Some(s) = asked.filter(|s| *s > 0.0) {
        let max = if st.command_timeout_max_s > 0 { st.command_timeout_max_s as f64 } else { f64::from(u32::MAX) };
        return Some(Limit { after: Duration::from_secs_f64(s.max(1.0).min(max)), default: false });
    }
    let user = (st.command_timeout_s > 0).then(|| Duration::from_secs(st.command_timeout_s));
    user.filter(|_| !background).map(|after| Limit { after, default: true })
}

/// Why a reply goes on without its command.
enum Aside {
    /// The call asked for it.
    Asked,
    After(Duration),
    User,
    /// The shell is done, and what it started goes on.
    Left(Option<i32>),
}

/// Run a command for tool turn `t` of `turns`. Its output shows there as it comes, and its end. Answers what the model
/// reads. `max` is how much of the output the model gets. In the chat itself a command can go to the
/// background; a subagent waits for its own.
pub async fn run(
    ctx: &Arc<Ctx>,
    dir: &Path,
    command: &str,
    args: &Value,
    turns: &Arc<Turns>,
    t: usize,
    max: usize,
) -> Result<String, String> {
    let (jobs, st, main) = (&ctx.app.jobs, &ctx.settings, turns.is_chat());
    let chat = turns.chat();
    let background = main && args["background"] == true;
    if background && jobs.background(&chat).len() >= BACKGROUND_MAX {
        return Err(format!("{BACKGROUND_MAX} commands run in the background already: stop one first (jobs)"));
    }
    if ctx.cancel.is_cancelled() {
        return Err("stopped by the user before it ran".into());
    }
    let call = turns.read(|v| v[t]["tool_call_id"].as_str().unwrap_or("").to_string());
    let limit = limit(args, background, st);
    let env = crate::plugins::shell(&ctx.app, dir, command, turns, t).await;
    let job = jobs.start(&ctx.app, Ask { chat: &chat, call: &call, dir, command, env, limit, keep: max }).await?;
    turns.edit(t, |x| x["started"] = json!(job.started));
    let after = match (background, st.background_after_s) {
        (true, _) => Some(FIRST_LOOK),
        (false, s) if s > 0 && main => Some(Duration::from_secs(s)),
        _ => None,
    };
    let mut live = tokio::time::interval(LIVE_EVERY);
    live.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut shown = 0;
    let aside = loop {
        tokio::select! {
            biased;
            _ = job.over.cancelled() => break None,
            _ = ctx.cancel.cancelled() => {
                job.stop(Why::User).await;
                job.over.cancelled().await;
                break None;
            }
            life = job.process.wait(false) => match life {
                Life::Leaves(exit) if main && job.why() == Why::Itself => break Some(Aside::Left(exit)),
                Life::Leaves(_) => {
                    job.stop(Why::Itself).await;
                    job.over.cancelled().await;
                    break None;
                }
                _ => {
                    job.over.cancelled().await;
                    break None;
                }
            },
            _ = job.aside.notified(), if main => break Some(Aside::User),
            _ = sleep_until(job.began + after.unwrap_or_default()), if after.is_some() => {
                break Some(if background { Aside::Asked } else { Aside::After(after.unwrap_or_default()) });
            }
            _ = live.tick() => {
                let (bytes, url) = job.output(|o| (o.bytes(), o.url.is_some()));
                if bytes != shown {
                    shown = bytes;
                    let out = job.output(|o| o.text(LIVE_MAX, None));
                    turns.edit(t, |x| x["output"] = json!(out));
                }
                if background && url {
                    break Some(Aside::Asked);
                }
            }
        }
    };
    if let Some(aside) = aside {
        if jobs.put_aside(&ctx.app, &job, turns, t) {
            return Ok(went_aside(&job, &aside, max));
        }
        job.over.cancelled().await;
    }
    let (text, note) = job.told(max);
    turns.edit(t, |x| {
        x["output"] = json!(job.printed(max));
        x["exit"] = json!(job.exit());
        x["note"] = json!(note);
        if let Some(o) = x.as_object_mut() {
            o.remove("job");
            o.remove("started");
            // the whole of it can be opened
            job.name.get().map(|name| o.insert("full".into(), json!(format!("{PREFIX}{name}"))));
        }
    });
    Ok(text)
}

/// What the model reads when its command goes on in the background.
fn went_aside(job: &Job, why: &Aside, max: usize) -> String {
    let name = job.name();
    let mut s = match why {
        Aside::Asked => format!("Runs in the background as {name}."),
        Aside::After(d) => format!("Still running after {}, so it goes on in the background as {name}.", spoken(*d)),
        Aside::User => format!("The user moved it to the background: it goes on as {name}."),
        Aside::Left(exit) => {
            let exit = exit.map_or("ended by a signal".into(), |c| format!("exit {c}"));
            format!("The shell is done ({exit}), and what it started goes on in the background as {name}.")
        }
    };
    if let Some(url) = job.output(|o| o.url.clone()) {
        s.push_str(&format!(" It answers at {url}."));
    }
    s.push_str(" A message comes when it ends: do not wait or poll for it.");
    if let Some(l) = job.limit() {
        s.push_str(&format!(" Its time limit is {}", spoken(l.after)));
        s.push_str(if l.default { "; start a server with background." } else { "." });
    }
    let out = job.printed(max);
    if out.trim().is_empty() {
        s.push_str("\nNo output yet.");
    } else {
        s.push_str(&format!("\nOutput so far:\n{out}"));
    }
    s
}

/// The `jobs` tool: look at the commands in the background, wait for one, or stop one. Answers what the model reads and
/// the note on the step.
pub async fn tool(ctx: &Arc<Ctx>, args: &Value, turns: &Arc<Turns>, max: usize) -> Result<(String, String), String> {
    let jobs = &ctx.app.jobs;
    let chat = turns.chat();
    let running = jobs.background(&chat);
    let id = args["id"].as_str().map(|s| s.trim().trim_start_matches(PREFIX)).filter(|s| !s.is_empty());
    let action = args["do"].as_str().unwrap_or("look");
    if running.is_empty() && id.is_none() {
        return Ok(("Nothing runs in the background.".into(), "nothing runs".into()));
    }
    let names = || running.iter().map(|j| j.name()).collect::<Vec<_>>().join(", ");
    let job = match id {
        Some(id) => match running.iter().find(|j| j.name() == id) {
            Some(j) => j,
            None => {
                let there = ctx.app.outputs.find(&chat, &format!("{PREFIX}{id}")).is_some_and(|f| f.is_ok());
                let all = if there { format!(" Read {PREFIX}{id} for what it printed.") } else { String::new() };
                return Ok((format!("{id} is not running.{all}"), "not running".into()));
            }
        },
        None if action == "look" => {
            let one = |j: &Arc<Job>| {
                let last = j.output(|o| o.last(LISTED.0, LISTED.1)).replace('\n', "\n  ");
                format!("{} {}: {}\n  {last}", j.name(), j.how(), title(&j.command))
            };
            let all: Vec<_> = running.iter().map(one).collect();
            return Ok((all.join("\n"), format!("{} running", running.len())));
        }
        None if running.len() == 1 => &running[0],
        None => return Err(format!("say which one with id: {}", names())),
    };
    match action {
        "look" => {}
        "stop" => {
            job.tell_by_result(async {
                job.stop(Why::Model).await;
                job.over.cancelled().await;
            })
            .await
        }
        "wait" => {
            let secs = args["seconds"].as_u64().unwrap_or(WAIT.0).clamp(1, WAIT.1);
            job.tell_by_result(async {
                tokio::select! {
                    _ = job.over.cancelled() => {}
                    _ = ctx.cancel.cancelled() => {}
                    // the user has something to say
                    _ = turns.message_waits() => {}
                    _ = tokio::time::sleep(Duration::from_secs(secs)) => {}
                }
            })
            .await
        }
        other => return Err(format!("do is look, wait or stop, not {other}")),
    }
    Ok(job.told(max))
}

/// A chat whose commands in the background are not its own (any more): it was read from the disk, and they ended with
/// the Agent that ran them, in whatever way that went; or it is a copy of another chat (`copy`), where they run. Their
/// steps say so, and so does a notice for the model.
pub fn orphaned(turns: &mut Vec<Value>, copy: bool) {
    let mut gone = Vec::new();
    for t in turns.iter_mut().filter(|t| t["role"] == "tool" && t["job"].is_string() && t["note"] == ASIDE) {
        t["note"] = json!(if copy { "in the other chat" } else { "ended with Basalt" });
        gone.push(format!("{} ({})", t["job"].as_str().unwrap_or(""), title(t["command"].as_str().unwrap_or(""))));
    }
    if gone.is_empty() {
        return;
    }
    let (list, what) = (gone.join(", "), if copy { "copied" } else { "closed" });
    let text = if copy {
        format!("{NOT_THE_USER} This chat is a copy. These commands run in the other chat, not here: {list}.")
    } else {
        format!("{NOT_THE_USER} Basalt was closed, and these commands ended with it: {list}. Start again what you still need.")
    };
    turns.push(json!({"role": "notice", "content": text, "note": what}));
}

/// The last `max` bytes of a file, from a whole line on, and the file's size.
pub fn end_of(file: &Path, max: usize) -> std::io::Result<(String, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(file)?;
    let size = f.metadata()?.len();
    let from = size.saturating_sub(max as u64);
    f.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    let line = if from == 0 { 0 } else { bytes.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1) };
    Ok((String::from_utf8_lossy(&bytes[line..]).into_owned(), size))
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
