use super::{Desktop, Page, json, px, window_tests};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};
use serde_json::Value as V;

fn press(cx: &mut VisualTestContext, id: &'static str) {
    let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} does not show")).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}
/// The last request that went out, taken away with what it blocked.
fn sent(view: &Entity<Desktop>, cx: &mut VisualTestContext) -> V {
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.mcp.busy = false;
            ui.sync(w, cx);
            ui.s.outbox.pop().unwrap()["args"].clone()
        })
    })
}
fn page(cx: &mut TestAppContext, servers: V) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, cx) = window_tests::window(cx, Page::Addons);
    cx.simulate_resize(size(px(1200.), px(1400.)));
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.addons.view = json!({"own":"/data/skills","skills":[],"sources":[]});
            ui.s.mcp.view = json!({"servers":servers,"offered":[
                {"name":"rea","runs":"rea mcp","given":["KEY"],"from":"/home/me/opencode.json"}]});
            ui.s.outbox.clear();
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    (view, cx)
}

#[test]
fn a_server_says_what_it_has() {
    let one = json!([{}]);
    assert_eq!(super::offers(&json!({"tools":[{},{}],"skills":one,"prompts":one})), "2 tools, 1 skill, 1 command");
    assert_eq!(super::offers(&json!({"tools":[]})), "");
}

#[gpui::test]
fn servers_are_added_switched_and_their_tools_allowed(cx: &mut TestAppContext) {
    let tool = json!({"name":"look","title":"Look","description":"Looks","read_only":true,"allowed":false});
    let (view, cx) = page(
        cx,
        json!([
            {"name":"docs","on":true,"runs":"npx docs","given":[],"state":"running","tools":[tool],"size":400},
            {"name":"bad","on":true,"runs":"bad","given":[],"state":"failed","error":"It is not installed","tools":[]},
            {"name":"idle","on":false,"runs":"idle","given":["TOKEN"],"state":"off","tools":[],"size":0}]),
    );
    assert!(cx.debug_bounds("mcp-cost").is_some());
    press(cx, "mcp-switch-docs");
    assert_eq!(sent(&view, cx), json!(["POST", "/a/v1/mcp/switch", {"name":"docs","on":false}]));
    press(cx, "mcp-start-bad");
    assert_eq!(sent(&view, cx)[1], "/a/v1/mcp/start");
    assert!(cx.debug_bounds("mcp-remove-docs").is_none(), "one that is on is switched off first");
    press(cx, "mcp-remove-idle");
    assert_eq!(sent(&view, cx)[2], json!({"name":"idle"}));
    assert!(cx.debug_bounds("mcp-allow-look").is_none());
    press(cx, "mcp-tools-docs");
    press(cx, "mcp-allow-look");
    assert_eq!(sent(&view, cx)[2], json!({"name":"docs","tool":"look","on":true}));
    press(cx, "mcp-take-0");
    assert_eq!(sent(&view, cx)[2], json!({"name":"rea","from":"/home/me/opencode.json"}));
    let add = cx.debug_bounds("mcp-add").unwrap();
    cx.simulate_click(gpui::point(add.left() - px(80.), add.center().y), Modifiers::default());
    cx.run_until_parked();
    cx.simulate_input("npx new");
    cx.simulate_keystrokes("enter");
    assert_eq!(sent(&view, cx), json!(["POST", "/a/v1/mcp", {"text":"npx new"}]));
}

#[gpui::test]
fn the_user_signs_in_to_a_server_on_the_web(cx: &mut TestAppContext) {
    let server = |name: &str, state: &str, signed: bool| {
        json!({"name":name,"on":true,"runs":"https://a.test","given":[],"state":state,"remote":true,
            "signed_in":signed,"error":"The server asks you to sign in","tools":[],"size":0})
    };
    let (view, cx) = page(
        cx,
        json!([server("new", "sign_in", false), server("half", "signing", false), server("in", "running", true)]),
    );
    press(cx, "mcp-leave-half");
    assert_eq!(sent(&view, cx)[1], "/a/v1/mcp/sign-in/leave");
    press(cx, "mcp-sign-out-in");
    assert_eq!(sent(&view, cx), json!(["POST", "/a/v1/mcp/sign-out", {"name":"in"}]));
    assert!(cx.debug_bounds("mcp-sign-out-new").is_none());
    press(cx, "mcp-sign-in-new");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            let ask = ui.s.outbox.pop().unwrap();
            assert_eq!(ask["args"], json!(["POST", "/a/v1/mcp/sign-in", {"name":"new"}]));
            let answer = json!({"servers":[server("new", "signing", false)],"offered":[],"visit":"https://a.test/in"});
            ui.s.receive(json!({"id":ask["id"],"reply":{"ok":true,"value":answer}}));
            ui.sync(w, cx)
        })
    });
    assert_eq!(cx.opened_url().as_deref(), Some("https://a.test/in"));
}

fn chat(cx: &mut TestAppContext, pending: V) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, cx) = window_tests::window(cx, Page::Chat);
    cx.simulate_resize(size(px(1000.), px(800.)));
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "c".into();
            let turns = json!([{"role":"tool","mcp":{"server":"maps","tool":"Find"},"pending":pending}]);
            ui.s.agent_event(&json!({"type":"turns","chat":"c","from":0,"len":1,"turns":turns}));
            ui.s.outbox.clear();
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn a_question_is_answered_with_a_button_or_in_words(cx: &mut TestAppContext) {
    let (view, cx) = chat(
        cx,
        json!({"id":"q","kind":"question","server":"maps","message":"Where?","field":"City",
        "options":["Rome","Oslo"],"step":[1,2]}),
    );
    press(cx, "mcp-option-1");
    assert_eq!(sent(&view, cx)[2], json!({"id":"q","approve":true,"reason":"Oslo"}));
}
#[gpui::test]
fn a_written_answer_goes_out_with_enter(cx: &mut TestAppContext) {
    let (view, cx) = chat(
        cx,
        json!({"id":"q","kind":"question","server":"maps","message":"Where?","field":"City",
        "options":[],"problem":"This is needed.","step":[1,1]}),
    );
    assert!(cx.debug_bounds("mcp-answer-problem").is_some());
    cx.simulate_input("Bern");
    cx.simulate_keystrokes("enter");
    assert_eq!(sent(&view, cx)[2], json!({"id":"q","approve":true,"reason":"Bern"}));
}
#[gpui::test]
fn a_page_opens_only_when_the_user_says_so(cx: &mut TestAppContext) {
    let url = "https://example.test/in";
    let (view, cx) = chat(cx, json!({"id":"v","kind":"visit","server":"maps","message":"Sign in","url":url}));
    assert_eq!(cx.opened_url(), None);
    press(cx, "mcp-visit");
    assert_eq!(cx.opened_url().as_deref(), Some(url));
    assert_eq!(sent(&view, cx)[2], json!({"id":"v","approve":true}));
}
