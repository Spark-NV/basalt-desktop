"""An MCP server for the tests. Its first argument says how it behaves; it notes what it was asked in the file `asked`."""
import hashlib
import json
import os
import sys
import time

HOW = sys.argv[1]
MODERN = "2026-07-28"
TOOLS = ["echo", "where", "ask", "ask_link", "hang", "die", "grow"]


def send(message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)


def read():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    message = json.loads(line)
    with open("asked", "a") as f:
        f.write(message.get("method", "reply") + "\n")
    return message


def tools(page):
    names = TOOLS + (["grown"] if os.path.exists("grown") else [])
    listed = [{"name": n, "description": "Does " + n, "inputSchema": {"type": "object"}} for n in names]
    # in two pages
    return {"tools": listed[:2], "nextCursor": "2"} if page is None else {"tools": [{"name": "broken"}] + listed[2:]}


def text(words):
    return {"content": [{"type": "text", "text": words}]}


SKILLS = "io.modelcontextprotocol/skills"
FRESH = {"resultType": "complete", "ttlMs": 0, "cacheScope": "private"}
FILES = {
    "deploy/SKILL.md": "---\nname: deploy\ndescription: Puts it online\n---\n# Deploy\n\nRun scripts/run.sh.\n",
    "deploy/scripts/run.sh": "echo one\necho two\n",
    "hidden/SKILL.md": "---\nname: hidden\ndescription: Not listed\n---\nPsst.\n",
}


def skill(name):
    def entry(path, words):
        data = words.encode()
        return {"uri": "skill://" + path, "digest": "sha256:" + hashlib.sha256(data).hexdigest(), "size": len(data)}

    header = dict(line.split(": ") for line in FILES[name + "/SKILL.md"].split("\n")[1:3])
    files = [entry(p, w) for p, w in FILES.items() if p.startswith(name + "/")]
    return {"uri": "skill://" + name + "/SKILL.md", "frontmatter": header, "resources": files}


def skilled(method, params):
    """The answers of a server with skills and prompts."""
    if method == "skills/list":
        return {"skills": [] if os.path.exists("grown") else [skill("deploy")], **FRESH}
    if method == "skills/get" and params["uri"] == "skill://hidden/SKILL.md":
        return {"skill": skill("hidden"), **FRESH}
    if method == "resources/read" and params["uri"].startswith("skill://"):
        words = FILES[params["uri"][len("skill://") :]]
        return {"contents": [{"uri": params["uri"], "text": words.upper() if os.path.exists("changed") else words}]}
    if method == "prompts/list":
        args = [{"name": "path", "required": True}, {"name": "focus"}]
        return {"prompts": [{"name": "review", "description": "Looks it over", "arguments": args}]}
    if method == "prompts/get":
        words = {"type": "text", "text": "Review " + json.dumps(params["arguments"], sort_keys=True)}
        return {"messages": [{"role": "user", "content": words}]}
    return None


QUESTION = {
    "message": "Which city?",
    "requestedSchema": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]},
}
LINK = {"mode": "url", "message": "Sign in", "url": "https://example.test/in", "elicitationId": "e1"}


def call(request):
    params = request["params"]
    name = params["name"]
    if name == "echo":
        return text(json.dumps(params["arguments"]))
    if name == "where":
        if HOW.startswith("modern"):
            return text(os.getcwd())
        send({"id": "r1", "method": "roots/list"})
        return text(os.getcwd() + " " + read()["result"]["roots"][0]["uri"])
    if name in ("ask", "ask_link"):
        question = QUESTION if name == "ask" else LINK
        if HOW.startswith("modern"):
            if "inputResponses" not in params:
                wanted = {"q": {"method": "elicitation/create", "params": question}}
                return {"resultType": "input_required", "inputRequests": wanted, "requestState": "s1"}
            assert params["requestState"] == "s1"
            return text(json.dumps(params["inputResponses"]["q"]))
        send({"id": 1, "method": "elicitation/create", "params": question})
        return text(json.dumps(read()["result"]))
    if name == "hang":
        while True:
            if read().get("method") == "notifications/cancelled":
                return None
    if name == "die":
        print("out of memory", file=sys.stderr)
        sys.exit(9)
    if name == "grow":
        open("grown", "w").close()
        send({"method": "notifications/tools/list_changed"})
        if HOW == "skilled":
            send({"method": "notifications/resources/list_changed"})
        return text("ok")
    return {"isError": True, "content": [{"type": "text", "text": "no tool " + name}]}


def main():
    if HOW == "never":
        time.sleep(60)
    if HOW == "refuses":
        print("API_KEY is not set", file=sys.stderr)
        sys.exit(1)
    first = True
    while True:
        request = read()
        method, params = request.get("method"), request.get("params", {})
        if "id" not in request:
            continue
        answer = None
        if method == "server/discover":
            if HOW == "exits":
                sys.exit(2)
            if HOW == "silent":
                continue
            if HOW.startswith("modern"):
                answer = {"supportedVersions": [MODERN], "capabilities": {"tools": {"listChanged": True}}}
        elif method == "initialize":
            if HOW == "strict" and not first:
                send({"id": request["id"], "error": {"code": -32600, "message": "duplicate initialize"}})
                continue
            version = "1999-01-01" if HOW == "ancient" else params["protocolVersion"]
            offers = {"tools": {}, "resources": {}}
            if HOW == "skilled":
                offers.update({"prompts": {}, "extensions": {SKILLS: {}}})
            info = {"name": "test", "version": "1"}
            answer = {"protocolVersion": version, "capabilities": offers, "serverInfo": info, "instructions": " Be kind. "}
        elif HOW.startswith("modern") and params["_meta"]["io.modelcontextprotocol/protocolVersion"] != MODERN:
            sys.exit(5)
        elif method == "subscriptions/listen":
            first = False
            continue
        elif HOW == "skilled" and skilled(method, params):
            answer = skilled(method, params)
        elif method == "tools/list":
            answer = tools(params.get("cursor"))
        elif method == "resources/list":
            answer = {"resources": [{"uri": "docs://a", "name": "A"}]}
        elif method == "resources/read":
            answer = {"contents": [{"uri": params["uri"], "text": "words"}]}
        elif method == "tools/call":
            answer = call(request)
            if answer is None:
                continue
        first = False
        if answer is None:
            send({"id": request["id"], "error": {"code": -32601, "message": "Method not found"}})
        else:
            send({"id": request["id"], "result": answer})


main()
