"""QuixBugs: one-line bugs in classic algorithms, judged by its own pytest and JUnit tests."""
import re

from ..base import git_files, git_pinned
from ..plain import Plain, exercise

SOURCE = ("https://github.com/jkoppel/QuixBugs", "4257f44b0ff1181dedaedee6a447e133219fcebf")
ASK = "This {language} program has a bug on one single line. Find it and fix it. Keep every name as it is.\n\n" \
      "```{tag}\n{code}\n```\n"
JARS = "/opt/jars/junit-4.13.2.jar:/opt/jars/hamcrest-core-1.3.jar"
JAVA = [(["bash", "-c", f"javac -nowarn -encoding UTF-8 -cp {JARS} -d out /suite/box/Runner.java $(find java_* -name"
          " '*.java')"], 60)]


class Suite(Plain):
    def fetched(self):
        return (self.home / "source/.git/refs/pinned").exists()

    def fetch(self, say):
        git_pinned(*SOURCE, self.home / "source")

    def exercises(self):
        files = {path: data.decode(errors="replace") for path, _, data in git_files(self.home / "source", SOURCE[1])
                 if path.endswith((".py", ".java", ".json"))}
        names = sorted(p.split("/")[1][5:-3] for p in files if p.startswith("python_testcases/test_"))
        return [make(files, name) for make in (java, python) for name in names]


def about(files, name):
    """The description under the Python program, and its first plain line."""
    found = re.search(r'(?s)"""(.*?)"""', files[f"python_programs/{name}.py"])
    text = found[1].strip() if found else ""
    parts = [p.strip() for p in re.split(r"\n\s*\n", text)]
    says = next((p for p in parts if not re.match(r"(Input|Output|Precondition|Example|>>>)", p)), "")
    return text, re.sub(r"\s+", " ", says)


def python(files, name):
    path = f"python_programs/{name}.py"
    test = f"python_testcases/test_{name}.py"
    cases = f"json_testcases/{name}.json"
    support = {p: files[p] for p in ("conftest.py", "python_testcases/load_testdata.py", "python_testcases/node.py")}
    return exercise(
        f"python/{name}", title(name), ASK.format(language="Python", tag="python", code=files[path].strip()),
        name, path, files[path], files[f"correct_python_programs/{name}.py"],
        {p: files[p] for p in (test, cases) if p in files},
        [(["python3", "-m", "pytest", "-q", "-p", "no:cacheprovider", "--timeout=10", test], 120)],
        blurb=about(files, name)[1], support=support)


def java(files, name):
    big = name.upper()
    path = f"java_programs/{big}.java"
    test = f"java_testcases/junit/{big}_TEST.java"
    text, blurb = about(files, name)
    right = files[f"correct_java_programs/{big}.java"].replace("package correct_java_programs", "package java_programs")
    ask = ASK.format(language="Java", tag="java", code=files[path].strip())
    support = {p: files[p] for p in ("java_programs/Node.java", "java_programs/WeightedEdge.java",
                                     "java_testcases/junit/QuixFixOracleHelper.java")}
    return exercise(
        f"java/{name}", title(name), f"{ask}\nWhat it should do:\n\n{text}", big, path, files[path], right,
        {test: files[test]},
        JAVA + [(["java", "-Xmx1g", "-cp", f"out:{JARS}", "Runner", f"java_testcases.junit.{big}_TEST"], 120)],
        blurb=blurb, support=support)


def title(name):
    return name.replace("_", " ").capitalize()
