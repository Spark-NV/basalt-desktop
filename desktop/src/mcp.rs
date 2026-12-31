//! What the MCP servers part of the Add-ons page works with. The Agent holds the servers and runs them; every change
//! answers the whole list.
use crate::state::*;
use serde_json::{Value as V, json};

/// The field for a new server.
pub const PASTE: &str = "mcp-paste";
const ROUTE: &str = "/a/v1/mcp";

#[derive(Default)]
pub struct Mcp {
    /// `{servers, offered}` as the Agent answered last; null before.
    pub view: V,
    pub problem: String,
    /// A change is on its way to the Agent.
    pub busy: bool,
    /// The server whose tools show.
    pub open: String,
    /// The page of a sign-in that is to open in the browser.
    pub visit: Option<String>,
}

impl Mcp {
    /// A server starts, or waits for the browser.
    pub fn starting(&self) -> bool {
        list(&self.view["servers"]).iter().any(|s| s["state"] == "starting" || s["state"] == "signing")
    }

    /// About how many tokens every message carries for the servers that are on.
    pub fn tokens(&self) -> usize {
        list(&self.view["servers"]).iter().filter(|s| s["on"] == true).map(tokens).sum()
    }

    fn took(&mut self, answer: Result<V, String>) -> bool {
        self.problem = answer.as_ref().err().cloned().unwrap_or_default();
        let fine = answer.is_ok();
        if let Ok(v) = answer {
            self.visit = v["visit"].as_str().filter(|u| u.starts_with("http")).map(str::to_owned);
            self.view = v;
        }
        fine
    }
}

/// About how many tokens the tools of a server take.
pub fn tokens(server: &V) -> usize {
    server["size"].as_u64().unwrap_or(0) as usize / 4
}

/// The arguments of a call, one on each line.
pub fn arguments(args: &V) -> String {
    let word = |v: &V| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
    match args.as_object() {
        Some(all) => all.iter().map(|(k, v)| format!("{k}: {}", word(v))).collect::<Vec<_>>().join("\n"),
        None => String::new(),
    }
}

impl State {
    pub fn refresh_mcp(&mut self) {
        self.request("agent:request", json!(["GET", ROUTE]), |s, r| {
            // the answer to a change is newer, and says what went wrong with it
            if s.mcp.busy {
            } else if let Ok(v) = r {
                s.mcp.view = v;
            } else {
                s.mcp.took(r);
            }
        });
    }

    fn change_mcp(&mut self, route: &str, body: V, then: impl FnOnce(&mut State) + 'static) {
        if std::mem::replace(&mut self.mcp.busy, true) {
            return;
        }
        self.request("agent:request", json!(["POST", format!("{ROUTE}{route}"), body]), move |s, r| {
            s.mcp.busy = false;
            if s.mcp.took(r) {
                then(s);
            }
        });
    }
    pub fn add_mcp(&mut self) {
        let text = self.field(PASTE).trim().to_owned();
        if !text.is_empty() {
            self.change_mcp("", json!({"text": text}), |s| {
                s.fields.insert(PASTE, String::new());
            });
        }
    }
    /// Add a server that another program is set up with.
    pub fn take_mcp(&mut self, name: &str, from: &str) {
        self.change_mcp("/take", json!({"name": name, "from": from}), |_| {});
    }
    pub fn switch_mcp(&mut self, name: &str, on: bool) {
        self.change_mcp("/switch", json!({"name": name, "on": on}), |_| {});
    }
    pub fn start_mcp(&mut self, name: &str) {
        self.change_mcp("/start", json!({"name": name}), |_| {});
    }
    pub fn sign_in_mcp(&mut self, name: &str) {
        self.change_mcp("/sign-in", json!({"name": name}), |_| {});
    }
    pub fn leave_mcp(&mut self, name: &str) {
        self.change_mcp("/sign-in/leave", json!({"name": name}), |_| {});
    }
    pub fn sign_out_mcp(&mut self, name: &str) {
        self.change_mcp("/sign-out", json!({"name": name}), |_| {});
    }
    pub fn remove_mcp(&mut self, name: &str) {
        self.change_mcp("/remove", json!({"name": name}), |_| {});
    }
    /// Let a tool run without asking, or not.
    pub fn allow_mcp(&mut self, name: &str, tool: &str, on: bool) {
        self.change_mcp("/allow", json!({"name": name, "tool": tool, "on": on}), |_| {});
    }
    pub fn show_mcp(&mut self, name: &str) {
        self.mcp.open = if self.mcp.open == name { String::new() } else { name.to_owned() };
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
    fn a_change_goes_out_once_and_an_older_answer_does_not_undo_it() {
        let mut s = State::default();
        s.add_mcp();
        assert!(s.outbox.is_empty());
        s.fields.insert(PASTE, " npx one ".into());
        s.refresh_mcp();
        s.add_mcp();
        s.add_mcp();
        assert_eq!((s.outbox.len(), &s.outbox[1]["args"]), (2, &json!(["POST", "/a/v1/mcp", {"text":"npx one"}])));
        answer(&mut s, json!({"ok":true,"value":{"servers":[],"offered":[]}}));
        assert!(s.mcp.view.is_null());
        answer(&mut s, json!({"ok":false,"error":"This is no server"}));
        assert_eq!((s.field(PASTE), s.mcp.problem.as_str(), s.mcp.busy), (" npx one ", "This is no server", false));
        s.add_mcp();
        let one = json!({"name":"one","on":true,"state":"starting","size":400});
        answer(&mut s, json!({"ok":true,"value":{"servers":[one, {"name":"two","on":false,"size":4000}]}}));
        assert_eq!((s.field(PASTE), s.mcp.problem.as_str()), ("", ""));
        assert_eq!((s.mcp.tokens(), s.mcp.starting()), (100, true));
    }
    #[test]
    fn arguments_read_as_lines() {
        assert_eq!(arguments(&json!({"path":"/a b","deep":{"n":[1]}})), "path: /a b\ndeep: {\"n\":[1]}");
        assert_eq!(arguments(&json!({})), "");
    }
}
