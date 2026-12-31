use super::{Desktop, Page, SOURCE, V, json, px, window_tests};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};

fn page(cx: &mut TestAppContext, to: Page) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, cx) = window_tests::window(cx, to);
    cx.simulate_resize(size(px(1200.), px(2400.)));
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server = json!({"state":"running","pid":1});
            ui.s.frame = json!({"engine":{"model":"A"},"models":[{"id":"A"},{"id":"B"}]});
            ui.s.reread_engine_models();
            let id = ui.s.outbox.pop().unwrap()["id"].clone();
            ui.s.outbox.clear();
            ui.s.receive(json!({"id":id,"reply":{"ok":true,"value":{"data":[
                {"id":"A","chat_templates":{"dialect":"m5","names":["calm"],"broken":{"bad":"line 2"}}},
                {"id":"B","chat_templates":{"dialect":"qwen","names":[],"broken":{}}}]}}}));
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
fn sent(view: &Entity<Desktop>, cx: &mut VisualTestContext) -> V {
    cx.update(|_, app| view.update(app, |ui, _| ui.s.outbox.pop().unwrap()["args"].clone()))
}

#[gpui::test]
fn templates_are_chosen_added_and_removed_on_the_page(cx: &mut TestAppContext) {
    let (view, cx) = page(cx, Page::Addons);
    assert!(cx.debug_bounds("template-remove-A-calm").is_none(), "only the one in use offers its removal");
    press(cx, "template-A-calm");
    cx.update(|_, app| assert_eq!(view.read(app).s.template_of("A"), "calm"));
    press(cx, "template-for-B");
    cx.update(|_, app| view.update(app, |ui, _| _ = ui.s.fields.insert(SOURCE, "/t/x.jinja".into())));
    press(cx, "template-add");
    assert_eq!(sent(&view, cx)[2], json!({"dialect":"qwen","source":"/t/x.jinja"}));
    cx.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.templates.busy = None;
            ui.sync(w, cx)
        })
    });
    cx.run_until_parked();
    press(cx, "template-remove-A-bad");
    assert_eq!(sent(&view, cx)[2], json!({"dialect":"m5","name":"bad"}));
}
#[gpui::test]
fn the_message_box_switches_the_template_of_its_model(cx: &mut TestAppContext) {
    let (view, cx) = page(cx, Page::Chat);
    press(cx, "menu-plus");
    press(cx, "plus-template-1");
    cx.update(|_, app| {
        let s = &view.read(app).s;
        assert_eq!((s.template_of("A"), s.modal.as_deref()), ("calm", None));
    });
}
