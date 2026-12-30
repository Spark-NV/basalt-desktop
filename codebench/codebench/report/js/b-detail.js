// One exercise in full: what was asked, what each model wrote, what the tests said, and what it was thinking.
const sheet = h("dialog", { "aria-label": "Exercise" });
sheet.addEventListener("click", e => { if (e.target === sheet) sheet.close(); });
const open = { task: null, runs: [], tab: "answer", try: null };
const TABS = [["answer", "Code"], ["tests", "Test results"], ["thinking", "Thinking"], ["asked", "What it was told"], ["exercise", "The exercise"], ["official", "Official answer and tests"]];
function detail(task, runs) {
  tip.hidden = true;
  const all = D.runs.filter(r => cell[`${r.i}-${task}`]).map(r => r.i);
  const list = (runs || shownRuns().map(r => r.i)).filter(i => all.includes(i));
  Object.assign(open, { task, runs: (list.length ? list : all).slice(0, 2), try: null });
  if (!TABS.some(t => t[0] === open.tab)) open.tab = "answer";
  paintDetail();
  if (!sheet.open) sheet.showModal();
}
async function paintDetail() {
  const t = D.tasks[open.task], runs = D.runs.filter(r => cell[`${r.i}-${t.i}`]), now = {};
  open.now = now;
  const step = (i, name, ic) => h("button.ghost", { title: `${name} exercise`, onclick: () => { Object.assign(open, { task: i, try: null }); open.runs = open.runs.filter(r => cell[`${r}-${i}`]); if (!open.runs.length) open.runs = D.runs.filter(r => cell[`${r.i}-${i}`]).slice(0, 1).map(r => r.i); paintDetail(); } }, icon(ic));
  const toggle = i => { const on = open.runs.includes(i); if (on && open.runs.length === 1) return; open.runs = on ? open.runs.filter(x => x !== i) : [...open.runs, i].slice(-2); open.try = null; paintDetail(); };
  const body = h("div.body", { tabindex: -1 }, h("p.soft", "Opening…"));
  sheet.replaceChildren(h("div.sheet", h("div.top.stack", h("div.row", h("div.grow", h("h2", t.title, h("span.soft", { style: { "font-weight": 400, "font-size": "15px", "margin-left": "10px" } }, [lang(t.language), t.level, t.topic].filter(Boolean).join(" · "))), t.blurb && h("p.soft.small", t.blurb)),
    t.prev !== undefined && [step(t.prev, "Previous", "prev"), step(t.next, "Next", "next")], h("button.ghost", { onclick: () => sheet.close(), title: "Close" }, icon("x"))),
  h("div.row", runs.map(r => { const x = cell[`${r.i}-${t.i}`], on = open.runs.includes(r.i); return h("button.btn", { "aria-pressed": on, style: on ? { "border-color": r.color } : { opacity: 0.65 }, onclick: () => toggle(r.i), title: "Show this model. Two fit side by side." }, h("i.key", { style: { "--c": r.color } }), r.name, h(`span.${{ p: "good", r: "warn", x: "bad", o: "dim" }[x.outcome]}`, icon(OUTCOME[x.outcome][1])), h("span.dim.num", time(x.seconds))); })),
  h("div.tabs", { role: "tablist" }, TABS.map(([k, name]) => h("button", { role: "tab", "aria-selected": open.tab === k, onclick: () => { open.tab = k; paintDetail(); } }, name)))), body));
  const shared = await unpack(`t${t.i}`), texts = await Promise.all(open.runs.map(i => unpack(`r${i}-${t.i}`)));
  if (open.now !== now) return;
  if (open.tab === "exercise") return body.replaceChildren(h("pre.text", { style: { "max-height": "none" } }, shared.instructions || "No text."));
  if (open.tab === "official") return body.replaceChildren(h("p.soft", "The models never saw these: the box they worked in held neither the answer nor a way to look one up."), repairs(t) && texts[0] && fixes("The official repair", texts[0].before, shared.official, t.language), section("Official answer", files(shared.official, t.language)), section("Tests", files(shared.tests, t.language)));
  const columnsOf = open.runs.map((i, k) => h("div.stack", { style: { gap: "14px", "min-width": 0 } }, open.runs.length > 1 && h("h3", who(D.runs[i])), pane(cell[`${i}-${t.i}`], texts[k], t)));
  body.replaceChildren(open.runs.length > 1 ? h("div.two", columnsOf) : columnsOf[0]);
}
const section = (name, ...inner) => h("section.stack", h("h3", name), inner);
const repairs = t => D.suites[t.suite].repairs;
const fixes = (name, before, after, language) => section(name, Object.entries(before).map(([n, text]) => h("div", h("div.file", n), diff(text, after[n] || "", language))));
const files = (all, language) => { const list = Object.entries(all || {}); return list.length ? list.map(([name, text]) => h("div", h("div.file", name), code(text, language))) : h("p.soft", "None."); };
function pane(r, x, t) {
  if (r.broke) return h("div.note.o", h("span.strong", "Not judged"), h("span", r.broke));
  const last = r.tries.length - 1, k = Math.min(open.try ?? (open.tab === "answer" || r.passed && !r.miss ? last : r.outcome === "r" && open.tab !== "answer" ? 0 : last), last), a = r.tries[k], y = x.tries[k];
  const verdict = a.passed ? h("div.note.p", h("span.good.strong", icon("check"), ` Passed${a.tests[1] ? ` all ${a.tests[1]} tests` : ""}`))
    : h(`div.note.${k < last && r.passed ? "r" : "x"}`, h("span.strong", `${D.closeness[a.closeness][0]}: ${reasonName(a.reason).toLowerCase()}`), h("span", a.why), h("span.soft.small", `${D.reasons[a.reason][1]} ${D.closeness[a.closeness][1]}`), h("span.soft.small", [a.tests[1] ? `${a.tests[0]} of ${a.tests[1]} tests passed` : "No test got to run", a.fix !== null && a.fix !== undefined && k < last ? `, ${plural(a.fix, "line")} changed for the next try` : "", "."]));
  const tries = r.tries.length > 1 && h("div.row", h("span.seg", r.tries.map((q, i) => h("button", { "aria-pressed": i === k, onclick: () => { open.try = i; paintDetail(); } }, `Try ${i + 1}: ${q.passed ? "passed" : "failed"}`))));
  const facts = h("p.soft.small.num", [time(a.seconds), `${big(a.tokens)} tokens`, a.thinking ? `${big(a.thinking)} of them thinking` : null, a.wait !== null ? `first word after ${time(a.wait)}` : null, `${fmt(a.lines)} lines`, y.calls.length > 1 ? `${y.calls.length} replies` : null].filter(Boolean).join(" · "));
  const inner = {
    answer: () => [repairs(t) && fixes("What it changed in the code it was given", x.before, y.files, t.language), k > 0 && section("What changed since the first try", Object.entries(y.files).map(([n, text]) => h("div", h("div.file", n), diff(x.tries[k - 1].files[n] || "", text, t.language)))), section(k > 0 ? "The whole answer" : "The answer", files(y.files, t.language))],
    tests: () => [y.fails.length > 0 && section(plural(y.fails.length, "failed test"), y.fails.slice(0, 30).map(f => h("div.note.o", h("span.strong", f.name || "Unnamed test"), (f.want !== null && f.want !== undefined) || (f.got !== null && f.got !== undefined) ? h("dl.gloss", { style: { "grid-template-columns": "80px 1fr" } }, h("dt", "Wanted"), h("dd.mono.small", { style: { "white-space": "pre-wrap", "overflow-wrap": "anywhere" } }, String(f.want ?? "–")), h("dt", "Got"), h("dd.mono.small", { style: { "white-space": "pre-wrap", "overflow-wrap": "anywhere" } }, String(f.got ?? "–"))) : f.text && h("span.mono.small", { style: { "white-space": "pre-wrap", "overflow-wrap": "anywhere" } }, String(f.text).slice(0, 1200))))),
      y.errors && y.errors.length > 0 && section("Errors", y.errors.slice(0, 12).map(e => h("div.note.o.mono.small", { style: { "white-space": "pre-wrap", "overflow-wrap": "anywhere" } }, e.where && h("span.dim", e.where), e.text))), section("Everything the test run printed", h("pre.text", y.output || "It printed nothing."))],
    thinking: () => y.calls.map((c, i) => section(y.calls.length > 1 ? `Reply ${i + 1} of ${y.calls.length}${c.why ? `: ${c.why}` : ""}` : "Before the answer", c.thinking ? h("pre.text", { style: { "max-height": "70vh" } }, c.thinking) : h("p.soft", "It answered without thinking out loud."), h("details", h("summary", "The reply itself"), h("pre.text", c.reply || c.error || "Nothing.")))),
    asked: () => y.calls.map((c, i) => section(y.calls.length > 1 ? `Message ${i + 1} of ${y.calls.length}${c.why ? `: ${c.why}` : ""}` : "The message", h("pre.text", { style: { "max-height": "70vh" } }, c.prompt || "Nothing."))),
  }[open.tab]();
  return [tries, verdict, facts, inner];
}
document.addEventListener("keydown", e => {
  if (!sheet.open || e.target.matches("input,select,pre")) return;
  const t = D.tasks[open.task], to = e.key === "ArrowRight" ? t.next : e.key === "ArrowLeft" ? t.prev : undefined;
  if (to !== undefined) detail(to, open.runs);
});
