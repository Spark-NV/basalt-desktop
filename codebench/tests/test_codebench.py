"""python3 -m unittest discover -s codebench/tests, from the repo root. Needs neither Docker nor Basalt."""
import base64
import gzip
import http.client
import http.server
import json
import os
import re
import socket
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parent.parent))
from codebench import analyze, basalt, bridge, cli, engine, parsers, pick, report, store  # noqa: E402

GO_WRONG = "--- FAIL: TestSum (0.00s)\n    sum_test.go:12: Sum(1) = 2, want 3\nFAIL\n"
GO_ALL = "=== RUN   TestSum\n--- FAIL: TestSum (0.00s)\n=== RUN   TestOne\n--- PASS: TestOne (0.00s)\nFAIL\n"


def call(at, **more):
    return {"start": at, "end": at + 4, "answer_at": at + 1, "status": 200, "finish": "stop", "tokens": 100,
            "thinking_tokens": 60, "write_ms": 2000, "prompt": [{"role": "user", "content": "Do it </script>"}],
            "reply": "x", "thinking": "hm", **more}


def solved(first_code, second_code, output=GO_WRONG):
    """An exercise failed at first and repaired on the retry."""
    started = {"start": {"at": 0, "before": {"a.go": "package a\n"}}, "tries": [
        {"began": 10, "passed": False, "timeout": False, "files": {"a.go": first_code}, "output": output,
         "all_tests": GO_ALL, "test_seconds": 1},
        {"began": 20, "passed": True, "timeout": False, "files": {"a.go": second_code}, "output": "ok\n",
         "all_tests": "--- PASS: TestSum (0.00s)\n--- PASS: TestOne (0.00s)\n", "test_seconds": 1}]}
    return analyze.result({"id": "go/a", "language": "go"}, started, {"kind": "done", "at": 25}, [call(1), call(12)])


class Home(unittest.TestCase):
    """A data folder of its own."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)
        env = mock.patch.dict(os.environ, {"CODEBENCH_HOME": folder.name, "BASALT_MANAGER_DIR": folder.name})
        env.start()
        self.addCleanup(env.stop)

    def session(self, name="t1"):
        s = store.Session(name)
        s.dir.mkdir(parents=True)
        suite = {"id": "poly", "name": "Poly", "about": "", "difficulty_word": "Hard", "difficulty": 3, "fame": "",
                 "tries": 2, "count": 1, "languages": ["go"]}
        s.save({"id": name, "name": "", "created": "2026-01-02T03:04:05", "count": 1, "seed": 1, "languages": ["go"],
                "tries": 2, "hardware": {}, "suite": suite,
                "runs": [{"key": "m", "model": "M", "effort": None, "about": {"id": "M", "context": 1000}}]})
        store.write(s.dir / "tasks.json", [{"id": "go/a", "language": "go", "title": "A", "blurb": "",
                                            "instructions": "Do", "tests": {}, "official": {}}])
        store.write(s.result_file("m", "go/a"), solved("one\ntwo\n", "one\nthree\n"))
        return s


class Picking(unittest.TestCase):
    tasks = [{"id": f"{l}/{i}", "language": l} for l in ("go", "java", "rust") for i in range(20)]

    def test_a_bigger_test_holds_the_smaller_one_and_languages_are_even(self):
        few, many = pick.pick(self.tasks, 6), pick.pick(self.tasks, 31)
        self.assertEqual(few, many[:6])
        self.assertEqual({l: sum(t["language"] == l for t in few) for l in ("go", "java", "rust")},
                         {"go": 2, "java": 2, "rust": 2})
        self.assertNotEqual(few, pick.pick(self.tasks, 6, seed=2))
        self.assertEqual(len(pick.pick(self.tasks, 0)), 60)
        self.assertEqual({t["language"] for t in pick.pick(self.tasks, 5, ["go"])}, {"go"})


class Reading(unittest.TestCase):
    def test_go_counts_every_test(self):
        r = parsers.read("go", GO_WRONG, GO_ALL)
        self.assertEqual((r["passed"], r["total"]), (1, 2))

    def test_a_compiler_error_is_not_a_wrong_answer(self):
        out = "a_test.cpp:9:42: error: ‘Plants’ is not a member of ‘garden’\n"
        v = analyze.verdict({"calls": [call(0)], "tests": parsers.read("cpp", out), "timeout": False,
                             "files": {"a": "1"}}, "cpp", {"a": "0"})
        self.assertEqual(v["reason"], "names")

    def test_texts_that_differ_in_punctuation_only_are_a_slip_of_form(self):
        self.assertEqual(analyze.likeness("Hello, World", "Hello, World!"), "format")
        self.assertIsNone(analyze.likeness("12", "13"))

    def test_a_list_of_wrong_values_is_a_wrong_answer_not_wrong_wording(self):
        self.assertIsNone(analyze.likeness("{ grass, grass, grass, clover }", "{ radishes, clover, grass, grass }"))
        self.assertIsNone(analyze.likeness("<sgf.Tree object at 0x7f10>", "<sgf.Tree object at 0x7f22>"))
        self.assertEqual(analyze.likeness("Cannot write to full buffer.", "Tried to write to full buffer."), "wording")

    def test_cents_given_as_dollars_are_one_mistake_even_with_a_few_others(self):
        pairs = [("800", "8.0"), ("1600", "16.0"), ("2160", "21.6"), ("1520", "14.4")]
        self.assertTrue(analyze.one_scale([{"want": w, "got": g} for w, g in pairs]))
        self.assertFalse(analyze.one_scale([{"want": w, "got": g} for w, g in pairs[2:]]))


class Judging(unittest.TestCase):
    def test_a_repair_of_one_line_shows_a_tiny_slip(self):
        r = solved("one\ntwo\n", "one\nthree\n")
        self.assertTrue(r["passed"])
        self.assertEqual((r["tries"][0]["fix_lines"], r["tries"][0]["verdict"]["closeness"]), (1, "slip"))
        self.assertEqual((r["seconds"], r["tokens"], r["speed"]), (8, 200, 50))

    def test_a_lost_basalt_is_not_the_models_failure(self):
        started = {"start": {"at": 0, "before": {}}, "tries": [
            {"began": 9, "passed": False, "timeout": False, "files": {}, "output": "", "test_seconds": 1}]}
        r = analyze.result({"id": "go/a", "language": "go"}, started, {"kind": "done", "at": 9},
                           [call(1, status=503, error="Basalt is not answering.")])
        self.assertEqual(r["broke"], "Basalt is not answering.")

    def test_no_change_and_no_room_left(self):
        seen = parsers.read("go", "")
        base = {"tests": seen, "timeout": False, "files": {"a": "1"}}
        self.assertEqual(analyze.verdict({**base, "calls": [call(0)]}, "go", {"a": "1"})["reason"], "empty")
        self.assertEqual(analyze.verdict({**base, "calls": [call(0, finish="length")]}, "go", {})["reason"], "cut")


class Sealed(Home):
    """The bridge out of the box."""

    def ask(self, path, body):
        c = http.client.HTTPConnection("box")
        c.sock = socket.socket(socket.AF_UNIX)
        c.sock.connect(self.bridge.sock)
        c.request("POST", path, json.dumps(body))
        r = c.getresponse()
        return r.status, json.load(r)

    def basalt(self, asked, port=0):
        """A Basalt that notes who asks and says Hi."""
        class Basalt(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                asked.append((self.headers["Authorization"], json.loads(self.rfile.read(int(
                    self.headers["Content-Length"])))["model"]))
                self.send_response(200)
                self.end_headers()
                for piece in ({"choices": [{"index": 0, "delta": {"content": "Hi"}, "finish_reason": None}]},
                              {"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]},
                              {"choices": [], "usage": {"completion_tokens": 2, "prompt_tokens": 3}}):
                    self.wfile.write(b"data: " + json.dumps(piece).encode() + b"\n\n")
                self.wfile.write(b"data: [DONE]\n\n")

            def log_message(self, *_):
                pass

        server = http.server.HTTPServer(("127.0.0.1", port), Basalt)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return server.server_port

    def open_bridge(self, port):
        (self.home / "engine.key").write_text("secret")
        (self.home / "basalt_config.json").write_text(json.dumps({"server": {"port": port}}))
        self.bridge = bridge.Bridge(self.home / "s", "M")
        self.addCleanup(self.bridge.close)

    def test_only_the_tested_model_and_only_chat(self):
        asked = []
        self.open_bridge(self.basalt(asked))
        self.assertEqual(self.ask("/v1/load", {"model": "M"})[0], 404)
        self.assertEqual(self.ask("/v1/chat/completions", {"model": "Other"})[0], 403)
        self.assertEqual(asked, [])
        code, reply = self.ask("/v1/chat/completions", {"model": "M", "messages": []})
        self.assertEqual((code, reply["choices"][0]["message"]["content"]), (200, "Hi"))
        self.assertEqual(asked, [("Bearer secret", "M")])
        self.assertEqual((self.bridge.calls[0]["reply"], self.bridge.calls[0]["tokens"]), ("Hi", 2))
        self.assertIsNone(self.bridge.live)

    def test_a_restart_of_basalt_is_waited_out(self):
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        self.open_bridge(port)
        seen = []

        def restart(_):
            seen.append(self.bridge.away)
            self.basalt([], port)
            return False

        with mock.patch.object(self.bridge.stopping, "wait", restart):
            self.assertEqual(self.ask("/v1/chat/completions", {"model": "M", "messages": []})[0], 200)
        self.assertIn("Waiting for it", seen[0])
        self.assertEqual((len(seen), self.bridge.away, self.bridge.lost, len(self.bridge.calls)), (1, None, False, 1))


class Reports(Home):
    def test_one_file_that_needs_no_network_and_holds_every_text(self):
        page = report.write(self.session(), self.session("t2"), to=self.home / "all.html").read_text()
        self.assertNotRegex(page, r"<!--(STYLE|DATA|TEXTS|SCRIPT)-->")
        self.assertNotRegex(page, r"(src|href)=\"?https?:|url\(https?:|@import")
        data = json.loads(re.search(r'id="data">(.*?)</script>', page, re.S)[1])
        self.assertEqual((len(data["runs"]), len(data["tasks"]), len(data["results"])), (2, 1, 2))
        packed = re.search(r'id="r0-0">(.*?)</script>', page)[1]
        told = json.loads(gzip.decompress(base64.b64decode(packed)))
        self.assertIn("</script>", told["tries"][0]["calls"][0]["prompt"])
        self.assertEqual(page.count("</script>"), page.count("<script"), "no text can end a script element")

    def test_messages_of_the_suites_own_tools_are_named(self):
        marks = [["# Fix", "Syntax check"]]
        self.assertEqual(report.why_asked({"prompt": [{"role": "user", "content": "\n# Fix it"}]}, marks), "Syntax check")
        self.assertIsNone(report.why_asked(call(0), marks))

    def test_energy_counts_only_the_time_asked_for(self):
        steady = [(t, 360.0, 0, 0, 0) for t in range(0, 101, 2)]
        self.assertAlmostEqual(report.energy(steady, 10, 20), 1.0)
        self.assertEqual(report.energy([(0, 360.0, 0, 0, 0), (100, 360.0, 0, 0, 0)], 0, 100), 0, "a gap is not a reading")


class Commands(Home):
    def run_json(self, *args):
        with mock.patch("builtins.print") as said:
            cli.main(["--json", *args])
        return json.loads(said.call_args_list[-1].args[0])

    def test_a_test_whose_process_ended_is_stopped_and_can_be_deleted(self):
        s = self.session()
        store.write(s.dir / "status.json", {"state": "running", "pid": 2 ** 22 + 1})
        self.assertIsNone(engine.running())
        self.assertEqual(self.run_json("status", "t1")["state"], "stopped")
        self.assertEqual(self.run_json("delete", "t1"), {"deleted": "t1"})
        self.assertFalse(s.dir.exists())
        self.assertIn("no test called", self.run_json("delete", "t1")["error"])

    def test_a_model_can_be_named_with_its_thinking_level(self):
        self.assertEqual(cli.entries(["A=low", "B"]), [{"model": "A", "effort": "low"}, {"model": "B"}])

    def test_a_closed_basalt_is_said_plainly(self):
        (self.home / "basalt_config.json").write_text('{"server": {"port": 9}}')
        with self.assertRaises(basalt.Away):
            basalt.models()


if __name__ == "__main__":
    unittest.main()
