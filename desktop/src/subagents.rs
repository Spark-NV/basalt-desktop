//! The subagents of the open chat: which of them are at work, and the one whose own chat is shown in its place.
use crate::{
    chat::{Conversation, patch},
    state::*,
};
use serde_json::{Value as V, json};

pub const MENU: &str = "subagents";

#[derive(Default)]
pub struct Subagents {
    shown: Option<Conversation>,
    ticket: u64,
    /// Events that came while the shown one is read from the Agent.
    early: Option<Vec<V>>,
}

/// A subagent at work, by the call of its task.
#[derive(Debug, PartialEq)]
pub struct Working {
    pub call: String,
    pub task: String,
    pub steps: usize,
}

fn first_line(task: &str) -> String {
    task.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Sub-agent").chars().take(120).collect()
}

impl State {
    pub fn working_subagents(&self) -> Vec<Working> {
        if !self.chat.streaming {
            return vec![];
        }
        let turns = &self.chat.turns;
        let reply = &turns[turns.iter().rposition(|t| t["role"] == "user").unwrap_or(0)..];
        let calls = || reply.iter().flat_map(|t| list(&t["tool_calls"]));
        reply
            .iter()
            .filter(|t| t["role"] == "tool" && t["steps"].is_array() && t["note"].is_null())
            .filter(|t| text(&t["content"]).is_empty())
            .filter_map(|t| {
                let call = calls().find(|c| c["id"] == t["tool_call_id"] && c["function"]["name"] == "task")?;
                let args: V = serde_json::from_str(text(&call["function"]["arguments"])).unwrap_or_default();
                let steps = list(&t["steps"]).len();
                Some(Working { call: text(&call["id"]).into(), task: first_line(text(&args["task"])), steps })
            })
            .collect()
    }
    /// The subagent whose chat is shown instead of the open one.
    pub fn shown_subagent(&self) -> Option<&Conversation> {
        self.subagents.shown.as_ref()
    }
    /// The conversation a pane shows. What the user does in the chat goes to `conv`.
    pub fn on_screen(&self, salty: bool) -> &Conversation {
        self.shown_subagent().filter(|_| !salty).unwrap_or(self.conv(salty))
    }
    pub fn show_main_chat(&mut self) {
        self.subagents.shown = None;
        self.subagents.early = None;
        if self.modal.as_deref() == Some(MENU) {
            self.modal = None;
        }
    }
    pub fn show_subagent(&mut self, call: &str) {
        self.modal = None;
        let Some(working) = self.working_subagents().into_iter().find(|w| w.call == call) else { return };
        let id = format!("{}/{call}", self.chat.id);
        // what it does is what the user came to see
        self.cache.entry(format!("work/false/{id}/1")).or_insert(json!(true));
        self.subagents.shown = Some(Conversation {
            id,
            picked: call.into(),
            title: working.task,
            folder: self.chat.folder.clone(),
            generation: self.chat.generation,
            streaming: true,
            ..Default::default()
        });
        self.read_subagent();
    }
    fn read_subagent(&mut self) {
        let Some(shown) = &self.subagents.shown else { return };
        let route = format!("/a/v1/chats/{}/subagents/{}", encode(&self.chat.id), encode(&shown.picked));
        self.subagents.ticket += 1;
        self.subagents.early = Some(vec![]);
        let ticket = self.subagents.ticket;
        self.request("agent:request", json!(["GET", route]), move |s, r| {
            if s.subagents.ticket != ticket || s.subagents.shown.is_none() {
                return;
            }
            // one that cannot be read is done
            let Ok(v) = r else { return s.show_main_chat() };
            let early = s.subagents.early.take().unwrap_or_default();
            if let Some(shown) = &mut s.subagents.shown {
                shown.turns = list(&v["turns"]).to_vec();
                shown.seq = v["seq"].as_u64().unwrap_or_default();
            }
            early.iter().for_each(|event| s.subagent_event(event));
        });
    }
    /// An event of a subagent's own chat; only the shown one is followed.
    pub(crate) fn subagent_event(&mut self, event: &V) {
        let Some(shown) = self.subagents.shown.as_mut().filter(|c| event["chat"] == c.id) else { return };
        if let Some(early) = &mut self.subagents.early {
            early.push(event.clone());
            return;
        }
        let seq = event["seq"].as_u64().unwrap_or_default();
        if seq <= shown.seq {
            return;
        }
        let next = seq == shown.seq + 1;
        shown.seq = seq;
        if !next || event["type"] == "turns" && !patch(&mut shown.turns, event) {
            self.read_subagent();
        }
    }
    /// Back to the main chat when the shown subagent is done, and no menu without one to pick.
    pub(crate) fn follow_subagents(&mut self) {
        let menu = self.modal.as_deref() == Some(MENU);
        if self.subagents.shown.is_none() && !menu {
            return;
        }
        let working = self.working_subagents();
        let done = self.subagents.shown.as_ref().is_some_and(|c| !working.iter().any(|w| w.call == c.picked));
        if done || menu && working.is_empty() {
            self.show_main_chat();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat() -> State {
        let mut s = State::default();
        s.chat.id = "c".into();
        s.chat.streaming = true;
        let args = json!({"task":"\nLook at a\nb"}).to_string();
        let call = |id: &str, name: &str| json!({"id":id,"function":{"name":name,"arguments":args}});
        s.chat.turns = vec![
            json!({"role":"user","content":"go"}),
            json!({"role":"assistant","tool_calls":[call("a","task"),call("b","task"),call("r","consult")]}),
            json!({"role":"tool","tool_call_id":"a","content":"","steps":[{"call":{},"res":null}]}),
            json!({"role":"tool","tool_call_id":"b","content":"found","note":"3 steps","steps":[]}),
            json!({"role":"tool","tool_call_id":"r","content":"","steps":[]}),
        ];
        s
    }
    fn answer(s: &mut State, value: V) {
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":value}}));
    }
    fn event(seq: u64, from: u64, turns: V) -> V {
        let len = from + list(&turns).len() as u64;
        json!({"type":"turns","chat":"c/a","of":"c","seq":seq,"from":from,"len":len,"turns":turns,"streaming":false})
    }

    #[test]
    fn a_shown_subagent_is_followed_until_it_is_done() {
        let mut s = chat();
        assert_eq!(s.working_subagents(), [Working { call: "a".into(), task: "Look at a".into(), steps: 1 }]);
        s.show_subagent("b");
        assert!(s.shown_subagent().is_none(), "one that is done is not shown");
        s.show_subagent("a");
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/a/v1/chats/c/subagents/a");
        // one event the answer holds already, and one it does not
        s.agent_event(&event(4, 1, json!([{"role":"assistant","content":"old"}])));
        s.agent_event(&event(5, 1, json!([{"role":"assistant","content":"new"}])));
        answer(&mut s, json!({"seq":4,"turns":[{"role":"user","content":"Look"},{"role":"assistant","content":"o"}]}));
        assert_eq!(s.on_screen(false).turns[1]["content"], "new");
        assert!(!s.live.contains_key("c/a"), "it is no chat of the list");
        // a missing event reads it again
        s.agent_event(&event(7, 1, json!([])));
        assert_eq!(s.outbox.last().unwrap()["args"][1], "/a/v1/chats/c/subagents/a");
        answer(&mut s, json!({"seq":7,"turns":[{"role":"user","content":"Look"}]}));
        let done = json!([{"role":"tool","tool_call_id":"a","content":"","note":"1 step","steps":[]}]);
        s.agent_event(&json!({"type":"turns","chat":"c","from":2,"len":3,"turns":done}));
        assert!(s.shown_subagent().is_none(), "done: the main chat is back");
        assert_eq!(s.on_screen(false).id, "c");
    }
    #[test]
    fn a_subagent_that_cannot_be_read_gives_way_to_the_main_chat() {
        let mut s = chat();
        s.show_subagent("a");
        let id = s.outbox.last().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":false,"error":"This sub-agent is done."}}));
        assert!(s.shown_subagent().is_none() && s.error.is_empty());
    }
}
