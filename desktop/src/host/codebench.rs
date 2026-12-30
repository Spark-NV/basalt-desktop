//! Runs the Code Bench tool (codebench/ at the repo root). The app carries its files and writes them to the data folder
//! once for each version. A test runs in a process of its own, so it goes on when the window or the app closes.
use super::{Result, V, ensure, list, text};
use anyhow::Context;
use std::{fs, path::Path, path::PathBuf};

/// Every file of the tool, and a folder name that changes with any of them.
static FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/codebench.rs"));
const VERSION: &str = env!("BASALT_CODEBENCH");

/// The folder that holds the tool, written whole or not at all.
fn unpack(profile: &Path) -> Result<PathBuf> {
    let home = profile.join("codebench");
    let to = home.join(VERSION);
    if to.is_dir() {
        return Ok(to);
    }
    let part = home.join(format!("{VERSION}.{}", std::process::id()));
    for (name, bytes) in FILES {
        let file = part.join("codebench").join(name);
        fs::create_dir_all(file.parent().context("Invalid file name.")?)?;
        fs::write(file, bytes)?;
    }
    match fs::rename(&part, &to) {
        Err(e) if !to.is_dir() => Err(e.into()),
        Err(_) => Ok(fs::remove_dir_all(&part).map(|()| to)?),
        Ok(()) => Ok(to),
    }
}
/// Remove the copies of earlier versions. Only while no test runs, as it may be running from one of them.
fn tidy(tool: &Path) -> Result<()> {
    for entry in fs::read_dir(tool.parent().context("Invalid folder.")?)? {
        let path = entry?.path();
        if path != tool {
            fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}
/// One command of the tool and its answer.
pub async fn run(profile: &Path, args: &V) -> Result<V> {
    ensure!(cfg!(target_os = "linux"), "Code Bench needs Linux.");
    let tool = unpack(profile)?;
    let out = super::process::command("python3")
        .args(["-m", "codebench", "--json"])
        .args(list(args).iter().map(text))
        .env("PYTHONPATH", &tool)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .current_dir(profile)
        .output()
        .await
        .context("Code Bench needs Python 3.")?;
    let answer: V = serde_json::from_slice(&out.stdout).with_context(|| {
        let said = String::from_utf8_lossy(&out.stderr);
        format!("Code Bench stopped. {}", said.lines().last().unwrap_or_default())
    })?;
    ensure!(answer["error"].is_null(), "{}", text(&answer["error"]));
    if answer["sessions"].is_array() && !list(&answer["sessions"]).iter().any(|s| s["going"] == true) {
        tidy(&tool)?;
    }
    Ok(answer)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn the_tool_unpacks_once_answers_and_earlier_versions_go() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("codebench/0123");
        fs::create_dir_all(&old).unwrap();
        let tool = unpack(dir.path()).unwrap();
        assert!(FILES.iter().all(|(name, bytes)| fs::read(tool.join("codebench").join(name)).unwrap() == *bytes));
        assert_eq!(unpack(dir.path()).unwrap(), tool);
        tidy(&tool).unwrap();
        assert!(!old.exists() && tool.exists());
        let refused = run(dir.path(), &json!(["status", "no-such-test"])).await.unwrap_err();
        assert!(!refused.to_string().contains("Code Bench stopped"), "{refused}");
    }
}
