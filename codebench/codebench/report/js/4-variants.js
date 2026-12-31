// A model against itself: what each thinking level or chat template gained it, and what that cost.
const LEVEL = {
  of: r => r.effort, place: r => -(r.about.efforts || []).indexOf(r.effort), same: r => TEMPLATES ? `${templateOf(r)} template` : "",
  column: "Thinking", solved: "Solved at each level", time: "Time per exercise at each level", order: "Lowest level first.",
  ask: "Is thinking harder worth it for this model?", none: "Choose at least two levels of one model.",
};
const TEMPLATE = {
  of: templateOf, place: r => r.template ? 1 : 0, same: r => LEVELS ? r.effort || "" : "",
  column: "Chat template", solved: "Solved with each template", time: "Time per exercise with each template", order: "The model's own template first.",
  ask: "What does another chat template change for this model?", none: "Choose at least two chat templates of one model.",
};
/** Each model that ran in several ways that differ in this alone, in their order. */
function variantsOf(rows, by) {
  const name = t => t.run.model + (by.same(t.run) ? ` (${by.same(t.run)})` : "");
  return [...new Set(rows.map(name))].map(model => ({
    model, rows: rows.filter(t => name(t) === model).sort((p, q) => by.place(p.run) - by.place(q.run)),
  })).filter(g => g.rows.length > 1);
}
const perExercise = key => t => t.n ? t[key] / t.n : null;
const VARIANT_FIGURES = [["Solved", t => t.score, pct], ["Right the first time", t => t.firstScore, pct],
  ["Time per exercise", t => t.each, time], ["Thinking tokens per exercise", perExercise("thinking"), big],
  ["All tokens per exercise", perExercise("tokens"), big], ["Time per solved exercise", t => t.perSolved, time]];

/** What a step from one to the next did, in words. */
function variantStep(from, to, results, by) {
  const d = duel(to.run, from.run, results), text = [h("b", `${by.of(from.run)} to ${by.of(to.run)}`), ": "];
  if (!d.n) return h("li", icon("next"), h("span", text, "they have no exercise in common."));
  const more = from.each ? to.each / from.each : null;
  return h("li", icon(d.x.length > d.y.length ? "up" : d.x.length < d.y.length ? "down" : "next"), h("span", text,
    `${plural(d.x.length, "exercise")} gained and ${d.y.length} lost`, d.x.length !== d.y.length && ` (${sure(d)})`,
    more && `, at ${fmt(more, 1)} times the time per exercise`, "."));
}
function variantView(by) {
  const results = shown({ outcomes: false }), groups = variantsOf(byRun(results), by);
  if (!groups.length) return h("p.empty", by.none);
  const chart = (title, value, text, max) => card("w6", title, by.order,
    () => columns(groups.map(g => ({ name: g.model, bars: g.rows.map(t => ({ name: by.of(t.run), color: t.run.color, value: value(t) })) })), { max, text, label: title }),
    () => [["Model", by.column, title], ...groups.flatMap(g => g.rows.map(t => [g.model, by.of(t.run), value(t)]))]);
  return h("div.grid",
    chart(by.solved, t => t.score, pct, 1),
    chart(by.time, t => t.each, time),
    groups.map(g => card("", g.model, by.ask, () => h("div.stack",
      h("div.scroll", h("table", h("thead", h("tr", h("th", ""), g.rows.map(t => h("th.n", h("span.who", h("i.key", { style: { "--c": t.run.color } }), by.of(t.run)))))),
        h("tbody", VARIANT_FIGURES.map(([name, value, text]) => h("tr", h("td", name), g.rows.map(t => h("td.n", text(value(t))))))))),
      h("ul.points", g.rows.slice(1).map((t, i) => variantStep(g.rows[i], t, results, by)))),
      () => [["Figure", ...g.rows.map(t => by.of(t.run))], ...VARIANT_FIGURES.map(([name, value]) => [name, ...g.rows.map(value)])])));
}
const levels = () => variantView(LEVEL), templates = () => variantView(TEMPLATE);
