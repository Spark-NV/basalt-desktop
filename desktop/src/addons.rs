//! What the Add-ons page works with: the skills on this computer, which of them are on, and the places the user added.
//! The Agent holds all of it; every change answers the whole list.
use crate::state::*;
use serde_json::{Value as V, json};

/// The field for a new place to look for skills in.
pub const SOURCE: &str = "skill-source";
const ROUTE: &str = "/a/v1/addons";

#[derive(Default)]
pub struct Addons {
    /// `{skills, sources, own, web}` as the Agent answered last; null before.
    pub view: V,
    pub problem: String,
    /// What runs now, in words.
    pub busy: Option<&'static str>,
    /// The skills whose switch waits for the Agent, by their path.
    pub saving: Vec<String>,
}

/// The skills of one place, as the page groups them.
pub struct Group<'a> {
    /// The project's name; None for the skills every chat can use.
    pub project: Option<&'a str>,
    pub skills: Vec<&'a V>,
}

impl Addons {
    fn took(&mut self, answer: Result<V, String>) -> bool {
        self.problem = match &answer {
            Ok(v) => list(&v["failed"]).iter().map(text).collect::<Vec<_>>().join("\n"),
            Err(e) => e.clone(),
        };
        let fine = answer.is_ok();
        if let Ok(v) = answer {
            self.view = v;
        }
        fine
    }

    /// The skills for every chat, then those of each project.
    pub fn groups(&self) -> Vec<Group<'_>> {
        let mut out: Vec<Group> = Vec::new();
        for s in list(&self.view["skills"]) {
            let project = s["project"].as_str();
            match out.iter_mut().find(|g| g.project == project) {
                Some(g) => g.skills.push(s),
                None => out.push(Group { project, skills: vec![s] }),
            }
        }
        out
    }

    /// About how many tokens every message carries for the skills of all chats that are on.
    pub fn listed_tokens(&self) -> usize {
        let on = list(&self.view["skills"]).iter().filter(|s| s["on"] == true && s["project"].is_null());
        // the names of an entry's fields weigh about as much as a short description
        on.filter_map(|s| s["listed"].as_u64()).filter(|n| *n > 0).map(|n| (n as usize + 90) / 4).sum()
    }
}

impl State {
    pub(crate) fn enter_addons(&mut self) {
        self.addons.problem.clear();
        self.request("agent:request", json!(["GET", ROUTE]), |s, r| {
            s.addons.took(r);
        });
        self.mcp.problem.clear();
        self.refresh_mcp();
        self.plugins.problem.clear();
        self.refresh_plugins();
        self.consult.problem.clear();
        self.refresh_consult(|s| {
            if s.consult.view["key"] == true {
                s.find_consult_models();
            }
        });
    }

    pub fn switch_skill(&mut self, path: &str, on: bool) {
        if self.addons.saving.iter().any(|p| p == path) {
            return;
        }
        self.addons.saving.push(path.to_owned());
        let path = path.to_owned();
        let args = json!(["POST", format!("{ROUTE}/skills"), {"paths": [path], "on": on}]);
        self.request("agent:request", args, move |s, r| {
            s.addons.saving.retain(|p| *p != path);
            s.addons.took(r);
        });
    }

    fn change_addons(&mut self, doing: &'static str, route: &str, body: V, then: impl FnOnce(&mut State) + 'static) {
        if self.addons.busy.replace(doing).is_some() {
            return;
        }
        self.request("agent:request", json!(["POST", format!("{ROUTE}/{route}"), body]), move |s, r| {
            s.addons.busy = None;
            if s.addons.took(r) {
                then(s);
            }
        });
    }
    pub fn add_skill_source(&mut self) {
        let source = self.field(SOURCE).trim().to_owned();
        if !source.is_empty() {
            self.change_addons("Adding", "sources", json!({"source": source}), |s| {
                s.fields.insert(SOURCE, String::new());
            });
        }
    }
    pub fn remove_skill_source(&mut self, source: &str) {
        self.change_addons("Removing", "sources/remove", json!({"source": source}), |_| {});
    }
    /// Let models read web pages, or not.
    pub fn switch_web(&mut self, on: bool) {
        self.change_addons("Saving", "web", json!({"on": on}), |_| {});
    }
    /// Ask again before a site is read.
    pub fn forget_site(&mut self, site: &str) {
        self.change_addons("Saving", "web", json!({"site": site, "on": false}), |_| {});
    }
    pub fn refresh_skills(&mut self) {
        self.change_addons("Checking", "refresh", json!({}), |_| {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(s: &mut State, reply: V) {
        let id = s.outbox.remove(0)["id"].clone();
        s.receive(json!({"id":id,"reply":reply}));
    }
    fn view() -> V {
        json!({"own":"/o","sources":[],"skills":[
            {"id":"a","path":"/a","on":true,"listed":110,"project":null},
            {"id":"b","path":"/b","on":true,"listed":500,"project":"site"},
            {"id":"c","path":"/c","on":true,"listed":0,"project":null}]})
    }

    #[test]
    fn a_switch_waits_for_the_agent_and_the_page_shows_what_it_answers() {
        let mut s = State::default();
        s.enter_addons();
        answer(&mut s, json!({"ok":true,"value":view()}));
        answer(&mut s, json!({"ok":true,"value":{"servers":[],"offered":[]}}));
        answer(&mut s, json!({"ok":true,"value":{"plugins":[],"offered":[]}}));
        answer(&mut s, json!({"ok":true,"value":{"key":false}}));
        let groups = s.addons.groups();
        let shown: Vec<_> = groups.iter().map(|g| (g.project, g.skills.len())).collect();
        assert_eq!(shown, [(None, 2), (Some("site"), 1)]);
        assert_eq!(s.addons.listed_tokens(), 50);
        s.switch_skill("/a", false);
        s.switch_skill("/a", false);
        assert_eq!(s.outbox.len(), 1, "one change at a time");
        assert_eq!(s.outbox[0]["args"], json!(["POST", "/a/v1/addons/skills", {"paths":["/a"],"on":false}]));
        answer(&mut s, json!({"ok":false,"error":"The disk is full."}));
        assert_eq!((s.addons.problem.as_str(), s.addons.saving.len()), ("The disk is full.", 0));
        assert_eq!(s.addons.view["skills"][0]["on"], true);
    }
    #[test]
    fn a_place_is_added_once_and_stays_in_the_field_when_it_is_refused() {
        let mut s = State::default();
        s.add_skill_source();
        assert!(s.outbox.is_empty());
        s.fields.insert(SOURCE, " ~/skills ".into());
        s.add_skill_source();
        s.add_skill_source();
        assert_eq!(s.outbox.len(), 1);
        answer(&mut s, json!({"ok":false,"error":"~/skills is not a folder"}));
        assert_eq!((s.field(SOURCE), s.addons.busy), (" ~/skills ", None));
        s.add_skill_source();
        let mut v = view();
        v["failed"] = json!(["deploy: gone"]);
        answer(&mut s, json!({"ok":true,"value":v}));
        assert_eq!((s.field(SOURCE), s.addons.problem.as_str()), ("", "deploy: gone"));
    }
}
