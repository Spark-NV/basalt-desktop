"""Which exercises a test uses. The same choice gives the same exercises every time, and a bigger number only adds to a
smaller one, so tests of different days and sizes can be laid side by side."""
import hashlib


def order(tasks, seed=1):
    return sorted(tasks, key=lambda t: hashlib.sha256(f"{seed}:{t['id']}".encode()).hexdigest())


def pick(tasks, count, languages=None, seed=1):
    """`count` exercises, spread evenly over the languages; 0 means all."""
    lanes = {}
    for t in order(tasks, seed):
        if not languages or t["language"] in languages:
            lanes.setdefault(t["language"], []).append(t)
    names = sorted(lanes)
    total = sum(map(len, lanes.values()))
    count = min(count or total, total)
    out = []
    turn = 0
    while len(out) < count:
        for name in names:
            if turn < len(lanes[name]) and len(out) < count:
                out.append(lanes[name][turn])
        turn += 1
    return out
