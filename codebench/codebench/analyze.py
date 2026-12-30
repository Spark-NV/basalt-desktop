"""Why a try failed and how far off it was: a slip or simply wrong. Rules, not a model's opinion, so the same answer
always gets the same verdict; the evidence is kept beside it for whoever wants to check."""
import difflib
import re

from . import parsers

REASONS = {
    "format": ("Punctuation or spacing", "The text was right but for punctuation, spaces, blank lines or capitals."),
    "wording": ("Wrong wording", "The text was close, but not word for word what the test wanted."),
    "shape": ("Right content, wrong form", "The content looks right, but as a list where a text was wanted, or the like."),
    "scale": ("Wrong unit or scale", "Every number was off by the same factor, like dollars instead of cents."),
    "names": ("Wrong names or types", "The code did not offer the function, class or type the test uses."),
    "syntax": ("Typo in the code", "The code broke the rules of the language, like a missing bracket."),
    "build": ("Does not compile", "The code was well formed, but the compiler refused it."),
    "unchecked": ("Missing error check", "Bad input should have been refused, and was not."),
    "edge": ("Missed a special case", "Most tests passed; a few unusual cases did not."),
    "logic": ("Wrong answer", "The code ran and gave wrong results."),
    "crash": ("Crashed", "The code stopped with an error while it ran."),
    "slow": ("Too slow or stuck", "The tests did not finish in time."),
    "empty": ("No usable code", "The reply held no code that could be put in place."),
    "cut": ("Ran out of room", "The model was still going when it hit the length limit."),
    "unclear": ("Unclear", "The test output did not say enough to tell."),
}
CLOSENESS = {
    "slip": ("Tiny slip", "A line or two from right."),
    "near": ("Near miss", "The approach was right; a detail was not."),
    "partly": ("Partly right", "Some of it worked."),
    "far": ("Way off", "Little or nothing worked."),
}
SYNTAX = re.compile(
    r"(?i)syntax ?error|expected [‘'`\"(;{}\[]|unexpected (token|end|eof|newline|identifier)|missing [);}\]]|"
    r"unterminated|unclosed|stray|reached end of file|illegal start|indentation|expected one of|not a statement|"
    r"class, interface, enum|mismatched closing|expected (unqualified-id|primary-expression|initializer)")
NAMES = re.compile(
    r"(?i)not a member of|not declared(?! as)|undeclared|undefined|cannot find|no matching (function|constructor)|"
    r"has no (attribute|member|field|method)|no (function|method|field|associated|variant)|unresolved (import|name)|"
    r"cannot import|not a function|not a constructor|no module named|unexpected (keyword )?argument|"
    r"positional arguments?|too (many|few) arguments|not enough arguments|cannot be applied to|is private|"
    r"does not (have|implement|name)|undefined reference|incompatible types|has not been declared|"
    r"cannot be converted|no match for .operator|mismatched types|cannot use .* as|this (function|method) takes|"
    r"non-static|does not override|not abstract|is not defined")


def bare(s):
    return re.sub(r"[\W_]+", "", s).lower()


def likeness(got, want):
    """"format", "wording" or None: how a wrong text differs from the right one. Only texts can be misworded; a
    different number is a wrong answer."""
    if not got or not want or got == want:
        return None
    if len(re.findall(r"[A-Za-z]", got)) < 4 or len(re.findall(r"[A-Za-z]", want)) < 4:
        return None
    if bare(got) == bare(want):
        return "format"
    if "object at 0x" in got or want[0] in "[({" and not re.search(r"[A-Za-z']+( [a-z']+){2}", want):
        return None  # a list of values has no wording
    if re.sub(r"[\d.]+", "", got) == re.sub(r"[\d.]+", "", want):
        return None
    if min(len(got.split()), len(want.split())) >= 4 and re.search(r"[.!]$", want):
        return "wording"  # two sentences: an error message in other words
    alike = difflib.SequenceMatcher(None, got[:2000], want[:2000], autojunk=False).ratio()
    return "wording" if alike >= (0.55 if " " in want and len(want) > 20 else 0.75) else None


def kind_of(f):
    """What one failed test says."""
    if f["kind"] == "unchecked":
        return "unchecked"
    if f["kind"] == "crash" and re.search(r"(?i)\btimed out\b|\btimeout\b", f["text"]):
        return "slow"
    if f["kind"] == "crash":
        return "names" if NAMES.search(f["text"]) else "crash"
    text = f["text"]
    shown = re.search(r"- Expected\s+- (\d+)\n\s*\+ Received\s+\+ (\d+)", text)
    if shown:
        minus = [x for x in re.findall(r"(?m)^\s*-(.*)$", text) if not x.startswith(" Expected ")]
        plus = [x for x in re.findall(r"(?m)^\s*\+(.*)$", text) if not x.startswith(" Received ")]
        if bare("".join(minus)) == bare("".join(plus)):
            return "format"
        return likeness("\n".join(plus), "\n".join(minus)) or "logic"
    if f["want"] and f["got"] and (f["want"][:1] in "[({") != (f["got"][:1] in "[({"):
        a, b = bare(f["want"])[:25], bare(f["got"])[:25]
        return "shape" if len(a) > 3 and a == b else "logic"
    return likeness(f["got"], f["want"]) or "logic"


def one_scale(fails):
    """Whether three or more wrong numbers, and nearly all there are, are off by one same factor."""
    factors = []
    for f in fails:
        try:
            want, got = float(f["want"]), float(f["got"])
        except (TypeError, ValueError):
            continue
        if want and got:
            factors.append(float(f"{want / got:.6g}"))
    if len(factors) < 3:
        return False
    main = max(set(factors), key=factors.count)
    return main != 1 and factors.count(main) >= max(3, 0.7 * len(factors))


def short(s, n=90):
    s = re.sub(r"\s+", " ", s or "").strip()
    return s if len(s) <= n else s[:n - 1] + "…"


def verdict(try_, language, before):
    """Reason, closeness and one plain sentence for a failed try."""
    calls = try_["calls"]
    seen = try_["tests"]
    share = seen["passed"] / seen["total"] if seen["total"] else None
    if calls and calls[-1].get("finish") == "length":
        return make("cut", "far", "The reply hit the length limit before it was complete.")
    if try_["timeout"]:
        return make("slow", "partly" if share else "far", "The tests took too long and were stopped.")
    if try_["files"] == before:
        return make("empty", "far", "No file was changed.")
    if seen["errors"]:
        first = seen["errors"][0]
        said = " ".join(e["text"] for e in seen["errors"])
        # The first error is the cause; a broken line makes many more that only follow from it.
        reason = "syntax" if SYNTAX.search(first["text"]) and not NAMES.search(first["text"]) else \
            "names" if NAMES.search(said) else "syntax" if SYNTAX.search(said) else "build"
        n = seen["error_count"]
        close = "slip" if n <= 2 else "near" if n <= 6 or reason == "names" else "partly"
        return make(reason, close, short(first["text"], 160))
    if not seen["fails"]:
        return make("unclear", "far" if not share else "partly", "The test output does not say what went wrong.")
    kinds = [kind_of(f) for f in seen["fails"]]
    if one_scale(seen["fails"]):
        kinds = ["scale" if k == "logic" else k for k in kinds]
    main = max(dict.fromkeys(kinds), key=kinds.count)
    f = seen["fails"][kinds.index(main)]
    if main == "scale":
        why = f"The numbers are off by one same factor. Wanted {f['want']}, got {f['got']}"
    elif main == "format":
        why = f"Only punctuation, spacing or capitals differ in: {short(f['name'])}"
    elif "object at 0x" in (f["got"] or ""):
        why = f"Two objects that should be equal are not: {short(f['name'])}"
    elif f["want"] is not None and f["got"] is not None:
        why = f"Wanted {short(f['want'])}, got {short(f['got'])}"
    elif main == "unchecked":
        why = f"No error where one was wanted: {short(f['name'])}"
    else:
        lines = [x.strip() for x in f["text"].split("\n") if re.search(r"\w", x)]
        lines = [x for x in lines if not re.match(r"[\w.]*Error:$|expect\(|[-+] (Expected|Received)", x)]
        why = short(f"{f['name']}: {' '.join(lines[:3])}" if lines else f"Failed: {f['name']}", 160)
    if share is not None and share >= 0.8:
        close = "slip" if main == "format" else "near"
        main = "edge" if main == "logic" else main
    elif main == "format":
        close = "slip"
    elif main in ("wording", "unchecked", "names", "shape", "scale"):
        close = "near" if kinds.count(main) == len(kinds) or (share or 0) >= 0.5 else "partly"
    else:
        close = "partly" if (share or 0) >= 0.3 else "far"
    return make(main, close, why, {k: kinds.count(k) for k in dict.fromkeys(kinds)})


def make(reason, closeness, why, mix=None):
    return {"reason": reason, "closeness": closeness, "why": why, "mix": mix or {reason: 1}}


def changed_lines(old, new):
    """How many lines differ between two versions of the files."""
    n = 0
    for name in old.keys() | new.keys():
        a, b = old.get(name, "").splitlines(), new.get(name, "").splitlines()
        a, b = [x.strip() for x in a if x.strip()], [x.strip() for x in b if x.strip()]
        for tag, i, j, k, m in difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes():
            if tag != "equal":
                n += max(j - i, m - k)
    return n


def judge(tries, language, before):
    """Say of each failed try why it failed and how far off it was."""
    for t in tries:
        if not t["passed"]:
            t["verdict"] = verdict(t, language, before)
    for old, new in zip(tries, tries[1:]):
        old["fix_lines"] = changed_lines(old["files"], new["files"])
        # A repair of a line or two shows how close it was better than any reading of the errors.
        if new["passed"] and old["fix_lines"] <= 2:
            old["verdict"]["closeness"] = "slip"
        elif new["passed"] and old["fix_lines"] <= 6 and old["verdict"]["closeness"] in ("partly", "far"):
            old["verdict"]["closeness"] = "near"


def result(task, started, end, calls):
    """One finished exercise, from what the driver and the bridge saw."""
    tries, since = [], started["start"]["at"]
    before = started["start"]["before"]
    for t in started["tries"]:
        own = [c for c in calls if since <= c["start"] < t["began"]]
        since = t["began"]
        seen = parsers.read(task["language"], t["output"], t.get("all_tests"))
        one = {"passed": t["passed"], "timeout": t["timeout"], "files": t["files"], "output": t["output"][-60000:],
               "test_seconds": round(t.get("test_seconds", 180), 2), "tests": seen, "calls": own,
               "seconds": round(sum(c["end"] - c["start"] for c in own), 2)}
        tries.append(one)
    judge(tries, task["language"], before)
    mine = [c for t in tries for c in t["calls"]]
    broke = None
    if end["kind"] == "broke":
        broke = end["why"].strip().split("\n")[-1]
    elif any(not t["calls"] or t["calls"][-1]["status"] >= 500 for t in tries) or not tries:
        broke = next((c["error"] for c in reversed(calls) if c.get("error")), "The model was never asked.")
    add = lambda k: sum(c.get(k) or 0 for c in mine)
    written = add("write_ms") / 1000
    return {
        "id": task["id"], "language": task["language"], "broke": broke, "started": started["start"]["at"],
        "ended": end["at"], "passed": bool(tries and tries[-1]["passed"]) and not broke, "before": before,
        "seconds": round(sum(t["seconds"] for t in tries), 2),
        "test_seconds": round(sum(t["test_seconds"] for t in tries), 2),
        "tokens": add("tokens"), "thinking_tokens": add("thinking_tokens"), "prompt_tokens": add("prompt_tokens"),
        "cached_tokens": add("cached_tokens"), "drafted": add("drafted"), "accepted": add("accepted"),
        "speed": round(add("tokens") / written, 1) if written else None,
        "malformed": end.get("malformed", 0), "tries": tries}
