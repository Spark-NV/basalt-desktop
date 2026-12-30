"""Aider's polyglot benchmark. Aider's own code asks the model and judges the answers; driver.py only watches it."""
import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path

from ... import box, store
from ..base import Suite as Base, git_files, git_pinned

EXERCISES = ("https://github.com/Aider-AI/polyglot-benchmark", "7e0611e77b54e2dea774cdc0aa00cf9f7ed6144f")
AIDER = ("https://github.com/Aider-AI/aider", "5dc9490bb35f9729ef2c95d00a19ccd30c26339c")
DUMMY_TEST = ("class DummyTest { @org.junit.jupiter.api.Test void ok() {"
              " org.assertj.core.api.Assertions.assertThat(1).isEqualTo(1); } }\n")


class Suite(Base):
    command = ["bash", "/suite/inside.sh"]
    _all = None

    def fetched(self):
        return all((self.home / d / ".git/refs/pinned").exists() for d in ("exercises", "aider"))

    def fetch(self, say):
        git_pinned(*EXERCISES, self.home / "exercises")
        say("Downloading Aider")
        git_pinned(*AIDER, self.home / "aider")

    def _files(self):
        """Every file of every exercise: "python/bowling" -> [(path inside it, mode, bytes)]."""
        if self._all is None:
            self._all = {}
            for path, mode, data in git_files(self.home / "exercises", EXERCISES[1], *self.info["languages"]):
                p = path.split("/", 4)
                if len(p) == 5 and p[1:3] == ["exercises", "practice"]:
                    self._all.setdefault(f"{p[0]}/{p[3]}", []).append((p[4], mode, data))
        return self._all

    def tasks(self):
        out = []
        for tid, files in sorted(self._files().items()):
            data = {name: body for name, _, body in files}
            config = json.loads(data[".meta/config.json"])
            text = lambda names: {n: data[n].decode(errors="replace") for n in names if n in data}
            docs = [".docs/introduction.md", ".docs/instructions.md", ".docs/instructions.append.md"]
            official = [n for n in config["files"].get("example", []) if n in data]
            if tid.startswith("java/"):
                official = [n for n in data if n.startswith(".meta/src/reference/")]
            out.append({
                "id": tid, "language": tid.split("/")[0],
                "title": tid.split("/")[1].replace("-", " ").capitalize(), "blurb": config.get("blurb", ""),
                "instructions": "\n\n".join(text(docs).values()),
                "tests": text(config["files"].get("test", [])),
                "official": {n.split("/")[-1]: body for n, body in text(official).items()},
            })
        return out

    def stage(self, ids, dest, answers=False):
        for tid in ids:
            lang, name = tid.split("/")
            for path, mode, data in self._files()[tid]:
                # The official answers are all in .meta; Aider needs nothing but its config from there.
                if path.startswith(".meta/") and path != ".meta/config.json" and not answers:
                    continue
                f = dest / lang / "exercises/practice" / name / path
                f.parent.mkdir(parents=True, exist_ok=True)
                f.write_bytes(data)
                f.chmod(0o755 if mode & 0o100 else 0o644)

    def build_files(self):
        """Aider's code, and only the dependency lists of the exercises, so the image can fetch what they need."""
        out = {"Dockerfile": (self.here / "Dockerfile").read_bytes()}
        for path, _, data in git_files(self.home / "aider", AIDER[1], "aider", "benchmark", "requirements",
                                       "requirements.txt", "pyproject.toml", "README.md", "MANIFEST.in"):
            if not path.startswith("aider/website/"):
                out["aider/" + path] = data
        seen = set()
        for tid, files in sorted(self._files().items()):
            lang, name = tid.split("/")
            if lang == "rust":
                for path, _, data in files:
                    if path in ("Cargo.toml", ".meta/Cargo-example.toml"):
                        d = f"deps/rust/{name}{'-example' if path[0] == '.' else ''}/"
                        out[d + "Cargo.toml"], out[d + "src/lib.rs"] = data, b""
            elif lang == "java":
                keep = sorted((p, d) for p, _, d in files
                              if p in ("build.gradle", "gradlew") or p.startswith("gradle/wrapper/"))
                same = hashlib.sha256(b"".join(d for _, d in keep)).hexdigest()
                if same not in seen:
                    seen.add(same)
                    out.update({f"deps/java/{name}/{p}": d for p, d in keep})
                    out[f"deps/java/{name}/src/test/java/DummyTest.java"] = DUMMY_TEST.encode()
        return out

    def model_settings(self, entry):
        """How Aider should talk to this model. Basalt fills in each model's own sampling when Aider sends none."""
        return [{"name": "openai/" + entry["model"], "edit_format": "whole", "use_temperature": False,
                 "use_repo_map": False, "extra_params": {"max_tokens": 65536, "timeout": 7200}}]

    def selftest(self):
        """With the official answers every exercise must pass. Untouched, nearly all must fail; the few that pass are
        "improve this working code" exercises."""
        with tempfile.TemporaryDirectory(prefix="codebench-") as d:
            d = Path(d)
            (d / "out").mkdir()
            self.stage(list(self._files()), d / "exercises", answers=True)
            box.start(f"{self.tag.split(':')[0]}-selftest-{os.getpid()}", self.tag, [
                (d / "exercises", "/exercises", False), (self.here, "/suite", False), (d / "out", "/out", True)],
                ["bash", "-c", "mkdir -p $HOME; exec python3 /suite/selftest.py"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).wait()
            r = store.read(d / "out/selftest.json")
        if not r:
            raise RuntimeError("The self-test did not finish.")
        return {**r, "good": not r["official_answers_that_fail"] and len(r["pass_untouched"]) <= 10}
