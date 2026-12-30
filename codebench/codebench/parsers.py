"""Reads what the test tools of each language print. Every reader returns the same:

    passed, total   how many tests passed, of how many that ran
    errors          why the code did not even start: {where, text}
    fails           the tests that failed: {name, kind, want, got, text}

`kind` is "" for a plain wrong result, "unchecked" when an error the test wanted never came, and "crash" when the code
stopped with an error of its own."""
import re

ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")


def fail(name, kind="", want=None, got=None, text=""):
    return {"name": name.strip(), "kind": kind, "want": want, "got": got, "text": text.strip()[:600]}


def error(where, text):
    return {"where": where, "text": text.strip()[:400]}


def unquote(s):
    s = s.strip()
    return s[1:-1] if len(s) > 1 and s[0] == s[-1] and s[0] in "\"'`" else s


def python(out, _):
    count = {k: int(n) for n, k in re.findall(r"(\d+) (passed|failed|error)", out.rsplit("\n=", 1)[-1])}
    errors, fails = [], []
    parts = re.split(r"(?m)^_+ (\S.*?) _+$", out.split("= short test summary")[0])
    for name, body in zip(parts[1::2], parts[2::2]):
        said = [line[1:].strip() for line in body.split("\n") if re.match(r"E\s", line)]
        first = next((s for s in said if s), "")
        where = re.findall(r"(?m)^(\S+\.py):(\d+): ", body)
        if name.startswith("ERROR collecting"):
            last = next((s for s in reversed(said) if re.match(r"\w*(Error|Exception)\b", s)), first)
            errors.append(error(":".join(where[-1]) if where else name[17:], last))
            continue
        name = name.split(".")[-1]
        pair = re.match(r"AssertionError: (.+?) (?:!=|not greater than|is not|== ) ?(.+)$", first) \
            or re.match(r"assert (?!not )(.+?) == (.+)$", first)
        if re.search(r"AssertionError: \S+ not raised|DID NOT RAISE", first):
            fails.append(fail(name, "unchecked", text=first))
        elif first.startswith(("AssertionError", "assert")):
            got, want = pair.groups() if pair else (None, None)
            fails.append(fail(name, "", want and unquote(want), got and unquote(got), "\n".join(said[:14])))
        else:
            fails.append(fail(name, "crash", text=first))
    passed = count.get("passed", 0)
    return passed, passed + count.get("failed", 0) + (count.get("error", 0) if not errors else 0), errors, fails


def rust(out, _):
    errors = [error(where or "", text) for text, where in re.findall(
        r"(?m)^error(?:\[E\d+\])?: (.+)(?:\n\s*--> (\S+))?", out)
        if not re.match(r"(could not compile|test failed|aborting|\d+ targets? failed)", text)]
    tests = re.findall(r"(?m)^test (\S+)(?: - should panic)? \.\.\. (ok|FAILED)", out)
    fails = []
    said = dict(re.findall(r"(?ms)^---- (\S+) stdout ----\n(.*?)(?=^---- |\nfailures:|\Z)", out))
    for name, state in tests:
        if state == "ok":
            continue
        body = said.get(name, "")
        left, right = re.search(r"(?m)^\s*left: (.*)$", body), re.search(r"(?m)^\s*right: (.*)$", body)
        if "did not panic as expected" in body:
            fails.append(fail(name, "unchecked", text=body))
        elif left and right:
            fails.append(fail(name, "", unquote(right[1]), unquote(left[1]), body))
        else:
            own = re.search(r"panicked at (src/\S+?):?\n", body)
            fails.append(fail(name, "crash" if own else "", text=body))
    return sum(s == "ok" for _, s in tests), len(tests), errors if not tests else [], fails


def kotlin(out, _):
    return 0, 0, [error(where, text) for where, text in re.findall(
        r"(?m)^(?:file:/*)?(\S+?\.kt:\d+:\d+):? error: (.+)$", out)], []


def checks(out):
    """The marks that the shared test boxes print: [pass] NAME, [fail] NAME, and what was wanted and got below it."""
    passed = len(re.findall(r"(?m)^\[pass\] ", out))
    fails = []
    for name, body in re.findall(r"(?m)^\[fail\] (.*)\n((?:  .*(?:\n|$))*)", out + "\n"):
        said = dict(re.findall(r"(?m)^  (want|got|crashed): (.*)$", body))
        fails.append(fail(name, "crash" if "crashed" in said else "", said.get("want"), said.get("got"),
                          said.get("crashed") or body))
    return passed, passed + len(fails), [], fails


def go(out, all_tests):
    errors = [error(where, text) for where, text in re.findall(
        r"(?m)^(?:vet: )?(?:\./)?(\S+?\.go:\d+(?::\d+)?): (.+)$", out)]
    full = all_tests if "--- " in all_tests else out
    marks = re.findall(r"(?m)^\s*--- (PASS|FAIL): (\S+)", full)
    if not marks:
        if "panic:" in out:
            return 0, 0, [], [fail("the whole test", "crash", text=out[out.index("panic:"):][:600])]
        return 0, 0, errors, []
    names = [n for _, n in marks]
    leaves = [(s, n) for s, n in marks if not any(o.startswith(n + "/") for o in names)]
    fails = []
    blocks = re.split(r"(?m)^\s*--- (?:FAIL|PASS): (\S+).*$", out)
    said = dict(zip(blocks[1::2], blocks[2::2]))
    for state, name in leaves:
        if state == "PASS":
            continue
        body = said.get(name, "")
        text = re.sub(r"(?m)^\s*\S+_test\.go:\d+:\s*", "", body).split("\nFAIL")[0].strip()
        got = want = None
        for form in (r"(?s)=\s*(.+?)[,;]?\s+want:?\s+(.+)", r"(?s)\bgot:?\s*(.+?)[,;.]?\s+(?:want|expected):?\s*(.+)",
                     r"(?s)()\b(?:want|expected|expect):?\s*(.+?)[,;.]?\s+(?:but )?(?:got|actual):?\s*(.+)"):
            m = re.search(form, text)
            if m:
                got, want = m.groups() if len(m.groups()) == 2 else (m[3], m[2])
                break
        kind = ""
        if re.search(r"(?i)expected (an )?error|error (was )?expected|got nil|want(ed)? error|should have .*error", text):
            kind, got, want = "unchecked", None, None
        elif "panic" in text:
            kind = "crash"
        fails.append(fail(name.replace("_", " "), kind, want and unquote(want), got and unquote(got), text))
    return sum(s == "PASS" for s, _ in leaves), len(leaves), [], fails


def java(out, _):
    errors = []
    for where, text, body in re.findall(r"(?m)^(\S+?\.java:\d+): error: (.+)\n((?:(?!\S+\.java:\d+: ).*\n){0,6})", out):
        symbol = re.search(r"symbol:\s*(.+)", body)
        errors.append(error(where.split("/")[-1], text + (f" ({symbol[1].strip()})" if symbol else "")))
    parts = re.split(r"(?m)^(\S.* > .+?) (PASSED|FAILED|SKIPPED)$", out)
    passed, fails = 0, []
    for name, state, body in zip(parts[1::3], parts[2::3], parts[3::3]):
        if state == "PASSED":
            passed += 1
        if state != "FAILED":
            continue
        name = name.split(" > ")[-1].removesuffix("()")
        lines = [x.strip() for x in body.split("\n") if x.strip() and not x.strip().startswith("at ")]
        text = "\n".join(lines).split("tests completed")[0]
        got = want = None
        for form in (r"(?s)expected: <(.*?)> but was: <(.*?)>", r"(?s)expected:\s*(.+?)\s*but was:\s*(.+)$",
                     r"(?s)Expecting (?:actual )?message to be:\s*(.+?)\s*but was:\s*(.+?)(?:\n\n|\nThrowable|$)",
                     r"(?s)()Expecting actual:\s*(.+?)\s*to (?:be equal to|be close to|contain(?: exactly)?[^:]*|be):\s*(.+?)(?:\n|$)"):
            m = re.search(form, text)
            if m:
                want, got = m.groups() if len(m.groups()) == 2 else (m[3], m[2])
                break
        kind = ""
        if re.search(r"Expecting code to raise a throwable|Expected .* to be thrown, but nothing was thrown", text):
            kind = "unchecked"
        elif want is None and not re.search(r"Assertion|Expect", lines[0] if lines else ""):
            kind = "crash"
        fails.append(fail(name, kind, want and unquote(want), got and unquote(got), text))
    return passed, passed + len(fails), errors if not passed and not fails else [], fails


def javascript(out, _):
    passed = len(re.findall(r"(?m)^\s*✓ ", out))
    names = re.findall(r"(?m)^\s*✕ (.+?)(?: \(\d+ ?m?s\))?$", out)
    errors, fails = [], []
    if "Test suite failed to run" in out:
        body = out.split("Test suite failed to run", 1)[1]
        line = next((x.strip() for x in body.split("\n") if re.search(r"Error|Cannot|must", x)), "It did not start")
        errors.append(error("", line))
    parts = re.split(r"(?m)^  ● (.+)$", out)
    seen = set()
    for title, body in zip(parts[1::2], parts[2::2]):
        name = title.split(" › ")[-1].strip()
        if name not in names or title in seen:
            continue
        seen.add(title)
        text = re.split(r"(?m)^\s*>?\s*\d+ \|", body)[0].strip()
        want = re.search(r"(?m)^\s*Expected(?: message| value| substring)?: +(.+)$", text)
        got = re.search(r"(?m)^\s*Received(?: message| value)?: +(.+)$", text)
        kind = ""
        if "did not throw" in text:
            kind = "unchecked"
        elif re.match(r"\w*Error: ", text):
            kind = "crash"
        if kind or not (want and got):
            fails.append(fail(name, kind, text=text))
        else:
            fails.append(fail(name, "", unquote(want[1]), unquote(got[1]), text))
    return passed, passed + len(names), errors, fails


def cpp(out, _):
    errors = [error(where, text) for where, text in re.findall(
        r"(?m)^(\S+?:\d+(?::\d+)?): (?:fatal )?error: (.+)$", out)]
    errors += [error("", f"undefined reference to {x}") for x in re.findall(r"undefined reference to (.+)", out)]
    if errors:
        return 0, 0, errors, []
    whole = re.search(r"All tests passed \(.*?(\d+) test cases?\)", out)
    if whole:
        return int(whole[1]), int(whole[1]), [], []
    cases = re.search(r"test cases:\s*(\d+)(.*)", out)
    total = int(cases[1]) if cases else 0
    ok = re.search(r"(\d+) passed", cases[2]) if cases else None
    fails, seen = [], set()
    blocks = re.split(r"(?m)^-{70,}\n", out)
    for title, body in zip(blocks, blocks[1:]):
        for m in re.finditer(r"(?ms)^\S+?:\d+: FAILED:\n(.*?)(?=^\S+?:\d+: FAILED:|^-{70,}|^={70,}|\Z)", body):
            name, text = title.strip().split("\n")[0], m[1].strip()
            if name in seen:
                continue
            seen.add(name)
            both = re.search(r"(?s)with expansion:\s*(.+?)\s*==\s*(.+)", text)
            if "no exception was thrown" in text:
                fails.append(fail(name, "unchecked", text=text))
            elif "unexpected exception" in text or "fatal error condition" in text:
                fails.append(fail(name, "crash", text=text))
            else:
                fails.append(fail(name, "", both and unquote(both[2]), both and unquote(both[1]), text))
    return int(ok[1]) if ok else 0, total, [], fails


READERS = {"python": python, "rust": rust, "go": go, "java": java, "javascript": javascript, "cpp": cpp,
           "c": cpp, "kotlin": kotlin}


def read(language, output, all_tests=""):
    output = ANSI.sub("", output)
    if re.search(r"(?m)^\[(pass|fail)\] ", output):
        passed, total, errors, fails = checks(output)
    else:
        passed, total, errors, fails = READERS[language](output, ANSI.sub("", all_tests or ""))
    seen, own = set(), []
    for e in errors:
        if e["text"] not in seen:
            seen.add(e["text"])
            own.append(e)
    return {"passed": passed, "total": max(total, passed + len(fails)), "errors": own[:20], "error_count": len(own),
            "fails": fails[:40]}
