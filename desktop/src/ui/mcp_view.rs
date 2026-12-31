//! MCP servers in the app: their part of the Add-ons page, and the cards for what they ask during a chat.
use super::{
    addons_view::{DIM, press, wrapped},
    pages::{card_foot, card_rows, line_card, line_name, section_title},
    shell::*,
    *,
};
use basalt_desktop::approvals::reason_key;
use basalt_desktop::mcp::{PASTE, arguments, tokens};

pub(super) const AMBER: u32 = 0xd9a35a;

pub(super) fn mono(words: impl Into<SharedString>, color: u32) -> Div {
    label(words, 12.5, color).font_family("Geist Mono").line_height(px(19.))
}
pub(super) fn small(cx: &Cx, id: String, title: &'static str, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    press(cx, id, compact_button(title, false), f).flex_none()
}
/// The command a server is started with, and the names of the settings it gets.
fn runs(server: &V) -> Div {
    let given = list(&server["given"]).iter().map(text).collect::<Vec<_>>().join(", ");
    col()
        .min_w_0()
        .child(mono(text(&server["runs"]).to_owned(), DIM))
        .when(!given.is_empty(), |d| d.child(wrapped(format!("With {given}"), DIM)))
}

/// What a server has, in a few words; empty when it has nothing.
pub(super) fn offers(server: &V) -> String {
    let kinds = [("tools", "tool"), ("skills", "skill"), ("prompts", "command")];
    let counts = kinds.map(|(k, one)| (list(&server[k]).len(), one)).into_iter().filter(|(n, _)| *n > 0);
    counts.map(|(n, one)| format!("{n} {one}{}", if n == 1 { "" } else { "s" })).collect::<Vec<_>>().join(", ")
}

/// A skill or a prompt of a server, which the user starts with a slash.
pub(super) fn started_by_name(x: &V, kind: &'static str) -> Div {
    let words = col()
        .flex_1()
        .min_w_0()
        .child(mono(format!("/{}", text(&x["name"])), FG).truncate())
        .child(wrapped(text(&x["description"]).to_owned(), SOFT).line_clamp(2));
    row().w_full().pl(px(14.)).gap(px(16.)).child(words).child(label(kind, 13., DIM).flex_none())
}

/// A tool, with whether it runs without asking; `allow` gets its name and what to change that to.
pub(super) fn tool_row(tool: &V, of: &str, cx: &Cx, allow: impl Fn(&mut State, &str, bool) + 'static) -> Div {
    let (name, allowed) = (text(&tool["name"]).to_owned(), tool["allowed"] == true);
    let words = col()
        .flex_1()
        .min_w_0()
        .child(label(text(&tool["title"]).to_owned(), 14., FG).truncate())
        .child(wrapped(text(&tool["description"]).to_owned(), SOFT).line_clamp(2));
    let title = if allowed { "Runs without asking" } else { "Asks first" };
    let button = small(cx, format!("{of}-allow-{name}"), title, move |s| allow(s, &name, !allowed));
    row().w_full().pl(px(14.)).gap(px(16.)).child(words).child(button)
}

impl Desktop {
    /// Open the page of a sign-in, and look at everything again while the page shows a server, a plugin or a
    /// sign-in that starts or waits.
    pub(super) fn sync_mcp(&mut self, w: &mut Window, cx: &mut Cx) {
        for url in [self.s.mcp.visit.take(), self.s.consult.visit.take()].into_iter().flatten() {
            cx.open_url(&url);
        }
        let waits = self.s.mcp.starting() || self.s.plugins.starting() || self.s.consult.signing();
        if self.s.page != Page::Addons || !waits {
            self.mcp_clock = None;
        } else if self.host.is_some() && self.mcp_clock.is_none() {
            self.mcp_clock = Some(cx.spawn_in(w, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                let _ = this.update_in(cx, |ui, w, cx| {
                    ui.mcp_clock = None;
                    ui.s.refresh_mcp();
                    ui.s.refresh_plugins();
                    ui.s.refresh_consult(|_| {});
                    ui.sync(w, cx)
                });
            }));
        }
    }

    pub(super) fn mcp_servers(&self, cx: &Cx) -> Div {
        let m = &self.s.mcp;
        let hint = "MCP servers give your models more tools. One that is a program runs on this computer with your \
                    rights, and one on the web gets what your models send it, so switch on only what you trust. \
                    The tools ask you before they run.";
        let mut out = col().gap(px(12.)).child(section_title("MCP servers")).child(wrapped(hint, DIM));
        if !m.problem.is_empty() {
            out = out.child(wrapped(m.problem.clone(), RED).measure("mcp-problem", cx));
        }
        let mut rows: Vec<Div> = list(&m.view["servers"]).iter().map(|s| self.mcp_row(s, cx)).collect();
        if rows.is_empty() {
            rows.push(line_card().child(wrapped("There are none yet. Paste one below.", SOFT)));
        }
        let field = row().flex_1().min_w_0().px(px(10.)).py(px(5.)).rounded(px(7.)).bg(rgb(HOVER));
        let add = if m.busy {
            label("Working…", 14., SOFT).flex_none()
        } else {
            div().child(small(cx, "mcp-add".into(), "Add", State::add_mcp))
        };
        let foot = card_foot().min_h(px(62.)).child(field.child(self.inputs[PASTE].clone())).child(add);
        out = out.child(card_rows(rows).rounded_b(px(0.)).measure("mcp-servers", cx)).child(foot.mt(px(-12.))).child(
            wrapped(
                "Paste its web address, the command that starts it, or the JSON its page shows for other apps.",
                DIM,
            ),
        );
        let cost = m.tokens();
        if cost > 0 {
            let cost = format!("The servers that are on take about {cost} tokens of every chat.");
            out = out.child(wrapped(cost, DIM).measure("mcp-cost", cx));
        }
        let offered = list(&m.view["offered"]);
        if !offered.is_empty() {
            let found = offered.iter().enumerate().map(|(i, o)| {
                let (name, from) = (text(&o["name"]).to_owned(), text(&o["from"]).to_owned());
                let words = col().flex_1().min_w_0().child(line_name(name.clone())).child(runs(o));
                let words = words.child(wrapped(format!("From {from}"), DIM).truncate());
                let add = small(cx, format!("mcp-take-{i}"), "Add", move |s| s.take_mcp(&name, &from));
                line_card().child(words).when(!m.busy, |d| d.child(add))
            });
            let title = label("Set up in your other apps", 14., SOFT).mt(px(6.));
            out = out.child(title).child(card_rows(found.collect()).measure("mcp-offered", cx));
        }
        out
    }

    fn mcp_row(&self, server: &V, cx: &Cx) -> Div {
        let name = text(&server["name"]).to_owned();
        let (on, busy, open) = (server["on"] == true, self.s.mcp.busy, self.s.mcp.open == name);
        let (tools, count) = (list(&server["tools"]), offers(server));
        let state = match text(&server["state"]) {
            _ if !on => wrapped("Off", DIM),
            "failed" => wrapped(text(&server["error"]).to_owned(), RED),
            "starting" => wrapped("Starting…", AMBER),
            "sign_in" => wrapped(text(&server["error"]).to_owned(), AMBER),
            "signing" => wrapped(
                "Finish in your browser. If it ends at a page that does not load, paste that page's address below.",
                AMBER,
            ),
            "off" if count.is_empty() => wrapped("Starts with your next message", SOFT),
            _ if count.is_empty() => wrapped("It offers nothing Basalt can use", SOFT),
            _ => wrapped(format!("{count}, about {} tokens of every chat", tokens(server)), SOFT),
        };
        let words = col().flex_1().min_w_0().child(line_name(name.clone())).child(state).child(runs(server));
        let of = |f: fn(&mut State, &str)| {
            let name = name.clone();
            move |s: &mut State| f(s, &name)
        };
        let id = |what: &str| format!("mcp-{what}-{name}");
        let switch = {
            let name = name.clone();
            press(cx, id("switch"), div().child(toggle_switch(on, busy)), move |s| s.switch_mcp(&name, !on))
        };
        let buttons = row()
            .flex_none()
            .gap(px(8.))
            .when(on && !busy && server["state"] == "failed", |d| {
                d.child(small(cx, id("start"), "Try again", of(State::start_mcp)))
            })
            .when(on && !busy && server["state"] == "sign_in", |d| {
                d.child(small(cx, id("sign-in"), "Sign in", of(State::sign_in_mcp)))
            })
            .when(!busy && server["state"] == "signing", |d| {
                d.child(small(cx, id("sign-in"), "Open again", of(State::sign_in_mcp))).child(small(
                    cx,
                    id("leave"),
                    "Cancel",
                    of(State::leave_mcp),
                ))
            })
            .when(!busy && server["signed_in"] == true && server["state"] != "signing", |d| {
                d.child(small(cx, id("sign-out"), "Sign out", of(State::sign_out_mcp)))
            })
            .when(!count.is_empty(), |d| {
                d.child(small(cx, id("tools"), if open { "Hide" } else { "Show" }, of(State::show_mcp)))
            })
            .when(!on && !busy, |d| d.child(small(cx, id("remove"), "Remove", of(State::remove_mcp))))
            .child(switch.flex_none());
        let head = row().w_full().items_start().gap(px(16.)).child(words).child(buttons);
        let shown = tools.iter().filter(|_| open).map(|t| {
            let name = name.clone();
            tool_row(t, "mcp", cx, move |s, tool, on| s.allow_mcp(&name, tool, on))
        });
        let more = [("skills", "Skill"), ("prompts", "Command")].into_iter().filter(|_| open);
        let more = more.flat_map(|(k, kind)| list(&server[k]).iter().map(move |x| started_by_name(x, kind)));
        let shown = shown.chain(more);
        line_card().child(col().flex_1().min_w_0().gap(px(10.)).child(head).children(shown))
    }

    /// What the card of a call, a web page or a question of a server says; None for a card of another kind.
    pub(super) fn mcp_title(p: &V) -> Option<String> {
        let server = text(&p["server"]);
        Some(match text(&p["kind"]) {
            "mcp" => format!("Wants to use {} from {server}", text(&p["tool"])),
            "question" => format!("{server} asks you"),
            "web" => format!("Wants to read a page of {}", text(&p["site"])),
            "visit" => format!("{server} wants you to open a page"),
            _ => return consult_view::title(p),
        })
    }

    /// The card's middle and buttons for them.
    pub(super) fn mcp_card(&self, p: &V, cx: &Cx) -> Div {
        if consult_view::title(p).is_some() {
            return self.consult_card(p, cx);
        }
        let a = &self.s.chat.approval;
        let id = text(&p["id"]).to_owned();
        let to = |f: fn(&mut State, &str)| {
            let id = id.clone();
            move |s: &mut State| f(s, &id)
        };
        let buttons = row().gap(px(6.)).flex_wrap();
        let said = |k: &str, color| wrapped(text(&p[k]).to_owned(), color);
        let shows = |k: &str| !text(&p[k]).is_empty();
        let (body, buttons) = match text(&p["kind"]) {
            "mcp" => {
                let lines = arguments(&p["args"]);
                let lines = if lines.is_empty() { "It sends nothing along.".into() } else { lines };
                let allow = button(cx, "Allow once", to(State::allow_once));
                let buttons = buttons
                    .child(allow)
                    .when(p["always"] == true, |d| d.child(button(cx, "Allow always", to(State::allow_always))))
                    .when(!a.denying, |d| d.child(button(cx, "Deny", to(|s, id| s.begin_denial(false, id)))));
                (col().child(mono(lines, SOFT)), buttons)
            }
            "web" => {
                let buttons = buttons
                    .child(button(cx, "Allow once", to(State::allow_once)))
                    .child(button(cx, "Always allow this site", to(State::allow_always)))
                    .when(!a.denying, |d| d.child(button(cx, "Deny", to(|s, id| s.begin_denial(false, id)))));
                (col().child(mono(text(&p["url"]).to_owned(), SOFT)), buttons)
            }
            "visit" => {
                let url = text(&p["url"]).to_owned();
                let id = id.clone();
                let open = control("", "Open the page").border_1().border_color(rgb(0x333539)).id("mcp-visit");
                let open = open.cursor_pointer().debug_selector(|| "mcp-visit".into()).on_click(cx.listener(
                    move |ui, _, w, cx| {
                        cx.open_url(&url);
                        ui.s.allow_once(&id);
                        ui.sync(w, cx);
                    },
                ));
                let body = col().gap(px(6.)).child(said("message", FG)).child(mono(text(&p["url"]).to_owned(), SOFT));
                (body, buttons.child(open).child(button(cx, "Not now", to(State::refuse))))
            }
            _ => {
                let mut body = col().gap(px(6.)).child(said("message", FG));
                if let (Some(at), Some(all)) = (p["step"][0].as_u64(), p["step"][1].as_u64())
                    && all > 1
                {
                    body = body.child(wrapped(format!("Question {at} of {all}"), DIM));
                }
                body = body
                    .when(shows("field"), |d| d.child(label(text(&p["field"]).to_owned(), 14., FG)))
                    .when(shows("about"), |d| d.child(said("about", SOFT)))
                    .when(shows("problem"), |d| d.child(said("problem", RED).measure("mcp-answer-problem", cx)));
                let options = list(&p["options"]);
                let several = p["several"] == true;
                let mut buttons = buttons;
                if p["confirm"] == true {
                    buttons = buttons.child(button(cx, "Yes", to(State::allow_once)));
                } else if options.is_empty() || several {
                    if several {
                        let all = options.iter().map(text).collect::<Vec<_>>().join(", ");
                        body = body.child(wrapped(format!("Any of these, with commas between: {all}"), SOFT));
                    }
                    body = body.child(self.field(reason_key(false)));
                    buttons = buttons.child(button(cx, "Send", to(State::answer_written)));
                } else {
                    buttons = buttons.children(options.iter().enumerate().map(|(i, o)| {
                        let (id, said) = (id.clone(), text(o).to_owned());
                        let face = control("", said.clone()).border_1().border_color(rgb(0x333539));
                        press(cx, format!("mcp-option-{i}"), face, move |s| s.answer_server(&id, &said))
                    }));
                }
                let skip = p["optional"] == true;
                let buttons = buttons
                    .when(skip, |d| d.child(button(cx, "Skip", to(|s, id| s.answer_server(id, "")))))
                    .child(button(cx, "Do not answer", to(State::refuse)));
                (body, buttons)
            }
        };
        let body = scroll("mcp-card").flex_initial().max_h(px(240.)).child(body);
        let out = col().gap(px(8.)).child(body);
        if a.sending {
            return out.child(label("Sending decision", 14., SOFT));
        }
        out.child(buttons).when(a.denying, |d| {
            let deny = button(cx, "Deny", to(State::refuse));
            d.child(row().gap(px(6.)).child(self.field(reason_key(false))).child(deny))
        })
    }
}

#[cfg(test)]
#[path = "mcp_tests.rs"]
mod tests;
