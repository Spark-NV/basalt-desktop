use super::*;
use std::time::Instant;

/// What would hang without the code under test takes a thousand seconds; anything far below is not hanging, on a busy
/// computer too.
const NEVER: Duration = Duration::from_secs(100);

struct Ran {
    p: Process,
    _dir: tempfile::TempDir,
}

fn mark() -> String {
    basalt_common::util::random_token()[..24].to_string()
}

async fn start(command: &str) -> Ran {
    run(command, false).await
}

async fn run(command: &str, offline: bool) -> Ran {
    let dir = tempfile::tempdir().unwrap();
    let output = Output::new(16 << 10, Box::new(|| None));
    let p = Process::start(dir.path(), command, &mark(), output, offline, &[]).await.unwrap();
    Ran { p, _dir: dir }
}

impl Ran {
    fn text(&self) -> String {
        self.p.output.lock().unwrap().text(16 << 10, None)
    }

    /// Wait until the output holds `s`.
    async fn says(&self, s: &str) -> String {
        for _ in 0..3000 {
            let t = self.text();
            if t.contains(s) {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("it never said {s:?}: {:?}", self.text());
    }

    async fn over(&self) -> Option<i32> {
        match tokio::time::timeout(NEVER, self.p.wait(true)).await {
            Ok(Life::Over(exit)) => exit,
            other => panic!("not over: {other:?}"),
        }
    }
}

#[tokio::test]
async fn it_runs_in_the_folder_and_both_streams_come_out() {
    let list = if cfg!(windows) {
        "echo hi>here.txt & dir /b & echo oops 1>&2"
    } else {
        "echo hi>here.txt; ls; echo oops >&2"
    };
    let r = start(list).await;
    assert_eq!(r.over().await, Some(0));
    let t = r.text();
    assert!(t.contains("here.txt") && t.find("here.txt") < t.find("oops"), "{t}");
    let r = start("exit 7").await;
    assert_eq!(r.over().await, Some(7));
}

#[tokio::test]
async fn nobody_is_asked_for_anything() {
    let r =
        start(if cfg!(windows) { "set /p x=name? & echo done" } else { "read x; echo \"got $? $GIT_EDITOR $PAGER\"" })
            .await;
    r.over().await;
    assert!(r.text().contains(if cfg!(windows) { "done" } else { "got 1 true cat" }), "{}", r.text());
    #[cfg(unix)]
    {
        let r = start("(: </dev/tty) 2>/dev/null && echo terminal || echo none").await;
        r.over().await;
        assert_eq!(r.text(), "none\n");
    }
}

#[tokio::test]
async fn stop_ends_a_long_command_at_once_and_keeps_its_output() {
    let r = start(if cfg!(windows) { "echo before& ping -n 1000 127.0.0.1" } else { "echo before; sleep 1000" }).await;
    r.says("before").await;
    assert_eq!(r.p.life(), Life::Runs);
    let t = Instant::now();
    r.p.stop().await;
    assert!(matches!(r.p.life(), Life::Over(_)), "{:?}", r.p.life());
    assert!(t.elapsed() < NEVER, "took {:?}", t.elapsed());
    assert!(r.text().starts_with("before"));
    // a second stop finds nothing to do
    r.p.stop().await;
}

#[tokio::test]
async fn quotes_in_a_command_reach_the_shell_as_written() {
    let cases = if cfg!(windows) {
        [
            (r#"mkdir "a folder" && echo x>"a folder\here.txt" && dir /b "a folder""#, "here.txt"),
            (r#"powershell -NoProfile -Command "$x = 2 + 3; Write-Output $x""#, "5"),
            (r#""%ComSpec%" /C echo "a b""#, r#""a b""#),
        ]
    } else {
        [
            (r#"mkdir "a folder" && touch "a folder/here.txt" && ls "a folder""#, "here.txt"),
            (r#"sh -c "echo \$((2 + 3))""#, "5"),
            (r#"echo '"a b"'"#, r#""a b""#),
        ]
    };
    for (command, said) in cases {
        let r = start(command).await;
        assert_eq!((r.over().await, r.text().trim()), (Some(0), said), "{command}");
    }
}

#[tokio::test]
async fn a_command_of_two_lines_runs_whole_or_not_at_all() {
    let two = "echo one\necho two";
    let r = start(two).await;
    r.over().await;
    assert_eq!(r.text().contains("two"), refused(two).is_none(), "{}", r.text());
    assert!(refused("echo one && echo two").is_none());
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn the_login_shell_gives_its_path_past_chatter_and_a_stuck_one_is_given_up() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    // a stand-in shell: its "startup file" comes first, then it runs the command after -c
    let shell = |name: &str, startup: &str| {
        let file = d.path().join(name);
        std::fs::write(&file, format!("#!/bin/sh\n{startup}\neval \"$3\"\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        file.display().to_string()
    };
    let limit = Duration::from_secs(5);
    let chatty = shell("chatty", "printf 'Welcome back'; export PATH=/opt/tools/bin:/usr/bin");
    assert_eq!(login_path::read(&chatty, limit).await.unwrap(), "/opt/tools/bin:/usr/bin");
    let silent = shell("silent", "exit 0");
    assert!(login_path::read(&silent, limit).await.is_err());
    let stuck = shell("stuck", "sleep 1000");
    let t = Instant::now();
    assert!(login_path::read(&stuck, Duration::from_millis(300)).await.is_err());
    assert!(t.elapsed() < NEVER);
    assert!(login_path::read("/no/such/shell", limit).await.is_err());
}

#[test]
fn a_cmd_line_that_starts_a_program_of_its_own_is_known() {
    for s in ["start /b node server.js", "cd web && start notepad", "@start x", "powershell -c \"Start-Process node\""]
    {
        assert!(starts(s), "{s}");
    }
    for s in ["npm start", "npm run start", "cargo build", "node start.js", "echo start"] {
        assert!(!starts(s), "{s}");
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    fn runs(pid: u32) -> bool {
        basalt_common::tree::started(pid).is_some()
    }

    fn pings(root: u32) -> Vec<u32> {
        let all = basalt_common::tree::snapshot();
        let mine = basalt_common::tree::tree(&all, root);
        all.iter()
            .filter(|p| p.name.eq_ignore_ascii_case("ping.exe") && mine.iter().any(|m| m.0 == p.pid))
            .map(|p| p.pid)
            .collect()
    }

    #[tokio::test]
    async fn stop_ends_the_children_too() {
        let r = start("cmd /c \"ping -n 1000 127.0.0.1\"").await;
        r.says("127.0.0.1").await;
        let children = pings(r.p.pid);
        assert!(!children.is_empty());
        r.p.stop().await;
        assert!(!children.into_iter().any(runs));
    }

    #[tokio::test]
    async fn a_finished_command_is_over_though_its_console_had_a_host() {
        let t = Instant::now();
        let r = start("echo done").await;
        assert_eq!(r.over().await, Some(0));
        assert!(t.elapsed() < NEVER, "took {:?}", t.elapsed());
    }

    #[tokio::test]
    async fn what_start_leaves_running_counts_and_is_ended() {
        let r = start("start /b ping -n 1000 127.0.0.1 >nul & echo left").await;
        assert_eq!(tokio::time::timeout(NEVER, r.p.wait(false)).await.unwrap(), Life::Leaves(Some(0)));
        r.p.stop().await;
        assert!(matches!(r.p.life(), Life::Over(_)));
    }

    #[tokio::test]
    async fn a_line_in_the_code_page_of_the_console_is_readable() {
        let r = start("echo gr\u{fc}n> caf\u{e9}.txt & dir /b").await;
        r.over().await;
        assert!(r.text().contains("caf\u{e9}.txt"), "{:?}", r.text());
    }
}

#[cfg(unix)]
mod unix {
    use super::*;

    fn gone(pid: i32) -> bool {
        // SAFETY: signal 0 only asks whether the process is there.
        unsafe { libc::kill(pid, 0) != 0 }
    }

    /// Whether the processes are gone within a moment (whoever inherits them takes a beat to collect them).
    async fn end(pids: &[i32]) -> bool {
        let until = Instant::now() + NEVER;
        while !pids.iter().all(|p| gone(*p)) && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        pids.iter().all(|p| gone(*p))
    }

    /// The numbers printed after "pid ".
    fn pids(text: &str) -> Vec<i32> {
        text.lines().filter_map(|l| l.strip_prefix("pid ")?.trim().parse().ok()).collect()
    }

    /// `sleep` in a session of its own, as a daemon or a test browser has it. The file `apart` is there once it left.
    const APART: &str = "perl -MPOSIX -e 'POSIX::setsid(); $|=1; print \"pid $$\\n\"; open F, q(>), q(apart); close F; exec @ARGV' sleep 1000";
    const LEFT: &str = "while [ ! -e apart ]; do sleep 0.02; done";

    #[tokio::test]
    async fn stop_ends_background_children_and_those_in_a_session_of_their_own() {
        let r = start(&format!("echo \"pid $$\"; sleep 1000 & echo \"pid $!\"; {APART} & {LEFT}; echo up; sleep 1000"))
            .await;
        let all = pids(&r.says("up").await);
        assert_eq!(all.len(), 3, "{}", r.text());
        r.p.stop().await;
        assert!(end(&all).await, "of {all:?} {:?} survived", all.iter().filter(|p| !gone(**p)).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn a_command_that_ignores_the_polite_signal_is_killed_after_the_grace() {
        let r = start("trap '' TERM; echo \"pid $$\"; while true; do sleep 1; done").await;
        let all = pids(&r.says("pid").await);
        let t = Instant::now();
        r.p.stop().await;
        assert!(t.elapsed() >= GRACE && t.elapsed() < NEVER, "took {:?}", t.elapsed());
        assert!(end(&all).await);
    }

    #[tokio::test]
    async fn a_command_that_cleans_up_at_the_polite_signal_gets_to() {
        let r = start("trap 'echo cleaned; exit 3' TERM; echo up; while true; do sleep 0.1; done").await;
        r.says("up").await;
        r.p.stop().await;
        // the shell may say on its own that its child was ended
        assert!(r.text().starts_with("up\n") && r.text().ends_with("cleaned\n"), "{:?}", r.text());
    }

    #[tokio::test]
    async fn what_the_shell_leaves_running_counts_until_it_ends() {
        // with its output elsewhere, and with the output of the command
        for out in [">/dev/null 2>&1", ""] {
            let r = start(&format!("sleep 1000 {out} & echo \"pid $!\"")).await;
            let life = tokio::time::timeout(NEVER, r.p.wait(false)).await.unwrap();
            assert_eq!(life, Life::Leaves(Some(0)), "{out}");
            let all = pids(&r.text());
            r.p.stop().await;
            assert_eq!(r.p.life(), Life::Over(Some(0)));
            assert!(end(&all).await);
        }
        let r = start("(sleep 1; echo later) & echo now; exit 4").await;
        assert_eq!(r.p.wait(false).await, Life::Leaves(Some(4)));
        assert_eq!(r.over().await, Some(4));
        assert_eq!(r.text(), "now\nlater\n");
    }

    #[tokio::test]
    async fn children_that_end_right_after_the_shell_are_not_left_running() {
        for _ in 0..20 {
            let t = Instant::now();
            let r = start("for i in 1 2 3 4 5 6 7 8; do sleep 0.05 & done; echo done").await;
            // they had their moment, on a computer too busy to end them in it
            if r.p.wait(false).await != Life::Over(Some(0)) {
                assert!(t.elapsed() > PATIENCE, "left running after {:?}", t.elapsed());
            }
        }
    }

    #[tokio::test]
    async fn a_daemon_that_keeps_the_output_open_does_not_hold_the_command() {
        let t = Instant::now();
        let r = start(&format!("{APART} & {LEFT}; echo done")).await;
        assert_eq!(r.over().await, Some(0));
        assert!(t.elapsed() < NEVER, "took {:?}", t.elapsed());
        let daemon = pids(&r.text());
        assert_eq!(daemon.len(), 1, "{}", r.text());
        assert!(!gone(daemon[0]), "it left on purpose");
        // SAFETY: a process this test started.
        unsafe { libc::kill(daemon[0], libc::SIGKILL) };
    }

    #[tokio::test]
    async fn leftovers_of_a_crash_are_ended_by_what_was_recorded_and_nothing_else() {
        // stand-ins for commands whose Agent was killed: nothing here holds them
        let orphan = |mark: &str| -> i32 {
            let out = std::process::Command::new("sh")
                .args(["-c", "sh -c 'sleep 1000 & wait' >/dev/null 2>&1 & echo $!"])
                .env(MARK, mark)
                .process_group_of_its_own()
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().parse().unwrap()
        };
        let (ours, other) = (mark(), mark());
        let (left, foreign) = (orphan(&ours), orphan(&other));
        let start = |p: i32| basalt_common::tree::started(p as u32).unwrap();
        let blocking = |pid: i32, start: u64, mark: String| async move {
            tokio::task::spawn_blocking(move || end_left(pid as u32, start, &mark)).await.unwrap()
        };
        // the pid belongs to another process now: neither the start nor the mark fits
        assert!(!blocking(foreign, start(foreign) + 60, mark()).await);
        assert!(!gone(foreign));
        assert!(blocking(left, start(left), ours.clone()).await);
        assert!(end(&[left]).await);
        assert!(!gone(foreign), "another command's process was ended");
        // nothing left: nothing to do
        assert!(!blocking(left, 1, ours).await);
        assert!(blocking(foreign, start(foreign), other).await);
        assert!(end(&[foreign]).await);
    }

    trait OwnGroup {
        fn process_group_of_its_own(&mut self) -> &mut Self;
    }
    impl OwnGroup for std::process::Command {
        fn process_group_of_its_own(&mut self) -> &mut Self {
            std::os::unix::process::CommandExt::process_group(self, 0)
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn an_offline_command_reaches_this_computer_outside_by_no_way_and_the_other_offline_ones_by_loopback() {
    let outside = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = outside.local_addr().unwrap().port();
    let connect = |port: u16| format!("bash -c 'exec 3<>/dev/tcp/127.0.0.1/{port}' && echo reached");
    assert!(run(&connect(port), false).await.says("reached").await.contains("reached"));
    let r = run(&connect(port), true).await;
    assert_ne!(r.over().await, Some(0));
    assert!(!r.text().contains("reached"), "{}", r.text());

    // no card but its own loopback, the user it always was, and none of the sockets that lead out
    let r = run("ls /sys/class/net /proc/self/ns >/dev/null; cat /proc/net/dev | tail -n +3 | wc -l; id -u; ls -A /run/user | wc -l", true).await;
    assert_eq!(r.over().await, Some(0));
    // SAFETY: getuid(2) touches no memory.
    let uid = unsafe { libc::getuid() };
    assert_eq!(r.text().split_whitespace().collect::<Vec<_>>(), ["1", &uid.to_string(), "0"]);

    let serve = "exec python3 -u -c 'import socket; s = socket.create_server((\"127.0.0.1\", 0)); print(\"port\", s.getsockname()[1]); s.accept()'";
    let server = run(serve, true).await;
    let said = server.says("\n").await;
    let port = said.trim().rsplit(' ').next().unwrap().parse().unwrap();
    assert!(
        run(&connect(port), true).await.says("reached").await.contains("reached"),
        "one offline command serves another"
    );
    server.p.stop().await;
    assert!(matches!(server.p.life(), Life::Over(_)), "it ends as any other");
}
