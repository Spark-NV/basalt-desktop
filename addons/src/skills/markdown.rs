//! A Markdown file with a YAML header. Follows opencode's packages/core/src/config/markdown.ts, which reads headers with
//! gray-matter and repairs values that other agents accept and YAML does not, such as `description: Use it: now`.
use std::sync::LazyLock;

use regex::Regex;
use serde_yaml_ng::{Mapping, Value};

/// (the header, the text after it), or None when the header is no YAML even after the repair.
pub fn parse(text: &str) -> Option<(Value, String)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    split(text).or_else(|| split(&repaired(text)?))
}

fn split(text: &str) -> Option<(Value, String)> {
    let empty = || Value::Mapping(Mapping::new());
    let Some(rest) = text.strip_prefix("---").filter(|r| !r.starts_with('-')) else {
        return Some((empty(), text.to_owned()));
    };
    // what follows the dashes names the header's language
    let (language, rest) = rest.split_at(rest.find('\n').map_or(0, |i| i - usize::from(rest[..i].ends_with('\r'))));
    if !matches!(language.trim(), "" | "yaml" | "yml") {
        return None;
    }
    let (header, body) = rest.split_once("\n---").unwrap_or((rest, ""));
    let body = body.strip_prefix('\r').unwrap_or(body);
    let body = body.strip_prefix('\n').unwrap_or(body).to_owned();
    let blank = header.lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'));
    if blank {
        return Some((empty(), body));
    }
    Some((serde_yaml_ng::from_str(&format!("{header}\n")).ok()?, body))
}

static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A---\r?\n((?s:.*?))\r?\n---").unwrap());
static ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([a-zA-Z_][a-zA-Z0-9_.-]*)\s*:\s*(.*)$").unwrap());

/// The text with every top-level value that YAML refuses written as a block of plain words. None without a header.
fn repaired(text: &str) -> Option<String> {
    let header = HEADER.captures(text)?.get(1)?;
    let mut flow: Option<Flow> = None;
    let mut out: Vec<String> = Vec::new();
    for line in header.as_str().split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
        if let Some(open) = flow.take() {
            if let Scan::Open(state) = scan(line, open) {
                flow = Some(state);
            }
            out.push(line.into());
            continue;
        }
        let entry = ENTRY.captures(line).filter(|_| !line.trim_start().starts_with('#'));
        let Some(entry) = entry else {
            out.push(line.into());
            continue;
        };
        let value = entry[2].trim();
        let fine = if value.is_empty() || value.starts_with(['"', '\'']) {
            true
        } else if value.starts_with(['[', '{']) {
            match scan(value, Flow::default()) {
                Scan::Open(state) => {
                    flow = Some(state);
                    true
                }
                Scan::Trailing => false,
                Scan::Closed | Scan::Invalid => true,
            }
        } else {
            serde_yaml_ng::from_str::<Value>(line).is_ok()
        };
        if fine {
            out.push(line.into());
        } else {
            out.extend([format!("{}: |-", &entry[1]), format!("  {value}")]);
        }
    }
    Some(format!("{}{}{}", &text[..header.start()], out.join("\n"), &text[header.end()..]))
}

/// The brackets and the quote that are open in a `[…]` or `{…}` value.
#[derive(Default)]
struct Flow {
    stack: Vec<char>,
    quote: Option<char>,
}
enum Scan {
    /// It goes on in the next line.
    Open(Flow),
    Closed,
    /// Something follows the last bracket: it was no list but words that start with one.
    Trailing,
    Invalid,
}

fn scan(text: &str, mut f: Flow) -> Scan {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let before = i.checked_sub(1).map(|b| chars[b]);
        match (f.quote, c) {
            (Some('"'), '\\') => i += 1,
            (Some('\''), '\'') if chars.get(i + 1) == Some(&'\'') => i += 1,
            (Some(q), c) if c == q => f.quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') if before.is_none_or(|b| b.is_whitespace() || "[{,:".contains(b)) => f.quote = Some(c),
            (None, '#') if before.is_none_or(char::is_whitespace) => break,
            (None, '[') => f.stack.push(']'),
            (None, '{') => f.stack.push('}'),
            (None, ']' | '}') => {
                if f.stack.pop() != Some(c) {
                    return Scan::Invalid;
                }
                if f.stack.is_empty() {
                    let rest: String = chars[i + 1..].iter().collect();
                    let rest = rest.trim();
                    return if rest.is_empty() || rest.starts_with('#') { Scan::Closed } else { Scan::Trailing };
                }
            }
            _ => {}
        }
        i += 1;
    }
    Scan::Open(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn data(header: &str) -> serde_json::Value {
        let (v, body) = parse(&format!("---\n{header}\n---\nbody")).unwrap();
        assert_eq!(body, "body");
        serde_json::to_value(v).unwrap()
    }

    // opencode: test/config/markdown.test.ts
    #[test]
    fn values_other_agents_accept_are_repaired() {
        let v = data("description: Use when the user needs to crawl pages. Keywords: crawl, scrape");
        assert_eq!(v["description"], "Use when the user needs to crawl pages. Keywords: crawl, scrape");
        assert_eq!(data("description: >\n  folded\n  words")["description"], "folded words\n");
        let v = data("description: [Team] Does a thing\ntools: [read, edit]");
        assert_eq!(v, json!({"description": "[Team] Does a thing", "tools": ["read", "edit"]}));
        let v = data("name: git-review\nargument-hint: [file:line] target\ntools.read: Read files. Scope: src");
        assert_eq!(v["argument-hint"], "[file:line] target");
        assert_eq!(v["tools.read"], "Read files. Scope: src");
        let v = data("name: bisect\ndescription: `git bisect` helper\nsummary: @scope helper\nnote: *important* step\nhint: % done\nprompt: |- # see: docs\n  Review carefully.");
        assert_eq!(
            v,
            json!({"name": "bisect", "description": "`git bisect` helper", "summary": "@scope helper",
                "note": "*important* step", "hint": "% done", "prompt": "Review carefully."})
        );
        let v = data("description: [Team: Core] Does a thing\nsummary: {Team} Review changes\nowner: [User's] Follow up\nmodel: { providerID: example, model: chat }");
        assert_eq!(
            v,
            json!({"description": "[Team: Core] Does a thing", "summary": "{Team} Review changes",
                "owner": "[User's] Follow up", "model": {"providerID": "example", "model": "chat"}})
        );
    }
    #[test]
    fn lists_and_maps_stay_as_they_are_beside_a_repaired_value() {
        let broken = "description: Review changes. Keywords: review, audit\n";
        let v = data(&format!("{broken}model: {{ providerID: example, variant: high }}\nmetadata: {{ \"opencode/autoinvoke\": false }}\npermissions: [{{ action: edit, resource: \"*\" }}]"));
        assert_eq!(v["model"], json!({"providerID": "example", "variant": "high"}));
        assert_eq!(v["metadata"], json!({"opencode/autoinvoke": false}));
        assert_eq!(v["permissions"], json!([{"action": "edit", "resource": "*"}]));
        let v = data(&format!("{broken}nested: [[read], [edit]]\ntools: [read, edit] # comment: with colon\nquoted: [\"a]b\", 'c''}}d', don't]"));
        assert_eq!(v["nested"], json!([["read"], ["edit"]]));
        assert_eq!(v["tools"], json!(["read", "edit"]));
        assert_eq!(v["quoted"], json!(["a]b", "c'}d", "don't"]));
        let v = data(&format!("{broken}model: {{ providerID: example, # note: don't close }} here\n  model: chat,\n  variant: high\n}} # trailing: comment\npermissions: [{{ action: edit,\nresource: \"*\",\neffect: deny }}]\nnote: Remember: check tests"));
        assert_eq!(v["model"], json!({"providerID": "example", "model": "chat", "variant": "high"}));
        assert_eq!(v["permissions"], json!([{"action": "edit", "resource": "*", "effect": "deny"}]));
        assert_eq!(v["note"], "Remember: check tests");
    }
    #[test]
    fn windows_line_ends_and_files_without_a_header_are_read() {
        let (v, body) = parse("---\r\ndescription: Review. Keywords: a, b\r\nmodel: { a: b }\r\n---\r\nbody").unwrap();
        assert_eq!((v["description"].as_str(), body.as_str()), (Some("Review. Keywords: a, b"), "body"));
        for plain in ["# only text", "---- dashes", ""] {
            assert_eq!(parse(plain).unwrap().1, plain);
        }
        assert_eq!(parse("\u{feff}---\n# nothing\n---\nbody").unwrap().1, "body");
    }
    #[test]
    fn a_header_that_cannot_be_read_is_none() {
        for bad in ["model: { providerID: example", "description: [Tag} text", "description: [unclosed"] {
            assert_eq!(parse(&format!("---\n{bad}\n---\nbody")), None, "{bad}");
        }
        assert_eq!(parse("---toml\na = 1\n---\n"), None);
    }
}
