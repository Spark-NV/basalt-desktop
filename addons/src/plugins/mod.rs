//! Plugins made for opencode, which are JavaScript or TypeScript. Each runs in a Node.js of its own (`host/`) that speaks
//! MCP, so that it starts, ends and answers like a server. Follows opencode's `core/src/config/plugin/source.ts`,
//! `plugin/source-directory.ts` and `schema/src/config/plugin.ts`.
mod install;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use basalt_common::util::write_private;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::mcp::config::{self, Config, Named};
use crate::mcp::servers::{Listing, Servers};
use crate::skills::Skill;

pub use install::PARTS;

/// What the host says of a plugin that takes more from opencode's packages than it has (`host/load.mjs`).
pub const NEEDS_PARTS: &str = "It needs opencode's parts for plugins";

const HOST: [(&str, &str); 8] = [
    ("main.mjs", include_str!("host/main.mjs")),
    ("load.mjs", include_str!("host/load.mjs")),
    ("stand-in.mjs", include_str!("host/stand-in.mjs")),
    ("names.mjs", include_str!("host/names.mjs")),
    ("messages.mjs", include_str!("host/messages.mjs")),
    ("tools.mjs", include_str!("host/tools.mjs")),
    ("context.mjs", include_str!("host/context.mjs")),
    ("effects.mjs", include_str!("host/effects.mjs")),
];

/// A plugin the user added.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Plugin {
    /// The full path of its folder or file, or what npm knows it by.
    pub target: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub options: Value,
    #[serde(default)]
    pub on: bool,
    /// The tools that run without asking.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
}

impl Plugin {
    pub fn is_package(&self) -> bool {
        !Path::new(&self.target).is_absolute()
    }
}

/// A plugin opencode or a project has, which is not added yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Offered {
    pub plugin: Plugin,
    /// The file or folder it was found in.
    pub from: PathBuf,
}

/// What a plugin says about itself when it started.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct About {
    pub id: String,
    /// Where it changes what happens in a chat.
    pub hooks: Vec<String>,
    /// What it wants that Basalt has not.
    pub missing: Vec<String>,
    servers: Vec<Value>,
}

impl About {
    pub fn of(listing: &Listing) -> Self {
        listing.instructions.as_deref().and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default()
    }
}

pub struct Plugins {
    root: PathBuf,
    home: PathBuf,
    /// opencode's own folder for settings.
    config: PathBuf,
    saved: Mutex<Vec<Plugin>>,
    host: OnceLock<Result<PathBuf, String>>,
    pub running: Arc<Servers>,
}

impl Plugins {
    pub fn load(root: &Path, home: &Path, config: &Path) -> Result<Self, String> {
        let file = root.join("plugins.json");
        let saved = match std::fs::read(&file) {
            Ok(t) => serde_json::from_slice(&t).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        Ok(Plugins {
            root: root.to_path_buf(),
            home: home.to_path_buf(),
            config: config.to_path_buf(),
            saved: Mutex::new(saved),
            host: OnceLock::new(),
            running: Servers::new("Plugin", root.join("plugin-tools.json"), home.to_path_buf()),
        })
    }

    pub fn all(&self) -> Vec<Plugin> {
        self.saved.lock().unwrap().clone()
    }
    pub fn on(&self) -> Vec<Plugin> {
        self.all().into_iter().filter(|p| p.on).collect()
    }

    fn change<T>(&self, f: impl FnOnce(&mut Vec<Plugin>) -> Result<T, String>) -> Result<T, String> {
        let mut saved = self.saved.lock().unwrap();
        let mut new = saved.clone();
        let done = f(&mut new)?;
        if new != *saved {
            let text = serde_json::to_vec_pretty(&new).map_err(|e| e.to_string())?;
            write_private(&self.root.join("plugins.json"), &text)?;
            *saved = new;
        }
        Ok(done)
    }
    fn change_one(&self, target: &str, f: impl FnOnce(&mut Plugin)) -> Result<(), String> {
        self.change(|all| {
            let one = all.iter_mut().find(|p| p.target == target);
            one.map(f).ok_or_else(|| format!("There is no plugin {target}"))
        })
    }

    /// The plugin in `v`, as a config has it: its name or path, or that with options. None for what switches one off or
    /// is opencode's own.
    fn entry(&self, v: &Value, beside: &Path) -> Option<Plugin> {
        let written = v.as_str().or(v["package"].as_str())?.trim();
        if written.is_empty() || written.starts_with(['-', '*']) || written.starts_with("opencode.") {
            return None;
        }
        let path = match written.strip_prefix("file://") {
            Some(p) => Some(PathBuf::from(p)),
            None if written.starts_with("./") || written.starts_with("../") => Some(beside.join(written)),
            None if written == "~" || written.starts_with("~/") => {
                Some(self.home.join(written[1..].trim_start_matches('/')))
            }
            None => Path::new(written).is_absolute().then(|| written.into()),
        };
        let target = path.map_or_else(|| written.to_owned(), |p| plain(&p).to_string_lossy().into_owned());
        let options = v.get("options").filter(|o| o.is_object()).cloned().unwrap_or_default();
        Some(Plugin { target, options, on: false, allow: vec![] })
    }

    /// The plugins of opencode on this computer and in `project` that are not added.
    pub fn offered(&self, project: Option<&Path>) -> Vec<Offered> {
        let mut out: Vec<Offered> = vec![];
        let mut add = |plugin: Plugin, from: &Path| {
            if !out.iter().any(|o| o.plugin.target == plugin.target) {
                out.push(Offered { plugin, from: from.to_path_buf() });
            }
        };
        let dirs = [Some(self.config.clone()), project.map(|p| p.join(".opencode"))];
        for dir in dirs.into_iter().flatten().flat_map(|d| [d.join("plugin"), d.join("plugins")]) {
            let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| is_one(p))
                .collect();
            found.sort();
            for path in found {
                let target = path.to_string_lossy().into_owned();
                add(Plugin { target, options: Value::Null, on: false, allow: vec![] }, &dir);
            }
        }
        for file in config::files(&self.home, &self.config, project) {
            let named = file.file_name().is_some_and(|n| n.to_string_lossy().starts_with("opencode.json"));
            let text = named.then(|| std::fs::read_to_string(&file).ok()).flatten();
            let Some(v) = text.and_then(|t| config::json(&t).ok()) else { continue };
            let beside = file.parent().unwrap_or(&self.home);
            for one in v["plugins"].as_array().into_iter().flatten().filter_map(|v| self.entry(v, beside)) {
                add(one, &file);
            }
        }
        let known = self.all();
        out.retain(|o| !known.iter().any(|k| k.target == o.plugin.target));
        out
    }

    /// Add a plugin, switched off. A package is fetched first.
    pub async fn add(&self, plugin: Plugin) -> Result<(), String> {
        let target = plugin.target.clone();
        if self.all().iter().any(|p| p.target == target) {
            return Ok(());
        }
        if plugin.is_package() {
            install::package(&self.folder(&target), &target).await?;
        } else if !is_one(Path::new(&target)) {
            return Err(format!("{target} is not a folder, and no .js or .ts file"));
        }
        self.change(|all| {
            all.push(plugin);
            Ok(())
        })
    }

    /// The plugin in what the user wrote: a path, the name of a package, or its entry in opencode's config.
    pub fn pasted(&self, text: &str) -> Result<Plugin, String> {
        let text = text.trim();
        let v = if text.starts_with('{') { config::json(text)? } else { json!(text) };
        self.entry(&v, &self.home).ok_or_else(|| "Give the full path of a plugin, or the name of its package".into())
    }

    /// Fetch what a package is now. The one before stays when that fails.
    pub async fn update(&self, target: &str) -> Result<(), String> {
        let plugin = self.all().into_iter().find(|p| p.target == target && p.is_package());
        let plugin = plugin.ok_or_else(|| format!("{target} is not a package"))?;
        self.running.stop(Some(target)).await;
        install::package(&self.folder(&plugin.target), target).await
    }

    pub async fn switch(&self, target: &str, on: bool) -> Result<(), String> {
        self.change_one(target, |p| p.on = on)?;
        if !on {
            self.running.stop(Some(target)).await;
        }
        Ok(())
    }

    pub fn allow(&self, target: &str, tool: &str, yes: bool) -> Result<(), String> {
        self.change_one(target, |p| {
            p.allow.retain(|t| t != tool);
            if yes {
                p.allow.push(tool.to_owned());
            }
        })
    }

    /// Forget a plugin. What was fetched of a package goes; a folder of the user stays as it is.
    pub async fn remove(&self, target: &str) -> Result<(), String> {
        self.change(|all| {
            all.retain(|p| p.target != target);
            Ok(())
        })?;
        self.running.stop(Some(target)).await;
        let configs: Vec<Config> = self.all().iter().filter_map(|p| self.config(p).ok()).collect();
        self.running.keep_only(configs.iter());
        install::remove(&self.folder(target))
    }

    fn folder(&self, target: &str) -> PathBuf {
        self.root.join("plugins").join(install::label(target))
    }
    fn shared(&self) -> PathBuf {
        self.root.join("plugins/opencode-parts")
    }

    /// Whether opencode's own packages for plugins are here.
    pub fn has_parts(&self) -> bool {
        self.shared().join("node_modules/effect").is_dir()
    }
    pub async fn fetch_parts(&self) -> Result<(), String> {
        install::parts(&self.shared()).await?;
        // those that run have done without
        self.running.stop(None).await;
        Ok(())
    }

    /// The host's own files, written once by each run of the Agent.
    fn host(&self) -> Result<PathBuf, String> {
        let write = || {
            let dir = self.root.join("plugin-host");
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            for (name, text) in HOST {
                let file = dir.join(name);
                if std::fs::read_to_string(&file).ok().as_deref() != Some(text) {
                    basalt_common::util::write_atomic(&file, text.as_bytes())?;
                }
            }
            Ok(dir.join("main.mjs"))
        };
        self.host.get_or_init(write).clone()
    }

    /// How a plugin is started. It differs once the plugin's files changed, so the next use starts it anew.
    pub fn config(&self, plugin: &Plugin) -> Result<Config, String> {
        let (directory, name) = if plugin.is_package() {
            let dir = self.folder(&plugin.target);
            let name = install::name(&dir).ok_or_else(|| format!("{} is not here. Update it.", plugin.target))?;
            (dir, Some(name))
        } else {
            (PathBuf::from(&plugin.target), None)
        };
        let seen = changed(&directory, 2);
        let spec = json!({"target": plugin.target, "directory": directory, "name": name, "options": plugin.options,
            "shared": self.shared(), "data": self.root.join("plugin-data"), "version": env!("CARGO_PKG_VERSION"),
            "seen": seen});
        let spec = base64::engine::general_purpose::STANDARD.encode(spec.to_string());
        let host = self.host()?;
        let config = json!({"type": "local", "command": ["node", host], "environment": {"BASALT_PLUGIN": spec},
            "protocol": "legacy"});
        serde_json::from_value(config).map_err(|e| e.to_string())
    }

    /// What a plugin has for a chat in `project`; None when it never ran as it is now.
    pub fn listing(&self, plugin: &Plugin, project: Option<&Path>) -> Option<Arc<Listing>> {
        let config = self.config(plugin).ok()?;
        self.running.listing(&plugin.target, project.unwrap_or(&self.home), &config)
    }

    /// The skills that the plugins which are on bring.
    pub fn skills(&self, project: Option<&Path>) -> Vec<Skill> {
        let read = |v: &Value| {
            let word = |k: &str| v[k].as_str().map(str::to_owned);
            Some(Skill {
                id: word("id")?,
                name: word("name").or(word("id"))?,
                description: word("description"),
                autoinvoke: v["autoinvoke"].as_bool(),
                path: word("path").unwrap_or_default().into(),
                content: word("content")?,
            })
        };
        let listings = self.on().into_iter().filter_map(|p| self.listing(&p, project));
        listings.flat_map(|l| l.skills.iter().filter_map(read).collect::<Vec<_>>()).collect()
    }

    /// The MCP servers that the plugins which are on would add, and where each plugin is.
    pub fn servers(&self, project: Option<&Path>) -> Vec<(Named, PathBuf)> {
        let mut out = vec![];
        for p in self.on() {
            let Some(listing) = self.listing(&p, project) else { continue };
            for s in About::of(&listing).servers {
                let Some(name) = s["name"].as_str() else { continue };
                let found = config::servers(&json!({"mcp": {name: s["config"]}})).0;
                out.extend(found.into_iter().map(|n| (n, PathBuf::from(&p.target))));
            }
        }
        out
    }
}

/// A path without its `.` and `..`.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out
}

/// Whether a path can be a plugin: a folder, or a file of JavaScript or TypeScript.
fn is_one(path: &Path) -> bool {
    path.is_dir()
        || (path.is_file() && path.extension().is_some_and(|e| ["js", "ts", "mjs", "mts"].iter().any(|k| e == *k)))
}

/// When the newest file of a plugin was written, in milliseconds. What its packages hold is left out.
fn changed(path: &Path, depth: usize) -> u64 {
    let Ok(about) = std::fs::metadata(path) else { return 0 };
    let time =
        about.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
    if !about.is_dir() || depth == 0 {
        return time;
    }
    let inside = std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path());
    let inside = inside.filter(|p| !p.file_name().is_some_and(|n| n == "node_modules" || n == ".git"));
    inside.map(|p| changed(&p, depth - 1)).fold(time, u64::max)
}

#[cfg(all(test, unix))]
#[path = "tests.rs"]
mod tests;
