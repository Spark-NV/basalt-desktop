// The chart kit. Every chart sits in a card that can also show its numbers as a table and hand them out as CSV.
const tip = h("div", { id: "tip", hidden: true, role: "status" });
/** Show `lines` ([value, name, colour]) under a title beside the pointer, or beside a mark reached with Tab. */
function hint(node, title, lines) {
  const show = (x, y) => {
    tip.replaceChildren(h("div.h", title), ...lines().filter(Boolean).map(([v, name, color]) =>
      h("div.l", color && h("i.key.line", { style: { "--c": color } }), h("b", v), name && h("span", name))));
    tip.hidden = false;
    const w = tip.offsetWidth, t = tip.offsetHeight;
    tip.style.left = `${Math.max(8, Math.min(innerWidth - w - 8, x + 14))}px`;
    tip.style.top = `${y + 16 + t > innerHeight ? Math.max(8, y - t - 12) : y + 16}px`;
  };
  const hide = () => { tip.hidden = true; };
  node.addEventListener("pointermove", e => show(e.clientX, e.clientY));
  node.addEventListener("pointerleave", hide);
  node.addEventListener("focus", () => { if (node.matches(":focus-visible")) { const b = node.getBoundingClientRect(); show(b.right, b.top); } });
  node.addEventListener("blur", hide);
  return node;
}
function download(name, body, type) {
  const a = h("a", { href: URL.createObjectURL(new Blob([body], { type })), download: name });
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 5000);
}
const csv = rows => rows.map(r => r.map(v => {
  const t = v === null || v === undefined ? "" : String(v);
  return /[",\n]/.test(t) ? `"${t.replaceAll('"', '""')}"` : t;
}).join(",")).join("\n") + "\n";

/** A card. `draw()` gives the picture; `rows` ([heads, ...lines]) are its numbers. */
function card(size, title, about, draw, rows) {
  const body = h("div");
  let table = false;
  const paint = () => body.replaceChildren(...[table ? plainTable(rows()) : draw() || h("p.empty", "Nothing to show for these filters.")].flat(Infinity).filter(Boolean));
  const flip = rows && h("button.ghost", { "aria-pressed": "false", title: "Show the numbers", onclick: () => {
    table = !table;
    flip.setAttribute("aria-pressed", table);
    paint();
  } }, icon("table"), "Table");
  paint();
  return h(`section.card${size ? "." + size : ""}`,
    h("div.head", h("div", h("h3", title), about && h("p", about)), rows && h("div.acts", flip,
      h("button.ghost", { title: "Save the numbers as a CSV file", "aria-label": `Save ${title} as CSV`,
        onclick: () => download(`${title.toLowerCase().replace(/\W+/g, "-")}.csv`, csv(rows()), "text/csv") }, icon("save")))), body);
}
function plainTable([heads, ...lines]) {
  const number = heads.map((_, i) => lines.length && lines.every(l => l[i] === null || typeof l[i] === "number" || /^[–\d.,%]+( (s|min|Wh))?$/.test(l[i])));
  return h("div.scroll", h("table", h("thead", h("tr", heads.map((x, i) => h(number[i] ? "th.n" : "th", x)))),
    h("tbody", lines.map(l => h("tr", l.map((v, i) => h(number[i] ? "td.n" : "td", typeof v === "number" ? fmt(v, Number.isInteger(v) ? 0 : 2) : v ?? "–")))))));
}
const legend = (items, line) => items.length > 1 && h("div.legend", items.map(([name, color]) =>
  h("span", h(line ? "i.key.line" : "i.key", { style: { "--c": color } }), name)));
const who = run => h("span.who", h("i.key", { style: { "--c": run.color } }), run.name);

/** Round steps for an axis from 0 to at least `max`. */
function steps(max, n = 5, text = fmt, whole = false) {
  if (!(max > 0)) return [0, 1];
  const raw = whole ? Math.max(1, max / n) : max / n, p = 10 ** Math.floor(Math.log10(raw)), clock = text === time && [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1200, 1800, 3600, 7200, 14400].find(x => x >= raw);
  const step = clock || [1, 2, 2.5, 5, 10].map(m => m * p).find(x => x >= raw && (!whole || Number.isInteger(x)));
  const out = [];
  for (let v = 0; v < max + step * 0.999; v += step) out.push(+v.toPrecision(10));
  return out;
}
/** A figure on an axis, where 0 needs no unit and a round minute no seconds. */
const tick = text => v => v === 0 ? "0" : text === time && v >= 60 ? `${fmt(v / 60, v % 60 ? 1 : 0)} min` : text === time ? `${v} s` : text(v);
/** A drawing that knows its width: `draw(width)` runs again whenever that changes. */
function fluid(draw) {
  const box = h("div");
  let last = 0;
  new ResizeObserver(([e]) => {
    const w = Math.round(e.contentRect.width);
    if (w && w !== last) { last = w; box.replaceChildren(draw(w)); }
  }).observe(box);
  return box;
}
const canvas = (w, t, label, ...kids) => s("svg.chart", { viewBox: `0 0 ${w} ${t}`, width: w, height: t, role: "img", "aria-label": label }, kids);

/** Bars lying down, one per item: {name, value, text, color, lines, go}. */
function bars(items, { max } = {}) {
  if (!items.length) return null;
  const top = max || Math.max(...items.map(i => i.value), 1e-9);
  return h("div.bars", items.map(i => hint(h(i.go ? "button.b" : "div.b", { onclick: i.go, tabindex: i.go ? null : 0 },
    h("span", i.color ? h("span.who", h("i.key", { style: { "--c": i.color } }), i.name) : i.name),
    h("span.tr", { style: { gap: 0 } }, h("i.z"), h("i.f", { style: { width: `calc((100% - 74px) * ${i.value / top})`, ...(i.color ? { "--c": i.color } : {}), ...(i.value ? {} : { visibility: "hidden", "min-width": 0 }) } }),
      h("span.t", { style: { "margin-left": "9px" } }, i.text))), i.name, () => i.lines || [[i.text, ""]])));
}
/** One bar per row, split into parts: rows {name, color, parts: [{name, value, color, text}], go}. */
function stacks(rows, { share } = {}) {
  const top = Math.max(...rows.map(r => sum(r.parts.map(p => p.value))), 1e-9);
  return h("div.bars", rows.map(r => {
    const all = sum(r.parts.map(p => p.value)) || 1;
    return h("div.b", h("span", r.color ? h("span.who", h("i.key", { style: { "--c": r.color } }), r.name) : r.name),
      h("span.tr", { style: { gap: "2px" } }, r.parts.filter(p => p.value).map((p, i, a) => hint(h(p.go ? "button.f" : "i.f", {
        tabindex: 0, "aria-label": `${r.name}, ${p.name}: ${p.text}`, onclick: p.go,
        style: { "--c": p.color, height: "20px", width: `calc((100% - 50px) * ${p.value / (share ? all : top)})`, "border-radius": i === a.length - 1 ? "0 4px 4px 0" : "0" } }),
      r.name, () => [[p.text, p.name, p.color]])), h("span.t", { style: { "margin-left": "7px" } }, r.text ?? "")));
  }));
}
/** Standing bars in groups: groups [{name, bars: [{name, value, color, lines, go}]}]. */
function columns(groups, { max, text = fmt, label }) {
  return fluid(w => {
    const values = groups.flatMap(g => g.bars.map(b => b.value ?? 0));
    const top = max ? steps(max, 4).filter(v => v <= max) : steps(Math.max(...values), 4, text, values.every(Number.isInteger));
    const end = top[top.length - 1], L = 46, H = 230, B = 34, band = (w - L) / groups.length;
    const y = v => 12 + (H - 12) * (1 - v / end);
    return canvas(w, H + B, label, top.map(v => [s("line.gl", { x1: L, x2: w, y1: y(v), y2: y(v) }), s("text", { x: L - 8, y: y(v) + 4, "text-anchor": "end" }, tick(text)(v))]),
      groups.map((g, i) => {
        const size = Math.min(24, (band - 16) / g.bars.length - 2), x0 = L + band * (i + 0.5) - (size + 2) * g.bars.length / 2;
        return [s("text.ink", { x: L + band * (i + 0.5), y: H + 21, "text-anchor": "middle" }, g.name), g.bars.map((b, k) => {
          const x = x0 + k * (size + 2), t = Math.max(b.value === null ? 0 : 1.5, H - y(b.value ?? 0)), r = Math.min(4, t, size / 2);
          return hint(s("g", { tabindex: 0, role: b.go ? "button" : "img", "aria-label": `${g.name}, ${b.name}: ${b.value === null ? "none" : text(b.value)}`, onclick: b.go, onkeydown: e => e.key === "Enter" && b.go && b.go() },
            s("rect.hit", { x: x - 1, y: 12, width: size + 2, height: H - 12 }),
            s("path.mark", { d: `M${x} ${H}v${-(t - r)}q0 ${-r} ${r} ${-r}h${size - 2 * r}q${r} 0 ${r} ${r}v${t - r}z`, fill: b.color, "pointer-events": "none" })),
          `${g.name}, ${b.name}`, () => b.lines || [[text(b.value), ""]]);
        })];
      }), s("line.ax", { x1: L, x2: w, y1: H, y2: H }));
  });
}
/** Dots: points {x, y, color, name, lines, go, label}. */
function dots(points, { xText = fmt, yText = fmt, xName, yName, yMax, label, big: size = 5 }) {
  if (!points.length) return null;
  return fluid(w => {
    const xs = steps(Math.max(...points.map(p => p.x)), w < 500 ? 3 : 6, xText), ys = yMax ? steps(yMax, 4).filter(v => v <= yMax) : steps(Math.max(...points.map(p => p.y)), 5, yText);
    const L = 54, H = 300, T = 26, R = 18, X = xs[xs.length - 1], Y = ys[ys.length - 1];
    const x = v => L + (w - L - R) * v / X, y = v => T + (H - T) * (1 - v / Y);
    const placed = [];
    return canvas(w, H + 46, label, ys.map(v => [s("line.gl", { x1: L, x2: w - R, y1: y(v), y2: y(v) }), s("text", { x: L - 8, y: y(v) + 4, "text-anchor": "end" }, tick(yText)(v))]),
      s("line.ax", { x1: L, x2: w - R, y1: H, y2: H }), xs.map(v => s("text", { x: x(v), y: H + 19, "text-anchor": "middle" }, tick(xText)(v))),
      s("text", { x: L, y: 11 }, yName), s("text", { x: w - R, y: H + 39, "text-anchor": "end" }, xName),
      points.map(p => hint(s("g", { tabindex: 0, role: p.go ? "button" : "img", "aria-label": p.name, onclick: p.go, onkeydown: e => e.key === "Enter" && p.go && p.go() },
        s("circle.hit", { cx: x(p.x), cy: y(p.y), r: 13 }),
        s("circle.mark", { cx: x(p.x), cy: y(p.y), r: size, fill: p.color, stroke: "var(--card)", "stroke-width": 2, "pointer-events": "none" })), p.name, () => p.lines)),
      points.filter(p => p.label).map(p => {
        const wide = p.label.length * 6.8, X0 = x(p.x), Y0 = y(p.y), gap = size + 7;
        const free = ([l, m]) => l > L + 2 && l + wide < w && points.every(o => o === p || x(o.x) < l - size - 2 || x(o.x) > l + wide + size + 2 || Math.abs(y(o.y) - m) > size + 8) && placed.every(o => Math.abs(o[1] - m) > 15 || o[0] > l + o[2] || l > o[0] + o[2]);
        const at = [[X0 + gap, Y0], [X0 - gap - wide, Y0], [X0 - wide / 2, Y0 - gap - 5], [X0 - wide / 2, Y0 + gap + 5], [X0, Y0 + gap + 5], [X0 - wide, Y0 - gap - 5]].find(free);
        if (!at) return null;
        placed.push([...at, wide]);
        return s("text.ink", { x: at[0] + wide / 2, y: at[1] + 4, "text-anchor": "middle" }, p.label);
      }));
  });
}
/** Lines over a shared x: series {name, color, points: [[x, y]], step}. The nearest x is read out for all of them. */
function lines(series, { xText = fmt, yText = fmt, xName, yName, label, yMax, area, height = 260 }) {
  series = series.filter(l => l.points.length);
  if (!series.length) return null;
  return fluid(w => {
    const xs = steps(Math.max(...series.flatMap(l => l.points.map(p => p[0]))), w < 500 ? 3 : 6), X = Math.max(...series.flatMap(l => l.points.map(p => p[0]))) || 1;
    const values = series.flatMap(l => l.points.map(p => p[1]));
    const ys = steps(yMax || Math.max(...values), 4, yText, values.every(Number.isInteger)).filter((v, i, a) => !yMax || v <= yMax || i < 2), Y = ys[ys.length - 1];
    const L = 50, R = 14, H = height, T = 26, x = v => L + (w - L - R) * v / X, y = v => T + (H - T) * (1 - v / Y);
    const path = l => l.points.map((p, i) => i ? (l.step ? `H${x(p[0])}V${y(p[1])}` : `L${x(p[0])} ${y(p[1])}`) : `M${x(p[0])} ${y(p[1])}`).join("");
    const cross = s("line", { y1: T, y2: H, stroke: "var(--axis)", visibility: "hidden" });
    const at = (l, v) => { let best = l.points[0]; for (const p of l.points) if (l.step ? p[0] <= v : Math.abs(p[0] - v) < Math.abs(best[0] - v)) best = p; return best; };
    const over = s("rect.hit", { x: L, y: T, width: Math.max(1, w - L - R), height: H - T, tabindex: 0, "aria-label": label });
    let v = 0;
    const read = () => { cross.setAttribute("x1", x(v)); cross.setAttribute("x2", x(v)); cross.setAttribute("visibility", "visible"); };
    over.addEventListener("pointermove", e => { const b = over.getBoundingClientRect(); v = Math.max(0, Math.min(X, (e.clientX - b.left) / b.width * X)); read(); });
    over.addEventListener("pointerleave", () => cross.setAttribute("visibility", "hidden"));
    hint(over, "", () => [[xText(v), xName], ...series.map(l => [yText(at(l, v)[1]), l.name, l.color])]);
    return canvas(w, H + 44, label, ys.map(g => [s("line.gl", { x1: L, x2: w - R, y1: y(g), y2: y(g) }), s("text", { x: L - 8, y: y(g) + 4, "text-anchor": "end" }, yText(g))]),
      s("line.ax", { x1: L, x2: w - R, y1: H, y2: H }), xs.filter(g => g <= X).map(g => s("text", { x: x(g), y: H + 19, "text-anchor": "middle" }, xText(g))),
      s("text", { x: L, y: 11 }, yName), s("text", { x: w - R, y: H + 38, "text-anchor": "end" }, xName), cross,
      series.map(l => [area && s("path", { d: `${path(l)}V${H}H${x(l.points[0][0])}Z`, fill: l.color, opacity: 0.1 }),
        s("path", { d: path(l), fill: "none", stroke: l.color, "stroke-width": 2, "stroke-linejoin": "round", "stroke-linecap": "round" })]),
      series.map(l => { const e = l.points[l.points.length - 1]; return l.end !== false && s("circle", { cx: x(e[0]), cy: y(e[1]), r: 4.5, fill: l.color, stroke: "var(--card)", "stroke-width": 2 }); }), over);
  });
}
/** Where a run's true score likely lies: a dot on a bar of doubt. */
function doubt(rows) {
  return fluid(w => {
    const L = Math.min(210, w * 0.34), R = 54, band = 38, H = rows.length * band + 6, x = v => L + (w - L - R) * v;
    return canvas(w, H + 26, "Score of each model with its margin of doubt", [0, 0.25, 0.5, 0.75, 1].map(v => [s("line.gl", { x1: x(v), x2: x(v), y1: 0, y2: H }), s("text", { x: x(v), y: H + 18, "text-anchor": "middle" }, pct(v))]),
      rows.map((r, i) => {
        const y = i * band + band / 2 + 2, name = r.run.name.length * 7 > L - 24 ? `${r.run.name.slice(0, Math.max(4, Math.floor((L - 30) / 7) - 12))}…${r.run.name.slice(-12)}` : r.run.name;
        return hint(s("g", { tabindex: 0, role: "img", "aria-label": `${r.run.name}: ${pct(r.score)}` }, s("rect.hit", { x: 0, y: y - 17, width: w, height: 34 }),
          s("rect", { x: 0, y: y - 6, width: 11, height: 11, rx: 3, fill: r.run.color, "pointer-events": "none" }), s("text.ink", { x: 19, y: y + 4, "pointer-events": "none" }, name),
          s("line", { x1: x(r.range[0]), x2: x(r.range[1]), y1: y, y2: y, stroke: r.run.color, "stroke-width": 8, "stroke-linecap": "round", opacity: 0.32, "pointer-events": "none" }),
          s("circle.mark", { cx: x(r.score), cy: y, r: 6.5, fill: r.run.color, stroke: "var(--card)", "stroke-width": 2, "pointer-events": "none" }),
          s("text.v", { x: w, y: y + 4, "text-anchor": "end", "pointer-events": "none" }, pct(r.score))), r.run.name,
        () => [[pct(r.score), `solved ${r.solved} of ${r.n}`, r.run.color], [`${pct(r.range[0])} to ${pct(r.range[1])}`, "is where the true score likely lies"]]);
      }));
  });
}
/** Colour for 0 to 1, one hue from faint to strong, with ink that reads on it. */
function shade(v) {
  const i = v === null ? 0 : Math.min(5, Math.floor(v * 5.999));
  const light = document.documentElement.dataset.theme === "light";
  return { background: `var(--q${i})`, color: light ? (i > 3 ? "#fff" : "#191a1c") : (i > 3 ? "#0b0b0b" : "#fff") };
}
/** A grid of figures: {rows: [name or node], cols: [name or node], at(r, c) -> {v, text, small, lines, go}} */
function heat({ rows, cols, at, corner }) {
  return h("div.scroll", h("table.heat", { style: { "min-width": `${172 + (cols[0]?.name.length > 11 ? 126 : 60) * cols.length}px` } }, h("thead", h("tr", h("th", corner || ""), cols.map(c => h("th", c.node || c.name)))),
    h("tbody", rows.map((r, i) => h("tr", h("th", { scope: "row" }, r.node || r.name), cols.map((c, k) => {
      const x = at(i, k);
      if (!x || x.v === null) return h("td", h("span.dim", "–"));
      return h("td", hint(h(x.go ? "button" : "span", { style: shade(x.v), onclick: x.go, tabindex: 0 }, h("span", x.text, x.small && [h("br"), h("small", x.small)])), `${r.name}, ${c.name}`, () => x.lines));
    }))))));
}
