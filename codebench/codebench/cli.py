"""The commands. Basalt's Code Bench page calls them with --json; they are as usable from a terminal."""
import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

from . import basalt, box, engine, report, store, suites


def known(name):
    session = store.Session(name)
    if not (session.dir / "session.json").exists():
        raise ValueError(f"There is no test called {name}.")
    return session


def brief(session):
    """A session as a list shows it."""
    info, status = session.info, session.status
    asked = {r["key"]: r for r in info["runs"]}
    for run in status.get("runs", []):
        r = asked[run["key"]]
        run.update(effort=store.level(r), template=r.get("template"), suite=r["suite"], total=r["count"])
    state = status.get("state", "new")
    going = engine.alive(status)
    if not going and state not in ("done", "failed", "new"):
        state = "stopped"
    return {**{k: info.get(k) for k in ("id", "name", "created", "count", "seed")},
            "suites": [s["name"] for s in info["suites"]], "state": state, "going": going, "status": status,
            "report": str(session.dir / "report.html") if (session.dir / "report.html").exists() else None}


def overview():
    """Everything a page needs to draw itself."""
    out = {"docker": box.trouble(), "suites": [], "models": [], "away": None, "languages": report.LANGUAGES,
           "sessions": [brief(s) for s in store.sessions()]}
    for name in suites.names():
        s = suites.get(name)
        ready = s.ready() if s.fetched() and not out["docker"] else "It is not set up yet."
        out["suites"].append({**s.info, "ready": ready is None, "why": ready})
    try:
        out["models"] = basalt.models()
    except (basalt.Away, RuntimeError) as e:
        out["away"] = str(e)
    return out


def launch(session):
    """Run a session in a process of its own, which outlives whoever asked for it."""
    going = engine.running()
    if going:
        raise RuntimeError("A test is already running. Stop it first, or wait for it.")
    env = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1", "PYTHONPATH": str(Path(__file__).parent.parent)}
    cmd = [sys.executable, "-m", "codebench", "run", session.id]
    if shutil.which("systemd-inhibit"):
        cmd = ["systemd-inhibit", "--what=sleep:idle", "--who=Basalt Code Bench", "--why=Testing models", *cmd]
    with open(session.dir / "engine.log", "a") as log:
        subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=log, stderr=log, env=env, cwd="/",
                         start_new_session=True)
    for _ in range(100):
        if engine.alive(session.status):
            return
        time.sleep(0.1)
    raise RuntimeError(f"The test did not start. See {session.dir}/engine.log")


def stop(session):
    status = session.status
    if not engine.alive(status):
        return
    os.kill(int(status["pid"]), signal.SIGTERM)
    for _ in range(300):
        if not engine.alive(status):
            return
        time.sleep(0.1)
    raise RuntimeError("The test did not stop.")


def options(given):
    """"Name" or "Name=one,two" as (name, [one, two] or None)."""
    name, _, values = given.partition("=")
    return name, values.split(",") if values else None


def entries(models, templates=()):
    """Models, each with the levels and the chat templates given for it, and "all"."""
    named = dict(map(options, templates))
    if models == ["all"]:
        models = [m["id"] for m in basalt.models()]
    return [{"model": name, "effort": e, "template": None if t == "default" else t}
            for name, efforts in map(options, models) for t in named.get(name) or ["default"] for e in efforts or [None]]


def start(a):
    going = engine.running()
    if going:
        raise RuntimeError("A test is already running. Stop it first, or wait for it.")
    chosen = [options(s) for s in a.suite or ["aider_polyglot"]]
    for name, _ in chosen:
        suites.get(name).download(lambda m: print(m, file=sys.stderr, flush=True))
    session = engine.new_session(chosen, a.count, entries(a.model, a.template), a.seed, a.name)
    launch(session)
    return brief(session)


def setup(a):
    why = box.trouble()
    if why:
        raise RuntimeError(why)
    suites.get(a.suite).install(lambda m: print(m, file=sys.stderr, flush=True))
    return {"ready": True}


def clean(_):
    """Remove what a broken run may have left behind. Results and reports stay."""
    if engine.running():
        raise RuntimeError("A test is running. Stop it first.")
    for name in box.leftovers():
        box.kill(name)
    shutil.rmtree(store.home() / "work", ignore_errors=True)
    if box.leftovers() or (store.home() / "work").exists():
        raise RuntimeError("Something is still there.")
    return {"clean": True}


def delete(a):
    session = known(a.id)
    if engine.alive(session.status):
        raise RuntimeError("This test is running. Stop it first.")
    shutil.rmtree(session.dir)
    session.wipe_work()
    return {"deleted": a.id}


def make_report(a):
    if a.ids:
        chosen = [known(i) for i in a.ids]
        return {"report": str(report.write(*chosen))}
    chosen = [s for s in store.sessions() if any(s.results(r["key"]) for r in s.info["runs"])]
    if not chosen:
        raise ValueError("There are no results yet.")
    return {"report": str(report.write(*chosen, to=store.home() / "all-tests.html"))}


def act(what):
    def go(a):
        session = known(a.id)
        what(session)
        return brief(session)
    return go


def main(argv=None):
    p = argparse.ArgumentParser(prog="codebench", description=__doc__)
    p.add_argument("--json", action="store_true", help="answer in JSON")
    s = p.add_subparsers(dest="cmd", required=True)
    s.add_parser("overview", help="suites, models and tests").set_defaults(go=lambda _: overview())
    c = s.add_parser("start", help="test models, in the background")
    c.add_argument("--suite", action="append",
                   help="NAME, or NAME=LANGUAGE,LANGUAGE for only these; can be repeated (default: aider_polyglot)")
    c.add_argument("--count", type=int, default=12, help="how many exercises of each suite (0 = all)")
    c.add_argument("--model", action="append", required=True, help="NAME, NAME=EFFORT,EFFORT or all; can be repeated")
    c.add_argument("--template", action="append", default=[],
                   help="MODEL=NAME,NAME to test a model with these chat templates; default is its own")
    c.add_argument("--seed", type=int, default=1, help="another number picks other exercises")
    c.add_argument("--name", default="")
    c.set_defaults(go=start)
    for name, what, about in [
            ("run", engine.run_session, "run a test here, in the foreground"),
            ("resume", launch, "go on with a stopped test"), ("stop", stop, "stop a running test"),
            ("status", lambda session: None, "how far a test is")]:
        c = s.add_parser(name, help=about)
        c.add_argument("id")
        c.set_defaults(go=act(what))
    c = s.add_parser("delete", help="delete a test and its report")
    c.add_argument("id")
    c.set_defaults(go=delete)
    c = s.add_parser("report", help="write the report again; with no name, one of every test so far")
    c.add_argument("ids", nargs="*")
    c.set_defaults(go=make_report)
    for name, go, about in [("setup", setup, "download a suite and build its test box"),
                            ("selftest", selftest, "prove a suite's tools work, with its official answers")]:
        c = s.add_parser(name, help=about)
        c.add_argument("suite", nargs="?", default="aider_polyglot")
        c.set_defaults(go=go)
    s.add_parser("clean", help="remove what a broken run left").set_defaults(go=clean)
    a = p.parse_args(argv)
    try:
        value = a.go(a)
    except (RuntimeError, ValueError, basalt.Away, OSError) as e:
        if a.json:
            print(json.dumps({"error": str(e)}))
        else:
            print(e, file=sys.stderr)
        return 1
    print(json.dumps(value, indent=None if a.json else 1))
    return 0


def selftest(a):
    s = suites.get(a.suite)
    s.install(lambda m: print(m, file=sys.stderr, flush=True))
    return s.selftest()
