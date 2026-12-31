//! A server as a program: it is started, gets one JSON message per line and answers the same way, and is ended with
//! everything it started. Follows opencode's `core/src/mcp/stdio.ts`.
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::client::Fault;

/// How long a server may take to leave after its input closed, and again after the polite signal.
const GRACE: Duration = Duration::from_secs(2);
const FRAME_MAX: usize = 16 << 20;
/// An exit nobody asked for is told with its code and the end of what the server wrote as errors.
const EXIT_WAIT: Duration = Duration::from_secs(1);
const SAID_MAX: usize = 1000;

/// What comes from a server.
#[derive(Debug, PartialEq)]
pub enum Event {
    Message(Value),
    /// A request came to nothing.
    Failed(i64, Fault),
    /// The connection is over, and why.
    Closed(String),
    /// The server no longer takes this connection.
    Refused(Fault),
}

/// Changes a command before it starts, or says why it cannot.
pub type Prepare = fn(&mut Command) -> Result<(), String>;

/// What is started, and where.
pub struct Launch<'a> {
    pub command: &'a [String],
    pub dir: &'a Path,
    pub environment: Vec<(&'a str, &'a str)>,
    /// Changes the command before it starts, to keep it off the network.
    pub prepare: Option<Prepare>,
}

/// A running server. It ends when this is dropped.
pub struct Program {
    to: mpsc::UnboundedSender<Vec<u8>>,
    stop: CancellationToken,
    over: CancellationToken,
}

impl Drop for Program {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Program {
    pub fn start(launch: Launch) -> Result<(Program, mpsc::UnboundedReceiver<Event>), String> {
        let [program, args @ ..] = launch.command else { return Err("MCP server command is empty".into()) };
        if !launch.dir.is_dir() {
            return Err(format!("{} is not a folder", launch.dir.display()));
        }
        let mut cmd = Command::new(tree::found(program));
        cmd.args(args)
            .current_dir(launch.dir)
            .envs(launch.environment)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        tree::lead(&mut cmd);
        if let Some(prepare) = launch.prepare {
            prepare(&mut cmd)?;
        }
        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("{program} is not installed on this computer, or not found"),
            _ => format!("{program}: {e}"),
        })?;
        let (Some(input), Some(output), Some(errors)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(format!("{program}: it has no input or output"));
        };
        let (to, lines) = mpsc::unbounded_channel();
        let (tell, events) = mpsc::unbounded_channel();
        let (stop, over) = (CancellationToken::new(), CancellationToken::new());
        let said = Arc::new(Mutex::new(String::new()));
        let listening = tokio::spawn(listen(errors, said.clone()));
        let writing = tokio::spawn(write(input, lines));
        let (stopped, done) = (stop.clone(), over.clone());
        tokio::spawn(async move {
            let why = tokio::select! {
                () = stopped.cancelled() => None,
                why = read(output, &tell) => Some(why),
            };
            // the server sees the end of its input, and that is how it is asked to leave
            writing.abort();
            let why = match why {
                None => "Connection closed".into(),
                Some(Err(e)) => e,
                Some(Ok(())) => {
                    let code = tokio::time::timeout(EXIT_WAIT, async {
                        let _ = listening.await;
                        child.wait().await.ok().and_then(|s| s.code())
                    });
                    let code = code.await.ok().flatten().map(|c| format!(" with code {c}")).unwrap_or_default();
                    let said = said.lock().unwrap().trim().to_owned();
                    let colon = if said.is_empty() { "" } else { ": " };
                    format!("The server's program exited{code}{colon}{said}")
                }
            };
            let _ = tell.send(Event::Closed(why));
            end(child).await;
            done.cancel();
        });
        Ok((Program { to, stop, over }, events))
    }

    pub fn send(&self, message: &Value) -> bool {
        let mut line = message.to_string().into_bytes();
        line.push(b'\n');
        self.to.send(line).is_ok()
    }

    pub fn stop(&self) {
        self.stop.cancel();
    }

    /// End the server and wait until it is gone.
    pub async fn close(&self) {
        self.stop();
        self.over.cancelled().await;
    }
}

/// Wait for the program to leave, then make it, and everything it started.
async fn end(mut child: Child) {
    let id = child.id();
    let left = tokio::time::timeout(GRACE, child.wait()).await.is_ok();
    let Some(id) = id else { return };
    // what it started may still run when it is gone itself
    tree::end(id, false);
    if !left && tokio::time::timeout(GRACE, child.wait()).await.is_err() {
        tree::end(id, true);
        let _ = child.kill().await;
    } else if tree::runs(id) {
        tokio::time::sleep(GRACE).await;
        tree::end(id, true);
    }
}

async fn write(mut input: tokio::process::ChildStdin, mut lines: mpsc::UnboundedReceiver<Vec<u8>>) {
    while let Some(line) = lines.recv().await {
        if input.write_all(&line).await.is_err() || input.flush().await.is_err() {
            return;
        }
    }
}

/// Keep the end of what the server writes as errors. Nobody else reads it, and a full pipe would hold it up.
async fn listen(mut errors: tokio::process::ChildStderr, said: Arc<Mutex<String>>) {
    let mut buf = vec![0; 8 << 10];
    while let Ok(n @ 1..) = errors.read(&mut buf).await {
        let mut said = said.lock().unwrap();
        said.push_str(&String::from_utf8_lossy(&buf[..n]));
        let cut = said.len().saturating_sub(SAID_MAX);
        let cut = (cut..=said.len()).find(|i| said.is_char_boundary(*i)).unwrap_or(0);
        said.drain(..cut);
    }
}

/// Read messages until the server's output ends.
async fn read(
    mut output: impl tokio::io::AsyncRead + Unpin,
    tell: &mpsc::UnboundedSender<Event>,
) -> Result<(), String> {
    let mut frames = Frames::default();
    let mut buf = vec![0; 64 << 10];
    loop {
        let n = match output.read(&mut buf).await {
            Ok(0) | Err(_) => return Ok(()),
            Ok(n) => n,
        };
        frames.take(&buf[..n], |m| {
            let _ = tell.send(Event::Message(m));
        })?;
    }
}

/// Cuts what a server writes into its messages.
#[derive(Default)]
struct Frames {
    line: Vec<u8>,
}

impl Frames {
    fn take(&mut self, mut piece: &[u8], mut each: impl FnMut(Value)) -> Result<(), String> {
        loop {
            let end = piece.iter().position(|b| *b == b'\n');
            let part = &piece[..end.unwrap_or(piece.len())];
            if self.line.len() + part.len() > FRAME_MAX {
                return Err("The server wrote more than 16 MiB without ending a message".into());
            }
            self.line.extend_from_slice(part);
            let Some(end) = end else { return Ok(()) };
            messages(&String::from_utf8_lossy(&self.line)).into_iter().for_each(&mut each);
            self.line.clear();
            piece = &piece[end + 1..];
        }
    }
}

fn is_message(v: &Value) -> bool {
    v["jsonrpc"] == "2.0"
}
fn is_reply(v: &Value) -> bool {
    is_message(v) && v.get("id").is_some() && (v.get("result").is_some() || v.get("error").is_some())
}

/// The messages of a line; none for a line that is something else, such as a log.
fn messages(line: &str) -> Vec<Value> {
    let line = line.trim();
    match serde_json::from_str::<Value>(line) {
        Ok(Value::Array(all)) => all.into_iter().filter(is_message).collect(),
        Ok(v) if is_message(&v) => vec![v],
        Ok(_) => vec![],
        Err(e) => salvaged(line, &e).into_iter().collect(),
    }
}

/// The reply in a line that is not JSON: one that other output came before, or an error for the request that a broken
/// reply answers, which would otherwise wait until its time is over.
fn salvaged(line: &str, problem: &serde_json::Error) -> Option<Value> {
    if !line.starts_with('{') {
        let starts = line.match_indices('{').map(|(i, _)| i);
        let mut replies = starts.filter_map(|i| serde_json::from_str::<Value>(&line[i..]).ok());
        return replies.find(is_reply);
    }
    let id = reply_id(line)?;
    let message = format!("The server sent an invalid reply: {problem}");
    Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32700, "message": message}}))
}

/// The `id` at the top of a broken reply; None for a request and for other text.
fn reply_id(text: &str) -> Option<Value> {
    let bytes = text.as_bytes();
    let (mut i, mut depth, mut key, mut last) = (0, 0, "", "");
    let (mut id, mut version, mut answers) = (None, false, false);
    while i < bytes.len() {
        let start = i;
        i += 1;
        match bytes[start] {
            b if b.is_ascii_whitespace() => continue,
            b'"' => {
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                if i >= bytes.len() {
                    break;
                }
                i += 1;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b':' | b',' => {}
            _ => {
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !b"\"{}[]:,".contains(&bytes[i]) {
                    i += 1;
                }
            }
        }
        if depth <= 0 {
            break;
        }
        let token = text.get(start..i)?;
        if depth == 1 && token == ":" {
            key = last;
            match key {
                "\"method\"" => return None,
                "\"result\"" | "\"error\"" => answers = true,
                _ => {}
            }
        } else if depth == 1 && last == ":" && key == "\"jsonrpc\"" {
            version = token == "\"2.0\"";
        } else if depth == 1 && last == ":" && key == "\"id\"" && id.is_none() {
            // a number at the cut end of a line may lack digits
            let whole = token.starts_with('"') || text[i..].trim_start().starts_with([',', '}']);
            id = serde_json::from_str::<Value>(token).ok().filter(|v| whole && (v.is_string() || v.is_i64()));
        }
        last = token;
    }
    id.filter(|_| version && answers)
}

#[cfg(unix)]
mod tree {
    use tokio::process::Command;

    pub fn found(program: &str) -> &str {
        program
    }

    /// In a session of its own: the group holds what it starts, and nothing in it finds a terminal to ask on.
    pub fn lead(cmd: &mut Command) {
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            cmd.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
        }
    }

    pub fn end(id: u32, now: bool) {
        signal(id, if now { libc::SIGKILL } else { libc::SIGTERM });
    }

    pub fn runs(id: u32) -> bool {
        signal(id, 0)
    }

    fn signal(id: u32, sig: libc::c_int) -> bool {
        // SAFETY: kill(2) touches no memory.
        i32::try_from(id).is_ok_and(|id| id > 1 && unsafe { libc::kill(-id, sig) } == 0)
    }
}

#[cfg(windows)]
mod tree {
    use std::path::PathBuf;

    use tokio::process::Command;

    /// Programs such as npx are script files there, which only start by their full name.
    pub fn found(program: &str) -> PathBuf {
        let plain = PathBuf::from(program);
        if plain.extension().is_some() {
            return plain;
        }
        let paths = std::env::var_os("PATH").unwrap_or_default();
        let dirs = std::iter::once(PathBuf::new()).chain(std::env::split_paths(&paths));
        let mut files = dirs.flat_map(|d| ["exe", "cmd", "bat"].map(|e| d.join(program).with_extension(e)));
        files.find(|f| f.is_file()).unwrap_or(plain)
    }

    /// Without a window.
    pub fn lead(cmd: &mut Command) {
        cmd.creation_flags(0x0800_0000);
    }

    /// There is no polite signal: the end of its input was it.
    pub fn end(id: u32, now: bool) {
        if now {
            let mut cmd = std::process::Command::new("taskkill");
            std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
            let _ = cmd.args(["/T", "/F", "/PID", &id.to_string()]).output();
        }
    }

    pub fn runs(_: u32) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "stdio_tests.rs"]
mod tests;
