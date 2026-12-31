"""The only way out of the test box: a socket that reaches one Basalt model and nothing else.

Basalt's key is added here, so the box never holds it. Every question and answer is noted with its timing. Replies are
streamed from Basalt, so progress shows while a model thinks, and handed to the box whole."""
import http.client
import json
import os
import socketserver
import threading
import time
from http.server import BaseHTTPRequestHandler

from . import basalt

WAIT_FOR_BASALT = 600


class Refused(Exception):
    """Basalt ended a reply with an error; asking again would get the same."""


class Server(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
    daemon_threads = True


class Bridge:
    def __init__(self, sock, model, template=None):
        """`template` names the chat template every question is asked with; None leaves the model's own."""
        self.model, self.template, self.sock = model, template, str(sock)
        self.calls = []
        self.live = None
        self.away = None
        self.lost = False
        self.stopping = threading.Event()
        bridge = self

        class Handler(BaseHTTPRequestHandler):
            def address_string(self):
                return "box"

            def log_message(self, *args):
                pass

            def answer(self, code, value):
                body = json.dumps(value).encode()
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_POST(self):
                raw = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                try:
                    body = json.loads(raw)
                    asked = body.get("model")
                except (ValueError, AttributeError):
                    return self.answer(400, problem("That is not a chat request."))
                if self.path != "/v1/chat/completions":
                    return self.answer(404, problem("Only chat is available here."))
                if asked != bridge.model:
                    return self.answer(403, problem(f"This test may only use {bridge.model}."))
                code, value = bridge.ask(body)
                try:
                    self.answer(code, value)
                except OSError:
                    pass

        if os.path.exists(self.sock):
            os.unlink(self.sock)
        self.server = Server(self.sock, Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.stopping.set()
        self.server.shutdown()
        self.server.server_close()

    def ask(self, body):
        """One question. Waits a while for Basalt when it is closed: it may only be restarting."""
        call = {"start": time.time(), "prompt": body.get("messages", [])}
        gave_up = time.time() + WAIT_FOR_BASALT
        while True:
            try:
                code, value = self._stream(body, call)
                self.away = None
                break
            except (OSError, http.client.HTTPException) as e:
                self.away = f"Basalt stopped answering ({e}). Waiting for it."
                if time.time() > gave_up or self.stopping.wait(5):
                    self.lost = True
                    code, value = 503, problem("Basalt is not answering.")
                    break
                call = {"start": time.time(), "prompt": call["prompt"]}
        self.live = None
        call["end"] = time.time()
        call["status"] = code
        if code != 200:
            call["error"] = value["error"]["message"]
        self.calls.append(call)
        return code, value

    def _stream(self, body, call):
        if self.template:
            body = {**body, "chat_template_kwargs": {**body.get("chat_template_kwargs", {}), "template": self.template}}
        c = http.client.HTTPConnection("127.0.0.1", basalt.port(), timeout=7200)
        try:
            c.request("POST", "/v1/chat/completions", json.dumps(
                {**body, "stream": True, "stream_options": {"include_usage": True}}), basalt.headers())
            r = c.getresponse()
            if r.status != 200:
                raw = r.read().decode(errors="replace")
                try:
                    said = json.loads(raw)["error"]
                    said = said.get("message", raw) if isinstance(said, dict) else str(said)
                except (ValueError, KeyError, TypeError):
                    said = raw[:400]
                return r.status, problem(said)
            try:
                return 200, self._collect(r, call)
            except Refused as e:
                return 500, problem(str(e))
        finally:
            c.close()

    def _collect(self, r, call):
        text, thought, finish, usage, timings, first = [], [], None, {}, {}, {}
        ended = False
        live = self.live = {"since": call["start"], "pieces": 0, "writing": False}
        for line in r:
            if not line.startswith(b"data:"):
                continue
            data = line[5:].strip()
            if data == b"[DONE]":
                ended = True
                break
            piece = json.loads(data)
            if "error" in piece:
                raise Refused(str(piece["error"])[:300])
            first = first or piece
            usage = piece.get("usage") or usage
            timings = piece.get("timings") or timings
            for choice in piece.get("choices", []):
                delta = choice.get("delta") or {}
                live["pieces"] += 1
                if delta.get("content"):
                    call.setdefault("answer_at", time.time())
                    live["writing"] = True
                    text.append(delta["content"])
                thought.append(delta.get("reasoning_content") or delta.get("reasoning") or "")
                finish = choice.get("finish_reason") or finish
        if not ended:
            raise http.client.HTTPException("the reply broke off")
        details = usage.get("completion_tokens_details") or {}
        call.update(
            reply="".join(text), thinking="".join(thought), finish=finish,
            prompt_tokens=usage.get("prompt_tokens", 0), tokens=usage.get("completion_tokens", 0),
            thinking_tokens=details.get("reasoning_tokens", 0),
            cached_tokens=(usage.get("prompt_tokens_details") or {}).get("cached_tokens", 0),
            read_ms=timings.get("prompt_ms"), write_ms=timings.get("predicted_ms"),
            speed=timings.get("predicted_per_second"),
            drafted=timings.get("draft_n"), accepted=timings.get("draft_n_accepted"))
        return {
            "id": first.get("id", "x"), "object": "chat.completion", "created": first.get("created", 0),
            "model": self.model, "usage": usage,
            "choices": [{"index": 0, "finish_reason": finish or "stop",
                         "message": {"role": "assistant", "content": call["reply"]}}]}


def problem(why):
    return {"error": {"message": why}}
