"""JetBrains' Kotlin HumanEval. Its tests stop at the first wrong value; here every check says what it wanted."""
import hashlib
import json
import re
import urllib.request

from ... import store
from ..plain import Plain, exercise

ROWS = ("https://datasets-server.huggingface.co/rows?dataset=JetBrains/Kotlin_HumanEval&config=default&split=train"
        "&length=100&offset={}")
KNOWN = "2ddcb70f7d2baa2bba30fbe3a976fe7b173157e0b5c8c200b42585db98a7120e"
THROW = re.compile(r'throw Exception\("Exception -- test case (\d+) did not pass\. x\1 = " \+ x\1\)')


class Suite(Plain):
    def fetched(self):
        return (self.home / "exercises.json").exists()

    def fetch(self, say):
        rows = []
        for at in (0, 100):
            with urllib.request.urlopen(ROWS.format(at), timeout=60) as r:
                rows += [row["row"] for row in json.load(r)["rows"]]
        rows.sort(key=lambda r: r["task_id"])
        if hashlib.sha256(json.dumps(rows, sort_keys=True).encode()).hexdigest() != KNOWN:
            raise RuntimeError("The exercises are not the version this suite was made for, so nothing was saved.")
        store.write(self.home / "exercises.json", rows)

    def exercises(self):
        rows = json.loads((self.home / "exercises.json").read_text())
        return [make(r) for r in sorted(rows, key=lambda r: int(r["task_id"].split("/")[1]))]


def make(row):
    number, name = row["task_id"].split("/")[1], row["entry_point"]
    stub = row["prompt"].rstrip() + "\n    TODO()\n}\n"
    says = [x.strip(" *") for x in row["description"].split("\n")]
    says = [x for x in says if re.match(r"\w", x) and "expert Kotlin programmer" not in x]
    official = row["canonical_solution"]
    comment = row["prompt"][:row["prompt"].rindex("fun ")]
    return exercise(
        f"kotlin/{int(number):03}-{name}", re.sub(r"(?<=[a-z])(?=[A-Z])", " ", name).capitalize(),
        f"Write this Kotlin function. Keep its name and types as they are.\n\n```kotlin\n{stub}```\n",
        name, "Solution.kt", stub, comment + "\n".join(official).strip() + "\n",
        {"Test.kt": tests(row["test"])},
        [(["bash", "-c", "kotlinc -nowarn -J-Xmx2g Solution.kt Test.kt /suite/box/Check.kt -d out"], 180),
         (["kotlin", "-cp", "out", "CheckKt"], 60)],
        blurb=" ".join(says[:2])[:200])


def tests(text):
    """Swap each throw for a note of what was wanted, name each check by its call, and go on to the next."""
    text = THROW.sub(lambda m: f"wrong(v{m[1]}, x{m[1]})", text).replace("fun main()", "fun tests()")
    given = dict(re.findall(r"(?m)^    var (arg\d+)\s*:.*? = (.*)$", text))

    def named(m):
        call = re.sub(r"\barg\d+\b", lambda a: given.get(a[0], a[0]), m[3])
        call = call if len(call) <= 160 else call[:159] + "…"
        return f"{m[1]}check({json.dumps(call, ensure_ascii=False).replace('$', chr(92) + '$')})\n{m[0]}"

    return re.sub(r"(?m)^(    )var x(\d+)\s*:.*? = (.*)$", named, text)
