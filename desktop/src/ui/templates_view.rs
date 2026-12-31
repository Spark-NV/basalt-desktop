//! The chat templates part of the Add-ons page, and the choice of one in the message box's "+" menu.
use super::{
    addons_view::{DIM, press, wrapped},
    mcp_view::small,
    pages::{card_foot, card_rows, line_card, line_name, section_title},
    shell::*,
    *,
};
use basalt_desktop::templates::{OWN, SOURCE};

/// A template's name as the user reads it.
pub(super) fn template_title(name: &str) -> &str {
    if name == OWN { "Default" } else { name }
}

impl Desktop {
    pub(super) fn templates(&self, cx: &Cx) -> Div {
        let t = &self.s.templates;
        let hint = "A chat template turns a chat into the text a model reads. Some add instructions of their own. The \
                    choice counts for new messages of this app, and Code Bench can compare them.";
        let mut out = col().gap(px(12.)).child(section_title("Chat templates")).child(wrapped(hint, DIM));
        if !t.problem.is_empty() {
            out = out.child(wrapped(t.problem.clone(), RED).measure("template-problem", cx));
        }
        let models = self.s.template_models();
        if models.is_empty() {
            let why = "Start the engine to see and add chat templates.";
            return out.child(card_rows(vec![line_card().child(wrapped(why, SOFT))]));
        }
        let rows = models.iter().map(|m| self.template_row(m, cx)).collect();
        let field = row().flex_1().min_w_0().px(px(10.)).py(px(5.)).rounded(px(7.)).bg(rgb(HOVER));
        let add = match t.busy {
            Some(doing) => label(format!("{doing}…"), 14., SOFT).flex_none(),
            None => div().child(small(cx, "template-add".into(), "Add", State::add_template)),
        };
        let line = row().w_full().gap(px(12.)).child(field.child(self.inputs[SOURCE].clone())).child(add);
        let target = self.s.template_target().map(|m| text(&m["id"]));
        let targets = models.iter().filter(|_| models.len() > 1).map(|m| {
            let id = text(&m["id"]).to_owned();
            let on = target == Some(id.as_str());
            chip(cx, format!("template-for-{id}"), id.clone(), on, move |s| s.templates.target = id.clone())
        });
        let targets = row().flex_wrap().gap(px(2.)).child(label("Add for", 13., DIM).mr(px(6.))).children(targets);
        let foot = card_foot().flex_col().items_stretch().gap(px(8.)).py(px(12.));
        let about = "A template has to be made for the model it is added to. Another one makes it answer nonsense.";
        out.child(card_rows(rows).rounded_b(px(0.)).measure("templates", cx))
            .child(foot.when(models.len() > 1, |d| d.child(targets)).child(line).mt(px(-12.)))
            .child(wrapped(about, DIM))
    }

    fn template_row(&self, m: &V, cx: &Cx) -> Div {
        let model = text(&m["id"]).to_owned();
        let dialect = text(&m["chat_templates"]["dialect"]).to_owned();
        let now = self.s.template_of(&model);
        let names = self.s.templates_of(&model);
        let mut card = line_card().flex_col().items_stretch().gap(px(8.)).child(line_name(model.clone()));
        if names.is_empty() {
            card = card.child(wrapped("Only its own template so far.", SOFT));
        } else {
            let choices = names.iter().map(|name| {
                let (model, name) = (model.clone(), (*name).to_owned());
                let title = template_title(&name).to_owned();
                chip(cx, format!("template-{model}-{name}"), title, name == now, move |s| {
                    s.choose_template(&model, &name)
                })
            });
            card = card.child(row().flex_wrap().gap(px(2.)).children(choices));
        }
        for (name, why) in m["chat_templates"]["broken"].as_object().into_iter().flatten() {
            card = card.child(wrapped(format!("{name}: {}", text(why)), RED));
        }
        // the one in use, and those that do not work, can be thrown away
        let broken = m["chat_templates"]["broken"].as_object().into_iter().flat_map(|b| b.keys().map(String::as_str));
        let gone = names.into_iter().filter(|n| *n == now && *n != OWN).chain(broken).map(|name| {
            let (dialect, name) = (dialect.clone(), name.to_owned());
            let title = format!("Remove {name}");
            press(cx, format!("template-remove-{model}-{name}"), compact_button(title, false), move |s| {
                s.remove_template(&dialect, &name)
            })
        });
        let gone: Vec<_> = gone.collect();
        let free = self.s.templates.busy.is_none() && !gone.is_empty();
        card.when(free, |d| d.child(row().flex_wrap().gap(px(8.)).children(gone)))
    }

    /// The templates of the chat's model, for the "+" menu. None when it has only its own.
    pub(super) fn template_menu(&self, cx: &Cx) -> Option<Div> {
        let model = self.s.chat_model().to_owned();
        let names = self.s.templates_of(&model);
        if names.is_empty() {
            return None;
        }
        let now = self.s.template_of(&model);
        let rows = names.iter().enumerate().map(|(i, name)| {
            let (model, name) = (model.clone(), (*name).to_owned());
            let mark = if name == now { icon("check").text_color(rgb(ACCENT)) } else { icon("doc") };
            let key = format!("plus-template-{i}");
            let title = label(template_title(&name).to_owned(), 14., FG).truncate();
            action(
                cx,
                SharedString::from(key.clone()),
                super::composer_view::plus_row(cx, &key, mark, title),
                move |s| {
                    s.choose_template(&model, &name);
                    s.modal = None;
                    s.focus = Some("message");
                },
            )
            .debug_selector(move || key.clone())
        });
        let head = label("Chat template", 13., DIM).px(px(9.)).pt(px(8.)).pb(px(2.));
        Some(col().gap(px(2.)).child(head).children(rows))
    }
}

#[cfg(test)]
#[path = "templates_tests.rs"]
mod tests;
