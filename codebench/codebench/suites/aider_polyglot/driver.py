"""Runs inside the box. Aider's benchmark does the work; this feeds it one exercise at a time and writes down what
happens at each try: the code, the test output and the time. Nothing it adds is shown to the model."""
import json
import re
import shutil
import subprocess
import sys
import time
import traceback
from pathlib import Path

sys.path.insert(0, "/aider/benchmark")
import benchmark  # noqa: E402

CLEAN = Path("/exercises")
WORK = Path("/tmp/work")
PATIENCE = 90


def say(kind, **more):
    with open("/out/events.jsonl", "a") as f:
        f.write(json.dumps({"kind": kind, "at": time.time(), **more}) + "\n")


def code_of(testdir):
    """The files the model may change, as they are now."""
    config = json.loads((testdir / ".meta/config.json").read_text())["files"]
    names = [n for n in config["solution"] if n not in ("CMakeLists.txt", "Cargo.toml")]
    return {n: (testdir / n).read_text(errors="replace") for n in names if (testdir / n).is_file()}


def every_test(testdir, language):
    """Go names only the tests that fail. Ask again for all of them, to know how many passed."""
    if language != "go":
        return ""
    try:
        return subprocess.run(["go", "test", "-v", "./..."], cwd=testdir, capture_output=True, text=True,
                              timeout=60, errors="replace").stdout
    except subprocess.TimeoutExpired:
        return ""


def watch(task):
    """Stand in for Aider's test step and note what goes in and comes out."""
    judge = benchmark.run_unit_tests

    def watched(original, testdir, history, tests):
        began = time.time()
        seen = {"id": task["id"], "files": code_of(testdir)}
        raw = {}
        clean = benchmark.cleanup_test_output

        def keep(output, folder):
            raw["output"] = output.replace(str(folder), folder.name)
            return clean(output, folder)

        benchmark.cleanup_test_output = keep
        try:
            errors = judge(original, testdir, history, tests)
        except subprocess.TimeoutExpired as e:
            partial = e.output or b""
            partial = partial.decode(errors="replace") if isinstance(partial, bytes) else partial
            say("try", began=began, passed=False, timeout=True, output=partial, **seen)
            raise
        finally:
            benchmark.cleanup_test_output = clean
        took = time.time() - began
        output = raw.get("output", "")
        more = every_test(testdir, task["language"])
        say("try", began=began, passed=not errors, timeout=False, output=output, all_tests=more, test_seconds=took,
            **seen)
        return errors

    benchmark.run_unit_tests = watched
    return judge


def main():
    job = json.loads(Path("/job.json").read_text())
    for module in (benchmark.sendchat, benchmark.base_coder, benchmark.models):
        module.RETRY_TIMEOUT = PATIENCE
    benchmark.models.register_models(["/settings.json"])
    if job["context"]:
        # Aider sums up its own chat after 1,024 tokens for a model it knows no size of.
        benchmark.models.model_info_manager.local_model_metadata["openai/" + job["model"]] = {
            "max_input_tokens": job["context"], "max_tokens": job["context"], "litellm_provider": "openai",
            "mode": "chat", "input_cost_per_token": 0, "output_cost_per_token": 0}
    for task in job["tasks"]:
        lang, name = task["id"].split("/")
        inner = Path(lang) / "exercises/practice" / name
        testdir = WORK / inner
        shutil.copytree(CLEAN / inner, testdir)
        say("start", id=task["id"], before=code_of(testdir))
        judge = watch(task)
        try:
            r = benchmark.run_test_real(
                CLEAN, testdir, "openai/" + job["model"], "whole", job["tries"], False, False, False, "pinned",
                None, None, None, reasoning_effort=job["effort"])
            say("done", id=task["id"], outcomes=r["tests_outcomes"], malformed=r["num_malformed_responses"],
                asked=r["num_user_asks"], lazy=r["lazy_comments"], full=r["num_exhausted_context_windows"])
        except Exception:
            say("broke", id=task["id"], why=re.sub(r"\x1b\[[0-9;]*m", "", traceback.format_exc())[-3000:])
        finally:
            benchmark.run_unit_tests = judge
            shutil.rmtree(testdir, ignore_errors=True)


main()
