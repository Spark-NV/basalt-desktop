"""The report: one HTML file that holds its own data, styles, fonts and code, and opens anywhere without a network.

page.html is the frame; every file in css/ and js/ is put into it in order of name. The long texts of each exercise
(code, test output, a model's thinking) are packed one by one and only unpacked when somebody opens them."""
import base64
import datetime
import gzip
import json
import os
import re
from pathlib import Path

from .. import VERSION, analyze, store

HERE = Path(__file__).parent
THINKING_KEPT = 16000
LANGUAGES = {"cpp": "C++", "c": "C", "go": "Go", "java": "Java", "javascript": "JavaScript", "python": "Python",
             "rust": "Rust", "kotlin": "Kotlin"}


def write(*sessions, to=None):
    to = Path(to or sessions[0].dir / "report.html")
    tmp = to.with_name(to.name + ".tmp")
    tmp.write_text(page(*gather(sessions)))
    os.replace(tmp, to)
    return to


def packed(value):
    return base64.b64encode(gzip.compress(json.dumps(value, ensure_ascii=False).encode(), 9, mtime=0)).decode()


def middle_out(s, n):
    """The start and the end of a long text."""
    s = s or ""
    if len(s) <= n:
        return s
    return f"{s[:n // 2]}\n\n[… {len(s) - n:,} characters left out …]\n\n{s[-n // 2:]}"


def energy(samples, since, until):
    """Watt-hours the graphics card used between two moments."""
    total = 0.0
    for (t, w, *_), (u, v, *_) in zip(samples, samples[1:]):
        a, b = max(t, since), min(u, until)
        if b > a and u - t < 30:
            total += (b - a) * (w + v) / 2
    return round(total / 3600, 4)


def thin(samples, n=400):
    """Few enough readings to draw: the mean of each stretch."""
    size = max(1, -(-len(samples) // n))
    return [[round(sum(c) / len(c), 1) for c in zip(*samples[i:i + size])] for i in range(0, len(samples), size)]


def gather(sessions):
    """(what the page needs at once, the packed long texts by name). A model's tests become one run; where it did an
    exercise more than once, the newest result counts."""
    data = {"version": VERSION, "made": datetime.datetime.now().isoformat(timespec="minutes"), "sessions": [],
            "suites": {}, "runs": [], "tasks": [], "results": [],
            "languages": LANGUAGES, "reasons": analyze.REASONS, "closeness": analyze.CLOSENESS}
    texts, at, runs, found = {}, {}, {}, {}
    for session in sorted(sessions, key=lambda s: s.id):
        info = session.info
        suites = {s["id"]: s for s in info["suites"]}
        data["suites"].update(suites)
        parts = []
        for suite in suites:
            tasks = session.tasks(suite)
            parts.append({"suite": suite, "count": len(tasks), "languages": sorted({t["language"] for t in tasks})})
            for t in tasks:
                if (suite, t["id"]) not in at:
                    at[suite, t["id"]] = n = len(data["tasks"])
                    data["tasks"].append({
                        "id": t["id"], "suite": suite, "title": t["title"], "language": t["language"],
                        "blurb": t.get("blurb", ""), "level": t.get("level"), "topic": t.get("topic")})
                    texts[f"t{n}"] = packed({k: t.get(k) for k in ("instructions", "tests", "official")})
        data["sessions"].append(
            {k: info.get(k) for k in ("id", "name", "created", "count", "seed", "hardware")} | {"parts": parts})
        for run in info["runs"]:
            results = session.results(run["key"])
            if not results:
                continue
            samples = session.samples(run["key"])
            n, mine = runs.setdefault((run["model"], store.level(run), run.get("template")), (len(runs), {"load": 0, "samples": []}))
            mine.update(model=run["model"], effort=store.level(run), template=run.get("template"),
                        about=run["about"],
                        load=mine["load"] + (run.get("load_seconds") or 0))
            mine["samples"] = after(mine["samples"], samples)
            for r in results:
                # judged anew, so that better rules also serve older tests
                analyze.judge(r["tries"], r["language"], r["before"])
                task = at[run["suite"], r["id"]]
                if r.get("broke") and not found.get((n, task), r).get("broke"):
                    continue
                found[n, task] = row(r, n, task, samples)
                texts[f"r{n}-{task}"] = packed(details(r, suites[run["suite"]].get("follow_ups", [])))
    data["runs"] = [{**run, "samples": thin(run["samples"])} for _, run in runs.values()]
    data["results"] = list(found.values())
    return data, texts


def after(old, new):
    """Readings of a later test, moved to follow the earlier ones as if there had been no pause."""
    shift = old[-1][0] + 1 - new[0][0] if old and new else 0
    return old + [[t + shift, *rest] for t, *rest in new]


def row(r, run, task, samples):
    keep = ("passed", "broke", "seconds", "test_seconds", "tokens", "thinking_tokens", "prompt_tokens",
            "cached_tokens", "speed", "drafted", "accepted", "started", "ended", "malformed")
    tries = []
    for t in r["tries"]:
        first = t["calls"][0] if t["calls"] else {}
        tries.append({
            "passed": t["passed"], "seconds": t["seconds"], "tests": [t["tests"]["passed"], t["tests"]["total"]],
            "tokens": sum(c.get("tokens") or 0 for c in t["calls"]),
            "thinking": sum(c.get("thinking_tokens") or 0 for c in t["calls"]),
            "wait": round(first["answer_at"] - first["start"], 2) if first.get("answer_at") else None,
            "lines": sum(len(x.splitlines()) for x in t["files"].values()),
            "fix": t.get("fix_lines"), **(t.get("verdict") or {})})
    used = energy(samples, r["started"], r["ended"]) if samples else None
    return {"run": run, "task": task, **{k: r.get(k) for k in keep}, "wh": used, "tries": tries}


def details(r, follow_ups):
    return {"before": r["before"], "tries": [{
        "files": t["files"], "output": middle_out(uncoloured(t["output"]), 24000), "fails": t["tests"]["fails"],
        "errors": t["tests"]["errors"],
        "calls": [{"why": why_asked(c, follow_ups), "prompt": middle_out(ask_of(c), 16000),
                   "reply": middle_out(c.get("reply"), 24000), "thinking": middle_out(c.get("thinking"), THINKING_KEPT), "finish": c.get("finish"),
                   "tokens": c.get("tokens"), "speed": c.get("speed"), "error": c.get("error")} for c in t["calls"]],
    } for t in r["tries"]]}


def uncoloured(s):
    return re.sub(r"\x1b\[[0-9;]*[A-Za-z]", "", s)


def ask_of(call):
    """The last thing the model was told, which is what differs from call to call."""
    said = [m for m in call.get("prompt", []) if m.get("role") == "user"]
    content = said[-1]["content"] if said else ""
    return content if isinstance(content, str) else json.dumps(content)


def why_asked(call, follow_ups):
    """What a message was for, when the suite's own tools sent it rather than the exercise."""
    ends = [m["content"] for m in call.get("prompt", [])[:1] + call.get("prompt", [])[-1:]]
    return next((label for mark, label in follow_ups if any(mark in str(x)[:200] for x in ends)), None)


def safe(s):
    """JSON that cannot end the script element it sits in."""
    return s.replace("<", "\\u003c")


def page(data, texts):
    read = lambda folder, kind: "\n".join(p.read_text() for p in sorted((HERE / folder).glob("*." + kind)))
    fonts = "\n".join(
        f'@font-face{{font-family:"{family}";font-weight:{weight};font-display:block;src:url(data:font/woff2;base64,'
        f'{base64.b64encode((HERE / "fonts" / file).read_bytes()).decode()}) format("woff2")}}'
        for family, weight, file in (("Geist", "400 500", "geist.woff2"), ("Geist", "600 700", "semibold.woff2"),
                                     ("Geist Mono", "400", "geist-mono.woff2")))
    parts = {
        "STYLE": fonts + "\n" + read("css", "css"),
        "DATA": safe(json.dumps(data, ensure_ascii=False, separators=(",", ":"))),
        "TEXTS": "\n".join(f'<script type="text/plain" id="{k}">{v}</script>' for k, v in texts.items()),
        "SCRIPT": '"use strict";\n(() => {\n' + read("js", "js") + "\n})();",
    }
    html = (HERE / "page.html").read_text()
    return re.sub(r"<!--(STYLE|DATA|TEXTS|SCRIPT)-->", lambda m: parts[m[1]], html)
