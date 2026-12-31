//! Consult: asking models outside this computer. The Agent holds the connection, the models and the limits, and runs a
//! consultation; here are the choices of its popup and of its part of the Add-ons page.
use crate::asking::Mode;
use crate::state::*;
use serde_json::{Value as V, json};

pub const KEY: &str = "consult-key";
pub const FIND: &str = "consult-find";
pub const DETAILS: &str = "consult-details";
pub const FILES: &str = "consult-files";
pub const LIMIT: &str = "consult-limit";
pub const ONCE: &str = "consult-once";
pub const MONTH: &str = "consult-month";
pub const ROLE: &str = "consult-role";
pub const ABOUT: &str = "consult-about";
pub const GROUP: &str = "consult-group";
/// The popup, and in it the choice that hands the whole job over.
pub const POPUP: &str = "consult";
pub const HANDS_OFF: &str = "hands-off";
const ROUTE: &str = "/a/v1/consult";
/// Where the choices of the popup are remembered.
const CHOICES: &str = "consult";
/// What a consultation is reckoned to read and write when nobody knows its files yet.
pub const USUAL: (f64, f64) = (30_000., 6_000.);
const FOUND_MAX: usize = 8;
/// Before the id of a model that is asked on the user's ChatGPT plan.
const PLAN: &str = "chatgpt:";
/// Where ChatGPT shows how much of the plan is used.
pub const USAGE: &str = "https://chatgpt.com/settings/usage";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pick {
    pub model: String,
    pub role: String,
    pub on: bool,
}

#[derive(Default)]
pub struct Consult {
    /// What the Agent holds; null before it answered.
    pub view: V,
    pub problem: String,
    pub busy: bool,
    /// Every model there is; null until the page asked for them.
    all: V,
    finding: bool,
    /// The model whose provider is being chosen, and who offers it; null until they are known.
    pub routing: Option<String>,
    pub offers: V,
    /// The page of a sign-in that is to open in the browser.
    pub visit: Option<String>,
    pub workflow: String,
    pub picks: Vec<Pick>,
    /// The model whose role is being chosen.
    pub choosing: Option<usize>,
    pub in_turn: bool,
    pub again: bool,
    /// Goes along with the message that is sent now.
    order: Option<V>,
}

/// Whether a model is asked on the user's ChatGPT plan.
pub fn on_plan(id: &str) -> bool {
    id.starts_with(PLAN)
}

fn words(v: &V, key: &str) -> String {
    text(&v[key]).to_owned()
}

impl Consult {
    pub fn ready(&self) -> bool {
        !list(&self.view["models"]).is_empty()
    }

    /// There is a key or a sign-in.
    pub fn connected(&self) -> bool {
        self.view["key"] == true || self.view["chatgpt"]["on"] == true
    }

    /// A sign-in waits for the browser.
    pub fn signing(&self) -> bool {
        self.view["chatgpt"]["signing"] == true
    }

    pub fn workflow(&self) -> &V {
        list(&self.view["workflows"]).iter().find(|w| w["id"] == self.workflow).unwrap_or(&V::Null)
    }

    pub fn model(&self, id: &str) -> &V {
        list(&self.view["models"]).iter().find(|m| m["id"] == id).unwrap_or(&V::Null)
    }

    pub fn role_name<'a>(&'a self, id: &'a str) -> &'a str {
        let role = list(&self.view["roles"]).iter().find(|r| r["id"] == id);
        role.map_or(id, |r| text(&r["name"]))
    }

    /// The usual cost of asking a model once; None while its price is not known.
    pub fn cost(&self, id: &str) -> Option<f64> {
        let m = self.model(id);
        Some(m["read"].as_f64()? * USUAL.0 + m["write"].as_f64()? * USUAL.1)
    }

    pub fn asked(&self) -> impl Iterator<Item = &Pick> {
        self.picks.iter().filter(|p| p.on)
    }

    /// The first models that fit what is looked for.
    pub fn found(&self, words: &str) -> Vec<&V> {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return vec![];
        }
        let fits = |m: &&V| {
            let name = format!("{} {}", text(&m["name"]), text(&m["id"])).to_lowercase();
            words.iter().all(|w| name.contains(w)) && !on_plan(text(&m["id"])) && self.model(text(&m["id"])).is_null()
        };
        list(&self.all).iter().filter(fits).take(FOUND_MAX).collect()
    }

    /// The models of the user's ChatGPT plan, each with whether it is on the list.
    pub fn plan_models(&self) -> Vec<(&V, bool)> {
        let picked = list(&self.view["models"]).iter().filter(|m| on_plan(text(&m["id"])));
        let known = list(&self.all).iter().filter(|m| on_plan(text(&m["id"])));
        let gone = picked.filter(|m| !list(&self.all).iter().any(|k| k["id"] == m["id"]));
        known.chain(gone).map(|m| (m, !self.model(text(&m["id"])).is_null())).collect()
    }

    /// The list of all models is still on its way.
    pub fn loading(&self) -> bool {
        self.finding
    }

    fn took(&mut self, answer: Result<V, String>) -> bool {
        let ok = match answer {
            Ok(v) => {
                self.problem = words(&v, "problem");
                self.visit = v["visit"].as_str().filter(|u| u.starts_with("https://")).map(str::to_owned);
                if (&v["key"], &v["chatgpt"]["on"]) != (&self.view["key"], &self.view["chatgpt"]["on"]) {
                    self.all = V::Null;
                }
                self.view = v;
                true
            }
            Err(e) => {
                self.problem = e;
                false
            }
        };
        // a model that was taken off the list is not asked any more
        let listed: Vec<String> = list(&self.view["models"]).iter().map(|m| words(m, "id")).collect();
        self.picks.retain(|p| listed.contains(&p.model));
        ok
    }

    fn suggested(&self, place: usize) -> String {
        let roles = list(&self.workflow()["roles"]);
        if roles.is_empty() { "advisor".into() } else { text(&roles[place % roles.len()]).into() }
    }

    /// Give the ticked models the roles this workflow suggests, no two the same while there are enough.
    fn suggest(&mut self) {
        let mut place = 0;
        for i in 0..self.picks.len() {
            self.picks[i].role = self.suggested(place);
            place += usize::from(self.picks[i].on);
        }
    }

    fn set(&mut self, who: &V) {
        let who = list(who);
        self.picks = list(&self.view["models"])
            .iter()
            .map(|m| {
                let known = who.iter().find(|w| w["model"] == m["id"]);
                let role = known.map(|w| words(w, "role")).unwrap_or_default();
                Pick { model: words(m, "id"), role, on: known.is_some() }
            })
            .collect();
        let default = self.suggested(0);
        self.picks.iter_mut().filter(|p| p.role.is_empty()).for_each(|p| p.role = default.clone());
    }

    fn who(&self) -> V {
        json!(self.asked().map(|p| json!({"model": p.model, "role": p.role})).collect::<Vec<_>>())
    }
}

/// Whether a consultation was held in these turns that can be gone on with.
pub fn held_before(turns: &[V]) -> bool {
    turns.iter().any(|t| t["consult"]["asked"].is_string())
}

impl State {
    pub fn refresh_consult(&mut self, then: impl FnOnce(&mut State) + 'static) {
        self.request("agent:request", json!(["GET", ROUTE]), |s, r| {
            if !s.consult.busy && s.consult.took(r) {
                s.find_consult_models();
                then(s);
            }
        });
    }
    /// The fields of the limits show what the Agent holds.
    pub(crate) fn consult_limits(&mut self) {
        for (field, key) in [(ONCE, "once"), (MONTH, "month")] {
            let dollars = plain(&self.consult.view[key]);
            self.fields.insert(field, dollars);
        }
    }
    fn change_consult(&mut self, route: &str, body: V, then: impl FnOnce(&mut State) + 'static) {
        if std::mem::replace(&mut self.consult.busy, true) {
            return;
        }
        self.request("agent:request", json!(["POST", format!("{ROUTE}{route}"), body]), move |s, r| {
            s.consult.busy = false;
            if s.consult.took(r) {
                s.find_consult_models();
                then(s);
            }
        });
    }

    pub fn save_consult_key(&mut self) {
        let key = self.field(KEY).trim().to_owned();
        if key.is_empty() {
            return;
        }
        self.change_consult("/key", json!({"key": key}), |s| {
            s.fields.insert(KEY, String::new());
        });
    }
    pub fn forget_consult_key(&mut self) {
        self.change_consult("/key", json!({"key": ""}), |_| {});
    }
    pub fn sign_in_consult(&mut self, another: bool) {
        self.change_consult("/sign-in", json!({"another": another}), |_| {});
    }
    pub fn leave_consult(&mut self) {
        self.change_consult("/sign-in/leave", json!({}), |_| {});
    }
    pub fn sign_out_consult(&mut self) {
        self.change_consult("/sign-out", json!({}), |_| {});
    }
    /// Load the list that the search on the page looks in.
    fn find_consult_models(&mut self) {
        let c = &mut self.consult;
        if self.page != Page::Addons || !c.connected() || !c.all.is_null() || std::mem::replace(&mut c.finding, true) {
            return;
        }
        self.request("agent:request", json!(["GET", format!("{ROUTE}/models")]), |s, r| {
            s.consult.finding = false;
            match r {
                Ok(v) => s.consult.all = v,
                Err(e) => s.consult.problem = e,
            }
        });
    }
    pub fn pick_consult_model(&mut self, id: &str, on: bool) {
        self.change_consult("/pick", json!({"model": id, "on": on}), move |s| {
            if on {
                s.fields.insert(FIND, String::new());
            }
        });
    }
    /// Show who offers a model, or hide it again.
    pub fn route_consult_model(&mut self, id: &str) {
        let c = &mut self.consult;
        c.offers = V::Null;
        if c.routing.as_deref() == Some(id) {
            c.routing = None;
            return;
        }
        c.routing = Some(id.to_owned());
        c.problem.clear();
        let of = id.to_owned();
        self.request("agent:request", json!(["POST", format!("{ROUTE}/providers"), {"model": id}]), move |s, r| {
            if s.consult.routing.as_ref() == Some(&of) {
                match r {
                    Ok(v) => s.consult.offers = v,
                    Err(e) => (s.consult.problem, s.consult.offers) = (e, json!([])),
                }
            }
        });
    }
    /// `automatic`, `cheapest`, `fastest`, or `{"only": tag}`.
    pub fn choose_consult_provider(&mut self, id: &str, via: V) {
        self.change_consult("/via", json!({"model": id, "via": via}), |_| {});
    }
    /// How hard a model thinks; an empty choice leaves it to the model.
    pub fn choose_consult_effort(&mut self, id: &str, effort: &str) {
        self.change_consult("/effort", json!({"model": id, "effort": effort}), |_| {});
    }
    pub fn save_consult_limits(&mut self) {
        let read = |s: &State, key| s.field(key).trim().trim_start_matches('$').replace(',', ".").parse::<f64>().ok();
        let (Some(once), Some(month)) = (read(self, ONCE), read(self, MONTH)) else {
            self.consult.problem = "Write the limits as amounts in dollars, such as 1.50.".into();
            return;
        };
        self.change_consult("/limits", json!({"once": once, "month": month}), State::consult_limits);
    }
    pub fn switch_consult_private(&mut self, on: bool) {
        self.change_consult("/limits", json!({"private": on}), |_| {});
    }
    pub fn save_consult_role(&mut self) {
        let (name, about) = (self.field(ROLE).trim().to_owned(), self.field(ABOUT).trim().to_owned());
        if name.is_empty() || about.is_empty() {
            self.consult.problem = "Give the role a name, and say what it looks for.".into();
            return;
        }
        self.change_consult("/role", json!({"name": name, "about": about}), |s| {
            s.fields.insert(ROLE, String::new());
            s.fields.insert(ABOUT, String::new());
        });
    }
    pub fn remove_consult_role(&mut self, name: &str) {
        self.change_consult("/role", json!({"name": name}), |_| {});
    }
    pub fn save_consult_group(&mut self) {
        let name = self.field(GROUP).trim().to_owned();
        if !name.is_empty() && self.consult.asked().next().is_some() {
            let who = self.consult.who();
            self.change_consult("/group", json!({"name": name, "who": who}), |s| {
                s.fields.insert(GROUP, String::new());
            });
        }
    }
    pub fn remove_consult_group(&mut self, name: &str) {
        self.change_consult("/group", json!({"name": name, "who": []}), |_| {});
    }

    /// Open the popup with what is written in the message box.
    pub fn open_consult(&mut self) {
        self.fields.insert(DETAILS, self.field("message").trim().to_owned());
        self.fields.insert(FILES, String::new());
        self.consult.again = false;
        self.consult.choosing = None;
        self.consult.problem.clear();
        self.error.clear();
        self.modal = Some(POPUP.into());
        self.refresh_consult(|s| {
            let last = words(&s.choice(CHOICES)["last"].clone(), "id");
            let known = last == HANDS_OFF || list(&s.consult.view["workflows"]).iter().any(|w| w["id"] == last);
            s.choose_workflow(if known { &last } else { "review" });
        });
    }
    /// Show a workflow with the models it was used with last.
    pub fn choose_workflow(&mut self, id: &str) {
        let saved = self.choice(CHOICES)[id].clone();
        let c = &mut self.consult;
        c.workflow = id.to_owned();
        c.choosing = None;
        if saved.is_object() {
            c.set(&saved["who"]);
            c.in_turn = saved["in_turn"] == true;
        } else {
            if c.picks.is_empty() {
                c.set(&V::Null);
            }
            c.in_turn = false;
            c.suggest();
        }
        if id == HANDS_OFF {
            let limit = saved["limit"].as_str().map_or_else(|| plain(&c.view["once"]), str::to_owned);
            self.fields.insert(LIMIT, limit);
        }
    }
    pub fn tick_consult(&mut self, i: usize) {
        let place = self.consult.asked().count();
        let role = self.consult.suggested(place);
        if let Some(p) = self.consult.picks.get_mut(i) {
            p.on = !p.on;
            if p.on {
                p.role = role;
            }
        }
        self.consult.choosing = None;
    }
    pub fn choose_consult_role(&mut self, i: usize, role: &str) {
        if let Some(p) = self.consult.picks.get_mut(i) {
            p.role = role.to_owned();
        }
        self.consult.choosing = None;
    }
    pub fn use_consult_group(&mut self, name: &str) {
        let groups = list(&self.consult.view["groups"]);
        if let Some(who) = groups.iter().find(|g| g["name"] == name).map(|g| g["who"].clone()) {
            self.consult.set(&who);
        }
    }

    /// Why the popup cannot send now.
    pub fn consult_waits(&self) -> Option<&'static str> {
        let c = &self.consult;
        if self.internet.blocked {
            Some("The internet is blocked for the models. Allow it below the message box first.")
        } else if self.chat.streaming {
            Some("Wait until the reply has ended.")
        } else if self.chat_model().is_empty() {
            Some("Start a model first. It reads the project and works with the answers.")
        } else if self.chat.folder.is_null() && !self.chat.talk {
            Some("Pick a folder first.")
        } else if c.asked().next().is_none() {
            Some("Tick at least one model to ask.")
        } else if c.workflow == HANDS_OFF && self.field(DETAILS).trim().is_empty() {
            Some("Say what you want done. Your model asks for the rest.")
        } else {
            None
        }
    }
    pub fn send_consult(&mut self) {
        if self.consult_waits().is_some() {
            return;
        }
        let c = &self.consult;
        let hands_off = c.workflow == HANDS_OFF;
        let limit = self.field(LIMIT).trim().trim_start_matches('$').replace(',', ".");
        let Ok(dollars) = (if hands_off { limit.parse::<f64>() } else { Ok(0.) }) else {
            self.error = "Write the limit as an amount in dollars, such as 2.50.".into();
            return;
        };
        let files: Vec<&str> = self.field(FILES).lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let order = if hands_off {
            json!({"hands_off": true, "limit": dollars, "who": c.who()})
        } else {
            json!({"workflow": c.workflow, "who": c.who(), "in_turn": c.in_turn, "again": c.again, "files": files})
        };
        let plan = c.workflow()["plan"] == true;
        let said = match self.field(DETAILS).trim() {
            "" => words(c.workflow(), "name"),
            said => said.to_owned(),
        };
        let mut kept = self.choice(CHOICES).clone();
        kept["last"] = json!({"id": c.workflow});
        kept[c.workflow.as_str()] = json!({"who": c.who(), "in_turn": c.in_turn, "limit": limit});
        self.store_choice(CHOICES, kept);
        if !self.chat.talk {
            if plan {
                self.set_mode(Mode::Plan);
            } else if hands_off {
                self.set_mode(self.mode_after_plan());
            }
        }
        self.consult.order = Some(order);
        self.enqueue(false, said, None);
        // a message that was refused takes nothing along to the next one
        if self.consult.order.take().is_none() {
            self.modal = None;
        }
    }
    /// The consultation that goes with the message being sent.
    pub(crate) fn add_consult(&mut self, salty: bool, body: &mut V) {
        if !salty && let Some(order) = self.consult.order.take() {
            body["consult"] = order;
        }
    }
}

/// An amount as one would type it.
fn plain(v: &V) -> String {
    v.as_f64().unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> V {
        let m = |id: &str| json!({"id": id, "name": id.to_uppercase(), "read": 0.000001, "write": 0.00001});
        json!({"key": true, "models": [m("a"), m("b")], "once": 1.5, "month": 20,
            "roles": [{"id": "reviewer", "name": "Reviewer"}, {"id": "skeptic", "name": "Skeptic"}],
            "groups": [{"name": "Both", "who": [{"model": "a", "role": "skeptic"}, {"model": "b", "role":
                "reviewer"}]}],
            "workflows": [{"id": "review", "name": "Review code", "roles": ["reviewer", "skeptic"]},
                {"id": "plan", "name": "Plan", "roles": ["skeptic"], "plan": true}]})
    }
    fn open() -> State {
        let mut s = State::default();
        s.server = json!({"state": "running"});
        s.frame = json!({"models": [{"id": "m", "status": {"value": "loaded"}}], "engine": {"model": "m"}});
        s.chat.id = "chat".into();
        s.chat.picked = "m".into();
        s.chat.folder = json!({"id": "f"});
        s.fields.insert("message", " look here ".into());
        s.open_consult();
        let id = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id": id, "reply": {"ok": true, "value": view()}}));
        s.outbox.clear();
        s
    }
    fn answer(s: &mut State, v: &V) {
        let id = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id": id, "reply": {"ok": true, "value": v}}));
    }
    fn body(s: &mut State) -> V {
        let sent = s.outbox.iter().find(|r| text(&r["args"][1]).ends_with("/send")).expect("it was sent");
        sent["args"][2].clone()
    }

    #[test]
    fn the_message_goes_out_with_who_is_asked_and_the_choice_is_remembered() {
        let mut s = open();
        assert_eq!((s.field(DETAILS), s.consult.workflow.as_str()), ("look here", "review"));
        assert!(s.consult_waits().unwrap().contains("Tick"));
        s.tick_consult(1);
        s.tick_consult(0);
        assert_eq!(s.consult.picks[0].role, "skeptic", "the second one gets another role");
        assert!((s.consult.cost("a").unwrap() - 0.09).abs() < 1e-9);
        s.fields.insert(FILES, "a.rs\n\n b.rs".into());
        s.send_consult();
        assert!(s.modal.is_none() && s.field("message").is_empty());
        let b = body(&mut s);
        assert_eq!(b["text"], "look here");
        assert_eq!(
            b["consult"],
            json!({"workflow": "review", "in_turn": false, "again": false, "files": ["a.rs", "b.rs"],
                "who": [{"model": "a", "role": "skeptic"}, {"model": "b", "role": "reviewer"}]})
        );
        s.chat.streaming = false;
        s.choose_workflow("plan");
        s.tick_consult(0);
        s.choose_workflow("review");
        assert!(s.consult.asked().count() == 2 && s.consult.picks[1].role == "reviewer");
    }

    #[test]
    fn a_plan_goes_to_plan_mode_and_a_handed_over_job_has_a_limit() {
        let mut s = open();
        s.fields.insert(DETAILS, String::new());
        s.choose_workflow("plan");
        s.use_consult_group("Both");
        s.send_consult();
        assert_eq!((s.chat.mode, &body(&mut s)["text"]), (Mode::Plan, &json!("Plan")));
        s.outbox.clear();
        s.chat.streaming = false;
        s.sending.clear();
        s.choose_workflow(HANDS_OFF);
        assert!(s.consult_waits().unwrap().contains("Say what you want"));
        s.fields.insert(DETAILS, "Build it".into());
        assert_eq!(s.field(LIMIT), "1.5");
        s.fields.insert(LIMIT, "lots".into());
        s.send_consult();
        assert!(s.error.contains("in dollars"));
        s.fields.insert(LIMIT, "$2,50".into());
        s.send_consult();
        let b = body(&mut s);
        assert_eq!((&b["consult"]["hands_off"], &b["consult"]["limit"]), (&json!(true), &json!(2.5)));
        assert_eq!(s.chat.mode, Mode::Ask);
    }

    #[test]
    fn a_key_leaves_the_field_once_it_is_kept_and_models_are_found_by_their_words() {
        let mut s = State::default();
        s.page = Page::Addons;
        s.fields.insert(KEY, " k ".into());
        s.save_consult_key();
        assert_eq!(s.outbox[0]["args"], json!(["POST", "/a/v1/consult/key", {"key": "k"}]));
        s.receive(json!({"id": s.outbox[0]["id"], "reply": {"ok": true, "value": view()}}));
        assert!(s.field(KEY).is_empty() && s.consult.ready());
        let all = json!([{"id": "a", "name": "A"}, {"id": "openrouter:x/big", "name": "X: Big One"}]);
        s.receive(json!({"id": s.outbox[1]["id"], "reply": {"ok": true, "value": all}}));
        assert_eq!(s.consult.found("one x").len(), 1);
        assert!(s.consult.found("a ").iter().all(|m| m["id"] != "a") && s.consult.found("").is_empty());
        s.fields.insert(ONCE, "x".into());
        s.save_consult_limits();
        assert!(s.consult.problem.contains("dollars") && s.outbox.len() == 2);
    }

    #[test]
    fn the_providers_of_one_model_show_and_one_is_chosen() {
        let mut s = State::default();
        s.route_consult_model("a");
        let first = s.outbox.pop().unwrap()["id"].clone();
        s.route_consult_model("b");
        let offers = json!([{"tag": "p"}]);
        s.receive(json!({"id": first, "reply": {"ok": true, "value": offers}}));
        assert!(s.consult.offers.is_null(), "those of another model are not shown");
        answer(&mut s, &offers);
        assert_eq!(s.consult.offers, offers);
        s.choose_consult_provider("b", json!({"only": "p"}));
        assert_eq!(s.outbox.pop().unwrap()["args"][2], json!({"model": "b", "via": {"only": "p"}}));
        s.route_consult_model("b");
        assert!(s.consult.routing.is_none() && s.outbox.is_empty());
    }

    #[test]
    fn a_sign_in_opens_one_page_and_brings_its_models() {
        let mut s = State::default();
        s.page = Page::Addons;
        s.sign_in_consult(false);
        let mut v =
            json!({"key": false, "models": [], "chatgpt": {"on": false, "signing": true}, "visit": "https://x"});
        answer(&mut s, &v);
        assert!(s.consult.visit.take().is_some() && s.consult.signing() && s.outbox.is_empty());
        v["chatgpt"] = json!({"on": true, "signing": false});
        v["visit"] = V::Null;
        s.refresh_consult(|_| {});
        answer(&mut s, &v);
        assert!(s.consult.visit.is_none() && s.consult.connected() && !s.consult.ready());
        assert_eq!(s.outbox.pop().unwrap()["args"][1], "/a/v1/consult/models");
        let all = json!([{"id": "chatgpt:big"}, {"id": "openrouter:x"}]);
        s.consult.all = all;
        s.consult.view["models"] = json!([{"id": "chatgpt:old"}]);
        let on: Vec<_> = s.consult.plan_models().into_iter().map(|(m, on)| (text(&m["id"]).to_owned(), on)).collect();
        assert_eq!(on, [("chatgpt:big".into(), false), ("chatgpt:old".into(), true)]);
        assert!(on_plan("chatgpt:big") && !on_plan("openrouter:openai/big"));
    }
}
