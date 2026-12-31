// A model against itself: what each thinking level gained it, and what that cost.
/** Each model that ran at several levels, the lowest level first. */
function leveled(rows) {
  const place = r => (r.about.efforts || []).indexOf(r.effort);
  return [...new Set(rows.map(t => t.run.model))].map(model => ({
    model, rows: rows.filter(t => t.run.model === model).sort((p, q) => place(q.run) - place(p.run)),
  })).filter(g => g.rows.length > 1);
}
const LEVEL_FIGURES = [["Solved", t => t.score, pct], ["Right the first time", t => t.firstScore, pct],
  ["Time per exercise", t => t.each, time], ["Thinking tokens per exercise", t => t.n ? t.thinking / t.n : null, big],
  ["All tokens per exercise", t => t.n ? t.tokens / t.n : null, big], ["Time per solved exercise", t => t.perSolved, time]];

/** What a step from one level to the next one up did, in words. */
function levelStep(low, high, results) {
  const d = duel(high.run, low.run, results), text = [h("b", `${low.run.effort} to ${high.run.effort}`), ": "];
  if (!d.n) return h("li", icon("next"), h("span", text, "they have no exercise in common."));
  const more = low.each ? high.each / low.each : null;
  return h("li", icon(d.x.length > d.y.length ? "up" : d.x.length < d.y.length ? "down" : "next"), h("span", text,
    `${plural(d.x.length, "exercise")} gained and ${d.y.length} lost`, d.x.length !== d.y.length && ` (${sure(d)})`,
    more && `, at ${fmt(more, 1)} times the time per exercise`, "."));
}
function levels() {
  const results = shown({ outcomes: false }), groups = leveled(byRun(results));
  if (!groups.length) return h("p.empty", "Choose at least two levels of one model.");
  const chart = (title, about, value, text, max) => card("w6", title, about,
    () => columns(groups.map(g => ({ name: g.model, bars: g.rows.map(t => ({ name: t.run.effort, color: t.run.color, value: value(t) })) })), { max, text, label: title }),
    () => [["Model", "Thinking", title], ...groups.flatMap(g => g.rows.map(t => [g.model, t.run.effort, value(t)]))]);
  return h("div.grid",
    chart("Solved at each level", "Lowest level first.", t => t.score, pct, 1),
    chart("Time per exercise at each level", "Lowest level first.", t => t.each, time),
    groups.map(g => card("", g.model, "Is thinking harder worth it for this model?", () => h("div.stack",
      h("div.scroll", h("table", h("thead", h("tr", h("th", ""), g.rows.map(t => h("th.n", h("span.who", h("i.key", { style: { "--c": t.run.color } }), t.run.effort))))),
        h("tbody", LEVEL_FIGURES.map(([name, value, text]) => h("tr", h("td", name), g.rows.map(t => h("td.n", text(value(t))))))))),
      h("ul.points", g.rows.slice(1).map((t, i) => levelStep(g.rows[i], t, results)))),
      () => [["Figure", ...g.rows.map(t => t.run.effort)], ...LEVEL_FIGURES.map(([name, value]) => [name, ...g.rows.map(value)])])));
}
