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
from codebench import analyze, basalt, bridge, cli, engine, parsers, pick, report, store, suites  # noqa: E402
from codebench.suites import plain  # noqa: E402
from codebench.suites.debugbench import suite as debugbench  # noqa: E402
from codebench.suites.humaneval_decompile import suite as decompile  # noqa: E402
from codebench.suites.kotlin_humaneval import suite as kotlin  # noqa: E402

sys.path.insert(0, str(suites.INSIDE))
import driver  # noqa: E402
import judge  # noqa: E402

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
    """A data folder of its own. Its session is one from before a test could have several suites."""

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


    def test_marks_are_read_the_same_in_every_language(self):
        out = "[pass] f(1)\n[fail] f(2)\n  want: [4]\n  got: [5]\n[fail] f(3)\n  crashed: Timeout after 10 s\n"
        for language in ("c", "java", "kotlin", "python"):
            r = parsers.read(language, out)
            self.assertEqual((r["passed"], r["total"], r["errors"]), (1, 3, []))
            self.assertEqual((r["fails"][0]["want"], r["fails"][0]["got"]), ("[4]", "[5]"))
            self.assertEqual([analyze.kind_of(f) for f in r["fails"]], ["logic", "slow"])

    def test_a_kotlin_compiler_error_is_found(self):
        r = parsers.read("kotlin", "Solution.kt:3:5: error: unresolved reference 'foo'.\n    foo()\n    ^^^\n")
        self.assertEqual(r["errors"], [{"where": "Solution.kt:3:5", "text": "unresolved reference 'foo'."}])


class SharedBox(unittest.TestCase):
    """The driver and judge that most suites share."""

    def exercise(self, **more):
        test = "from a import f\ngood = f() == 1\n" \
               "print('[pass] f' if good else '[fail] f')\nraise SystemExit(not good)"
        return plain.exercise("python/a", "A", "Do it", "f", "a.py", "", "def f(): return 1\n", {"t.py": test},
                              [([sys.executable, "-B", "t.py"], 5)], **more)

    def test_an_answer_is_judged_by_running_it(self):
        e = self.exercise()
        self.assertTrue(judge.judge(e, e["official"])["passed"])
        wrong = judge.judge(e, {"a.py": "def f(): return 2\n"})
        self.assertEqual((wrong["passed"], wrong["output"]), (False, "[fail] f\n"))
        self.assertFalse(judge.judge(e, e["files"])["passed"])

    def test_a_program_that_never_ends_is_stopped(self):
        e = {**self.exercise(), "steps": [{"run": [sys.executable, "-c", "while True: pass"], "seconds": 0.3}]}
        seen = judge.judge(e, e["files"])
        self.assertEqual((seen["passed"], seen["timeout"]), (False, True))

    def test_many_answers_leave_no_file_open(self):
        e = {**self.exercise(), "steps": [{"run": ["true"], "seconds": 5}]}
        before = len(os.listdir("/proc/self/fd"))
        for _ in range(5):
            judge.judge(e, e["files"])
        self.assertEqual(len(os.listdir("/proc/self/fd")), before)

    def test_the_block_with_the_answer_is_taken(self):
        reply = "Use it so:\n```python\ndef gcd(a, b):\n    pass\n```\nand run\n```sh\npython x.py\n```"
        self.assertEqual(driver.code_in(reply, "gcd"), "def gcd(a, b):\n    pass\n")
        self.assertIsNone(driver.code_in("I cannot do that.", "gcd"))

    def test_the_box_gets_no_answer_unless_a_self_test_asks(self):
        class One(plain.Plain):
            exercises = lambda _: [self.exercise(notes={"why.txt": "secret"})]
        suite = One({}, None, None)
        with tempfile.TemporaryDirectory() as d:
            for answers in (False, True):
                suite.stage(["python/a"], Path(d), answers)
                staged = (Path(d) / "python__a/exercise.json").read_text()
                self.assertEqual("return 1" in staged, answers)
                self.assertNotIn("secret", staged)
        self.assertEqual(suite.tasks()[0]["official"]["why.txt"], "secret")


class Suites(unittest.TestCase):
    def test_each_says_what_the_page_shows(self):
        for name in suites.names():
            info = suites.get(name).info
            for key in ("name", "about", "difficulty_word", "fame", "try_note", "source", "download"):
                self.assertTrue(info[key], (name, key))
            self.assertTrue(set(info["languages"]) <= set(report.LANGUAGES) & set(parsers.READERS), name)
        levels = [suites.get(name).info["difficulty"] for name in suites.names()]
        self.assertEqual(levels, sorted(levels))

    def test_leetcode_examples_become_calls(self):
        c = debugbench.case('Input: s = "a, b = 1", k = [[1],[2]]\nOutput: [true, null]\nExplanation: So.')
        self.assertEqual((c["given"], c["want"]), ([("s", "a, b = 1"), ("k", [[1], [2]])], [True, None]))
        self.assertIsNone(debugbench.case("Input: a tree\nOutput: 3"))
        code = "class Solution {\n  int go(int n) { return n; }\n" \
               "  public int sum(int[] nums, int k) { return go(k); }\n}"
        self.assertEqual(debugbench.method_of("java", code, ["nums", "k"]), "sum")

    def test_kotlin_checks_go_on_after_a_wrong_value(self):
        text = kotlin.tests(
            'fun main() {\n    var arg00: Int = 5\n    var x0: Int = twice(arg00)\n    var v0: Int = 10\n'
            '    if (x0 != v0) {\n        throw Exception("Exception -- test case 0 did not pass. x0 = " + x0)\n'
            '    }\n}')
        self.assertIn('check("twice(5)")', text)
        self.assertIn("wrong(v0, x0)", text)
        self.assertNotIn("throw", text)

    def test_a_decompile_prompt_does_not_show_the_source(self):
        e = decompile.make({"language": "c", "opt": "O2", "func_dep": "#include <stdio.h>\n", "asm": "func0:\nret\n",
                            "func": "int func0(int secret) {\n return secret; }", "test": "assert(func0(1) == 1);"}, 3)
        self.assertEqual(e["id"], "c/003-O2")
        self.assertNotIn("secret", e["prompt"])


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

    def test_the_template_of_a_run_is_named_in_every_question(self):
        sent = []

        class Connection:
            def __init__(self, *_, **__):
                pass

            def request(self, method, path, body, headers):
                sent.append(json.loads(body))
                raise OSError("enough")

            def close(self):
                pass

        with mock.patch.object(bridge.http.client, "HTTPConnection", Connection):
            for template in ("vibe", None):
                asked = bridge.Bridge(self.home / "s", "M", template)
                self.addCleanup(asked.close)
                for body in ({"model": "M"}, {"model": "M", "chat_template_kwargs": {"enable_thinking": False}}):
                    with self.assertRaises(OSError):
                        asked._stream(body, {})
        self.assertEqual([b.get("chat_template_kwargs") for b in sent], [
            {"template": "vibe"}, {"enable_thinking": False, "template": "vibe"}, None, {"enable_thinking": False}])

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
        self.assertEqual((len(data["runs"]), len(data["tasks"]), len(data["results"])), (1, 1, 1))
        packed = re.search(r'id="r0-0">(.*?)</script>', page)[1]
        told = json.loads(gzip.decompress(base64.b64decode(packed)))
        self.assertIn("</script>", told["tries"][0]["calls"][0]["prompt"])
        self.assertEqual(page.count("</script>"), page.count("<script"), "no text can end a script element")

    def test_the_newest_judged_result_of_a_model_counts(self):
        old, new = self.session(), self.session("t2")
        again = store.read(new.result_file("m", "go/a"))
        store.write(new.result_file("m", "go/a"), {**again, "seconds": 77})
        self.assertEqual([r["seconds"] for r in report.gather([new, old])[0]["results"]], [77])
        store.write(new.result_file("m", "go/a"), {**again, "seconds": 77, "broke": "Docker stopped"})
        self.assertEqual([r["seconds"] for r in report.gather([new, old])[0]["results"]], [8])

    def test_levels_stay_apart_and_an_older_test_counts_at_the_models_own(self):
        named, older = self.session(), self.session("t2")
        for s, effort in ((named, "low"), (older, None)):
            info = s.info
            info["runs"][0].update(effort=effort, about={"id": "M", "effort": "high", "efforts": ["high", "low"]})
            s.save(info)
        self.assertEqual([r["effort"] for r in report.gather([named, older])[0]["runs"]], ["low", "high"])

    def test_templates_stay_apart_and_an_older_test_counts_as_the_models_own(self):
        named, older = self.session(), self.session("t2")
        info = named.info
        info["runs"][0]["template"] = "vibe"
        named.save(info)
        self.assertEqual([r["template"] for r in report.gather([named, older])[0]["runs"]], ["vibe", None])

    def test_suites_of_one_test_stay_apart_even_where_exercises_share_a_name(self):
        s = self.session()
        info = s.info
        info["suites"].append({**info["suites"][0], "id": "tiny", "name": "Tiny"})
        info["runs"].append({**info["runs"][0], "key": "m2", "suite": "tiny"})
        s.save(info)
        task = store.read(s.dir / "tasks.json")[0]
        store.write(s.dir / "tasks.json", [{**task, "suite": "poly"}, {**task, "suite": "tiny"}])
        store.write(s.result_file("m2", "go/a"), {**store.read(s.result_file("m", "go/a")), "seconds": 77})
        data = report.gather([s])[0]
        self.assertEqual((len(data["runs"]), [t["suite"] for t in data["tasks"]]), (1, ["poly", "tiny"]))
        self.assertEqual([(r["task"], r["seconds"]) for r in data["results"]], [(0, 8), (1, 77)])

    def test_readings_of_two_tests_follow_each_other(self):
        self.assertEqual(report.after([[5, 1], [6, 1]], [[90, 2], [92, 3]]), [[5, 1], [6, 1], [7, 2], [9, 3]])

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
        self.assertEqual(cli.entries(["A=low", "B"]), [
            {"model": "A", "effort": "low", "template": None}, {"model": "B", "effort": None, "template": None}])
        both = cli.entries(["A=high,low", "B"], ["A=default,vibe"])
        self.assertEqual([(e["model"], e["effort"], e["template"]) for e in both], [
            ("A", "high", None), ("A", "low", None), ("A", "high", "vibe"), ("A", "low", "vibe"), ("B", None, None)])

    def test_every_level_of_a_model_is_a_run_of_its_own(self):
        found = {name: mock.Mock(info={"id": name, "name": name, "tries": 2}) for name in ("poly", "tiny")}
        found["poly"].tasks.return_value = [{"id": f"{l}/{i}", "language": l} for l in ("go", "rust") for i in range(9)]
        found["tiny"].tasks.return_value = [{"id": f"go/{i}", "language": "go"} for i in range(2)]
        models = [{"id": "A", "efforts": ["high", "low"], "effort": "high"}, {"id": "B", "efforts": [], "effort": None}]
        asked = cli.entries(["A=low", "B", "A", "A=high"])
        with mock.patch.object(suites, "get", found.get), mock.patch.object(basalt, "models", lambda: models), \
                mock.patch.object(basalt, "hardware", dict):
            runs = engine.new_session([("poly", None)], 1, asked).info["runs"]
            self.assertEqual([(r["key"], r["effort"]) for r in runs],
                             [("A-low-poly", "low"), ("A-high-poly", "high"), ("B-poly", None)])
            many = engine.new_session([cli.options("poly=rust"), cli.options("tiny")], 5, asked)
            self.assertEqual([(r["key"], r["count"]) for r in many.info["runs"]], [
                ("A-low-poly", 5), ("A-low-tiny", 2), ("A-high-poly", 5), ("A-high-tiny", 2), ("B-poly", 5),
                ("B-tiny", 2)], "a model does every suite before the next is loaded")
            self.assertEqual({t["language"] for t in many.tasks("poly")}, {"rust"}, "each suite has its own languages")
            self.assertEqual((len(many.tasks("tiny")), many.info["count"]), (2, 7))
            with self.assertRaisesRegex(ValueError, "high, low"):
                engine.new_session([("poly", None)], 1, [{"model": "A", "effort": "max"}])

    def test_every_template_of_a_model_is_a_run_of_its_own(self):
        suite = mock.Mock(info={"id": "poly", "name": "Poly", "tries": 2})
        suite.tasks.return_value = [{"id": "go/a", "language": "go"}]
        models = [{"id": "A", "efforts": ["high"], "effort": "high", "templates": ["vibe"]}]
        with mock.patch.object(suites, "get", lambda _: suite), mock.patch.object(basalt, "models", lambda: models), \
                mock.patch.object(basalt, "hardware", dict):
            session = engine.new_session([("poly", None)], 1, cli.entries(["A"], ["A=default,vibe"]))
            self.assertEqual([(r["key"], r["template"]) for r in session.info["runs"]],
                             [("A-high-poly", None), ("A-high-vibe-poly", "vibe")])
            told = engine.Progress(session, session.info).data["runs"]
            self.assertEqual([r["template"] for r in told], [None, "vibe"])
            with self.assertRaisesRegex(ValueError, "default, vibe"):
                engine.new_session([("poly", None)], 1, cli.entries(["A"], ["A=gone"]))

    def test_a_closed_basalt_is_said_plainly(self):
        (self.home / "basalt_config.json").write_text('{"server": {"port": 9}}')
        with self.assertRaises(basalt.Away):
            basalt.models()


if __name__ == "__main__":
    unittest.main()
