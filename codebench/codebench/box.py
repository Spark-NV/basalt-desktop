"""The sealed Docker box a model's code runs in: no network, no rights, nothing of this computer but what is mounted."""
import os
import subprocess

LABEL = "basalt-codebench"


def docker(*args, **kw):
    return subprocess.run(["docker", *args], capture_output=True, text=True, **kw)


def trouble():
    """Why Docker cannot be used, or None."""
    try:
        r = docker("version", "--format", "{{.Server.Version}}", timeout=20)
    except FileNotFoundError:
        return "Docker is not installed. The models' code only runs inside a Docker box."
    except subprocess.TimeoutExpired:
        return "Docker does not answer."
    if r.returncode:
        if "permission denied" in r.stderr.lower():
            return "This user may not use Docker. Add it to the docker group, then log in again."
        return "Docker is not running. Start it, then try again."
    return None


def has_image(tag):
    return docker("image", "inspect", tag).returncode == 0


def image_id(tag):
    return docker("image", "inspect", "--format", "{{.Id}}", tag).stdout.strip()


def start(name, image, mounts, command, **kw):
    """`mounts` is (folder or file here, path in the box, may it be written)."""
    cmd = ["docker", "run", "--rm", "--init", "--name", name, "--label", LABEL, "--network=none",
           "--user", f"{os.getuid()}:{os.getgid()}", "--cap-drop=ALL", "--security-opt=no-new-privileges",
           "--memory=8g", "--memory-swap=8g", "--pids-limit=2048"]
    for src, dst, writable in mounts:
        cmd += ["--mount", f"type=bind,src={src},dst={dst}" + ("" if writable else ",readonly")]
    return subprocess.Popen(cmd + [image, *command], stdin=subprocess.DEVNULL, start_new_session=True, **kw)


def kill(name):
    docker("rm", "-f", name)


def leftovers():
    return docker("ps", "-aq", "--filter", "label=" + LABEL).stdout.split()
