"""What every suite does the same way, and what each must fill in."""
import hashlib
import io
import os
import shutil
import subprocess
import tarfile
import urllib.request
from pathlib import Path

from .. import box

INSIDE = Path(__file__).parent.parent / "inside"


class Suite:
    command = None  # what starts the suite's driver in the box

    def __init__(self, info, here, home):
        self.info, self.here, self.home = info, here, home

    # ---- each suite fills these in

    def fetch(self, say):
        """Download the exercises into self.home, pinned to one version."""
        raise NotImplementedError

    def build_files(self):
        """What the image is built from: name -> bytes. Never an exercise, never an answer."""
        raise NotImplementedError

    def tasks(self):
        """Every exercise: id, title, language, blurb, instructions, tests and official, the last three {name: text}."""
        raise NotImplementedError

    def stage(self, ids, dest, answers=False):
        """Write clean copies of these exercises to `dest`, without their answers unless a self-test asks."""
        raise NotImplementedError

    def fetched(self):
        raise NotImplementedError

    # ---- shared

    @property
    def tag(self):
        h = hashlib.sha256()
        for name, data in sorted(self.build_files().items()):
            h.update(name.encode() + b"\0" + data)
        return f"basalt-codebench-{self.info['id'].replace('_', '-')}:{h.hexdigest()[:12]}"

    def ready(self):
        """Why the suite cannot run yet, or None."""
        if not self.fetched():
            return "It is not downloaded yet."
        if not box.has_image(self.tag):
            return "Its test box is not built yet."
        return None

    def download(self, say):
        self.home.mkdir(parents=True, exist_ok=True)
        if not self.fetched():
            say("Downloading the exercises")
            self.fetch(say)

    def install(self, say):
        self.download(say)
        if box.has_image(self.tag):
            return
        say("Building the test box (a few minutes, once)")
        folder = self.home / "image"
        shutil.rmtree(folder, ignore_errors=True)
        for name, data in self.build_files().items():
            f = folder / name
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_bytes(data)
        with open(self.home / "build.log", "w") as log:
            done = subprocess.run(["docker", "build", "--build-arg", f"OWNER={os.getuid()}:{os.getgid()}",
                                   "-t", self.tag, str(folder)], stdout=log, stderr=log)
        shutil.rmtree(folder, ignore_errors=True)
        if done.returncode:
            tail = (self.home / "build.log").read_text(errors="replace")[-600:]
            raise RuntimeError(f"The test box could not be built. {tail}")


def git_pinned(url, commit, dest):
    """One commit of a repository, and nothing of its history."""
    def git(*args):
        r = subprocess.run(["git", "-C", str(dest), *args], capture_output=True, text=True)
        if r.returncode:
            raise RuntimeError(f"Could not download {url}: {r.stderr.strip()[-300:]}")

    dest.mkdir(parents=True, exist_ok=True)
    git("init", "-q")
    git("fetch", "-q", "--depth", "1", url, commit)
    git("update-ref", "refs/pinned", commit)


def git_files(repo, commit, *paths):
    """Files straight from a commit, not from the folder, so nothing left lying there can get in: (path, mode, bytes)."""
    tar = subprocess.run(["git", "-C", str(repo), "archive", commit, *paths], capture_output=True, check=True).stdout
    with tarfile.open(fileobj=io.BytesIO(tar)) as t:
        return [(m.name, m.mode, t.extractfile(m).read()) for m in t if m.isfile()]


def file_pinned(url, sha256, dest):
    """One file, kept only when it is exactly the one expected."""
    with urllib.request.urlopen(url, timeout=60) as r:
        data = r.read()
    if hashlib.sha256(data).hexdigest() != sha256:
        raise RuntimeError(f"{url} is not the version this suite was made for, so nothing was saved.")
    dest.write_bytes(data)
