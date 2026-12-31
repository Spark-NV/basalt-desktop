use crate::{
    chat::held,
    state::{State, text},
};
use serde_json::{Value as V, json};

#[derive(Default)]
pub struct Approval {
    pub id: String,
    pub denying: bool,
    pub sending: bool,
}
pub fn reason_key(salty: bool) -> &'static str {
    if salty { "salty-reason" } else { "reason" }
}
pub fn prefix_key(salty: bool) -> &'static str {
    if salty { "salty-prefix" } else { "prefix" }
}

impl State {
    pub(crate) fn sync_approval(&mut self, salty: bool) {
        let c = self.conv(salty);
        let pending = held(&c.turns);
        let id = pending.first().map_or("", |p| text(&p["id"]));
        if c.approval.id == id {
            return;
        }
        let prefix = pending.first().map_or("", |p| text(&p["prefix"])).to_owned();
        // what a server suggests as the answer to its question
        let start = pending.first().map(|p| &p["start"]).filter(|v| !v.is_null());
        let start = start.map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned));
        // a question to answer in words takes the keyboard, but not from a message that is being written
        let written = |p: &&V| p["kind"] == "question" && p["confirm"] != true;
        let written =
            pending.first().is_some_and(|p| written(p) && (p["several"] == true || p["options"] == json!([])));
        let id = id.to_owned();
        if written && !salty && self.field("message").is_empty() {
            self.focus = Some(reason_key(salty));
        }
        self.conv_mut(salty).approval = Approval { id, ..Default::default() };
        self.fields.remove(reason_key(salty));
        self.fields.insert(prefix_key(salty), prefix);
        if let Some(start) = start {
            self.fields.insert(reason_key(salty), start);
        }
    }
    /// The card that waits is a question of an MCP server.
    fn server_asks(&self) -> bool {
        held(&self.chat.turns).first().is_some_and(|p| p["kind"] == "question")
    }
    pub fn reason_hint(&self) -> &'static str {
        if self.server_asks() { "Your answer" } else { "Reason, optional" }
    }
    pub fn begin_denial(&mut self, salty: bool, id: &str) {
        let a = &mut self.conv_mut(salty).approval;
        if !a.sending && a.id == id && !id.is_empty() {
            a.denying = true;
            self.focus = Some(reason_key(salty))
        }
    }
    pub fn submit_approval_field(&mut self, key: &str) {
        let salty = key.starts_with("salty-");
        let a = &self.conv(salty).approval;
        let id = a.id.clone();
        if key == reason_key(salty) && a.denying {
            self.decide(salty, id, false, None)
        } else if key == reason_key(salty) && self.server_asks() {
            self.answer_written(&id)
        } else if key == prefix_key(salty) {
            self.decide(salty, id, true, Some(self.field(key).to_owned()))
        }
    }
    pub fn decide(&mut self, salty: bool, id: String, approve: bool, prefix: Option<String>) {
        self.sync_approval(salty);
        let c = self.conv(salty);
        if c.id.is_empty() || c.approval.sending || c.approval.id != id || id.is_empty() {
            return;
        }
        let mut body = json!({"id":id,"approve":approve});
        if !approve {
            body["reason"] = json!(self.field(reason_key(salty)).trim())
        } else if let Some(prefix) = prefix {
            let p = held(&c.turns)[0];
            if p["kind"] != "run" || text(&p["prefix"]).is_empty() {
                return;
            }
            if prefix.trim().is_empty() {
                self.error = "Enter a command prefix.".into();
                return;
            }
            body["prefix"] = json!(prefix)
        }
        self.send_decision(salty, id, body)
    }
    /// Allow the call or question that waits, with more for the Agent in `with`.
    fn allow(&mut self, id: &str, with: V) {
        self.sync_approval(false);
        let a = &self.chat.approval;
        if self.chat.id.is_empty() || a.sending || a.id != id || id.is_empty() {
            return;
        }
        let mut body = json!({"id": id, "approve": true});
        body.as_object_mut().unwrap().extend(with.as_object().cloned().unwrap_or_default());
        self.send_decision(false, id.to_owned(), body)
    }
    pub fn allow_once(&mut self, id: &str) {
        self.allow(id, json!({}))
    }
    /// Let the tool of a server run without asking from now on.
    pub fn allow_always(&mut self, id: &str) {
        self.allow(id, json!({"always": true}))
    }
    /// Answer a question of a server.
    pub fn answer_server(&mut self, id: &str, answer: &str) {
        self.allow(id, json!({"reason": answer}))
    }
    pub fn answer_written(&mut self, id: &str) {
        let answer = self.field(reason_key(false)).trim().to_owned();
        self.answer_server(id, &answer);
        self.focus = Some("message");
    }
    pub fn refuse(&mut self, id: &str) {
        self.decide(false, id.to_owned(), false, None)
    }
    fn send_decision(&mut self, salty: bool, id: String, body: V) {
        let chat = self.conv(salty).id.clone();
        self.conv_mut(salty).approval.sending = true;
        self.error.clear();
        self.request("agent:request", json!(["POST", format!("/a/v1/chats/{chat}/decide"), body]), move |s, r| {
            let c = s.conv_mut(salty);
            if c.id == chat
                && c.approval.id == id
                && let Err(e) = r
            {
                c.approval.sending = false;
                s.error = e
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn denial_keeps_a_failed_reason_and_never_applies_to_the_next_request() {
        let mut s = State::default();
        s.chat.id = "test".into();
        s.chat.turns = vec![
            json!({"role":"tool","pending":{"id":"a","kind":"edit"}}),
            json!({"role":"tool","pending":{"id":"b","kind":"run","prefix":"echo hi"}}),
        ];
        s.sync_approval(false);
        s.decide(false, "b".into(), true, None);
        s.begin_denial(false, "a");
        assert!(s.outbox.is_empty());
        s.fields.insert("reason", "  Skip  ".into());
        s.submit_approval_field("reason");
        assert_eq!(s.outbox[0]["args"][2], json!({"id":"a","approve":false,"reason":"Skip"}));
        s.receive(json!({"id":1,"reply":{"ok":false,"error":"Retry"}}));
        assert!(!s.chat.approval.sending);
        assert_eq!(s.field("reason"), "  Skip  ");
        s.chat.turns[0]["decided"] = json!("denied");
        s.sync_approval(false);
        assert!(s.field("reason").is_empty());
        assert_eq!(s.field("prefix"), "echo hi");
        s.submit_approval_field("reason");
        assert_eq!(s.outbox.len(), 1);
    }
    #[test]
    fn a_server_gets_the_answer_that_was_written() {
        let mut s = State::default();
        s.chat.id = "c".into();
        s.chat.turns = vec![json!({"role":"tool","pending":{"id":"a","kind":"mcp","always":true}})];
        s.allow_always("b");
        s.allow_always("a");
        s.allow_once("a");
        assert_eq!((s.outbox.len(), &s.outbox[0]["args"][2]), (1, &json!({"id":"a","approve":true,"always":true})));
        s.chat.turns = vec![json!({"role":"tool","pending":{"id":"q","kind":"question","start":5}})];
        s.sync_approval(false);
        assert_eq!(s.field("reason"), "5");
        s.fields.insert("reason", " 7 ".into());
        s.submit_approval_field("reason");
        assert_eq!(s.outbox[1]["args"][2], json!({"id":"q","approve":true,"reason":"7"}));
    }
    #[test]
    fn editable_prefix_is_bound_to_the_current_command() {
        let mut s = State::default();
        s.chat.id = "abc".into();
        s.chat.turns = vec![
            json!({"role":"tool","pending":{"id":"p","kind":"run","prefix":"echo hello","command":"echo hello there"}}),
        ];
        s.sync_approval(false);
        s.fields.insert("prefix", "echo hello there".into());
        s.submit_approval_field("prefix");
        assert_eq!(s.outbox[0]["args"][2], json!({"id":"p","approve":true,"prefix":"echo hello there"}));
    }
}
