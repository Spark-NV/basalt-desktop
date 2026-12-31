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
            ui.s.plugins.busy = false;
            ui.sync(w, cx);
            ui.s.outbox.pop().unwrap()["args"].clone()
        })
    })
}

#[test]
fn what_a_plugin_can_do_reads_as_a_sentence() {
    assert_eq!(super::joined(&["a"]), "a");
    assert_eq!(super::joined(&["a", "b", "c"]), "a, b and c");
}

#[gpui::test]
fn plugins_are_added_switched_and_their_tools_allowed(cx: &mut TestAppContext) {
    let (view, cx) = window_tests::window(cx, Page::Addons);
    cx.simulate_resize(size(px(1200.), px(1800.)));
    let tool = json!({"name":"greet","title":"greet","description":"Greets","allowed":false});
    let plugins = json!([
        {"target":"/p/acme","name":"acme","on":true,"state":"running","tools":[tool],"size":400,
            "hooks":["session.prompt"],"missing":["agent.transform"]},
        {"target":"needy@1","name":"needy","on":true,"package":true,"state":"failed","error":"It needs opencode's parts",
            "needs_parts":true},
        {"target":"/p/bad.js","name":"bad","on":true,"state":"failed","error":"It broke"},
        {"target":"idle","name":"idle","on":false,"package":true,"state":"off"}]);
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.addons.view = json!({"own":"/data/skills","skills":[],"sources":[]});
            ui.s.mcp.view = json!({"servers":[],"offered":[]});
            ui.s.plugins.view = json!({"plugins":plugins,"parts":["effect@4"],
                "offered":[{"target":"found@1","from":"/home/me/opencode.json"}]});
            ui.s.outbox.clear();
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("plugin-cost").is_some() && cx.debug_bounds("plugin-missing").is_some());
    press(cx, "plugin-switch-acme");
    assert_eq!(sent(&view, cx), json!(["POST", "/a/v1/plugins/switch", {"target":"/p/acme","on":false}]));
    press(cx, "plugin-parts-needy");
    assert_eq!(sent(&view, cx)[1], "/a/v1/plugins/parts");
    press(cx, "plugin-start-bad");
    assert_eq!(sent(&view, cx)[1], "/a/v1/plugins/start");
    press(cx, "plugin-update-idle");
    assert_eq!(sent(&view, cx)[1], "/a/v1/plugins/update");
    assert!(cx.debug_bounds("plugin-remove-acme").is_none(), "one that is on is switched off first");
    press(cx, "plugin-remove-idle");
    assert_eq!(sent(&view, cx)[2], json!({"target":"idle"}));
    assert!(cx.debug_bounds("plugin-allow-greet").is_none());
    press(cx, "plugin-tools-acme");
    press(cx, "plugin-allow-greet");
    assert_eq!(sent(&view, cx)[2], json!({"target":"/p/acme","tool":"greet","on":true}));
    press(cx, "plugin-take-0");
    assert_eq!(sent(&view, cx)[2], json!({"target":"found@1","from":"/home/me/opencode.json"}));
    let add = cx.debug_bounds("plugin-add").unwrap();
    cx.simulate_click(gpui::point(add.left() - px(80.), add.center().y), Modifiers::default());
    cx.run_until_parked();
    cx.simulate_input("acme-plugin");
    cx.simulate_keystrokes("enter");
    assert_eq!(sent(&view, cx), json!(["POST", "/a/v1/plugins", {"text":"acme-plugin"}]));
}
