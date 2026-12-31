//! The plugins part of the Add-ons page.
use super::{
    addons_view::{DIM, press, wrapped},
    mcp_view::{AMBER, mono, offers, small, started_by_name, tool_row},
    pages::{card_foot, card_rows, line_card, line_name, section_title},
    shell::*,
    *,
};
use basalt_desktop::mcp::tokens;
use basalt_desktop::plugins::PASTE;

/// What a hook of a plugin does, in the user's words.
fn does(hook: &str) -> &'static str {
    match hook {
        "tool.execute.before" => "change or refuse tool calls",
        "tool.execute.after" => "change what tools answer",
        "session.context" => "change what is sent to the model",
        "session.prompt" => "change your messages",
        "shell.create.before" => "add settings to commands",
        _ => "",
    }
}

/// `a`, `a and b`, `a, b and c`.
fn joined(all: &[&str]) -> String {
    match all {
        [] => String::new(),
        [one] => (*one).into(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

impl Desktop {
    pub(super) fn plugins(&self, cx: &Cx) -> Div {
        let m = &self.s.plugins;
        let hint = "Plugins made for opencode. A plugin is a program that runs on this computer with your rights. It can \
                    read your files and see and change your chats without asking, so switch on only what you trust. \
                    They need Node.js.";
        let mut out = col().gap(px(12.)).child(section_title("Plugins")).child(wrapped(hint, DIM));
        if !m.problem.is_empty() {
            out = out.child(wrapped(m.problem.clone(), RED).measure("plugin-problem", cx));
        }
        let mut rows: Vec<Div> = list(&m.view["plugins"]).iter().map(|p| self.plugin_row(p, cx)).collect();
        if rows.is_empty() {
            rows.push(line_card().child(wrapped("There are none yet. Add one below.", SOFT)));
        }
        let field = row().flex_1().min_w_0().px(px(10.)).py(px(5.)).rounded(px(7.)).bg(rgb(HOVER));
        let add = if m.busy {
            label("Working…", 14., SOFT).flex_none()
        } else {
            div().child(small(cx, "plugin-add".into(), "Add", State::add_plugin))
        };
        let foot = card_foot().min_h(px(62.)).child(field.child(self.inputs[PASTE].clone())).child(add);
        let about =
            "Write the name of its npm package, which is then downloaded, or the full path of its folder or file.";
        out = out
            .child(card_rows(rows).rounded_b(px(0.)).measure("plugins", cx))
            .child(foot.mt(px(-12.)))
            .child(wrapped(about, DIM));
        let cost = m.tokens();
        if cost > 0 {
            let cost = format!("The plugins that are on take about {cost} tokens of every chat.");
            out = out.child(wrapped(cost, DIM).measure("plugin-cost", cx));
        }
        let offered = list(&m.view["offered"]);
        if !offered.is_empty() {
            let found = offered.iter().enumerate().map(|(i, o)| {
                let (target, from) = (text(&o["target"]).to_owned(), text(&o["from"]).to_owned());
                let words = col().flex_1().min_w_0().child(line_name(target.clone()));
                let words = words.child(wrapped(format!("From {from}"), DIM).truncate());
                let add = small(cx, format!("plugin-take-{i}"), "Add", move |s| s.take_plugin(&target, &from));
                line_card().child(words).when(!m.busy, |d| d.child(add))
            });
            let title = label("Set up in opencode", 14., SOFT).mt(px(6.));
            out = out.child(title).child(card_rows(found.collect()).measure("plugins-offered", cx));
        }
        out
    }

    fn plugin_row(&self, plugin: &V, cx: &Cx) -> Div {
        let (target, name) = (text(&plugin["target"]).to_owned(), text(&plugin["name"]).to_owned());
        let (on, busy, open) = (plugin["on"] == true, self.s.plugins.busy, self.s.plugins.open == target);
        let (failed, needs) = (plugin["state"] == "failed", plugin["needs_parts"] == true);
        let mut can: Vec<&str> =
            list(&plugin["hooks"]).iter().map(|h| does(text(h))).filter(|d| !d.is_empty()).collect();
        can.dedup();
        let (count, missing) = (offers(plugin), list(&plugin["missing"]));
        let state = match text(&plugin["state"]) {
            _ if !on => wrapped("Off", DIM),
            "failed" => wrapped(text(&plugin["error"]).to_owned(), RED),
            "starting" => wrapped("Starting…", AMBER),
            "off" if count.is_empty() && can.is_empty() => wrapped("Starts with your next message", SOFT),
            _ if count.is_empty() && can.is_empty() => wrapped("It offers nothing Basalt can use", SOFT),
            _ if count.is_empty() => wrapped("Running", SOFT),
            _ if tokens(plugin) == 0 => wrapped(count.clone(), SOFT),
            _ => wrapped(format!("{count}, about {} tokens of every chat", tokens(plugin)), SOFT),
        };
        let mut words = col().flex_1().min_w_0().child(line_name(name.clone())).child(state);
        if name != target {
            words = words.child(mono(target.clone(), DIM));
        }
        if on && !failed && !can.is_empty() {
            words = words.child(wrapped(format!("It can {}.", joined(&can)), DIM));
        }
        if on && !failed && !missing.is_empty() {
            let missing: Vec<&str> = missing.iter().map(text).collect();
            let missing = format!("Basalt does not have all it wants: {}.", joined(&missing));
            words = words.child(wrapped(missing, AMBER).measure("plugin-missing", cx));
        }
        if on && needs {
            let parts: Vec<&str> = list(&self.s.plugins.view["parts"]).iter().map(text).collect();
            let parts = format!("These are {} from npm, about 140 MB.", joined(&parts));
            words = words.child(wrapped(parts, DIM));
        }
        let of = |f: fn(&mut State, &str)| {
            let target = target.clone();
            move |s: &mut State| f(s, &target)
        };
        let id = |what: &str| format!("plugin-{what}-{name}");
        let switch = {
            let target = target.clone();
            press(cx, id("switch"), div().child(toggle_switch(on, busy)), move |s| s.switch_plugin(&target, !on))
        };
        let buttons = row()
            .flex_none()
            .gap(px(8.))
            .when(on && !busy && needs, |d| d.child(small(cx, id("parts"), "Download them", State::fetch_plugin_parts)))
            .when(on && !busy && failed && !needs, |d| {
                d.child(small(cx, id("start"), "Try again", of(State::start_plugin)))
            })
            .when(!count.is_empty(), |d| {
                d.child(small(cx, id("tools"), if open { "Hide" } else { "Show" }, of(State::show_plugin)))
            })
            .when(!busy && plugin["package"] == true, |d| {
                d.child(small(cx, id("update"), "Update", of(State::update_plugin)))
            })
            .when(!on && !busy, |d| d.child(small(cx, id("remove"), "Remove", of(State::remove_plugin))))
            .child(switch.flex_none());
        let head = row().w_full().items_start().gap(px(16.)).child(words).child(buttons);
        let tools = list(&plugin["tools"]).iter().filter(|_| open).map(|t| {
            let target = target.clone();
            tool_row(t, "plugin", cx, move |s, tool, on| s.allow_plugin(&target, tool, on))
        });
        let more = [("skills", "Skill"), ("prompts", "Command")].into_iter().filter(|_| open);
        let more = more.flat_map(|(k, kind)| list(&plugin[k]).iter().map(move |x| started_by_name(x, kind)));
        let shown = tools.chain(more);
        line_card().child(col().flex_1().min_w_0().gap(px(10.)).child(head).children(shown))
    }
}

#[cfg(test)]
#[path = "plugins_tests.rs"]
mod tests;
