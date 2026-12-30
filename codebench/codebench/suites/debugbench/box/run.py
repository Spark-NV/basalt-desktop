"""Calls a Python solution with each example and writes down what it returns, one line of JSON for each."""
import bisect
import collections
import functools
import heapq
import itertools
import json
import math
import operator
import random
import re
import string
import sys
import traceback
import typing
from collections import deque


class ListNode:
    def __init__(self, val=0, next=None):
        self.val, self.next = val, next


class TreeNode:
    def __init__(self, val=0, left=None, right=None):
        self.val, self.left, self.right = val, left, right


def chain(values):
    head = None
    for v in reversed(values):
        head = ListNode(v, head)
    return head


def tree(values):
    if not values:
        return None
    nodes = [None if v is None else TreeNode(v) for v in values]
    rest = iter(nodes[1:])
    for node in nodes:
        if node:
            node.left, node.right = next(rest, None), next(rest, None)
    return nodes[0]


def give(value, kind):
    """A value from the examples as what the method expects."""
    for name, make in (("ListNode", chain), ("TreeNode", tree)):
        if name in kind:
            many = "List[" in kind or "list[" in kind
            return [make(v) for v in value] if many else make(value or [])
    return value


def plain(value):
    if isinstance(value, ListNode):
        out = []
        while value and len(out) < 100_000:
            out.append(value.val)
            value = value.next
        return out
    if isinstance(value, TreeNode):
        out, row = [], deque([value])
        while row:
            node = row.popleft()
            out.append(node and node.val)
            if node:
                row += [node.left, node.right]
        while out and out[-1] is None:
            out.pop()
        return out
    if isinstance(value, (list, tuple, set, frozenset, deque)) or hasattr(value, "__next__"):
        return [plain(v) for v in value]
    return value


sys.setrecursionlimit(20_000)
known = {**vars(typing), **vars(collections), **vars(functools), **vars(itertools), **vars(heapq), **vars(bisect),
         **vars(math), "math": math, "collections": collections, "functools": functools, "itertools": itertools,
         "heapq": heapq, "bisect": bisect.bisect, "operator": operator, "random": random, "re": re, "string": string,
         "ListNode": ListNode, "TreeNode": TreeNode, "__name__": "solution"}
known = {k: v for k, v in known.items() if not k.startswith("__") or k == "__name__"}
lines = iter(open("input.txt", encoding="utf-8").read().split("\n"))
method = next(lines)
try:
    exec(compile(open("solution.py", encoding="utf-8").read(), "solution.py", "exec"), known)
    known["Solution"]
except Exception as e:
    at = getattr(e, "lineno", None) or next(
        (f.lineno for f in reversed(traceback.extract_tb(e.__traceback__)) if f.filename == "solution.py"), 0)
    print(f"_ ERROR collecting solution.py _\nsolution.py:{at}: \nE   {type(e).__name__}: {getattr(e, 'msg', e)}")
    sys.exit(1)
with open("results.txt", "w", encoding="utf-8") as results:
    for _ in range(int(next(lines))):
        given = [json.loads(next(lines)) for _ in range(int(next(lines)))]
        try:
            call = getattr(known["Solution"](), method)
            kinds = [str(k) for name, k in call.__annotations__.items() if name != "return"]
            given = [give(v, k) for v, k in zip(given, kinds + [""] * len(given))]
            got = call(*given)
            nothing = call.__annotations__.get("return", "") in (None, "None")
            said = json.dumps(plain(given[0] if nothing else got), ensure_ascii=False)
        except Exception as e:
            at = next((f.lineno for f in reversed(traceback.extract_tb(e.__traceback__))
                       if f.filename == "solution.py"), 0)
            said = f"!{type(e).__name__}: {e} (line {at})".replace("\n", " ")
        results.write(said + "\n")
        results.flush()
