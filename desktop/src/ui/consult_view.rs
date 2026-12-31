//! Consult on the Add-ons page, and the cards that ask before anything is sent.
use super::{
    addons_view::{DIM, press, wrapped},
    mcp_view::{AMBER, mono, small},
    pages::{card_rows, line_card, line_name, line_text, section_title},
    shell::*,
    *,
};
use basalt_desktop::approvals::reason_key;
use basalt_desktop::consult::{ABOUT, FIND, KEY, MONTH, ONCE, ROLE, USAGE, on_plan};

/// An amount in dollars, as short as it can be.
pub(super) fn dollars(v: f64) -> String {
    match v {
        v if v <= 0. => "free".into(),
        v if v < 0.01 => "under $0.01".into(),
        v => format!("${v:.2}"),
    }
}
/// An amount that is only reckoned.
pub(super) fn about(v: f64) -> String {
    if v < 0.01 { dollars(v) } else { format!("about {}", dollars(v)) }
}
/// What a million tokens cost.
fn price(m: &V) -> String {
    if on_plan(text(&m["id"])) {
        return "On your ChatGPT plan".into();
    }
    match (m["read"].as_f64(), m["write"].as_f64()) {
        (Some(read), Some(write)) if read + write > 0. => {
            format!("${:.2} in and ${:.2} out for a million tokens", read * 1e6, write * 1e6)
        }
        (Some(_), Some(_)) => "Free".into(),
        _ => "Its price is not known now".into(),
    }
}
fn boxed(field: Entity<Input>) -> Div {
    row().flex_1().min_w_0().px(px(10.)).py(px(5.)).rounded(px(7.)).bg(rgb(HOVER)).child(field)
}

/// What the card of a consultation or a brief says; None for a card of another kind.
pub(super) fn title(p: &V) -> Option<String> {
    let n = list(&p["who"]).len();
    let models = if n == 1 { "1 model".into() } else { format!("{n} models") };
    match text(&p["kind"]) {
        "consult" => Some(format!("Wants to ask {models} outside this computer")),
        "brief" => Some("Wants to take over the job".into()),
        _ => None,
    }
}

impl Desktop {
    pub(super) fn consult_section(&self, cx: &Cx) -> Div {
        let c = &self.s.consult;
        let hint = "Ask stronger models outside this computer about bugs, features and plans. Your own model picks the \
                    files, checks every answer and does the work. Nothing is sent before you have seen it. Use the Consult \
                    button below the message box.";
        let mut out = col().gap(px(12.)).child(section_title("Consult")).child(wrapped(hint, DIM));
        if !c.problem.is_empty() && self.s.modal.is_none() {
            out = out.child(wrapped(c.problem.clone(), RED).measure("consult-problem", cx));
        }
        if c.view.is_null() {
            return out;
        }
        let mut rows = vec![self.chatgpt_row(cx), self.openrouter_row(cx)];
        rows.extend(list(&c.view["models"]).iter().map(|m| {
            let id = text(&m["id"]).to_owned();
            let words = line_text(text(&m["name"]).to_owned(), price(m));
            let remove = move |s: &mut State| s.pick_consult_model(&id, false);
            line_card().child(words).child(small(cx, format!("consult-drop-{}", text(&m["id"])), "Remove", remove))
        }));
        if c.connected() {
            rows.push(self.consult_search(cx));
        }
        out = out.child(card_rows(rows).measure("consult-models", cx));
        if c.connected() {
            out = out.child(self.consult_limits_card(cx)).child(self.consult_roles(cx));
        }
        out
    }

    fn openrouter_row(&self, cx: &Cx) -> Div {
        if self.s.consult.view["key"] == true {
            let words = line_text("OpenRouter", "Your key is kept on this computer");
            return line_card().child(words).child(small(
                cx,
                "consult-forget".into(),
                "Remove key",
                State::forget_consult_key,
            ));
        }
        let words = "Nearly every model there is, paid by use. Make a key on openrouter.ai, with a spending limit of \
                     its own, and paste it here.";
        let line = row().w_full().gap(px(10.)).child(boxed(self.inputs[KEY].clone()));
        let line = line.child(small(cx, "consult-key-save".into(), "Save", State::save_consult_key));
        let head = col().child(line_name("OpenRouter")).child(wrapped(words, DIM));
        line_card().child(col().flex_1().min_w_0().gap(px(8.)).child(head).child(line))
    }

    fn chatgpt_row(&self, cx: &Cx) -> Div {
        let c = &self.s.consult;
        let (account, email) = (&c.view["chatgpt"], text(&c.view["chatgpt"]["email"]));
        let of = |id: &str, name: &'static str, f: fn(&mut State)| small(cx, format!("consult-{id}"), name, f);
        let buttons = row().flex_none().gap(px(8.));
        let (about, buttons) = if c.busy {
            ("One moment…".into(), buttons)
        } else if c.signing() {
            let buttons = buttons.child(of("sign-in", "Open again", |s| s.sign_in_consult(false)));
            ("Finish in your browser.".into(), buttons.child(of("leave", "Cancel", State::leave_consult)))
        } else if account["on"] == true {
            let who = if email.is_empty() { String::new() } else { format!(" of {email}") };
            let usage = press(cx, "consult-usage".into(), compact_button("Manage usage", false), |s| {
                s.consult.visit = Some(USAGE.into())
            });
            let about = format!("Uses the ChatGPT plan{who}. ChatGPT's own data settings hold for what is sent.");
            (about, buttons.child(usage).child(of("sign-out", "Sign out", State::sign_out_consult)))
        } else {
            let known = account["known"] == true;
            let buttons = buttons
                .when(known, |d| d.child(of("another", "Another account", |s| s.sign_in_consult(true))))
                .child(of("sign-in", "Continue with ChatGPT", |s| s.sign_in_consult(false)));
            ("Ask OpenAI's models on your own Plus or Pro plan, without a key.".into(), buttons)
        };
        let words = col().flex_1().min_w_0().child(line_name("ChatGPT")).child(wrapped(about, DIM));
        line_card().child(words).child(buttons)
    }

    fn consult_search(&self, cx: &Cx) -> Div {
        let found = self.s.consult.found(self.s.field(FIND));
        let any = !self.s.field(FIND).trim().is_empty();
        let none = any && found.is_empty();
        let rows = found.into_iter().map(|m| {
            let id = text(&m["id"]).to_owned();
            let words = line_text(text(&m["name"]).to_owned(), price(m));
            let add = move |s: &mut State| s.pick_consult_model(&id, true);
            let button = small(cx, format!("consult-add-{}", text(&m["id"])), "Add", add);
            row().w_full().gap(px(12.)).child(words).child(button)
        });
        let body = col().flex_1().min_w_0().gap(px(10.)).child(line_name("Add a model"));
        let body = body.child(row().w_full().child(boxed(self.inputs[FIND].clone()))).children(rows);
        line_card().child(body.when(none, |d| d.child(wrapped("No other model has this name.", SOFT))))
    }

    fn consult_limits_card(&self, cx: &Cx) -> Div {
        let c = &self.s.consult;
        let amount = |key: &'static str, name: &'static str, about: String| {
            let field = row().gap(px(6.)).child(label("$", 14., SOFT));
            let field = field.child(number_field(self.inputs[key].clone(), 76., HOVER)).flex_none();
            line_card().child(line_text(name, about)).child(field)
        };
        let left = c.view["left"].as_f64().unwrap_or_default();
        let on = c.view["private"] == true;
        let words = line_text("Private providers only", "On OpenRouter, none that keep what is sent or train on it");
        let face = row().flex_1().min_w_0().gap(px(16.)).child(words).child(toggle_switch(on, c.busy));
        let private = press(cx, "consult-private".into(), face, move |s| s.switch_consult_private(!on));
        let save = small(cx, "consult-limits".into(), "Save", State::save_consult_limits);
        let month = amount(MONTH, "Limit for a month", format!("${left:.2} left this month")).child(save);
        let once = amount(ONCE, "Limit for one consultation", "Longer answers are cut to stay below it".into());
        card_rows(vec![once, month, line_card().child(private.flex_1().min_w_0())]).measure("consult-limits-card", cx)
    }

    fn consult_roles(&self, cx: &Cx) -> Div {
        let view = &self.s.consult.view;
        let mut rows: Vec<Div> = list(&view["own_roles"])
            .iter()
            .map(|r| {
                let name = text(&r["name"]).to_owned();
                let words = line_text(name.clone(), text(&r["about"]).to_owned());
                let id = format!("consult-role-drop-{}", text(&r["id"]));
                line_card().child(words).child(small(cx, id, "Remove", move |s| s.remove_consult_role(&name)))
            })
            .collect();
        rows.extend(list(&view["groups"]).iter().map(|g| {
            let name = text(&g["name"]).to_owned();
            let n = list(&g["who"]).len();
            let words = line_text(name.clone(), format!("Group of {n} model{}", if n == 1 { "" } else { "s" }));
            let id = format!("consult-group-drop-{name}");
            line_card().child(words).child(small(cx, id, "Remove", move |s| s.remove_consult_group(&name)))
        }));
        let save = small(cx, "consult-role-save".into(), "Add", State::save_consult_role);
        let line = row().w_full().items_end().gap(px(10.)).child(boxed(self.inputs[ABOUT].clone())).child(save);
        let about = "A role tells a model who to be, such as a game designer or an expert on databases.";
        let head = col().child(line_name("Your own role")).child(wrapped(about, DIM));
        let fields = col().flex_1().min_w_0().gap(px(8.)).child(head);
        rows.push(line_card().child(fields.child(row().w_full().child(boxed(self.inputs[ROLE].clone()))).child(line)));
        card_rows(rows)
    }

    /// The middle and the buttons of the card for a consultation or a brief.
    pub(super) fn consult_card(&self, p: &V, cx: &Cx) -> Div {
        let a = &self.s.chat.approval;
        let id = text(&p["id"]).to_owned();
        let to = |f: fn(&mut State, &str)| {
            let id = id.clone();
            move |s: &mut State| f(s, &id)
        };
        let brief = p["kind"] == "brief";
        let body = if brief { brief_body(p) } else { sending_body(p) };
        let (yes, no) = if brief { ("Go ahead", "Change it") } else { ("Send", "Do not send") };
        let out = col().gap(px(8.)).child(
            scroll("consult-card").flex_initial().max_h(px(300.)).child(body.flex_none()).measure("consult-card", cx),
        );
        if a.sending {
            return out.child(label("Sending decision", 14., SOFT));
        }
        let buttons = row()
            .gap(px(6.))
            .child(button(cx, yes, to(State::allow_once)))
            .when(!a.denying, |d| d.child(button(cx, no, to(|s, id| s.begin_denial(false, id)))));
        out.child(buttons).when(a.denying, |d| {
            let deny = button(cx, no, to(State::refuse));
            d.child(row().gap(px(6.)).child(self.field(reason_key(false))).child(deny))
        })
    }
}

fn part(title: impl Into<SharedString>) -> Div {
    label(title, 13., FG).font_family("BasaltMedium").line_height(px(20.))
}

/// What would leave the computer: to whom, which files, the words, and what it costs.
fn sending_body(p: &V) -> Div {
    let amount = |v: &V| v.as_f64().unwrap_or_default();
    let who = list(&p["who"]).iter().map(|w| {
        let role = text(&w["role"]).to_lowercase();
        let cost = if w["plan"] == true { "on your plan".into() } else { about(amount(&w["about"])) };
        let line = format!("{} as {role}, {cost}", text(&w["name"]));
        wrapped(line, SOFT)
    });
    let cost = if amount(&p["most"]) > 0. {
        format!("Costs {}, at most {}", about(amount(&p["about"])), dollars(amount(&p["most"])))
    } else {
        "Costs nothing extra".into()
    };
    let files = list(&p["files"]);
    let size: f64 = files.iter().map(|f| number(&f["size"])).sum();
    let names = files.iter().map(|f| text(&f["path"])).collect::<Vec<_>>().join("\n");
    let left: Vec<&str> = list(&p["left_out"]).iter().map(text).collect();
    let files_title = match files.len() {
        0 => "No files are sent".into(),
        1 => format!("1 file, {:.0} KB", (size / 1024.).ceil()),
        n => format!("{n} files, {:.0} KB", (size / 1024.).ceil()),
    };
    col()
        .gap(px(6.))
        .child(part(cost))
        .children(who)
        .child(part(files_title))
        .when(!names.is_empty(), |d| d.child(mono(names, SOFT)))
        .when(!left.is_empty(), |d| d.child(wrapped(format!("Not sent:\n{}", left.join("\n")), AMBER)))
        .child(part("What they are told"))
        .child(wrapped(text(&p["ask"]).to_owned(), SOFT))
}

/// The job as the local model understood it, and the bounds the user gives it.
fn brief_body(p: &V) -> Div {
    let lines = |k: &str| list(&p[k]).iter().map(text).map(str::to_owned).collect::<Vec<_>>();
    let checks = lines("checks").into_iter().enumerate().map(|(i, c)| wrapped(format!("{}. {c}", i + 1), SOFT));
    let avoid = lines("avoid");
    let bounds = format!(
        "It may ask {} and spend up to {} in all. It may send them files of this project, never ones that look like \
         secrets. It edits files without asking. Commands follow the rules of this project.",
        lines("who").join(", "),
        dollars(p["limit"].as_f64().unwrap_or_default())
    );
    col()
        .gap(px(6.))
        .child(wrapped(text(&p["goal"]).to_owned(), FG))
        .child(part("It is done when"))
        .children(checks)
        .when(!avoid.is_empty(), |d| d.child(part("It leaves alone")))
        .children(avoid.into_iter().map(|a| wrapped(a, SOFT)))
        .child(part("What you allow"))
        .child(wrapped(bounds, SOFT))
}

#[cfg(test)]
#[path = "consult_tests.rs"]
mod tests;
