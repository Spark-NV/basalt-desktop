"""Runs a solution over the examples of its problem and marks each one."""
import json
import math
import signal
import subprocess
import sys
from pathlib import Path

LIMIT = 10


def like(got, want):
    if isinstance(got, bool) or isinstance(want, bool):
        return got is want
    if isinstance(got, (int, float)) and isinstance(want, (int, float)):
        return got == want if isinstance(want, int) and isinstance(got, int) else math.isclose(got, want, abs_tol=1e-5)
    if isinstance(got, list) and isinstance(want, list):
        return len(got) == len(want) and all(map(like, got, want))
    return got == want


def in_order(value):
    return sorted(map(in_order, value), key=json.dumps) if isinstance(value, list) else value


def text(value):
    return json.dumps(value, ensure_ascii=False)


asked = json.loads(Path("examples.json").read_text())
results = Path("results.txt")
results.touch()
ended = ""
try:
    code = subprocess.run(sys.argv[1:], timeout=LIMIT).returncode
    ended = signal.strsignal(-code) if code < 0 else f"the program ended early with code {code}"
except subprocess.TimeoutExpired:
    code, ended = 124, f"timed out after {LIMIT} seconds"
sys.stdout.flush()
lines = results.read_text(errors="replace").split("\n")[:-1]
if not lines and code == 1:
    sys.exit(1)  # it did not start, and has said why
good = True
for i, example in enumerate(asked["examples"]):
    if i > len(lines):
        break  # the program ended at an earlier one
    wrong = ""
    if i == len(lines):
        wrong = f"  crashed: {ended}"
    elif lines[i].startswith("!"):
        wrong = f"  crashed: {lines[i][1:]}"
    else:
        try:
            got = json.loads(lines[i])
        except ValueError:
            got = lines[i]
        pair = (got, example["want"])
        if not like(*(map(in_order, pair) if asked["any_order"] else pair)):
            wrong = f"  want: {text(example['want'])}\n  got: {text(got)}"
    print(f"[{'fail' if wrong else 'pass'}] {example['call']}" + ("\n" + wrong) * bool(wrong))
    good = good and not wrong
sys.exit(124 if code == 124 else 0 if good else 1)
