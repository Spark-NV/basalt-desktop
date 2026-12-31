//! What a model gets of a server: its tools under names of their own, its instructions, and what a call answered.
//! Follows opencode's `core/src/tool/mcp.ts`, `mcp/instructions.ts` and `tool/plugin/mcp-resource.ts`.
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const LIST_RESOURCES: &str = "list_mcp_resources";
pub const LIST_RESOURCES_DESCRIPTION: &str =
    "List documents, records, and other data exposed by MCP servers. Use this \
    when the user refers to something that is not a local file.";
pub const READ_RESOURCE: &str = "read_mcp_resource";
pub const READ_RESOURCE_DESCRIPTION: &str = "Read one MCP resource by server and URI. Not for local files.";
pub const SERVER_DESCRIPTION: &str = "MCP server name as configured. Omit to list every server.";
pub const URI_DESCRIPTION: &str = "Exact resource URI from discovery, an expanded uriTemplate, or the user.";

/// The pictures a model can be shown.
const PICTURES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// A tool of a server.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub description: String,
    /// The JSON schema of its arguments.
    pub input: Value,
    /// The server says that it changes nothing.
    #[serde(default)]
    pub read_only: bool,
}

impl Tool {
    /// A tool as the server lists it; None when it cannot be used. A field of the wrong type counts as not there.
    pub fn read(v: &Value) -> Option<Tool> {
        let text = |k: &str| v[k].as_str().map(str::to_owned);
        let mut input = v["inputSchema"].as_object()?.clone();
        if input.get("type").is_some_and(|t| t != "object") {
            return None;
        }
        input.insert("type".into(), json!("object"));
        // the engine reads a schema without properties as one that takes anything
        if !input.get("properties").is_some_and(Value::is_object) {
            input.insert("properties".into(), json!({}));
        }
        let names = |r: &Value| r.as_array().is_some_and(|a| a.iter().all(Value::is_string));
        if input.get("required").is_some_and(|r| !names(r)) {
            input.remove("required");
        }
        Some(Tool {
            name: text("name").filter(|n| !n.is_empty())?,
            title: text("title"),
            description: text("description").unwrap_or_default(),
            input: json!(input),
            read_only: v["annotations"]["readOnlyHint"] == true,
        })
    }

    /// As a model is told of it.
    pub fn told(&self, server: &str) -> Value {
        json!({"type": "function", "function": {
            "name": name(server, &self.name), "description": self.description, "parameters": self.input}})
    }
}

/// The name a model calls a server's tool by.
pub fn name(server: &str, tool: &str) -> String {
    let plain = |s: &str| {
        let fits = |c: char| if c.is_ascii_alphanumeric() || "_-".contains(c) { c } else { '_' };
        s.chars().map(fits).collect::<String>()
    };
    format!("{}_{}", plain(server), plain(tool))
}

/// What the servers of a chat say about themselves, for the prompt.
pub fn instructions<'a>(servers: impl Iterator<Item = (&'a str, &'a str)>) -> Option<String> {
    let mut all: Vec<_> = servers.collect();
    all.sort();
    let one = |(server, text): &(&str, &str)| {
        let lines: String = text.split('\n').map(|l| format!("    {l}\n")).collect();
        format!("  <server name=\"{server}\">\n{lines}  </server>\n")
    };
    let entries: String = all.iter().map(one).collect();
    (!all.is_empty()).then(|| format!("<mcp_instructions>\n{entries}</mcp_instructions>"))
}

/// A piece of what a call answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    /// A picture a model can be shown, in base64.
    Picture {
        mime: String,
        data: String,
    },
    /// Something else, to be kept as a file.
    File {
        label: String,
        mime: String,
        bytes: Vec<u8>,
    },
}

/// What a call answered, or what went wrong as the server tells it.
pub fn answer(v: &Value) -> Result<Vec<Part>, String> {
    let content: Vec<&Value> = v["content"].as_array().into_iter().flatten().collect();
    let structured = v.get("structuredContent").filter(|s| !s.is_null());
    let mut parts: Vec<Part> = content.iter().filter_map(|c| part(c)).collect();
    if v["isError"] == true {
        let texts = parts.iter().filter_map(|p| if let Part::Text(t) = p { Some(t.as_str()) } else { None });
        let said = texts.collect::<Vec<_>>().join("\n").trim().to_owned();
        return Err(match structured {
            _ if !said.is_empty() => said,
            Some(s) => s.to_string(),
            None => "MCP tool returned an error".into(),
        });
    }
    if let (true, Some(s)) = (parts.is_empty(), structured) {
        parts.push(Part::Text(s.to_string()));
    }
    Ok(parts)
}

fn part(c: &Value) -> Option<Part> {
    let text = |v: &Value| v.as_str().map(str::to_owned);
    match c["type"].as_str()? {
        "text" => text(&c["text"]).map(Part::Text),
        "image" | "audio" => Some(media(c["data"].as_str()?, c["mimeType"].as_str()?, "content")),
        "resource_link" => text(&c["uri"]).map(Part::Text),
        "resource" => {
            let r = &c["resource"];
            let blob = r["blob"].as_str().zip(r["mimeType"].as_str());
            let shown = blob.map(|(data, mime)| media(data, mime, r["uri"].as_str().unwrap_or("content")));
            text(&r["text"]).map(Part::Text).or(shown).or_else(|| text(&r["uri"]).map(Part::Text))
        }
        _ => None,
    }
}

fn media(data: &str, mime: &str, label: &str) -> Part {
    let kind = mime.split(';').next().unwrap_or("").trim().to_lowercase();
    if PICTURES.contains(&kind.as_str()) {
        return Part::Picture { mime: kind, data: data.to_owned() };
    }
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else {
        return Part::Text(format!("[Resource {label} ({mime}) came damaged]"));
    };
    let textual =
        kind.starts_with("text/") || ["json", "xml", "yaml", "javascript", "toml"].iter().any(|t| kind.ends_with(t));
    match String::from_utf8(bytes) {
        Ok(text) if textual => Part::Text(format!("[Resource {label} ({mime})]\n{text}")),
        Ok(text) => Part::File { label: label.into(), mime: mime.into(), bytes: text.into_bytes() },
        Err(e) => Part::File { label: label.into(), mime: mime.into(), bytes: e.into_bytes() },
    }
}

/// What a resource holds.
pub fn contents(v: &Value) -> Vec<Part> {
    let mut out = vec![];
    for c in v["contents"].as_array().into_iter().flatten() {
        let uri = c["uri"].as_str().unwrap_or("");
        if let Some(text) = c["text"].as_str() {
            out.push(Part::Text(format!("[Resource {uri}]\n{text}")));
        } else if let Some(data) = c["blob"].as_str() {
            let part = media(data, c["mimeType"].as_str().unwrap_or("application/octet-stream"), uri);
            if let Part::Picture { mime, .. } = &part {
                out.push(Part::Text(format!("[Resource {uri} ({mime})]")));
            }
            out.push(part);
        }
    }
    out
}

/// The resources of a server as a model is told of them. Those that are screens for a program are left out.
pub fn listed(server: &str, resources: &[Value], templates: &[Value]) -> Vec<Value> {
    let one = |r: &Value, key: &str| {
        let uri = r[key].as_str().filter(|u| !u.starts_with("ui://"))?;
        let mut out = json!({"server": server, key: uri});
        for k in ["name", "title", "description", "mimeType"] {
            if r[k].is_string() {
                out[k] = r[k].clone();
            }
        }
        Some(out)
    };
    let resources = resources.iter().filter_map(|r| one(r, "uri"));
    resources.chain(templates.iter().filter_map(|t| one(t, "uriTemplate"))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_that_cannot_be_used_is_left_out_and_a_wrong_field_dropped() {
        let list = [
            Value::Null,
            json!("not-a-tool"),
            json!({"inputSchema": {"type": "object"}}),
            json!({"name": "no-schema"}),
            json!({"name": "string-schema", "inputSchema": {"type": "string"}}),
            json!({"name": "bad", "title": 1, "description": 2, "annotations": "x",
                "inputSchema": {"required": "text", "properties": 3}}),
            json!({"name": "full", "title": "Full", "description": "d", "annotations": {"readOnlyHint": true},
                "inputSchema": {"type": "object", "properties": {"a": {}}, "required": ["a"], "additionalProperties": false}}),
        ];
        let empty = json!({"type": "object", "properties": {}});
        let bad = Tool { name: "bad".into(), title: None, description: String::new(), input: empty, read_only: false };
        let full = Tool {
            name: "full".into(),
            title: Some("Full".into()),
            description: "d".into(),
            input: list[6]["inputSchema"].clone(),
            read_only: true,
        };
        assert_eq!(list.iter().filter_map(Tool::read).collect::<Vec<_>>(), [bad, full.clone()]);
        assert_eq!(full.told("my.server")["function"]["name"], "my_server_full");
        assert_eq!(name("a b", "x/y-z_1"), "a_b_x_y-z_1");
    }

    #[test]
    fn answers_read_as_the_server_gave_them() {
        let text = |t: &str| Part::Text(t.into());
        let blob = |uri: &str, mime: &str, data: &str| json!({"content": [{"type": "resource", "resource": {"uri": uri, "mimeType": mime, "blob": data}}]});
        for (v, expected) in [
            (
                json!({"isError": true, "content": [{"type": "text", "text": "down"}], "structuredContent": {"c": 1}}),
                Err("down".to_owned()),
            ),
            (json!({"isError": true, "content": [], "structuredContent": {"c": 1}}), Err(r#"{"c":1}"#.into())),
            (json!({"isError": true, "content": []}), Err("MCP tool returned an error".into())),
            (
                json!({"content": [{"type": "text", "text": "chart"},
                {"type": "image", "data": "aGVsbG8=", "mimeType": "image/PNG; x=1"}]}),
                Ok(vec![text("chart"), Part::Picture { mime: "image/png".into(), data: "aGVsbG8=".into() }]),
            ),
            (json!({"content": [], "structuredContent": {"ok": true}}), Ok(vec![text(r#"{"ok":true}"#)])),
            (
                json!({"content": [{"type": "text", "text": "a"}], "structuredContent": {"ok": true}}),
                Ok(vec![text("a")]),
            ),
            (
                json!({"content": [{"type": "resource_link", "uri": "docs://a"},
                {"type": "resource", "resource": {"uri": "docs://b", "text": "words"}}, {"type": "new"}, 3]}),
                Ok(vec![text("docs://a"), text("words")]),
            ),
            (
                blob("file:///README.md", "text/markdown", "IyBOb3Rlcw=="),
                Ok(vec![text("[Resource file:///README.md (text/markdown)]\n# Notes")]),
            ),
            (
                blob("file:///d.parquet", "application/vnd.apache.parquet", "UEFSMQ=="),
                Ok(vec![Part::File {
                    label: "file:///d.parquet".into(),
                    mime: "application/vnd.apache.parquet".into(),
                    bytes: b"PAR1".to_vec(),
                }]),
            ),
            (json!({}), Ok(vec![])),
        ] {
            assert_eq!(answer(&v), expected, "{v}");
        }
    }

    #[test]
    fn instructions_name_their_server() {
        assert_eq!(instructions([].into_iter()), None);
        let said = instructions([("web", "one\ntwo"), ("files", "x")].into_iter()).unwrap();
        assert_eq!(
            said,
            "<mcp_instructions>\n  <server name=\"files\">\n    x\n  </server>\n  <server name=\"web\">\n    one\n    two\n  \
             </server>\n</mcp_instructions>"
        );
    }

    #[test]
    fn resources_are_listed_and_read() {
        let (r, t) = (json!({"uri": "docs://a", "name": "A", "size": 3}), json!({"uriTemplate": "docs://{id}"}));
        let screen = json!({"uri": "ui://x"});
        let list = listed("s", &[r, screen], &[t]);
        assert_eq!(
            list,
            [
                json!({"server": "s", "uri": "docs://a", "name": "A"}),
                json!({"server": "s", "uriTemplate": "docs://{id}"})
            ]
        );
        let picture = json!({"uri": "p", "mimeType": "image/png", "blob": "AA=="});
        let v = json!({"contents": [{"uri": "docs://a", "text": "hi"}, picture]});
        let picture = Part::Picture { mime: "image/png".into(), data: "AA==".into() };
        let texts = ["[Resource docs://a]\nhi", "[Resource p (image/png)]"].map(|t| Part::Text(t.into()));
        assert_eq!(contents(&v), [texts[0].clone(), texts[1].clone(), picture]);
    }
}
