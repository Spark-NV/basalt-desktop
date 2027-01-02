use super::{Page, V, json, window_tests::window};
use gpui::{TestAppContext, VisualTestContext};

fn press(cx: &mut VisualTestContext, name: &'static str) {
    let at = cx.debug_bounds(name).unwrap_or_else(|| panic!("no {name}")).center();
    cx.simulate_click(at, Default::default());
    cx.run_until_parked();
}

fn step(i: usize) -> V {
    let call = json!({"id":format!("s{i}"),"function":{"name":"read","arguments":"{\"path\":\"a.rs\"}"}});
    json!({"call":call,"res":{"role":"tool","content":"text","note":"1 line"}})
}

#[gpui::test]
fn the_button_shows_a_sub_agent_until_it_is_done(cx: &mut TestAppContext) {
    let (view, cx) = window(cx, Page::Chat);
    let task = json!({"id":"a","function":{"name":"task","arguments":"{\"task\":\"Look at the parser\"}"}});
    let mut turns = vec![
        json!({"role":"user","content":"go"}),
        json!({"role":"assistant","tool_calls":[task]}),
        json!({"role":"tool","tool_call_id":"a","content":"","steps":(0..200).map(step).collect::<Vec<_>>()}),
    ];
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.id = "c".into();
            ui.s.chat.turns = turns.clone();
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("menu-subagents").is_none(), "no reply runs");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.chat.streaming = true;
            ui.s.outbox.clear();
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    press(cx, "menu-subagents");
    assert!(cx.debug_bounds("main-chat").is_some());
    press(cx, "subagent-0");
    assert!(cx.debug_bounds("main-chat").is_none(), "the menu closes");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            let read = ui.s.outbox.iter().find(|r| r["args"][1] == "/a/v1/chats/c/subagents/a").unwrap()["id"].clone();
            let mut own = vec![json!({"role":"user","content":"Look at the parser"})];
            for i in 0..100 {
                let s = step(i);
                own.push(json!({"role":"assistant","tool_calls":[s["call"]]}));
                let mut res = s["res"].clone();
                res["tool_call_id"] = s["call"]["id"].clone();
                own.push(res);
            }
            ui.s.receive(json!({"id":read,"reply":{"ok":true,"value":{"seq":1,"turns":own}}}));
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("back-to-main").is_some());
    assert!(cx.debug_bounds("earlier-steps").is_some(), "a long run of steps shows its end");
    press(cx, "menu-subagents");
    press(cx, "main-chat");
    assert!(cx.debug_bounds("back-to-main").is_none());
    press(cx, "menu-subagents");
    press(cx, "subagent-0");
    assert!(cx.debug_bounds("back-to-main").is_some());
    turns[2]["content"] = json!("found it");
    turns[2]["note"] = json!("200 steps");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            let event = json!({"type":"turns","chat":"c","from":0,"len":3,"turns":turns});
            ui.receive_packet(json!({"event":"agent:event","data":event}), w, cx);
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("back-to-main").is_none(), "done: the main chat is back by itself");
    assert!(cx.debug_bounds("menu-subagents").is_none());
}
