//! The Code Bench page: the running test, the form for a new one, and the tests so far with their reports.
use super::{
    pages::{card_foot, card_rows, line_card, line_detail, line_name, line_text, meter, section_title},
    shell::*,
    *,
};
use basalt_desktop::codebench::{COUNT, COUNTS, by_model, same_run};

const INK: u32 = 0xe9eaec;
const DIM: u32 = 0x84878e;

fn plural(n: u64, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}
fn duration(seconds: f64) -> String {
    let minutes = (seconds / 60.).round() as u64;
    match (seconds, minutes) {
        (s, _) if s < 90. => format!("{s:.0} s"),
        (_, m) if m < 90 => format!("{m} min"),
        (_, m) => format!("{} h {:02} min", m / 60, m % 60),
    }
}
/// A button of this page, found by its name in tests.
fn press(cx: &Cx, id: impl Into<SharedString>, face: Div, f: impl Fn(&mut State) + 'static) -> Stateful<Div> {
    let id = id.into();
    action(cx, id.clone(), face, f).debug_selector(move || id.to_string())
}
/// A setting of the form: its name and explanation, and its choices beside them or, on a narrow page, below.
fn setting(name: &'static str, detail: String, narrow: bool, choices: Div) -> Div {
    let words = col()
        .min_w_0()
        .flex_none()
        .when(!narrow, |d| d.w(px(250.)))
        .child(line_name(name))
        .child(label(detail, 13., SOFT).line_height(px(20.)));
    let choices = choices.flex_wrap().gap(px(4.)).min_w_0();
    if narrow {
        line_card().flex_col().items_start().child(words).child(choices)
    } else {
        line_card().child(words).child(choices.flex_1().justify_end())
    }
}
fn tick(on: bool) -> Div {
    row()
        .flex_none()
        .size(px(18.))
        .justify_center()
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(if on { ACCENT } else { 0x4a4c52 }))
        .when(on, |d| d.child(icon("check").size(px(13.)).text_color(rgb(ACCENT))))
}
/// A model, with how hard it thinks and the chat template it is asked with when that is not its own.
fn run_name(run: &V) -> String {
    let how = [text(&run["effort"]), text(&run["template"])].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>();
    if how.is_empty() {
        return text(&run["model"]).to_owned();
    }
    format!("{} ({})", text(&run["model"]), how.join(", "))
}
/// "2 of 3 solved": what a run has so far.
fn score(run: &V) -> String {
    let judged = (number(&run["done"]) - number(&run["broke"])).max(0.);
    if judged < 1. { String::new() } else { format!("{} of {judged} solved", number(&run["passed"])) }
}

/// Whether a report has anything to show. A stopped test has one of what it got to.
fn has_results(test: &V) -> bool {
    list(&test["status"]["runs"]).iter().any(|r| number(&r["done"]) > 0.)
}
impl Desktop {
    /// Look at the tests again while the page is open, and hand a finished report to the browser.
    pub(super) fn sync_codebench(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some(url) = self.s.codebench.open.take() {
            cx.open_url(&url);
        }
        if self.s.page != Page::CodeBench {
            self.codebench_clock = None;
        } else if self.host.is_some() && self.codebench_clock.is_none() {
            let pause = self.s.codebench.pause();
            self.codebench_clock = Some(cx.spawn_in(w, async move |this, cx| {
                cx.background_executor().timer(pause).await;
                let _ = this.update_in(cx, |ui, w, cx| {
                    ui.codebench_clock = None;
                    ui.s.refresh_codebench();
                    ui.sync(w, cx)
                });
            }));
        }
    }

    pub(super) fn codebench_page(&self, window: &Window, cx: &Cx) -> Div {
        let s = &self.s;
        let b = &s.codebench;
        let room = workspace_width(s, window);
        let pad = if room < 680. { 16. } else { 32. };
        let narrow = room - 2. * pad < 640.;
        let title = label("Code Bench", 30., FG).font_family("BasaltSemibold").line_height(px(37.));
        let about = "Your models solve programming exercises in a sealed box. You get a report that compares them.";
        let mut contents = col()
            .w_full()
            .max_w(px(936.))
            .flex_none()
            .gap(px(22.))
            .child(col().gap(px(4.)).child(title.measure("page-title", cx)).child(label(about, 14., SOFT)));
        if !b.problem.is_empty() {
            contents = contents.child(label(b.problem.clone(), 14., RED).measure("bench-problem", cx));
        }
        if b.view.is_null() {
            let waiting = if b.problem.is_empty() { "Looking for tests and models…" } else { "" };
            contents = contents.child(label(waiting, 14., SOFT));
        } else {
            contents = match b.running() {
                Some(test) => contents.child(self.running_test(test, cx)),
                None => contents.child(self.new_test(narrow, cx)),
            }
            .child(self.earlier_tests(narrow, cx));
        }
        col()
            .relative()
            .overflow_hidden()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(scroll("Code Bench page").items_center().px(px(pad)).pt(px(26.)).pb(px(34.)).child(contents))
    }

    fn running_test(&self, test: &V, cx: &Cx) -> Div {
        let b = &self.s.codebench;
        let status = &test["status"];
        let live = &status["live"];
        let mut now = match text(&status["task"]) {
            "" => String::new(),
            task => format!("{task}, try {}", number(&status["task_try"]).max(1.)),
        };
        if live.is_object() {
            let doing = if live["writing"] == true { "writing" } else { "thinking" };
            now += &format!(" · {doing} for {} s, {} tokens", number(&live["seconds"]), number(&live["tokens"]));
        }
        if let Some(away) = status["away"].as_str() {
            now = format!("Waiting for Basalt. {away}");
        }
        let mut rows = vec![
            line_card().child(line_text(text(&status["message"]).to_owned(), now).measure("bench-now", cx)).child(
                match b.busy {
                    Some(doing) => label(doing, 13., SOFT).flex_none(),
                    None => div().child(press(cx, "bench-stop", compact_button("Stop", false), State::stop_codebench)),
                },
            ),
        ];
        let parts = list(&status["runs"]);
        for run in &by_model(parts) {
            let done = number(&run["done"]);
            let total = number(&run["total"]).max(1.);
            let name = run_name(run);
            let (word, color) = match text(&run["state"]) {
                "done" => ("Done", GREEN),
                "running" => ("Testing", ACCENT),
                "loading" => ("Loading", WARN),
                _ => ("Waiting", DIM),
            };
            let figures = [score(run), if done > 0. { duration(number(&run["seconds"])) } else { String::new() }];
            let figures = figures.into_iter().filter(|f| !f.is_empty()).collect::<Vec<_>>().join(" · ");
            rows.push(
                line_card()
                    .flex_col()
                    .items_stretch()
                    .gap(px(9.))
                    .child(
                        row()
                            .gap(px(12.))
                            .child(line_name(name).flex_1().min_w_0())
                            .child(label(figures, 13., SOFT).flex_none())
                            .child(label(format!("{done} / {total}"), 13., INK).flex_none())
                            .child(label(word, 13., color).w(px(56.)).flex_none().text_right()),
                    )
                    .child(meter(done / total, ACCENT))
                    .children(self.by_suite(run, parts).map(|s| label(s, 13., DIM).line_height(px(20.)))),
            );
        }
        let note =
            "The test goes on when you close Basalt's window. Chatting now would swap the model and slow it down.";
        col()
            .gap(px(12.))
            .child(section_title("Running now"))
            .child(card_rows(rows).measure("bench-running", cx))
            .child(label(note, 13., DIM))
    }

    /// How a model did in each suite so far, when a test has several.
    fn by_suite(&self, run: &V, parts: &[V]) -> Option<String> {
        let suites = list(&self.s.codebench.view["suites"]);
        let own = parts.iter().filter(|p| same_run(p, run));
        let told = own.map(|p| {
            let name = suites.iter().find(|x| x["id"] == p["suite"]).map_or(text(&p["suite"]), |x| text(&x["name"]));
            match score(p).as_str() {
                "" => format!("{name}: waiting"),
                score => format!("{name}: {score}"),
            }
        });
        let told = told.collect::<Vec<_>>();
        (told.len() > 1).then(|| told.join(" · "))
    }

    fn new_test(&self, narrow: bool, cx: &Cx) -> Div {
        let s = &self.s;
        let b = &s.codebench;
        let suites = list(&b.view["suites"]);
        let suite_rows = suites.iter().map(|x| {
            let id = text(&x["id"]).to_owned();
            let languages = list(&x["languages"]).len() as u64;
            let size = [
                text(&x["difficulty_word"]).to_owned(),
                plural(number(&x["count"]) as u64, "exercise"),
                plural(languages, "language"),
            ];
            let mut words = col().flex_1().min_w_0().child(
                row().gap(px(10.)).child(line_name(text(&x["name"]).to_owned())).child(line_detail(size.join(" · "))),
            );
            words = words
                .child(label(text(&x["about"]).to_owned(), 13., SOFT).line_height(px(20.)))
                .child(label(text(&x["fame"]).to_owned(), 13., DIM).line_height(px(20.)));
            if x["ready"] != true {
                let first = format!("The first start sets this up: {}, once.", text(&x["download"]));
                words = words.child(label(first, 13., WARN).line_height(px(20.)));
            }
            let picked = b.suites.get(&id);
            let face = row().flex_1().min_w_0().gap(px(12.)).child(tick(picked.is_some())).child(words);
            let key = id.clone();
            let pick = press(cx, format!("bench-suite-{id}"), face, move |s| s.tick_bench_suite(&key)).min_w_0();
            line_card()
                .flex_col()
                .items_stretch()
                .gap(px(8.))
                .child(pick)
                .children(picked.filter(|_| languages > 1).map(|picked| self.language_choice(x, picked, cx)))
        });
        let models = list(&b.view["models"]).iter().map(|m| self.model_choice(m, narrow, cx));
        let count = s.bench_count();
        let most = b.most();
        let counts = COUNTS.into_iter().filter(|n| *n < most).chain([most]).map(|n| {
            let title = if n == most { "All".to_owned() } else { n.to_string() };
            chip(cx, format!("bench-count-{n}"), title, count == Some(n), move |s| {
                s.fields.insert(COUNT, n.to_string());
            })
        });
        let counts = row().children(counts).child(number_field(self.inputs[COUNT].clone(), 58., HOVER));
        let sets = (1..=5)
            .map(|n| chip(cx, format!("bench-set-{n}"), n.to_string(), b.set == n, move |s| s.codebench.set = n));
        let settings = vec![
            setting("Exercises", "From each test, spread evenly over its languages.".into(), narrow, counts),
            setting(
                "Question set",
                "The same set asks the same questions, so later tests compare.".into(),
                narrow,
                row().children(sets),
            ),
        ];
        col()
            .gap(px(12.))
            .child(section_title("Which tests"))
            .child(label("Tick as many as you like. Each has its own languages.", 13., SOFT).mt(px(-6.)))
            .child(card_rows(suite_rows.collect()))
            .child(section_title("Which models").mt(px(10.)))
            .child(
                label("Pick several thinking levels or chat templates to compare a model with itself.", 13., SOFT)
                    .mt(px(-6.)),
            )
            .child(card_rows(models.collect()).measure("bench-models", cx))
            .child(section_title("How much").mt(px(10.)))
            .child(card_rows(settings).rounded_b(px(0.)))
            .child(self.start_row(cx).mt(px(-12.)))
    }

    fn language_choice(&self, suite: &V, picked: &[String], cx: &Cx) -> Div {
        let id = text(&suite["id"]);
        let languages = list(&suite["languages"]).iter().map(|l| {
            let (suite, l) = (id.to_owned(), text(l).to_owned());
            let name = self.s.codebench.view["languages"][&l].as_str().unwrap_or(&l).to_owned();
            let on = picked.contains(&l);
            chip(cx, format!("bench-language-{id}-{l}"), name, on, move |s| s.bench_language(&suite, Some(&l)))
        });
        let key = id.to_owned();
        let every = chip(cx, format!("bench-language-{id}-all"), "All".into(), picked.is_empty(), move |s| {
            s.bench_language(&key, None)
        });
        let name = label("Languages", 13., DIM).mr(px(6.));
        row().flex_wrap().pl(px(30.)).gap(px(2.)).child(name).child(every).children(languages)
    }

    fn model_choice(&self, m: &V, narrow: bool, cx: &Cx) -> Div {
        let b = &self.s.codebench;
        let id = text(&m["id"]).to_owned();
        let on = b.models.contains_key(&id);
        let size = number(&m["bytes"]);
        let detail = if size > 0. { basalt_desktop::state::bytes(size) } else { String::new() };
        let face = row().flex_1().min_w_0().gap(px(12.)).child(tick(on)).child(line_text(id.clone(), detail));
        let key = id.clone();
        let pick = press(cx, format!("bench-model-{id}"), face, move |s| s.tick_bench_model(&key)).flex_1().min_w_0();
        let efforts = list(&m["efforts"]);
        let line = row().w_full().gap(px(14.)).when(narrow, |d| d.flex_col().items_stretch()).child(pick);
        let card = line_card().flex_col().items_stretch().gap(px(8.));
        if !on {
            return card.child(line);
        }
        let templates = b.templates_of(&id).into_iter().map(|name| {
            let (id, name, on) = (id.clone(), name.to_owned(), b.uses_template(&id, name));
            let title = super::templates_view::template_title(&name).to_owned();
            chip(cx, format!("bench-template-{id}-{name}"), title, on, move |s| s.bench_template(&id, &name))
        });
        let templates: Vec<_> = templates.collect();
        let templates = (!templates.is_empty()).then(|| {
            let name = label("Chat template", 13., DIM).mr(px(6.));
            row().flex_wrap().pl(px(30.)).gap(px(2.)).child(name).children(templates)
        });
        if efforts.is_empty() {
            return card.child(line).children(templates);
        }
        let levels = efforts.iter().map(|e| {
            let (id, effort) = (id.clone(), text(e).to_owned());
            let on = b.models[&id].contains(&effort);
            chip(cx, format!("bench-effort-{id}-{effort}"), effort.clone(), on, move |s| s.bench_effort(&id, &effort))
        });
        let levels = row().flex_none().gap(px(2.)).child(label("Thinking", 13., DIM).mr(px(6.))).children(levels);
        card.child(line.child(levels)).children(templates)
    }

    fn start_row(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let b = &s.codebench;
        let foot = card_foot().min_h(px(62.));
        if let Some(doing) = b.busy {
            return foot.child(label(format!("{doing}…"), 14., SOFT));
        }
        if let Some(why) = s.bench_blocked() {
            let start = primary_button(cx, "Start the engine", |s| s.server_op("start"))
                .flex_none()
                .debug_selector(|| "bench-start-engine".into());
            return foot
                .child(label(why, 14., WARN).flex_1().min_w_0().measure("bench-blocked", cx))
                .when(s.bench_can_start_engine(), |d| d.child(start));
        }
        let count = s.bench_count().unwrap_or_default();
        let picks = b.picks();
        let runs = picks.len() as u64;
        let models = picks.chunk_by(|x, y| x.0 == y.0).count() as u64;
        let mut plan = plural(models, "model");
        if picks.iter().any(|p| !p.2.is_empty()) {
            plan += &format!(" in {} in all", plural(runs, "way"));
        } else if runs > models {
            plan += &format!(" at {} in all", plural(runs, "thinking level"));
        }
        plan += &format!(", {} each", plural(b.exercises(count), "exercise"));
        let suites = b.chosen_suites().count() as u64;
        if suites > 1 {
            plan += &format!(" from {}", plural(suites, "test"));
        }
        plan += ", one after the other.";
        if let Some(seconds) = b.estimate(count) {
            plan += &format!(" About {}, going by earlier tests.", duration(seconds));
        }
        foot.child(label(plan, 14., SOFT).flex_1().min_w_0().measure("bench-plan", cx)).child(
            primary_button(cx, "Start the test", State::start_codebench)
                .flex_none()
                .debug_selector(|| "bench-start".into()),
        )
    }

    fn earlier_tests(&self, narrow: bool, cx: &Cx) -> Div {
        let b = &self.s.codebench;
        let tests = b.sessions().iter().filter(|t| t["going"] != true).collect::<Vec<_>>();
        let with_report = tests.iter().filter(|t| has_results(t)).count();
        let heading = row().min_h(px(32.)).child(section_title("Tests so far").flex_1()).when(
            with_report > 1 && b.busy.is_none(),
            |d| {
                d.child(press(cx, "bench-compare", compact_button("Compare all in one report", false), |s| {
                    s.open_bench_report(None)
                }))
            },
        );
        if tests.is_empty() {
            return col().gap(px(12.)).child(heading).child(label(
                "Reports appear here once a test is done.",
                14.,
                SOFT,
            ));
        }
        let busy = b.busy.is_some() || b.running().is_some();
        let rows = tests.into_iter().map(|t| self.earlier_test(t, busy, narrow, cx)).collect();
        col().gap(px(12.)).child(heading).child(card_rows(rows).measure("bench-tests", cx))
    }

    fn earlier_test(&self, t: &V, busy: bool, narrow: bool, cx: &Cx) -> Div {
        let b = &self.s.codebench;
        let id = text(&t["id"]).to_owned();
        let runs = by_model(list(&t["status"]["runs"]));
        let scores = runs.iter().map(|r| match score(r).as_str() {
            "" => format!("{}: no result", run_name(r)),
            score => format!("{}: {score}", run_name(r)),
        });
        let name = match text(&t["name"]) {
            "" => list(&t["suites"]).iter().map(text).collect::<Vec<_>>().join(", "),
            name => name.to_owned(),
        };
        let (state, color) = match text(&t["state"]) {
            "done" => ("Finished", GREEN),
            "failed" => ("Failed", RED),
            _ => ("Stopped", WARN),
        };
        let when = text(&t["created"]).replace('T', " ");
        let when = when.get(..16).unwrap_or(&when).to_owned();
        let mut words = col()
            .flex_1()
            .min_w_0()
            .child(
                row()
                    .gap(px(10.))
                    .child(line_name(name))
                    .child(label(state, 13., color).flex_none())
                    .child(line_detail(format!("{when} · {}", plural(number(&t["count"]) as u64, "exercise")))),
            )
            .child(label(scores.collect::<Vec<_>>().join(" · "), 13., SOFT).line_height(px(20.)));
        if t["state"] == "failed" {
            let why = text(&t["status"]["message"]).to_owned();
            words = words.child(label(why, 13., RED).line_height(px(20.)).line_clamp(3));
        }
        let mut tools = row().flex_none().gap(px(8.));
        let button = |key: &str, title, primary, f: Box<dyn Fn(&mut State)>| {
            press(cx, format!("bench-{key}-{id}"), compact_button(title, primary), f)
        };
        if !busy {
            let (delete, resume, open) = (id.clone(), id.clone(), id.clone());
            let sure = b.deleting.as_deref() == Some(&*id);
            tools = tools
                .child(button(
                    "delete",
                    if sure { "Really delete?" } else { "Delete" },
                    false,
                    Box::new(move |s| s.delete_codebench(&delete)),
                ))
                .when(t["state"] != "done", |d| {
                    d.child(button("resume", "Go on", false, Box::new(move |s| s.resume_codebench(&resume))))
                })
                .when(has_results(t), |d| {
                    d.child(button("open", "Open report", true, Box::new(move |s| s.open_bench_report(Some(&open)))))
                });
        }
        line_card().when(narrow, |d| d.flex_col().items_stretch()).child(words).child(tools)
    }
}

#[cfg(test)]
#[path = "codebench_tests.rs"]
mod tests;
