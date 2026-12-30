"""Runs inside the box: puts an answer beside its tests and runs the exercise's steps over it."""
import json
import os
import resource
import shutil
import signal
import subprocess
import tempfile
import time
from pathlib import Path

CLEAN = Path("/exercises")
MOST_OUTPUT = 60_000
TOO_LONG = 124  # what a step returns when it stopped a program itself


def load(task):
    return json.loads((CLEAN / task.replace("/", "__") / "exercise.json").read_text())


def limits():
    resource.setrlimit(resource.RLIMIT_FSIZE, (64 << 20, 64 << 20))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))


def step(command, seconds, folder, log):
    """The exit code, or None when it had to be stopped."""
    p = subprocess.Popen(command, cwd=folder, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                         start_new_session=True, preexec_fn=limits)
    try:
        code = p.wait(seconds)
    except subprocess.TimeoutExpired:
        code = TOO_LONG
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    p.wait()
    return None if code == TOO_LONG else code


def judge(exercise, files):
    """{"passed", "timeout", "output", "test_seconds"} for one answer."""
    folder = Path(tempfile.mkdtemp(prefix="work-"))
    handle, log_file = tempfile.mkstemp(prefix="log-")
    try:
        for name, text in {**exercise["support"], **exercise["tests"], **files}.items():
            f = folder / name
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_text(exercise["prefix"] * (name in files) + text)
        began, code = time.time(), 0
        with open(handle, "wb") as log:
            for one in exercise["steps"]:
                code = step(one["run"], one["seconds"], folder, log)
                if code != 0:
                    break
        took = time.time() - began
        said = Path(log_file).read_text(errors="replace").replace(f"{folder}/", "")
    finally:
        shutil.rmtree(folder, ignore_errors=True)
        os.unlink(log_file)
    if len(said) > MOST_OUTPUT:
        said = said[:MOST_OUTPUT // 2] + "\n[…]\n" + said[-MOST_OUTPUT // 2:]
    if code is not None and code < 0:
        said += f"\n[fail] the program was stopped\n  crashed: {signal.strsignal(-code)}\n"
    return {"passed": code == 0, "timeout": code is None, "output": said, "test_seconds": took}
