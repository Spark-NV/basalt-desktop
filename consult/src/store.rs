//! What is kept of Consult between chats: the key, the chosen models, the limits and what was spent. It is one file
//! that only the user can read.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use basalt_common::util::{read_private_text, write_private};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::catalog::{self, Model};
use crate::connect::{self, Answer, Ask};
use crate::roles::{self, Role};

/// The prices are read again after this long.
const FRESH: Duration = Duration::from_secs(6 * 3600);
pub const MODELS_MAX: usize = 8;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
struct Saved {
    openrouter: String,
    /// The models the user picked to ask from.
    models: Vec<String>,
    /// The roles the user wrote.
    roles: Vec<Role>,
    groups: Vec<Group>,
    /// The most one consultation and one month may cost, in dollars.
    once: f64,
    month: f64,
    /// Only providers that neither keep nor train on what is sent.
    private: bool,
    spent: Spent,
}

impl Default for Saved {
    fn default() -> Self {
        let (openrouter, models, roles, groups) = Default::default();
        Saved { openrouter, models, roles, groups, once: 1., month: 20., private: true, spent: Spent::default() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
struct Spent {
    /// `2030-01`.
    month: String,
    dollars: f64,
}

/// Models that are often asked together, each with its role.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub name: String,
    pub who: Vec<Who>,
}

/// A model, and who it is to be.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Who {
    pub model: String,
    pub role: String,
}

pub struct Store {
    file: PathBuf,
    base: String,
    http: Client,
    saved: Mutex<Saved>,
    list: Mutex<Option<(Instant, Arc<Vec<Model>>)>>,
}

/// `2030-01` for a time in seconds since 1970, by the calendar of UTC.
fn month(secs: u64) -> String {
    let z = (secs / 86400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let day = z.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let rest = day - (365 * year + year / 4 - year / 100);
    let m = (5 * rest + 2) / 153;
    let (m, year) = if m < 10 { (m + 3, year + era * 400) } else { (m - 9, year + era * 400 + 1) };
    format!("{year:04}-{m:02}")
}

fn now() -> String {
    month(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

impl Store {
    pub fn load(file: PathBuf) -> Result<Self, String> {
        Self::at(file, connect::OPENROUTER.into())
    }

    /// With OpenRouter at another address: a test's own.
    pub fn at(file: PathBuf, base: String) -> Result<Self, String> {
        let saved = match read_private_text(&file) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        Ok(Store { file, base, http: connect::client(), saved: Mutex::new(saved), list: Mutex::new(None) })
    }

    fn change(&self, f: impl FnOnce(&mut Saved)) -> Result<(), String> {
        let mut saved = self.saved.lock().unwrap();
        let mut next = saved.clone();
        f(&mut next);
        write_private(&self.file, serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?.as_bytes())?;
        *saved = next;
        Ok(())
    }

    /// Whether there is anyone to ask.
    pub fn ready(&self) -> bool {
        let s = self.saved.lock().unwrap();
        !s.openrouter.is_empty() && !s.models.is_empty()
    }

    /// Keep the key once OpenRouter took it; an empty one takes the old one away.
    pub async fn set_key(&self, key: &str) -> Result<(), String> {
        let key = key.trim();
        if !key.is_empty() {
            if !key.chars().all(|c| c.is_ascii_graphic()) {
                return Err("This is not a key.".into());
            }
            connect::openrouter_key(&self.http, &self.base, key).await?;
        }
        self.change(|s| s.openrouter = key.to_owned())
    }

    /// Every model there is, from the last few hours.
    pub async fn models(&self) -> Result<Arc<Vec<Model>>, String> {
        if let Some((at, list)) = &*self.list.lock().unwrap() {
            if at.elapsed() < FRESH {
                return Ok(list.clone());
            }
        }
        let list = Arc::new(catalog::openrouter(&connect::openrouter_models(&self.http, &self.base).await?));
        *self.list.lock().unwrap() = Some((Instant::now(), list.clone()));
        Ok(list)
    }

    pub async fn model(&self, id: &str) -> Result<Model, String> {
        let found = self.models().await?.iter().find(|m| m.id == id).cloned();
        found.ok_or_else(|| format!("{id} is not offered any more. Take it off the list on the Add-ons page."))
    }

    /// Put a model on the list to ask from, or take it off.
    pub fn pick(&self, id: &str, on: bool) -> Result<(), String> {
        if on && self.picked().len() >= MODELS_MAX && !self.picked().iter().any(|m| m == id) {
            return Err(format!("At most {MODELS_MAX} models fit on the list."));
        }
        self.change(|s| {
            s.models.retain(|m| m != id);
            if on {
                s.models.push(id.to_owned());
            }
        })
    }

    pub fn picked(&self) -> Vec<String> {
        self.saved.lock().unwrap().models.clone()
    }

    /// Change `once`, `month` or `private`.
    pub fn limits(&self, once: Option<f64>, month: Option<f64>, private: Option<bool>) -> Result<(), String> {
        if [once, month].into_iter().flatten().any(|d| !d.is_finite() || !(0. ..=1000.).contains(&d)) {
            return Err("A limit goes from 0 to 1000 dollars.".into());
        }
        self.change(|s| {
            s.once = once.unwrap_or(s.once);
            s.month = month.unwrap_or(s.month);
            s.private = private.unwrap_or(s.private);
        })
    }

    /// The most one consultation may cost.
    pub fn once(&self) -> f64 {
        self.saved.lock().unwrap().once
    }

    /// What this month still has.
    pub fn left(&self) -> f64 {
        let s = self.saved.lock().unwrap();
        let spent = if s.spent.month == now() { s.spent.dollars } else { 0. };
        (s.month - spent).max(0.)
    }

    fn spend(&self, dollars: f64) -> Result<(), String> {
        self.change(|s| {
            let month = now();
            if s.spent.month != month {
                s.spent = Spent { month, dollars: 0. };
            }
            s.spent.dollars += dollars;
        })
    }

    /// The built-in roles and the user's own.
    pub fn roles(&self) -> Vec<Role> {
        let own = self.saved.lock().unwrap().roles.clone();
        roles::built_in().into_iter().chain(own).collect()
    }

    /// Keep a role of the user under its name; empty instructions take it away.
    pub fn set_role(&self, name: &str, about: &str) -> Result<(), String> {
        let (name, about) = (name.trim(), about.trim());
        let id = roles::id_of(name);
        if id.is_empty() {
            return Err("Give the role a name.".into());
        }
        if roles::built_in().iter().any(|r| r.id == id) {
            return Err(format!("There is a role {name} already."));
        }
        self.change(|s| {
            s.roles.retain(|r| r.id != id);
            if !about.is_empty() {
                s.roles.push(Role { id, name: name.into(), about: about.into() });
            }
        })
    }

    /// Keep a group under its name; without models it is taken away.
    pub fn set_group(&self, group: Group) -> Result<(), String> {
        if group.name.trim().is_empty() {
            return Err("Give the group a name.".into());
        }
        self.change(|s| {
            s.groups.retain(|g| g.name != group.name);
            if !group.who.is_empty() {
                s.groups.push(group);
            }
        })
    }

    /// Ask one model and count what it cost. An answer without a cost counts as the most it can have been.
    pub async fn ask(
        &self,
        id: &str,
        role: &str,
        messages: &[Value],
        write: u64,
        wrote: impl FnMut(usize),
    ) -> Result<Answer, String> {
        let Some(("openrouter", model)) = catalog::split(id) else { return Err(format!("{id} is no model")) };
        let (key, private) = {
            let s = self.saved.lock().unwrap();
            (s.openrouter.clone(), s.private)
        };
        if key.is_empty() {
            return Err("Enter a key for OpenRouter on the Add-ons page first.".into());
        }
        let about = self.model(id).await?;
        let ask = Ask { model, role, messages, write, private };
        let mut answer = connect::openrouter(&self.http, &self.base, &key, &ask, wrote).await?;
        let cost = answer.cost.unwrap_or_else(|| about.cost(answer.read, answer.written));
        answer.cost = Some(cost);
        self.spend(cost)?;
        Ok(answer)
    }

    /// What the app shows. The key is never in it, only that there is one.
    pub fn view(&self) -> Value {
        let left = self.left();
        let s = self.saved.lock().unwrap();
        let list = self.list.lock().unwrap().as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
        let named = |id: &String| match list.iter().find(|m| m.id == *id) {
            Some(m) => json!(m),
            None => json!({"id": id, "name": catalog::split(id).map_or(id.as_str(), |x| x.1)}),
        };
        json!({"key": !s.openrouter.is_empty(), "models": s.models.iter().map(named).collect::<Vec<_>>(),
            "own_roles": s.roles, "roles": roles::built_in().iter().chain(&s.roles).collect::<Vec<_>>(),
            "groups": s.groups, "once": s.once, "month": s.month, "left": left, "private": s.private,
            "workflows": crate::workflows::ALL})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::{get, post};
    use axum::{Json, Router};

    async fn openrouter() -> String {
        let list = json!({"data": [{"id": "a/b", "name": "B", "context_length": 9,
            "pricing": {"prompt": "0.01", "completion": "0.02"}}]});
        let chat = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}],\
            \"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5}}\n\ndata: [DONE]\n\n";
        let app = Router::new()
            .route("/key", get(|| async { "{}" }))
            .route("/models", get(move || async move { Json(list) }))
            .route("/chat/completions", post(move || async move { chat }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        base
    }

    #[test]
    fn months_follow_the_calendar() {
        assert_eq!([month(0), month(951_782_400), month(1_798_761_599)], ["1970-01", "2000-02", "2026-12"]);
        assert_eq!(month(1_798_761_600), "2027-01");
    }

    #[tokio::test]
    async fn the_key_is_kept_and_never_shown_and_what_is_spent_counts() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("consult.json");
        let s = Store::at(file.clone(), openrouter().await).unwrap();
        assert!(!s.ready());
        s.set_key(" top-secret ").await.unwrap();
        s.pick("openrouter:a/b", true).unwrap();
        s.models().await.unwrap();
        assert!(s.ready() && !s.view().to_string().contains("top-secret"));
        assert_eq!(s.view()["models"][0]["name"], "B");
        let messages = [json!({"role": "user", "content": "x"})];
        let a = s.ask("openrouter:a/b", "r", &messages, 5, |_| {}).await.unwrap();
        assert!((a.cost.unwrap() - 0.2).abs() < 1e-9);
        // another start reads it back
        let again = Store::at(file.clone(), "http://127.0.0.1:9".into()).unwrap();
        assert!((again.left() - 19.8).abs() < 1e-9 && again.ready());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        s.set_key("").await.unwrap();
        assert!(!s.ready() && !std::fs::read_to_string(&file).unwrap().contains("top-secret"));
    }

    #[test]
    fn limits_roles_and_groups_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::at(dir.path().join("c.json"), String::new()).unwrap();
        assert!(s.limits(Some(-1.), None, None).is_err() && s.limits(Some(f64::NAN), None, None).is_err());
        s.limits(Some(0.5), None, Some(false)).unwrap();
        assert_eq!((s.once(), &s.view()["private"]), (0.5, &json!(false)));
        assert!(s.set_role("Reviewer", "x").is_err() && s.set_role(" ", "x").is_err());
        s.set_role("Game Designer", "Look for fun.").unwrap();
        assert!(s.roles().iter().any(|r| r.id == "game-designer"));
        s.set_role("Game Designer", "").unwrap();
        assert_eq!(s.roles().len(), roles::built_in().len());
        let who = vec![Who { model: "openrouter:a/b".into(), role: "reviewer".into() }];
        s.set_group(Group { name: "Cheap".into(), who }).unwrap();
        s.set_group(Group { name: "Cheap".into(), who: vec![] }).unwrap();
        assert_eq!(s.view()["groups"], json!([]));
        for i in 0..MODELS_MAX {
            s.pick(&format!("openrouter:{i}"), true).unwrap();
        }
        assert!(s.pick("openrouter:more", true).is_err() && s.pick("openrouter:1", true).is_ok());
    }
}
