use serde_json::json;

use super::*;

fn command(n: &Named) -> String {
    n.config.runs()
}
fn environment(c: &Config) -> &Words {
    let Reach::Local { environment, .. } = &c.reach;
    environment
}

#[test]
fn every_common_way_to_write_a_server_is_read() {
    let texts = [
        r#"{"mcp": {"files": {"type": "local", "command": ["npx", "-y", "files", "/data"], "environment": {"A": "1"}}}}"#,
        r#"{"mcp": {"servers": {"files": {"type": "local", "command": ["npx", "-y", "files", "/data"],
            "environment": {"A": "1"}}}}}"#,
        r#"{"mcpServers": {"files": {"command": "npx", "args": ["-y", "files", "/data"], "env": {"A": 1}}}}"#,
        r#"{"servers": {"files": {"type": "stdio", "command": "npx", "args": ["-y", "files", "/data"], "env": {"A": "1"}}}}"#,
        r#"{"files": {"command": "npx", "args": ["-y", "files", "/data"], "env": {"A": "1"}}}"#,
        r#""files": {"command": "npx", "args": ["-y", "files", "/data"], "env": {"A": "1"}}"#,
        r#"{"command": "npx", "args": ["-y", "files", "/data"], "env": {"A": "1"}}"#,
        "{ // note\n \"mcpServers\": {\"files\": {\"command\": \"npx\", /* , } */ \"args\": [\"-y\", \"files\", \"/data\",],
            \"env\": {\"A\": \"1\"},},}, }",
    ];
    for t in texts {
        let found = pasted(t).unwrap_or_else(|e| panic!("{t}: {e}"));
        assert_eq!(
            (found.len(), found[0].name.as_str(), command(&found[0]).as_str()),
            (1, "files", "npx -y files /data")
        );
        assert_eq!(environment(&found[0].config)["A"], "1", "{t}");
    }
    let line = pasted("npx -y files /data").unwrap();
    assert_eq!((line[0].name.as_str(), command(&line[0]).as_str()), ("files", "npx -y files /data"));
}

#[test]
fn what_cannot_be_used_says_why() {
    for (text, why) in [
        ("", "Paste a server"),
        ("{", "not valid JSON"),
        ("{}", "no MCP server"),
        (r#"{"theme": "dark"}"#, "no MCP server"),
        ("https://mcp.example/mcp", "Online servers"),
        (r#"{"mcpServers": {"x": {"command": ""}}}"#, "x: its command is empty"),
        (r#"{"mcpServers": {"x": {"command": "a", "args": [{}]}}}"#, "x: its command is not a list"),
        (r#"{"mcpServers": {"x": {"command": "a", "protocol": "2020"}}}"#, "x: its protocol"),
        ("npx 'open", "not closed"),
    ] {
        let e = pasted(text).unwrap_err();
        assert!(e.contains(why), "{text}: {e}");
    }
    let mixed =
        json!({"mcp": {"a": {"command": ["a"]}, "b": {"type": "remote", "url": "https://b"}, "c": {"enabled": false}}});
    let (found, failed) = servers(&mixed);
    assert_eq!((found.len(), failed), (1, vec!["b: Online servers do not work yet".to_owned()]));
}

#[test]
fn time_limits_come_from_the_server_then_from_all() {
    let of = |v: Value| servers(&v).0.remove(0).config.timeout;
    let all = |n| Timeout { startup: Some(n), catalog: Some(n), execution: Some(n) };
    assert_eq!(of(json!({"mcp": {"a": {"command": ["a"], "timeout": 5}}})), all(5));
    let v = json!({"mcp": {"timeout": {"startup": 1, "execution": 2}, "servers": {"a": {"command": ["a"],
        "timeout": {"startup": 3}}}}});
    assert_eq!(of(v), Timeout { startup: Some(3), catalog: None, execution: Some(2) });
}

#[test]
fn names_come_from_the_package() {
    for (line, name) in [
        ("npx -y @modelcontextprotocol/server-filesystem@1.2.3 /home", "filesystem"),
        ("uvx mcp-server-git --repository .", "git"),
        ("npx @playwright/mcp@latest", "playwright"),
        ("npx -y rea-agents@6.10.1 mcp", "rea-agents"),
        ("/opt/tools/weather-mcp", "weather"),
        ("python3 /srv/notes.py", "notes"),
        ("npx", "npx"),
    ] {
        assert_eq!(pasted(line).unwrap()[0].name, name, "{line}");
    }
}

#[cfg(not(windows))]
#[test]
fn a_command_line_is_split_like_a_shell_does() {
    let w = |s: &str| words(s).unwrap();
    assert_eq!(w(r#"a "b c" 'd "e' f\ g "" h"i"j"#), ["a", "b c", "d \"e", "f g", "", "hij"]);
    assert_eq!(pasted(r#"a "b c""#).unwrap()[0].config.runs(), r#"a "b c""#);
}

#[test]
fn settings_are_filled_in_from_the_environment_and_files() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("key"), "s3cret\n").unwrap();
    let env = |k: &str| (k == "TOKEN").then(|| "abc".to_owned());
    for (text, filled) in [
        ("Bearer {env:TOKEN}", "Bearer abc"),
        ("${TOKEN}/${NONE:-x}/${NONE}/${env:TOKEN}", "abc/x//abc"),
        ("{file:~/key}{file:key}{file:gone}", "s3crets3cret"),
        ("$TOKEN {x}", "$TOKEN {x}"),
    ] {
        assert_eq!(fill(text, home.path(), &env), filled, "{text}");
    }
}

#[test]
fn a_saved_server_is_opencodes_config_and_comes_back_the_same() {
    let v = json!({"type": "local", "command": ["a", "b"], "environment": {"K": "v"}, "timeout": {"startup": 9}});
    let c: Config = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(serde_json::to_value(&c).unwrap(), v);
    assert_eq!(c.given(), ["K"]);
}
