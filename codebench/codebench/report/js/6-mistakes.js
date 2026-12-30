// Why tries failed, and how close they were.
const closeColor = k => `var(--c${CLOSE.indexOf(k)})`;
const missWhich = { on: "all" };
function mistakes() {
  const results = shown(), everyone = byRun(results), pickMiss = r => missWhich.on === "all" ? r.miss : missWhich.on === "final" ? r.outcome === "x" : r.outcome === "r";
  const rows = everyone.map(t => ({ ...t, list: results.filter(r => r.run === t.run.i && r.miss && pickMiss(r)) })), all = rows.flatMap(t => t.list);
  const groups = rows.map(t => ({ name: t.run.name, node: who(t.run), list: t.list, go: { runs: [t.run.i] } }));
  const which = h("div.row", h("span.seg", [["all", "Every miss"], ["final", "Failed for good"], ["repaired", "Repaired on the retry"]].map(([k, name]) => h("button", { "aria-pressed": missWhich.on === k, onclick: () => { missWhich.on = k; render(); } }, name))),
    h("span.soft.small", "A miss is an exercise failed for good, or one that needed the retry."));
  if (!all.length) return [which, h("p.empty", "Nothing failed for these filters.")];
  const parts = rows.map(t => ({ name: t.run.name, color: t.run.color, text: fmt(t.list.length), parts: CLOSE.map(k => { const n = t.list.filter(r => r.miss.closeness === k).length; return { name: D.closeness[k][0], value: n, color: closeColor(k), text: fmt(n) }; }) }));
  const fixes = results.filter(r => r.outcome === "r" && r.tries[0].fix !== null && r.tries[0].fix !== undefined), sizes = [["1 line", 1, 1], ["2 to 3", 2, 3], ["4 to 10", 4, 10], ["11 to 30", 11, 30], ["Over 30", 31, 1e9]];
  const fixGroups = sizes.map(([name, lo, hi]) => ({ name, bars: everyone.map(t => ({ name: t.run.name, color: t.run.color, value: fixes.filter(r => r.run === t.run.i && r.tries[0].fix >= lo && r.tries[0].fix <= hi).length })) }));
  const shares = [["None", -1, 0], ["1 to 49%", 0, 0.5], ["50 to 79%", 0.5, 0.8], ["80 to 99%", 0.8, 0.9999]].map(([name, lo, hi]) => ({ name, bars: rows.map(t => ({ name: t.run.name, color: t.run.color, value: t.list.filter(r => { const x = r.miss.tests, v = x[1] ? x[0] / x[1] : null; return v !== null && (lo < 0 ? v === 0 : v > 0 && v >= lo && v < hi); }).length })) }));
  const none = all.filter(r => !r.miss.tests[1]).length;
  return [which, h("div.grid",
    card("w6", "How far off were they?", "From a slip of a line or two to nowhere near.", () => [legend(CLOSE.map(k => [D.closeness[k][0], closeColor(k)])), stacks(parts, { share: true }), h("dl.gloss", { style: { "margin-top": "18px" } }, CLOSE.map(k => [h("dt", D.closeness[k][0]), h("dd", D.closeness[k][1])]))],
      () => [["Model", ...CLOSE.map(k => D.closeness[k][0])], ...rows.map(t => [t.run.name, ...CLOSE.map(k => t.list.filter(r => r.miss.closeness === k).length)])]),
    card("w6", "What went wrong", "Every model together. Click one to see its exercises.", () => bars(countBy(all, r => r.miss.reason).map(([k, n]) => ({ name: reasonName(k), value: n, text: fmt(n), lines: [[fmt(n), `of ${all.length} misses`], [D.reasons[k][1], ""]], go: () => go({ view: "exercises", reasons: [k] }) }))), () => causeTable([{ name: "Misses", list: all }])),
    card("", "Causes by model", "Models fail in their own ways. Click a square for the exercises behind it.", () => causes(groups), () => causeTable(groups)),
    card("w6", "How big was the repair?", "Lines changed between the failed first try and the one that passed. One line means it was nearly there.", () => fixes.length ? [legend(everyone.map(t => [t.run.name, t.run.color])), columns(fixGroups, { label: "Size of repairs" })] : null, () => [["Lines changed", ...everyone.map(t => t.run.name)], ...fixGroups.map(g => [g.name, ...g.bars.map(x => x.value)])]),
    card("w6", "How much of it worked?", `Tests passed on the tries that missed.${none ? ` ${plural(none, "try", "tries")} did not get as far as running tests.` : ""}`, () => [legend(rows.map(t => [t.run.name, t.run.color])), columns(shares, { label: "Share of tests passed on failed tries" })], () => [["Tests passed", ...rows.map(t => t.run.name)], ...shares.map(g => [g.name, ...g.bars.map(x => x.value)])]),
    card("", "Every miss in one line", "Closest first. Click one for the code, the test output and what the model was thinking.", () => sortable("misses", [
      ["How far off", r => CLOSE.indexOf(r.miss.closeness), r => h("span.who.nowrap", h("i.key", { style: { "--c": closeColor(r.miss.closeness) } }), D.closeness[r.miss.closeness][0]), "text"],
      ["Exercise", r => r.T.title, r => [r.T.title, " ", h("span.dim", lang(r.T.language))]], ["Model", r => r.R.name, r => who(r.R)], ["Cause", r => reasonName(r.miss.reason), r => reasonName(r.miss.reason)],
      ["What the tests said", r => r.miss.why, r => h("span.soft", { style: { "overflow-wrap": "anywhere" } }, r.miss.why)], ["Tests", r => r.miss.tests[1] ? r.miss.tests[0] / r.miss.tests[1] : -1, r => r.miss.tests[1] ? `${r.miss.tests[0]}/${r.miss.tests[1]}` : "–"],
      ["In the end", r => r.outcome, outcomeWord]], all, r => detail(r.task, [r.run]), false, [0, 1]),
    () => [["Exercise", "Language", "Model", "How far off", "Cause", "What the tests said", "Tests passed", "Tests", "In the end"], ...all.map(r => [r.T.title, lang(r.T.language), r.R.name, D.closeness[r.miss.closeness][0], reasonName(r.miss.reason), r.miss.why, ...r.miss.tests, OUTCOME[r.outcome][0]])]))];
}
const outcomeWord = r => h(`span.nowrap.${{ p: "good", r: "warn", x: "bad", o: "dim" }[r.outcome]}`, icon(OUTCOME[r.outcome][1]), " ", OUTCOME[r.outcome][0]);
