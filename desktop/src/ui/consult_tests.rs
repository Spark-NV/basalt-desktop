use super::{Desktop, Page, json, px, window_tests};
use basalt_desktop::consult::{HANDS_OFF, POPUP};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};
use serde_json::Value as V;

fn press(cx: &mut VisualTestContext, id: &'static str) {
    let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} does not show")).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}
fn change(view: &Entity<Desktop>, cx: &mut VisualTestContext, f: impl FnOnce(&mut Desktop)) {
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            f(ui);
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
}
fn view() -> V {
    let m = |id: &str, name: &str| json!({"id": id, "name": name, "read": 0.000002, "write": 0.00001});
    json!({"key": true, "models": [m("a", "Model A"), m("b", "Model B")], "once": 1, "month": 20, "left": 12.5,
        "private": true, "own_roles": [], "groups": [{"name": "Both", "who": [{"model": "a", "role": "skeptic"}]}],
        "roles": [{"id": "reviewer", "name": "Reviewer"}, {"id": "skeptic", "name": "Skeptic"}],
        "workflows": [{"id": "review", "name": "Review code", "about": "Find bugs.", "roles": ["reviewer",
            "skeptic"]}]})
}

#[gpui::test]
fn the_page_takes_a_key_and_then_models_and_limits(cx: &mut TestAppContext) {
    let (ui, cx) = window_tests::window(cx, Page::Addons);
    cx.simulate_resize(size(px(1200.), px(2600.)));
    change(&ui, cx, |ui| {
        ui.s.consult.view = json!({"key": false, "models": [], "workflows": []});
        ui.s.fields.insert("consult-key", "k".into());
        ui.s.outbox.clear();
    });
    assert!(cx.debug_bounds("consult-limits-card").is_none() && cx.debug_bounds("consult-another").is_none());
    press(cx, "consult-sign-in");
    change(&ui, cx, |ui| {
        assert_eq!(ui.s.outbox.pop().unwrap()["args"][1], "/a/v1/consult/sign-in");
        ui.s.consult.busy = false;
        ui.s.consult.view["chatgpt"] = json!({"known": true, "signing": true});
    });
    press(cx, "consult-leave");
    change(&ui, cx, |ui| {
        assert_eq!(ui.s.outbox.pop().unwrap()["args"][1], "/a/v1/consult/sign-in/leave");
        ui.s.consult.busy = false;
        ui.s.consult.view["chatgpt"] = json!({"on": true, "email": "a@example.com"});
    });
    assert!(cx.debug_bounds("consult-sign-out").is_some() && cx.debug_bounds("consult-usage").is_some());
    press(cx, "consult-key-save");
    change(&ui, cx, |ui| {
        assert_eq!(ui.s.outbox.pop().unwrap()["args"][1], "/a/v1/consult/key");
        ui.s.consult.busy = false;
        ui.s.consult.view = view();
    });
    press(cx, "consult-drop-a");
    change(&ui, cx, |ui| {
        assert_eq!(ui.s.outbox.pop().unwrap()["args"][2], json!({"model": "a", "on": false}));
        ui.s.consult.busy = false;
    });
    press(cx, "consult-via-b");
    change(&ui, cx, |ui| {
        assert_eq!(ui.s.outbox.pop().unwrap()["args"][1], "/a/v1/consult/providers");
        let of = |i: u32| json!({"tag": format!("p{i}"), "name": "P", "read": 0.000001, "write": 0.000002, "up": true});
        ui.s.consult.offers = (0..70).map(of).collect();
    });
    assert!(cx.debug_bounds("consult-offers").unwrap().size.height <= px(260.), "a long list scrolls");
    press(cx, "consult-by-fastest");
    change(&ui, cx, |ui| {
        assert_eq!(ui.s.outbox.pop().unwrap()["args"][2], json!({"model": "b", "via": "fastest"}));
        ui.s.consult.busy = false;
    });
    press(cx, "consult-by-p1");
    change(&ui, cx, |ui| {
        assert_eq!(ui.s.outbox.pop().unwrap()["args"][2], json!({"model": "b", "via": {"only": "p1"}}));
        ui.s.consult.busy = false;
        ui.s.consult.view["chatgpt"] = json!({"on": true});
        ui.s.consult.view["models"] = json!([{"id": "chatgpt:big", "name": "ChatGPT: Big", "efforts": ["low", "xhigh"],
            "usual_effort": "low", "effort": "low"}]);
    });
    press(cx, "consult-think-chatgpt:big-xhigh");
    change(&ui, cx, |ui| {
        assert_eq!(ui.s.outbox.pop().unwrap()["args"][2], json!({"model": "chatgpt:big", "effort": "xhigh"}));
        ui.s.consult.busy = false;
    });
    press(cx, "consult-plan-chatgpt:big");
    change(&ui, cx, |ui| {
        assert_eq!(ui.s.outbox.pop().unwrap()["args"][2], json!({"model": "chatgpt:big", "on": false}));
        ui.s.consult.busy = false;
    });
    press(cx, "consult-private");
    change(&ui, cx, |ui| assert_eq!(ui.s.outbox.pop().unwrap()["args"][2], json!({"private": false})));
}

#[gpui::test]
fn the_popup_fits_the_window_and_its_choices_work(cx: &mut TestAppContext) {
    let (ui, cx) = window_tests::window(cx, Page::Chat);
    for height in [560., 1000.] {
        cx.simulate_resize(size(px(1000.), px(height)));
        change(&ui, cx, |ui| {
            ui.s.modal = Some(POPUP.into());
            ui.s.consult.view = view();
            ui.s.choose_workflow("review");
        });
        let card = cx.debug_bounds("consult-popup").unwrap();
        assert!(card.top() >= px(0.) && card.bottom() <= px(height));
    }
    press(cx, "consult-tick-0");
    press(cx, "consult-role-0");
    press(cx, "consult-role-0-skeptic");
    press(cx, "consult-in-turn");
    change(&ui, cx, |ui| {
        let c = &ui.s.consult;
        assert!(c.picks[0].on && c.picks[0].role == "skeptic" && c.in_turn && c.choosing.is_none());
    });
    assert!(cx.debug_bounds("consult-note").unwrap().size.height > px(10.), "it says that no model runs");
    press(cx, "consult-for-hands-off");
    change(&ui, cx, |ui| assert_eq!(ui.s.consult.workflow, HANDS_OFF));
}

#[gpui::test]
fn the_cards_show_what_leaves_and_send_the_decision(cx: &mut TestAppContext) {
    let (ui, cx) = window_tests::window(cx, Page::Chat);
    let sends = json!({"id": "x", "kind": "consult", "ask": "Review this", "about": 0.1, "most": 0.4,
        "who": [{"name": "A", "role": "Reviewer", "about": 0.1}], "files": [{"path": "a.rs", "size": 2000}],
        "left_out": [".env: it may hold a secret"]});
    let brief = json!({"id": "y", "kind": "brief", "goal": "Fix it", "checks": ["It works"], "avoid": ["b"],
        "who": ["A"], "limit": 2});
    for (card, id) in [(sends, "x"), (brief, "y")] {
        change(&ui, cx, |ui| {
            ui.s.chat.id = "chat".into();
            ui.s.chat.turns = vec![
                json!({"role": "user", "content": "go"}),
                json!({"role": "assistant", "content": "", "tool_calls": [{"id": "t", "function": {"name":
            "consult"}}]}),
                json!({"role": "tool", "tool_call_id": "t", "content": "", "pending": card}),
            ];
            ui.s.allow_once("none");
            ui.s.outbox.clear();
        });
        assert!(cx.debug_bounds("consult-card").is_some());
        change(&ui, cx, |ui| {
            ui.s.allow_once(id);
            assert_eq!(ui.s.outbox[0]["args"][2], json!({"id": id, "approve": true}));
        });
    }
}
