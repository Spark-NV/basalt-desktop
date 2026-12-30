"""Runs inside the box: asks the model for each exercise, tests the answer, and shows it the errors for another try."""
import json
import re
import time
import traceback
import urllib.error
import urllib.request
from pathlib import Path

import judge

SHOWN = 6000


def say(kind, **more):
    with open("/out/events.jsonl", "a") as f:
        f.write(json.dumps({"kind": kind, "at": time.time(), **more}) + "\n")


def ask(job, settings, messages):
    body = {"model": job["model"], "messages": messages, **settings}
    if job["effort"]:
        body["reasoning_effort"] = job["effort"]
    request = urllib.request.Request("http://127.0.0.1:18080/v1/chat/completions", json.dumps(body).encode(),
                                     {"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(request) as r:
            return json.load(r)["choices"][0]["message"]["content"] or ""
    except urllib.error.HTTPError as e:
        raise RuntimeError(json.load(e)["error"]["message"]) from None


def code_in(reply, must):
    """The code block that holds the answer: the last one with the name the tests call, else the last one."""
    blocks = re.findall(r"(?ms)^[ \t]*(`{3,}|~{3,})[^\n`]*\n(.*?)^[ \t]*\1[ \t]*$", reply + "\n")
    codes = [code for _, code in blocks if code.strip()]
    return next((c for c in reversed(codes) if re.search(rf"\b{re.escape(must)}\b", c)), codes[-1] if codes else None)


def again(seen, found):
    if not found:
        return "Your reply held no code block, so nothing could be tested. Reply with the whole file in one code block."
    said = seen["output"].strip()
    said = said if len(said) <= SHOWN else said[:SHOWN // 2] + "\n[…]\n" + said[-SHOWN // 2:]
    slow = "The tests took too long and were stopped. " if seen["timeout"] else ""
    return f"{slow}The tests do not pass yet. They said:\n\n```\n{said}\n```\n\n" \
           "Fix the code and reply with the whole file again, in one code block."


def one(task, job, settings):
    exercise = judge.load(task["id"])
    files = exercise["files"]
    say("start", id=task["id"], before=files)
    messages, malformed = [{"role": "user", "content": exercise["prompt"]}], 0
    for left in reversed(range(job["tries"])):
        reply = ask(job, settings, messages)
        code = code_in(reply, exercise["must"])
        malformed += code is None
        if code is not None:
            files = {name: code for name in files}
        began = time.time()
        seen = judge.judge(exercise, files)
        say("try", id=task["id"], began=began, files=files, **seen)
        if seen["passed"] or not left:
            break
        messages += [{"role": "assistant", "content": reply}, {"role": "user", "content": again(seen, code)}]
    say("done", id=task["id"], malformed=malformed)


def main():
    job = json.loads(Path("/job.json").read_text())
    settings = json.loads(Path("/settings.json").read_text())
    for task in job["tasks"]:
        try:
            one(task, job, settings)
        except Exception:
            say("broke", id=task["id"], why=traceback.format_exc()[-3000:])


if __name__ == "__main__":
    main()
