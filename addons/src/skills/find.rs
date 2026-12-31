//! Where skills are and what each file says. A skill found later takes the place of an earlier one with the same id.
//! Follows opencode's packages/core/src/config/plugin/skill.ts, skill-scan.ts, skill-file.ts and config/discovery.ts.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_yaml_ng::Value;

use super::{markdown, Skill};

pub const SKILL_FILE: &str = "SKILL.md";
const DEPTH_MAX: usize = 6;
/// Folders that hold no skills of their own.
const IGNORED: [&str; 5] = ["node_modules", ".git", ".venv", "venv", "__pycache__"];

/// Where a chat's skills come from.
#[derive(Clone, Debug, Default)]
pub struct Roots {
    pub home: PathBuf,
    /// opencode's own folder, usually ~/.config/opencode.
    pub config: PathBuf,
    /// The folder the chat works in.
    pub project: Option<PathBuf>,
    /// Basalt's own skills folder.
    pub own: PathBuf,
    /// Folders the user added, and those of skills from the web.
    pub added: Vec<PathBuf>,
}

/// The folders to look for skills in, the ones that win last: Claude's, those of .agents, opencode's, Basalt's, and
/// what the user added. Of each kind the user's own come first, then the project's from the outermost folder in.
pub fn folders(r: &Roots) -> Vec<PathBuf> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (claude, agents) = (r.home.join(".claude"), r.home.join(".agents"));
    let own = [real(&claude), real(&agents), real(&r.config)];
    let mut parents: Vec<&Path> = r.project.iter().flat_map(|p| p.ancestors()).collect();
    parents.reverse();
    // the user's own folders do not come back in as those of a project below them
    let nested =
        |name: &str| parents.iter().map(|p| p.join(name)).filter(|p| !own.contains(&real(p))).collect::<Vec<_>>();
    let mut out: Vec<PathBuf> = Vec::new();
    out.extend(std::iter::once(claude).chain(nested(".claude")).map(|p| p.join("skills")));
    out.extend(std::iter::once(agents).chain(nested(".agents")).map(|p| p.join("skills")));
    for p in std::iter::once(r.config.clone()).chain(nested(".opencode")) {
        out.extend([p.join("skill"), p.join("skills")]);
    }
    out.push(r.own.clone());
    out.extend(r.added.iter().cloned());
    // one that a link names a second time counts once
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| p.is_dir() && seen.insert(real(p)));
    out
}

/// Every skill in these folders, in their order: two may have the same id.
pub fn load(folders: &[PathBuf]) -> Vec<Skill> {
    let mut out: Vec<Skill> = Vec::new();
    for dir in folders {
        for file in scan(dir) {
            let Ok(text) = std::fs::read(&file) else { continue };
            let known = out.iter().any(|s| s.path == file);
            out.extend(parse(dir, &file, &String::from_utf8_lossy(&text)).filter(|_| !known));
        }
    }
    out
}

/// One skill for each id, the last of those that have it.
pub fn by_id(skills: impl IntoIterator<Item = Skill>) -> Vec<Skill> {
    skills.into_iter().map(|s| (s.id.clone(), s)).collect::<BTreeMap<_, _>>().into_values().collect()
}

/// The skill files below `root`: every SKILL.md, whose folder is not searched further, and the Markdown files at the top.
fn scan(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut level = vec![root.to_path_buf()];
    for depth in 0..=DEPTH_MAX {
        for dir in std::mem::take(&mut level) {
            let mut files = Vec::new();
            let mut dirs = Vec::new();
            for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || IGNORED.contains(&name.as_str()) {
                    continue;
                }
                // a link counts as what it leads to
                match std::fs::metadata(e.path()) {
                    Ok(m) if m.is_dir() => dirs.push(e.path()),
                    Ok(m) if m.is_file() => files.push((name, e.path())),
                    _ => {}
                }
            }
            if let Some((_, f)) = files.iter().find(|(n, _)| n == SKILL_FILE) {
                out.push(f.clone());
                continue;
            }
            if depth == 0 {
                out.extend(files.into_iter().filter(|(n, _)| n.ends_with(".md")).map(|(_, f)| f));
            }
            level.extend(dirs);
        }
    }
    out.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    out
}

/// The files of a skill's folder besides SKILL.md files, the first `most` of them by path.
pub(super) fn files(root: &Path, most: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(dir) = open.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            match e.file_type() {
                Ok(t) if t.is_dir() && !IGNORED.iter().any(|i| name == *i) => open.push(e.path()),
                Ok(t) if t.is_file() && name != SKILL_FILE => out.push(e.path()),
                _ => {}
            }
        }
    }
    out.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    out.truncate(most);
    out
}

/// The skill in `text`, the file `path` found in the skills folder `root`. None when its header cannot be used.
fn parse(root: &Path, path: &Path, text: &str) -> Option<Skill> {
    if text.is_empty() {
        return None;
    }
    let (data, content) = markdown::parse(text)?;
    if !matches!(data, Value::Mapping(_)) {
        return None;
    }
    let words = |key: &str| match data.get(key) {
        None => Some(None),
        Some(Value::String(s)) => Some(Some(s.clone())),
        Some(_) => None,
    };
    let (name, description) = (words("name")?, words("description")?);
    let name_of = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent()?;
    let file = name_of(path);
    let id = if dir == root && file != SKILL_FILE { file.trim_end_matches(".md").to_owned() } else { name_of(dir) };
    let asked = data.get("metadata").and_then(|m| switch(m.get("opencode/autoinvoke")));
    let by_hand = switch(data.get("disable-model-invocation")) == Some(true);
    Some(Skill {
        name: name.unwrap_or_else(|| id.clone()),
        id,
        description,
        autoinvoke: asked.or(by_hand.then_some(false)),
        path: path.to_path_buf(),
        content,
    })
}

/// A yes or no as people write it.
fn switch(v: Option<&Value>) -> Option<bool> {
    let said = match v? {
        Value::Bool(b) => return Some(*b),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_lowercase(),
        _ => return None,
    };
    match said.as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, description: &str) {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        std::fs::write(
            dir.join(name).join(SKILL_FILE),
            format!("---\nname: {name}\ndescription: {description}\n---\n# {name}"),
        )
        .unwrap();
    }
    fn deploy(header: &str) -> Option<Skill> {
        parse(Path::new("/r/skills"), Path::new("/r/skills/deploy/SKILL.md"), &format!("---\n{header}\n---\n# deploy"))
    }

    // opencode: test/config/skill.test.ts, "SkillFile.parse"
    #[test]
    fn disable_model_invocation_keeps_a_skill_to_the_user() {
        let auto = |h: &str| deploy(h).unwrap().autoinvoke;
        assert_eq!(auto("disable-model-invocation: true"), Some(false));
        assert_eq!(auto("disable-model-invocation: yes"), Some(false));
        assert_eq!(auto("disable-model-invocation: false"), None);
        assert_eq!(auto("disable-model-invocation: maybe"), None);
        assert_eq!(auto("disable-model-invocation: true\nmetadata:\n  opencode/autoinvoke: true"), Some(true));
    }
    #[test]
    fn ids_come_from_the_folder_or_the_file() {
        let (root, manual) = (Path::new("/r/skills"), Path::new("/r/skills/manual"));
        let text =
            "---\nname: Manual\ndescription: Manual only\nmetadata:\n  opencode/autoinvoke: false\n---\n# manual";
        let want = Skill {
            id: "manual".into(),
            name: "Manual".into(),
            description: Some("Manual only".into()),
            autoinvoke: Some(false),
            path: manual.join(SKILL_FILE),
            content: "# manual".into(),
        };
        assert_eq!(parse(root, &manual.join(SKILL_FILE), text), Some(want));
        assert_eq!(parse(root, &root.join("foo.md"), "# foo").unwrap().id, "foo");
        let bare = parse(manual, &manual.join(SKILL_FILE), "# manual").unwrap();
        assert_eq!((bare.id.as_str(), bare.name.as_str()), ("manual", "manual"));
        assert_eq!(parse(root, &root.join("b.md"), "---\ndescription: foo: bar\nmetadata: [\n---\n# b"), None);
        assert_eq!(deploy("name: 12"), None, "a name is words");
    }

    // opencode: test/config/skill.test.ts, "ConfigSkillPlugin.Plugin"
    #[test]
    fn a_later_folder_wins_and_folders_keep_their_order() {
        let tmp = tempfile::tempdir().unwrap();
        let at = |p: &str| tmp.path().join(p);
        let roots = Roots {
            home: at("home"),
            config: at("home/.config/opencode"),
            project: Some(at("home/repo/.worktrees/feature")),
            own: at("own"),
            added: vec![at("shared")],
        };
        let want = [
            "home/.claude/skills",
            "home/repo/.claude/skills",
            "home/.agents/skills",
            "home/repo/.agents/skills",
            "home/repo/.worktrees/feature/.agents/skills",
            "home/.config/opencode/skill",
            "home/.config/opencode/skills",
            "home/repo/.opencode/skills",
            "own",
            "shared",
        ]
        .map(at);
        for dir in &want {
            write(dir, "review", &dir.display().to_string());
        }
        assert_eq!(folders(&roots), want);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&want[8], at("home/repo/.opencode/skill")).unwrap();
            assert_eq!(folders(&roots).len(), want.len());
            std::fs::remove_file(at("home/repo/.opencode/skill")).unwrap();
        }
        for left in (1..=want.len()).rev() {
            let found = by_id(load(&folders(&roots)));
            assert_eq!((found.len(), &found[0].path), (1, &want[left - 1].join("review/SKILL.md")));
            std::fs::remove_dir_all(&want[left - 1]).unwrap();
        }
        assert!(load(&folders(&roots)).is_empty());
    }
    #[test]
    fn a_scan_stops_at_a_skill_and_passes_over_hidden_and_foreign_folders() {
        let tmp = tempfile::tempdir().unwrap();
        for dir in ["deploy", "deploy/inner", ".hidden", "node_modules/x", "a/b/c/d/e/f", "a/b/c/d/e/f2/g"] {
            write(tmp.path(), dir, "x");
        }
        std::fs::write(tmp.path().join("flat.md"), "# flat").unwrap();
        std::fs::write(tmp.path().join("a/notes.md"), "# not one").unwrap();
        std::fs::write(tmp.path().join("empty.md"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(tmp.path().join("deploy"), tmp.path().join("linked")).unwrap();
        let ids: Vec<_> = by_id(load(&[tmp.path().into()])).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, if cfg!(unix) { vec!["deploy", "f", "flat", "linked"] } else { vec!["deploy", "f", "flat"] });
    }
}
