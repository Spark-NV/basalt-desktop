use super::{Desktop, Page, json, px, window_tests};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};

fn page(cx: &mut TestAppContext, skills: serde_json::Value) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, cx) = window_tests::window(cx, Page::Addons);
    cx.simulate_resize(size(px(1200.), px(1700.)));
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.addons.view = json!({"own":"/data/skills","skills":skills,
                "sources":[{"source":"https://skills.example/","web":true,"skills":2}],
                "web":{"on":true,"sites":["a.test"]}});
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    (view, cx)
}
fn press(cx: &mut VisualTestContext, id: &'static str) {
    let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is not on the page")).center();
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}
fn sent(view: &Entity<Desktop>, cx: &mut VisualTestContext) -> serde_json::Value {
    cx.update(|_, app| view.update(app, |ui, _| ui.s.outbox.pop().unwrap()["args"].clone()))
}

#[gpui::test]
fn skills_switch_and_places_come_and_go(cx: &mut TestAppContext) {
    let skills = json!([{"id":"deploy","name":"Deploy","description":"Puts it online","path":"/s/deploy/SKILL.md",
        "on":false,"offered":true,"listed":30,"project":null}]);
    let (view, cx) = page(cx, skills);
    assert!(cx.debug_bounds("skills-cost").is_none(), "nothing is on");
    press(cx, "skill-deploy");
    assert_eq!(sent(&view, cx)[2], json!({"paths":["/s/deploy/SKILL.md"],"on":true}));
    let field = cx.debug_bounds("skills-add").unwrap().left() - px(80.);
    let at = cx.debug_bounds("skills-add").unwrap().center();
    cx.simulate_click(gpui::point(field, at.y), Modifiers::default());
    cx.run_until_parked();
    cx.simulate_input("~/more");
    cx.simulate_keystrokes("enter");
    assert_eq!(sent(&view, cx), json!(["POST", "/a/v1/addons/sources", {"source":"~/more"}]));
    assert!(cx.debug_bounds("skills-refresh").is_none(), "one thing at a time");
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.addons.busy = None;
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    press(cx, "skills-refresh");
    assert_eq!(sent(&view, cx)[1], "/a/v1/addons/refresh");
}

#[gpui::test]
fn without_skills_the_page_says_where_they_go(cx: &mut TestAppContext) {
    let (_, cx) = page(cx, json!([]));
    assert!(cx.debug_bounds("no-skills").is_some());
}

#[gpui::test]
fn web_pages_switch_and_a_site_is_asked_for_again(cx: &mut TestAppContext) {
    let (view, cx) = page(cx, json!([]));
    press(cx, "web-switch");
    assert_eq!(sent(&view, cx), json!(["POST", "/a/v1/addons/web", {"on":false}]));
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.addons.busy = None;
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    press(cx, "web-forget-a.test");
    assert_eq!(sent(&view, cx)[2], json!({"site":"a.test","on":false}));
}
