//! Chat templates: which one each model is asked with, and the ones the user adds beside a model's own. The engine lists
//! what it can use in its models' rows, the Manager keeps the files, and the choice is this app's.
use crate::state::*;
use serde_json::{Value as V, json};

/// The field for a new template.
pub const SOURCE: &str = "template-source";
/// The model's own.
pub const OWN: &str = "default";
const ROUTE: &str = "/m/v1/templates";
const CHOICES: &str = "templates";

#[derive(Default)]
pub struct Templates {
    pub problem: String,
    /// What runs now, in words.
    pub busy: Option<&'static str>,
    /// The model a new template is for; empty is the first one.
    pub target: String,
}

fn names(row: &V) -> impl Iterator<Item = &str> {
    list(&row["chat_templates"]["names"]).iter().filter_map(V::as_str)
}

impl State {
    /// The engine's rows of the models that can take another template.
    pub fn template_models(&self) -> Vec<&V> {
        self.engine_rows().iter().filter(|m| m["chat_templates"]["dialect"].is_string()).collect()
    }
    /// The templates to choose from for a model, its own first. Empty when there is no other.
    pub fn templates_of(&self, model: &str) -> Vec<&str> {
        let row = self.engine_rows().iter().find(|m| m["id"] == model);
        let added: Vec<_> = row.into_iter().flat_map(names).collect();
        if added.is_empty() { added } else { std::iter::once(OWN).chain(added).collect() }
    }
    /// The one a model is asked with now. One that is gone leaves the model's own.
    pub fn template_of(&self, model: &str) -> &str {
        let saved = text(&self.choice(CHOICES)[model]);
        self.templates_of(model).into_iter().find(|n| *n == saved).unwrap_or(OWN)
    }
    pub fn choose_template(&mut self, model: &str, name: &str) {
        if !self.templates_of(model).contains(&name) {
            return;
        }
        let mut all = self.choice(CHOICES).clone();
        all[model] = json!(name);
        self.store_choice(CHOICES, all);
    }
    /// The model a new template is for.
    pub fn template_target(&self) -> Option<&V> {
        let all = self.template_models();
        all.iter().find(|m| m["id"] == self.templates.target).or(all.first()).copied()
    }
    pub fn add_template(&mut self) {
        let source = self.field(SOURCE).trim().to_owned();
        let Some(row) = self.template_target().filter(|_| !source.is_empty()) else { return };
        let body = json!({"dialect": row["chat_templates"]["dialect"], "source": source});
        self.change_templates("Adding", "POST", body, |s| {
            s.fields.insert(SOURCE, String::new());
        });
    }
    pub fn remove_template(&mut self, dialect: &str, name: &str) {
        self.change_templates("Removing", "DELETE", json!({"dialect": dialect, "name": name}), |_| {});
    }
    fn change_templates(&mut self, doing: &'static str, method: &str, body: V, then: fn(&mut State)) {
        if self.templates.busy.is_some() {
            return;
        }
        self.templates.busy = Some(doing);
        self.templates.problem.clear();
        self.request("manager:request", json!([method, ROUTE, body]), move |s, r| {
            s.templates.busy = None;
            match r {
                Ok(_) => {
                    then(s);
                    s.reread_engine_models();
                }
                Err(e) => s.templates.problem = e,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(s: &mut State, reply: V) -> V {
        let sent = s.outbox.pop().unwrap();
        s.receive(json!({"id":sent["id"],"reply":reply}));
        sent["args"].clone()
    }
    fn state(names: V) -> State {
        let mut s = State::default();
        s.server = json!({"state":"running","pid":1});
        s.frame = json!({"engine":{"model":"A"},"models":[{"id":"A"},{"id":"B"}]});
        s.sync_engine_models();
        answer(&mut s, rows(names));
        s
    }
    fn rows(names: V) -> V {
        json!({"ok":true,"value":{"data":[
            {"id":"A","chat_templates":{"dialect":"m5","names":names}},
            {"id":"B","chat_templates":{"dialect":"qwen","names":[]}}, {"id":"old"}]}})
    }
    #[test]
    fn a_model_keeps_the_template_chosen_for_it_while_it_is_there() {
        let mut s = state(json!(["calm"]));
        assert_eq!((s.templates_of("A"), s.templates_of("B")), (vec![OWN, "calm"], vec![]));
        let asked = |s: &State, model: &str| {
            let mut body = json!({});
            s.ask_of(false, true, model.into(), &mut body);
            body["template"].clone()
        };
        assert_eq!((s.template_of("A"), asked(&s, "A")), (OWN, V::Null));
        s.choose_template("A", "gone");
        s.choose_template("A", "calm");
        assert_eq!((s.template_of("A"), asked(&s, "A"), asked(&s, "B")), ("calm", json!("calm"), V::Null));
        s.reread_engine_models();
        answer(&mut s, rows(json!([])));
        assert_eq!((s.template_of("A"), asked(&s, "A")), (OWN, V::Null), "a template that is gone is not asked for");
    }
    #[test]
    fn a_template_is_added_for_the_chosen_model_and_read_at_once() {
        let mut s = state(json!([]));
        s.add_template();
        assert!(s.outbox.is_empty());
        s.fields.insert(SOURCE, " https://huggingface.co/a/b ".into());
        s.templates.target = "B".into();
        s.add_template();
        s.add_template();
        assert_eq!(s.outbox.len(), 1);
        let sent = answer(&mut s, json!({"ok":false,"error":"Not there."}));
        assert_eq!(sent, json!(["POST", ROUTE, {"dialect":"qwen","source":"https://huggingface.co/a/b"}]));
        assert_eq!((s.templates.problem.as_str(), s.field(SOURCE).is_empty()), ("Not there.", false));
        s.templates.target.clear();
        s.add_template();
        assert_eq!(answer(&mut s, json!({"ok":true,"value":{"name":"b"}}))[2]["dialect"], "m5", "the first model");
        assert!(s.field(SOURCE).is_empty() && s.templates.problem.is_empty());
        assert_eq!(answer(&mut s, rows(json!(["b"]))), json!(["GET", "/v1/models"]));
        s.remove_template("m5", "b");
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["DELETE", ROUTE, {"dialect":"m5","name":"b"}]));
    }
}
