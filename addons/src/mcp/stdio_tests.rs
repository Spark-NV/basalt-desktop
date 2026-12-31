use super::*;

const MIB: usize = 1 << 20;

/// The messages of `bytes` when they come in pieces of `size`.
fn read_in(bytes: &[u8], size: usize) -> Result<Vec<Value>, String> {
    let (mut frames, mut out) = (Frames::default(), vec![]);
    for piece in bytes.chunks(size) {
        frames.take(piece, |m| out.push(m))?;
    }
    Ok(out)
}
fn frame(size: usize) -> Vec<u8> {
    let (head, tail) = (r#"{"jsonrpc":"2.0","id":1,"result":""#, "\"}");
    format!("{head}{}{tail}\n", "x".repeat(size - head.len() - tail.len())).into_bytes()
}

#[test]
fn lines_become_messages_however_they_arrive() {
    let text = "{\"jsonrpc\":\"2.0\",\"method\":\"first\",\"params\":{\"text\":\"héllo 🙂\"}}\r\n\n  \r\nnot json\n\
        {\"jsonrpc\":\"2.0\",\"method\":\"second\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"third\"}\r\n{\"level\":1}\n";
    for size in [text.len(), 1, 3] {
        let m = read_in(text.as_bytes(), size).unwrap();
        let names: Vec<_> = m.iter().map(|m| m["method"].as_str().unwrap()).collect();
        assert_eq!((names, &m[0]["params"]["text"]), (vec!["first", "second", "third"], &json!("héllo 🙂")));
    }
}

#[test]
fn a_message_may_have_16_mib_and_no_more() {
    assert_eq!(read_in(&frame(16 * MIB), 64 << 10).unwrap().len(), 1);
    assert!(read_in(&frame(16 * MIB + 1), 64 << 10).unwrap_err().contains("16 MiB"));
}

#[test]
fn a_broken_reply_still_answers_its_request() {
    let large = format!("{{\"jsonrpc\":\"2.0\",\"result\":\"{}\",\"id\":7}}x", "\\\"".repeat(1 << 20));
    for (line, id) in [
        (large.as_str(), json!(7)),
        (r#"{"jsonrpc":"2.0","id":"a","result":{"id":3,"x":NaN}}"#, json!("a")),
        (r#"{"jsonrpc":"2.0","id":4,"result":{"text":"cut"#, json!(4)),
    ] {
        let m = messages(line);
        assert_eq!((&m[0]["id"], &m[0]["error"]["code"]), (&id, &json!(-32700)), "{}", &line[..40]);
    }
    let after_log = messages(r#"starting {x} {"jsonrpc":"2.0","id":5,"result":{}}"#);
    assert_eq!(after_log, [json!({"jsonrpc": "2.0", "id": 5, "result": {}})]);
    for other in [
        r#"{"jsonrpc":"2.0","id":4,"method":"x","params":NaN}"#,
        r#"{"jsonrpc":"2.0","result":{},"id":12"#,
        r#"{"id":4,"result":NaN}"#,
        r#"log {"jsonrpc":"2.0","method":"x"}"#,
        "{",
    ] {
        assert!(messages(other).is_empty(), "{other}");
    }
}

#[cfg(unix)]
mod programs {
    use super::*;

    fn start(script: &str, dir: &Path) -> (Program, mpsc::UnboundedReceiver<Event>) {
        let command = ["sh", "-c", script].map(String::from);
        Program::start(Launch { command: &command, dir, environment: vec![("GIVEN", "yes")], prepare: None }).unwrap()
    }

    #[tokio::test]
    async fn it_runs_in_its_folder_with_its_settings_and_answers() {
        let dir = tempfile::tempdir().unwrap();
        let script =
            r#"read line; printf '{"jsonrpc":"2.0","method":"%s %s","got":%s}\n' "$GIVEN" "$(pwd -P)" "$line""#;
        let (p, mut events) = start(script, dir.path());
        assert!(p.send(&json!({"a": 1})));
        let Some(Event::Message(m)) = events.recv().await else { panic!() };
        let dir = std::fs::canonicalize(dir.path()).unwrap();
        assert_eq!((&m["method"], &m["got"]), (&json!(format!("yes {}", dir.display())), &json!({"a": 1})));
        assert_eq!(events.recv().await, Some(Event::Closed("The server's program exited with code 0".into())));
    }

    #[tokio::test]
    async fn an_exit_says_what_went_wrong() {
        let dir = std::env::temp_dir();
        let (_p, mut events) = start("echo 'no key given' >&2; exit 3", &dir);
        let why = "The server's program exited with code 3: no key given";
        assert_eq!(events.recv().await, Some(Event::Closed(why.into())));
        for (command, dir, why) in [
            (vec!["no-such-program-here".to_owned()], dir.as_path(), "not installed"),
            (vec![], dir.as_path(), "empty"),
            (vec!["sh".to_owned()], Path::new("/no/such/folder"), "not a folder"),
        ] {
            let e =
                Program::start(Launch { command: &command, dir, environment: vec![], prepare: None }).err().unwrap();
            assert!(e.contains(why), "{e}");
        }
    }

    #[tokio::test]
    async fn closing_ends_everything_it_started() {
        let tmp = tempfile::tempdir().unwrap();
        // it does not leave by itself, and neither does its child
        let script =
            "sh -c 'echo $$ > child; exec sleep 300' & echo '{\"jsonrpc\":\"2.0\",\"method\":\"up\"}'; sleep 300";
        let (p, mut events) = start(script, tmp.path());
        assert!(matches!(events.recv().await, Some(Event::Message(_))));
        let file = tmp.path().join("child");
        while std::fs::read_to_string(&file).unwrap_or_default().trim().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let child: i32 = std::fs::read_to_string(&file).unwrap().trim().parse().unwrap();
        // SAFETY: kill(2) with 0 only looks.
        let runs = || unsafe { libc::kill(child, 0) == 0 };
        assert!(runs());
        p.close().await;
        for _ in 0..100 {
            if !runs() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the child still runs");
    }
}
