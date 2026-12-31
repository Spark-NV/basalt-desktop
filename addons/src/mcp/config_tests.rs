use serde_json::json;

use super::*;

fn command(n: &Named) -> String {
    n.config.runs()
}
fn environment(c: &Config) -> &Words {
    let Reach::Local { environment, .. } = &c.reach else { panic!("{c:?}") };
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
        ("https://", "not a web address"),
        (r#"{"mcpServers": {"x": {"url": "ftp://a"}}}"#, "x: ftp://a is not a web address"),
        (r#"{"mcpServers": {"x": {"url": "https://a", "oauth": {"callback_port": "no"}}}}"#, "x: its oauth"),
        (r#"{"mcpServers": {"x": {"command": ""}}}"#, "x: its command is empty"),
        (r#"{"mcpServers": {"x": {"command": "a", "args": [{}]}}}"#, "x: its command is not a list"),
        (r#"{"mcpServers": {"x": {"command": "a", "protocol": "2020"}}}"#, "x: its protocol"),
        ("npx 'open", "not closed"),
    ] {
        let e = pasted(text).unwrap_err();
        assert!(e.contains(why), "{text}: {e}");
    }
    let mixed = json!({"mcp": {"a": {"command": ["a"]}, "b": {"type": "remote", "url": "b"}, "c": {"enabled": false}}});
    let (found, failed) = servers(&mixed);
    assert_eq!((found.len(), failed), (1, vec!["b: b is not a web address".to_owned()]));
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

#[test]
fn every_common_way_to_write_a_server_on_the_web_is_read() {
    let url = "https://mcp.example.com/mcp";
    for text in [
        r#"{"mcp": {"example": {"type": "remote", "url": "URL", "headers": {"K": "v"}}}}"#,
        r#"{"mcpServers": {"example": {"type": "http", "url": "URL", "headers": {"K": "v"}}}}"#,
        r#"{"mcpServers": {"example": {"serverUrl": "URL", "headers": {"K": "v"}, "oauth": true}}}"#,
        r#"{"example": {"httpUrl": "URL", "headers": {"K": "v"}}}"#,
        r#"{"type": "streamable-http", "url": "URL", "headers": {"K": "v"}}"#,
    ] {
        let found = pasted(&text.replace("URL", url)).unwrap_or_else(|e| panic!("{text}: {e}"));
        let headers = Words::from([("K".into(), "v".into())]);
        let reach = Reach::Remote { url: url.into(), headers, oauth: SignIn::default() };
        assert_eq!((found[0].name.as_str(), &found[0].config.reach), ("example", &reach), "{text}");
        assert_eq!((command(&found[0]).as_str(), found[0].config.given()), (url, vec!["K"]));
    }
    for (url, name) in [
        ("https://mcp.linear.app/mcp", "linear"),
        ("https://mcp.shop.co.uk/", "shop"),
        ("https://example.com/mcp", "example"),
        ("http://localhost:3000/mcp", "localhost"),
        ("http://127.0.0.1:3000/mcp", "server"),
    ] {
        assert_eq!(pasted(url).unwrap()[0].name, name, "{url}");
    }
    let here = |u: &str| !pasted(u).unwrap()[0].config.is_elsewhere();
    assert!(here("http://127.0.0.1:3/") && here("http://[::1]:3/") && here("http://localhost/"));
    assert!(!here("https://example.com") && !here("http://localhost.example.com") && !here("http://10.0.0.1/"));
}

#[test]
fn both_ways_to_write_a_sign_in_are_read() {
    let of = |o: Value| match servers(&json!({"mcp": {"a": {"url": "https://a", "oauth": o}}})).0.remove(0).config {
        Config { reach: Reach::Remote { oauth, .. }, .. } => oauth,
        c => panic!("{c:?}"),
    };
    assert_eq!(of(json!(false)), SignIn::Never(false));
    let new =
        json!({"client_id": "i", "client_secret": "s", "scope": "x", "callback_port": 7, "redirect_uri": "http://r"});
    let old = json!({"clientId": "i", "clientSecret": "s", "scope": "x", "callbackPort": 7, "redirectUri": "http://r"});
    assert_eq!(of(new.clone()), of(old));
    assert_eq!(serde_json::to_value(of(new.clone())).unwrap(), new);
    let v = json!({"type": "remote", "url": "https://a", "oauth": false});
    let c: Config = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(serde_json::to_value(&c).unwrap()["oauth"], v["oauth"]);
    let SignIn::With(o) = of(json!({"client_id": "", "scope": "$x"})) else { panic!() };
    assert_eq!((o.filled(&String::clone).app(), o.scope.as_deref()), (None, Some("$x")));
}
