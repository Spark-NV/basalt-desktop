//! Chat templates the user adds for the engine to use in place of a model's own: `chat-templates/<dialect>/<name>.jinja`
//! beside the engine's config, where the engine looks for them. It says which dialect a model has and which files work.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{store, ApiError, App};

const FOLDER: &str = "chat-templates";
const FILE: &str = "chat_template.jinja";
const LIMIT: usize = 1 << 20;
const HUB: &str = "https://huggingface.co/";

type R = Result<Json<Value>, ApiError>;

fn bad(m: impl Into<String>) -> ApiError {
    ApiError(axum::http::StatusCode::BAD_REQUEST, m.into())
}

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/m/v1/templates", post(add).delete(remove))
}

/// Whether the engine takes this as a template's name, or as the name of a dialect.
fn plain(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn folder(base: &Path, dialect: &str) -> Result<PathBuf, ApiError> {
    if !plain(dialect) {
        return Err(bad("This model's engine is too old for chat templates."));
    }
    Ok(base.join(FOLDER).join(dialect))
}

/// Where a Hugging Face page keeps its template, and a name for it: that of the file, or of the repository when the file
/// has the name they all have.
fn on_hub(page: &str) -> Option<(String, String)> {
    let rest = page.strip_prefix(HUB)?.split(['?', '#']).next()?;
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
    if parts.contains(&"..") {
        return None;
    }
    let (repo, revision, file) = match parts[..] {
        [owner, repo] | [owner, repo, "tree", _] => ([owner, repo], "main", FILE.to_string()),
        [owner, repo, "blob" | "resolve" | "raw", revision, ref file @ ..] if !file.is_empty() => {
            ([owner, repo], revision, file.join("/"))
        }
        _ => return None,
    };
    let name = named(&file).unwrap_or_else(|| tidy(repo[1]));
    Some((format!("{HUB}{}/resolve/{revision}/{file}", repo.join("/")), name))
}

/// The name a file gives its template; None for the name they all have, and for another kind of file.
fn named(file: &str) -> Option<String> {
    let stem = file.rsplit(['/', '\\']).next()?.strip_suffix(".jinja")?;
    (stem != "chat_template" && stem != "default").then(|| tidy(stem))
}

fn tidy(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let end =
        ["-chat-template", "_chat_template"].iter().find_map(|x| lower.strip_suffix(x)).map_or(name.len(), str::len);
    let plain: String =
        name[..end].chars().map(|c| if c.is_ascii_alphanumeric() || ".-_".contains(c) { c } else { '-' }).collect();
    let plain: String = plain.trim_start_matches(['.', '-', '_']).chars().take(64).collect();
    if plain.is_empty() {
        "template".into()
    } else {
        plain
    }
}

async fn fetch(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut reply = basalt_common::fetch::get(http, url, None).await?;
    if reply.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(format!("There is no {FILE} at this address."));
    }
    if !reply.status().is_success() {
        return Err(format!("Hugging Face answered {}.", reply.status()));
    }
    let mut out = vec![];
    while let Some(piece) = reply.chunk().await.map_err(|e| e.to_string())? {
        out.extend_from_slice(&piece);
        if out.len() > LIMIT {
            break;
        }
    }
    Ok(out)
}

/// The text and the name of the template at `source`: a Hugging Face address or a file on this machine.
async fn read(http: &reqwest::Client, source: &str) -> Result<(String, String), String> {
    let (bytes, name) = if source.contains("://") {
        let (url, name) = on_hub(source).ok_or("Enter the address of a Hugging Face page, or the path of a file.")?;
        (fetch(http, &url).await?, name)
    } else {
        let path = match source.strip_prefix("~/").zip(basalt_common::browse::home()) {
            Some((rest, home)) => home.join(rest),
            None => PathBuf::from(source),
        };
        if !path.is_absolute() || path.extension().is_none_or(|x| x != "jinja") {
            return Err("Enter the full path of a .jinja file, or a Hugging Face address.".into());
        }
        let size = tokio::fs::metadata(&path).await.map_err(|e| format!("{source}: {e}"))?.len();
        let bytes = if size > LIMIT as u64 {
            vec![0; LIMIT + 1]
        } else {
            tokio::fs::read(&path).await.map_err(|e| format!("{source}: {e}"))?
        };
        let place = path.parent().and_then(Path::file_name).map(|n| tidy(&n.to_string_lossy()));
        (bytes, named(source).or(place).unwrap_or_else(|| "template".into()))
    };
    if bytes.len() > LIMIT {
        return Err("This file is too big for a chat template.".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "This file is not text.")?;
    if !text.contains("messages") || !(text.contains("{%") || text.contains("{{")) {
        return Err("This is not a chat template.".into());
    }
    Ok((text, name))
}

#[derive(Deserialize)]
struct Add {
    dialect: String,
    source: String,
}

async fn add(State(app): State<Arc<App>>, Json(b): Json<Add>) -> R {
    let folder = folder(&store(&app).dir(), &b.dialect)?;
    let (text, name) = read(&app.http, b.source.trim()).await.map_err(bad)?;
    save(&folder, &name, &text).map_err(|e| bad(format!("{}: {e}", folder.display())))?;
    Ok(Json(json!({"name": name})))
}

/// Whole or not at all: the engine may read it any time.
fn save(folder: &Path, name: &str, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let tmp = folder.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, folder.join(format!("{name}.jinja")))
}

#[derive(Deserialize)]
struct Remove {
    dialect: String,
    name: String,
}

async fn remove(State(app): State<Arc<App>>, Json(b): Json<Remove>) -> R {
    let folder = folder(&store(&app).dir(), &b.dialect)?;
    if !plain(&b.name) {
        return Err(bad("There is no such chat template."));
    }
    std::fs::remove_file(folder.join(format!("{}.jinja", b.name))).map_err(|e| bad(format!("{}: {e}", b.name)))?;
    Ok(Json(json!({"removed": b.name})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_leads_to_its_template_and_names_it() {
        let at = |page: &str| on_hub(&format!("{HUB}{page}")).map(|(url, name)| (url[HUB.len()..].to_string(), name));
        let found = |url: &str, name: &str| Some((url.to_string(), name.to_string()));
        assert_eq!(at("a/Big-Chat-Template"), found("a/Big-Chat-Template/resolve/main/chat_template.jinja", "Big"));
        assert_eq!(at("a/b/blob/main/chat_template.jinja?x=1"), found("a/b/resolve/main/chat_template.jinja", "b"));
        assert_eq!(at("a/b/resolve/v2/t/short one.jinja"), found("a/b/resolve/v2/t/short one.jinja", "short-one"));
        for wrong in ["a", "", "a/b/blob/main", "a/b/discussions", "a/b/blob/main/../x.jinja"] {
            assert_eq!(at(wrong), None, "{wrong}");
        }
        assert_eq!(on_hub("https://example.com/a/b"), None);
    }

    #[tokio::test]
    async fn a_file_is_kept_for_its_dialect_until_it_is_removed() {
        let dir = std::env::temp_dir().join(format!("basalt-templates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (app, _) = crate::api::tests::app_for_test(&dir);
        let source = dir.join("Calm.jinja");
        let ask = |dialect: &str, source: &Path| Add { dialect: dialect.into(), source: source.display().to_string() };
        std::fs::write(&source, "no template").unwrap();
        assert!(add(State(app.clone()), Json(ask("mistral5", &source))).await.is_err());
        std::fs::write(&source, "{{ messages }}").unwrap();
        assert!(add(State(app.clone()), Json(ask("../up", &source))).await.is_err());
        assert!(add(State(app.clone()), Json(ask("mistral5", Path::new("Calm.jinja")))).await.is_err());
        let Ok(said) = add(State(app.clone()), Json(ask("mistral5", &source))).await else { panic!("not added") };
        assert_eq!(said.0, json!({"name": "Calm"}));
        let kept = store(&app).dir().join("chat-templates/mistral5/Calm.jinja");
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "{{ messages }}");
        let gone = |name: &str| Remove { dialect: "mistral5".into(), name: name.into() };
        assert!(remove(State(app.clone()), Json(gone("../mistral5/Calm"))).await.is_err());
        assert!(remove(State(app.clone()), Json(gone("Calm"))).await.is_ok() && !kept.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
