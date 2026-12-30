//! Whether the models may go to the internet. They do it with the commands they run, so the Agent runs those without a
//! network while it is blocked, in every chat and from the next command on.
use crate::state::*;
use serde_json::json;

const ROUTE: &str = "/a/v1/settings";
const KEY: &str = "block_internet";

#[derive(Default)]
pub struct Internet {
    pub blocked: bool,
    saving: bool,
}

impl State {
    pub(crate) fn load_internet(&mut self) {
        self.get(ROUTE, |s, v| {
            if !s.internet.saving {
                s.internet.blocked = v[KEY] == true;
            }
        });
    }
    /// The switch shows what the Agent holds: it turns once the Agent has said so.
    pub fn toggle_internet(&mut self) {
        if std::mem::replace(&mut self.internet.saving, true) {
            return;
        }
        let args = json!(["PATCH", ROUTE, {KEY: !self.internet.blocked}]);
        self.request("agent:request", args, |s, r| {
            s.internet.saving = false;
            match r {
                Ok(v) => s.internet.blocked = v[KEY] == true,
                Err(e) => s.error = format!("Internet access could not be changed. {e}"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_shows_what_the_agent_holds() {
        let mut s = State::default();
        s.toggle_internet();
        s.toggle_internet();
        assert_eq!(s.outbox.len(), 1, "one change at a time");
        assert_eq!(s.outbox[0]["args"], json!(["PATCH", ROUTE, {"block_internet": true}]));
        assert!(!s.internet.blocked, "not before the Agent has it");
        let id = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"block_internet":true}}}));
        assert!(s.internet.blocked);
        s.toggle_internet();
        assert_eq!(s.outbox[0]["args"][2], json!({"block_internet": false}));
        let id = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":false,"error":"The disk is full."}}));
        assert!(s.internet.blocked && s.error.contains("The disk is full."));
        // the next start reads it back
        let mut s = State::default();
        s.load_internet();
        let id = s.outbox.pop().unwrap()["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"block_internet":true}}}));
        assert!(s.internet.blocked);
    }
}
