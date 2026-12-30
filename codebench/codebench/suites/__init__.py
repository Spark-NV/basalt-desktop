"""The sets of exercises to choose from. Each is a folder here with a suite.json and a suite.py; adding a folder adds a
suite, and nothing else has to know. README.md in the folder above says what they must hold."""
import importlib
import json
from pathlib import Path

from .. import store

HERE = Path(__file__).parent


def names():
    return sorted(p.parent.name for p in HERE.glob("*/suite.json"))


def get(name):
    if name not in names():
        raise ValueError(f"There is no suite called {name}. There is: {', '.join(names())}")
    info = json.loads((HERE / name / "suite.json").read_text())
    info["id"] = name
    module = importlib.import_module(f"{__name__}.{name}.suite")
    return module.Suite(info, HERE / name, store.home() / "suites" / name)
