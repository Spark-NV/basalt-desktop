//! The files a consultation sends: which may go, and how a model gets them.
use std::path::{Component, Path, PathBuf};

use ignore::gitignore::{Gitignore, GitignoreBuilder};

/// The most of one file, and of all of them.
const FILE_MAX: u64 = 400 << 10;
pub const ALL_MAX: usize = 1500 << 10;
pub const FILES_MAX: usize = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    /// Relative to the project, with `/`.
    pub path: String,
    pub text: String,
}

/// Whether a file is likely to hold a secret, by its name.
pub fn secret(path: &str) -> bool {
    let path = path.to_lowercase();
    let name = path.rsplit('/').next().unwrap_or("");
    let ends = [".pem", ".key", ".p12", ".pfx", ".jks", ".keystore", ".kdbx", ".ovpn", ".tfstate", ".tfvars"];
    let names = [
        ".npmrc",
        ".pypirc",
        ".netrc",
        ".pgpass",
        ".htpasswd",
        ".git-credentials",
        "auth.json",
        "id_rsa",
        "id_dsa",
        "id_ecdsa",
        "id_ed25519",
    ];
    let folders = [".ssh", ".aws", ".gnupg", ".kube", ".docker", ".git"];
    let env = (name == ".env" || name.starts_with(".env.") || name.ends_with(".env"))
        && !["example", "sample", "template"].iter().any(|w| name.contains(w));
    let data = [".json", ".yaml", ".yml", ".toml", ".ini", ".txt", ".cfg", ".conf", ".properties"];
    let told = data.iter().any(|e| name.ends_with(e))
        && ["secret", "credential", "password", "token", "apikey", "api_key"].iter().any(|w| name.contains(w));
    env || told
        || names.contains(&name)
        || ends.iter().any(|e| name.ends_with(e))
        || path.split('/').any(|p| folders.contains(&p))
}

/// Whether a text holds what looks like a private key or a key of a known service.
pub fn holds_key(text: &str) -> bool {
    let long = |rest: &str, n: usize| {
        rest.chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).count() >= n
    };
    let starts = [
        ("sk-or-v1-", 32),
        ("sk-ant-", 32),
        ("sk-proj-", 32),
        ("ghp_", 30),
        ("github_pat_", 30),
        ("xoxb-", 24),
        ("AKIA", 16),
        ("AIza", 30),
    ];
    let block = text.lines().any(|l| l.trim().starts_with("-----BEGIN ") && l.contains("PRIVATE KEY-----"));
    block || starts.iter().any(|(s, n)| text.match_indices(s).any(|(i, _)| long(&text[i + s.len()..], *n)))
}

/// What git ignores in the project, from every `.gitignore` between its top and `path`.
fn ignored(root: &Path, path: &Path) -> bool {
    let rules = |dir: &Path| -> Option<Gitignore> {
        let file = dir.join(".gitignore");
        file.is_file().then(|| {
            let mut b = GitignoreBuilder::new(dir);
            b.add(file);
            b.build().ok()
        })?
    };
    // the nearest file has the last word
    for dir in path.ancestors().skip(1).take_while(|d| d.starts_with(root)) {
        let Some(rules) = rules(dir) else { continue };
        let m = rules.matched_path_or_any_parents(path, false);
        if !m.is_none() {
            return m.is_ignore();
        }
    }
    false
}

/// One file of the project at `root`, or why it is not sent.
fn read(root: &Path, path: &str) -> Result<File, String> {
    let path = path.trim().trim_start_matches("./");
    let no = |why: &str| Err(format!("{path}: {why}"));
    let given = Path::new(path);
    let inner = if given.is_absolute() { given.strip_prefix(root).unwrap_or(given) } else { given };
    if inner.as_os_str().is_empty() || !inner.components().all(|c| matches!(c, Component::Normal(_))) {
        return no("it is not in the project");
    }
    let name = inner.to_string_lossy().replace('\\', "/");
    let Ok(real) = root.join(inner).canonicalize() else { return no("there is no such file") };
    let Ok(real_inner) = real.strip_prefix(root) else { return no("it leads out of the project") };
    // a link is judged by what it leads to as well
    if secret(&name) || secret(&real_inner.to_string_lossy().replace('\\', "/")) {
        return no("it may hold a secret");
    }
    if ignored(root, &real) {
        return no("git ignores it");
    }
    match real.metadata() {
        Ok(m) if !m.is_file() => return no("it is not a file"),
        Ok(m) if m.len() > FILE_MAX => return no("it is too large"),
        Ok(_) => {}
        Err(_) => return no("it cannot be read"),
    }
    let Ok(text) = std::fs::read_to_string(&real) else { return no("it is not text") };
    if text.contains('\0') {
        return no("it is not text");
    }
    if holds_key(&text) {
        return no("it holds what looks like a key");
    }
    Ok(File { path: name, text })
}

/// The files of `paths` that may be sent, and why the others are not.
pub fn files(root: &Path, paths: &[String]) -> (Vec<File>, Vec<String>) {
    let root: PathBuf = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    let (mut out, mut left, mut size) = (Vec::<File>::new(), Vec::new(), 0);
    for path in paths {
        match read(&root, path) {
            Ok(f) if out.iter().any(|x| x.path == f.path) => {}
            Ok(f) if out.len() == FILES_MAX || size + f.text.len() > ALL_MAX => {
                left.push(format!("{}: there is no room for it", f.path));
            }
            Ok(f) => {
                size += f.text.len();
                out.push(f);
            }
            Err(why) => left.push(why),
        }
    }
    (out, left)
}

/// The changes of git without those of files that may hold a secret, and why they were left out.
pub fn diff(text: &str) -> (String, Vec<String>) {
    let (mut out, mut left) = (String::new(), vec![]);
    let mut starts: Vec<usize> = text.match_indices("\ndiff --git ").map(|(i, _)| i + 1).collect();
    if text.starts_with("diff --git ") {
        starts.insert(0, 0);
    }
    for (n, from) in starts.iter().enumerate() {
        let part = &text[*from..starts.get(n + 1).copied().unwrap_or(text.len())];
        let head = part.lines().next().unwrap_or("");
        let path = head.rsplit_once(" b/").map_or(head, |x| x.1).trim_end_matches('"');
        if secret(path) || holds_key(part) {
            left.push(format!("{path}: its changes may hold a secret"));
        } else {
            out.push_str(part);
        }
    }
    (out, left)
}

/// The files as a model reads them, with numbered lines to point at.
pub fn text(files: &[File]) -> String {
    let mut out = String::new();
    for f in files {
        out.push_str(&format!("=== {} ===\n", f.path));
        for (i, line) in f.text.lines().enumerate() {
            out.push_str(&format!("{:>4}\u{2502} {line}\n", i + 1));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn all(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).into()).collect()
    }

    #[test]
    fn secrets_and_what_git_ignores_stay_here() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        let put = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
        put(".gitignore", "*.log\nbuild\n!keep.log\n");
        put("src/.gitignore", "local.rs\n");
        put("src/a.rs", "fn a() {}\n");
        put("src/deep/local.rs", "x");
        put("x.log", "x");
        put("keep.log", "kept");
        put(".env", "A=1");
        put(".env.example", "A=");
        put("notes.md", &format!("the key is ghp_{}", "a1".repeat(20)));
        put("task.rs", "let mask = \"sk-or-v1-\";");
        put("pic.bin", "a\0b");
        let names = [
            "src/a.rs",
            "./src/a.rs",
            "src/deep/local.rs",
            "x.log",
            "keep.log",
            ".env",
            ".env.example",
            "notes.md",
            "task.rs",
            "pic.bin",
            "../out",
            "gone",
            "src",
        ];
        let (sent, left) = files(root, &all(&names));
        let sent: Vec<&str> = sent.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(sent, ["src/a.rs", "keep.log", ".env.example", "task.rs"]);
        let why = |name: &str| left.iter().find(|l| l.starts_with(&format!("{name}: "))).cloned().unwrap_or_default();
        assert!(why("src/deep/local.rs").contains("git ignores") && why("x.log").contains("git ignores"));
        assert!(why(".env").contains("secret") && why("notes.md").contains("key") && why("pic.bin").contains("text"));
        assert!(why("../out").contains("not in the project") && why("gone").contains("no such"), "{left:?}");
        assert!(why("src").contains("not a file"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_judged_by_what_it_leads_to() {
        let (dir, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(out.path().join("far"), "x").unwrap();
        fs::write(dir.path().join(".env"), "A=1").unwrap();
        std::os::unix::fs::symlink(out.path().join("far"), dir.path().join("a.txt")).unwrap();
        std::os::unix::fs::symlink(dir.path().join(".env"), dir.path().join("b.txt")).unwrap();
        let (sent, left) = files(dir.path(), &all(&["a.txt", "b.txt"]));
        assert!(sent.is_empty() && left[0].contains("out of the project") && left[1].contains("secret"), "{left:?}");
    }

    #[test]
    fn names_that_tell_of_secrets() {
        for s in ["config/credentials.json", "a/.ssh/known", "server.pem", "prod.env", "ID_RSA", "api_token.txt"] {
            assert!(secret(s), "{s}");
        }
        for s in ["src/token.rs", "tokenizer.json.md", "password_reset.py", "env.rs", "keys.ts"] {
            assert!(!secret(s), "{s}");
        }
    }

    #[test]
    fn changes_of_secret_files_are_left_out() {
        let part =
            |name: &str, line: &str| format!("diff --git a/{name} b/{name}\n--- a/{name}\n@@ -1 +1 @@\n+{line}\n");
        let key = format!("AKIA{}", "A1".repeat(10));
        let (sent, left) =
            diff(&[part("a.rs", "x"), part(".env", "B=2"), part("b.rs", &key), part("c.rs", "y")].concat());
        assert_eq!(sent, part("a.rs", "x") + &part("c.rs", "y"));
        assert!(left.len() == 2 && left[0].starts_with(".env:") && left[1].starts_with("b.rs:"), "{left:?}");
        assert_eq!(diff(""), (String::new(), vec![]));
    }

    #[test]
    fn lines_are_numbered() {
        let f = File { path: "a.rs".into(), text: "one\ntwo\n".into() };
        assert_eq!(text(&[f]), "=== a.rs ===\n   1\u{2502} one\n   2\u{2502} two\n\n");
    }
}
