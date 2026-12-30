"""HumanEval-Decompile from LLM4Decompile: machine instructions in, C or C++ out, judged by running it."""
import json
import re

from ..base import file_pinned
from ..plain import Plain, exercise

DATA = ("https://raw.githubusercontent.com/albertan017/LLM4Decompile/85b364bf093eb2ee4f3687cfe38a203fca89f23e/"
        "decompile-bench/data/humaneval-decompile.json",
        "95bc5ebc6ea64905386b29ca416a0730582c7f00d720c5b977aaf0d3a6058dd7")
NAMES = {"c": "C", "cpp": "C++"}
ASK = """This is what GCC made of one {name} function on x86-64 with -{opt}, in AT&T syntax:

```asm
{asm}
```

Write {name} source code that does the same. The function must be called func0 and take its arguments as the assembly
does. A program with tests will call it. Your code is placed right after these lines, so do not write a main function:

```{language}
{top}
```
"""


class Suite(Plain):
    def fetched(self):
        return (self.home / "exercises.json").exists()

    def fetch(self, say):
        file_pinned(*DATA, self.home / "exercises.json")

    def exercises(self):
        seen, out = {}, []
        for row in json.loads((self.home / "exercises.json").read_text()):
            # The same functions follow each other at O0, O1, O2 and O3.
            place = seen[row["language"]] = seen.get(row["language"], -1) + 1
            # Two of the tests check nothing, whatever the answer is.
            if "assert" in row["test"].replace("<assert.h>", "") and "func0" in row["test"]:
                out.append(make(row, place // 4))
        return out


def make(row, number):
    language, opt = row["language"], row["opt"]
    top, asm = row["func_dep"].strip(), row["asm"].strip()
    size = asm.count("\n") + 1
    main = re.sub(r"#\s*(include\s*<assert\.h>|undef\s+NDEBUG)", "", row["test"]).strip()
    signature = next((x for x in row["func"].split("\n") if "func0" in x), "").strip(" {")
    program = f'{top}\n#include "solution.{language}"\n#include "check.h"\n\n{main}\n'
    tool = ["gcc"] if language == "c" else ["g++", "-std=c++17"]
    return exercise(
        f"{language}/{number:03}-{opt}", f"Function {number} at {opt}",
        ASK.format(name=NAMES[language], opt=opt, asm=asm, language=language, top=top), "func0",
        f"solution.{language}", "", row["func"].strip() + "\n", {f"test.{language}": program},
        [(tool + [f"-{opt}", "-w", "-I/suite/box", f"test.{language}", "-o", "test", "-lm", "-lcrypto"], 60),
         (["./test"], 10)],
        blurb=f"{size} instructions. The original: {signature}", level=opt,
        topic="Short" if size < 40 else "Medium length" if size < 120 else "Long")
