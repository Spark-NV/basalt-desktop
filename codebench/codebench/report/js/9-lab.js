// A chart of the reader's own: any figure by any grouping, or against any other figure.
const DIMS = { model: ["Model", r => r.R.name], language: ["Language", r => lang(r.T.language)], result: ["Result", r => OUTCOME[r.outcome][0]], cause: ["Cause of the miss", r => r.miss ? reasonName(r.miss.reason) : "No miss"], close: ["How far off", r => r.miss ? D.closeness[r.miss.closeness][0] : "No miss"], tries: ["Tries used", r => `${r.tries.length}`], exercise: ["Exercise", r => `${r.T.title} (${lang(r.T.language)})`] };
if (D.tasks.some(t => t.level)) DIMS.level = ["Difficulty", r => r.T.level || "None given"];
if (D.tasks.some(t => t.topic)) DIMS.topic = ["Topic", r => r.T.topic || "None given"];
if (Object.keys(D.suites).length > 1) DIMS.suite = ["Suite", r => D.suites[r.T.suite].name];
const MEASURES = { passed: ["Solved", r => +r.passed, pct], first: ["Right the first time", r => +r.first, pct], share: ["Tests passed", r => r.share, pct], seconds: ["Time", r => r.seconds, time], tokens: ["Tokens", r => r.tokens, big], thinking: ["Thinking tokens", r => r.thinking_tokens, big], answer: ["Answer tokens", r => r.answer, big], part: ["Share spent thinking", r => r.tokens ? r.thinking_tokens / r.tokens : null, pct], speed: ["Tokens per second", r => r.speed, fmt], wait: ["Wait for the first word", r => r.wait, time], draft: ["Drafts kept", r => r.draft, pct], lines: ["Lines of code", r => r.lines, fmt], fix: ["Lines changed to repair", r => r.outcome === "r" ? r.tries[0].fix : null, fmt], wh: ["Electricity, Wh", r => r.wh, v => fmt(v, 2)], tests: ["Time to run the tests", r => r.test_seconds, time], prompt: ["Tokens read", r => r.prompt_tokens, big] };
const WAYS = { mean: ["Average", mean], median: ["Typical (median)", median], sum: ["Total", sum], max: ["Highest", a => a.length ? Math.max(...a) : null], min: ["Lowest", a => a.length ? Math.min(...a) : null], count: ["Number of results", a => a.length] };
const bench = { kind: "groups", dim: "language", split: "model", measure: "tokens", way: "median", x: "tokens", y: "seconds" };
const RECIPES = [["Tokens by language", { kind: "groups", dim: "language", split: "model", measure: "tokens", way: "median" }], ["Does speed drop with length?", { kind: "dots", x: "tokens", y: "speed" }], ["Code length by result", { kind: "groups", dim: "result", split: "model", measure: "lines", way: "median" }], ["Time by cause", { kind: "groups", dim: "cause", split: "", measure: "seconds", way: "mean" }], ["Slowest exercises", { kind: "groups", dim: "exercise", split: "", measure: "seconds", way: "mean" }], ["Thinking against tests passed", { kind: "dots", x: "thinking", y: "share" }]];
function lab() {
  const results = shown().filter(r => !r.broke), set = (k, v) => { bench[k] = v; render(); };
  const choose = (k, name, from, none) => h("label.stack.small.soft", { style: { gap: "4px" } }, name, h("select", { onchange: e => set(k, e.target.value) }, none && h("option", { value: "", selected: !bench[k] }, none), Object.entries(from).map(([id, [n]]) => h("option", { value: id, selected: bench[k] === id }, n))));
  const f = MEASURES[bench.measure], groups = bench.kind === "groups";
  const title = groups ? `${bench.way === "count" ? "Number of results" : `${f[0]}, ${WAYS[bench.way][0].toLowerCase()}`} by ${DIMS[bench.dim][0].toLowerCase()}` : `${MEASURES[bench.y][0]} against ${MEASURES[bench.x][0].toLowerCase()}`;
  return [h("section.card", h("div.stack", { style: { gap: "16px" } }, h("div.row", h("span.soft.small", "Start from"), RECIPES.map(([name, r]) => h("button.btn", { onclick: () => { Object.assign(bench, r); render(); } }, name))),
    h("div.row", { style: { gap: "14px", "align-items": "flex-end" } }, h("span.seg", [["groups", "Bars by group"], ["dots", "One dot for each result"]].map(([k, name]) => h("button", { "aria-pressed": bench.kind === k, onclick: () => set("kind", k) }, name))),
      groups ? [choose("measure", "Show", MEASURES), choose("way", "As", WAYS), choose("dim", "For each", DIMS), choose("split", "Split by", DIMS, "Nothing")] : [choose("y", "Up", MEASURES), choose("x", "Across", MEASURES)]))),
  groups ? card("", title, null, () => labGroups(results, f), () => labTable(results, f)) : card("", title, "Click a dot to open its exercise.", () => { const X = MEASURES[bench.x], Y = MEASURES[bench.y], p = results.filter(r => X[1](r) !== null && Y[1](r) !== null); return p.length ? [legend(shownRuns().map(r => [r.name, r.color])), dots(p.map(r => point(r, X[1](r), Y[1](r), [[Y[2](Y[1](r)), Y[0]], [X[2](X[1](r)), X[0]], [OUTCOME[r.outcome][0], ""]])), { xText: X[2], yText: Y[2], xName: X[0], yName: Y[0], label: title, yMax: ["passed", "first", "share", "part"].includes(bench.y) ? 1 : null })] : null; },
    () => [["Exercise", "Model", MEASURES[bench.x][0], MEASURES[bench.y][0]], ...results.map(r => [`${r.T.title} (${lang(r.T.language)})`, r.R.name, MEASURES[bench.x][1](r), MEASURES[bench.y][1](r)])])];
}
function labData(results, f) {
  const by = DIMS[bench.dim][1], split = bench.split && bench.split !== bench.dim ? DIMS[bench.split][1] : () => "", way = WAYS[bench.way][1];
  const outer = [...new Set(results.map(by))], inner = [...new Set(results.map(split))];
  const at = (o, i) => { const v = results.filter(r => by(r) === o && split(r) === i).map(f[1]).filter(x => x !== null && x !== undefined); return v.length ? way(v) : null; };
  return { rows: outer.map(o => ({ name: o, values: inner.map(i => at(o, i)) })), inner };
}
function labGroups(results, f) {
  const { rows, inner } = labData(results, f), show = bench.way === "count" ? fmt : f[2];
  if (!rows.length) return null;
  const colors = inner.map((name, i) => bench.split === "model" ? (D.runs.find(r => r.name === name) || {}).color : `var(--s${Math.min(i, 8)})`);
  const sorted = ["language"].includes(bench.dim) ? rows.sort((p, q) => p.name.localeCompare(q.name)) : rows.sort((p, q) => Math.max(...q.values.map(v => v ?? -1)) - Math.max(...p.values.map(v => v ?? -1)));
  if (inner.length > 8) return h("p.empty", "That split has too many parts to draw. Open the table instead, or choose another.");
  if (inner.length === 1 || rows.length > 9) return h("div.stack", { style: { gap: "14px" } }, legend(inner.map((n, i) => [n, colors[i]])), bars(sorted.flatMap(r => r.values.map((v, i) => v === null ? null : { name: inner.length > 1 ? `${r.name}, ${inner[i]}` : r.name, color: inner.length > 1 ? colors[i] : bench.dim === "model" ? (D.runs.find(x => x.name === r.name) || {}).color : null, value: v, text: show(v) })).filter(Boolean)));
  return [legend(inner.map((n, i) => [n, colors[i]])), columns(sorted.map(r => ({ name: r.name, bars: inner.map((n, i) => ({ name: n, color: colors[i], value: r.values[i] })) })), { text: show, label: "Your own chart" })];
}
const labTable = (results, f) => { const { rows, inner } = labData(results, f); return [[DIMS[bench.dim][0], ...inner.map(n => n || f[0])], ...rows.map(r => [r.name, ...r.values.map(v => v === null ? null : +v.toFixed(3))])]; };
