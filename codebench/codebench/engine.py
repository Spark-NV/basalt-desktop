"""Runs a session: each chosen model, one after another, over the same exercises of every chosen suite, each saved as
it finishes."""
import datetime
import json
import os
import signal
import tempfile
import threading
import time
from pathlib import Path

from . import analyze, basalt, box, pick, report, store, suites
from .bridge import Bridge
from .gpu import Sampler


class Stopped(Exception):
    pass


def new_session(chosen, count, entries, seed=1, name=""):
    """`chosen` is [(suite, its languages or None)], and `count` exercises are picked from each. `entries` is
    [{"model": ..., "effort": ... or None, "template": ... or None}]; the same model may be in it once for each pair of
    effort and chat template. With no template it is the model's own chat template. With no effort it is the
    model's own, noted by name: that default can change between two tests."""
    picked, infos = [], []
    for suite, languages in dict(chosen).items():
        s = suites.get(suite)
        if not s.fetched():
            raise RuntimeError(f"{s.info['name']} is not set up yet.")
        tasks = pick.pick(s.tasks(), count, languages, seed)
        if not tasks:
            raise ValueError(f"No exercises of {s.info['name']} match.")
        picked += [{**t, "suite": suite} for t in tasks]
        infos.append({**s.info})
    if not infos:
        raise ValueError("Choose at least one suite.")
    known = {m["id"]: m for m in basalt.models()}
    runs = []
    for e in entries:
        m = known.get(e["model"])
        if not m:
            raise ValueError(f"Basalt has no model called {e['model']}. It has: {', '.join(known)}")
        effort = e.get("effort") or m["effort"]
        if e.get("effort") and effort not in m["efforts"]:
            raise ValueError(f"{m['id']} thinks at these levels: {', '.join(m['efforts']) or 'none'}")
        template = e.get("template")
        if template and template not in m["templates"]:
            raise ValueError(f"{m['id']} has these chat templates: {', '.join(['default', *m['templates']])}")
        for suite in infos:
            key = store.slug("-".join(filter(None, (m["id"], effort, template, suite["id"]))))
            if key not in [r["key"] for r in runs]:
                runs.append({"key": key, "model": m["id"], "effort": effort, "template": template, "about": m,
                             "suite": suite["id"],
                             "count": sum(t["suite"] == suite["id"] for t in picked)})
    if not runs:
        raise ValueError("Choose at least one model.")
    # A model's levels and suites follow each other, so that it is loaded once.
    order = [r["model"] for r in runs]
    runs.sort(key=lambda r: order.index(r["model"]))
    now = datetime.datetime.now()
    session = store.Session(now.strftime("%Y-%m-%d-%H%M%S"))
    session.save({
        "id": session.id, "name": name, "suites": infos, "created": now.isoformat(timespec="seconds"),
        "count": len(picked), "seed": seed, "runs": runs, "hardware": basalt.hardware()})
    store.write(session.dir / "tasks.json", picked)
    return session


class Progress:
    """status.json, kept fresh by a thread, so a watcher sees a model think."""

    def __init__(self, session, info):
        self.session, self.lock, self.bridge = session, threading.RLock(), None
        self.data = {"id": session.id, "state": "starting", "pid": os.getpid(), "started": time.time(),
                     "total": info["count"], "message": "Getting ready", "task": None, "run": None,
                     "runs": [{"key": r["key"], "model": r["model"], "effort": store.level(r),
                               "template": r.get("template"), "suite": r["suite"],
                               "total": r["count"], "state": "waiting",
                               "done": 0, "passed": 0, "first": 0, "broke": 0, "seconds": 0} for r in info["runs"]]}
        self.over = threading.Event()
        threading.Thread(target=self._beat, daemon=True).start()

    def set(self, **changes):
        with self.lock:
            self.data.update(changes)
        self.save()

    def run(self, key, **changes):
        with self.lock:
            next(r for r in self.data["runs"] if r["key"] == key).update(changes)
        self.save()

    def save(self):
        with self.lock:
            live = self.bridge and self.bridge.live
            self.data["live"] = live and {
                "seconds": round(time.time() - live["since"]), "tokens": live["pieces"], "writing": live["writing"]}
            self.data["away"] = self.bridge and self.bridge.away
            self.data["beat"] = time.time()
            store.write(self.session.dir / "status.json", self.data)

    def _beat(self):
        while not self.over.wait(1):
            self.save()

    def end(self, **changes):
        self.over.set()
        self.bridge = None
        self.set(task=None, **changes)


def alive(status):
    """Whether the process behind a status still runs."""
    try:
        os.kill(int(status["pid"]), 0)
        return b"codebench" in Path(f"/proc/{int(status['pid'])}/cmdline").read_bytes()
    except (OSError, KeyError, ValueError, TypeError):
        return False


def running():
    return next((s for s in store.sessions()[:20] if alive(s.status)), None)


def tally(results):
    judged = [r for r in results if not r.get("broke")]
    return {"done": len(results), "broke": len(results) - len(judged),
            "passed": sum(r["passed"] for r in judged),
            "first": sum(bool(r["tries"] and r["tries"][0]["passed"]) for r in judged),
            "seconds": round(sum(r["seconds"] for r in results))}


def run_session(session):
    """Run what is not done yet. Safe to call again after a stop: finished exercises are kept."""
    info = session.info
    chosen = {s["id"]: suites.get(s["id"]) for s in info["suites"]}
    progress = Progress(session, info)

    def stop(*_):
        raise Stopped

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    try:
        why = box.trouble()
        if why:
            raise RuntimeError(why)
        for suite in chosen.values():
            if suite.ready():
                suite.install(lambda m: progress.set(message=m))
        for run in info["runs"]:
            progress.run(run["key"], **tally(session.results(run["key"])))
        progress.set(state="running")
        for run in info["runs"]:
            one_run(session, info, chosen[run["suite"]], run, progress)
        progress.set(message="Writing the report")
        file = report.write(session)
        progress.end(state="done", message="Finished", report=str(file), ended=time.time())
    except Stopped:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        file = report.write(session) if any(session.results(r["key"]) for r in info["runs"]) else None
        progress.end(state="stopped", message="Stopped", report=file and str(file), ended=time.time())
    except Exception as e:
        progress.end(state="failed", message=str(e) or type(e).__suite_, ended=time.time())
        raise
    finally:
        session.wipe_work()


def one_run(session, info, suite, run, progress):
    key = run["key"]
    tasks = {t["id"]: t for t in session.tasks(run["suite"])}
    # An exercise the tools broke on says nothing about the model: it gets another go.
    finished = {r["id"] for r in session.results(key) if not r.get("broke")}
    todo = [t for t in tasks.values() if t["id"] not in finished]
    if not todo:
        progress.run(key, state="done")
        return
    progress.run(key, state="loading")
    progress.set(run=key, message=f"Loading {run['model']}")
    began = time.time()
    basalt.load(run["model"])
    run["load_seconds"] = round(time.time() - began, 1)
    session.save(info)

    session.wipe_work()
    work = session.work / key
    out = work / "out"
    out.mkdir(parents=True)
    suite.stage([t["id"] for t in todo], work / "exercises")
    store.write(work / "job.json", {
        "model": run["model"], "effort": store.level(run), "tries": suite.info["tries"],
        "context": run["about"]["context"],
        "tasks": [{"id": t["id"], "language": t["language"]} for t in todo]})
    store.write(work / "settings.json", suite.model_settings(run))
    progress.run(key, state="running")
    how = ", ".join(filter(None, (store.level(run), run.get("template"))))
    progress.set(message=f"Testing {run['model']}{f' ({how})' if how else ''} on {suite.info['name']}")
    name = "basalt-codebench-" + store.slug(session.id)
    # A socket's path must be short, whatever the data folder is called.
    with tempfile.TemporaryDirectory(prefix="codebench-") as short, \
            open(session.dir / "log.txt", "a") as log, Sampler(session.dir / "samples" / f"{key}.csv"):
        bridge = progress.bridge = Bridge(Path(short) / "basalt.sock", run["model"], run.get("template"))
        events = out / "events.jsonl"
        events.touch()
        process = box.start(name, suite.tag, [
            (work / "exercises", "/exercises", False), (work / "job.json", "/job.json", False),
            (work / "settings.json", "/settings.json", False), (suite.here, "/suite", False),
            (suites.INSIDE, "/inside", False), (short, "/bridge", False), (out, "/out", True)], suite.command,
            stdout=log, stderr=log)
        try:
            with open(events) as f:
                follow(session, run, tasks, bridge, progress, process, f)
        finally:
            if process.poll() is None:
                box.kill(name)
                process.wait()
            bridge.close()
            progress.bridge = None
    missing = [t for t in todo if not session.result_file(key, t["id"]).exists()]
    if missing:
        raise RuntimeError(f"The test box ended early, with {len(missing)} exercises left. See {session.dir}/log.txt")
    progress.run(key, state="done")


def follow(session, run, tasks, bridge, progress, process, f):
    """Turn what the driver writes into finished results, as it writes it."""
    current, rest = None, ""
    while True:
        ended = process.poll() is not None
        lines = (rest + f.read()).split("\n")
        rest = lines.pop()
        for line in lines:
            e = json.loads(line)
            if e["kind"] == "start":
                current = {"start": e, "tries": []}
                bridge.calls[:] = [c for c in bridge.calls if c["start"] >= e["at"]]
                progress.set(task=e["id"], task_since=e["at"], task_try=1)
            elif e["kind"] == "try":
                current["tries"].append(e)
                progress.set(task_try=len(current["tries"]) + 1)
            else:
                result = analyze.result(tasks[e["id"]], current, e, list(bridge.calls))
                store.write(session.result_file(run["key"], e["id"]), result)
                progress.run(run["key"], **tally(session.results(run["key"])))
        if bridge.lost:
            raise RuntimeError("Basalt was closed for too long. Open it, then go on with this test.")
        if ended:
            return
        time.sleep(0.3)
