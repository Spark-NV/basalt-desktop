//! The sub-agents button in the top bar with its menu, and what stands in place of the message box while the chat of
//! one is shown.
use super::{shell::*, *};
use basalt_desktop::{chat::held, subagents::MENU};

/// The latest steps of a long list: thousands of rows would be drawn with every word.
const STEPS: usize = 60;

/// How many of `all` steps are left out at the top. `key` names the list; the line above it shows them.
pub(super) fn left_out(s: &State, key: &str, all: usize) -> usize {
    if s.data(&format!("{key}/all")) == true { 0 } else { all.saturating_sub(STEPS) }
}
/// Says how many steps are left out, and shows them all when it is pressed.
pub(super) fn earlier(cx: &Cx, key: &str, n: usize) -> Option<Stateful<Div>> {
    let key = format!("{key}/all");
    let word = if n == 1 { "step" } else { "steps" };
    let face = row().h(px(28.)).child(underlined_label("Show", 13., SOFT)).child(label(
        format!("\u{a0}{} earlier {word}", grouped(n as f64)),
        13.,
        SOFT,
    ));
    (n > 0).then(|| {
        action(cx, SharedString::from(key.clone()), face, move |s| {
            s.cache.insert(key.clone(), json!(true));
        })
        .debug_selector(|| "earlier-steps".into())
    })
}

impl Desktop {
    /// In the top bar while a sub-agent works: a press lists the main chat and every one at work.
    pub(super) fn subagents_menu(&self, cx: &Cx) -> Option<Div> {
        let s = &self.s;
        let working = s.working_subagents();
        if s.page != Page::Chat || working.is_empty() {
            return None;
        }
        let shown = s.shown_subagent().map(|c| c.picked.as_str());
        let open = s.modal.as_deref() == Some(MENU);
        let ink = if shown.is_some() || open { 0xe9eaec } else { SOFT };
        let face = row()
            .h(px(36.))
            .px(px(10.))
            .gap(px(7.))
            .flex_none()
            .rounded(px(8.))
            .hover(|d| d.bg(rgb(0x1e1f23)))
            .when(shown.is_some() || open, |d| d.bg(rgb(0x1e1f23)))
            .child(icon("agents").size(px(20.)).text_color(rgb(ink)))
            .child(label("Sub-agents", 13., ink).whitespace_nowrap())
            .child(label(working.len().to_string(), 13., ACCENT))
            .debug_selector(|| "menu-subagents".into());
        let trigger = overlays::menu_trigger(cx, MENU, face, open, |s| s.modal = Some(MENU.into()));
        let menu = open.then(|| {
            let option = |symbol, title: String, hint: String, on: bool| {
                row()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(9.))
                    .rounded(px(8.))
                    .when(on, |d| d.bg(rgb(HOVER)))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(icon(symbol).size(px(16.)).text_color(rgb(0x84878e)))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(label(title, 14., 0xe9eaec).line_height(px(21.7)).truncate())
                            .child(label(hint, 13., SOFT).line_height(px(20.15))),
                    )
            };
            let main = option("home", "Main chat".into(), "Waits for its sub-agents".into(), shown.is_none());
            let rows = working.into_iter().enumerate().map(|(i, w)| {
                let hint = match w.steps {
                    0 => "Starting".into(),
                    1 => "1 step so far".into(),
                    n => format!("{} steps so far", grouped(n as f64)),
                };
                let on = shown == Some(w.call.as_str());
                action(cx, ("subagent", i), option("agents", w.task, hint, on), move |s| s.show_subagent(&w.call))
                    .debug_selector(move || format!("subagent-{i}"))
            });
            let list = col()
                .id("subagent-list")
                .max_h(px(420.))
                .overflow_y_scroll()
                .gap(px(2.))
                .child(action(cx, "main-chat", main, State::show_main_chat).debug_selector(|| "main-chat".into()))
                .children(rows);
            let card = overlays::popover(div().child(list), cx).w_full();
            deferred(div().absolute().top(px(40.)).right_0().w(px(380.)).child(card))
        });
        // the bar moves the window when it is dragged; a press in the menu is none of that
        Some(div().relative().flex_none().child(trigger).children(menu))
    }

    /// Nobody writes to a sub-agent: where the message box is, it says what is shown and leads back.
    pub(super) fn subagent_bar(&self, cx: &Cx) -> Div {
        let waits = !held(&self.s.chat.turns).is_empty();
        let (says, ink) = if waits {
            ("The main chat waits for your OK.", WARN)
        } else {
            ("You are watching a sub-agent. The main chat comes back when it is done.", SOFT)
        };
        let back = compact_button("Main chat", waits).debug_selector(|| "back-to-main".into());
        col().flex_none().w_full().max_w(px(760.)).px(px(28.)).pb(px(22.)).child(
            row()
                .gap(px(12.))
                .px(px(16.))
                .py(px(12.))
                .rounded(px(12.))
                .bg(rgb(CARD))
                .child(if waits {
                    steps::status_hexagon(WARN).into_any_element()
                } else {
                    steps::spinner().into_any_element()
                })
                .child(label(says, 14., ink).flex_1().min_w_0())
                .child(action(cx, "back-to-main", back, State::show_main_chat)),
        )
    }
}
