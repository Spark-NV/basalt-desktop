//! The prompts of a server, which the user starts as `/<server>:<prompt>`. Follows opencode's
//! packages/core/src/plugin/command.ts.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Prompt {
    pub name: String,
    pub description: Option<String>,
    pub arguments: Vec<Argument>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Argument {
    pub name: String,
    pub required: bool,
}

impl Prompt {
    pub fn read(v: &Value) -> Option<Self> {
        let word = |v: &Value| v.as_str().map(str::to_owned);
        let arguments = v["arguments"].as_array().into_iter().flatten();
        let arguments =
            arguments.filter_map(|a| Some(Argument { name: word(&a["name"])?, required: a["required"] == true }));
        Some(Prompt {
            name: word(&v["name"])?,
            description: word(&v["description"]).or(word(&v["title"])),
            arguments: arguments.collect(),
        })
    }

    /// What the user types after the slash.
    pub fn command(&self, server: &str) -> String {
        let plain = |s: &str| {
            let fits = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
            s.chars().map(|c| if fits(c) { c } else { '_' }).collect::<String>()
        };
        format!("{}:{}", plain(server), plain(&self.name))
    }

    /// The words it takes: `<needed> [other]`.
    pub fn usage(&self) -> String {
        let one = |a: &Argument| if a.required { format!("<{}>", a.name) } else { format!("[{}]", a.name) };
        self.arguments.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    /// The arguments in what the user typed after the command, in their order.
    pub fn fill(&self, command: &str, typed: &str) -> Result<Value, String> {
        let words = split(typed);
        let missing = self.arguments.iter().skip(words.len()).filter(|a| a.required);
        let missing: Vec<&str> = missing.map(|a| a.name.as_str()).collect();
        if !missing.is_empty() {
            return Err(format!("/{command} needs {}. Usage: /{command} {}", missing.join(", "), self.usage()));
        }
        let filled = self.arguments.iter().zip(words).map(|(a, w)| (a.name.clone(), Value::from(w)));
        Ok(Value::Object(filled.collect::<Map<_, _>>()))
    }
}

/// Words, with one in quotes kept whole. An apostrophe in a word is no quote.
fn split(typed: &str) -> Vec<String> {
    let (mut out, mut rest) = (vec![], typed.trim_start());
    while let Some(first) = rest.chars().next() {
        let quoted = rest[first.len_utf8()..].find(first).filter(|_| matches!(first, '"' | '\'')).map(|i| i + 2);
        let quoted = quoted.filter(|end| rest[*end..].chars().next().is_none_or(char::is_whitespace));
        let end = quoted.unwrap_or_else(|| rest.find(char::is_whitespace).unwrap_or(rest.len()));
        out.push(if quoted.is_some() { rest[1..end - 1].into() } else { rest[..end].into() });
        rest = rest[end..].trim_start();
    }
    out
}

/// The words of an answer to `prompts/get`, which are asked in the user's place.
pub fn text(answer: &Value) -> String {
    let word = |m: &Value| {
        let c = &m["content"];
        let text = if c["type"] == "resource" { &c["resource"]["text"] } else { &c["text"] };
        text.as_str().unwrap_or("").to_owned()
    };
    let all: Vec<String> = answer["messages"].as_array().into_iter().flatten().map(word).collect();
    all.join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_prompt_takes_its_arguments_in_order_and_says_what_is_missing() {
        let args = json!([{"name": "path", "required": true}, {"name": "focus"}]);
        let p = Prompt::read(&json!({"name": "code review", "arguments": args})).unwrap();
        let command = p.command("my.server");
        assert_eq!(command, "my_server:code_review");
        assert_eq!(
            p.fill(&command, " src/a.rs \"error handling\" more").unwrap(),
            json!({"path": "src/a.rs", "focus": "error handling"})
        );
        assert_eq!(p.fill(&command, "x").unwrap(), json!({"path": "x"}));
        let missing = p.fill(&command, " ").unwrap_err();
        assert_eq!(missing, "/my_server:code_review needs path. Usage: /my_server:code_review <path> [focus]");
        assert!(Prompt::read(&json!({"description": "nameless"})).is_none());
    }

    #[test]
    fn a_quote_counts_around_a_whole_word_only() {
        assert_eq!(split("it's 'two words' \"a\"b \" é x"), ["it's", "two words", "\"a\"b", "\"", "é", "x"]);
        assert_eq!(split("\"\" x"), ["", "x"]);
    }

    #[test]
    fn the_text_of_every_message_is_asked() {
        let m = |c: Value| json!({"role": "user", "content": c});
        let v = json!({"messages": [m(json!({"type": "text", "text": "Review this"})),
            m(json!({"type": "resource", "resource": {"uri": "f:///a", "text": "fn a() {}"}})),
            m(json!({"type": "image", "data": "AA"}))]});
        assert_eq!(text(&v), "Review this\nfn a() {}");
    }
}
