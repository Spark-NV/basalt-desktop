//! The servers that run: started when a chat first needs them, one for each folder, and started again when they end.
//! What a server offered last is kept, so that a chat is told of its tools while it starts. Follows opencode's
//! `core/src/mcp/connection.ts`, `lifecycle.ts` and `resilience.ts`.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use basalt_common::util::write_atomic;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::client::{Asker, Client, Fault, Start};
use super::config::Config;
use super::stdio::Prepare;
use super::tools::Tool;

const AGAIN: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(10));
/// A server that no chat used for this long is ended.
const IDLE: Duration = Duration::from_secs(30 * 60);

/// What a server offers.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub tools: Vec<Tool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// It has documents to read.
    #[serde(default)]
    pub resources: bool,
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
}

enum State {
    Off,
    Starting,
    Running(Arc<Client>, Arc<Listing>),
    Failed(String),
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
    file: PathBuf,
    home: PathBuf,
    kept: Mutex<BTreeMap<String, Listing>>,
    lines: Mutex<HashMap<Key, Arc<Line>>>,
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
    /// `file` keeps what servers offered. One that cannot be read is written anew: every server is asked again anyway.
    pub fn new(file: PathBuf, home: PathBuf) -> Arc<Self> {
        let kept = std::fs::read(&file).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
        Arc::new(Servers { file, home, kept: Mutex::new(kept), lines: Mutex::default() })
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
            State::Off => (3, Status::Off),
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
        tokio::spawn(async move { this.open(want, now).await.map(|_| ()) }).await.map_err(|e| e.to_string())?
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

    async fn open(self: &Arc<Self>, want: Want, now: bool) -> Result<(Arc<Line>, Arc<Client>), String> {
        let line = self.line(want);
        let mut retry = line.retry.lock().await;
        match &*line.state.lock().unwrap() {
            State::Running(c, _) if !c.is_over() => return Ok((line.clone(), c.clone())),
            State::Failed(e) if !now && retry.at.is_some_and(|at| at > Instant::now()) => return Err(e.clone()),
            _ => {}
        }
        *line.state.lock().unwrap() = State::Starting;
        let want = &line.want;
        let config = want.config.filled(&self.home);
        let (name, dir, home) = (want.name.as_str(), want.dir.as_path(), self.home.as_path());
        let started = Client::connect(Start { name, config: &config, dir, home, prepare: want.prepare });
        let opened = async {
            let client = started.await?;
            // one whose tools cannot be read is of no use
            let tools = client.tools().await.map_err(|f| f.to_string())?;
            let (instructions, resources) = (client.instructions.clone(), client.has("resources"));
            Ok::<_, String>((Arc::new(client), Arc::new(Listing { tools, instructions, resources })))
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
                *line.state.lock().unwrap() = State::Failed(e.clone());
                Err(e)
            }
        }
    }

    async fn on<T>(
        self: &Arc<Self>,
        want: Want,
        what: &str,
        run: impl AsyncFnOnce(&Client) -> Result<T, Fault>,
    ) -> Result<T, String> {
        let name = want.name.clone();
        let this = self.clone();
        let opened = tokio::spawn(async move { this.open(want, false).await }).await.map_err(|e| e.to_string())?;
        let (line, client) = opened.map_err(|e| format!("MCP server \"{name}\" is not connected: {e}"))?;
        let _call = Call::on(&line);
        run(&client).await.map_err(|f| match f {
            // it is not sent again: what it does may be done
            Fault::Closed(why) => format!(
                "MCP server \"{name}\" lost its connection before {what} finished. It may already have run, and it was \
                 not sent again. {why}"
            ),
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
        self.on(want, tool, async |c| c.call(tool, args, asker).await).await
    }

    pub async fn resources(self: &Arc<Self>, want: Want) -> Result<(Vec<Value>, Vec<Value>), String> {
        self.on(want, "the list", async |c| c.resources().await).await
    }

    pub async fn read(self: &Arc<Self>, want: Want, uri: &str, asker: Arc<dyn Asker>) -> Result<Value, String> {
        self.on(want, "reading", async |c| c.read(uri, asker).await).await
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

/// Note what becomes of a running server: new tools, and its end.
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
                *state = State::Failed(client.why_over());
            }
            return;
        }
        // a list that cannot be read now leaves the last one
        let Ok(tools) = client.tools().await else { continue };
        let mut state = line.state.lock().unwrap();
        if mine(&state) {
            if let State::Running(_, listing) = &mut *state {
                *listing = Arc::new(Listing { tools, ..(**listing).clone() });
                servers.keep(&line.want.config, listing);
            }
        }
    }
}

#[cfg(all(test, unix))]
#[path = "servers_tests.rs"]
mod tests;
