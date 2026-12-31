"""The one place that knows Basalt: where its engine listens, its key, its models. A change there changes only this."""
import csv
import json
import os
import subprocess
import urllib.error
import urllib.request
from pathlib import Path


class Away(Exception):
    """Basalt's engine does not answer."""


def folder():
    given = os.environ.get("BASALT_MANAGER_DIR")
    return Path(given or Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "basalt-manager")


def key():
    try:
        return (folder() / "engine.key").read_text().strip()
    except OSError:
        return ""


def config():
    try:
        return json.loads((folder() / "basalt_config.json").read_text())
    except (OSError, ValueError):
        return {}


def port():
    return int(config().get("server", {}).get("port", 8080))


def headers():
    return {"Content-Type": "application/json", "Authorization": "Bearer " + key()}


def ask(path, body=None, timeout=10):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(f"http://127.0.0.1:{port()}{path}", data, headers())
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return json.load(r)
    except urllib.error.HTTPError as e:
        raise RuntimeError(f"Basalt answered {e.code}: {e.read(400).decode(errors='replace')}") from e
    except (OSError, ValueError) as e:
        raise Away(f"Basalt is not answering ({e}). Open Basalt and start its engine.") from e


def models():
    """Every model Basalt can run, with what a report should say about it."""
    known = {m.get("alias"): m for m in config().get("models", [])}
    out = []
    for m in ask("/v1/models")["data"]:
        own = known.get(m["id"], {})
        file = Path(own.get("model", ""))
        reasoning = m.get("reasoning") or {}
        out.append({
            "id": m["id"], "loaded": m.get("status", {}).get("value") == "loaded", "file": file.name,
            "bytes": file.stat().st_size if own and file.is_file() else 0,
            "context": m.get("context_length"), "kv": (m.get("basalt") or {}).get("kv"),
            "efforts": reasoning.get("supported_efforts") or [], "effort": reasoning.get("default_effort"),
            "templates": (m.get("chat_templates") or {}).get("names") or [],
        })
    return out


def load(model, timeout=1800):
    return ask("/v1/load", {"model": model}, timeout)


def hardware():
    """The computer, for the report. Whatever cannot be read is left out."""
    out = {}
    try:
        line = subprocess.run(["nvidia-smi", "--query-gpu=name,memory.total,driver_version",
                               "--format=csv,noheader,nounits"], capture_output=True, text=True, timeout=10).stdout
        gpus = [[x.strip() for x in row] for row in csv.reader(line.splitlines()) if len(row) == 3]
        if gpus:
            out["gpu"] = " + ".join(g[0] for g in gpus)
            out["vram_gb"] = round(sum(float(g[1]) for g in gpus) / 1024)
            out["driver"] = gpus[0][2]
    except (OSError, ValueError, subprocess.SubprocessError):
        pass
    try:
        cpu = [x for x in Path("/proc/cpuinfo").read_text().splitlines() if x.startswith("model name")]
        out["cpu"] = cpu[0].split(":", 1)[1].strip()
        ram = [x for x in Path("/proc/meminfo").read_text().splitlines() if x.startswith("MemTotal")]
        out["ram_gb"] = round(int(ram[0].split()[1]) / 1048576)
    except (OSError, IndexError, ValueError):
        pass
    try:
        out["engine"] = ask("/api/extra/version").get("version", "")
    except (Away, RuntimeError):
        pass
    return out
