//! What the plugins part of the Add-ons page works with. The Agent holds the plugins and runs them; every change answers
//! the whole list.
use crate::state::*;
use serde_json::{Value as V, json};

/// The field for a new plugin.
pub const PASTE: &str = "plugin-paste";
const ROUTE: &str = "/a/v1/plugins";

#[derive(Default)]
pub struct Plugins {
    /// `{plugins, offered, parts}` as the Agent answered last; null before.
    pub view: V,
    pub problem: String,
    /// A change is on its way to the Agent.
    pub busy: bool,
    /// The plugin whose tools show.
    pub open: String,
}

impl Plugins {
    pub fn starting(&self) -> bool {
        list(&self.view["plugins"]).iter().any(|p| p["state"] == "starting")
    }

    /// About how many tokens every message carries for the plugins that are on.
    pub fn tokens(&self) -> usize {
        list(&self.view["plugins"]).iter().filter(|p| p["on"] == true).map(crate::mcp::tokens).sum()
    }

    fn took(&mut self, answer: Result<V, String>) -> bool {
        self.problem = answer.as_ref().err().cloned().unwrap_or_default();
        answer.map(|v| self.view = v).is_ok()
    }
}

impl State {
    pub fn refresh_plugins(&mut self) {
        self.request("agent:request", json!(["GET", ROUTE]), |s, r| {
            // the answer to a change is newer, and says what went wrong with it
            if s.plugins.busy {
            } else if let Ok(v) = r {
                s.plugins.view = v;
            } else {
                s.plugins.took(r);
            }
        });
    }

    fn change_plugins(&mut self, route: &str, body: V, then: impl FnOnce(&mut State) + 'static) {
        if std::mem::replace(&mut self.plugins.busy, true) {
            return;
        }
        self.request("agent:request", json!(["POST", format!("{ROUTE}{route}"), body]), move |s, r| {
            s.plugins.busy = false;
            if s.plugins.took(r) {
                then(s);
            }
        });
    }
    pub fn add_plugin(&mut self) {
        let text = self.field(PASTE).trim().to_owned();
        if !text.is_empty() {
            self.change_plugins("", json!({"text": text}), |s| {
                s.fields.insert(PASTE, String::new());
            });
        }
    }
    /// Add a plugin that opencode has.
    pub fn take_plugin(&mut self, target: &str, from: &str) {
        self.change_plugins("/take", json!({"target": target, "from": from}), |_| {});
    }
    pub fn switch_plugin(&mut self, target: &str, on: bool) {
        self.change_plugins("/switch", json!({"target": target, "on": on}), |_| {});
    }
    pub fn start_plugin(&mut self, target: &str) {
        self.change_plugins("/start", json!({"target": target}), |_| {});
    }
    /// Fetch a package anew.
    pub fn update_plugin(&mut self, target: &str) {
        self.change_plugins("/update", json!({"target": target}), |_| {});
    }
    /// Fetch opencode's own packages, which some plugins need.
    pub fn fetch_plugin_parts(&mut self) {
        self.change_plugins("/parts", json!({}), |_| {});
    }
    pub fn remove_plugin(&mut self, target: &str) {
        self.change_plugins("/remove", json!({"target": target}), |_| {});
    }
    /// Let a tool run without asking, or not.
    pub fn allow_plugin(&mut self, target: &str, tool: &str, on: bool) {
        self.change_plugins("/allow", json!({"target": target, "tool": tool, "on": on}), |_| {});
    }
    pub fn show_plugin(&mut self, target: &str) {
        self.plugins.open = if self.plugins.open == target { String::new() } else { target.to_owned() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(s: &mut State, reply: V) {
        let id = s.outbox.remove(0)["id"].clone();
        s.receive(json!({"id":id,"reply":reply}));
    }

    #[test]
    fn a_change_goes_out_once_and_what_was_written_stays_when_it_fails() {
        let mut s = State::default();
        s.add_plugin();
        assert!(s.outbox.is_empty());
        s.fields.insert(PASTE, " acme ".into());
        s.refresh_plugins();
        s.add_plugin();
        s.add_plugin();
        assert_eq!((s.outbox.len(), &s.outbox[1]["args"]), (2, &json!(["POST", ROUTE, {"text":"acme"}])));
        answer(&mut s, json!({"ok":true,"value":{"plugins":[]}}));
        assert!(s.plugins.view.is_null());
        answer(&mut s, json!({"ok":false,"error":"Could not fetch acme"}));
        assert_eq!((s.field(PASTE), s.plugins.problem.as_str()), (" acme ", "Could not fetch acme"));
        s.add_plugin();
        let all = json!([{"on":true,"state":"starting","size":400}, {"on":false,"size":4000}]);
        answer(&mut s, json!({"ok":true,"value":{"plugins":all}}));
        assert_eq!((s.field(PASTE), s.plugins.problem.as_str()), ("", ""));
        assert_eq!((s.plugins.tokens(), s.plugins.starting()), (100, true));
    }
}
