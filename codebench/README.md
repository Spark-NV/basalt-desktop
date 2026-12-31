# Code Bench

Tests how well the models in Basalt solve programming exercises, and writes one HTML report that compares them. The
desktop app shows it as the Code Bench page; everything it does also works from a terminal.

```bash
PYTHONPATH=codebench python3 -m codebench overview
PYTHONPATH=codebench python3 -m codebench start --count 12 --model all
PYTHONPATH=codebench python3 -m codebench start --count 15 --suite quixbugs --suite aider_polyglot=go,rust \
  --model NAME=high,low --model OTHER --template NAME=default,vibe
```

It needs Linux, Python 3.11, Docker and a running Basalt engine, and no Python packages.

## How a test works

1. `pick.py` picks the exercises, `--count` of each suite, evenly over its languages. The same question set (`--seed`) and count give the same
   exercises, and a bigger count only adds to a smaller one, so later tests can be compared with earlier ones.
2. `engine.py` loads one model after the other and runs its exercises, suite by suite, in a Docker container. It is a process of its
   own: it goes on when Basalt's window closes, and `resume` finishes a test that was stopped.
3. The container has no network, no privileges, a memory limit, and neither Basalt's key nor the official answers.
   Its one way out is a socket (`bridge.py`) that passes on chat requests for the model under test and nothing else.
4. `analyze.py` reads the test output and says why a try failed and how far off it was. These are fixed rules, not a
   model's opinion.
5. `report/` writes `report.html`: its own data, styles, fonts and code in one file that opens without a network.

A model can take a test at several thinking levels. Each level is a run of its own, and the report compares them like
different models. The same goes for the chat templates that were added to Basalt: each level is then tested with each
template, and `bridge.py` names it in every question. `4-variants.js` adds what a higher level or another template gained
a model and what it cost.

A report of several tests takes a model's tests at one level and with one template together, and the newest result of an exercise counts.

A result counts as "not judged" when the tools or Basalt failed rather than the model. `resume` tries those again.

## Where things are

| Path | What it holds |
| --- | --- |
| `codebench/basalt.py` | The only file that knows Basalt: address, key, models, loading |
| `codebench/suites/<name>/` | One folder for each suite |
| `codebench/inside/` | The driver, judge and test box that most suites share |
| `codebench/report/js`, `css` | The report, one file for each view, joined in order of name |
| `desktop/src/codebench.rs`, `ui/codebench_view.rs`, `host/codebench.rs` | The page in the app |
| `$XDG_DATA_HOME/basalt-codebench` | Downloads, tests and reports (`CODEBENCH_HOME` moves it) |

Every other part of the app only has a line or two for the page: the `CodeBench` page and state field, its sidebar
entry, its count field, and the `codebench` channel. `desktop/build.rs` embeds this folder in the app.

## The suites

| Suite | Difficulty | What the model does |
| --- | --- | --- |
| `quixbugs` | Easy | Finds a one-line bug in a classic algorithm, in Python or Java |
| `debugbench` | Medium | Repairs one to four planted bugs in C++, Java or Python |
| `kotlin_humaneval` | Medium | Writes a short Kotlin function from its description |
| `aider_polyglot` | Hard | Solves Exercism exercises in six languages, with Aider's own code |
| `humaneval_decompile` | Very hard | Writes C or C++ from machine instructions |

`debugbench` is judged on LeetCode's website by its makers. Here the examples of each problem judge it. The lists in
`debugbench/proven/` name the exercises where that works: the official repair passes and the planted bug fails.

## Adding a suite

Add a folder to `codebench/suites/`. Nothing else has to change: the page, the command line and the report find it.

`suite.json` says what the page and the report show: `name`, `about`, `difficulty` (1 to 5), `difficulty_word`, `fame`
(how likely models have seen it), `languages`, `count`, `tries`, `try_note`, `source`, `download` (its size on disk).
Optional: `quirk`, something a reader of the report should know; `repairs`, true when the model gets faulty code to mend,
so that the report shows what it changed; and `follow_ups`, pairs of a marker text and a label for messages that the
suite's own tools send.

### One that asks for one file and tests it

Most suites do. `suite.py` holds a class `Suite` based on `suites/plain.py` with three methods: `fetch(say)` and
`fetched()` as below, and `exercises()`, which returns a list of what `exercise(...)` makes: the prompt, the file to
write, the official answer, the tests, and the commands that run them. Everything else is in `codebench/inside/`: the
driver, the judge, the self-test and one test box with Python, Java, Kotlin, C and C++. A suite with other needs
overrides `build_files()`.

A command that ends with 0 is a pass. For the report to count tests, print marks, with details below a failed one:

```text
[pass] gcd(17, 0)
[fail] gcd(35, 21)
  want: 7
  got: 21
```

`crashed: why` stands in place of `want` and `got` when the code stopped with an error. The suite's own folder is
`/suite` in the box; keep such runners in its `box` folder.

### One that brings its own tools

`suite.py` holds a class `Suite` based on `suites/base.py`:

- `fetch(say)` downloads the exercises, pinned to one version. `fetched()` says whether they are there.
- `build_files()` returns what the Docker image is built from. Never put an exercise or an answer in it.
- `tasks()` lists the exercises: `id` (`language/name`), `language`, `title`, `blurb`, `instructions`, `tests`,
  `official`, and `level` and `topic` where the suite has them, which become filters in the report.
- `stage(ids, dest)` writes clean copies without their answers.
- `model_settings(run)` returns what the driver needs to know about a model.
- `selftest()` proves the tools: every official answer passes, and nothing passes untouched.
- `command` starts the suite's driver in the container.

The driver reads `/job.json`, runs the exercises in `/exercises`, talks to the model through `/bridge`, and appends
events to `/out/events.jsonl`:

| Event | Fields |
| --- | --- |
| `start` | `id`, `before`: the files as the model finds them |
| `try` | `id`, `began`, `passed`, `timeout`, `files`, `output`, `test_seconds`, and `all_tests` if output lacks them |
| `done` | `id` |
| `broke` | `id`, `why`: the tools failed, not the model |

A language that `parsers.py` cannot read yet needs a reader there, which finds compiler errors and, where the tests
print no marks, the tests that passed and failed.

## Checks

```bash
python3 -m unittest discover -s codebench/tests
PYTHONPATH=codebench python3 -m codebench selftest quixbugs
```

The second one needs Docker and takes some minutes for the bigger suites. To remove everything: delete the data folder
above and
`docker rmi $(docker images -q 'basalt-codebench-*')`.
