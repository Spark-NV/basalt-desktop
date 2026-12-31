"""Where everything lives on disk. A session takes one or more models through one or more suites.

    <home>/suites/<suite>/                 what a suite downloaded
    <home>/sessions/<id>/session.json      what was asked: suites, models, and a run for each pair
    <home>/sessions/<id>/status.json       how far it is, for whoever watches
    <home>/sessions/<id>/results/<run>/    one file per finished exercise
    <home>/sessions/<id>/samples/<run>.csv graphics card readings
    <home>/sessions/<id>/report.html       the report
    <home>/work/                           what a box can see while it runs; empty in between
"""
import json
import os
import re
import shutil
from pathlib import Path


def home():
    given = os.environ.get("CODEBENCH_HOME")
    if given:
        return Path(given)
    return Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "basalt-codebench"


def slug(name):
    return re.sub(r"[^A-Za-z0-9.-]+", "-", name).strip("-.") or "x"


def read(path, default=None):
    try:
        return json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return default


def write(path, value, indent=None):
    """Whole or not at all: a reader never sees half a file."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f"{path.name}.{os.getpid()}.tmp")
    tmp.write_text(json.dumps(value, indent=indent, ensure_ascii=False))
    os.replace(tmp, path)


class Session:
    def __init__(self, sid):
        if slug(sid) != sid:
            raise ValueError(f"{sid} is not a test's name")
        self.id = sid
        self.dir = home() / "sessions" / sid
        self.work = home() / "work" / sid

    @property
    def info(self):
        """A session from before there could be several suites names its only one once, for all its runs."""
        info = read(self.dir / "session.json", {})
        if "suite" in info:
            only = info.pop("suite")
            info["suites"] = [only]
            for run in info["runs"]:
                run.update(suite=only["id"], count=info["count"])
        return info

    def tasks(self, suite):
        """The exercises picked from one suite."""
        return [t for t in read(self.dir / "tasks.json") if t.get("suite", suite) == suite]

    def save(self, info):
        write(self.dir / "session.json", info, indent=1)

    @property
    def status(self):
        return read(self.dir / "status.json", {})

    def result_file(self, run, task):
        return self.dir / "results" / run / (task.replace("/", "__") + ".json")

    def results(self, run):
        return [r for f in sorted((self.dir / "results" / run).glob("*.json")) if (r := read(f))]

    def samples(self, run):
        try:
            lines = (self.dir / "samples" / f"{run}.csv").read_text().splitlines()
        except OSError:
            return []
        return [[float(x) for x in line.split(",")] for line in lines if line.count(",") == 4]

    def wipe_work(self):
        shutil.rmtree(self.work, ignore_errors=True)


def level(run):
    """How hard a run's model thinks. Older tests left out a model's own level, which its description then names."""
    return run["effort"] or run["about"].get("effort")


def sessions():
    """Newest first."""
    root = home() / "sessions"
    found = [Session(d.name) for d in root.iterdir() if (d / "session.json").exists()] if root.exists() else []
    return sorted(found, key=lambda s: s.id, reverse=True)
