//! A job the local model leads by itself: it gets clear what the user wants, the user approves its brief once, and it
//! asks other models, builds and proves each check of the brief before it reports. Everything it is measured by is on
//! the turns of the chat, so a restart changes nothing.
use std::sync::Arc;

use serde_json::{json, Value};

use super::{asking::dollars, order};
use crate::agents::{tool, Agent};
use crate::runloop::{Ctx, Mode, Outcome};
use crate::tools::hold;
use crate::turns::Turns;

pub const START: &str = "hands_off";
pub const BRIEF: &str = "brief";
pub const VERIFY: &str = "verify";
/// Consultations of one job that are not asked about, however cheap they are.
const CALLS: usize = 25;
/// A check that failed this often is the user's to decide on.
const TRIES: usize = 3;
/// How often a reply that ends too early is sent on.
const PUSHES: usize = 3;
const CHECKS_MAX: usize = 20;

pub fn instructions(limit: f64) -> String {
    format!(
        "You lead this job from now on. The user hands it over and wants to get the finished work.\n\
         1. Be sure what the user wants. Look at the project first. Ask with the ask tool, one question at a time, \
         only what you cannot find out and what changes the result.\n\
         2. Call brief: the goal, what done looks like as checks that can be proven, and what must not be touched. The \
         user approves it once. Then go on without asking, within the brief.\n\
         3. Use consult for what is worth it: a plan and its holes, a hard bug, a review of what you built. Choose the \
         model and role for each question. Put one model's answer to another when they disagree. Up to {limit} \
         dollars in all may be spent on it. Look up what they claim. You decide.\n\
         4. Build it in small steps and test each.\n\
         5. Call verify with the evidence for every check: a test you ran, a command's output, or file:line. Work on \
         what is not met and verify again.\n\
         6. When every check is met, report: what was done, each check with its evidence, who was asked what, and \
         what it cost.\n\
         Stop and ask when the job needs something outside the brief."
    )
}

pub fn give(agent: &mut Agent) {
    let list = |d: &str| json!({"type": "array", "items": {"type": "string"}, "description": d});
    agent.tools.push(tool(
        BRIEF,
        "Show the user your brief of the job for approval. Call it again when the job changes.",
        json!({"goal": {"type": "string", "description": "What the user gets, in a few sentences"},
            "checks": list("What must be true at the end, each provable"),
            "avoid": list("What must not be touched or changed")}),
        &["goal", "checks"],
    ));
    let result = json!({"type": "object", "properties": {
        "check": {"type": "integer", "description": "Its number in the brief, from 1"}, "met": {"type": "boolean"},
        "evidence": {"type": "string", "description": "What you ran or saw"}}, "required": ["check", "met",
        "evidence"]});
    agent.tools.push(tool(
        VERIFY,
        "Record which checks of the brief are met, with evidence you have just seen.",
        json!({"results": {"type": "array", "items": result}}),
        &["results"],
    ));
}

/// The approved job of a chat, and how far it is.
struct Job {
    checks: Vec<String>,
    /// For each check: the last result, and how often it failed.
    met: Vec<(Option<bool>, usize)>,
    limit: f64,
    spent: f64,
    calls: usize,
}

impl Job {
    fn done(&self) -> bool {
        self.met.iter().all(|m| m.0 == Some(true))
    }

    fn stuck(&self) -> Option<usize> {
        self.met.iter().position(|(met, failed)| *met != Some(true) && *failed >= TRIES)
    }
}

/// Where the hands-off job the chat is in began, with its models and limit.
fn started(turns: &[Value]) -> Option<(usize, Vec<String>, f64)> {
    let at = turns.iter().rposition(|t| order(t).is_some())?;
    let o = order(&turns[at]).filter(|o| o.hands_off)?;
    Some((at, o.who.into_iter().map(|w| w.model).collect(), o.limit))
}

fn job(turns: &[Value]) -> Option<Job> {
    let (at, _, limit) = started(turns)?;
    let after = &turns[at..];
    let brief = after.iter().rposition(|t| t["brief"].is_object() && t["decided"] == "approved")?;
    let checks: Vec<String> =
        after[brief]["brief"]["checks"].as_array()?.iter().filter_map(|c| c.as_str().map(str::to_owned)).collect();
    let mut met = vec![(None, 0); checks.len()];
    for r in after[brief..].iter().flat_map(|t| t["checks"].as_array().into_iter().flatten()) {
        let Some(m) = r["check"].as_u64().and_then(|n| met.get_mut((n as usize).checked_sub(1)?)) else { continue };
        let yes = r["met"] == true;
        *m = (Some(yes), if yes { 0 } else { m.1 + 1 });
    }
    // what was spent before a changed brief counts too
    let asked = || after.iter().filter(|t| t["consult"]["asked"].is_string());
    let spent = asked().filter_map(|t| t["consult"]["cost"].as_f64()).sum();
    Some(Job { checks, met, limit, spent, calls: asked().count() })
}

/// The models of a hands-off job; None in any other chat.
pub fn models(turns: &[Value]) -> Option<Vec<String>> {
    started(turns).map(|s| s.1)
}

/// What an approved job may still spend without asking; None when there is none, or it asked too often.
pub fn left(turns: &[Value]) -> Option<f64> {
    job(turns).filter(|j| j.calls < CALLS).map(|j| (j.limit - j.spent).max(0.))
}

pub fn spent(turns: &[Value]) -> Option<String> {
    job(turns).map(|j| format!("This job has spent {} of ${:.2}.", dollars(j.spent), j.limit))
}

/// The mode tool `name` runs in: an approved job edits files as in Auto, and commands stay with the chat's mode.
pub fn mode(ctx: &Ctx, turns: &Turns, name: &str) -> Mode {
    let mode = ctx.mode();
    let edits = mode == Mode::Ask && matches!(name, "write" | "edit");
    if edits && turns.read(|t| job(t).is_some()) {
        Mode::Auto
    } else {
        mode
    }
}

fn texts(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::trim)).filter(|x| !x.is_empty()).collect()
}

pub async fn brief(ctx: &Arc<Ctx>, args: &Value, turns: &Arc<Turns>, t: usize) -> Result<String, String> {
    let goal = args["goal"].as_str().map(str::trim).filter(|g| !g.is_empty()).ok_or("brief needs \"goal\"")?;
    let checks = texts(&args["checks"]);
    if checks.is_empty() || checks.len() > CHECKS_MAX {
        return Err(format!("brief needs one to {CHECKS_MAX} checks"));
    }
    let (_, models, limit) = turns.read(started).ok_or("The user has not handed over this job")?;
    let list = ctx.app.consult.models().await?;
    let names: Vec<&str> =
        models.iter().map(|id| list.iter().find(|m| m.id == *id).map_or(id.as_str(), |m| m.name.as_str())).collect();
    let b = json!({"goal": goal, "checks": checks, "avoid": texts(&args["avoid"])});
    let mut card = b.clone();
    card["id"] = json!(format!("a_{}", &basalt_common::util::random_token()[..12]));
    card["kind"] = json!("brief");
    card["who"] = json!(names);
    card["limit"] = json!(limit);
    let d = hold(ctx, turns, t, card).await?;
    if !d.yes {
        let why = d.reason.trim();
        let colon = if why.is_empty() { "." } else { ": " };
        return Ok(format!("The user did not approve the brief{colon}{why} Ask what should be different."));
    }
    turns.edit(t, |x| {
        x["brief"] = b;
        x["note"] = json!(crate::results::plural(checks.len(), "check", "checks"));
    });
    let commands = match ctx.mode() {
        Mode::Auto => "Edits and commands run as you make them.",
        _ => "Edits are made at once. Commands the user has not allowed still ask.",
    };
    Ok(format!("The user approved the brief. {commands} Start, and do not stop until every check is verified."))
}

pub fn verify(args: &Value, turns: &Arc<Turns>, t: usize) -> Result<String, String> {
    let before = turns.read(job).ok_or("There is no approved brief. Call brief first")?;
    let results = args["results"].as_array().filter(|r| !r.is_empty()).ok_or("verify needs \"results\"")?;
    for r in results {
        let n = r["check"].as_u64().unwrap_or(0) as usize;
        if n == 0 || n > before.checks.len() {
            return Err(format!("The checks go from 1 to {}", before.checks.len()));
        }
        if !r["met"].is_boolean() || r["evidence"].as_str().is_none_or(|e| e.trim().is_empty()) {
            return Err(format!("Check {n} needs \"met\" and \"evidence\""));
        }
    }
    turns.edit(t, |x| x["checks"] = json!(results));
    let now = turns.read(job).ok_or("There is no approved brief")?;
    let state = |m: &(Option<bool>, usize)| match m.0 {
        Some(true) => "met",
        Some(false) => "not met",
        None => "not checked yet",
    };
    let list: Vec<String> = now
        .checks
        .iter()
        .zip(&now.met)
        .enumerate()
        .map(|(i, (c, m))| format!("{}. {c}: {}", i + 1, state(m)))
        .collect();
    let good = now.met.iter().filter(|m| m.0 == Some(true)).count();
    turns.edit(t, |x| x["note"] = json!(format!("{good} of {} met", now.checks.len())));
    let next = if now.done() {
        format!("Every check is met. Write the report now. {} was spent on other models.", dollars(now.spent))
    } else if let Some(i) = now.stuck() {
        format!(
            "Check {} failed {TRIES} times. Stop here: tell the user what you tried and use ask to find out how \
        to go on.",
            i + 1
        )
    } else {
        "Go on with what is not met.".into()
    };
    Ok(format!("{}\n\n{next}", list.join("\n")))
}

/// A reply that ends before the job does is sent on, with what is missing. Answers whether it was.
pub fn goes_on(turns: &Arc<Turns>, out: &Outcome) -> bool {
    if *out != Outcome::Done {
        return false;
    }
    let missing = turns.read(|t| {
        let j = job(t).filter(|j| !j.done() && j.stuck().is_none())?;
        let since = t.iter().rposition(|x| x["role"] == "user").unwrap_or(0);
        let pushed = t[since..].iter().filter(|x| x["role"] == "notice" && x["pushed"] == true).count();
        let open = |(i, m): (usize, &(Option<bool>, usize))| {
            (m.0 != Some(true)).then(|| format!("{}. {}", i + 1, j.checks[i]))
        };
        (pushed < PUSHES).then(|| j.met.iter().enumerate().filter_map(open).collect::<Vec<_>>())
    });
    let Some(missing) = missing else { return false };
    let text = format!(
        "[This message is from Basalt, not from the user] The job is not done. These checks are not verified:\n{}\nGo \
         on, and call verify. If you need the user, use the ask tool.",
        missing.join("\n")
    );
    turns.push(json!({"role": "notice", "content": text, "pushed": true,
        "note": crate::results::plural(missing.len(), "check open", "checks open")}));
    turns.flush();
    true
}
