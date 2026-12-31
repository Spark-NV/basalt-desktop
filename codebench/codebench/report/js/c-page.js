// The frame: heading, tabs, filters, and drawing the chosen view.
const VIEWS = [["summary", "Summary", summary], ["compare", "Compare", compare], ...(LEVELS ? [["levels", "Thinking levels", levels]] : []), ...(TEMPLATES ? [["templates", "Chat templates", templates]] : []), ["languages", "Languages", languages], ["mistakes", "Mistakes", mistakes], ["speed", "Speed and effort", speed], ["exercises", "Exercises", exercises], ["lab", "Chart lab", lab], ["about", "About this test", about]];
const HARDWARE = { gpu: ["Graphics card"], vram_gb: ["Its memory", " GB"], driver: ["Driver"], cpu: ["Processor"], ram_gb: ["Memory", " GB"], engine: ["Engine"] };
function about() {
  const gloss = pairs => h("dl.gloss", pairs.map(([k, v]) => [h("dt", k), h("dd", v)]));
  return h("div.grid", Object.values(D.suites).map(x => card("w6", x.name, null, () => h("div.stack", { style: { gap: "16px" } }, h("p", x.about), gloss([["Difficulty", `${x.difficulty_word} (${x.difficulty} of 5)`], ["How known it is", x.fame], ["Tries", x.try_note || `${x.tries}`], ["Good to know", x.quirk], ["Size", plural(x.count, "exercise")]].filter(p => p[1]))))),
    D.sessions.map(x => card("w6", x.name || "This test", null, () => gloss([["Started", new Date(x.created).toLocaleString("en-US", { dateStyle: "long", timeStyle: "short" })], ["Exercises", fmt(x.count)], ...x.parts.map(p => [D.suites[p.suite].name, `${fmt(p.count)} in ${listing(p.languages.map(lang))}`]), ["Question set", `${x.seed} (the same number picks the same exercises)`], ...Object.entries(HARDWARE).filter(([k]) => x.hardware && x.hardware[k]).map(([k, [name, unit]]) => [name, `${x.hardware[k]}${unit || ""}`])]))),
    card("", "The models", null, () => plainTable(modelRows()), null),
    card("w6", "What the causes mean", "Rules read the test output and the code. No model judged another.", () => gloss(Object.values(D.reasons))),
    card("w6", "How to read this", null, () => gloss([["Solved", "Every test of the exercise passed, on the first try or after the retry."], ["Margin of doubt", "With few exercises, luck moves a score a lot. The bar shows where the true score lies 19 times out of 20 (Wilson interval)."], ["Real difference", "Counted on exercises that one model solved and the other did not. Under 5% chance of luck counts as real."],
      ...(D.sessions.length > 1 ? [["Several tests", "A model's tests are taken together. Where it did an exercise more than once, the newest result counts."]] : []), ["Time", "The model's own thinking and writing. Loading the model and running the tests are kept apart."], ["Tokens", "Pieces of words. Thinking tokens come before the answer."], ["Electricity", "Measured on the graphics card alone, everything it did included."], ["No cheating", "Models wrote code inside a sealed box with no internet, without the official answers, and could not change the tests."]])));
}
const modelRows = () => { const keys = [...new Set(D.runs.flatMap(r => Object.keys(r.about || {})))].filter(k => D.runs.some(r => r.about && r.about[k] !== null && typeof r.about[k] !== "object")); return [["Model", "Thinking", "Chat template", ...keys.map(k => k[0].toUpperCase() + k.slice(1).replaceAll("_", " "))], ...D.runs.map(r => [r.name, r.effort || "its default", templateOf(r), ...keys.map(k => r.about && r.about[k] !== undefined && r.about[k] !== null ? String(r.about[k]) : null)])]; };

let popped = null;
/** A menu of ticks for one filter. Nothing ticked means everything. */
function picker(k, name, options) {
  if (options.length < 2) return null;
  const on = state[k].length, button = h("button", { "aria-expanded": popped === k, onclick: () => { popped = popped === k ? null : k; filterBar(); } }, on ? `${name}: ${on === 1 ? options.find(o => o[0] === state[k][0])?.[1] ?? 1 : on}` : name, icon("down"));
  if (on) button.classList.add("on");
  return h("div.pick", { "data-k": k }, button, popped === k && h("div.pop", options.map(([v, label, node]) => h("button.opt", { role: "checkbox", "aria-checked": chosen(k, v) && on > 0, onclick: () => { state[k] = state[k].includes(v) ? state[k].filter(x => x !== v) : [...state[k], v]; if (state[k].length === options.length) state[k] = []; render(); } }, h("span.box", state[k].includes(v) && icon("check")), node || label)),
    on > 0 && h("button.opt.off", { onclick: () => { state[k] = []; render(); } }, h("span.box"), "Show all")));
}
const bar = h("div.filters"), tabs = h("div.tabs", { role: "tablist" }), main = h("main"), title = h("h1"), lede = h("p.lede");
const find = h("input", { type: "search", placeholder: "Find an exercise", "aria-label": "Find an exercise", oninput: e => { state.find = e.target.value; render(); } });
function filterBar() {
  const used = k => new Set(D.tasks.map(t => t[k]).filter(Boolean)), usesOutcome = ["mistakes", "speed", "exercises", "lab"].includes(state.view);
  const changed = LISTS.some(k => state[k].length) || state.shared || state.find;
  const keep = document.activeElement === find;
  bar.replaceChildren(...[picker("runs", "Models", D.runs.map(r => [r.i, r.name, who(r)])), picker("languages", "Languages", [...used("language")].sort().map(l => [l, lang(l)])), picker("suites", "Suites", Object.entries(D.suites).map(([k, v]) => [k, v.name])), picker("levels", "Difficulty", [...used("level")].map(l => [l, l])), picker("topics", "Topics", [...used("topic")].sort().map(l => [l, l])),
    usesOutcome && picker("outcomes", "Results", Object.entries(OUTCOME).map(([k, v]) => [k, v[0]])), usesOutcome && picker("reasons", "Causes", Object.keys(D.reasons).filter(k => D.results.some(r => r.miss && r.miss.reason === k)).map(k => [k, reasonName(k)])), find,
    (state.shared || uneven()) && h("button.btn", { "aria-pressed": state.shared, title: "Leave out what some of the shown models did not take", onclick: () => { state.shared = !state.shared; render(); } }, state.shared && icon("check"), "Only exercises all of them took"),
    changed && h("button.ghost", { onclick: () => { for (const k of LISTS) state[k] = []; state.shared = false; state.find = find.value = ""; popped = null; render(); } }, "Clear filters"), h("span.grow"),
    h("button.ghost", { title: "Save every figure as JSON", onclick: () => download("code-bench-data.json", JSON.stringify(D, (k, v) => ["R", "T", "miss"].includes(k) ? undefined : v, 1), "application/json") }, icon("save"), "Data"), h("button.ghost", { title: "Print, or save as PDF", onclick: () => print() }, icon("print")), h("button.ghost", { title: "Light or dark", "aria-label": "Light or dark", onclick: () => { const r = document.documentElement; r.dataset.theme = r.dataset.theme === "light" ? "dark" : "light"; render(); } }, icon("sun"))].filter(Boolean));
  if (keep) find.focus();
}
function render(toTop) {
  writeAddress();
  tip.hidden = true;
  filterBar();
  tabs.replaceChildren(...VIEWS.map(([k, name]) => h("button", { role: "tab", "aria-selected": state.view === k, onclick: () => go({ view: k }) }, name)));
  const rows = byRun(), n = shownTasks().length, langs = new Set(shownTasks().map(t => t.language)).size;
  const models = new Set(rows.map(t => t.run.model)).size;
  title.textContent = headline(rows);
  lede.textContent = `${rows.length === 1 ? "One model" : `${rows.length === models ? "" : `${rows.length} runs of `}${plural(models, "model")}`}, ${plural(n, "exercise")} in ${plural(langs, "language")}, ${listing(Object.keys(D.suites).filter(k => chosen("suites", k)).map(k => D.suites[k].name))}. ${day(D.sessions[D.sessions.length - 1].created)}.${uneven() ? " Scores compare fairly only on exercises that all of them took." : ""}`;
  const shownNow = VIEWS.find(v => v[0] === state.view)[2]();
  main.replaceChildren(...[shownNow].flat(Infinity).filter(Boolean));
  if (toTop) { const y = nav.offsetTop; if (scrollY > y) scrollTo(0, y); }
}
document.addEventListener("click", e => { if (popped && !e.target.closest(".pick") && e.target.isConnected) { popped = null; filterBar(); } });
document.addEventListener("keydown", e => {
  if (e.key === "Escape" && popped) { popped = null; filterBar(); }
  if (e.key === "/" && !e.target.matches("input,select") && !sheet.open) { e.preventDefault(); find.focus(); }
});
addEventListener("hashchange", () => { Object.assign(state, structuredClone(START)); readAddress(); find.value = state.find; render(); });
const nav = h("nav.bar", h("div.wrap", tabs, bar));
document.documentElement.dataset.theme = matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
readAddress();
find.value = state.find;
document.getElementById("app").append(h("header.top", h("div.wrap", h("div.brand", icon("hex"), "Basalt Code Bench"), title, lede)), nav, h("div.wrap", main), tip, sheet);
render();
