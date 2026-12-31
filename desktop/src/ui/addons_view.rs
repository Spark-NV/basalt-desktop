//! The Add-ons page: the skills found on this computer with their switches, and the places the user added.
use super::{
    pages::{card_foot, card_rows, line_card, line_name, line_text, section_title},
    shell::*,
    *,
};
use basalt_desktop::addons::{Group, SOURCE};

pub(super) const DIM: u32 = 0x84878e;

/// A button or switch of this page, found by its name in tests.
pub(super) fn press(cx: &Cx, id: String, face: Div, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    let id = SharedString::from(id);
    action(cx, id.clone(), face, f).debug_selector(move || id.to_string())
}
pub(super) fn wrapped(words: impl Into<SharedString>, color: u32) -> Div {
    label(words, 13., color).line_height(px(20.))
}

impl Desktop {
    pub(super) fn addons_page(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let a = &s.addons;
        let pad = if workspace_width(s, window) < 680. { 16. } else { 32. };
        let title = label("Add-ons", 30., FG).font_family("BasaltSemibold").line_height(px(37.));
        let about =
            "Skills, MCP servers, plugins and web pages let your models do more. What is on works in every chat.";
        let mut contents = col()
            .w_full()
            .max_w(px(936.))
            .flex_none()
            .gap(px(22.))
            .child(col().gap(px(4.)).child(title.measure("page-title", cx)).child(label(about, 14., SOFT)));
        if !a.problem.is_empty() {
            contents = contents.child(label(a.problem.clone(), 14., RED).measure("addons-problem", cx));
        }
        if !a.view.is_null() {
            contents = contents.child(self.skills(cx)).child(self.skill_places(cx));
        } else if a.problem.is_empty() {
            contents = contents.child(label("Looking for skills…", 14., SOFT));
        }
        contents = contents.child(self.mcp_servers(cx)).child(self.plugins(cx));
        contents = contents.child(self.templates(cx)).child(self.consult_section(cx));
        if !a.view.is_null() {
            contents = contents.child(self.web_pages(cx));
        }
        col()
            .relative()
            .overflow_hidden()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(scroll("Add-ons page").items_center().px(px(pad)).pt(px(26.)).pb(px(34.)).child(contents))
    }

    fn skills(&self, cx: &Cx) -> Div {
        let a = &self.s.addons;
        let hint =
            "A model loads a skill by itself when your question calls for it. To start one yourself, type / in a chat.";
        let mut out = col().gap(px(12.)).child(section_title("Skills")).child(wrapped(hint, DIM));
        let groups = a.groups();
        if groups.is_empty() {
            let own = format!(
                "There are no skills on this computer yet. Put one in {}, or add a place below.",
                text(&a.view["own"])
            );
            return out.child(label(own, 14., SOFT).line_height(px(21.)).measure("no-skills", cx));
        }
        for Group { project, skills } in groups {
            if let Some(p) = project {
                out = out.child(label(format!("Only in the project {p}"), 14., SOFT).mt(px(6.)));
            }
            out = out.child(card_rows(skills.into_iter().map(|k| self.skill_row(k, cx)).collect()));
        }
        let tokens = a.listed_tokens();
        if tokens > 0 {
            let cost = format!("The skills that are on take about {tokens} tokens of every chat.");
            out = out.child(wrapped(cost, DIM).measure("skills-cost", cx));
        }
        out
    }

    fn skill_row(&self, k: &V, cx: &Cx) -> Div {
        let path = text(&k["path"]).to_owned();
        let on = k["on"] == true;
        let saving = self.s.addons.saving.contains(&path);
        let about = match text(&k["description"]) {
            "" => "It has no description, so only you can start it.",
            words => words,
        };
        let by_hand = k["offered"] != true && !text(&k["description"]).is_empty();
        let words = col()
            .flex_1()
            .min_w_0()
            .child(line_name(text(&k["name"]).to_owned()))
            .child(wrapped(about.to_owned(), SOFT).line_clamp(2))
            .when(by_hand, |d| d.child(wrapped("Only you can start it.", DIM)))
            .child(wrapped(path.clone(), DIM).truncate());
        let face = row().flex_1().min_w_0().gap(px(16.)).child(words).child(toggle_switch(on, saving));
        let id = format!("skill-{}", text(&k["id"]));
        line_card().child(press(cx, id, face, move |s| s.switch_skill(&path, !on)).flex_1().min_w_0())
    }

    fn web_pages(&self, cx: &Cx) -> Div {
        let a = &self.s.addons;
        let (web, busy) = (&a.view["web"], a.busy.is_some());
        let on = web["on"] == true;
        let hint = "A model can open the addresses you give it and follow their links. It does not search the web. It \
                    asks you before it reads a new site.";
        let words = line_text("Let models read web pages", "Not while the internet is blocked");
        let face = row().flex_1().min_w_0().gap(px(16.)).child(words.flex_1()).child(toggle_switch(on, busy));
        let switch = press(cx, "web-switch".into(), face, move |s| s.switch_web(!on));
        let mut rows = vec![line_card().child(switch.flex_1().min_w_0())];
        rows.extend(list(&web["sites"]).iter().filter(|_| on).map(|site| {
            let site = text(site).to_owned();
            let words = line_text(site.clone(), "Read without asking");
            let id = format!("web-forget-{site}");
            let ask = press(cx, id, compact_button("Ask again", false), move |s| s.forget_site(&site)).flex_none();
            line_card().child(words).when(!busy, |d| d.child(ask))
        }));
        col().gap(px(12.)).child(section_title("Web pages")).child(wrapped(hint, DIM)).child(card_rows(rows))
    }

    fn skill_places(&self, cx: &Cx) -> Div {
        let a = &self.s.addons;
        let sources = list(&a.view["sources"]);
        let web = sources.iter().any(|x| x["web"] == true);
        let button = |id: &str, title, f: Box<dyn Fn(&mut State)>| {
            press(cx, id.to_owned(), compact_button(title, false), f).flex_none()
        };
        let head =
            row().min_h(px(32.)).child(section_title("More places").flex_1()).when(web && a.busy.is_none(), |d| {
                d.child(button("skills-refresh", "Check for updates", Box::new(State::refresh_skills)))
            });
        let mut rows: Vec<Div> = sources
            .iter()
            .map(|x| {
                let source = text(&x["source"]).to_owned();
                let n = number(&x["skills"]) as u64;
                let count = format!("{n} skill{}", if n == 1 { "" } else { "s" });
                let remove = button(&format!("remove-{source}"), "Remove", {
                    let source = source.clone();
                    Box::new(move |s| s.remove_skill_source(&source))
                });
                line_card().child(line_text(source, count)).when(a.busy.is_none(), |d| d.child(remove))
            })
            .collect();
        let field = row().flex_1().min_w_0().h(px(34.)).px(px(10.)).rounded(px(7.)).bg(rgb(HOVER));
        let add = match a.busy {
            Some(doing) => label(format!("{doing}…"), 14., SOFT).flex_none(),
            None => div().child(button("skills-add", "Add", Box::new(State::add_skill_source))),
        };
        let foot = card_foot().min_h(px(62.)).child(field.child(self.inputs[SOURCE].clone())).child(add);
        if rows.is_empty() {
            rows.push(line_card().child(wrapped(
                "Basalt finds skills made for Claude Code, opencode and other agents by itself.",
                SOFT,
            )));
        }
        col()
            .gap(px(12.))
            .child(head)
            .child(card_rows(rows).rounded_b(px(0.)).measure("skill-places", cx))
            .child(foot.mt(px(-12.)))
    }
}

#[cfg(test)]
#[path = "addons_tests.rs"]
mod tests;
