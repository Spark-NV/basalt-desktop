"""DebugBench: bugs planted in LeetCode solutions. LeetCode judges the original, here each problem's examples do."""
import ast
import json
import re

from ..base import git_files, git_pinned
from ..plain import Plain, exercise

SOURCE = ("https://github.com/thunlp/DebugBench", "2761bab93c4c65351b19d0ef4a94b26abe47a185")
NAMES = {"cpp": "C++", "java": "Java", "python": "Python"}
FILES = {"cpp": "solution.cpp", "java": "Solution.java", "python": "solution.py"}
KINDS = {
    "Syntax": ("illegal comment", "illegal indentation", "illegal keywords", "illegal separation", "missing colons",
               "misused == or =", "unclosed parentheses", "unclosed string"),
    "Reference": ("faulty indexing", "undefined methods", "undefined objects"),
    "Logic": ("condition error", "operation error", "other error", "variable error"),
    "Several bugs": ("double", "triple", "quadruple"),
}
KIND = {bug: kind for kind, bugs in KINDS.items() for bug in bugs}
IMPORTS = "import java.util.*; import java.util.function.*; import java.util.stream.*; "
COMPARE = ["python3", "/suite/box/compare.py"]
STEPS = {
    "cpp": [(["g++", "-std=c++17", "-O1", "-w", "-I/suite/box", "check.cpp", "-o", "check"], 60),
            (COMPARE + ["./check"], 30)],
    "java": [(["javac", "-nowarn", "-encoding", "UTF-8", "-d", "out", "Solution.java", "/suite/box/Runner.java"], 60),
             (COMPARE + ["java", "-Xmx1g", "-Xss64m", "-cp", "out", "Runner"], 30)],
    "python": [(COMPARE + ["python3", "/suite/box/run.py"], 30)],
}
ANY_ORDER = re.compile(r"(?i)\bany (arbitrary )?order")
MANY_ANSWERS = re.compile(r"(?i)any of them|any valid|any one of|(multiple|more than one) (valid |possible |correct )*"
                          r"(answer|solution|result)|any (such|possible|correct)|random|accepted")


class Suite(Plain):
    def fetched(self):
        return (self.home / "source/.git/refs/pinned").exists()

    def fetch(self, say):
        git_pinned(*SOURCE, self.home / "source")

    def exercises(self):
        proven = {f"{f.stem}/{name}" for f in (self.here / "proven").iterdir() for name in f.read_text().split()}
        return [e for e in self.candidates() if e["id"] in proven]

    def candidates(self):
        """Every exercise whose examples can be read. The folder proven names those that these examples can judge."""
        out = {}
        for path, _, data in git_files(self.home / "source", SOURCE[1], "benchmark"):
            language, bug = path.split("/")[1].removesuffix(".json").split("_", 1)
            language = language.replace("python3", "python")
            for row in json.loads(data):
                e = make(language, bug, row)
                if e:
                    out.setdefault(e["id"], e)
        return list(out.values())


def make(language, bug, row):
    cases = [c for c in map(case, row["examples"]) if c]
    if not cases or len(cases) < len(row["examples"]) or MANY_ANSWERS.search(row["description"]):
        return None
    method = method_of(language, row["oracle_code"], [name for name, _ in cases[0]["given"]])
    if not method:
        return None
    lines = [f"{len(c['given'])}\n" + "".join(text(value) + "\n" for _, value in c["given"]) for c in cases]
    tests = {"examples.json": json.dumps({
        "any_order": bool(ANY_ORDER.search(row["description"])),
        "examples": [{"call": c["call"], "want": c["want"]} for c in cases]}, indent=1, ensure_ascii=False)}
    support = {"input.txt": f"{method}\n{len(cases)}\n" + "".join(lines)}
    if language == "cpp":
        support["check.cpp"] = f'#include "leet.hpp"\n#include "{FILES[language]}"\n' \
                               f"int main() {{ return check(&Solution::{method}); }}\n"
    code = row["buggy_code"].strip("\n") + "\n"
    slug = row["slug"]
    many = KIND[bug] == "Several bugs"
    ask = f"This {NAMES[language]} solution of the problem below has {'bugs' if many else 'a bug'}. Repair it, and " \
          f"change nothing else.\n\n# {slug.replace('-', ' ').capitalize()}\n\n{row['description']}\n\n" \
          + "\n\n".join(row["examples"]) + f"\n\nLimits:\n{row['constraints']}\n\n```{language}\n{code}```\n"
    said = row.get("explanations", "")
    said = "\n".join(said) if isinstance(said, list) else said
    return exercise(
        f"{language}/{slug}--{re.sub('[^a-z]+', '-', bug.replace('==', 'equals')).strip('-')}",
        f"{slug.replace('-', ' ').capitalize()} ({bug})", ask, "Solution", FILES[language], code,
        row["oracle_code"].strip("\n") + "\n", tests, STEPS[language],
        blurb=re.split(r"(?<=\.)\s", row["description"])[0][:200], level=row["level"], topic=KIND[bug],
        notes={"What was wrong.txt": said.strip()} if said.strip() else {}, support=support,
        prefix=IMPORTS if language == "java" else "")


def text(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def case(example):
    """"Input: n = 12, k = 3 Output: 3" as values, or None when it is written in another way."""
    m = re.search(r"(?s)Input:\s*(.*?)\s*Output:\s*(.*?)\s*(?:\n\s*Explanation.*)?$", example.split("Explanation:")[0])
    if not m:
        return None
    given, rest, read = [], m[1].strip(), json.JSONDecoder()
    try:
        while rest:
            name = re.match(r"(\w+)\s*=\s*", rest)
            if not name:
                return None
            rest = rest[name.end():]
            value, end = read.raw_decode(rest)
            given.append((name[1], value))
            rest = rest[end:].lstrip(" ,\n")
        want, end = read.raw_decode(m[2])
        if m[2][end:].strip():
            return None
    except ValueError:
        return None
    return {"given": given, "want": want, "call": re.sub(r"\s+", " ", m[1])[:200]} if given else None


def method_of(language, code, names):
    """The method that takes what the examples give."""
    if language == "python":
        try:
            solution = next(x for x in ast.parse(code).body if isinstance(x, ast.ClassDef) and x.name == "Solution")
        except (SyntaxError, StopIteration):
            return None
        found = [(f.name, [a.arg for a in f.args.args[1:]]) for f in solution.body if isinstance(f, ast.FunctionDef)]
    else:
        found = [(name, re.findall(r"(\w+)\s*(?:\[\])?\s*(?:,|$)", re.sub(r"<[^()]*?>", "", given)))
                 for name, given in re.findall(r"(\w+)\s*\(([^()]*)\)\s*(?:const\s*)?\{", code)]
    found = [(name, given) for name, given in found if name not in ("if", "for", "while", "switch", "Solution")]
    low = [n.lower() for n in names]
    same = [name for name, given in found if [g.lower().strip("_") for g in given] == low]
    fits = [name for name, given in found if len(given) == len(names)]
    return same[0] if same else fits[0] if len(fits) == 1 else None
