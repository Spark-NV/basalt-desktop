// Time, words and watts.
const point = (r, x, y, lines) => ({ x, y, color: r.R.color, name: `${r.T.title}, ${r.R.name}`, go: () => detail(r.task, [r.run]), lines });
function speed() {
  const results = shown().filter(r => !r.broke), rows = byRun(results).filter(t => t.n);
  if (!rows.length) return h("p.empty", "No results for these filters.");
  const key = () => legend(rows.map(t => [t.run.name, t.run.color])), per = (f, name) => () => [["Exercise", "Language", "Model", name], ...results.map(r => [r.T.title, lang(r.T.language), r.R.name, f(r)])];
  const ends = ["p", "r", "x"].map(k => ({ name: OUTCOME[k][0], bars: rows.map(t => ({ name: t.run.name, color: t.run.color, value: median(results.filter(r => r.run === t.run.i && r.outcome === k).map(r => r.seconds)) })) }));
  const buckets = quarters(results), watts = rows.filter(t => t.run.samples.length > 1), limit = quantile(results.map(r => r.seconds), 1);
  return h("div.grid",
    card("w6", "Score against time", "Up and to the left is better: more solved in less time.", () => dots(rows.map(t => ({ x: t.each, y: t.score, color: t.run.color, name: t.run.name, label: t.run.name, lines: [[pct(t.score), "solved"], [time(t.each), "per exercise"]] })), { xText: time, yText: pct, yMax: 1, xName: "time per exercise", yName: "solved", big: 8, label: "Score against time per exercise" }), () => [["Model", "Seconds per exercise", "Solved %"], ...rows.map(t => [t.run.name, +t.each.toFixed(1), +(100 * t.score).toFixed(1)])]),
    h("div.col.w6", card("", "Where the time went", "The models' own time, without the time to run the tests.", () => bars(rows.map(t => ({ name: t.run.name, color: t.run.color, value: t.seconds, text: time(t.seconds), lines: [[time(t.seconds), "thinking and writing"], [time(t.tests), "running the tests"], t.run.load && [time(t.run.load), "loading the model"], [time(t.middle), "for a typical exercise"]] }))), () => [["Model", "Thinking s", "Tests s", "Loading s", "Average s", "Median s"], ...rows.map(t => [t.run.name, Math.round(t.seconds), Math.round(t.tests), t.run.load, +t.each.toFixed(1), +t.middle.toFixed(1)])]),
      card("", "Thinking and writing", "Tokens spent before the answer, and on it.", () => [legend([["Thinking", "var(--s6)"], ["Answer", "var(--s8)"]]), stacks(rows.map(t => ({ name: t.run.name, color: t.run.color, text: big(t.tokens), parts: [{ name: "Thinking", value: t.thinking, color: "var(--s6)", text: big(t.thinking) }, { name: "Answer", value: t.tokens - t.thinking, color: "var(--s8)", text: big(t.tokens - t.thinking) }] })))], () => [["Model", "Thinking tokens", "Answer tokens"], ...rows.map(t => [t.run.name, t.thinking, t.tokens - t.thinking])])),
    card("", "Every exercise, by time", "One dot for each. Hollow ones failed. The line marks each model's typical exercise.", () => strip(rows, results, limit), per(r => r.seconds, "Seconds")),
    card("w6", "Does longer thinking help?", "Each model's exercises split into four equal parts, from least to most tokens. Bars that fall mean long thinking was a sign of trouble.", () => buckets.length ? [key(), columns(buckets, { max: 1, text: pct, label: "Solved by amount of thinking" })] : h("p.empty", "This needs at least 8 exercises for a model."), () => [["Tokens used", ...rows.map(t => t.run.name)], ...buckets.map(g => [g.name, ...g.bars.map(x => x.value === null ? null : +(100 * x.value).toFixed(1))])]),
    card("w6", "Writing speed", "Tokens each second, for every exercise.", () => { const p = results.filter(r => r.speed); return p.length ? [key(), dots(p.map(r => point(r, r.tokens, r.speed, [[fmt(r.speed), "tokens/s"], [big(r.tokens), "tokens"]])), { xText: big, xName: "tokens written", yName: "tokens per second", label: "Writing speed by length" })] : null; }, per(r => r.speed, "Tokens/s")),
    card("w6", "Time and result", "The typical time of each model, by how it ended. Do the hard ones take longer?", () => [key(), columns(ends, { text: time, label: "Typical time by result" })], () => [["Result", ...rows.map(t => t.run.name)], ...ends.map(g => [g.name, ...g.bars.map(x => x.value === null ? null : +x.value.toFixed(1))])]),
    watts.length > 0 && h("div.col.w6", card("", "Electricity", "What the graphics card used while the model worked, for each exercise it solved.", () => bars(rows.filter(t => t.wh !== null && t.solved).map(t => ({ name: t.run.name, color: t.run.color, value: t.wh / t.solved, text: `${fmt(t.wh / t.solved, 2)} Wh`, lines: [[`${fmt(t.wh / t.solved, 2)} Wh`, "per solved exercise"], [`${fmt(t.wh, 1)} Wh`, "in all"], [`${fmt(3600 * t.wh / (t.seconds + t.tests))} W`, "on average"]] }))), () => [["Model", "Wh in all", "Wh per solve"], ...rows.map(t => [t.run.name, t.wh, t.wh === null || !t.solved ? null : +(t.wh / t.solved).toFixed(3)])]),
      card("", "Card memory", "The most graphics memory in use during each model's run, by everything on the card.", () => bars(watts.map(t => { const v = Math.max(...t.run.samples.map(x => x[2])) / 1024; return { name: t.run.name, color: t.run.color, value: v, text: `${fmt(v, 1)} GB` }; })), null)),
    watts.length > 0 && gauges(watts));
}
/** Each run's exercises in four parts by tokens used, and the share solved in each. */
function quarters(results) {
  const parts = ["Fewest tokens", "Fewer", "More", "Most tokens"], runs = [...new Set(results.map(r => r.run))];
  if (!runs.some(i => results.filter(r => r.run === i).length >= 8)) return [];
  return parts.map((name, q) => ({ name, bars: runs.map(i => { const l = results.filter(r => r.run === i).sort((a, c) => a.tokens - c.tokens), own = l.slice(Math.floor(l.length * q / 4), Math.floor(l.length * (q + 1) / 4)); return { name: D.runs[i].name, color: D.runs[i].color, value: own.length ? own.filter(r => r.passed).length / own.length : null }; }) }));
}
function strip(rows, results, limit) {
  return fluid(w => {
    const L = Math.min(210, w * 0.3), R = 16, band = 54, H = rows.length * band, ticks = steps(limit, w < 600 ? 3 : 7, time), X = ticks[ticks.length - 1], x = v => L + (w - L - R) * v / X;
    return canvas(w, H + 28, "Time of every exercise", ticks.map(v => [s("line.gl", { x1: x(v), x2: x(v), y1: 0, y2: H }), s("text", { x: x(v), y: H + 19, "text-anchor": "middle" }, tick(time)(v))]), rows.map((t, i) => {
      const mid = i * band + band / 2, own = results.filter(r => r.run === t.run.i).sort((p, q) => p.seconds - q.seconds), used = [];
      return [s("text.ink", { x: 0, y: mid + 4 }, t.run.name.length * 7 > L - 10 ? t.run.name.slice(0, Math.floor((L - 16) / 7)) + "…" : t.run.name), s("line", { x1: x(t.middle), x2: x(t.middle), y1: mid - 21, y2: mid + 21, stroke: "var(--soft)", "stroke-width": 1.5 }), own.map(r => {
        let lane = 0;
        while (used.some(u => u[1] === lane && Math.abs(u[0] - x(r.seconds)) < 11) && lane < 4) lane++;
        used.push([x(r.seconds), lane]);
        const y = mid + [0, -11, 11, -20, 20][lane];
        return hint(s("g", { tabindex: 0, role: "button", "aria-label": `${r.T.title}: ${time(r.seconds)}`, onclick: () => detail(r.task, [r.run]), onkeydown: e => e.key === "Enter" && detail(r.task, [r.run]) }, s("circle.hit", { cx: x(r.seconds), cy: y, r: 9 }), s("circle.mark", { cx: x(r.seconds), cy: y, r: 4.5, fill: r.passed ? t.run.color : "var(--card)", stroke: t.run.color, "stroke-width": 2, "pointer-events": "none" })), `${r.T.title}, ${lang(r.T.language)}`, () => [[time(r.seconds), t.run.name, t.run.color], [OUTCOME[r.outcome][0], ""], [big(r.tokens), "tokens"]]);
      })];
    }));
  });
}
const gauge = { on: 1 };
const GAUGES = [null, ["Power", v => `${fmt(v)} W`, "watts"], ["Memory", v => `${fmt(v / 1024, 0)} GB`, "memory"], ["Load", v => `${fmt(v)}%`, "load"], ["Temperature", v => `${fmt(v)} °C`, "degrees"]];
function gauges(rows) {
  const series = k => rows.map(t => ({ name: t.run.name, color: t.run.color, end: false, points: t.run.samples.map(x => [(x[0] - t.run.samples[0][0]) / 60, x[k]]) }));
  return card("", "The graphics card at work", "Read every two seconds, each model from its own start.", () => h("div.stack", h("span.seg", { style: { "justify-self": "start" } }, GAUGES.map((g, k) => g && h("button", { "aria-pressed": gauge.on === k, onclick: () => { gauge.on = k; render(); } }, g[0]))),
    legend(rows.map(t => [t.run.name, t.run.color]), true), lines(series(gauge.on), { label: GAUGES[gauge.on][0], yText: GAUGES[gauge.on][1], yName: GAUGES[gauge.on][2], xName: "minutes", xText: v => fmt(v, v % 1 ? 1 : 0) })),
  () => [["Model", "Minute", GAUGES[gauge.on][0]], ...series(gauge.on).flatMap(l => l.points.map(p => [l.name, +p[0].toFixed(2), p[1]]))]);
}
