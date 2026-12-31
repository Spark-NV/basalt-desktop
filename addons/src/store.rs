//! Which add-ons there are and which the user switched on, kept in addons.json in the Agent's data folder. What is found
//! on the computer is off until the user switches it on.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use basalt_common::util::write_private;
use serde::{Deserialize, Serialize};

use crate::mcp::config::{self, Config, Named};
use crate::mcp::servers::Servers;
use crate::plugins::Plugins;
use crate::skills::{self, remote, Roots, Skill};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
struct Saved {
    /// The files of the skills that are on. A project's skill never takes the place of one that is on by its name alone.
    skills: Vec<PathBuf>,
    /// The folders and web addresses the user added, as typed.
    sources: Vec<String>,
    servers: Vec<Added>,
    web: Web,
}

/// Whether models may read web pages, and the sites they read without asking.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Web {
    pub on: bool,
    pub sites: Vec<String>,
}

/// An MCP server the user added.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Added {
    pub name: String,
    pub config: Config,
    pub on: bool,
    /// The tools that run without asking.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
}

/// An MCP server another program of the user is set up with.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub server: Named,
    /// The file it is in.
    pub from: PathBuf,
}

/// A place the user added skills from.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Source {
    pub source: String,
    pub web: bool,
    /// How many skills it has here.
    pub skills: usize,
}

/// A skill of this computer, on or off.
#[derive(Clone, Debug)]
pub struct Found {
    pub skill: Skill,
    pub on: bool,
}

pub struct Store {
    file: PathBuf,
    cache: PathBuf,
    /// Where Basalt looks, without a project and without what the user added.
    base: Roots,
    saved: Mutex<Saved>,
    /// The servers that run.
    pub running: Arc<Servers>,
    pub plugins: Plugins,
}

/// The home folder and opencode's config folder of this user.
fn places() -> (PathBuf, PathBuf) {
    let dir = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = dir(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    let config = dir("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    (home, config.join("opencode"))
}

impl Store {
    /// The add-ons kept in `root`, the Agent's data folder.
    pub fn load(root: &Path) -> Result<Self, String> {
        let (home, config) = places();
        Self::with(root, home, config)
    }

    pub fn with(root: &Path, home: PathBuf, config: PathBuf) -> Result<Self, String> {
        let file = root.join("addons.json");
        let saved = match std::fs::read(&file) {
            Ok(t) => serde_json::from_slice(&t).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        let running = Servers::new("MCP server", root.join("mcp-tools.json"), home.clone());
        let plugins = Plugins::load(root, &home, &config)?;
        let base = Roots { home, config, own: root.join("skills"), ..Default::default() };
        Ok(Store { file, cache: root.join("skill-cache"), base, saved: Mutex::new(saved), running, plugins })
    }

    /// Change what is saved; nothing changes when it cannot be written.
    fn change(&self, f: impl FnOnce(&mut Saved)) -> Result<(), String> {
        let mut saved = self.saved.lock().unwrap();
        let mut new = saved.clone();
        f(&mut new);
        if new != *saved {
            write_private(&self.file, &serde_json::to_vec_pretty(&new).map_err(|e| e.to_string())?)?;
            *saved = new;
        }
        Ok(())
    }

    /// The folder for skills of the user's own.
    pub fn own(&self) -> &Path {
        &self.base.own
    }

    fn folders_of(&self, source: &str) -> Vec<PathBuf> {
        match remote::base(source) {
            Ok(url) => remote::kept(&self.cache, &url),
            Err(_) => vec![self.path_of(source)],
        }
    }

    fn path_of(&self, source: &str) -> PathBuf {
        match source.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
                self.base.home.join(rest.trim_start_matches(['/', '\\']))
            }
            _ => PathBuf::from(source),
        }
    }

    /// Every skill for a chat in `project`, or in none.
    pub fn skills(&self, project: Option<&Path>) -> Vec<Found> {
        let saved = self.saved.lock().unwrap().clone();
        let added = saved.sources.iter().flat_map(|s| self.folders_of(s)).collect();
        let roots = Roots { project: project.map(Path::to_path_buf), added, ..self.base.clone() };
        let found = skills::load(&skills::folders(&roots)).into_iter();
        found.map(|skill| Found { on: saved.skills.contains(&skill.path), skill }).collect()
    }

    /// The skills that are on for a chat in `project`, one for each id.
    pub fn active(&self, project: Option<&Path>) -> Vec<Skill> {
        let brought = self.plugins.skills(project);
        if self.saved.lock().unwrap().skills.is_empty() {
            return skills::by_id(brought);
        }
        let on = self.skills(project).into_iter().filter(|f| f.on).map(|f| f.skill);
        skills::by_id(brought.into_iter().chain(on))
    }

    /// End everything that runs.
    pub async fn close(&self) {
        tokio::join!(self.running.stop(None), self.plugins.running.stop(None));
    }

    pub fn switch_skills(&self, paths: &[PathBuf], on: bool) -> Result<(), String> {
        self.change(|s| {
            s.skills.retain(|p| !paths.contains(p));
            if on {
                s.skills.extend(paths.iter().cloned());
            }
        })
    }

    pub fn sources(&self) -> Vec<Source> {
        let list = self.saved.lock().unwrap().sources.clone();
        let count = |s: &str| skills::load(&self.folders_of(s)).len();
        list.into_iter().map(|s| Source { web: remote::base(&s).is_ok(), skills: count(&s), source: s }).collect()
    }

    /// Add a folder, or a web address whose skills are fetched first. Answers what could not be fetched.
    pub async fn add_source(&self, source: &str) -> Result<Vec<String>, String> {
        let source = source.trim();
        let failed = match remote::base(source) {
            Ok(url) => remote::pull(&self.cache, &url).await?,
            Err(_) => {
                let dir = self.path_of(source);
                if !dir.is_absolute() {
                    return Err(format!("{source}: give the folder's full path, or a web address"));
                }
                if !dir.is_dir() {
                    return Err(format!("{source} is not a folder"));
                }
                vec![]
            }
        };
        self.change(|s| {
            if !s.sources.iter().any(|x| x == source) {
                s.sources.push(source.into());
            }
        })?;
        Ok(failed)
    }

    /// Forget a source. What was fetched from the web goes; a folder stays as it is.
    pub fn remove_source(&self, source: &str) -> Result<(), String> {
        self.change(|s| s.sources.retain(|x| x != source))?;
        if let Ok(url) = remote::base(source) {
            let dir = remote::place(&self.cache, &url);
            if dir.is_dir() {
                std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
        }
        Ok(())
    }

    /// Fetch what the added web addresses offer now. Answers what could not be fetched.
    pub async fn refresh(&self) -> Vec<String> {
        let list = self.saved.lock().unwrap().sources.clone();
        let mut failed = Vec::new();
        for url in list.iter().filter_map(|s| remote::base(s).ok()) {
            match remote::pull(&self.cache, &url).await {
                Ok(f) => failed.extend(f),
                Err(e) => failed.push(e),
            }
        }
        failed
    }

    pub fn web(&self) -> Web {
        self.saved.lock().unwrap().web.clone()
    }
    pub fn switch_web(&self, on: bool) -> Result<(), String> {
        self.change(|s| s.web.on = on)
    }
    /// Whether a site is read without asking.
    pub fn allow_site(&self, site: &str, on: bool) -> Result<(), String> {
        self.change(|s| {
            s.web.sites.retain(|x| x != site);
            if on {
                s.web.sites.push(site.to_owned());
            }
        })
    }

    pub fn servers(&self) -> Vec<Added> {
        self.saved.lock().unwrap().servers.clone()
    }

    /// The servers other programs are set up with, on this computer and in `project`, that are not added yet.
    pub fn offered(&self, project: Option<&Path>) -> Vec<Offered> {
        let added = self.servers();
        let mut out: Vec<Offered> = vec![];
        for from in config::files(&self.base.home, &self.base.config, project) {
            let Ok(text) = std::fs::read_to_string(&from) else { continue };
            for server in config::json(&text).map(|v| config::servers(&v).0).unwrap_or_default() {
                let known = added.iter().any(|a| a.name == server.name && a.config == server.config)
                    || out.iter().any(|o| o.server == server);
                if !known {
                    out.push(Offered { server, from: from.clone() });
                }
            }
        }
        for (server, from) in self.plugins.servers(project) {
            if !added.iter().any(|a| a.name == server.name && a.config == server.config) {
                out.push(Offered { server, from });
            }
        }
        out
    }

    /// Add servers, switched off. One that is there with the same name and settings stays as it is.
    pub fn add_servers(&self, servers: Vec<Named>) -> Result<(), String> {
        let mut new = self.servers();
        for Named { name, config } in servers {
            let name = name.trim().to_owned();
            if name.is_empty() {
                return Err("A server needs a name".into());
            }
            match new.iter().find(|a| a.name == name) {
                Some(a) if a.config == config => {}
                Some(_) => return Err(format!("There is another server called {name}. Remove it first.")),
                None => new.push(Added { name, config, on: false, allow: vec![] }),
            }
        }
        self.change(|s| s.servers = new)
    }

    /// Change the server called `name`.
    fn change_server(&self, name: &str, f: impl FnOnce(&mut Added)) -> Result<(), String> {
        let mut found = false;
        self.change(|s| {
            if let Some(a) = s.servers.iter_mut().find(|a| a.name == name) {
                found = true;
                f(a);
            }
        })?;
        found.then_some(()).ok_or_else(|| format!("There is no server called {name}"))
    }

    /// Switch a server on or off. One that is off is ended.
    pub async fn switch_server(&self, name: &str, on: bool) -> Result<(), String> {
        self.change_server(name, |a| a.on = on)?;
        if !on {
            self.running.leave(name);
            self.running.stop(Some(name)).await;
        }
        Ok(())
    }

    /// Whether a tool of a server runs without asking.
    pub fn allow_tool(&self, name: &str, tool: &str, yes: bool) -> Result<(), String> {
        self.change_server(name, |a| {
            a.allow.retain(|t| t != tool);
            if yes {
                a.allow.push(tool.to_owned());
            }
        })
    }

    pub async fn remove_server(&self, name: &str) -> Result<(), String> {
        self.change(|s| s.servers.retain(|a| a.name != name))?;
        self.running.keep_only(self.servers().iter().map(|a| &a.config));
        self.running.sign_out(name).await
    }

    /// The file or folder a full path names inside the folder of one of `skills`; None for any other path. A link that
    /// leads out of the skill does not count.
    pub fn inside(skills: &[Skill], path: &str) -> Option<PathBuf> {
        let path = Path::new(path);
        if !path.is_absolute() {
            return None;
        }
        let real = std::fs::canonicalize(path).ok()?;
        let of = |s: &Skill| {
            let whole = if s.owns_folder() { s.folder() } else { &s.path };
            std::fs::canonicalize(whole).is_ok_and(|w| real.starts_with(w))
        };
        skills.iter().any(of).then_some(real)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str) -> PathBuf {
        let dir = dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), format!("---\ndescription: d\n---\n{}", dir.display())).unwrap();
        dir.join("SKILL.md")
    }
    fn store(root: &Path) -> Store {
        Store::with(&root.join("data"), root.join("home"), root.join("home/.config/opencode")).unwrap()
    }

    #[tokio::test]
    async fn found_skills_are_off_until_switched_on_and_stay_as_set() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, project) = (tmp.path().join("home"), tmp.path().join("p"));
        std::fs::create_dir_all(tmp.path().join("data")).unwrap();
        let mine = write(&home.join(".agents/skills"), "review");
        let theirs = write(&project.join(".agents/skills"), "review");
        let s = store(tmp.path());
        assert!(s.active(Some(&project)).is_empty());
        assert_eq!(s.skills(None).len(), 1);
        assert_eq!(s.skills(Some(&project)).len(), 2);
        s.switch_skills(std::slice::from_ref(&mine), true).unwrap();
        // a project cannot put its own skill in the place of one that is on
        assert_eq!(s.active(Some(&project))[0].path, mine);
        s.switch_skills(std::slice::from_ref(&theirs), true).unwrap();
        let s = store(tmp.path());
        assert_eq!(s.active(Some(&project)).iter().map(|s| &s.path).collect::<Vec<_>>(), [&theirs]);
        assert_eq!(s.active(None)[0].path, mine);
        s.switch_skills(&[mine, theirs], false).unwrap();
        assert!(s.active(Some(&project)).is_empty());
    }
    #[tokio::test]
    async fn a_source_is_a_folder_that_exists_or_a_site() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("data")).unwrap();
        write(&tmp.path().join("home/shared"), "deploy");
        let s = store(tmp.path());
        for bad in ["", "shared", "/no/such/folder", "~nobody/x"] {
            assert!(s.add_source(bad).await.is_err(), "{bad}");
        }
        assert_eq!(s.add_source(" ~/shared ").await, Ok(vec![]));
        s.add_source("~/shared").await.unwrap();
        assert_eq!(s.sources(), [Source { source: "~/shared".into(), web: false, skills: 1 }]);
        assert_eq!(s.skills(None)[0].skill.id, "deploy");
        s.remove_source("~/shared").unwrap();
        assert!(s.skills(None).is_empty() && tmp.path().join("home/shared/deploy/SKILL.md").exists());
    }
    #[tokio::test]
    async fn servers_are_added_off_and_found_where_other_programs_keep_them() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, project) = (tmp.path().join("home"), tmp.path().join("p"));
        for dir in [&tmp.path().join("data"), &home.join(".config/opencode"), &project] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let theirs = r#"{"mcp": {"rea": {"type": "local", "command": ["rea"], "environment": {"KEY": "x"}},}} // mine"#;
        std::fs::write(home.join(".config/opencode/opencode.json"), theirs).unwrap();
        std::fs::write(home.join(".claude.json"), "broken").unwrap();
        std::fs::write(project.join(".mcp.json"), r#"{"mcpServers": {"site": {"command": "site"}}}"#).unwrap();
        let s = store(tmp.path());
        let names = |s: &Store, p| s.offered(p).into_iter().map(|o| o.server.name).collect::<Vec<_>>();
        assert_eq!(
            (names(&s, None), names(&s, Some(&project))),
            (vec!["rea".into()], vec!["rea".into(), "site".into()])
        );
        s.add_servers(vec![s.offered(None).remove(0).server]).unwrap();
        assert!(names(&s, None).is_empty() && !s.servers()[0].on);
        s.add_servers(config::pasted(r#"{"rea": {"command": "rea", "env": {"KEY": "x"}}}"#).unwrap()).unwrap();
        let e = s.add_servers(config::pasted(r#"{"b": {"command": "b"}, "rea": {"command": "other"}}"#).unwrap());
        assert!(e.unwrap_err().contains("another server called rea") && s.servers().len() == 1, "all or none");
        s.switch_server("rea", true).await.unwrap();
        s.allow_tool("rea", "look", true).unwrap();
        assert!(s.switch_server("none", true).await.is_err());
        let s = store(tmp.path());
        assert_eq!((s.servers()[0].on, &s.servers()[0].allow), (true, &vec!["look".to_owned()]));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(tmp.path().join("data/addons.json")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "settings of servers hold keys");
        }
        s.allow_tool("rea", "look", false).unwrap();
        s.remove_server("rea").await.unwrap();
        assert!(s.servers().is_empty());
    }
    #[cfg(unix)]
    #[test]
    fn only_the_files_of_a_skill_are_inside_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("home/.claude/skills");
        write(&dir, "deploy");
        std::fs::write(dir.join("flat.md"), "x").unwrap();
        std::fs::write(tmp.path().join("secret"), "x").unwrap();
        std::os::unix::fs::symlink(tmp.path().join("secret"), dir.join("deploy/link")).unwrap();
        let skills: Vec<_> = store(tmp.path()).skills(None).into_iter().map(|f| f.skill).collect();
        let inside = |p: &str| Store::inside(&skills, &format!("{}/{p}", dir.display())).is_some();
        assert!(inside("deploy") && inside("deploy/SKILL.md") && inside("flat.md"));
        for out in ["", "deploy/link", "deploy/../../x", "deploy/../../../../secret", "deploy/none"] {
            assert!(!inside(out), "{out}");
        }
        assert!(Store::inside(&skills, "deploy/SKILL.md").is_none());
    }
}
