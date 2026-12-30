"""Runs inside the box, with the official answers or with the untouched exercises. No model is involved."""
import json
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, "/aider/benchmark")
import benchmark  # noqa: E402

SRC = Path("/exercises")


def solve(d, lang, files):
    if lang == "java":
        shutil.copytree(d / ".meta/src/reference/java", d / "src/main/java", dirs_exist_ok=True)
        return
    sols = [s for s in files["solution"] if s != "Cargo.toml"]
    for example in files["example"]:
        same = [s for s in sols if Path(s).suffix == Path(example).suffix]
        shutil.copy(d / example, d / (same or sols)[0])
    if (d / ".meta/Cargo-example.toml").exists():
        shutil.copy(d / ".meta/Cargo-example.toml", d / "Cargo.toml")


def one(ex, solved):
    rel = ex.relative_to(SRC)
    d = Path("/tmp/work") / str(solved) / rel
    shutil.copytree(ex, d)
    files = json.loads((d / ".meta/config.json").read_text())["files"]
    if solved:
        solve(d, rel.parts[0], files)
    try:
        out = benchmark.run_unit_tests(SRC, d, d / "log.md", files["test"])
    except subprocess.TimeoutExpired:
        out = "timed out"
    shutil.rmtree(d, ignore_errors=True)
    return f"{rel.parts[0]}/{rel.parts[3]}", out


exercises = sorted(p for p in SRC.glob("*/exercises/practice/*") if p.is_dir())
said = {}
for solved in (True, False):
    with ThreadPoolExecutor(6) as pool:
        said[solved] = dict(pool.map(lambda e: one(e, solved), exercises))
Path("/out/selftest.json").write_text(json.dumps({
    "exercises": len(exercises),
    "official_answers_that_fail": sorted(n for n, o in said[True].items() if o),
    "pass_untouched": sorted(n for n, o in said[False].items() if not o)}))
