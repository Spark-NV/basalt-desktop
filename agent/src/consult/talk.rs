//! What a model outside has heard and said in this chat, as the messages of its next request. Nothing is kept outside:
//! the whole conversation goes along each time, with the files as they are now.
use basalt_consult::catalog::tokens;
use serde_json::{json, Value};

use super::TOOL;
use crate::work::output::clip;

/// The step of one model's answer, inside the consultation's.
pub const STEP: &str = "consulted";
/// An older answer is shortened to this when the room gets short.
const SHORT: usize = 1500;

/// One question and what the model answered, if it did.
#[derive(Clone, Debug, PartialEq)]
struct Exchange {
    asked: String,
    answer: Option<String>,
}

/// The consultations this one goes on from, the oldest first.
fn before(turns: &[Value]) -> Vec<&Value> {
    let mut out: Vec<&Value> = vec![];
    for t in turns.iter().rev().filter(|t| t["consult"]["asked"].is_string() && t["role"] == "tool") {
        out.push(t);
        if t["consult"]["fresh"] == true {
            break;
        }
    }
    out.reverse();
    out
}

/// The files the models have seen in them.
pub fn files(turns: &[Value]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for t in before(turns) {
        for f in t["consult"]["files"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !out.iter().any(|x| x == f) {
                out.push(f.into());
            }
        }
    }
    out
}

/// Whether anything was asked that can be gone on with.
pub fn begun(turns: &[Value]) -> bool {
    !before(turns).is_empty()
}

fn exchanges(turns: &[Value], model: &str, role: &str) -> Vec<Exchange> {
    let of = |t: &Value| {
        let steps = t["steps"].as_array().cloned().unwrap_or_default();
        let mine: Vec<(Value, Value)> = steps
            .into_iter()
            .filter(|s| s["call"]["function"]["name"] == STEP && s["res"]["answered"] == true)
            .filter_map(|s| {
                let args = serde_json::from_str::<Value>(s["call"]["function"]["arguments"].as_str()?).ok()?;
                (args["model"] == model).then(|| (args["role"].clone(), s["res"]["content"].clone()))
            })
            .collect();
        // the same model may have been asked twice, in two roles
        let found = mine.iter().find(|(r, _)| *r == role).or(mine.first());
        found.and_then(|(_, said)| said.as_str()).map(str::to_owned)
    };
    let asked = |t: &Value| t["consult"]["asked"].as_str().unwrap_or("").to_owned();
    before(turns).into_iter().map(|t| Exchange { asked: asked(t), answer: of(t) }).collect()
}

/// The messages for `model`: the files, what was said before, and `ask`. They take at most `room` tokens; the oldest
/// answers are shortened first.
pub fn messages(
    turns: &[Value],
    model: &str,
    role: &str,
    files: &str,
    ask: &str,
    room: u64,
) -> Result<Vec<Value>, u64> {
    let mut past = exchanges(turns, model, role);
    let build = |past: &[Exchange]| {
        let mut out: Vec<(bool, String)> = vec![];
        let mut say = |mine: bool, text: &str| match out.last_mut() {
            Some((m, said)) if *m == mine => {
                said.push_str("\n\n");
                said.push_str(text);
            }
            _ => out.push((mine, text.to_owned())),
        };
        if !files.is_empty() {
            say(false, files);
        }
        for e in past {
            say(false, &e.asked);
            if let Some(a) = &e.answer {
                say(true, a);
            }
        }
        say(false, ask);
        out
    };
    let size = |m: &[(bool, String)]| m.iter().map(|(_, t)| tokens(t.len())).sum::<u64>();
    let mut said = build(&past);
    while size(&said) > room {
        let long = past.iter_mut().find_map(|e| e.answer.as_mut().filter(|a| a.len() > SHORT * 2));
        let Some(answer) = long else { return Err(size(&said)) };
        *answer = clip(answer, SHORT, None);
        said = build(&past);
    }
    let role = |mine: bool| if mine { "assistant" } else { "user" };
    Ok(said.into_iter().map(|(mine, text)| json!({"role": role(mine), "content": text})).collect())
}

/// The last words of the chat before turn `end`, for a question that builds on them; at most `max` bytes.
pub fn recent(turns: &[Value], end: usize, max: usize) -> String {
    let (mut out, mut size) = (vec![], 0);
    for t in turns[..end.min(turns.len())].iter().rev() {
        let who = match t["role"].as_str() {
            Some("user") => "User",
            Some("assistant") => "Assistant",
            _ => continue,
        };
        let text = t["content"].as_str().unwrap_or("").trim();
        if text.is_empty() {
            continue;
        }
        let text = format!("{who}: {}", clip(text, max / 4, None));
        size += text.len();
        if size > max {
            break;
        }
        out.push(text);
    }
    out.reverse();
    out.join("\n\n")
}

/// A step that shows one model's answer.
pub fn step(model: &str, name: &str, role: &str, role_name: &str) -> Value {
    let args = json!({"model": model, "role": role, "who": format!("{name} as {}", role_name.to_lowercase())});
    json!({"call": {"id": format!("{TOOL}-{model}-{role}"), "type": "function",
        "function": {"name": STEP, "arguments": args.to_string()}}, "res": {"role": "tool", "content": ""}})
}
