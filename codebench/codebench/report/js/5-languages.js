function languages() {
  const results = shown({ outcomes: false }), rows = byRun(results), all = langRows(results).filter(l => l.n);
  if (!all.length) return h("p.empty", "No results for these filters.");
  const per = Object.fromEntries(rows.map(t => [t.run.i, Object.fromEntries(langRows(results.filter(r => r.run === t.run.i)).map(l => [l.id, l]))]));
  const table = f => () => [["Language", ...rows.map(t => t.run.name)], ...all.map(l => [lang(l.id), ...rows.map(t => { const v = f(per[t.run.i][l.id]); return v === null ? null : +v.toFixed(2); })])];
  const open = (run, l) => go({ view: "exercises", runs: [run], languages: [l] });
  return h("div.grid",
    card("", "Solved in each language", all.some(l => l.n / rows.length < 8) ? "Few exercises per language here, so one exercise moves a bar a lot." : null, () => [legend(rows.map(t => [t.run.name, t.run.color])),
      columns(all.map(l => ({ name: lang(l.id), bars: rows.map(t => { const v = per[t.run.i][l.id]; return { name: t.run.name, color: t.run.color, value: v.score, go: () => open(t.run.i, l.id), lines: [[pct(v.score), `solved ${v.solved} of ${v.n}`, t.run.color], [pct(v.firstScore), "right the first time"]] }; }) })), { max: 1, text: pct, label: "Share solved by language and model" })], table(l => l.score === null ? null : 100 * l.score)),
    h("div.col.w6",
      card("", "The whole grid", "The share solved, with the count under it. Click a square to see its exercises.", () => heat({ rows: rows.map(t => ({ name: t.run.name, node: who(t.run) })), cols: all.map(l => ({ name: lang(l.id) })), at: (i, k) => {
      const l = per[rows[i].run.i][all[k].id];
      return { v: l.score, text: pct(l.score), small: `${l.solved}/${l.n}`, go: () => open(rows[i].run.i, all[k].id), lines: [[pct(l.score), "solved"], [pct(l.firstScore), "right the first time"], [time(l.each), "per exercise"], [big(l.tokens / l.n), "tokens per exercise"]] };
    } }), table(l => l.score === null ? null : 100 * l.score)),
      card("", "Time per exercise", "Average, in each language.", () => [legend(rows.map(t => [t.run.name, t.run.color])), columns(all.map(l => ({ name: lang(l.id), bars: rows.map(t => ({ name: t.run.name, color: t.run.color, value: per[t.run.i][l.id].each })) })), { text: time, label: "Time per exercise by language" })], table(l => l.each))),
    h("div.col.w6",
      card("", "Which languages were hard", "Share of all tries at an exercise that failed, every model together.", () => bars([...all].sort((p, q) => p.score - q.score).map(l => ({ name: lang(l.id), value: 1 - l.score, text: pct(1 - l.score), lines: [[pct(1 - l.score), `failed (${l.failed} of ${l.n})`]], go: () => go({ view: "exercises", languages: [l.id], outcomes: ["x"] }) })), { max: 1 }), () => [["Language", "Failed %", "Results"], ...all.map(l => [lang(l.id), +(100 * (1 - l.score)).toFixed(1), l.n])]),
      card("", "What goes wrong in each", "How often each cause was behind a failed try.", () => causes(all.map(l => ({ name: lang(l.id), list: l.misses, go: { languages: [l.id] } }))), () => causeTable(all.map(l => ({ name: lang(l.id), list: l.misses }))))));
}
/** A grid of causes by any grouping: groups [{name, node, list, go}] */
function causes(groups) {
  groups = groups.filter(g => g.list.length);
  const found = countBy(groups.flatMap(g => g.list), r => r.miss.reason).map(x => x[0]);
  if (!found.length) return h("p.soft", "Nothing failed here.");
  const most = Math.max(...groups.flatMap(g => found.map(k => g.list.filter(r => r.miss.reason === k).length)));
  return heat({ rows: found.map(k => ({ name: reasonName(k) })), cols: groups, at: (i, k) => {
    const n = groups[k].list.filter(r => r.miss.reason === found[i]).length;
    return n ? { v: 0.25 + 0.75 * n / most, text: fmt(n), lines: [[n, `of ${groups[k].list.length} failed tries`], [pct(n / groups[k].list.length), "of them"], [D.reasons[found[i]][1], ""]], go: () => go({ view: "exercises", reasons: [found[i]], ...groups[k].go }) } : null;
  } });
}
function causeTable(groups) {
  const found = countBy(groups.flatMap(g => g.list), r => r.miss.reason).map(x => x[0]);
  return [["Cause", ...groups.map(g => g.name)], ...found.map(k => [reasonName(k), ...groups.map(g => g.list.filter(r => r.miss.reason === k).length)])];
}
