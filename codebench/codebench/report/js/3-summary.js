// What a hurried reader wants first: who won, by how much, and whether to believe it.
const go = changes => { Object.assign(state, changes); render(true); };
const b = x => h("b", x);
/** The runs best at something, and all that share the place. */
function top(rows, key, low) {
  const have = rows.filter(r => r[key] !== null && r[key] !== undefined);
  if (!have.length) return [];
  const best = (low ? Math.min : Math.max)(...have.map(r => r[key]));
  return have.filter(r => r[key] === best);
}
const names = rows => listing(rows.map(r => r.run.name));
/** Two runs over the exercises both did. */
function duel(x, y, results = shown({ outcomes: false })) {
  const a = {}, out = { both: [], neither: [], x: [], y: [] };
  results.filter(r => r.run === x.i && !r.broke).forEach(r => { a[r.task] = r; });
  results.filter(r => r.run === y.i && !r.broke && a[r.task]).forEach(r => {
    out[a[r.task].passed ? (r.passed ? "both" : "x") : r.passed ? "y" : "neither"].push(r.task);
  });
  out.n = out.both.length + out.neither.length + out.x.length + out.y.length;
  out.luck = luck(out.x.length, out.y.length);
  return out;
}
const sure = d => d.luck < 0.05 ? "a real difference" : d.luck < 0.2 ? "probably a real difference" : "too close to call";

function headline(rows) {
  if (!rows.length) return "No results for these filters";
  if (rows.length === 1) return `${rows[0].run.name} solved ${rows[0].solved} of ${rows[0].n}`;
  if (uneven()) return `${rows.length} runs that took different exercises`;
  const best = top(rows, "score");
  if (best.length === rows.length) return `${rows.length === 2 ? "Both" : `All ${rows.length}`} ${LEVELS ? "runs" : "models"} solved the same share: ${pct(best[0].score)}`;
  return best.length > 1 ? `${names(best)} tie for first with ${pct(best[0].score)}` : `${best[0].run.name} solved the most: ${best[0].solved} of ${best[0].n}`;
}
function findings(rows, results) {
  const out = [], add = (name, ...what) => out.push(h("li", icon(name), h("span", what)));
  if (!rows.length) return null;
  const order = [...rows].sort((p, q) => q.score - p.score || p.perSolved - q.perSolved);
  if (rows.length > 1 && order[0].score > order[1].score) {
    const d = duel(order[0].run, order[1].run, results);
    if (d.n) add("star", b(order[0].run.name), " against ", b(order[1].run.name), `: ${plural(d.x.length, "exercise")} only the first solved, ${d.y.length} only the second. That is `, b(sure(d)),
      d.luck >= 0.05 ? ". More exercises would settle it." : ".");
  }
  const quick = top(rows, "perSolved", true)[0], slow = top(rows, "perSolved")[0];
  if (rows.length > 1 && quick && slow !== quick && slow.perSolved > quick.perSolved * 1.15)
    add("next", b(quick.run.name), " was the quickest: ", b(time(quick.perSolved)), ` of work per solved exercise, against ${time(slow.perSolved)} for ${slow.run.name}.`);
  for (const r of rows.slice(0, 5)) {
    const own = langRows(results.filter(x => x.run === r.run.i)).filter(l => l.n >= 3);
    if (own.length < 2) continue;
    const worst = Math.min(...own.map(l => l.score)), best = Math.max(...own.map(l => l.score));
    const low = own.filter(l => l.score === worst), high = own.filter(l => l.score === best);
    if (worst < best && Math.min(low.length, high.length) < 3) add("down", b(r.run.name), low.length < 3 && [" was weakest in ", b(listing(low.map(l => lang(l.id)))), ` (${pct(worst)})`], low.length < 3 && high.length < 3 && " and", high.length < 3 && ` ${low.length < 3 ? "" : "was "}strongest in ${listing(high.map(l => lang(l.id)))} (${pct(best)})`, ".");
  }
  const lost = rows.flatMap(r => r.misses);
  if (lost.length) {
    const close = lost.filter(r => ["slip", "near"].includes(r.miss.closeness)).length, count = countBy(lost, r => r.miss.reason);
    add("x", `Of ${plural(lost.length, "miss", "misses")}, `, b(`${close} came close`), `: a tiny slip or a near miss. The most common cause was `, b(reasonName(count[0][0]).toLowerCase()), ` (${count[0][1]}).`);
  }
  const back = rows.filter(r => r.repaired !== null), fixed = sum(rows.map(r => r.solved - r.first)), chances = sum(rows.map(r => r.n - r.first));
  if (back.length && chances) add("retry", `Shown the test errors, the models repaired `, b(`${fixed} of ${chances}`), " exercises they had failed at first.");
  const tasks = shownTasks().filter(t => rows.every(r => cell[`${r.run.i}-${t.i}`] && !cell[`${r.run.i}-${t.i}`].broke));
  const none = tasks.filter(t => rows.every(r => !cell[`${r.run.i}-${t.i}`].passed));
  if (rows.length > 1 && tasks.length) add("hex", none.length ? [b(plural(none.length, "exercise")), ` beat every model: ${listing(none.slice(0, 4).map(t => `${t.title} (${lang(t.language)})`))}${none.length > 4 ? " and more" : ""}.`] : "Every exercise was solved by at least one model.");
  return h("ul.points", out);
}
const countBy = (a, f) => Object.entries(a.reduce((m, x) => { const k = f(x); m[k] = (m[k] || 0) + 1; return m; }, {})).sort((p, q) => q[1] - p[1]);
const langRows = results => [...new Set(D.tasks.map(t => t.language))].sort((p, q) => lang(p).localeCompare(lang(q))).map(id => ({ id, ...tally(results.filter(r => r.T.language === id)) }));

const outcomeParts = t => [["p", t.first], ["r", t.solved - t.first], ["x", t.failed]].map(([k, value]) => ({
  name: OUTCOME[k][0], value, color: { p: "var(--good)", r: "var(--warn)", x: "var(--bad)" }[k], text: fmt(value) }));
const outcomeLegend = () => legend([[OUTCOME.p[0], "var(--good)"], [OUTCOME.r[0], "var(--warn)"], [OUTCOME.x[0], "var(--bad)"]]);

function modelCard(t) {
  const fact = (name, value) => value !== "–" && [h("dt", name), h("dd", value)];
  return h("section.model",
    h("div.name", h("i.key", { style: { "--c": t.run.color } }), h("span", t.run.name)),
    h("div", h("span.big", pct(t.score), h("small", `solved ${t.solved} of ${t.n}`))),
    h("div.split", { role: "img", "aria-label": `${t.first} first try, ${t.solved - t.first} on the retry, ${t.failed} failed` },
      outcomeParts(t).filter(p => p.value).map(p => h("i", { title: `${p.name}: ${p.text}`, style: { "--c": p.color, flex: p.value } }))),
    h("dl.facts", fact("Right the first time", pct(t.firstScore)), fact("Repaired after seeing errors", pct(t.repaired)),
      fact("Time per exercise", time(t.each)), fact("Total working time", time(t.seconds)), fact("Writing speed", t.speed ? `${fmt(t.speed)} tokens/s` : "–"),
      fact("Tokens per exercise", big(t.tokens / t.n)), fact("Electricity", t.wh === null ? "–" : `${fmt(t.wh, 1)} Wh`), t.broke > 0 && fact("Not judged (tool trouble)", fmt(t.broke))));
}
/** Exercises solved as the clock runs. */
function race(rows, results) {
  return rows.map(t => {
    const own = results.filter(r => r.run === t.run.i && !r.broke).sort((p, q) => p.started - q.started);
    let at = 0, n = 0;
    return { name: t.run.name, color: t.run.color, step: true, points: [[0, 0], ...own.map(r => [(at += r.seconds + r.test_seconds) / 60, n += r.passed ? 1 : 0])] };
  });
}
const BOARD = [["Model", t => t.run.name, t => who(t.run)], ["Solved", t => t.score, t => pct(t.score), 1], ["First try", t => t.firstScore, t => pct(t.firstScore), 1],
  ["Repaired", t => t.repaired, t => pct(t.repaired), 1], ["Time each", t => t.each, t => time(t.each), -1], ["Time per solve", t => t.perSolved, t => time(t.perSolved), -1],
  ["Tokens each", t => t.tokens / t.n, t => big(t.tokens / t.n), -1], ["Tokens/s", t => t.speed, t => fmt(t.speed), 1], ["Wh per solve", t => t.wh === null || !t.solved ? null : t.wh / t.solved, t => t.wh === null || !t.solved ? "–" : fmt(t.wh / t.solved, 2), -1],
  ["Close misses", t => t.misses.length ? t.misses.filter(r => ["slip", "near"].includes(r.miss.closeness)).length / t.misses.length : null, t => t.misses.length ? pct(t.misses.filter(r => ["slip", "near"].includes(r.miss.closeness)).length / t.misses.length) : "–", 1]];
const sorts = {};
/** A table that sorts by its heads. columns: [name, value, show, better (1 more, -1 less, "text" for words that sort by a number)] */
function sortable(id, columns, rows, onRow, mark, start = [1, -1]) {
  const box = h("div.scroll");
  const paint = () => {
    const by = sorts[id] ||= start, [c, dir] = by;
    const val = r => columns[c][1](r);
    const order = [...rows].sort((p, q) => { const x = val(p), y = val(q); return x === y ? 0 : x === null || x === undefined ? 1 : y === null || y === undefined ? -1 : (x < y ? -1 : 1) * dir; });
    const best = mark && columns.map(col => { const v = rows.map(col[1]).filter(x => typeof x === "number"); return typeof col[3] !== "number" || rows.length < 2 || new Set(v).size < 2 ? null : (col[3] > 0 ? Math.max : Math.min)(...v); });
    const isNumber = columns.map(col => col[3] !== "text" && rows.some(r => typeof col[1](r) === "number"));
    box.replaceChildren(h("table", h("thead", h("tr", columns.map((col, i) => h(isNumber[i] ? "th.n" : "th", { "aria-sort": i === c ? (dir > 0 ? "ascending" : "descending") : null },
      h("button", { onclick: () => { sorts[id] = i === c ? [c, -dir] : [i, isNumber[i] ? -1 : 1]; paint(); } }, col[0], i === c && [" ", icon(dir > 0 ? "up" : "down")]))))),
      h("tbody", order.map(r => h(onRow ? "tr.go" : "tr", { onclick: onRow && (() => onRow(r)) }, columns.map((col, i) => h(isNumber[i] ? "td.n" : "td", best && best[i] !== null && col[1](r) === best[i] ? h("span.best.good", col[2](r)) : col[2](r))))))));
  };
  paint();
  return box;
}
/** Easiest suite first. */
function suiteGrid(rows, results) {
  const suites = Object.keys(D.suites).filter(k => results.some(r => r.T.suite === k)).sort((p, q) => D.suites[p].difficulty - D.suites[q].difficulty);
  if (suites.length < 2) return null;
  const at = (t, k) => tally(results.filter(r => r.run === t.run.i && r.T.suite === k && !r.broke));
  return h("div.grid", card("", "Solved in each suite", "Easiest suite first. Each square shows the share solved, with the count under it. Click one to see its exercises.", () => heat({
    rows: rows.map(t => ({ name: t.run.name, node: who(t.run) })), cols: suites.map(k => ({ name: `${D.suites[k].name} (${D.suites[k].difficulty_word.toLowerCase()})` })),
    at: (i, k) => {
      const v = at(rows[i], suites[k]);
      return v.n ? { v: v.score, text: pct(v.score), small: `${v.solved}/${v.n}`, go: () => go({ view: "exercises", runs: [rows[i].run.i], suites: [suites[k]] }), lines: [[pct(v.score), "solved"], [pct(v.firstScore), "right the first time"], [time(v.each), "per exercise"], [big(v.tokens / v.n), "tokens per exercise"]] } : null;
    } }),
    () => [["Model", ...suites.map(k => D.suites[k].name)], ...rows.map(t => [t.run.name, ...suites.map(k => { const v = at(t, k); return v.n ? +(100 * v.score).toFixed(1) : null; })])]));
}
function summary() {
  const results = shown({ outcomes: false }), rows = byRun(results);
  if (!rows.length) return h("p.empty", "No results for these filters.");
  return [
    h("div.grid", card("w7", "What stands out", null, () => findings(rows, results)), h("div.col.w5",
      card("", "How sure is each score?", "The dot is the score. The bar is where the true score likely lies: where bars overlap a lot, the order could still change.", () => doubt(rows),
        () => [["Model", "Solved", "Of", "Score %", "Low %", "High %"], ...rows.map(t => [t.run.name, t.solved, t.n, +(100 * t.score).toFixed(1), +(100 * t.range[0]).toFixed(1), +(100 * t.range[1]).toFixed(1)])]),
      card("", "Solved, repaired or failed", null, () => [outcomeLegend(), stacks(rows.map(t => ({ name: t.run.name, color: t.run.color, text: fmt(t.n), parts: outcomeParts(t).map(p => ({ ...p, go: () => go({ view: "exercises", runs: [t.run.i], outcomes: [Object.keys(OUTCOME).find(k => OUTCOME[k][0] === p.name)] }) })) })), { share: true })],
        () => [["Model", "First try", "On the retry", "Failed"], ...rows.map(t => [t.run.name, t.first, t.solved - t.first, t.failed])]))),
    suiteGrid(rows, results),
    h("div.models", rows.map(modelCard)),
    h("div.grid", card("", "The race", "Exercises solved as each model's own clock runs. Steeper is quicker; higher is better.", () => [legend(rows.map(t => [t.run.name, t.run.color]), true), lines(race(rows, results), { label: "Exercises solved over time", xName: "minutes worked", yName: "solved", xText: v => fmt(v, v % 1 ? 1 : 0) })],
        () => [["Model", "Minutes", "Solved"], ...race(rows, results).flatMap(l => l.points.map(p => [l.name, +p[0].toFixed(2), p[1]]))]),
      card("", "Side by side", "Click a heading to sort. The best figure of each column is green.", () => sortable("board", BOARD, rows, null, true),
        () => [BOARD.map(c => c[0]), ...rows.map(t => BOARD.map(c => { const v = c[1](t); return typeof v === "number" ? +v.toFixed(3) : v; }))])),
  ];
}
