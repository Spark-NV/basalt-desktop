//! Skills from a web address: an index.json that lists them, whose files are kept in a folder of this computer.
//! Follows opencode's packages/core/src/skill/discovery.ts.
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use reqwest::Url;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::find::SKILL_FILE;

const SKILLS_AT_ONCE: usize = 4;
const FILES_AT_ONCE: usize = 8;
const RETRIES: u32 = 2;
const FILE_MAX: usize = 32 << 20;
/// Beside a skill's files: the version they are of.
const VERSION_FILE: &str = ".version";

#[derive(Deserialize)]
struct Index {
    skills: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    name: String,
    version: Option<String>,
    files: Vec<String>,
}

/// The address with its last slash, which its index and its files are found under.
pub fn base(url: &str) -> Result<Url, String> {
    let url = Url::parse(url.trim()).map_err(|e| format!("{url} is no web address: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("{url} is no web address"));
    }
    if url.path().ends_with('/') {
        return Ok(url);
    }
    let mut out = url.clone();
    out.set_path(&format!("{}/", url.path()));
    Ok(out)
}

/// Where the skills of `base` are kept below `cache`.
pub fn place(cache: &Path, base: &Url) -> PathBuf {
    cache.join(&hex::encode(Sha256::digest(base.as_str()))[..16])
}

/// The skill folders kept for `base`.
pub fn kept(cache: &Path, base: &Url) -> Vec<PathBuf> {
    let list = std::fs::read_dir(place(cache, base)).into_iter().flatten().flatten();
    let mut out: Vec<_> = list
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.is_dir() && has_skill(p))
        .collect();
    out.sort();
    out
}

fn has_skill(dir: &Path) -> bool {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    dir.join(SKILL_FILE).is_file() || dir.join(format!("{name}.md")).is_file()
}

/// Get what the address offers now. A skill whose files do not all arrive stays as it was, one that the index no longer
/// names goes. Answers the skills that could not be brought up to date.
pub async fn pull(cache: &Path, base: &Url) -> Result<Vec<String>, String> {
    let index = base.join("index.json").map_err(|e| e.to_string())?;
    let bytes = get(&index).await?;
    let index: Index = serde_json::from_slice(&bytes).map_err(|e| format!("{index} is no list of skills: {e}"))?;
    let root = place(cache, base);
    let entries: Vec<(Entry, Vec<(Url, String)>)> =
        index.skills.into_iter().filter_map(|s| files(base, &s).map(|f| (s, f))).collect();
    let names: Vec<String> = entries.iter().map(|(e, _)| e.name.clone()).collect();
    for dir in kept(cache, base) {
        if !names.iter().any(|n| dir.file_name().is_some_and(|d| d == n.as_str())) {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    }
    let mut failed: Vec<String> = futures_util::stream::iter(entries)
        .map(|(entry, files)| {
            let root = root.clone();
            async move { update(&root, &entry, files).await.err().map(|e| format!("{}: {e}", entry.name)) }
        })
        .buffer_unordered(SKILLS_AT_ONCE)
        .filter_map(|e| async { e })
        .collect()
        .await;
    failed.sort();
    Ok(failed)
}

/// The addresses of a skill's files, each with its place in the skill's folder. None for a skill whose name or files
/// could lead anywhere else, or that has no text.
fn files(base: &Url, s: &Entry) -> Option<Vec<(Url, String)>> {
    let plain = |f: &String| f == SKILL_FILE || *f == format!("{}.md", s.name);
    if !safe_name(&s.name) || s.name.starts_with('.') || !s.files.iter().any(plain) {
        return None;
    }
    let folder = base.join(&format!("{}/", utf8_percent_encode(&s.name, NON_ALPHANUMERIC))).ok()?;
    s.files
        .iter()
        .map(|f| {
            let url = folder.join(f).ok().filter(|u| u.origin() == base.origin() && safe_path(f))?;
            Some((url, f.clone()))
        })
        .collect()
}

fn safe_name(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && !s.contains(['/', '\\', '\0'])
}
fn safe_path(s: &str) -> bool {
    !s.contains(['\\', '\0', '?', '#'])
        && Url::parse(s).is_err()
        && s.split('/').all(|part| percent_decode_str(part).decode_utf8().is_ok_and(|p| safe_name(&p)))
}

async fn update(root: &Path, entry: &Entry, files: Vec<(Url, String)>) -> Result<(), String> {
    let dir = root.join(&entry.name);
    let Some(version) = &entry.version else {
        // without a version only what is missing is fetched
        let missing = files.into_iter().filter(|(_, f)| !dir.join(f).exists()).collect();
        return download(&dir, missing).await;
    };
    if std::fs::read_to_string(dir.join(VERSION_FILE)).is_ok_and(|v| v == *version) {
        return Ok(());
    }
    let said = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(root).map_err(said)?;
    let new = tempfile::Builder::new().prefix(".new-").tempdir_in(root).map_err(said)?;
    let staged = new.path().join(&entry.name);
    download(&staged, files).await?;
    std::fs::write(staged.join(VERSION_FILE), version).map_err(said)?;
    let old = new.path().join(".old");
    let had = dir.exists();
    if had {
        std::fs::rename(&dir, &old).map_err(said)?;
    }
    std::fs::rename(&staged, &dir).map_err(|e| {
        if had {
            let _ = std::fs::rename(&old, &dir);
        }
        said(e)
    })
}

async fn download(dir: &Path, files: Vec<(Url, String)>) -> Result<(), String> {
    let results: Vec<Result<(), String>> = futures_util::stream::iter(files)
        .map(|(url, file)| async move {
            let to = dir.join(file);
            let bytes = get(&url).await?;
            std::fs::create_dir_all(to.parent().unwrap_or(dir)).map_err(|e| e.to_string())?;
            basalt_common::util::write_atomic(&to, &bytes)
        })
        .buffer_unordered(FILES_AT_ONCE)
        .collect()
        .await;
    results.into_iter().collect()
}

async fn get(url: &Url) -> Result<Vec<u8>, String> {
    let mut tries = 0;
    loop {
        let (why, again) = match once(url).await {
            Ok(bytes) => return Ok(bytes),
            Err(e) => e,
        };
        if !again || tries == RETRIES {
            return Err(why);
        }
        tokio::time::sleep(Duration::from_millis(200 << tries)).await;
        tries += 1;
    }
}

/// The file, or why not and whether to try again.
async fn once(url: &Url) -> Result<Vec<u8>, (String, bool)> {
    let lost = |e: reqwest::Error| (format!("{url} cannot be reached: {}", e.without_url()), true);
    let request = basalt_common::fetch::client().get(url.clone()).timeout(Duration::from_secs(60));
    let r = request.send().await.map_err(lost)?;
    let code = r.status();
    if !code.is_success() {
        let again = code.is_server_error() || matches!(code.as_u16(), 408 | 429);
        return Err((format!("{url} answers {code}"), again));
    }
    let mut out = Vec::new();
    let mut body = r.bytes_stream();
    while let Some(part) = body.next().await {
        out.extend_from_slice(&part.map_err(lost)?);
        if out.len() > FILE_MAX {
            return Err((format!("{url} is larger than {} MB", FILE_MAX >> 20), false));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    type Site = Arc<Mutex<(HashMap<String, String>, Vec<String>)>>;

    /// A site at /catalog/ that serves what the test puts there and keeps what was asked for.
    async fn site() -> (Url, Site) {
        let site: Site = Default::default();
        let served = site.clone();
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri| async move {
            let mut s = served.lock().unwrap();
            s.1.push(uri.path().into());
            match s.0.get(uri.path()) {
                Some(t) => Ok(t.clone()),
                None => Err(axum::http::StatusCode::NOT_FOUND),
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/catalog", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (base(&url).unwrap(), site)
    }
    fn put(site: &Site, index: serde_json::Value, files: &[(&str, &str)]) {
        let mut s = site.lock().unwrap();
        s.0 = files.iter().map(|(p, t)| (format!("/catalog/{p}"), t.to_string())).collect();
        s.0.insert("/catalog/index.json".into(), serde_json::json!({"skills": index}).to_string());
        s.1.clear();
    }
    fn asked(site: &Site) -> Vec<String> {
        let mut out = site.lock().unwrap().1.clone();
        out.sort();
        out
    }

    // opencode: test/skill-discovery.test.ts
    #[tokio::test]
    async fn skills_that_lead_elsewhere_are_not_fetched() {
        let (url, site) = site().await;
        let cache = tempfile::tempdir().unwrap();
        let bad = [
            ("../out", "SKILL.md"),
            ("..", "SKILL.md"),
            (".hidden", "SKILL.md"),
            ("a/b", "SKILL.md"),
            ("deploy", "../x.md"),
            ("deploy", "%2e%2e/x.md"),
            ("deploy", "a%2Fb.md"),
            ("deploy", "/etc/x.md"),
            ("deploy", "https://other.test/x.md"),
            ("deploy", "//other.test/x.md"),
            ("deploy", "C:/x.md"),
            ("deploy", "a\\b.md"),
            ("deploy", "x.md?y"),
            ("deploy", ""),
        ];
        for (name, file) in bad {
            put(&site, serde_json::json!([{"name": name, "files": ["SKILL.md", file]}]), &[]);
            assert_eq!(pull(cache.path(), &url).await, Ok(vec![]), "{name} {file}");
            assert_eq!(asked(&site), ["/catalog/index.json"]);
        }
        put(&site, serde_json::json!([{"name": "deploy", "files": ["guide.md"]}]), &[]);
        pull(cache.path(), &url).await.unwrap();
        assert!(kept(cache.path(), &url).is_empty() && std::fs::read_dir(cache.path()).unwrap().next().is_none());
    }
    #[tokio::test]
    async fn a_new_version_replaces_a_skill_only_when_it_is_whole() {
        let (url, site) = site().await;
        let cache = tempfile::tempdir().unwrap();
        let entry = |v: &str, files: &[&str]| serde_json::json!([{"name": "deploy", "version": v, "files": files}]);
        put(
            &site,
            entry("1", &["SKILL.md", "docs/old.md"]),
            &[("deploy/SKILL.md", "# Old"), ("deploy/docs/old.md", "o")],
        );
        assert_eq!(pull(cache.path(), &url).await, Ok(vec![]));
        let dir = kept(cache.path(), &url).remove(0);
        let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
        assert_eq!((read("SKILL.md").as_deref(), read("docs/old.md").as_deref()), (Some("# Old"), Some("o")));

        put(&site, entry("2", &["SKILL.md", "missing.md"]), &[("deploy/SKILL.md", "# Half")]);
        let failed = pull(cache.path(), &url).await.unwrap();
        assert!(failed.len() == 1 && failed[0].starts_with("deploy: ") && failed[0].contains("404"), "{failed:?}");
        assert_eq!((read("SKILL.md").as_deref(), read("docs/old.md").as_deref()), (Some("# Old"), Some("o")));

        put(&site, entry("3", &["SKILL.md"]), &[("deploy/SKILL.md", "# New")]);
        assert_eq!(pull(cache.path(), &url).await, Ok(vec![]));
        assert_eq!((read("SKILL.md").as_deref(), read("docs/old.md")), (Some("# New"), None));
        put(&site, entry("3", &["SKILL.md"]), &[("deploy/SKILL.md", "# Ignored")]);
        pull(cache.path(), &url).await.unwrap();
        assert_eq!(asked(&site), ["/catalog/index.json"]);
        assert_eq!(std::fs::read_dir(place(cache.path(), &url)).unwrap().count(), 1, "nothing is left over");

        // one that is no longer offered goes
        put(&site, serde_json::json!([{"name": "other", "files": ["other.md"]}]), &[("other/other.md", "# Other")]);
        assert_eq!(pull(cache.path(), &url).await, Ok(vec![]));
        let names: Vec<_> = kept(cache.path(), &url).iter().map(|p| p.file_name().unwrap().to_owned()).collect();
        assert_eq!(names, ["other"]);
        site.lock().unwrap().0.clear();
        assert!(pull(cache.path(), &url).await.unwrap_err().contains("404"));
        assert_eq!(kept(cache.path(), &url).len(), 1);
    }
}
