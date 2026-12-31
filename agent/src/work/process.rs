//! One command as processes: the user's shell, everything it starts, and what it prints. The whole tree can be ended,
//! and a command counts as running for as long as something it started runs, also after the shell itself is done
//! (`npm start &`).
//!
//! * Linux and macOS: the shell leads a session of its own, so its process group holds what it starts, and nothing in it
//!   finds a terminal to ask on. What leaves the group is found by a mark in its environment.
//! * Windows: the shell starts suspended, joins a job object and only then runs. The job ends its members when the
//!   Agent is gone, however it went. No window opens.
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::sync::{oneshot, watch, Notify};

use super::output::Output;

/// How long the tree gets to leave after the polite signal before it is killed.
#[cfg(unix)]
pub const GRACE: Duration = Duration::from_secs(2);
/// How long the output of a finished shell and its last children are waited for, and how often a tree without its shell
/// is looked at.
const PATIENCE: Duration = Duration::from_millis(300);
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// The variable that marks a command's processes, with a value no other command has.
pub const MARK: &str = "BASALT_COMMAND";

/// Nobody can answer a pager, an editor or a password prompt, and nobody sees colours. Python holds its output back when
/// it writes to a pipe: a server's address would come out minutes later.
const PLAIN: [(&str, &str); 7] = [
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
    ("PAGER", "cat"),
    ("GIT_PAGER", "cat"),
    ("GIT_EDITOR", "true"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("PYTHONUNBUFFERED", "1"),
];

/// Where a command stands. The number is the shell's exit code; None when a signal ended it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Life {
    Runs,
    /// The shell is done and something it started goes on.
    Leaves(Option<i32>),
    Over(Option<i32>),
}

pub struct Process {
    pub pid: u32,
    /// When it started: with the pid it names this process, whatever takes the pid later.
    pub start: u64,
    pub output: Arc<Mutex<Output>>,
    /// It has no network.
    pub offline: bool,
    /// Told when there is new output.
    pub printed: Arc<Notify>,
    life: watch::Receiver<Life>,
    tree: Arc<Tree>,
}

/// Why `command` cannot run as written, said to the model before the user is asked. cmd runs the first line it is given
/// and drops the rest without an error.
pub fn refused(command: &str) -> Option<&'static str> {
    (cfg!(windows) && command.contains(['\n', '\r']))
        .then_some("cmd runs one line only: join the commands with &&, or write a script file and run that")
}

#[cfg(unix)]
fn shell(command: &str) -> Command {
    let mut c = Command::new("sh");
    c.args(["-c", command]);
    c
}

/// cmd reads the rest of its line as the command. `arg` would put a backslash before each quote in it, which cmd does
/// not undo; with /S it takes off the outer quotes and leaves the command as it was written.
#[cfg(windows)]
fn shell(command: &str) -> Command {
    let mut c = Command::new("cmd");
    c.raw_arg(format!("/S /C \"{command}\""));
    c
}

/// An app opened from Finder or the Dock gets only the system folders in `PATH`, so tools the user installed (Homebrew's,
/// for one) are missing. The user's login shell knows them.
#[cfg(target_os = "macos")]
pub mod login_path {
    use std::{process::Stdio, time::Duration};

    /// Precedes the value, since startup files may print lines of their own.
    const MARK: &str = "basalt-path:";
    /// A startup file that waits for something must not hold up the command.
    const LIMIT: Duration = Duration::from_secs(5);

    static PATH: tokio::sync::OnceCell<Option<String>> = tokio::sync::OnceCell::const_new();

    /// What `get` answered; None before.
    pub fn known() -> Option<&'static str> {
        PATH.get()?.as_deref()
    }

    /// The login shell's `PATH`, read once. None leaves the one the Agent was started with.
    pub async fn get() -> Option<&'static str> {
        PATH.get_or_init(|| async {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
            read(&shell, LIMIT)
                .await
                .inspect_err(|e| eprintln!("basalt-agent: commands keep the app's PATH: {shell}: {e}"))
                .ok()
        })
        .await
        .as_deref()
    }

    /// A login shell but not an interactive one: the interactive startup file is written for a terminal, and what it
    /// touches, the user's protected folders included, would be asked for in the app's name.
    pub async fn read(shell: &str, limit: Duration) -> Result<String, String> {
        let mut cmd = tokio::process::Command::new(shell);
        cmd.args(["-l", "-c", &format!("printf '\\n{MARK}'; /usr/bin/printenv PATH")])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .kill_on_drop(true);
        let out = tokio::time::timeout(limit, cmd.output())
            .await
            .map_err(|_| format!("no answer after {} s", limit.as_secs()))?
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let path = text.lines().find_map(|line| line.strip_prefix(MARK)).filter(|path| !path.is_empty());
        path.map(str::to_owned).ok_or_else(|| "it printed no PATH".into())
    }
}

impl Process {
    /// Start `command` in `dir`. `mark` is a value no other command has; the output goes to `output` as it comes. It has no
    /// network when `offline`.
    pub async fn start(
        dir: &Path,
        command: &str,
        mark: &str,
        output: Output,
        offline: bool,
        env: &[(String, String)],
    ) -> Result<Process, String> {
        let failed = |e: std::io::Error| format!("{command}: {e}");
        let mut cmd = shell(command);
        #[cfg(target_os = "macos")]
        if let Some(path) = login_path::get().await {
            cmd.env("PATH", path);
        }
        // both streams in one pipe, so the lines keep their order
        let (mut reader, writer) = std::io::pipe().map_err(failed)?;
        cmd.current_dir(dir)
            .envs(PLAIN)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .env(MARK, mark)
            .stdin(Stdio::null())
            .stdout(writer.try_clone().map_err(failed)?)
            .stderr(writer)
            .kill_on_drop(true);
        if offline {
            super::offline::cut_off(&mut cmd)?;
        }
        // the command goes with this call: the pipe ends only when every copy of its writing end is closed
        let (child, tree) = Tree::spawn(cmd, command, mark).map_err(failed)?;
        let pid = child.id().unwrap_or_default();
        let output = Arc::new(Mutex::new(output));
        let printed = Arc::new(Notify::new());
        let (closed, end) = oneshot::channel();
        let (out, told) = (output.clone(), printed.clone());
        // a thread, not a task: Windows has no waiting read on a pipe, and one that a stray process holds open must not
        // keep the runtime from ending
        std::thread::Builder::new()
            .name("command-output".into())
            .stack_size(256 << 10)
            .spawn(move || {
                let mut buf = vec![0; 64 << 10];
                loop {
                    match reader.read(&mut buf) {
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            out.lock().unwrap().push(&buf[..n]);
                            told.notify_one();
                        }
                    }
                }
                let _ = closed.send(());
            })
            .map_err(failed)?;
        let tree = Arc::new(tree);
        let (tell, life) = watch::channel(Life::Runs);
        tokio::spawn(follow(child, tree.clone(), end, output.clone(), tell));
        let start = basalt_common::tree::started(pid).unwrap_or_default();
        Ok(Process { pid, start, output, offline, printed, life, tree })
    }

    pub fn life(&self) -> Life {
        *self.life.borrow()
    }

    /// Wait until the shell is done: with `whole`, until everything it started is.
    pub async fn wait(&self, whole: bool) -> Life {
        let mut life = self.life.clone();
        let done = life.wait_for(|l| matches!(l, Life::Over(_)) || !whole && matches!(l, Life::Leaves(_))).await;
        done.map(|l| *l).unwrap_or(Life::Over(None))
    }

    /// End everything the command started, and wait until it is gone.
    pub async fn stop(&self) {
        if matches!(self.life(), Life::Over(_)) {
            return;
        }
        let tree = self.tree.clone();
        let _ = tokio::task::spawn_blocking(move || tree.end()).await;
        let _ = tokio::time::timeout(Duration::from_secs(5), self.wait(true)).await;
    }
}

/// Wait for the shell, then for what it leaves running.
async fn follow(
    mut child: Child,
    tree: Arc<Tree>,
    mut end: oneshot::Receiver<()>,
    output: Arc<Mutex<Output>>,
    life: watch::Sender<Life>,
) {
    let exit = child.wait().await.ok().and_then(|s| s.code());
    let open = tokio::time::timeout(PATIENCE, &mut end).await.is_err();
    // what is on its way out, or has ended and is not collected yet, is not left running
    let until = tokio::time::Instant::now() + PATIENCE;
    while tree.goes_on(open) && tokio::time::Instant::now() < until {
        tokio::time::sleep(PATIENCE / 15).await;
    }
    if tree.goes_on(open) {
        let _ = life.send(Life::Leaves(exit));
        while tree.busy() {
            tokio::time::sleep(LOOK_EVERY).await;
        }
        if open {
            let _ = tokio::time::timeout(PATIENCE, &mut end).await;
        }
    }
    tree.release();
    output.lock().unwrap().finish();
    let _ = life.send(Life::Over(exit));
}

/// End what a command of an earlier Agent left running: the process it recorded, everything with its mark, and what is
/// under them. True when something was there.
#[cfg(unix)]
pub fn end_left(pid: u32, start: u64, mark: &str) -> bool {
    let mark = format!("{MARK}={mark}");
    let find = || basalt_common::tree::marked((pid, start), &mark);
    let mut left = find();
    if left.is_empty() {
        return false;
    }
    for (p, _) in &left {
        signal(*p as i32, libc::SIGTERM);
    }
    let until = std::time::Instant::now() + GRACE;
    while !left.is_empty() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
        left = find();
    }
    for (p, _) in &left {
        signal(*p as i32, libc::SIGKILL);
    }
    true
}

/// The job object of a command ended with the Agent that held it.
#[cfg(windows)]
pub fn end_left(_pid: u32, _start: u64, _mark: &str) -> bool {
    false
}

/// Whether the signal reached anyone. A negative pid is a group.
#[cfg(unix)]
fn signal(pid: i32, sig: libc::c_int) -> bool {
    // SAFETY: kill(2) touches no memory.
    unsafe { libc::kill(pid, sig) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

#[cfg(unix)]
struct Tree {
    pid: i32,
    mark: String,
}

#[cfg(unix)]
impl Tree {
    fn spawn(mut cmd: Command, _command: &str, mark: &str) -> std::io::Result<(Child, Tree)> {
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            cmd.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
        }
        let child = cmd.spawn()?;
        let pid = child.id().ok_or_else(|| std::io::Error::other("it ended at once"))? as i32;
        Ok((child, Tree { pid, mark: format!("{MARK}={mark}") }))
    }

    /// Whether anything of its group still runs. The group keeps its number for itself while it has members.
    fn busy(&self) -> bool {
        signal(-self.pid, 0)
    }

    /// Whether the command goes on without its shell. What went to a session of its own (a build tool's daemon, an
    /// editor) is on its own, also when it holds the output.
    fn goes_on(&self, _open: bool) -> bool {
        self.busy()
    }

    fn release(&self) {}

    /// The polite signal to all of it, a short grace, then the kill. Waits until the tree is gone.
    fn end(&self) {
        use std::time::Instant;
        let find = || {
            let root = (self.pid as u32, basalt_common::tree::started(self.pid as u32).unwrap_or_default());
            let all = basalt_common::tree::marked(root, &self.mark);
            // SAFETY: getpgid(2) touches no memory.
            all.into_iter().map(|(p, _)| p as i32).filter(|p| unsafe { libc::getpgid(*p) } != self.pid).collect()
        };
        let strays: Vec<i32> = find();
        let all = |sig| {
            signal(-self.pid, sig);
            for p in &strays {
                signal(*p, sig);
            }
        };
        all(libc::SIGTERM);
        let until = Instant::now() + GRACE;
        while Instant::now() < until {
            if !self.busy() && !strays.iter().any(|p| signal(*p, 0)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        signal(-self.pid, libc::SIGKILL);
        // looked up again: a pid may have gone to somebody else in the meantime
        for p in find() {
            signal(p, libc::SIGKILL);
        }
    }
}

#[cfg(windows)]
struct Tree {
    job: std::os::windows::io::OwnedHandle,
    /// The command starts something to go on without it.
    starts: bool,
}

#[cfg(windows)]
impl Tree {
    fn spawn(mut cmd: Command, command: &str, _mark: &str) -> std::io::Result<(Child, Tree)> {
        cmd.creation_flags(basalt_common::tree::IN_A_JOB);
        let mut child = cmd.spawn()?;
        let job = basalt_common::tree::job(&child);
        match job {
            Ok(job) => Ok((child, Tree { job, starts: starts(command) })),
            Err(e) => {
                let _ = child.start_kill();
                Err(e)
            }
        }
    }

    fn raw(&self) -> windows_sys::Win32::Foundation::HANDLE {
        std::os::windows::io::AsRawHandle::as_raw_handle(&self.job)
    }

    fn busy(&self) -> bool {
        use windows_sys::Win32::System::JobObjects::*;
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: the job is ours, and the size given is the structure's.
        let read = unsafe {
            QueryInformationJobObject(
                self.raw(),
                JobObjectBasicAccountingInformation,
                std::ptr::from_mut(&mut info).cast(),
                std::mem::size_of_val(&info) as u32,
                std::ptr::null_mut(),
            )
        };
        read != 0 && info.ActiveProcesses > 0
    }

    /// Whether the command goes on without its shell: something runs that still writes to its output, or that the
    /// command asked to start. The helpers build tools leave behind for the next build (mspdbsrv, a compiler server)
    /// are neither.
    fn goes_on(&self, open: bool) -> bool {
        self.busy() && (open || self.starts)
    }

    /// The command is over: what it left behind on its own no longer ends with the Agent.
    fn release(&self) {
        use windows_sys::Win32::System::JobObjects::*;
        let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: the job is ours, and the size given is the structure's.
        unsafe {
            SetInformationJobObject(
                self.raw(),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            );
        }
    }

    /// A windowless program has no polite signal on Windows.
    fn end(&self) {
        // SAFETY: the job is ours and open for as long as self lives.
        unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(self.raw(), 1) };
    }
}

/// Whether a cmd line starts a program to go on by itself: `start`, or PowerShell's Start-Process and Start-Job.
#[cfg(any(windows, test))]
fn starts(command: &str) -> bool {
    let low = command.to_lowercase();
    let first =
        |part: &str| part.split_whitespace().next().is_some_and(|w| w.trim_start_matches(['@', '(', '"']) == "start");
    low.split(['&', '|', '\n']).any(first) || low.contains("start-process") || low.contains("start-job")
}

#[cfg(test)]
#[path = "process_tests.rs"]
mod tests;
