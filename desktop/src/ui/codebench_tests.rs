use super::{Desktop, Page, V, json, px, window_tests};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};

fn overview(running: bool) -> V {
    let runs = json!([
        {"model":"Alpha","effort":"high","state":"done","done":3,"passed":2,"broke":0,"seconds":70},
        {"model":"Beta","effort":"low","state":"running","done":1,"passed":1,"broke":0,"seconds":20}]);
    let test = |id: &str, state: &str, going: bool| {
        json!({"id":id,"name":"","created":"2026-01-02T03:04:05","count":3,"suite":"Poly","state":state,"going":going,
            "status":{"total":3,"message":"Testing Beta","task":"go/forth","task_try":1,"runs":runs,
                "live":{"seconds":4,"tokens":120,"writing":false},"away":null}})
    };
    json!({"docker":null,"away":null,"languages":{"go":"Go","rust":"Rust"},
        "suites":[{"id":"poly","name":"Poly","about":"Exercises.","count":225,"difficulty_word":"Hard","ready":true,
            "languages":["go","rust"]}],
        "models":[{"id":"Alpha","bytes":5e9,"effort":"high","efforts":["high","low"]},
            {"id":"Beta","bytes":0,"effort":null,"efforts":[]}],
        "sessions":[test("t2", if running { "running" } else { "stopped" }, running), test("t1", "done", false)]})
}
fn page(cx: &mut TestAppContext, running: bool) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, cx) = window_tests::window(cx, Page::CodeBench);
    cx.simulate_resize(size(px(1200.), px(1500.)));
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.codebench.view = overview(running);
            ui.s.tick_bench_model("Alpha");
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    (view, cx)
}
fn press(cx: &mut VisualTestContext, id: &str) {
    let id: &'static str = id.to_owned().leak();
    let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is not on the page")).center();
    cx.simulate_click(at, Modifiers::default());
}
#[gpui::test]
fn the_form_starts_what_it_shows(cx: &mut TestAppContext) {
    let (view, cx) = page(cx, false);
    for id in ["bench-effort-Alpha-low", "bench-model-Beta", "bench-language-rust", "bench-count-30", "bench-set-2"] {
        press(cx, id);
    }
    cx.update(|_, app| assert_eq!(view.read(app).s.bench_count(), Some(30)));
    press(cx, "bench-start");
    cx.update(|_, app| {
        let sent = &view.read(app).s.outbox.last().unwrap()["args"];
        assert_eq!(
            *sent,
            json!([
                "start",
                "--suite",
                "poly",
                "--count",
                "30",
                "--seed",
                "2",
                "--model",
                "Alpha=high",
                "--model",
                "Alpha=low",
                "--model",
                "Beta",
                "--languages",
                "rust"
            ])
        );
    });
}
#[gpui::test]
fn an_engine_that_is_off_is_started_here(cx: &mut TestAppContext) {
    let (view, cx) = page(cx, false);
    assert!(cx.debug_bounds("bench-start-engine").is_none());
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server = json!({"state":"stopped"});
            ui.s.codebench.view["away"] = json!("Connection refused");
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("bench-start").is_none());
    press(cx, "bench-start-engine");
    cx.update(|_, app| {
        let sent = &view.read(app).s.outbox.last().unwrap()["args"];
        assert_eq!(*sent, json!(["POST", "/m/v1/server/start", {"lazy":true}]));
    });
}
#[gpui::test]
fn a_running_test_takes_the_place_of_the_form(cx: &mut TestAppContext) {
    let (view, cx) = page(cx, true);
    assert!(cx.debug_bounds("bench-running").is_some() && cx.debug_bounds("bench-start").is_none());
    assert!(cx.debug_bounds("bench-delete-t1").is_none(), "nothing is deleted while a test runs");
    press(cx, "bench-stop");
    cx.update(|_, app| assert_eq!(view.read(app).s.outbox.last().unwrap()["args"], json!(["stop", "t2"])));
}
#[gpui::test]
fn earlier_tests_open_go_on_and_ask_before_they_are_deleted(cx: &mut TestAppContext) {
    let (view, cx) = page(cx, false);
    assert!(cx.debug_bounds("bench-resume-t1").is_none(), "a finished test has nothing left to do");
    press(cx, "bench-delete-t1");
    cx.update(|_, app| assert!(view.read(app).s.outbox.is_empty()));
    press(cx, "bench-open-t2");
    cx.update(|_, app| assert_eq!(view.read(app).s.outbox.last().unwrap()["args"], json!(["report", "t2"])));
}
