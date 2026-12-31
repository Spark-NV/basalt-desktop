//! How an MCP server is set up, and reading that from what people paste: opencode's config (`mcp`), the `mcpServers`
//! that most programs use, a command, or a web address. Follows opencode's `schema/src/mcp.ts`, `v1/config/migrate.ts`
//! and `config/variable.ts`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

type Words = BTreeMap<String, String>;

/// A server as opencode's config writes it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Config {
    #[serde(flatten)]
    pub reach: Reach,
    #[serde(default, skip_serializing_if = "Timeout::is_default")]
    pub timeout: Timeout,
    #[serde(default, skip_serializing_if = "Protocol::is_default")]
    pub protocol: Protocol,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Reach {
    /// A program on this computer, spoken to through its standard input and output.
    Local {
        command: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Words::is_empty")]
        environment: Words,
    },
}

/// Milliseconds; None leaves the default.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Timeout {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution: Option<u64>,
}

impl Timeout {
    fn is_default(&self) -> bool {
        *self == Timeout::default()
    }
}

/// Which revision of MCP to speak. `Auto` asks for 2026-07-28 and goes back to the handshake before it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub enum Protocol {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "legacy")]
    Legacy,
    #[serde(rename = "2026-07-28")]
    Modern,
}

impl Protocol {
    fn is_default(&self) -> bool {
        *self == Protocol::Auto
    }
}

/// A server with its name.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Named {
    pub name: String,
    pub config: Config,
}

impl Config {
    fn local(command: Vec<String>) -> Self {
        let reach = Reach::Local { command, cwd: None, environment: Words::new() };
        Config { reach, timeout: Timeout::default(), protocol: Protocol::Auto }
    }

    /// What switching it on starts, in one line.
    pub fn runs(&self) -> String {
        let Reach::Local { command, .. } = &self.reach;
        let quoted = |w: &String| {
            let plain = !w.is_empty() && !w.contains(|c: char| c.is_whitespace() || "\"'\\".contains(c));
            if plain {
                w.clone()
            } else {
                format!("{w:?}")
            }
        };
        command.iter().map(quoted).collect::<Vec<_>>().join(" ")
    }

    /// The names of the settings it is started with. Their values may be secret.
    pub fn given(&self) -> Vec<&str> {
        let Reach::Local { environment, .. } = &self.reach;
        environment.keys().map(String::as_str).collect()
    }

    /// With `{env:NAME}`, `{file:path}` and `${NAME}` filled in, as it is started. What is not there is left empty.
    pub fn filled(&self, home: &Path) -> Config {
        let fill = |s: &String| fill(s, home, &|k| std::env::var(k).ok());
        let mut c = self.clone();
        let Reach::Local { command, cwd, environment } = &mut c.reach;
        command.iter_mut().for_each(|w| *w = fill(w));
        environment.values_mut().for_each(|w| *w = fill(w));
        *cwd = cwd.as_ref().map(fill);
        c
    }
}

fn fill(text: &str, home: &Path, env: &dyn Fn(&str) -> Option<String>) -> String {
    static SLOT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\{file:((?:\{env:[^}]+\}|[^}])+)\}|\{env:([^}]+)\}|\$\{(?:env:)?(\w+)(?::-([^}]*))?\}").unwrap()
    });
    let slots = |c: &regex::Captures| {
        if let Some(path) = c.get(1) {
            let path = fill(path.as_str(), home, env);
            let path = path.strip_prefix("~/").map_or_else(|| home.join(&path), |rest| home.join(rest));
            return std::fs::read_to_string(path).unwrap_or_default().trim().to_owned();
        }
        let name = c.get(2).or(c.get(3)).map_or("", |m| m.as_str());
        let set = env(name).filter(|v| !v.is_empty());
        set.unwrap_or_else(|| c.get(4).map_or("", |m| m.as_str()).to_owned())
    };
    SLOT.replace_all(text, slots).into_owned()
}

/// JSON with comments and trailing commas, as config files have them.
pub fn json(text: &str) -> Result<Value, String> {
    let (mut plain, mut rest) = (String::with_capacity(text.len()), text.trim_start_matches('\u{feff}'));
    while let Some(c) = rest.chars().next() {
        if c == '"' {
            let mut escaped = false;
            let end = rest[1..].find(|c| {
                let ends = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            });
            let end = end.map_or(rest.len(), |i| i + 2);
            plain.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if rest.starts_with("//") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
        } else if rest.starts_with("/*") {
            rest = rest.find("*/").map_or("", |i| &rest[i + 2..]);
        } else {
            if matches!(c, ']' | '}') {
                let kept = plain.trim_end();
                if kept.ends_with(',') {
                    plain.truncate(kept.len() - 1);
                }
            }
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    serde_json::from_str(&plain).map_err(|e| format!("This is not valid JSON: {e}"))
}

/// The servers in a text the user pasted. A command or an address gets a name of its own.
pub fn pasted(text: &str) -> Result<Vec<Named>, String> {
    let text = text.trim();
    if text.starts_with("http://") || text.starts_with("https://") {
        return Err("Online servers do not work yet. Paste the command of a server that runs on this computer.".into());
    }
    if !text.starts_with(['{', '"']) {
        let command = words(text)?;
        if command.is_empty() {
            return Err("Paste a server's command or its JSON settings.".into());
        }
        return Ok(vec![Named { name: name_of(&command), config: Config::local(command) }]);
    }
    // the inside of an object, as many READMEs show it
    let found = json(text).or_else(|e| json(&format!("{{{text}}}")).map_err(|_| e))?;
    let (servers, failed) = servers(&found);
    match failed.into_iter().next() {
        Some(e) => Err(e),
        None if servers.is_empty() => Err("There is no MCP server in this text.".into()),
        None => Ok(servers),
    }
}

/// The servers of a config, and why others in it cannot be used.
pub fn servers(v: &Value) -> (Vec<Named>, Vec<String>) {
    let mcp = &v["mcp"];
    let (map, common) = if let Some(m) = mcp["servers"].as_object().filter(|m| !m.contains_key("type")) {
        (Some(m), timeout(&mcp["timeout"]))
    } else {
        let named = [mcp, &v["mcpServers"], &v["servers"]].into_iter().find_map(Value::as_object);
        (named, Timeout::default())
    };
    let one = v.as_object().filter(|m| map.is_none() && (m.contains_key("command") || m.contains_key("url")));
    if let Some(one) = one {
        return match config(one, common) {
            Ok(config) => {
                let Reach::Local { command, .. } = &config.reach;
                let name = v["name"].as_str().map_or_else(|| name_of(command), str::to_owned);
                (vec![Named { name, config }], vec![])
            }
            Err(e) => (vec![], vec![e]),
        };
    }
    let (mut out, mut failed) = (vec![], vec![]);
    // a bare list of servers counts only when every entry looks like one
    let looks = |v: &Value| v.get("command").is_some() || v.get("url").is_some();
    let bare = v.as_object().filter(|m| m.values().all(looks));
    for (name, x) in map.or(bare).into_iter().flatten() {
        let Some(x) = x.as_object() else {
            failed.push(format!("{name}: these are not a server's settings"));
            continue;
        };
        match config(x, common) {
            Ok(config) => out.push(Named { name: name.clone(), config }),
            // an entry that only switches off a server set up elsewhere
            Err(_) if !x.contains_key("command") && !x.contains_key("url") => {}
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    (out, failed)
}

fn timeout(v: &Value) -> Timeout {
    let n = |k: &str| v[k].as_u64().filter(|n| *n > 0);
    match v.as_u64().filter(|n| *n > 0) {
        Some(all) => Timeout { startup: Some(all), catalog: Some(all), execution: Some(all) },
        None => Timeout { startup: n("startup"), catalog: n("catalog"), execution: n("execution") },
    }
}

fn config(x: &Map<String, Value>, common: Timeout) -> Result<Config, String> {
    let get = |keys: &[&str]| keys.iter().find_map(|k| x.get(*k)).filter(|v| !v.is_null());
    let word = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(_) | Value::Bool(_) => Some(v.to_string()),
        _ => None,
    };
    if get(&["command"]).is_none() {
        return Err(if x.contains_key("url") {
            "Online servers do not work yet".into()
        } else {
            "it has no command".into()
        });
    }
    let list = |v: Option<&Value>| -> Result<Vec<String>, String> {
        match v {
            None => Ok(vec![]),
            Some(Value::Array(a)) => {
                a.iter().map(|w| word(w).ok_or_else(|| "its command is not a list of words".into())).collect()
            }
            Some(v) => word(v).map(|w| vec![w]).ok_or_else(|| "its command is not a list of words".into()),
        }
    };
    let mut command = list(get(&["command"]))?;
    command.extend(list(get(&["args"]))?);
    if command.first().is_none_or(|c| c.trim().is_empty()) {
        return Err("its command is empty".into());
    }
    let mut environment = Words::new();
    for (k, v) in get(&["environment", "env"]).and_then(Value::as_object).into_iter().flatten() {
        environment.insert(k.clone(), word(v).ok_or_else(|| format!("its setting {k} is not a text"))?);
    }
    let own = x.get("timeout").map(timeout).unwrap_or_default();
    let timeout = Timeout {
        startup: own.startup.or(common.startup),
        catalog: own.catalog.or(common.catalog),
        execution: own.execution.or(common.execution),
    };
    let protocol = x.get("protocol").map(|p| serde_json::from_value(p.clone())).transpose();
    let protocol = protocol.map_err(|_| "its protocol is auto, legacy or 2026-07-28")?.unwrap_or_default();
    let cwd = get(&["cwd"]).and_then(word);
    Ok(Config { reach: Reach::Local { command, cwd, environment }, timeout, protocol })
}

/// A command line as words, with quotes and backslashes as a shell reads them. It is never run by a shell.
fn words(line: &str) -> Result<Vec<String>, String> {
    let (mut out, mut word, mut quote) = (vec![], None::<String>, None);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            // a path of Windows keeps its backslashes
            (None | Some('"'), '\\') if !cfg!(windows) => word.get_or_insert_default().extend(chars.next()),
            (None, c) if c.is_whitespace() => out.extend(word.take()),
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return Err("A quote in this command is not closed.".into());
    }
    out.extend(word);
    Ok(out)
}

/// A name for a server that came without one: `npx -y @scope/server-files@1.2 /data` is `files`.
fn name_of(command: &[String]) -> String {
    const STARTERS: [&str; 14] = [
        "npx", "bunx", "uvx", "pipx", "npm", "pnpm", "yarn", "bun", "uv", "node", "python", "python3", "docker", "deno",
    ];
    let base = |w: &str| w.trim_end_matches('/').rsplit(['/', '\\']).next().unwrap_or("").to_owned();
    let plain = |w: &&String| !w.starts_with('-') && !["run", "exec", "dlx", "x", "tool"].contains(&w.as_str());
    let starts = |w: &str| STARTERS.contains(&base(w).trim_end_matches(".exe").trim_end_matches(".cmd"));
    let word = command.iter().filter(plain).find(|w| !starts(w)).or(command.first()).map_or("", String::as_str);
    if let Some((scope, name)) = word.strip_prefix('@').and_then(|w| w.split_once('/')) {
        if matches!(name.split('@').next(), Some("mcp" | "server" | "mcp-server")) {
            return scope.into();
        }
    }
    let word = base(word);
    let word = word.split('@').next().unwrap_or("");
    let word = [".js", ".mjs", ".ts", ".py", ".exe"].iter().find_map(|e| word.strip_suffix(e)).unwrap_or(word);
    let word = ["mcp-server-", "server-", "mcp-"].iter().find_map(|p| word.strip_prefix(p)).unwrap_or(word);
    let word = ["-mcp-server", "-server", "-mcp"].iter().find_map(|p| word.strip_suffix(p)).unwrap_or(word);
    if word.is_empty() {
        "server".into()
    } else {
        word.into()
    }
}

/// Where other programs of this user keep their servers.
pub fn files(home: &Path, opencode: &Path, project: Option<&Path>) -> Vec<PathBuf> {
    let names = ["opencode.json", "opencode.jsonc"];
    let mut out: Vec<PathBuf> = names.iter().map(|n| opencode.join(n)).collect();
    out.push(home.join(".claude.json"));
    if let Some(p) = project {
        out.extend(names.iter().flat_map(|n| [p.join(n), p.join(".opencode").join(n)]));
        out.push(p.join(".mcp.json"));
    }
    out
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
