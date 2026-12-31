// Two models against each other, all pairs at once, and a ranking by what the reader cares about.
const pair = [0, 1];
function compare() {
  const results = shown({ outcomes: false }), rows = byRun(results), runs = rows.map(t => t.run);
  if (runs.length < 2) return h("p.empty", "Choose at least two models, levels or templates to compare.");
  if (!runs.some(r => r.i === pair[0])) pair[0] = runs[0].i;
  if (!runs.some(r => r.i === pair[1]) || pair[0] === pair[1]) pair[1] = runs.find(r => r.i !== pair[0]).i;
  const pickRun = k => h("select", { "aria-label": k ? "Second model" : "First model", onchange: e => { const v = +e.target.value; if (v === pair[1 - k]) pair[1 - k] = pair[k]; pair[k] = v; render(); } },
    runs.map(r => h("option", { value: r.i, selected: r.i === pair[k] }, r.name)));
  const [x, y] = pair.map(i => D.runs[i]), d = duel(x, y, results);
  const tx = rows.find(t => t.run === x), ty = rows.find(t => t.run === y);
  const chips = list => list.length ? h("div.row", list.map(i => h("button.btn", { onclick: () => detail(i, [x.i, y.i]) }, D.tasks[i].title, h("span.dim", lang(D.tasks[i].language))))) : h("p.soft", "None.");
  const versus = [["Solved", "score", pct, 1], ["Right the first time", "firstScore", pct, 1], ["Repaired after errors", "repaired", pct, 1], ["Time per exercise", "each", time, -1], ["Typical exercise (median)", "middle", time, -1], ["Tokens written", "tokens", big, -1], ["of which thinking", "thinking", big, 0], ["Writing speed, tokens/s", "speed", fmt, 1], ["First word after", "wait", time, -1], ["Drafted words accepted", "draft", pct, 1], ["Electricity, Wh", "wh", v => fmt(v, 1), -1]];
  return h("div.grid",
    card("", "Head to head", null, () => h("div.stack", { style: { gap: "18px" } }, h("div.row", pickRun(0), h("span.soft", "against"), pickRun(1)),
      d.n ? [h("p.lede", { style: { margin: 0 } }, "Of ", b(plural(d.n, "exercise")), ` both tried, ${d.both.length} were solved by both and ${d.neither.length} by neither. `, b(x.name), ` alone solved ${d.x.length}, `, b(y.name), ` alone ${d.y.length}. `,
        d.x.length === d.y.length ? "An even match." : ["That is ", b(sure(d)), `: luck alone would give a gap like this ${d.luck > 0.995 ? "nearly always" : `${pct(d.luck)} of the time`}.`]),
      stacks([{ name: "Exercises", text: fmt(d.n), parts: [["Both solved", d.both, "var(--good)"], [`Only ${x.name}`, d.x, x.color], [`Only ${y.name}`, d.y, y.color], ["Neither", d.neither, "var(--axis)"]].map(([name, l, color]) => ({ name, value: l.length, color, text: fmt(l.length) })) }], { share: true }),
      legend([["Both solved", "var(--good)"], [`Only ${x.name}`, x.color], [`Only ${y.name}`, y.color], ["Neither", "var(--axis)"]]),
      h("div.two", h("div.stack", h("h3", `Only ${x.name} solved`), chips(d.x)), h("div.stack", h("h3", `Only ${y.name} solved`), chips(d.y)))] : h("p.soft", "They have no exercise in common."))),
    card("w7", "Figure by figure", "The better one is green.", () => h("div.scroll", h("table", h("thead", h("tr", h("th", ""), h("th.n", who(x)), h("th.n", who(y)))), h("tbody", versus.map(([name, k, f, better]) => {
      const p = tx[k], q = ty[k], win = !better || p === q || p === null || q === null ? 0 : (p > q) === (better > 0) ? 1 : 2;
      return h("tr", h("td", name), h("td.n", h(win === 1 ? "span.best.good" : "span", f(p))), h("td.n", h(win === 2 ? "span.best.good" : "span", f(q))));
    })))), () => [["Figure", x.name, y.name], ...versus.map(([name, k]) => [name, tx[k] === null ? null : +tx[k].toFixed(3), ty[k] === null ? null : +ty[k].toFixed(3)])]),
    h("div.col.w5", card("", "Which languages decide it", "Share solved by the first minus the second, in points.", () => gaps(x, y, results), () => [["Language", x.name, y.name], ...gapRows(x, y, results).map(g => [g.name, pct(g.x), pct(g.y)])]),
      card("", "What matters to you", "Move the sliders. Each figure counts from the worst model here (0) to the best (100), so the ranking is about these models only.", () => ranking(rows))),
    card("", "Every pair", "Exercises the model on the left solved and the model above did not. Read across to see whom it beats.", () => heat({ rows: runs, cols: runs, at: (i, k) => {
      if (i === k) return null;
      const e = duel(runs[i], runs[k], results);
      return { v: e.n ? e.x.length / e.n : null, text: fmt(e.x.length), small: `of ${e.n}`, lines: [[e.x.length, `only ${runs[i].name}`, runs[i].color], [e.y.length, `only ${runs[k].name}`, runs[k].color], [sure(e), ""]], go: () => { pair[0] = runs[i].i; pair[1] = runs[k].i; render(); } };
    } }), () => [["Solved only by", "against", "Exercises"], ...runs.flatMap(p => runs.filter(q => q !== p).map(q => [p.name, q.name, duel(p, q, results).x.length]))]));
}
function gapRows(x, y, results) {
  const at = r => Object.fromEntries(langRows(results.filter(q => q.run === r.i)).map(l => [l.id, l.score])), p = at(x), q = at(y);
  return Object.keys(p).filter(l => p[l] !== null && q[l] !== null).map(l => ({ name: lang(l), x: p[l], y: q[l], gap: p[l] - q[l] })).sort((m, n) => n.gap - m.gap);
}
function gaps(x, y, results) {
  const rows = gapRows(x, y, results);
  if (!rows.length) return null;
  return h("div.stack", legend([[`${x.name} ahead`, x.color], [`${y.name} ahead`, y.color]]), rows.map(g => hint(h("div", { tabindex: 0, style: { display: "grid", "grid-template-columns": "90px 1fr 1fr 52px", "align-items": "center", "font-size": "14px" } }, g.name,
    h("span", { style: { display: "flex", "justify-content": "flex-end", "border-right": "1px solid var(--axis)" } }, g.gap < 0 && h("i", { style: { height: "14px", width: `${-100 * g.gap}%`, background: y.color, "border-radius": "4px 0 0 4px" } })),
    h("span", { style: { display: "flex" } }, g.gap > 0 && h("i", { style: { height: "14px", width: `${100 * g.gap}%`, background: x.color, "border-radius": "0 4px 4px 0" } })),
    h("span.right.num", g.gap ? `${g.gap > 0 ? "+" : "−"}${Math.round(Math.abs(100 * g.gap))}` : "even")), g.name, () => [[pct(g.x), x.name, x.color], [pct(g.y), y.name, y.color]])));
}
const WEIGHTS = [["Solves the most", "score", 1, 60], ["Right the first time", "firstScore", 1, 20], ["Quick to an answer", "each", -1, 20], ["Close when wrong", "close", 1, 0], ["Uses little electricity", "wh", -1, 0]];
const weight = WEIGHTS.map(w => w[3]);
function ranking(rows) {
  const out = h("div");
  const value = (t, k) => k === "close" ? (t.misses.length ? t.misses.filter(r => ["slip", "near"].includes(r.miss.closeness)).length / t.misses.length : 1) : t[k];
  const paint = () => {
    const total = sum(weight) || 1;
    const scored = rows.map(t => ({ t, points: sum(WEIGHTS.map(([, k, way], i) => {
      const all = rows.map(r => value(r, k)).filter(v => v !== null), lo = Math.min(...all), hi = Math.max(...all), v = value(t, k);
      return weight[i] / total * (v === null ? 0 : hi === lo ? 100 : 100 * (way > 0 ? v - lo : hi - v) / (hi - lo));
    })) })).sort((p, q) => q.points - p.points);
    out.replaceChildren(bars(scored.map(({ t, points }) => ({ name: t.run.name, color: t.run.color, value: points, text: fmt(points) })), { max: 100 }));
  };
  paint();
  return h("div.stack", { style: { gap: "20px" } }, h("div.sliders", WEIGHTS.map(([name], i) => { const o = h("output", weight[i]); return h("label", h("span.row", h("span.grow", name), o), h("input", { type: "range", min: 0, max: 100, step: 5, value: weight[i], oninput: e => { weight[i] = +e.target.value; o.textContent = weight[i]; paint(); } })); })), out);
}
