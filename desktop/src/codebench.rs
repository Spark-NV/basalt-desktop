//! The Code Bench page: which models take which coding test, how far a running test is, and the reports of earlier ones.
//! The tool in codebench/ does the work (host/codebench.rs); this holds what the page shows and what was chosen on it.
use crate::{state::*, templates::OWN};
use serde_json::{Value as V, json};
use std::{collections::BTreeMap, time::Duration};

const CHANNEL: &str = "codebench";
pub const COUNT: &str = "codebench-count";
pub const COUNTS: [u64; 5] = [3, 12, 30, 60, 120];

#[derive(Default)]
pub struct CodeBench {
    /// The tool's last overview: suites, models, tests, and what keeps it from running.
    pub view: V,
    /// The ticked suites, each with the languages it is limited to. None of them means all.
    pub suites: BTreeMap<String, Vec<String>>,
    /// The ticked models, each with the thinking levels it is tested at. None when it has no levels to choose from.
    pub models: BTreeMap<String, Vec<String>>,
    /// The chat templates a ticked model is tested with; without an entry only its own.
    pub templates: BTreeMap<String, Vec<String>>,
    /// Which exercises are picked: the same number picks the same ones.
    pub set: u64,
    /// A report to open in the browser.
    pub open: Option<String>,
    /// The test that is deleted when its button is pressed again.
    pub deleting: Option<String>,
    /// What is being done for the user right now.
    pub busy: Option<&'static str>,
    pub problem: String,
    reading: bool,
}
impl CodeBench {
    /// The ticked suites, in the page's order.
    pub fn chosen_suites(&self) -> impl Iterator<Item = &V> {
        list(&self.view["suites"]).iter().filter(|x| self.suites.contains_key(text(&x["id"])))
    }
    /// The size of the biggest ticked suite, or of the biggest there is while none is ticked.
    pub fn most(&self) -> u64 {
        let size = |x: &V| x["count"].as_u64().unwrap_or_default();
        self.chosen_suites().map(size).max().or_else(|| list(&self.view["suites"]).iter().map(size).max()).unwrap_or(0)
    }
    /// How many exercises a model gets when `count` are asked of each ticked suite, and a suite may hold fewer.
    pub fn exercises(&self, count: u64) -> u64 {
        self.chosen_suites().map(|x| count.min(x["count"].as_u64().unwrap_or_default())).sum()
    }
    pub fn sessions(&self) -> &[V] {
        list(&self.view["sessions"])
    }
    pub fn running(&self) -> Option<&V> {
        self.sessions().iter().find(|s| s["going"] == true)
    }
    /// How soon to look again.
    pub fn pause(&self) -> Duration {
        Duration::from_secs(if self.running().is_some() || self.view["away"].is_string() { 2 } else { 8 })
    }
    /// The chat templates to choose from for a model, its own first. Empty when there is no other.
    pub fn templates_of(&self, model: &str) -> Vec<&str> {
        let row = list(&self.view["models"]).iter().find(|m| m["id"] == model);
        let added: Vec<_> = row.map(|m| list(&m["templates"])).into_iter().flatten().map(text).collect();
        if added.is_empty() { added } else { std::iter::once(OWN).chain(added).collect() }
    }
    pub fn uses_template(&self, model: &str, name: &str) -> bool {
        self.templates.get(model).map_or(name == OWN, |all| all.iter().any(|t| t == name))
    }
    /// The templates a model is tested with. Its own, when none of the chosen ones is there any more.
    fn chosen_templates(&self, model: &str) -> Vec<&str> {
        let on: Vec<_> = self.templates_of(model).into_iter().filter(|t| self.uses_template(model, t)).collect();
        if on.is_empty() { vec![OWN] } else { on }
    }
    /// Every model with every template at every level chosen for it, in the page's order: `(model, level, template)`.
    /// The level is empty for a model without levels, and the template for the model's own.
    pub fn picks(&self) -> Vec<(&str, &str, &str)> {
        let mut out = vec![];
        for model in list(&self.view["models"]) {
            let id = text(&model["id"]);
            let Some(levels) = self.models.get(id) else { continue };
            for template in self.chosen_templates(id) {
                let template = if template == OWN { "" } else { template };
                if levels.is_empty() {
                    out.push((id, "", template));
                }
                out.extend(levels.iter().map(|l| (id, l.as_str(), template)));
            }
        }
        out
    }
    /// Seconds for `count` exercises of each ticked suite on everything picked, going by earlier tests. None when a
    /// model has not done one of the suites that way yet.
    pub fn estimate(&self, count: u64) -> Option<f64> {
        let mut total = 0.;
        for (model, effort, template) in self.picks() {
            let asked = json!({"model":model,"effort":effort,"template":template});
            for suite in self.chosen_suites() {
                let runs = self.sessions().iter().flat_map(|s| list(&s["status"]["runs"]));
                let (done, seconds) = runs
                    .filter(|r| r["suite"] == suite["id"] && same_run(r, &asked))
                    .fold((0., 0.), |(n, t), r| (n + number(&r["done"]), t + number(&r["seconds"])));
                if done < 1. {
                    return None;
                }
                total += seconds / done * number(&suite["count"]).min(count as f64);
            }
        }
        (total > 0.).then_some(total)
    }
}
/// Whether two runs ask a model the same way: at one thinking level and with one chat template.
pub fn same_run(a: &V, b: &V) -> bool {
    ["model", "effort", "template"].into_iter().all(|k| text(&a[k]) == text(&b[k]))
}
/// A test's runs with those of one model asked one way taken together, whichever suite they are of.
pub fn by_model(runs: &[V]) -> Vec<V> {
    let mut out: Vec<V> = vec![];
    for run in runs {
        let Some(sum) = out.iter_mut().find(|r| same_run(r, run)) else {
            out.push(run.clone());
            continue;
        };
        for key in ["total", "done", "passed", "broke", "seconds"] {
            sum[key] = json!(number(&sum[key]) + number(&run[key]));
        }
        // done only when all are, and at work when one is
        if sum["state"] == "done" || matches!(text(&run["state"]), "running" | "loading") {
            sum["state"] = run["state"].clone();
        }
    }
    out
}
/// The level a model thinks at when nobody chooses one.
fn own_level(model: &V) -> Vec<String> {
    model["effort"].as_str().map(str::to_owned).into_iter().collect()
}
impl State {
    pub(crate) fn enter_codebench(&mut self) {
        if self.codebench.set == 0 {
            self.codebench.set = 1;
            self.fields.insert(COUNT, "12".into());
        }
        self.codebench.deleting = None;
        self.refresh_codebench();
    }
    pub fn refresh_codebench(&mut self) {
        if std::mem::replace(&mut self.codebench.reading, true) {
            return;
        }
        self.request(CHANNEL, json!(["overview"]), |s, r| {
            s.codebench.reading = false;
            match r {
                Ok(v) => {
                    // the engine may only answer after the page has opened
                    if list(&s.codebench.view["models"]).is_empty() {
                        s.codebench.models =
                            list(&v["models"]).iter().map(|m| (text(&m["id"]).into(), own_level(m))).collect();
                    }
                    if s.codebench.view.is_null()
                        && let Some(first) = list(&v["suites"]).first()
                    {
                        s.codebench.suites.insert(text(&first["id"]).into(), vec![]);
                    }
                    s.codebench.view = v;
                }
                Err(e) => s.codebench.problem = e,
            }
        });
    }
    /// Run one command for the user, and read the page again after it.
    fn codebench_do(&mut self, doing: &'static str, args: V, done: impl FnOnce(&mut State, V) + 'static) {
        if self.codebench.busy.is_some() {
            return;
        }
        self.codebench.busy = Some(doing);
        self.codebench.problem.clear();
        self.request(CHANNEL, args, move |s, r| {
            s.codebench.busy = None;
            match r {
                Ok(v) => done(s, v),
                Err(e) => s.codebench.problem = e,
            }
            s.refresh_codebench();
        });
    }
    pub fn tick_bench_model(&mut self, id: &str) {
        if self.codebench.models.remove(id).is_none() {
            let own = list(&self.codebench.view["models"]).iter().find(|m| m["id"] == id).map(own_level);
            self.codebench.models.insert(id.into(), own.unwrap_or_default());
        }
    }
    /// Add a thinking level to a ticked model, or take it away. Without its last one the model is not ticked.
    pub fn bench_effort(&mut self, id: &str, effort: &str) {
        let all = list(&self.codebench.view["models"]).iter().find(|m| m["id"] == id).map(|m| list(&m["efforts"]));
        let Some(levels) = self.codebench.models.get_mut(id) else { return };
        match levels.iter().position(|l| l == effort) {
            Some(i) => _ = levels.remove(i),
            None => levels.push(effort.into()),
        }
        // in the order the page shows them, whichever was pressed first
        levels.sort_by_key(|l| all.and_then(|all| all.iter().position(|e| e == l)));
        if levels.is_empty() {
            self.codebench.models.remove(id);
        }
    }
    /// Test a ticked model with a chat template too, or no longer. The last one stays.
    pub fn bench_template(&mut self, id: &str, name: &str) {
        let b = &mut self.codebench;
        let all: Vec<String> = b.templates_of(id).into_iter().map(str::to_owned).collect();
        let on = |t: &String| b.uses_template(id, t) != (t == name);
        let chosen: Vec<String> = all.into_iter().filter(on).collect();
        if !chosen.is_empty() {
            b.templates.insert(id.into(), chosen);
        }
    }
    pub fn tick_bench_suite(&mut self, id: &str) {
        if self.codebench.suites.remove(id).is_none() {
            self.codebench.suites.insert(id.into(), vec![]);
        }
    }
    /// Add a language to those a ticked suite is limited to, or take it away. None lifts the limit.
    pub fn bench_language(&mut self, suite: &str, id: Option<&str>) {
        let all = list(&self.codebench.view["suites"]).iter().find(|x| x["id"] == suite);
        let all = all.map_or(0, |x| list(&x["languages"]).len());
        let Some(picked) = self.codebench.suites.get_mut(suite) else { return };
        match id {
            None => picked.clear(),
            Some(id) => match picked.iter().position(|l| l == id) {
                Some(i) => _ = picked.remove(i),
                None => picked.push(id.into()),
            },
        }
        if picked.len() == all {
            picked.clear();
        }
    }
    /// How many exercises were asked for from each suite: the biggest one's size at most, None when the field holds no
    /// such number.
    pub fn bench_count(&self) -> Option<u64> {
        self.field(COUNT).trim().parse().ok().filter(|n| *n > 0).map(|n: u64| n.min(self.codebench.most()))
    }
    /// Why a test cannot start, or None.
    pub fn bench_blocked(&self) -> Option<String> {
        let b = &self.codebench;
        let said = |v: &V| v.as_str().map(str::to_owned);
        let away = || said(&b.view["away"]).map(|why| self.bench_engine().map_or(why, str::to_owned));
        said(&b.view["docker"]).or_else(away).or_else(|| {
            if b.chosen_suites().next().is_none() {
                Some("Choose at least one test.".into())
            } else if b.picks().is_empty() {
                Some("Choose at least one model.".into())
            } else if self.bench_count().is_none() {
                Some("Enter how many exercises.".into())
            } else {
                None
            }
        })
    }
    /// What the engine is doing while it does not answer. None when that does not explain it.
    fn bench_engine(&self) -> Option<&'static str> {
        match text(&self.server["state"]) {
            _ if self.data("engine-busy") == true => Some("The engine is starting…"),
            "starting" => Some("The engine is starting…"),
            "stopped" => Some("The engine is not running."),
            "failed" => Some("The engine stopped because of a problem. Its log is on the Engine page."),
            _ => None,
        }
    }
    /// A test waits only for the engine, and the page can start it.
    pub fn bench_can_start_engine(&self) -> bool {
        let view = &self.codebench.view;
        view["docker"].is_null()
            && view["away"].is_string()
            && self.data("engine-busy") != true
            && matches!(text(&self.server["state"]), "stopped" | "failed")
    }
    pub fn start_codebench(&mut self) {
        let Some(count) = self.bench_count().filter(|_| self.bench_blocked().is_none()) else { return };
        let b = &self.codebench;
        let mut args = vec!["start".into(), "--count".into(), count.to_string(), "--seed".into(), b.set.to_string()];
        for suite in b.chosen_suites() {
            let id = text(&suite["id"]);
            let languages = b.suites[id].join(",");
            args.push("--suite".into());
            args.push(if languages.is_empty() { id.into() } else { format!("{id}={languages}") });
        }
        for id in list(&b.view["models"]).iter().map(|m| text(&m["id"])) {
            let Some(levels) = b.models.get(id) else { continue };
            for level in levels {
                args.extend(["--model".into(), format!("{id}={level}")]);
            }
            if levels.is_empty() {
                args.extend(["--model".into(), id.into()]);
            }
            let templates = b.chosen_templates(id);
            if templates != [OWN] {
                args.extend(["--template".into(), format!("{id}={}", templates.join(","))]);
            }
        }
        self.codebench_do("Starting the test", json!(args), |_, _| {});
    }
    pub fn stop_codebench(&mut self) {
        if let Some(id) = self.codebench.running().map(|s| s["id"].clone()) {
            self.codebench_do("Stopping the test", json!(["stop", id]), |_, _| {});
        }
    }
    pub fn resume_codebench(&mut self, id: &str) {
        self.codebench_do("Going on with the test", json!(["resume", id]), |_, _| {});
    }
    /// The first press asks, the second deletes.
    pub fn delete_codebench(&mut self, id: &str) {
        if self.codebench.deleting.as_deref() != Some(id) {
            self.codebench.deleting = Some(id.into());
            return;
        }
        self.codebench.deleting = None;
        self.codebench_do("Deleting the test", json!(["delete", id]), |_, _| {});
    }
    /// One test's report, or with no test one of all of them together. Written again first, so it has the newest look.
    pub fn open_bench_report(&mut self, id: Option<&str>) {
        let args = id.map_or(json!(["report"]), |id| json!(["report", id]));
        self.codebench_do("Writing the report", args, |s, v| {
            let path = text(&v["report"]).split('/').map(encode).collect::<Vec<_>>().join("/");
            s.codebench.open = Some(format!("file://{path}"));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overview(going: bool) -> V {
        json!({"docker":null,"away":null,
            "suites":[{"id":"poly","name":"Poly","count":225,"languages":["go","rust"]},
                {"id":"tiny","name":"Tiny","count":20,"languages":["java"]}],
            "models":[{"id":"A","effort":"high","efforts":["high","low"]},{"id":"B","effort":null,"efforts":[]}],
            "sessions":[{"id":"t1","suites":["Poly"],"going":going,"status":{"runs":[
                {"model":"A","effort":"high","suite":"poly","done":2,"seconds":60},
                {"model":"A","effort":"high","suite":"tiny","done":1,"seconds":10},
                {"model":"B","effort":null,"suite":"poly","done":0,"seconds":0}]}}]})
    }
    fn answer(s: &mut State, reply: V) -> V {
        let sent = s.outbox.pop().unwrap();
        s.receive(json!({"id":sent["id"],"reply":reply}));
        sent["args"].clone()
    }
    fn page(going: bool) -> State {
        let mut s = State::default();
        s.go(Page::CodeBench);
        s.outbox.retain(|r| r["channel"] == CHANNEL);
        assert_eq!(answer(&mut s, json!({"ok":true,"value":overview(going)})), json!(["overview"]));
        s
    }
    #[test]
    fn a_test_starts_with_exactly_what_was_chosen() {
        let mut s = page(false);
        assert_eq!(s.codebench.models.len(), 2, "every model is ticked at first");
        s.tick_bench_model("B");
        s.bench_effort("A", "low");
        assert_eq!(s.codebench.suites.len(), 1, "the first suite is ticked at first");
        s.tick_bench_suite("tiny");
        s.bench_language("poly", Some("rust"));
        s.fields.insert(COUNT, "50".into());
        s.codebench.set = 3;
        s.start_codebench();
        s.start_codebench();
        assert_eq!(s.outbox.len(), 1, "one command at a time");
        let args = answer(&mut s, json!({"ok":true,"value":{}}));
        assert_eq!(
            args,
            json!([
                "start",
                "--count",
                "50",
                "--seed",
                "3",
                "--suite",
                "poly=rust",
                "--suite",
                "tiny",
                "--model",
                "A=high",
                "--model",
                "A=low"
            ])
        );
        assert_eq!(s.outbox.pop().unwrap()["args"], json!(["overview"]), "the page shows the test at once");
        s.bench_effort("A", "high");
        assert_eq!(s.codebench.picks(), [("A", "low", "")]);
        s.bench_effort("A", "low");
        assert!(s.codebench.picks().is_empty() && s.bench_blocked().is_some(), "a model without a level is left out");
        s.tick_bench_model("A");
        s.tick_bench_model("B");
        assert_eq!(s.codebench.picks(), [("A", "high", ""), ("B", "", "")], "a ticked model starts at its own level");
        s.bench_language("poly", Some("go"));
        assert!(s.codebench.suites["poly"].is_empty(), "all of them is no filter");
        s.bench_language("elsewhere", Some("go"));
        assert_eq!(s.codebench.suites.len(), 2, "a suite that is not ticked has no languages");
    }
    #[test]
    fn a_model_is_tested_with_every_template_chosen_for_it() {
        let mut s = page(false);
        s.tick_bench_model("B");
        assert!(s.codebench.templates_of("A").is_empty(), "nothing to choose from");
        s.codebench.view["models"][0]["templates"] = json!(["calm"]);
        assert_eq!(s.codebench.templates_of("A"), [OWN, "calm"]);
        s.bench_template("A", OWN);
        assert_eq!(s.codebench.picks(), [("A", "high", "")], "one of them stays");
        s.bench_template("A", "calm");
        s.bench_effort("A", "low");
        let ways = [("A", "high", ""), ("A", "low", ""), ("A", "high", "calm"), ("A", "low", "calm")];
        assert_eq!(s.codebench.picks(), ways);
        assert_eq!(s.codebench.estimate(10), None, "nothing is known of the other template");
        s.start_codebench();
        let args = s.outbox.pop().unwrap()["args"].clone();
        assert_eq!(
            list(&args)[7..],
            json!(["--model", "A=high", "--model", "A=low", "--template", "A=default,calm"]).as_array().unwrap()[..]
        );
        s.codebench.view["models"][0]["templates"] = json!([]);
        assert_eq!(s.codebench.picks().len(), 2, "a template that is gone is not tested");
        let run = |template: V| json!({"model":"A","effort":"low","template":template});
        assert_eq!(by_model(&[run(V::Null), run(json!("calm")), json!({"model":"A","effort":"low"})]).len(), 2);
    }
    #[test]
    fn a_start_that_cannot_work_says_why() {
        let mut s = page(false);
        assert!(s.bench_blocked().is_none());
        for wrong in ["", "0", "many"] {
            s.fields.insert(COUNT, wrong.into());
            assert!(s.bench_blocked().is_some());
        }
        s.fields.insert(COUNT, "9999".into());
        assert_eq!(s.bench_count(), Some(225));
        s.codebench.models.clear();
        assert!(s.bench_blocked().unwrap().contains("model"));
        s.tick_bench_suite("poly");
        assert!(s.bench_blocked().unwrap().contains("test"));
        s.codebench.view["away"] = json!("Basalt's engine is not running.");
        assert!(s.bench_blocked().unwrap().contains("not running"));
        s.start_codebench();
        assert!(s.outbox.is_empty());
    }
    #[test]
    fn an_engine_that_is_off_starts_from_the_page_without_a_model() {
        let mut s = page(false);
        s.config = json!({"text":r#"{"models":[{"alias":"A","model":"/m/a.basalt"}]}"#});
        s.server = json!({"state":"stopped"});
        assert!(!s.bench_can_start_engine(), "it answers");
        s.codebench.view["away"] = json!("Connection refused");
        assert_eq!(s.bench_blocked().unwrap(), "The engine is not running.");
        assert!(s.bench_can_start_engine());
        assert_eq!(s.codebench.pause(), Duration::from_secs(2), "the page follows soon after the engine");
        s.server_op("start");
        assert_eq!(s.outbox.last().unwrap()["args"], json!(["POST", "/m/v1/server/start", {"lazy":true}]));
        assert!(!s.bench_can_start_engine() && s.bench_blocked().unwrap().contains("starting"));
        answer(&mut s, json!({"ok":true,"value":{"state":"running"}}));
        assert_eq!(s.bench_blocked().unwrap(), "Connection refused", "an engine that runs has another reason");
    }
    #[test]
    fn the_time_ahead_comes_from_earlier_tests() {
        let mut s = page(false);
        assert_eq!(s.codebench.estimate(10), None, "nothing is known of B");
        s.tick_bench_model("B");
        assert_eq!(s.codebench.estimate(10), Some(300.));
        s.tick_bench_suite("tiny");
        assert_eq!(s.codebench.estimate(10), Some(400.));
        assert_eq!((s.codebench.exercises(30), s.codebench.estimate(30)), (50, Some(1100.)), "Tiny holds only 20");
        s.tick_bench_suite("tiny");
        s.bench_effort("A", "low");
        assert_eq!(s.codebench.estimate(10), None, "another thinking level takes another time");
        s.bench_effort("A", "low");
        assert_eq!(s.codebench.estimate(10), Some(300.));
    }
    #[test]
    fn the_runs_of_a_model_add_up_over_the_suites() {
        let run = |suite: &str, state: &str, done: u64| json!({"model":"A","effort":"low","suite":suite,"state":state,"total":3,"done":done,"passed":done,"broke":0,"seconds":9});
        let state = |x, y| by_model(&[run("poly", x, 3), run("tiny", y, 1)]).remove(0);
        let sum = state("done", "running");
        assert_eq!((number(&sum["total"]), number(&sum["done"]), number(&sum["seconds"])), (6., 4., 18.));
        assert_eq!(sum["state"], "running");
        assert_eq!(state("done", "waiting")["state"], "waiting");
        assert_eq!(state("running", "waiting")["state"], "running");
        assert_eq!(state("done", "done")["state"], "done");
        let other = json!({"model":"A","effort":"high"});
        assert_eq!(by_model(&[run("poly", "done", 3), other]).len(), 2, "each level stands for itself");
    }
    #[test]
    fn deleting_asks_first_and_errors_are_shown() {
        let mut s = page(true);
        assert_eq!(s.codebench.pause(), Duration::from_secs(2));
        s.delete_codebench("t1");
        assert!(s.outbox.is_empty() && s.codebench.deleting.as_deref() == Some("t1"));
        s.delete_codebench("t1");
        assert_eq!(answer(&mut s, json!({"ok":false,"error":"This test is running."})), json!(["delete", "t1"]));
        assert_eq!(s.codebench.problem, "This test is running.");
        s.outbox.clear();
        s.open_bench_report(None);
        answer(&mut s, json!({"ok":true,"value":{"report":"/a folder/all.html"}}));
        assert_eq!(s.codebench.open.as_deref(), Some("file:///a%20folder/all.html"));
    }
}
