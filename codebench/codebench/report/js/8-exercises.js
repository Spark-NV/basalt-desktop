// Every exercise: as a grid with a column for each model, or as a list with every figure.
const look = { on: "grid", sort: "language" };
function exercises() {
  const runs = shownRuns().filter(r => D.results.some(x => x.run === r.i)), ok = new Set(shown().map(r => r.task)), tasks = shownTasks().filter(t => ok.has(t.i)), results = shown();
  const bar = h("div.row", h("span.seg", [["grid", "Grid"], ["list", "List with every figure"]].map(([k, name]) => h("button", { "aria-pressed": look.on === k, onclick: () => { look.on = k; render(); } }, name))),
    look.on === "grid" && h("label.row.small.soft", "Order", h("select", { onchange: e => { look.sort = e.target.value; render(); } }, [["language", "Language"], ["title", "Name"], ["hard", "Hardest first"], ["split", "Most disagreement"], ["slow", "Slowest first"]].map(([k, name]) => h("option", { value: k, selected: look.sort === k }, name)))),
    h("span.soft.small", plural(tasks.length, "exercise")), h("span.grow"), h("button.btn", { onclick: () => download("code-bench-results.csv", csv(rawRows(results)), "text/csv") }, icon("save"), "All figures as CSV"));
  if (!tasks.length) return [bar, h("p.empty", "No exercise matches these filters.")];
  return [bar, look.on === "grid" ? grid(tasks, runs) : list(results)];
}
const solvedBy = (t, runs) => { const l = runs.map(r => cell[`${r.i}-${t.i}`]).filter(r => r && !r.broke); return { n: l.length, k: l.filter(r => r.passed).length, seconds: mean(l.map(r => r.seconds)) || 0 }; };
function grid(tasks, runs) {
  const by = { language: t => [lang(t.language), t.title], title: t => [t.title], hard: t => { const x = solvedBy(t, runs); return [x.n ? x.k / x.n : 2, -x.seconds]; }, split: t => { const x = solvedBy(t, runs); return [x.n ? Math.abs(x.k / x.n - 0.5) : 2]; }, slow: t => [-solvedBy(t, runs).seconds] }[look.sort];
  const order = tasks.map(t => [by(t), t]).sort(([p], [q]) => { for (let i = 0; i < p.length; i++) if (p[i] !== q[i]) return p[i] < q[i] ? -1 : 1; return 0; }).map(x => x[1]);
  const match = new Set(shown().map(r => r.i));
  order.forEach((t, i) => { t.next = order[(i + 1) % order.length].i; t.prev = order[(i + order.length - 1) % order.length].i; });
  return h("section.card", h("div.legend", Object.entries(OUTCOME).slice(0, 3).map(([k, [name, i]]) => h(`span.${{ p: "good", r: "warn", x: "bad" }[k]}`, icon(i), name)), h("span", "The time is the model's own.")), h("div.scroll", h("table.matrix", h("thead", h("tr", h("th", "Exercise"), h("th", "Language"), h("th.n", "Solved by"), runs.map(r => h("th", who(r))))),
    h("tbody", order.map(t => { const x = solvedBy(t, runs); return h("tr", h("td", h("button", { onclick: () => detail(t.i), title: t.blurb }, h("span.strong", t.title))), h("td.soft", lang(t.language), t.level && ` · ${t.level}`), h("td.n.soft", `${x.k}/${x.n}`), runs.map(run => {
      const r = cell[`${run.i}-${t.i}`];
      if (!r) return h("td.c", h("span.cell.o", "Not run"));
      return h("td.c", hint(h(`button.cell.${r.outcome}`, { style: match.has(r.i) ? {} : { opacity: 0.35 }, onclick: () => detail(t.i, [run.i]) }, icon(OUTCOME[r.outcome][1]), r.miss ? (r.outcome === "x" ? D.closeness[r.miss.closeness][0] : "Repaired") : r.broke ? "Not judged" : "Solved", h("span.s", time(r.seconds))), `${t.title}, ${run.name}`,
        () => [[OUTCOME[r.outcome][0], ""], r.miss && [reasonName(r.miss.reason), r.outcome === "r" ? "at first" : ""], r.miss && ["", r.miss.why], r.outcome === "r" && r.tries[0].fix !== null && [plural(r.tries[0].fix, "line"), "changed to repair it"], [big(r.tokens), "tokens"], r.broke && ["", r.broke]]));
    })); })))));
}
const FIGURES = [["Exercise", r => r.T.title, r => h("span.strong", r.T.title)], ["Language", r => lang(r.T.language)], ["Model", r => r.R.name, r => who(r.R)], ["Result", r => "prxo".indexOf(r.outcome), outcomeWord, "text"],
  ["Cause", r => r.miss ? reasonName(r.miss.reason) : null], ["How far off", r => r.miss ? CLOSE.indexOf(r.miss.closeness) : null, r => r.miss ? D.closeness[r.miss.closeness][0] : "–", "text"], ["Tests passed", r => r.share, r => pct(r.share)],
  ["Time", r => r.seconds, r => time(r.seconds)], ["First word", r => r.wait, r => time(r.wait)], ["Tokens", r => r.tokens, r => fmt(r.tokens)], ["Thinking", r => r.thinking_tokens, r => fmt(r.thinking_tokens)], ["Read", r => r.prompt_tokens, r => fmt(r.prompt_tokens)],
  ["Tokens/s", r => r.speed, r => fmt(r.speed)], ["Drafts kept", r => r.draft, r => pct(r.draft)], ["Lines", r => r.lines, r => fmt(r.lines)], ["Wh", r => r.wh, r => fmt(r.wh, 2)], ["Test time", r => r.test_seconds, r => time(r.test_seconds)]];
const list = results => h("section.card", sortable("figures", FIGURES.map(([n, v, f, words]) => [n, v, f || (r => v(r) ?? "–"), words]), results, r => detail(r.task, [r.run])));
const rawRows = results => [["exercise", "suite", "language", "level", "model", "effort", "chat_template", "result", "cause", "how_far_off", "what_the_tests_said", "tests_passed", "tests", "tries", "lines_changed_to_repair", "seconds", "test_seconds", "first_word_seconds", "tokens", "thinking_tokens", "prompt_tokens", "tokens_per_second", "watt_hours", "lines_of_code"],
  ...results.map(r => { const l = r.tries[r.tries.length - 1]; return [r.T.id, r.T.suite, r.T.language, r.T.level, r.R.model, r.R.effort || "default", templateOf(r.R), OUTCOME[r.outcome][0], r.miss && reasonName(r.miss.reason), r.miss && D.closeness[r.miss.closeness][0], r.miss && r.miss.why, l && l.tests[0], l && l.tests[1], r.tries.length, r.outcome === "r" ? r.tries[0].fix : null, r.seconds, r.test_seconds, r.wait, r.tokens, r.thinking_tokens, r.prompt_tokens, r.speed, r.wh, r.lines]; })];
