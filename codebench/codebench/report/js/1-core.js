// The data, what is chosen of it, and small helpers. Names and texts come from models and tests, so everything goes
// into the page as text, never as HTML.
const D = JSON.parse(document.getElementById("data").textContent);
const SVG = "http://www.w3.org/2000/svg";

function put(node, args) {
  for (const a of args.flat(Infinity)) {
    if (a === null || a === undefined || a === false) continue;
    if (a instanceof Node) node.append(a);
    else if (typeof a === "object") {
      for (const [k, v] of Object.entries(a)) {
        if (v === null || v === undefined) continue;
        if (k.startsWith("aria-")) { node.setAttribute(k, v); continue; }
        if (v === false) continue;
        if (k.startsWith("on")) node.addEventListener(k.slice(2), v);
        else if (k === "style") for (const [p, x] of Object.entries(v)) node.style.setProperty(p, x);
        else if (k === "value" || k === "checked") node[k] = v;
        else node.setAttribute(k, v === true ? "" : v);
      }
    } else node.append(String(a));
  }
  return node;
}
/** h("div.card.w6", {title: ""}, child, ...) */
function h(spec, ...args) {
  const [tag, ...classes] = spec.split(".");
  const node = document.createElement(tag || "div");
  if (classes.length) node.className = classes.join(" ");
  return put(node, args);
}
function s(spec, ...args) {
  const [tag, ...classes] = spec.split(".");
  const node = document.createElementNS(SVG, tag);
  if (classes.length) node.setAttribute("class", classes.join(" "));
  return put(node, args);
}
const ICONS = {
  check: "M4 12.5l5 5L20 6.5", x: "M6 6l12 12M18 6L6 18", retry: "M4 12a8 8 0 1 0 2.6-5.9M4 4v5h5", dash: "M6 12h12",
  up: "M6 15l6-6 6 6", down: "M6 9l6 6 6-6", table: "M4 5h16v14H4zM4 10h16M10 10v9", save: "M12 4v11M7 11l5 5 5-5M5 20h14",
  sun: "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.4 1.4M17.6 17.6L19 19M19 5l-1.4 1.4M6.4 17.6L5 19",
  star: "M12 4l2.4 5 5.6.8-4 3.9.9 5.5-4.9-2.6-4.9 2.6.9-5.5-4-3.9 5.6-.8z", hex: "M12 2.5l8.2 4.75v9.5L12 21.5l-8.2-4.75v-9.5z",
  next: "M9 6l6 6-6 6", prev: "M15 6l-6 6 6 6", print: "M7 9V4h10v5M7 17H4v-7h16v7h-3M7 14h10v6H7z",
};
const icon = name => s("svg.i", { viewBox: "0 0 24 24", "aria-hidden": "true" }, s("path", { d: ICONS[name] }));

// ---- figures as text
const LANG = D.languages;
const lang = l => LANG[l] || l;
const plural = (n, word, more) => `${fmt(n)} ${n === 1 ? word : more || word + "s"}`;
const fmt = (n, d = 0) => n === null || n === undefined || Number.isNaN(n) ? "–"
  : n.toLocaleString("en-US", { minimumFractionDigits: d, maximumFractionDigits: d });
const big = n => n === null || n === undefined ? "–" : n >= 1e6 ? fmt(n / 1e6, 1) + "M" : n >= 1e4 ? fmt(n / 1e3) + "K" : fmt(n);
const pct = x => x === null || Number.isNaN(x) ? "–" : `${Math.round(100 * x)}%`;
function time(sec) {
  if (sec === null || sec === undefined || Number.isNaN(sec)) return "–";
  if (sec < 10) return `${fmt(sec, 1)} s`;
  if (sec < 90) return `${Math.round(sec)} s`;
  if (sec < 600) return `${Math.floor(Math.round(sec) / 60)} min ${Math.round(sec) % 60} s`;
  const m = Math.round(sec / 60);
  return m < 90 ? `${m} min` : `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} min`;
}
const day = iso => new Date(iso).toLocaleDateString("en-US", { year: "numeric", month: "long", day: "numeric" });
const listing = a => a.length < 2 ? a.join("") : `${a.slice(0, -1).join(", ")} and ${a[a.length - 1]}`;

// ---- numbers
const sum = a => a.reduce((x, y) => x + y, 0);
const mean = a => a.length ? sum(a) / a.length : null;
function quantile(a, q) {
  if (!a.length) return null;
  const v = [...a].sort((x, y) => x - y), i = (v.length - 1) * q, lo = Math.floor(i);
  return v[lo] + (v[Math.ceil(i)] - v[lo]) * (i - lo);
}
const median = a => quantile(a, 0.5);
/** The range the true score likely lies in, seen k of n (Wilson, 95%). */
function range(k, n) {
  if (!n) return [0, 1];
  const z = 1.96, p = k / n, d = 1 + z * z / n, c = p + z * z / (2 * n);
  const r = z * Math.sqrt(p * (1 - p) / n + z * z / (4 * n * n));
  return [Math.max(0, (c - r) / d), Math.min(1, (c + r) / d)];
}
/** How often luck alone gives a split at least this uneven (exact sign test). */
function luck(a, b) {
  const n = a + b;
  if (!n) return 1;
  let c = 1, tail = 0;
  for (let k = 0; k <= Math.min(a, b); k++) {
    tail += c;
    c = c * (n - k) / (k + 1);
  }
  return Math.min(1, 2 * tail / 2 ** n);
}

// ---- runs, exercises, results
const differ = key => D.runs.some(r => D.runs.some(o => o.model === r.model && o[key] !== r[key]));
/** Some model is here at several thinking levels, or with several chat templates, so every name says which. */
const LEVELS = differ("effort"), TEMPLATES = differ("template");
const templateOf = r => r.template || "default";
D.runs.forEach((r, i) => {
  r.i = i;
  const said = [LEVELS && r.effort, TEMPLATES && `${templateOf(r)} template`].filter(Boolean);
  r.name = r.model + (said.length ? ` (${said.join(", ")})` : "");
  // A colour belongs to a run for good. Past eight there are no more that everyone can tell apart.
  r.color = `var(--s${i < 8 ? i : 8})`;
});
D.tasks.forEach((t, i) => { t.i = i; });
D.results.forEach((r, i) => {
  r.i = i;
  r.R = D.runs[r.run];
  r.T = D.tasks[r.task];
  r.first = !!(r.tries[0] && r.tries[0].passed);
  r.outcome = r.broke ? "o" : r.passed ? (r.first ? "p" : "r") : "x";
  // The try that says why: the last one if it failed for good, the first if a second try repaired it.
  r.miss = r.outcome === "x" ? r.tries[r.tries.length - 1] : r.outcome === "r" ? r.tries[0] : null;
  r.answer = Math.max(0, r.tokens - r.thinking_tokens);
  const seen = r.tries.length ? r.tries[r.tries.length - 1].tests : [0, 0];
  r.share = r.passed ? 1 : seen[1] ? seen[0] / seen[1] : 0;
  r.lines = r.tries.length ? r.tries[r.tries.length - 1].lines : null;
  r.wait = r.tries[0] ? r.tries[0].wait : null;
  r.draft = r.drafted ? r.accepted / r.drafted : null;
});
const OUTCOME = { p: ["Solved first try", "check"], r: ["Solved on the retry", "retry"], x: ["Failed", "x"], o: ["Not judged", "dash"] };
const CLOSE = Object.keys(D.closeness);
const reasonName = r => D.reasons[r] ? D.reasons[r][0] : r;
const cell = {};
D.results.forEach(r => { cell[`${r.run}-${r.task}`] = r; });

/** A long text of the report, unpacked when asked for. */
async function unpack(id) {
  const node = document.getElementById(id);
  if (!node) return null;
  const raw = Uint8Array.from(atob(node.textContent), c => c.charCodeAt(0));
  const stream = new Blob([raw]).stream().pipeThrough(new DecompressionStream("gzip"));
  return JSON.parse(await new Response(stream).text());
}

D.runs.forEach(r => { r.suites = new Set(D.results.filter(x => x.run === r.i).map(x => x.T.suite)); });

// ---- what is chosen
const START = { view: "summary", runs: [], languages: [], outcomes: [], reasons: [], suites: [], levels: [], topics: [], shared: false, find: "" };
const state = structuredClone(START);
const LISTS = ["runs", "languages", "outcomes", "reasons", "suites", "levels", "topics"];
function readAddress() {
  const q = new URLSearchParams(location.hash.slice(1));
  if (VIEWS.some(v => v[0] === q.get("view"))) state.view = q.get("view");
  for (const k of LISTS) if (q.get(k)) state[k] = q.get(k).split(",").map(x => k === "runs" ? +x : x);
  state.runs = state.runs.filter(i => D.runs[i]);
  state.shared = q.has("shared");
  state.find = q.get("find") || "";
}
function writeAddress() {
  const q = new URLSearchParams();
  if (state.view !== "summary") q.set("view", state.view);
  for (const k of LISTS) if (state[k].length) q.set(k, state[k].join(","));
  if (state.shared) q.set("shared", "1");
  if (state.find) q.set("find", state.find);
  try { history.replaceState(null, "", q.toString() ? "#" + q : location.pathname + location.search); } catch { /* a page without an address */ }
}
const chosen = (k, v) => !state[k].length || state[k].includes(v);
const shownRuns = () => D.runs.filter(r => chosen("runs", r.i) && (!state.suites.length || state.suites.some(k => r.suites.has(k))));
/** Whether every shown run took this exercise. */
const common = t => shownRuns().every(r => cell[`${r.i}-${t.i}`]);
function shownTasks() {
  const find = state.find.trim().toLowerCase();
  return D.tasks.filter(t => (!state.shared || common(t)) && chosen("languages", t.language) && chosen("suites", t.suite) && chosen("levels", t.level)
    && chosen("topics", t.topic) && (!find || `${t.title} ${t.id} ${t.blurb}`.toLowerCase().includes(find)));
}
/** Results under every filter. Outcome and reason filters keep only the matching ones, so leave them out for scores. */
function shown({ outcomes = true } = {}) {
  const runs = new Set(shownRuns().map(r => r.i)), tasks = new Set(shownTasks().map(t => t.i));
  return D.results.filter(r => runs.has(r.run) && tasks.has(r.task) && (!outcomes || (chosen("outcomes", r.outcome)
    && (!state.reasons.length || (r.miss && state.reasons.includes(r.miss.reason))))));
}
/** The shown runs did not all take the same exercises, so their scores do not compare. */
const uneven = () => shownTasks().some(t => !common(t) && shownRuns().some(r => cell[`${r.i}-${t.i}`]));
/** A run's figures over some of its results. */
function tally(results) {
  const judged = results.filter(r => !r.broke), solved = judged.filter(r => r.passed);
  const speeds = judged.filter(r => r.speed), wh = judged.filter(r => r.wh !== null);
  const n = judged.length;
  return {
    n, solved: solved.length, first: judged.filter(r => r.first).length, failed: n - solved.length,
    broke: results.length - n, score: n ? solved.length / n : null, firstScore: n ? judged.filter(r => r.first).length / n : null,
    range: range(solved.length, n), seconds: sum(judged.map(r => r.seconds)), each: mean(judged.map(r => r.seconds)),
    middle: median(judged.map(r => r.seconds)), tests: sum(judged.map(r => r.test_seconds)),
    tokens: sum(judged.map(r => r.tokens)), thinking: sum(judged.map(r => r.thinking_tokens)),
    speed: speeds.length ? sum(speeds.map(r => r.tokens)) / sum(speeds.map(r => r.tokens / r.speed)) : null,
    wh: wh.length ? sum(wh.map(r => r.wh)) : null, wait: median(judged.filter(r => r.wait !== null).map(r => r.wait)),
    perSolved: solved.length ? sum(judged.map(r => r.seconds)) / solved.length : null,
    draft: sum(judged.map(r => r.drafted)) ? sum(judged.map(r => r.accepted)) / sum(judged.map(r => r.drafted)) : null,
    repaired: n - judged.filter(r => r.first).length ? judged.filter(r => r.outcome === "r").length / (n - judged.filter(r => r.first).length) : null,
    misses: judged.filter(r => r.miss),
  };
}
const byRun = (results = shown({ outcomes: false })) => shownRuns().map(run => ({ run, ...tally(results.filter(r => r.run === run.i)) })).filter(x => x.n || x.broke);
