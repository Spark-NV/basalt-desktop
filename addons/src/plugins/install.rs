//! Fetches the packages of plugins with npm, whose scripts do not run. Follows opencode's `util/src/npm.ts`.
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::process::Command;

/// What opencode gives every plugin, in the versions of the opencode this follows.
pub const PARTS: [&str; 2] = ["@opencode/plugin@2.7.0", "effect@4.1.0"];
const LIMIT: Duration = Duration::from_secs(600);

/// A folder's name for a package.
pub fn label(target: &str) -> String {
    let word: String = target.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(40).collect();
    format!("{}-{}", word.trim_matches('-'), &hex::encode(Sha256::digest(target))[..12])
}

/// The package in a folder it was fetched to.
pub fn name(dir: &Path) -> Option<String> {
    let text = std::fs::read(dir.join("package.json")).ok()?;
    let v: Value = serde_json::from_slice(&text).ok()?;
    v["dependencies"].as_object()?.keys().next().cloned()
}

/// Whether npm takes this from its registry or from git, and from nowhere else.
fn is_package(target: &str) -> bool {
    let git = ["github:", "gitlab:", "bitbucket:", "git+https://", "git+ssh://"].iter().any(|s| target.starts_with(s));
    let from_npm =
        regex::Regex::new(r"^(@[a-z0-9~._-]+/)?[a-z0-9~][a-z0-9._~-]*(@[A-Za-z0-9^~<>=.*+| -]+)?$").expect("valid");
    !target.contains(['\n', '\0']) && (git || from_npm.is_match(target))
}

pub async fn package(dir: &Path, target: &str) -> Result<(), String> {
    if !is_package(target) {
        return Err(format!(
            "{target} is not the name of a package. For a plugin on this computer give its full path."
        ));
    }
    fetch(dir, &[target]).await
}

pub async fn parts(dir: &Path) -> Result<(), String> {
    fetch(dir, &PARTS).await
}

pub fn remove(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", dir.display())),
        _ => Ok(()),
    }
}

/// Fetch packages into a new folder, which then takes the place of `dir`.
async fn fetch(dir: &Path, packages: &[&str]) -> Result<(), String> {
    let new = PathBuf::from(format!("{}.new", dir.display()));
    remove(&new)?;
    std::fs::create_dir_all(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    std::fs::write(new.join("package.json"), "{\"private\": true}").map_err(|e| e.to_string())?;
    let mut npm = Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" });
    // what a package names as its peer is for opencode's own window
    npm.args(["install", "--ignore-scripts", "--legacy-peer-deps", "--no-audit", "--no-fund", "--omit=dev"])
        .args(["--loglevel=error", "--"])
        .args(packages)
        .current_dir(&new)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let failed = |why: String| {
        let _ = remove(&new);
        Err(format!("Could not fetch {}: {why}", packages.join(" and ")))
    };
    let out = match tokio::time::timeout(LIMIT, npm.output()).await {
        Err(_) => return failed("npm took too long".into()),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return failed("npm is not installed on this computer. It comes with Node.js.".into());
        }
        Ok(Err(e)) => return failed(e.to_string()),
        Ok(Ok(out)) => out,
    };
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let lines = said.lines().map(|l| l.trim_start_matches("npm error").trim());
        let lines: Vec<&str> = lines.filter(|l| !l.is_empty() && !l.contains("complete log")).take(4).collect();
        return failed(lines.join(" "));
    }
    remove(dir)?;
    std::fs::rename(&new, dir).map_err(|e| format!("{}: {e}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_packages_of_npm_and_git_are_fetched() {
        for good in
            ["opencode-x", "@a/b", "@a/b@latest", "x@^1.2.0", "x@>=1.2 <2", "github:a/b#main", "git+https://h/a.git"]
        {
            assert!(is_package(good), "{good}");
        }
        for bad in ["", "-g", "--prefix=/", "../x", "https://h/a.tgz", "x y", "x@npm:y", "file:x", "a/b", "x\n-g"] {
            assert!(!is_package(bad), "{bad}");
        }
    }
    #[test]
    fn each_package_has_a_folder_of_its_own() {
        assert!(label("@a/b@1").starts_with("a-b-1-") && label("a/b") != label("a-b"));
        assert!(!label("../../x").contains(['/', '.']));
    }
}
