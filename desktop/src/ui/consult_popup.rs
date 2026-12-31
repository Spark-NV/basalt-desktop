//! The Consult popup: what for, who is asked in which role, and how.
use super::{
    addons_view::{DIM, press, wrapped},
    consult_view::about,
    dialog::*,
    mcp_view::small,
    shell::*,
    *,
};
use basalt_desktop::consult::{DETAILS, FILES, GROUP, HANDS_OFF, LIMIT, Pick, held_before, on_plan};

const HANDS_OFF_ABOUT: &str = "Your model gets clear what you want, shows you a brief once, then asks the others, \
                               builds, tests and checks by itself. You get the finished work and a report.";

/// A choice among several, told by its ink and frame.
pub(super) fn choice(word: impl Into<SharedString>, on: bool) -> Div {
    row()
        .flex_none()
        .h(px(30.))
        .px(px(11.))
        .rounded(px(7.))
        .border_1()
        .border_color(rgb(if on { ACCENT } else { 0x333539 }))
        .hover(|d| d.bg(rgb(HOVER)))
        .child(label(word, 13., if on { FG } else { SOFT }))
}
fn heading(word: &'static str) -> Div {
    label(word, 14., FG).font_family("BasaltMedium").line_height(px(21.)).mt(px(6.))
}

impl Desktop {
    pub(super) fn consult_popup(&self, cx: &Cx) -> Div {
        let (s, c) = (&self.s, &self.s.consult);
        let card = dialog_frame(620.).p(px(22.)).measure("consult-popup", cx);
        let cancel = action(cx, "consult-cancel", dialog_cancel(), dismiss_dialog);
        let head = dialog_header("Consult", "consult-close", dismiss_dialog, cx);
        if !c.ready() {
            let words = if c.view.is_null() && c.problem.is_empty() {
                "One moment…"
            } else if c.view.is_null() {
                c.problem.as_str()
            } else {
                "Ask stronger models about bugs, features and plans. First sign in to ChatGPT or add an \
                 OpenRouter key, and choose the models to ask from, on the Add-ons page."
            };
            let open = action(cx, "consult-setup", dialog_accept("Open Add-ons"), |s| {
                s.modal = None;
                s.go(Page::Addons)
            });
            let actions = dialog_actions().child(cancel).when(!c.view.is_null(), |d| d.child(open));
            return action_dialog(card, dialog_body().child(head).child(dialog_summary(words.to_owned())), actions, cx);
        }
        let hands_off = c.workflow == HANDS_OFF;
        let workflows = list(&c.view["workflows"]).iter().map(|w| (text(&w["id"]), text(&w["name"])));
        let workflows = workflows.chain([(HANDS_OFF, "Hand it over")]).map(|(id, name)| {
            let face = choice(name.to_owned(), c.workflow == id);
            let of = id.to_owned();
            press(cx, format!("consult-for-{id}"), face, move |s| s.choose_workflow(&of))
        });
        let what = if hands_off { HANDS_OFF_ABOUT } else { text(&c.workflow()["about"]) };
        let mut body = dialog_body()
            .child(head)
            .child(row().flex_wrap().gap(px(6.)).children(workflows))
            .child(wrapped(what.to_owned(), DIM))
            .child(heading("What it is about"))
            .child(self.field(DETAILS));
        if !hands_off && held_before(&s.chat.turns) {
            let again = c.again;
            let words = wrapped("Go on from what they were asked before in this chat", SOFT).flex_1();
            let face = row().w_full().gap(px(12.)).child(words).child(toggle_switch(again, false));
            body = body.child(press(cx, "consult-again".into(), face, move |s| s.consult.again = !again));
        }
        body = body.child(heading("Who to ask"));
        let groups: Vec<_> = list(&c.view["groups"])
            .iter()
            .map(|g| {
                let name = text(&g["name"]).to_owned();
                let id = format!("consult-group-{name}");
                press(cx, id, choice(name.clone(), false), move |s| s.use_consult_group(&name))
            })
            .collect();
        body = body
            .when(!groups.is_empty(), |d| d.child(row().flex_wrap().gap(px(6.)).children(groups)))
            .children(c.picks.iter().enumerate().map(|(i, p)| self.consult_pick(i, p, cx)))
            .when(c.asked().count() > 1, |d| {
                let save = small(cx, "consult-group-save".into(), "Save as a group", State::save_consult_group);
                d.child(row().gap(px(8.)).child(self.field(GROUP).flex_1()).child(save))
            });
        if hands_off {
            let words = wrapped("The most it may spend on all of them together, in dollars", SOFT).flex_1();
            let field = number_field(self.inputs[LIMIT].clone(), 76., HOVER);
            body = body.child(heading("Limit")).child(row().gap(px(12.)).child(words).child(field));
        } else {
            let how = |id: &'static str, word: &'static str, in_turn: bool| {
                press(cx, id.into(), choice(word, c.in_turn == in_turn), move |s| s.consult.in_turn = in_turn)
            };
            let how_it_goes = if c.in_turn {
                "Each reads the answers before its own and says where it disagrees."
            } else {
                "All at the same time. Nobody sees another's answer."
            };
            let both = row().gap(px(6.)).child(how("consult-separately", "Separately", false));
            body = body
                .child(heading("How"))
                .child(both.child(how("consult-in-turn", "One after another", true)))
                .child(wrapped(how_it_goes, DIM));
            if !s.chat.folder.is_null() {
                body = body.child(heading("Files")).child(self.field(FILES));
            }
        }
        body = body.child(wrapped(self.consult_cost(hands_off), DIM).measure("consult-cost", cx));
        let waits = s.consult_waits();
        let problem = if s.error.is_empty() { &c.problem } else { &s.error };
        // beside the buttons, where it shows however long the choices are
        let note =
            if problem.is_empty() { wrapped(waits.unwrap_or_default(), SOFT) } else { wrapped(problem.clone(), RED) };
        let note = note.flex_1().min_w_0().measure("consult-note", cx);
        let word = if hands_off { "Hand it over" } else { "Start" };
        let actions = dialog_actions().child(note).child(cancel).child(match waits {
            Some(_) => div().child(dialog_disabled(word)),
            None => div().child(press(cx, "consult-send".into(), dialog_accept(word), State::send_consult)),
        });
        action_dialog(card, body, actions, cx)
    }

    /// One model: ticked or not, its role and its usual cost.
    fn consult_pick(&self, i: usize, p: &Pick, cx: &Cx) -> Div {
        let c = &self.s.consult;
        let name = match text(&c.model(&p.model)["name"]) {
            "" => p.model.clone(),
            name => name.to_owned(),
        };
        let mark = row()
            .flex_none()
            .size(px(18.))
            .justify_center()
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(if p.on { ACCENT } else { 0x45474d }))
            .when(p.on, |d| d.child(icon("check").size(px(12.)).text_color(rgb(ACCENT))));
        let cost = match c.cost(&p.model) {
            _ if on_plan(&p.model) => "on your plan".into(),
            cost => cost.map_or_else(String::new, about),
        };
        let face = row().flex_1().min_w_0().h(px(32.)).gap(px(10.)).child(mark);
        let face = face.child(label(name, 14., if p.on { FG } else { SOFT }).flex_1().min_w_0().truncate());
        let tick = press(cx, format!("consult-tick-{i}"), face, move |s| s.tick_consult(i)).flex_1().min_w_0();
        let open = c.choosing == Some(i);
        let role = p.on.then(|| {
            let face = choice(format!("as {}", c.role_name(&p.role).to_lowercase()), open);
            press(cx, format!("consult-role-{i}"), face, move |s| {
                s.consult.choosing = if open { None } else { Some(i) };
            })
        });
        let line = row().w_full().gap(px(10.)).child(tick).children(role);
        let line = line.child(label(cost, 13., DIM).flex_none().w(px(104.)).text_right());
        let roles = list(&c.view["roles"]).iter().filter(|_| open).map(|r| {
            let id = text(&r["id"]).to_owned();
            let face = choice(text(&r["name"]).to_owned(), id == p.role);
            press(cx, format!("consult-role-{i}-{id}"), face, move |s| s.choose_consult_role(i, &id))
        });
        col()
            .w_full()
            .gap(px(4.))
            .child(line)
            .when(open, |d| d.child(row().flex_wrap().gap(px(6.)).pl(px(28.)).pb(px(6.)).children(roles)))
    }

    fn consult_cost(&self, hands_off: bool) -> String {
        let c = &self.s.consult;
        if hands_off {
            return "You approve its brief before anything is sent. It stops and asks at the limit.".into();
        }
        let sent = "You see the exact files and the cost before anything is sent.";
        match c.asked().filter_map(|p| c.cost(&p.model)).sum::<f64>() {
            all if all > 0. => format!("All together {} for a middling amount of code. {sent}", about(all)),
            _ => sent.into(),
        }
    }
}
