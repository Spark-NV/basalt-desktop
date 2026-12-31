//! Skills of MCP servers (`basalt-addons`, `skills::served`) in a chat: loading one, and reading its files, which are on
//! the server.
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use basalt_addons::skills::served::{address, path, Served};
use basalt_addons::skills::{Skill, TOOL};
use serde_json::{json, Value};

use crate::agents::{Agent, Kind};
use crate::app::App;
use crate::runloop::Ctx;
use crate::turns::Turns;

pub const READS: &str = "The files of a skill whose folder starts with skill:// are read with the read tool at that \
                         exact path. They cannot be run from there.";

/// The skills that the servers which are on offer a chat in `project`.
pub fn skills(app: &App, project: Option<&Path>) -> Vec<Served> {
    let running = &app.addons.running;
    let on = app.addons.servers().into_iter().filter(|s| s.on);
    on.filter_map(|s| {
        let listing = running.listing(&s.name, project.unwrap_or(running.home()), &s.config)?;
        Some(running.skills(&s.name, &listing))
    })
    .flatten()
    .collect()
}

/// The skill `id` names, by its id or its address on a server. None when no server that is on has it.
pub async fn find(app: &App, project: Option<&Path>, id: &str) -> Result<Option<Served>, String> {
    if let Some(s) = skills(app, project).into_iter().find(|s| s.id == id) {
        return Ok(Some(s));
    }
    let Some((server, uri)) = address(id) else { return Ok(None) };
    let Some(server) = app.addons.servers().into_iter().find(|s| s.name == server && s.on) else { return Ok(None) };
    app.addons.running.skill(crate::mcp::want(app, &server, project), uri).await.map(Some)
}

async fn file(app: &App, project: Option<&Path>, skill: &Served, path: &str) -> Result<Arc<Vec<u8>>, String> {
    let file = skill.file(path).ok_or_else(|| format!("skill {} has no file {path}", skill.id))?;
    let server = app.addons.servers().into_iter().find(|s| s.name == skill.server && s.on);
    let server = server.ok_or_else(|| format!("MCP server \"{}\" is not on", skill.server))?;
    app.addons.running.skill_file(crate::mcp::want(app, &server, project), file).await
}

/// The skill as a model gets it.
pub async fn text(app: &App, project: Option<&Path>, skill: &Served) -> Result<String, String> {
    skill.text(&file(app, project, skill, "SKILL.md").await?)
}

/// Run a call that is about such a skill; None when it is not.
pub async fn exec(
    ctx: &Arc<Ctx>,
    agent: &Agent,
    name: &str,
    args: &Value,
    turns: &Arc<Turns>,
    t: usize,
    max: usize,
) -> Option<Result<String, String>> {
    let project = match &agent.kind {
        Kind::Work(f) | Kind::Sub(f) => Some(f.path.as_path()),
        Kind::Talk => None,
        Kind::Salty => return None,
    };
    if !agent.tools.iter().any(|t| t["function"]["name"] == name) {
        return None;
    }
    let app = &ctx.app;
    let call = async {
        if name == TOOL {
            let id = args["id"].as_str().unwrap_or("");
            let mine = |s: &Skill| s.id == id;
            if app.addons.active(project).iter().any(mine) {
                return None;
            }
            let loaded = match find(app, project, id).await {
                Ok(None) => return None,
                Ok(Some(s)) => text(app, project, &s).await.map(|text| (s.id, text)),
                Err(e) => Err(e),
            };
            return Some(match loaded {
                Ok((id, text)) => {
                    turns.edit(t, |x| x["skill"] = json!(id));
                    Ok(text)
                }
                Err(e) => Err(format!("Unable to load skill {id}: {e}")),
            });
        }
        let whole = args["path"].as_str().filter(|_| matches!(name, "read" | "list" | "search"))?;
        let (id, inner) = path(whole)?;
        let Some(skill) = skills(app, project).into_iter().find(|s| s.id == id) else {
            return Some(Err(format!("{whole}: there is no skill {id}")));
        };
        let Some(inner) = inner.filter(|_| name != "list") else {
            if name == "search" {
                return Some(Err("search needs the path of one file of the skill".into()));
            }
            let all = skill.paths().map(|p| format!("skill://{id}/{p}")).collect::<Vec<_>>();
            turns.edit(t, |x| x["note"] = json!(crate::results::plural(all.len(), "file", "files")));
            return Some(Ok(all.join("\n")));
        };
        let looked = async {
            let bytes = file(app, project, &skill, inner).await?;
            let mut here = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
            here.write_all(&bytes).map_err(|e| e.to_string())?;
            crate::addons::look(name, whole, here.path(), args, max)
        };
        Some(looked.await.map(|r| crate::addons::noted(name, &r, turns, t, max)))
    };
    tokio::select! {
        // a call that is none of these goes on to its own tool, which also answers a stop
        biased;
        r = call => r,
        () = ctx.cancel.cancelled() => Some(Ok("The user stopped this call.".into())),
    }
}
