"""Suites that ask for one file, test it and show the errors. Such a suite only lists its exercises; the driver, the
judge, the self-test and the test box in codebench/inside are the same for all of them."""
import os
import subprocess
import tempfile
from pathlib import Path

from .. import box, store
from .base import INSIDE, Suite

REPLY = "Reply with the whole file `{name}` in one code block."


class Plain(Suite):
    command = ["bash", "/inside/start.sh"]
    _all = None

    def exercises(self):
        """Every exercise as `exercise()` makes it."""
        raise NotImplementedError

    def by_id(self):
        if self._all is None:
            self._all = {e["id"]: e for e in self.exercises()}
        return self._all

    def tasks(self):
        shown = ("id", "language", "title", "blurb", "level", "topic", "tests")
        return [{k: e[k] for k in shown} | {"instructions": e["prompt"], "official": {**e["official"], **e["notes"]}}
                for e in self.by_id().values()]

    def stage(self, ids, dest, answers=False):
        for tid in ids:
            e = self.by_id()[tid]
            keep = ("id", "prompt", "must", "files", "tests", "support", "prefix", "steps")
            store.write(dest / tid.replace("/", "__") / "exercise.json",
                        {k: e[k] for k in keep + ("official",) * answers})

    def build_files(self):
        return {"Dockerfile": (INSIDE / "Dockerfile").read_bytes()}

    def model_settings(self, run):
        """Basalt fills in each model's own sampling."""
        return {"max_tokens": 65536}

    def selftest(self):
        """Every official answer must pass and every untouched exercise must fail."""
        with tempfile.TemporaryDirectory(prefix="codebench-") as d:
            d = Path(d)
            (d / "out").mkdir()
            self.stage(list(self.by_id()), d / "exercises", answers=True)
            p = box.start(f"{self.tag.split(':')[0]}-selftest-{os.getpid()}", self.tag, [
                (d / "exercises", "/exercises", False), (INSIDE, "/inside", False), (self.here, "/suite", False),
                (d / "out", "/out", True)], ["python3", "/inside/selftest.py"],
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            said = p.communicate()[0]
            r = store.read(d / "out/selftest.json")
            why = store.read(d / "out/why.json", {})
        if not r:
            raise RuntimeError(f"The self-test did not finish. {said[-600:]}")
        store.write(self.home / "selftest-output.json", why, indent=1)
        return {**r, "good": not r["official_answers_that_fail"] and not r["pass_untouched"]
                and r["exercises"] == self.info["count"]}


def exercise(id, title, prompt, must, name, before, official, tests, steps, blurb="", level=None, topic=None,
             notes=None, support=None, prefix=""):
    """One exercise. The model writes the file `name`, which holds `before` when it starts and must define `must`.
    `steps` are (command, seconds), run in order over that file, `tests` and `support` until one fails. `notes` are
    shown beside the official answer; `support` is not shown; `prefix` goes before the model's code in its file."""
    return {"id": id, "language": id.split("/")[0], "title": title, "blurb": blurb, "level": level, "topic": topic,
            "prompt": prompt.strip() + "\n\n" + REPLY.format(name=name.split("/")[-1]), "must": must,
            "files": {name: before}, "official": {name: official}, "tests": tests, "notes": notes or {},
            "support": support or {}, "prefix": prefix,
            "steps": [{"run": run, "seconds": seconds} for run, seconds in steps]}
