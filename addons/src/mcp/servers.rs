//! The servers that run: started when a chat first needs them, one for each folder, and started again when they end.
//! What a server offered last is kept, so that a chat is told of its tools while it starts. Follows opencode's
//! `core/src/mcp/connection.ts`, `lifecycle.ts` and `resilience.ts`.
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use basalt_common::util::write_atomic;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::client::{Asker, Client, Fault, Start};
use super::config::{Config, Reach, SignIn};
use super::oauth::{Login, Logins};
use super::prompts::Prompt;
use super::stdio::Prepare;
use super::tools::Tool;
use crate::skills::served::{self, File, Served};

const AGAIN: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(10));
/// A server that no chat used for this long is ended.
const IDLE: Duration = Duration::from_secs(30 * 60);

/// How much of the skills' files is kept in memory.
const FILES_KEPT: usize = 32 << 20;

/// For what is read while no call shows a question of the server.
struct Nobody;

impl Asker for Nobody {
    fn ask<'a>(&'a self, _: &'a str, _: &'a Value) -> BoxFuture<'a, Value> {
        Box::pin(async { json!({"action": "cancel"}) })
    }
}

/// What a server offers.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub tools: Vec<Tool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// It has documents to read.
    #[serde(default)]
    pub resources: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompts: Vec<Prompt>,
    /// As the server lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<Value>,
}

/// A server a chat wants.
#[derive(Clone)]
pub struct Want {
    pub name: String,
    pub config: Config,
    /// The folder it works in.
    pub dir: PathBuf,
    /// It has no network.
    pub offline: bool,
    /// Changes its command before it starts.
    pub prepare: Option<Prepare>,
}

/// How a server is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Off,
    Starting,
    Running,
    Failed(String),
    /// Only the user can go on, by signing in.
    SignIn(String),
}

enum State {
    Off,
    Starting,
    Running(Arc<Client>, Arc<Listing>),
    Failed(String),
    SignIn(String),
}

impl State {
    fn failed(f: &Fault) -> Self {
        match f {
            Fault::SignIn(why) => State::SignIn(why.clone()),
            f => State::Failed(f.to_string()),
        }
    }
}

/// After failures: how many, and when to try again.
#[derive(Default)]
struct Retry {
    failures: u32,
    at: Option<Instant>,
}

impl Retry {
    fn failed(&mut self) {
        let wait = AGAIN.0 * 2u32.saturating_pow(self.failures);
        self.failures += 1;
        self.at = Some(Instant::now() + wait.min(AGAIN.1));
    }
}

/// One server in one folder.
struct Line {
    want: Want,
    state: Mutex<State>,
    /// Held while it starts, so that it is started once.
    retry: tokio::sync::Mutex<Retry>,
    calls: AtomicUsize,
    used: Mutex<Instant>,
}

type Key = (String, PathBuf);

pub struct Servers {
    /// What one is called where the model or the user reads of it.
    kind: &'static str,
    file: PathBuf,
    home: PathBuf,
    kept: Mutex<BTreeMap<String, Listing>>,
    lines: Mutex<HashMap<Key, Arc<Line>>>,
    logins: Arc<Logins>,
    /// The sign-ins that wait for the browser, by the server's name.
    signing: Mutex<HashMap<String, Signing>>,
    /// The skills a server has without listing them, by its name: known until its lists change.
    confirmed: Mutex<HashMap<String, Vec<Value>>>,
    /// The files of skills that were read and checked, by server, address and digest.
    files: Mutex<HashMap<[String; 3], Arc<Vec<u8>>>>,
}

struct Signing {
    state: String,
    paste: Option<oneshot::Sender<reqwest::Url>>,
    stop: CancellationToken,
}

/// Names a config in the file of what servers offered.
fn mark(config: &Config) -> String {
    hex::encode(Sha256::digest(serde_json::to_vec(config).unwrap_or_default()))
}

/// Counts a call while it runs.
struct Call<'a>(&'a Line);

impl<'a> Call<'a> {
    fn on(line: &'a Line) -> Self {
        line.calls.fetch_add(1, Ordering::SeqCst);
        Call(line)
    }
}
impl Drop for Call<'_> {
    fn drop(&mut self) {
        *self.0.used.lock().unwrap() = Instant::now();
        self.0.calls.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Servers {
    /// `file` keeps what servers offered, and a file beside it their sign-ins. One that cannot be read is written anew:
    /// every server is asked again anyway.
    pub fn new(kind: &'static str, file: PathBuf, home: PathBuf) -> Arc<Self> {
        let kept = std::fs::read(&file).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        let logins = Logins::load(file.with_file_name("mcp-logins.json"));
        let (lines, signing, confirmed, files) = Default::default();
        Arc::new(Servers { kind, file, home, kept: Mutex::new(kept), lines, logins, signing, confirmed, files })
    }

    /// The folder of a chat without a project.
    pub fn home(&self) -> &Path {
        &self.home
    }

    fn find(&self, name: &str, dir: &Path) -> Option<Arc<Line>> {
        self.lines.lock().unwrap().get(&(name.to_owned(), dir.to_path_buf())).cloned()
    }

    /// How the server is doing: the best of it when it is there for several folders.
    pub fn status(&self, name: &str) -> Status {
        let lines: Vec<_> =
            self.lines.lock().unwrap().iter().filter(|(k, _)| k.0 == name).map(|(_, l)| l.clone()).collect();
        let states = lines.iter().map(|l| match &*l.state.lock().unwrap() {
            State::Off => (4, Status::Off),
            State::SignIn(e) => (3, Status::SignIn(e.clone())),
            State::Starting => (1, Status::Starting),
            State::Running(..) => (0, Status::Running),
            State::Failed(e) => (2, Status::Failed(e.clone())),
        });
        states.min_by_key(|s| s.0).map_or(Status::Off, |s| s.1)
    }

    /// What the server offers, or offered when it ran last; None when it never ran.
    pub fn listing(&self, name: &str, dir: &Path, config: &Config) -> Option<Arc<Listing>> {
        if let Some(line) = self.find(name, dir).filter(|l| l.want.config == *config) {
            if let State::Running(_, listing) = &*line.state.lock().unwrap() {
                return Some(listing.clone());
            }
        }
        self.kept.lock().unwrap().get(&mark(config)).cloned().map(Arc::new)
    }

    fn keep(&self, config: &Config, listing: &Listing) {
        let mut kept = self.kept.lock().unwrap();
        if kept.insert(mark(config), listing.clone()).as_ref() != Some(listing) {
            self.write(&kept);
        }
    }

    fn write(&self, kept: &BTreeMap<String, Listing>) {
        let written = serde_json::to_vec(kept).map_err(|e| e.to_string()).and_then(|t| write_atomic(&self.file, &t));
        if let Err(e) = written {
            eprintln!("basalt-agent: {e}");
        }
    }

    /// Forget what the servers other than `configs` offered.
    pub fn keep_only<'a>(&self, configs: impl Iterator<Item = &'a Config>) {
        let marks: Vec<String> = configs.map(mark).collect();
        let mut kept = self.kept.lock().unwrap();
        let before = kept.len();
        kept.retain(|m, _| marks.contains(m));
        if kept.len() != before {
            self.write(&kept);
        }
    }

    /// Start the server unless it runs; with `now`, also when it failed a moment ago. It goes on starting when the
    /// caller no longer waits.
    pub async fn start(self: &Arc<Self>, want: Want, now: bool) -> Result<(), String> {
        let this = self.clone();
        tokio::spawn(async move { this.open(want, now).await.map(|_| ()) })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|f| f.to_string())
    }

    fn line(&self, want: Want) -> Arc<Line> {
        let key = (want.name.clone(), want.dir.clone());
        let mut lines = self.lines.lock().unwrap();
        let idle = |l: &Line| l.calls.load(Ordering::SeqCst) == 0 && l.used.lock().unwrap().elapsed() > IDLE;
        // dropping a line ends its server
        lines.retain(|k, l| *k == key || !idle(l));
        let same = |l: &&Arc<Line>| l.want.config == want.config && l.want.offline == want.offline;
        if let Some(line) = lines.get(&key).filter(same) {
            *line.used.lock().unwrap() = Instant::now();
            return line.clone();
        }
        let line = Arc::new(Line {
            want,
            state: Mutex::new(State::Off),
            retry: Default::default(),
            calls: Default::default(),
            used: Mutex::new(Instant::now()),
        });
        lines.insert(key, line.clone());
        line
    }

    async fn open(self: &Arc<Self>, want: Want, now: bool) -> Result<(Arc<Line>, Arc<Client>), Fault> {
        let line = self.line(want);
        let mut retry = line.retry.lock().await;
        match &*line.state.lock().unwrap() {
            State::Running(c, _) if !c.is_over() => return Ok((line.clone(), c.clone())),
            State::SignIn(e) if !now => return Err(Fault::SignIn(e.clone())),
            State::Failed(e) if !now && retry.at.is_some_and(|at| at > Instant::now()) => {
                return Err(Fault::Other(e.clone()));
            }
            _ => {}
        }
        *line.state.lock().unwrap() = State::Starting;
        let want = &line.want;
        let config = want.config.filled(&self.home);
        let (name, dir, home) = (want.name.as_str(), want.dir.as_path(), self.home.as_path());
        let (prepare, logins) = (want.prepare, &self.logins);
        let started = Client::connect(Start { name, config: &config, dir, home, prepare, logins });
        let opened = async {
            if want.offline && config.is_elsewhere() {
                return Err(Fault::Other("It is on the internet, which is blocked for your models".into()));
            }
            let client = started.await?;
            let before = self.kept.lock().unwrap().get(&mark(&want.config)).cloned().unwrap_or_default();
            let listing = client.listing(&before).await?;
            Ok((Arc::new(client), Arc::new(listing)))
        };
        match opened.await {
            Ok((client, listing)) => {
                *retry = Retry::default();
                self.keep(&want.config, &listing);
                *line.state.lock().unwrap() = State::Running(client.clone(), listing);
                tokio::spawn(watch(Arc::downgrade(self), Arc::downgrade(&line), client.clone()));
                drop(retry);
                Ok((line, client))
            }
            Err(e) => {
                retry.failed();
                *line.state.lock().unwrap() = State::failed(&e);
                Err(e)
            }
        }
    }

    async fn on<T, F: Future<Output = Result<T, Fault>> + Send>(
        self: &Arc<Self>,
        want: Want,
        what: &str,
        run: impl Fn(Arc<Client>) -> F + Send,
    ) -> Result<T, String> {
        let (name, kind) = (want.name.clone(), self.kind);
        let open = async |now: bool| {
            let (this, want) = (self.clone(), want.clone());
            let opened = tokio::spawn(async move { this.open(want, now).await }).await.map_err(|e| e.to_string())?;
            opened.map_err(|f| match f {
                Fault::SignIn(_) => format!(
                    "MCP server \"{name}\" needs the user to sign in. Ask them to press Sign in on Basalt's Add-ons page."
                ),
                f => format!("{kind} \"{name}\" is not connected: {f}"),
            })
        };
        let (mut line, client) = open(false).await?;
        let mut done = {
            let _call = Call::on(&line);
            run(client).await
        };
        // the server forgot the connection, and did nothing with what it was sent
        if let Err(Fault::Expired) = done {
            let (new, client) = open(true).await?;
            line = new;
            let _call = Call::on(&line);
            done = run(client).await;
        }
        done.map_err(|f| match f {
            // it is not sent again: what it does may be done
            Fault::Closed(why) => format!(
                "{kind} \"{name}\" lost its connection before {what} finished. It may already have run, and it was \
                 not sent again. {why}"
            ),
            Fault::SignIn(_) => {
                format!("MCP server \"{name}\" needs the user to sign in again on Basalt's Add-ons page.")
            }
            f => f.to_string(),
        })
    }

    pub async fn call(
        self: &Arc<Self>,
        want: Want,
        tool: &str,
        args: &Value,
        asker: Arc<dyn Asker>,
    ) -> Result<Value, String> {
        let run = |c: Arc<Client>| {
            let asker = asker.clone();
            async move { c.call(tool, args, asker).await }
        };
        self.on(want, tool, run).await
    }

    /// Ask something that is not part of MCP, of a server that is Basalt's own.
    pub async fn own(self: &Arc<Self>, want: Want, method: &str, params: &Value) -> Result<Value, String> {
        self.on(want, method, |c| async move { c.own(method, params.clone()).await }).await
    }

    pub async fn resources(self: &Arc<Self>, want: Want) -> Result<(Vec<Value>, Vec<Value>), String> {
        self.on(want, "the list", |c| async move { c.resources().await }).await
    }

    pub async fn read(self: &Arc<Self>, want: Want, uri: &str, asker: Arc<dyn Asker>) -> Result<Value, String> {
        let run = |c: Arc<Client>| {
            let asker = asker.clone();
            async move { c.read(uri, asker).await }
        };
        self.on(want, "reading", run).await
    }

    /// The words of a prompt, for the arguments the user gave.
    pub async fn prompt(self: &Arc<Self>, want: Want, name: &str, args: &Value) -> Result<Value, String> {
        self.on(want, "the prompt", |c| async move { c.prompt(name, args, Arc::new(Nobody)).await }).await
    }

    /// The skills of a server, from what it offers and what it confirmed.
    pub fn skills(&self, name: &str, listing: &Listing) -> Vec<Served> {
        let confirmed = self.confirmed.lock().unwrap().get(name).cloned().unwrap_or_default();
        served::all(name, &listing.skills, &confirmed)
    }

    /// The skill at `uri` on a server, which is asked for it when it does not list it.
    pub async fn skill(self: &Arc<Self>, want: Want, uri: &str) -> Result<Served, String> {
        let (name, dir, config) = (want.name.clone(), want.dir.clone(), want.config.clone());
        let known = || {
            let listing = self.listing(&name, &dir, &config).unwrap_or_default();
            self.skills(&name, &listing).into_iter().find(|s| s.uri == uri)
        };
        if let Some(s) = known() {
            return Ok(s);
        }
        let entry = self.on(want, "the skill", |c| async move { c.skill(uri).await }).await?;
        self.confirmed.lock().unwrap().entry(name.clone()).or_default().push(entry);
        known().ok_or_else(|| format!("{uri} does not list its files, so they cannot be checked"))
    }

    /// A file of a skill, as the server listed it.
    pub async fn skill_file(self: &Arc<Self>, want: Want, file: &File) -> Result<Arc<Vec<u8>>, String> {
        let key = [want.name.clone(), file.uri.clone(), file.digest.clone()];
        if let Some(bytes) = self.files.lock().unwrap().get(&key) {
            return Ok(bytes.clone());
        }
        let bytes = Arc::new(file.check(&self.read(want, &file.uri, Arc::new(Nobody)).await?)?);
        let mut files = self.files.lock().unwrap();
        if files.values().map(|b| b.len()).sum::<usize>() + bytes.len() > FILES_KEPT {
            files.clear();
        }
        files.insert(key, bytes.clone());
        Ok(bytes)
    }

    /// Whether the user signed in to the server.
    pub fn is_signed_in(&self, name: &str) -> bool {
        self.logins.is_in(name)
    }

    /// Whether a sign-in to the server waits for the browser.
    pub fn is_signing(&self, name: &str) -> bool {
        self.signing.lock().unwrap().contains_key(name)
    }

    /// Begin to sign in to a server, and start it when the browser came back. Answers the address to open.
    pub async fn sign_in(self: &Arc<Self>, want: Want) -> Result<String, String> {
        if want.offline && want.config.is_elsewhere() {
            return Err("The internet is blocked. Allow it to sign in.".into());
        }
        let Reach::Remote { url, headers, oauth } = want.config.filled(&self.home).reach else {
            return Err("This server has no sign-in".into());
        };
        let url = reqwest::Url::parse(&url).map_err(|e| format!("{url} is not a web address: {e}"))?;
        let SignIn::With(settings) = oauth else { return Err("Its settings switch the sign-in off".into()) };
        // an earlier one that was not finished gives its port back
        self.leave(&want.name);
        let login = Login::new(self.logins.clone(), &want.name, &url, settings, super::web::headers(&headers)?);
        let begun = login.begin().await?;
        let (stop, name) = (CancellationToken::new(), want.name.clone());
        let signing = Signing { state: begun.state.clone(), paste: Some(begun.paste), stop: stop.clone() };
        if let Some(other) = self.signing.lock().unwrap().insert(name.clone(), signing) {
            other.stop.cancel();
        }
        let this = self.clone();
        tokio::spawn(async move {
            let done = tokio::select! {
                d = begun.waits.end() => d,
                () = stop.cancelled() => return,
            };
            {
                let mut all = this.signing.lock().unwrap();
                all.retain(|n, s| *n != name || s.state != begun.state);
            }
            match done {
                Ok(()) => {
                    // every folder's connection takes the new sign-in
                    this.stop(Some(&name)).await;
                    let _ = this.start(want, true).await;
                }
                Err(e) => *this.line(want).state.lock().unwrap() = State::SignIn(e),
            }
        });
        Ok(begun.url)
    }

    /// Give up a sign-in that waits.
    pub fn leave(&self, name: &str) {
        if let Some(s) = self.signing.lock().unwrap().remove(name) {
            s.stop.cancel();
        }
    }

    /// Finish a sign-in with the address the browser ended at. False when it belongs to none.
    pub fn came_back(&self, url: reqwest::Url, state: &str) -> bool {
        let mut all = self.signing.lock().unwrap();
        let paste = all.values_mut().find(|s| s.state == state).and_then(|s| s.paste.take());
        paste.is_some_and(|p| p.send(url).is_ok())
    }

    /// Forget the sign-in to a server, and end its connections.
    pub async fn sign_out(&self, name: &str) -> Result<(), String> {
        self.leave(name);
        self.logins.forget(name)?;
        self.stop(Some(name)).await;
        Ok(())
    }

    /// End the servers called `name`, or all of them, and wait until they are gone.
    pub async fn stop(&self, name: Option<&str>) {
        let gone: Vec<_> =
            self.lines.lock().unwrap().extract_if(|k, _| name.is_none_or(|n| n == k.0)).map(|(_, l)| l).collect();
        let running = gone.iter().filter_map(|l| match std::mem::replace(&mut *l.state.lock().unwrap(), State::Off) {
            State::Running(c, _) => Some(c),
            _ => None,
        });
        let running: Vec<_> = running.collect();
        futures_util::future::join_all(running.iter().map(|c| c.close())).await;
    }
}

/// Note what becomes of a running server: new lists, and its end.
async fn watch(servers: std::sync::Weak<Servers>, line: std::sync::Weak<Line>, client: Arc<Client>) {
    // only this task must not keep the server
    let (weak, over) = (Arc::downgrade(&client), client.ended());
    drop(client);
    loop {
        let Some(client) = weak.upgrade() else { return };
        let changes = client.changes();
        drop(client);
        let changed = tokio::select! {
            () = changes.notified() => true,
            () = over.cancelled() => false,
        };
        let (Some(servers), Some(line), Some(client)) = (servers.upgrade(), line.upgrade(), weak.upgrade()) else {
            return;
        };
        let mine = |s: &State| matches!(s, State::Running(c, _) if Arc::ptr_eq(c, &client));
        if !changed {
            // a new start waits until this is noted
            let mut retry = line.retry.lock().await;
            let mut state = line.state.lock().unwrap();
            if mine(&state) {
                retry.failed();
                *state = State::failed(&client.why_over());
            }
            return;
        }
        let before = match &*line.state.lock().unwrap() {
            State::Running(_, listing) => listing.clone(),
            _ => continue,
        };
        // a list that cannot be read now leaves the last one
        let Ok(new) = client.listing(&before).await else { continue };
        let mut state = line.state.lock().unwrap();
        if mine(&state) {
            if let State::Running(_, listing) = &mut *state {
                *listing = Arc::new(new);
                servers.keep(&line.want.config, listing);
                servers.confirmed.lock().unwrap().remove(&line.want.name);
            }
        }
    }
}

#[cfg(all(test, unix))]
#[path = "servers_tests.rs"]
mod tests;
