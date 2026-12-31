//! What did not fit into the conversation, kept whole in a file per result: the model gets the start or the end and a
//! name, `output:run-3`, which it reads and searches like a file of the folder. The files of a chat go with the chat.
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What the model puts before a name. A folder of the project may well be called `output`; no file is called this.
pub const PREFIX: &str = "output:";
/// The most one output keeps; past it only its end stays.
const FILE_MAX: u64 = 8 << 20;
/// The most a chat's outputs take together; past it the ones written longest ago go first.
const CHAT_MAX: u64 = 128 << 20;

pub struct Outputs {
    root: PathBuf,
    open: Mutex<()>,
}

impl Outputs {
    pub fn new(root: PathBuf) -> Self {
        Outputs { root, open: Mutex::new(()) }
    }

    fn dir(&self, chat: &str) -> Result<PathBuf, String> {
        let plain = !chat.is_empty() && chat.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b));
        plain.then(|| self.root.join(chat)).ok_or_else(|| "this chat keeps no outputs".into())
    }

    /// Keep a result that is cut in the conversation; answers what the model reads it by.
    pub fn save(&self, chat: &str, kind: &str, text: &str) -> Result<String, String> {
        let mut o = self.open(chat, kind)?;
        // it is all here already: only what a running command prints without end has to give
        o.file.write_all(text.as_bytes()).map_err(|e| format!("{}: {e}", o.path.display()))?;
        Ok(o.name)
    }

    /// Keep something that is not text in a file of its own, for commands to work with; answers its path.
    pub fn save_file(&self, chat: &str, kind: &str, extension: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let dir = self.dir(chat)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let _one = self.open.lock().unwrap();
        let path = dir.join(format!("{kind}-{}.{extension}", make_room(&dir) + 1));
        basalt_common::util::write_private(&path, bytes)?;
        Ok(path)
    }

    /// A new output to append to while a command runs. `kind` starts its name: `run` makes `output:run-1`, a `task` after
    /// it `output:task-2`. A number never comes back within a chat.
    pub fn open(&self, chat: &str, kind: &str) -> Result<Output, String> {
        let dir = self.dir(chat)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // calls of one round open theirs at the same time
        let _one = self.open.lock().unwrap();
        let name = format!("{kind}-{}", make_room(&dir) + 1);
        let path = dir.join(format!("{name}.txt"));
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        // a command may print a secret
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Output { name: format!("{PREFIX}{name}"), path, file, size: 0, dropped: 0, error: None })
    }

    /// The file behind `output:NAME`; None when `name` is an ordinary path.
    pub fn find(&self, chat: &str, name: &str) -> Option<Result<PathBuf, String>> {
        let plain = name.trim().strip_prefix(PREFIX)?;
        let ok = !plain.is_empty() && plain.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let file = self.dir(chat).map(|d| d.join(format!("{plain}.txt")));
        Some(match file {
            Ok(f) if ok && f.is_file() => Ok(f),
            _ => Err(format!("{name} is not kept in this chat")),
        })
    }

    /// Delete a chat's outputs.
    pub fn remove(&self, chat: &str) {
        if let Ok(dir) = self.dir(chat) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// Delete the outputs of chats that are gone (one deleted while its command could not be ended, or never saved).
    pub fn sweep(&self, exists: impl Fn(&str) -> bool) {
        for d in std::fs::read_dir(&self.root).into_iter().flatten().flatten() {
            if let Some(chat) = d.file_name().to_str().filter(|c| !exists(c)) {
                self.remove(chat);
            }
        }
    }
}

/// Delete the outputs written longest ago until another one fits. Answers the highest number given so far (0 for none);
/// the file that has it always stays, so the next number is a new one.
fn make_room(dir: &Path) -> u32 {
    let number = |p: &Path| -> u32 {
        let name = p.file_stem().and_then(|n| n.to_str()).unwrap_or("");
        name.rsplit_once('-').and_then(|(_, n)| n.parse().ok()).unwrap_or(0)
    };
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| f.metadata().ok().map(|m| (m.modified().ok(), number(&f.path()), m.len(), f.path())))
        .collect();
    files.sort();
    let last = files.iter().map(|f| f.1).max().unwrap_or(0);
    let mut total: u64 = files.iter().map(|f| f.2).sum();
    for (_, n, size, path) in files {
        if total + FILE_MAX <= CHAT_MAX {
            break;
        }
        // Windows does not delete a file a command still writes to
        if n != last && std::fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
    last
}

/// An output being written. A write that fails is kept as `error` and ends the file there: the command goes on.
pub struct Output {
    /// What the model reads it by.
    pub name: String,
    pub path: PathBuf,
    file: File,
    size: u64,
    /// Bytes gone from the start.
    dropped: u64,
    pub error: Option<String>,
}

impl Output {
    pub fn append(&mut self, piece: &str) {
        if self.error.is_none() {
            if let Err(e) = self.write(piece.as_bytes()) {
                self.error = Some(format!("{}: {e}", self.path.display()));
            }
        }
    }

    fn write(&mut self, mut piece: &[u8]) -> std::io::Result<()> {
        // less the line that says what went
        let half = FILE_MAX / 2 - 64;
        if piece.len() as u64 > half {
            let cut = piece.len() - half as usize;
            self.dropped += cut as u64;
            piece = &piece[cut..];
        }
        if self.size + piece.len() as u64 > FILE_MAX {
            self.drop_start(half)?;
        }
        self.file.write_all(piece)?;
        self.size += piece.len() as u64;
        Ok(())
    }

    /// Keep the last `keep` bytes, from the start of a line on, after a line that says what went.
    fn drop_start(&mut self, keep: u64) -> std::io::Result<()> {
        let from = self.size.saturating_sub(keep);
        let mut end = Vec::new();
        self.file.seek(SeekFrom::Start(from))?;
        self.file.read_to_end(&mut end)?;
        let line = end.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
        // or from the start of a character, when it is all one line
        let line = line + end[line..].iter().take_while(|b| **b & 0xc0 == 0x80).count();
        self.dropped += from + line as u64;
        let note = format!("[the first {} KB are not kept]\n", self.dropped >> 10);
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(note.as_bytes())?;
        self.file.write_all(&end[line..])?;
        self.size = (note.len() + end.len() - line) as u64;
        self.file.set_len(self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: &str = "c_12345678-1234-1234-1234-123456789012";

    fn outputs() -> (tempfile::TempDir, Outputs) {
        let d = tempfile::tempdir().unwrap();
        let o = Outputs::new(d.path().join("output"));
        (d, o)
    }

    #[test]
    fn a_result_is_kept_under_a_name_of_its_own_and_goes_with_its_chat() {
        let (_d, o) = outputs();
        assert_eq!(o.save(CHAT, "run", "one").unwrap(), "output:run-1");
        assert_eq!(o.save(CHAT, "run", "two").unwrap(), "output:run-2");
        assert_eq!(o.save(CHAT, "task", "three").unwrap(), "output:task-3");
        let read = |name: &str| std::fs::read_to_string(o.find(CHAT, name).unwrap().unwrap()).unwrap();
        assert_eq!((read("output:run-1"), read(" output:run-2")), ("one".into(), "two".into()));
        assert!(
            o.find(CHAT, "output/run-1.txt").is_none() && o.find(CHAT, "src/a.rs").is_none(),
            "a path of the folder"
        );
        for wrong in ["output:run-3", "output:", "output:../x", "output:..\\x", "output:a/b"] {
            assert!(o.find(CHAT, wrong).unwrap().is_err(), "{wrong}");
        }
        assert!(o.find("c_other", "output:run-1").unwrap().is_err(), "another chat's");
        assert!(o.save("../x", "run", "one").is_err() && o.save("", "run", "one").is_err());
        o.save("e_salty", "run", "x").unwrap();
        o.sweep(|c| c == CHAT);
        assert!(o.find("e_salty", "output:run-1").unwrap().is_err());
        o.remove(CHAT);
        assert!(o.find(CHAT, "output:run-1").unwrap().is_err());
    }

    #[test]
    fn a_long_output_keeps_its_end_from_a_whole_line_on() {
        let (_d, o) = outputs();
        let mut w = o.open(CHAT, "run").unwrap();
        let line = |i: usize| format!("line {i:>8} caf\u{e9} {}\n", "x".repeat(480));
        let all = 28_000;
        for i in (0..all).step_by(1000) {
            w.append(&(i..i + 1000).map(line).collect::<String>());
        }
        assert_eq!(w.error, None);
        let text = std::fs::read_to_string(&w.path).unwrap();
        assert!((FILE_MAX / 2 - 200..=FILE_MAX).contains(&(text.len() as u64)), "{}", text.len());
        let (note, rest) = text.split_once('\n').unwrap();
        assert!(note.starts_with("[the first ") && note.ends_with(" KB are not kept]"), "{note}");
        let first: usize = rest.lines().next().unwrap()[5..13].trim().parse().unwrap();
        assert!(rest == (first..all).map(line).collect::<String>(), "nothing missing after line {first}");
        // one piece larger than the file may be, and all one line
        let mut w = o.open(CHAT, "run").unwrap();
        w.append("start");
        w.append(&"\u{e9}".repeat(FILE_MAX as usize));
        w.append(&"\u{e9}".repeat(FILE_MAX as usize / 4));
        assert_eq!(w.error, None);
        let text = std::fs::read(&w.path).unwrap();
        assert!(text.len() as u64 <= FILE_MAX && text.ends_with("\u{e9}".as_bytes()), "{}", text.len());
    }

    #[test]
    fn the_oldest_outputs_of_a_chat_make_room() {
        let (_d, o) = outputs();
        for _ in 0..34 {
            o.open(CHAT, "run").unwrap().file.set_len(FILE_MAX).unwrap();
        }
        let size: u64 =
            std::fs::read_dir(o.dir(CHAT).unwrap()).unwrap().map(|f| f.unwrap().metadata().unwrap().len()).sum();
        assert!(size <= CHAT_MAX && size > CHAT_MAX / 2, "{size}");
        assert!(o.find(CHAT, "output:run-34").unwrap().is_ok(), "the newest is there");
        // every file but the last is gone: its number still does not come back, also after a restart
        for i in 1..34 {
            let _ = std::fs::remove_file(o.dir(CHAT).unwrap().join(format!("run-{i}.txt")));
        }
        assert_eq!(Outputs::new(o.root.clone()).save(CHAT, "task", "x").unwrap(), "output:task-35");
    }
}
