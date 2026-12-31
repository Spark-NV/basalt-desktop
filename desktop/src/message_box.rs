//! What the message box does beside taking text: `@` names a file of the project, `/` a skill, Up brings back what was sent, and a
//! long paste goes along as a file.
use crate::state::*;
use serde_json::{Value as V, json};
use std::ops::Range;

/// The list of files an `@` opens, or of skills a `/` at the start of the message does.
#[derive(Default)]
pub struct Mention {
    /// The list is one of skills: `files` holds their ids, and this what each is for.
    pub skills: Option<std::collections::HashMap<String, String>>,
    /// Where the `@` is in the text, while it names a file.
    at: Option<usize>,
    query: String,
    /// The matches as the Agent answered them last, the best first.
    pub files: Vec<String>,
    pub pick: usize,
    /// The `@` whose list was closed with Escape: it stays closed.
    closed: Option<usize>,
    ticket: u64,
}

impl Mention {
    /// The skills that are on: those that fit what is typed, the ones that start with it first.
    fn offer(&mut self, skills: &[V]) {
        let id = |s: &V| text(&s["id"]).to_owned();
        let mut ids: Vec<_> = skills.iter().map(id).filter(|i| in_order(i, &self.query)).collect();
        ids.sort_by_key(|i| !i.to_lowercase().starts_with(&self.query.to_lowercase()));
        self.files = ids;
        self.skills = Some(skills.iter().map(|s| (id(s), text(&s["description"]).to_owned())).collect());
    }
}

/// The `@` the text before the caret ends in, and what is typed after it. One inside a word (an address) is none.
fn at_caret(before: &str) -> Option<(usize, &str)> {
    let at = before.rfind('@')?;
    let query = &before[at + 1..];
    let inside = before[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || "@/._-".contains(c));
    (!inside && !query.contains(char::is_whitespace)).then_some((at, query))
}
/// The skill a message names with a `/` at its very start, as far as it is typed.
fn skill_at_caret(before: &str) -> Option<&str> {
    before.strip_prefix('/').filter(|q| !q.contains(|c: char| c.is_whitespace() || c == '/'))
}
/// Whether the letters of `query` come in this order in `path`.
fn in_order(path: &str, query: &str) -> bool {
    let mut left = path.chars().flat_map(char::to_lowercase);
    query.replace('\\', "/").chars().flat_map(char::to_lowercase).all(|q| left.any(|c| c == q))
}

/// The name a pasted text gets, another one for each in a message.
fn pasted_name(files: &[V]) -> String {
    let n = files.iter().filter(|f| f["pasted"] == true).count();
    if n == 0 { "Pasted text.txt".into() } else { format!("Pasted text {}.txt", n + 1) }
}

/// From how many characters a paste goes along as a file, as the settings offer it; 0 is never.
pub const LONG_PASTE: &[(u64, &str)] =
    &[(1000, "1,000"), (4000, "4,000"), (10_000, "10,000"), (50_000, "50,000"), (0, "Never")];
const LONG_PASTE_DEFAULT: u64 = 4000;

impl State {
    pub fn mention_open(&self) -> bool {
        self.mention.at.is_some() && !self.mention.files.is_empty()
    }
    /// The message box changed, or the caret moved: `before` is the text up to the caret.
    pub fn mention_typed(&mut self, before: &str) {
        let skill = skill_at_caret(before);
        let found = at_caret(before).filter(|_| self.chat.folder["id"].is_string());
        let found = skill.map(|q| (0, q)).or(found);
        let m = &mut self.mention;
        let Some((at, query)) = found else {
            *m = Mention { ticket: m.ticket + 1, ..Default::default() };
            return;
        };
        if m.closed == Some(at) || m.at == Some(at) && m.query == query {
            return;
        }
        if m.at != Some(at) || m.skills.is_some() != skill.is_some() {
            m.files.clear();
        }
        m.skills = skill.map(|_| m.skills.take().unwrap_or_default());
        // until the Agent answers, what no longer fits leaves the list
        m.files.retain(|f| in_order(f, query));
        (m.at, m.query, m.pick, m.closed) = (Some(at), query.to_owned(), 0, None);
        m.ticket += 1;
        let ticket = m.ticket;
        let folder = encode(text(&self.chat.folder["id"]));
        let route = match skill {
            Some(_) if folder.is_empty() => "/a/v1/addons/names".into(),
            Some(_) => format!("/a/v1/addons/names?folder={folder}"),
            None => format!("/a/v1/folders/{folder}/files?q={}", encode(query)),
        };
        self.request("agent:request", json!(["GET", route]), move |s, r| {
            if s.mention.ticket != ticket {
                return;
            }
            match r {
                Ok(v) if s.mention.skills.is_some() => s.mention.offer(list(&v["skills"])),
                Ok(v) => s.mention.files = list(&v["files"]).iter().map(|f| text(f).to_owned()).collect(),
                Err(e) => s.error = e,
            }
        });
    }
    pub fn mention_step(&mut self, down: bool) {
        let n = self.mention.files.len();
        if n > 0 {
            self.mention.pick = (self.mention.pick + if down { 1 } else { n - 1 }) % n;
        }
    }
    pub fn close_mention(&mut self) {
        let m = &mut self.mention;
        *m = Mention { closed: m.at, ticket: m.ticket + 1, ..Default::default() };
    }
    /// File `i` of the list is chosen: what it replaces in the message box, and with what.
    pub fn mention_pick(&mut self, i: usize) -> Option<(Range<usize>, String)> {
        let at = self.mention.at?;
        let path = self.mention.files.get(i)?;
        let name = if self.mention.skills.is_some() {
            format!("/{path} ")
        } else if path.contains(char::is_whitespace) {
            format!("@\"{path}\" ")
        } else {
            format!("@{path} ")
        };
        let range = at..at + 1 + self.mention.query.len();
        self.close_mention();
        // the next `@` at this place is a new one
        self.mention.closed = None;
        Some((range, name))
    }

    /// The question before (or after) the one the message box shows again; None leaves the box as it is.
    pub fn recall(&mut self, older: bool) -> Option<String> {
        let to = match (self.recalled, older) {
            (None, true) => 0,
            (None, false) => return None,
            (Some(at), true) => at + 1,
            (Some(0), false) => {
                self.recalled = None;
                return Some(String::new());
            }
            (Some(at), false) => at - 1,
        };
        let asked = self.chat.turns.iter().rev().filter(|t| t["role"] == "user");
        let found = asked.map(|t| text(&t["content"])).filter(|t| !t.is_empty()).nth(to)?.to_owned();
        self.recalled = Some(to);
        Some(found)
    }

    pub fn long_paste(&self) -> Option<usize> {
        let set = self.choice("long_paste").as_u64().unwrap_or(LONG_PASTE_DEFAULT);
        (set > 0).then_some(set as usize)
    }
    pub fn set_long_paste(&mut self, characters: u64) {
        if LONG_PASTE.iter().any(|(n, _)| *n == characters) {
            self.store_choice("long_paste", json!(characters));
        }
    }
    /// A long text was pasted into the message box: it is attached instead.
    pub fn paste_long(&mut self, value: String) {
        let name = pasted_name(&self.chat.files);
        self.attach_text(&name, value, true);
    }
    /// The paste is taken back as a file: its text goes into the message box.
    pub fn unpaste(&mut self) -> Option<String> {
        let at = self.chat.files.iter().rposition(|f| f["pasted"] == true)?;
        Some(text(&self.chat.files.remove(at)["text"]).to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> State {
        let mut s = State::default();
        s.chat.folder = json!({"id":"f 1"});
        s
    }
    fn answer(s: &mut State, files: &[&str]) {
        let id = s.outbox.remove(0)["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"files":files}}}));
    }

    #[test]
    fn an_at_counts_unless_it_is_inside_a_word() {
        assert_eq!(at_caret("@hub"), Some((0, "hub")));
        assert_eq!(at_caret("see @"), Some((4, "")));
        assert_eq!(at_caret("see\n@a/b.go"), Some((4, "a/b.go")));
        assert_eq!(at_caret("(@x"), Some((1, "x")));
        for none in ["me@host", "@one two", "@@", "a/@b", "none"] {
            assert_eq!(at_caret(none), None, "{none}");
        }
    }
    #[test]
    fn the_list_follows_what_is_typed_and_a_late_answer_is_dropped() {
        let mut s = project();
        s.mention_typed("see @");
        assert_eq!(s.outbox[0]["args"], json!(["GET", "/a/v1/folders/f%201/files?q="]));
        assert!(!s.mention_open());
        answer(&mut s, &["a.rs", "src/queue.rs", "src/quit.rs"]);
        assert!(s.mention_open());
        s.mention_step(false);
        assert_eq!(s.mention.pick, 2);
        // what no longer fits is gone before the Agent answers
        s.mention_typed("see @que");
        assert_eq!((s.mention.files.clone(), s.mention.pick), (vec!["src/queue.rs".to_owned()], 0));
        s.mention_typed("see @queu");
        assert_eq!(s.outbox.len(), 2);
        answer(&mut s, &["late.rs"]);
        assert_eq!(s.mention.files, ["src/queue.rs"]);
        answer(&mut s, &["src/queue.rs", "docs/my queue.md"]);
        assert_eq!(s.mention_pick(0), Some((4..9, "@src/queue.rs ".into())));
        assert!(!s.mention_open());
        // the same place again is a new question
        s.mention_typed("see @");
        answer(&mut s, &["docs/my queue.md"]);
        assert_eq!(s.mention_pick(0), Some((4..5, "@\"docs/my queue.md\" ".into())));
        s.mention_typed("see @docs ");
        assert!(s.outbox.is_empty() && !s.mention_open());
    }
    #[test]
    fn a_slash_at_the_start_offers_the_skills_that_are_on() {
        let mut s = State::default();
        for none in ["see /x", "/home/", "/x y", " /x"] {
            assert_eq!(skill_at_caret(none), None, "{none}");
        }
        s.mention_typed("/re");
        assert_eq!(s.outbox[0]["args"][1], "/a/v1/addons/names");
        let id = s.outbox.remove(0)["id"].clone();
        let skills = json!([{"id":"core"},{"id":"cure"},{"id":"review","description":"Looks it over"}]);
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"skills":skills}}}));
        assert_eq!(s.mention.files, ["review", "core", "cure"]);
        assert_eq!(s.mention.skills.as_ref().unwrap()["review"], "Looks it over");
        assert_eq!(s.mention_pick(0), Some((0..3, "/review ".into())));
        let mut s = project();
        s.mention_typed("/");
        assert_eq!(s.outbox[0]["args"][1], "/a/v1/addons/names?folder=f%201");
        s.mention_typed("@a");
        assert!(s.mention.skills.is_none());
    }
    #[test]
    fn a_closed_list_stays_closed_for_that_at() {
        let mut s = project();
        s.mention_typed("@a");
        s.close_mention();
        answer(&mut s, &["a.rs"]);
        s.mention_typed("@ab");
        assert!(s.outbox.is_empty() && !s.mention_open());
        s.mention_typed("@ab @c");
        assert_eq!(s.outbox.len(), 1);
        // without a project there is nothing to name
        let mut s = State::default();
        s.mention_typed("@a");
        assert!(s.outbox.is_empty());
    }
    #[test]
    fn up_walks_back_through_the_questions_and_down_returns_to_the_empty_box() {
        let mut s = State::default();
        assert_eq!(s.recall(true), None);
        s.chat.turns = vec![
            json!({"role":"user","content":"one"}),
            json!({"role":"assistant","content":"reply"}),
            json!({"role":"user","content":"","files":[{"name":"a"}]}),
            json!({"role":"user","content":"two"}),
        ];
        assert_eq!(s.recall(false), None);
        assert_eq!(s.recall(true).as_deref(), Some("two"));
        assert_eq!(s.recall(true).as_deref(), Some("one"));
        assert_eq!(s.recall(true), None, "nothing older: the box keeps it");
        assert_eq!(s.recall(false).as_deref(), Some("two"));
        assert_eq!(s.recall(false).as_deref(), Some(""));
        assert_eq!(s.recall(false), None);
    }
    #[test]
    fn a_long_paste_is_a_file_until_it_is_taken_back() {
        let mut s = project();
        assert_eq!(s.long_paste(), Some(4000));
        s.paste_long("first".into());
        s.paste_long("second".into());
        let names: Vec<_> = s.chat.files.iter().map(|f| text(&f["name"])).collect();
        assert_eq!(names, ["Pasted text.txt", "Pasted text 2.txt"]);
        assert_eq!((&s.chat.files[1]["text"], &s.chat.files[1]["size"]), (&json!("second"), &json!(6)));
        assert_eq!(s.unpaste().as_deref(), Some("second"));
        assert_eq!(s.unpaste().as_deref(), Some("first"));
        assert_eq!(s.unpaste(), None);
        // the limit of every attached text
        s.paste_long("x".repeat(256 * 1024 + 1));
        assert!(s.chat.files.is_empty() && s.error.contains("256 KB"), "{}", s.error);
        s.set_long_paste(0);
        assert_eq!(s.long_paste(), None);
        s.set_long_paste(7);
        assert_eq!(s.long_paste(), None, "only what the settings offer");
    }
}
