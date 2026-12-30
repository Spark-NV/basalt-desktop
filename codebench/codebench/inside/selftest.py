"""Runs inside the box, with the official answers and with the untouched exercises. No model is involved."""
import json
import os
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import judge


def one(folder):
    exercise = json.loads((folder / "exercise.json").read_text())
    return exercise["id"], judge.judge(exercise, exercise["official"]), judge.judge(exercise, exercise["files"])


Path(os.environ["HOME"]).mkdir(exist_ok=True)
with ThreadPoolExecutor(8) as pool:
    said = list(pool.map(one, sorted(judge.CLEAN.iterdir())))
wrong = {name: solved["output"][-1500:] for name, solved, _ in said if not solved["passed"]}
Path("/out/selftest.json").write_text(json.dumps({
    "exercises": len(said), "official_answers_that_fail": sorted(wrong),
    "pass_untouched": sorted(name for name, _, untouched in said if untouched["passed"])}))
Path("/out/why.json").write_text(json.dumps(wrong))
