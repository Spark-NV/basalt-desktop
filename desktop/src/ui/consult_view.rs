//! Consult on the Add-ons page, and the cards that ask before anything is sent.
use super::{
    addons_view::{DIM, press, wrapped},
    consult_popup::choice,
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
/// The ways to leave the choice of a provider to OpenRouter.
const WAYS: [(&str, &str, &str); 3] = [
    (
        "automatic",
        "Automatic",
        "OpenRouter weighs price, speed and failures, and takes another provider when one fails.",
    ),
    ("cheapest", "Cheapest", "The lowest price first, and the next one when it fails."),
    ("fastest", "Fastest", "The one that writes fastest now. The price shown is that of the dearest it can be."),
];
/// Who runs a model.
fn runs(m: &V) -> String {
    match m["through"].as_str() {
        Some(name) => format!("Only {name}"),
        None => WAYS.iter().find(|w| m["via"] == w.0).map_or("Automatic", |w| w.1).into(),
    }
}
/// A reasoning level in words.
fn effort(level: &str) -> String {
    match level {
        "xhigh" => "Extra high".into(),
        level => level[..1].to_uppercase() + &level[1..],
    }
}
/// What there is to know about a provider, in one line.
fn offer(p: &V) -> String {
    let million = |k: &str| p[k].as_f64().unwrap_or_default() * 1e6;
    let mut out = vec![];
    if p["up"] == false {
        out.push("not answering now".into());
    }
    out.extend(p["speed"].as_f64().map(|s| format!("{s:.0} tokens/s")));
    out.extend(p["precision"].as_str().map(str::to_owned));
    out.push(format!("${:.2} / ${:.2}", million("read"), million("write")));
    out.join(" · ")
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
        let paid = list(&c.view["models"]).iter().filter(|m| !on_plan(text(&m["id"])));
        rows.extend(paid.map(|m| self.consult_model(m, cx)));
        if c.connected() {
            rows.push(self.consult_search(cx));
        }
        out = out.child(card_rows(rows).measure("consult-models", cx));
        if c.connected() {
            out = out.child(self.consult_limits_card(cx)).child(self.consult_roles(cx));
        }
        out
    }

    /// One model of OpenRouter that is on the list, and who runs it.
    fn consult_model(&self, m: &V, cx: &Cx) -> Div {
        let id = text(&m["id"]).to_owned();
        let open = self.s.consult.routing.as_deref() == Some(id.as_str());
        let words = line_text(text(&m["name"]).to_owned(), format!("{} · {}", runs(m), price(m)));
        let (of, drop) = (id.clone(), id.clone());
        let word = if open { "Done" } else { "Provider" };
        let route = small(cx, format!("consult-via-{id}"), word, move |s| s.route_consult_model(&of));
        let remove = small(cx, format!("consult-drop-{id}"), "Remove", move |s| s.pick_consult_model(&drop, false));
        let line = row().w_full().gap(px(12.)).child(words).child(route).child(remove);
        let body = col().flex_1().min_w_0().gap(px(10.)).child(line);
        line_card().child(body.when(open, |d| d.child(self.consult_providers(&id, &m["via"], cx))))
    }

    fn consult_providers(&self, id: &str, via: &V, cx: &Cx) -> Div {
        let c = &self.s.consult;
        let pick = |name: String, face: Div, way: V| {
            let of = id.to_owned();
            press(cx, format!("consult-by-{name}"), face, move |s| s.choose_consult_provider(&of, way.clone()))
        };
        let ways = WAYS.map(|(way, name, _)| pick(way.into(), choice(name, *via == way), json!(way)));
        let about = WAYS
            .iter()
            .find(|w| *via == w.0)
            .map_or("Only the provider you picked. When it is down, the model gives no answer.", |w| w.2);
        let out = col().w_full().gap(px(8.)).child(row().flex_wrap().gap(px(6.)).children(ways));
        let out = out.child(wrapped(about, DIM));
        if c.offers.is_null() {
            return out.child(wrapped("Looking up its providers…", SOFT));
        }
        let offers = list(&c.offers).iter().map(|p| {
            let tag = text(&p["tag"]);
            let on = via["only"] == tag;
            let name = label(text(&p["name"]).to_owned(), 14., if on { FG } else { SOFT });
            let name = row().flex_1().min_w_0().gap(px(8.)).child(name.min_w_0().truncate());
            let name = name.when(on, |d| d.child(icon("check").size(px(12.)).flex_none().text_color(rgb(ACCENT))));
            let face = row().w_full().h(px(32.)).px(px(10.)).gap(px(12.)).rounded(px(7.));
            let face = face.hover(|d| d.bg(rgb(HOVER))).child(name);
            let face = face.child(label(offer(p), 13., DIM).flex_none());
            pick(tag.to_owned(), face, json!({"only": tag})).flex_none()
        });
        let offers = scroll("consult-offers").flex_initial().max_h(px(260.)).children(offers);
        out.child(col().w_full().child(offers).measure("consult-offers", cx)).child(wrapped(
            "The cheapest comes first, with its price in and out for a million tokens. A number such as fp8 or int4 \
             says how far it compresses the model: a lower one can answer a little worse. While Private providers \
             only is on, one that keeps what is sent gives no answer.",
            DIM,
        ))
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
        let line = row().w_full().gap(px(12.)).child(words).child(buttons);
        let on = account["on"] == true && !c.signing();
        let body = col().flex_1().min_w_0().gap(px(10.)).child(line);
        line_card().child(body.when(on, |d| d.child(self.plan_models(cx))))
    }

    /// The models of the plan, to be ticked.
    fn plan_models(&self, cx: &Cx) -> Div {
        let c = &self.s.consult;
        let models = c.plan_models();
        if models.is_empty() {
            let words =
                if c.loading() { "Looking up its models…" } else { "ChatGPT names no models for this account." };
            return wrapped(words, SOFT);
        }
        let models = models.into_iter().map(|(m, on)| {
            let id = text(&m["id"]).to_owned();
            let name = text(&m["name"]);
            let face = choice(name.strip_prefix("ChatGPT: ").unwrap_or(name).to_owned(), on);
            press(cx, format!("consult-plan-{id}"), face, move |s| s.pick_consult_model(&id, !on))
        });
        let hint = wrapped("Press the models you want to ask. The framed ones are on your list.", SOFT);
        let picked = list(&c.view["models"]).iter().filter(|m| !list(&m["efforts"]).is_empty());
        let models = col().w_full().gap(px(8.)).child(hint).child(row().flex_wrap().gap(px(6.)).children(models));
        models.children(picked.map(|m| self.plan_effort(m, cx)))
    }

    /// How hard a model of the plan thinks.
    fn plan_effort(&self, m: &V, cx: &Cx) -> Div {
        let id = text(&m["id"]);
        let usual = match text(&m["usual_effort"]) {
            "" => "Default".into(),
            level => format!("Default ({})", effort(level).to_lowercase()),
        };
        let levels = list(&m["efforts"]).iter().map(|e| (text(e), effort(text(e))));
        let levels = [("", usual)].into_iter().chain(levels).map(|(level, name)| {
            let (of, to) = (id.to_owned(), level.to_owned());
            let face = choice(name, text(&m["effort"]) == level);
            press(cx, format!("consult-think-{id}-{level}"), face, move |s| s.choose_consult_effort(&of, &to))
        });
        let name = text(&m["name"]);
        let title = format!("Reasoning of {}", name.strip_prefix("ChatGPT: ").unwrap_or(name));
        col().w_full().gap(px(6.)).child(wrapped(title, SOFT)).child(row().flex_wrap().gap(px(6.)).children(levels))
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
        let through = w["through"].as_str().map_or_else(String::new, |p| format!(", run by {p}"));
        let line = format!("{} as {role}{through}, {cost}", text(&w["name"]));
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
