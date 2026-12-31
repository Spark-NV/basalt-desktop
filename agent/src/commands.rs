//! What `/name` at the start of a message starts, besides the skills of this computer: a prompt of an MCP server or a
//! command of a plugin, whose words are asked in the place of the message, or a skill of a server. They come from a
//! program, so they are fetched when the message is sent, and the user hears at once when that fails.
use std::path::{Path, PathBuf};
use std::time::Duration;

use basalt_addons::mcp::prompts::{self, Prompt};
use basalt_addons::store::Added;
use serde_json::{json, Value};

use crate::app::App;

const LIMIT: Duration = Duration::from_secs(60);

/// The prompts of the servers that are on, for a chat in `project`.
fn offered(app: &App, project: Option<&Path>) -> Vec<(String, Added, Prompt)> {
    let running = &app.addons.running;
    let mut out: Vec<(String, Added, Prompt)> = vec![];
    for server in app.addons.servers().into_iter().filter(|s| s.on) {
        let Some(listing) = running.listing(&server.name, project.unwrap_or(running.home()), &server.config) else {
            continue;
        };
        for p in &listing.prompts {
            let command = p.command(&server.name);
            if !out.iter().any(|o| o.0 == command) {
                out.push((command, server.clone(), p.clone()));
            }
        }
    }
    out
}

/// What `/` offers of the servers, each with what it is for.
pub fn names(app: &App, project: Option<&Path>) -> Vec<Value> {
    let skills = crate::served::skills(app, project).into_iter();
    let skills = skills.map(|s| json!({"id": s.id, "description": s.description}));
    let prompts = offered(app, project).into_iter().map(|(command, _, p)| {
        let about = [p.usage(), p.description.unwrap_or_default()];
        let about: Vec<_> = about.into_iter().filter(|a| !a.is_empty()).collect();
        json!({"id": command, "description": about.join("  ")})
    });
    let plugins = crate::plugins::commands(app, project).into_iter();
    let plugins = plugins.map(|(_, c)| json!({"id": c.name, "description": c.description}));
    skills.chain(prompts).chain(plugins).collect()
}

fn folder(app: &App, chat: &str) -> Option<PathBuf> {
    let s = app.session(chat)?;
    let saved = s.folder.lock().unwrap();
    crate::projects::path(&saved).map(Path::to_path_buf)
}

/// What a message of the chat starts on a server, as its turn keeps it; null when it starts nothing there.
pub async fn started(app: &App, chat: &str, message: &str) -> Result<Value, String> {
    let message = message.trim_start();
    let project = folder(app, chat);
    let project = project.as_deref();
    crate::plugins::ready(app, project).await;
    let Some(rest) = message.strip_prefix('/') else {
        return Ok(crate::plugins::prompt(app, project, chat, message).await);
    };
    let (command, typed) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let fetch = async {
        // it goes before a skill of the same name, which its plugin may well have
        if let Some(text) = crate::plugins::command(app, project, chat, command, typed).await {
            return Ok(json!({"id": command, "text": text?, "instead": true}));
        }
        if crate::addons::named(message, &app.addons.active(project)).is_some() {
            return Ok(Value::Null);
        }
        if let Some((_, server, prompt)) = offered(app, project).into_iter().find(|o| o.0 == command) {
            let args = prompt.fill(command, typed)?;
            let want = crate::mcp::want(app, &server, project);
            let answer = app.addons.running.prompt(want, &prompt.name, &args).await;
            let text = prompts::text(&answer.map_err(|e| format!("/{command} failed: {e}"))?);
            if text.is_empty() {
                return Err(format!("/{command} answered nothing to ask"));
            }
            return Ok(json!({"id": command, "text": text, "instead": true}));
        }
        let failed = |e| format!("Unable to load skill {command}: {e}");
        let Some(skill) = crate::served::find(app, project, command).await.map_err(failed)? else {
            return Ok(Value::Null);
        };
        let text = crate::served::text(app, project, &skill).await.map_err(failed)?;
        Ok(json!({"id": skill.id, "name": skill.id, "text": text}))
    };
    let late = |_| Err(format!("/{command}: the server did not answer in {} seconds", LIMIT.as_secs()));
    tokio::time::timeout(LIMIT, fetch).await.unwrap_or_else(late)
}
