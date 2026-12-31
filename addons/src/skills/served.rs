//! Skills an MCP server offers (the MCP Skills extension). They have no folder here: their files are read from the
//! server when they are used, at `skill://<id>/<file>`, and count only when they are what the server listed. Follows
//! opencode's packages/core/src/plugin/mcp-skill.ts.
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use base64::Engine;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::find::SKILL_FILE;
use super::{markdown, shown, Skill, FILES_SHOWN};

pub const EXTENSION: &str = "io.modelcontextprotocol/skills";
const SCHEME: &str = "skill://";

/// A file as the server lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub uri: String,
    pub digest: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Served {
    pub server: String,
    /// `<server>:<name>`: what it is asked for by.
    pub id: String,
    /// The address of its SKILL.md on the server.
    pub uri: String,
    pub description: String,
    header: Value,
    manifest: File,
    /// Its other files, by their path in the skill.
    files: BTreeMap<String, File>,
}

/// Whether `path` stays in the folder it is joined to, also after its percent signs are read.
fn is_safe(path: &str) -> bool {
    let part = |p: &str| {
        percent_encoding::percent_decode_str(p)
            .decode_utf8()
            .is_ok_and(|p| !matches!(&*p, "" | "." | "..") && !p.contains(['/', '\\', '\0']))
    };
    !path.contains(['\\', '\0', '?', '#']) && reqwest::Url::parse(path).is_err() && path.split('/').all(part)
}

/// A server's name as the first part of an id, which holds no slash.
fn label(server: &str) -> String {
    server.replace('/', "%2F").replace('\\', "%5C")
}

/// The folders of a skill's address.
fn folders(uri: &str) -> Vec<&str> {
    let path = uri.split_once("://").map_or(uri, |(_, p)| p);
    path.strip_suffix("/SKILL.md").unwrap_or(path).split('/').collect()
}

impl Served {
    /// A skill as listed, still without its id. None for one whose files are not listed, which nobody could check.
    fn read(server: &str, entry: &Value) -> Option<Served> {
        let uri = entry["uri"].as_str()?.to_owned();
        let header = entry["frontmatter"].clone();
        header["name"].as_str()?;
        let description = header["description"].as_str()?.to_owned();
        let root = &uri[..uri.rfind('/')? + 1];
        let mut files = BTreeMap::new();
        for f in entry["resources"].as_array()? {
            let digest = f["digest"].as_str().filter(|d| {
                let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
                d.strip_prefix("sha256:").is_some_and(|d| d.len() == 64 && d.chars().all(hex))
            })?;
            let file = File { uri: f["uri"].as_str()?.into(), digest: digest.into(), size: f["size"].as_u64()? };
            if let Some(path) = file.uri.strip_prefix(root).filter(|p| is_safe(p)) {
                files.insert(path.to_owned(), file);
            }
        }
        let manifest = files.remove(SKILL_FILE)?;
        Some(Served { server: server.into(), id: String::new(), uri, description, header, manifest, files })
    }

    fn name(&self) -> &str {
        self.header["name"].as_str().unwrap_or_default()
    }

    /// The file at `path` in the skill, its SKILL.md too.
    pub fn file(&self, path: &str) -> Option<&File> {
        if path == SKILL_FILE {
            Some(&self.manifest)
        } else {
            self.files.get(path)
        }
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        std::iter::once(SKILL_FILE).chain(self.files.keys().map(String::as_str))
    }

    /// As the list of skills tells of it.
    pub fn told(&self) -> Skill {
        Skill {
            id: self.id.clone(),
            name: self.id.clone(),
            description: Some(self.description.clone()),
            autoinvoke: None,
            path: PathBuf::from(format!("{SCHEME}{}/{SKILL_FILE}", self.id)),
            content: String::new(),
        }
    }

    /// The skill as a model gets it, from its SKILL.md.
    pub fn text(&self, manifest: &[u8]) -> Result<String, String> {
        let text = std::str::from_utf8(manifest).map_err(|_| format!("{} is not UTF-8 text", self.uri))?;
        let (header, body) = markdown::parse(text).ok_or_else(|| format!("{} has no readable header", self.uri))?;
        if !serde_json::to_value(header).is_ok_and(|h| same(&h, &self.header)) {
            return Err(format!("The header of {} is not the one the server listed", self.uri));
        }
        let files = self.files.keys().take(FILES_SHOWN).map(|f| format!("{SCHEME}{}/{f}", self.id));
        let body =
            format!("This skill comes from MCP server \"{}\", not from this machine.\n\n{}", self.server, body.trim());
        Ok(shown(&self.id, &body, &format!("{SCHEME}{}", self.id), files))
    }
}

/// Equal, also when a number is written in another way.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

impl File {
    /// The bytes in an answer to `resources/read`, when they are what the server listed.
    pub fn check(&self, answer: &Value) -> Result<Vec<u8>, String> {
        let content = &answer["contents"][0];
        let bytes = match (content["text"].as_str(), content["blob"].as_str()) {
            (Some(t), _) => t.as_bytes().to_vec(),
            (_, Some(b)) => base64::engine::general_purpose::STANDARD
                .decode(b)
                .map_err(|e| format!("{} came damaged: {e}", self.uri))?,
            _ => return Err(format!("The server returned nothing for {}", self.uri)),
        };
        if bytes.len() as u64 != self.size {
            return Err(format!("{} is {} bytes, and the server listed {}", self.uri, bytes.len(), self.size));
        }
        if format!("sha256:{}", hex::encode(Sha256::digest(&bytes))) != self.digest {
            return Err(format!("{} is not the file the server listed: it changed", self.uri));
        }
        Ok(bytes)
    }
}

/// The skills a server lists, and those it `confirmed` without listing them, each with its id. Two of the same name are
/// told apart by the folders in which they differ.
pub fn all(server: &str, listed: &[Value], confirmed: &[Value]) -> Vec<Served> {
    let read = |list: &[Value]| list.iter().filter_map(|e| Served::read(server, e)).collect::<Vec<_>>();
    let mut out = read(listed);
    let names: BTreeSet<String> = out.iter().map(|s| s.name().to_owned()).collect();
    for name in names {
        let group: Vec<usize> = (0..out.len()).filter(|i| out[*i].name() == name).collect();
        let labels = match group.len() {
            1 => vec![name],
            _ => apart(&group.iter().map(|i| out[*i].uri.as_str()).collect::<Vec<_>>()),
        };
        group.iter().zip(labels).for_each(|(i, l)| out[*i].id = format!("{}:{l}", label(server)));
    }
    for mut s in read(confirmed) {
        s.id = format!("{}:{}", label(server), folders(&s.uri).join("."));
        out.push(s);
    }
    let mut seen = BTreeSet::new();
    out.retain(|s| !s.id.contains(['/', '\\', '\0']) && seen.insert(s.id.clone()));
    out
}

fn apart(uris: &[&str]) -> Vec<String> {
    let parts: Vec<Vec<&str>> = uris.iter().map(|u| folders(u)).collect();
    let longest = parts.iter().map(Vec::len).max().unwrap_or(0);
    let last = |n: usize| parts.iter().map(|p| p[p.len().saturating_sub(n)..].join(".")).collect::<Vec<_>>();
    let differ = |l: &Vec<String>| l.iter().collect::<BTreeSet<_>>().len() == l.len();
    (2..=longest).map(last).find(differ).unwrap_or_else(|| {
        let hash = |u: &str| hex::encode(Sha256::digest(u))[..8].to_owned();
        last(longest).into_iter().zip(uris).map(|(l, u)| format!("{l}.{}", hash(u))).collect()
    })
}

/// A skill named by its server and address, as `docs:skill://billing/refunds/SKILL.md`.
pub fn address(id: &str) -> Option<(&str, &str)> {
    let (server, uri) = id.split_once(':')?;
    let (scheme, rest) = uri.split_once(':')?;
    let fits = !server.is_empty()
        && uri.ends_with("/SKILL.md")
        && !rest.is_empty()
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
    fits.then_some((server, uri))
}

/// The id and the file in `skill://<id>/<file>`; no file for the skill's folder. None for any other path.
pub fn path(path: &str) -> Option<(&str, Option<&str>)> {
    let path = path.strip_prefix(SCHEME)?.trim_end_matches('/');
    match path.split_once('/') {
        Some((id, file)) => is_safe(file).then_some((id, Some(file))),
        None => (!path.is_empty()).then_some((path, None)),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    pub fn file(uri: &str, text: &str) -> Value {
        let digest = format!("sha256:{}", hex::encode(Sha256::digest(text)));
        json!({"uri": uri, "digest": digest, "size": text.len()})
    }
    fn entry(uri: &str) -> Value {
        let name = folders(uri).pop().unwrap().to_owned();
        json!({"uri": uri, "frontmatter": {"name": name, "description": "d"}, "resources": [file(uri, "x")]})
    }
    fn ids(uris: &[&str]) -> Vec<String> {
        all("team", &uris.iter().map(|u| entry(u)).collect::<Vec<_>>(), &[]).into_iter().map(|s| s.id).collect()
    }

    #[test]
    fn skills_of_the_same_name_are_told_apart_by_their_folders() {
        assert_eq!(ids(&["skill://deploy/SKILL.md", "skill://a/b/refunds/SKILL.md"]), ["team:deploy", "team:refunds"]);
        let two = ["skill://acme/billing/refunds/SKILL.md", "skill://acme/support/refunds/SKILL.md"];
        assert_eq!(ids(&two), ["team:billing.refunds", "team:support.refunds"]);
        let deep = ["skill://x/billing/eu/refunds/SKILL.md", "skill://x/support/eu/refunds/SKILL.md"];
        assert_eq!(ids(&deep), ["team:billing.eu.refunds", "team:support.eu.refunds"]);
        let same = ids(&["skill://acme/refunds/SKILL.md", "other://acme/refunds/SKILL.md"]);
        assert!(same[0].starts_with("team:acme.refunds.") && same[0].len() == 26 && same[0] != same[1], "{same:?}");
        let hidden = all("a/b", &[], &[entry("skill://billing/disputes/SKILL.md")]);
        assert_eq!(hidden[0].id, "a%2Fb:billing.disputes");
    }

    #[test]
    fn only_skills_whose_files_can_be_checked_count_and_only_files_of_their_folder() {
        let uri = "skill://acme/pdf/SKILL.md";
        let mut e = entry(uri);
        let more = ["skill://acme/pdf/ref/FORMS.md", "skill://acme/other/x.md", "skill://acme/pdf/%2e%2e/secret"];
        e["resources"].as_array_mut().unwrap().extend(more.map(|u| file(u, "y")));
        let s = all("t", &[e.clone()], &[]).remove(0);
        assert_eq!(s.paths().collect::<Vec<_>>(), ["SKILL.md", "ref/FORMS.md"]);
        let with = |k: &str, v: Value| {
            let mut e = e.clone();
            e[k] = v;
            all("t", &[e], &[]).len()
        };
        assert_eq!(with("resources", json!("dynamic")), 0);
        assert_eq!(with("resources", json!([file("skill://acme/pdf/ref/FORMS.md", "y")])), 0);
        assert_eq!(with("resources", json!([{"uri": uri, "digest": "sha256:abc", "size": 1}])), 0);
        assert_eq!(with("frontmatter", json!({"name": "pdf"})), 0);
    }

    #[test]
    fn a_skill_loads_only_as_it_was_listed() {
        let (uri, text) = ("skill://deploy/SKILL.md", "---\nname: deploy\ndescription: d\nlevel: 2\n---\n# Deploy\n");
        let header = json!({"name": "deploy", "description": "d", "level": 2.0});
        let list = json!([file(uri, text), file("skill://deploy/scripts/run.sh", "echo run")]);
        let e = json!({"uri": uri, "frontmatter": header, "resources": list});
        let s = all("team", &[e], &[]).remove(0);
        let read = |f: &str, text: &str| s.file(f).unwrap().check(&json!({"contents": [{"text": text}]}));
        let shown = s.text(&read("SKILL.md", text).unwrap()).unwrap();
        assert!(shown.starts_with("<skill_content name=\"team:deploy\">\n# Skill: team:deploy\n\nThis skill comes from MCP server \"team\", not from this machine.\n\n# Deploy\n\nBase directory for this skill: skill://team:deploy\n"), "{shown}");
        assert!(shown.contains("<file>skill://team:deploy/scripts/run.sh</file>\n</skill_files>"), "{shown}");
        assert!(read("scripts/run.sh", "echo bad").unwrap_err().ends_with("it changed"));
        assert!(read("scripts/run.sh", "echo").unwrap_err().contains("4 bytes, and the server listed 8"));
        let blob = json!({"contents": [{"blob": "ZWNobyBydW4="}]});
        assert_eq!(s.file("scripts/run.sh").unwrap().check(&blob).unwrap(), b"echo run");
        assert!(s.text(b"---\nname: other\ndescription: d\nlevel: 2\n---\n").unwrap_err().contains("header"));
        assert!(s.file("scripts/other.sh").is_none());
    }

    #[test]
    fn paths_and_addresses_name_a_skill_and_its_file() {
        assert_eq!(path("skill://team:deploy/scripts/run.sh"), Some(("team:deploy", Some("scripts/run.sh"))));
        assert_eq!(path("skill://team:deploy/"), Some(("team:deploy", None)));
        for none in ["skill://", "/team:deploy/x", "skill://a/../b", "skill://a/%2e%2e/b", "skill://a/b?c"] {
            assert_eq!(path(none), None, "{none}");
        }
        assert_eq!(address("docs:skill://a/b/SKILL.md"), Some(("docs", "skill://a/b/SKILL.md")));
        assert_eq!(address("docs:deploy").or(address(":skill://a/SKILL.md")).or(address("docs:skill://a/x.md")), None);
    }
}
