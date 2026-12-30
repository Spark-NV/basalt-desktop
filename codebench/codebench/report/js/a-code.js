// Code with colours and line numbers, and the difference between two versions of it.
const WORDS = {
  cpp: "alignas auto bool break case catch char class const constexpr continue default delete do double else enum explicit extern false float for friend if inline int long mutable namespace new noexcept nullptr operator override private protected public return short signed sizeof static struct switch template this throw true try typedef typename union unsigned using virtual void volatile while size_t string vector",
  go: "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var nil true false string int int64 float64 bool byte rune error",
  java: "abstract boolean break byte case catch char class const continue default do double else enum extends final finally float for if implements import instanceof int interface long native new null package private protected public record return short static super switch synchronized this throw throws true false try void volatile while var String",
  javascript: "async await break case catch class const continue default delete do else export extends false finally for function get if import in instanceof let new null of return set static super switch this throw true try typeof undefined var void while yield",
  python: "and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return self True try while with yield match case",
  rust: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while Some None Ok Err Option Result String Vec u8 u32 u64 i32 i64 usize f64 bool str char",
};
WORDS.c = WORDS.cpp;
WORDS.kotlin = WORDS.java + " fun val when object companion data override is in by suspend internal open sealed lateinit";
/** The pieces of one line as nodes. `open` carries a block comment or long string over to the next line. */
function colour(line, language, carry) {
  const words = colour[language] ||= new Set((WORDS[language] || "").split(" "));
  const hash = language === "python", out = [];
  let rest = line;
  const piece = (cls, text) => out.push(cls ? h(`span.${cls}`, text) : text);
  if (carry.end) {
    const at = rest.indexOf(carry.end);
    if (at < 0) { piece(carry.cls, rest); return out; }
    piece(carry.cls, rest.slice(0, at + carry.end.length));
    rest = rest.slice(at + carry.end.length);
    carry.end = null;
  }
  const re = hash ? /("""|''')|(#.*)|("(?:\\.|[^"\\])*"?|'(?:\\.|[^'\\])*'?)|(\b\d[\w.]*)|([A-Za-z_]\w*)/g
    : /(\/\*)|(\/\/.*)|("(?:\\.|[^"\\])*"?|`(?:\\.|[^`\\])*`?|'(?:\\.|[^'\\]){1,3}'|(?<=[^\w&<])'(?:\\.|[^'\\])+')|(\b\d[\w.]*)|([A-Za-z_]\w*)/g;
  let last = 0;
  for (let m; (m = re.exec(rest));) {
    if (m.index > last) piece(null, rest.slice(last, m.index));
    if (m[1]) {
      const end = hash ? m[1] : "*/", cls = hash ? "q" : "cm", at = rest.indexOf(end, m.index + m[1].length);
      const stop = at < 0 ? rest.length : at + end.length;
      if (at < 0) Object.assign(carry, { end, cls });
      piece(cls, rest.slice(m.index, stop));
      re.lastIndex = last = stop;
      continue;
    }
    piece(m[2] ? "cm" : m[3] ? "q" : m[4] ? "m" : words.has(m[5]) ? "k" : null, m[0]);
    last = re.lastIndex;
  }
  if (last < rest.length) piece(null, rest.slice(last));
  return out;
}
function code(text, language) {
  const carry = {};
  return h("pre", { tabindex: 0 }, text.replace(/\n$/, "").split("\n").map((l, i) => h("span.ln", { "data-n": i + 1 }, colour(l, language, carry))));
}
/** Lines as [sign, text, number]: the longest run in common stays, the rest was taken out or put in. */
function changes(a, b) {
  const x = a.replace(/\n$/, "").split("\n"), y = b.replace(/\n$/, "").split("\n"), n = x.length, m = y.length;
  if (n * m > 4e6) return [...x.map((l, i) => ["−", l, i + 1]), ...y.map((l, i) => ["+", l, i + 1])];
  const t = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) t[i][j] = x[i] === y[j] ? t[i + 1][j + 1] + 1 : Math.max(t[i + 1][j], t[i][j + 1]);
  const out = [];
  for (let i = 0, j = 0; i < n || j < m;) {
    if (i < n && j < m && x[i] === y[j]) { out.push([" ", x[i++], ++j]); } else if (i < n && (j >= m || t[i + 1][j] >= t[i][j + 1])) out.push(["−", x[i], ++i]);
    else out.push(["+", y[j], ++j]);
  }
  return out;
}
/** Only what changed, with three lines around it. */
function diff(a, b, language) {
  const all = changes(a, b), near = new Set();
  all.forEach((l, i) => { if (l[0] !== " ") for (let k = i - 3; k <= i + 3; k++) near.add(k); });
  if (!near.size) return h("p.soft", "Nothing changed.");
  let hidden = false;
  return h("pre", { tabindex: 0 }, all.map((l, i) => {
    if (!near.has(i)) { const first = !hidden; hidden = true; return first && h("span.ln.gap", { "data-n": "" }, "…"); }
    hidden = false;
    return h(`span.ln${l[0] === "+" ? ".add" : l[0] === "−" ? ".del" : ""}`, { "data-n": l[2] }, h("span.sg", l[0]), colour(l[1], language, {}));
  }));
}
