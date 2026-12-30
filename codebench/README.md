# Code Bench

Tests how well the models in Basalt solve programming exercises, and writes one HTML report that compares them. The
desktop app shows it as the Code Bench page; everything it does also works from a terminal.

```bash
PYTHONPATH=codebench python3 -m codebench overview
PYTHONPATH=codebench python3 -m codebench start --count 12 --model all
PYTHONPATH=codebench python3 -m codebench start --count 50 --model NAME --model OTHER=low --languages go,rust
```

It needs Linux, Python 3.11, Docker and a running Basalt engine, and no Python packages.

## How a test works

1. `pick.py` picks the exercises, evenly over the languages. The same question set (`--seed`) and count give the same
   exercises, and a bigger count only adds to a smaller one, so later tests can be compared with earlier ones.
2. `engine.py` loads one model after the other and runs its exercises in a Docker container. It is a process of its
   own: it goes on when Basalt's window closes, and `resume` finishes a test that was stopped.
3. The container has no network, no privileges, a memory limit, and neither Basalt's key nor the official answers.
   Its one way out is a socket (`bridge.py`) that passes on chat requests for the model under test and nothing else.
4. `analyze.py` reads the test output and says why a try failed and how far off it was. These are fixed rules, not a
   model's opinion.
5. `report/` writes `report.html`: its own data, styles, fonts and code in one file that opens without a network.

A result counts as "not judged" when the tools or Basalt failed rather than the model. `resume` tries those again.

## Where things are

| Path | What it holds |
| --- | --- |
| `codebench/basalt.py` | The only file that knows Basalt: address, key, models, loading |
| `codebench/suites/<name>/` | One folder for each suite |
| `codebench/report/js`, `css` | The report, one file for each view, joined in order of name |
| `desktop/src/codebench.rs`, `ui/codebench_view.rs`, `host/codebench.rs` | The page in the app |
| `$XDG_DATA_HOME/basalt-codebench` | Downloads, tests and reports (`CODEBENCH_HOME` moves it) |

Every other part of the app only has a line or two for the page: the `CodeBench` page and state field, its sidebar
entry, its count field, and the `codebench` channel. `desktop/build.rs` embeds this folder in the app.

## Adding a suite

Add a folder to `codebench/suites/`. Nothing else has to change: the page, the command line and the report find it.

`suite.json` says what the page and the report show: `name`, `about`, `difficulty` (1 to 5), `difficulty_word`, `fame`
(how likely models have seen it), `languages`, `count`, `tries`, `try_note`, `source`, `download` (its size on disk).
Optional: `quirk`, something a reader of the report should know, and `follow_ups`, pairs of a marker text and a label
for messages that the suite's own tools send.

`suite.py` holds a class `Suite` based on `suites/base.py`:

- `fetch(say)` downloads the exercises, pinned to one commit. `fetched()` says whether they are there.
- `build_files()` returns what the Docker image is built from. Never put an exercise or an answer in it.
- `tasks()` lists the exercises: `id` (`language/name`), `language`, `title`, `blurb`, `instructions`, `tests`,
  `official`, and `level` and `topic` where the suite has them, which become filters in the report.
- `stage(ids, dest)` writes clean copies without their answers.
- `model_settings(run)` returns what the driver needs to know about a model.
- `selftest()` proves the tools: every official answer passes, and nothing passes untouched.

`inside.sh` starts the suite's driver in the container. The driver reads `/job.json`, runs the exercises in
`/exercises`, talks to the model through `/bridge`, and appends events to `/out/events.jsonl`:

| Event | Fields |
| --- | --- |
| `start` | `id`, `before`: the files as the model finds them |
| `try` | `id`, `began`, `passed`, `timeout`, `files`, `output`, `test_seconds`, and `all_tests` if output lacks them |
| `done` | `id` |
| `broke` | `id`, `why`: the tools failed, not the model |

A language that `parsers.py` cannot read yet needs a reader there, which finds the tests that passed and failed.

## Checks

```bash
python3 -m unittest discover -s codebench/tests
PYTHONPATH=codebench python3 -m codebench selftest aider_polyglot
```

The second one needs Docker and takes some minutes. To remove everything: delete the data folder above and
`docker rmi $(docker images -q 'basalt-codebench-*')`.
