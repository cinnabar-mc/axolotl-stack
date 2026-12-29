"""What changed between two releases of Mojang's samples, by file and field.

    python crates/unastar-data/tools/pack_changes.py v1.26.50.4 v1.26.70.3

Run from the repository's root, with both tags fetched in the submodule. Files that changed in
the same way are listed together.
"""

import collections
import json
import re
import subprocess
import sys

sys.stdout.reconfigure(encoding="utf-8")
V = "crates/unastar-data/data/vanilla_bp"
A, B = sys.argv[1:3]


def git(*a):
    return subprocess.run(["git", "-C", V, *a], capture_output=True).stdout.decode("utf-8", "replace")


def strip(t):
    out = []
    i = 0
    s = False
    while i < len(t):
        c = t[i]
        if s:
            out.append(c)
            if c == "\\":
                out.append(t[i + 1])
                i += 1
            elif c == '"':
                s = False
        elif c == '"':
            s = True
            out.append(c)
        elif t[i : i + 2] == "//":
            while i < len(t) and t[i] != "\n":
                i += 1
            continue
        elif t[i : i + 2] == "/*":
            i = t.index("*/", i) + 2
            continue
        else:
            out.append(c)
        i += 1
    return re.sub(r",(\s*[}\]])", r"\1", "".join(out))


def blobs(names, rev):
    p = subprocess.run(
        ["git", "-C", V, "cat-file", "--batch"],
        input="\n".join(f"{rev}:{n}" for n in names).encode() + b"\n",
        capture_output=True,
    ).stdout
    r = {}
    i = 0
    for n in names:
        j = p.index(b"\n", i)
        h = p[i:j].split()
        size = int(h[2])
        r[n] = p[j + 1 : j + 1 + size].decode("utf-8-sig", "replace")
        i = j + 2 + size
    return r


def diff(a, b, p=""):
    if a == b and type(a) == type(b):
        return
    if isinstance(a, dict) and isinstance(b, dict):
        for k in list(a) + [k for k in b if k not in a]:
            if k not in b:
                yield f"- {p}/{k}: {json.dumps(a[k])[:260]}"
            elif k not in a:
                yield f"+ {p}/{k}: {json.dumps(b[k])[:420]}"
            else:
                yield from diff(a[k], b[k], p + "/" + k)
    elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)):
            yield from diff(x, y, f"{p}[{i}]")
    elif isinstance(a, list) and isinstance(b, list):
        ra = [json.dumps(x, sort_keys=True) for x in a]
        rb = [json.dumps(x, sort_keys=True) for x in b]
        ca = collections.Counter(ra)
        cb = collections.Counter(rb)
        for x, n in (ca - cb).items():
            yield f"- {p}[]: {x[:260]}"
        for x, n in (cb - ca).items():
            yield f"+ {p}[]: {x[:420]}"
        if ca == cb:
            yield f"~ {p}: reordered"
    else:
        yield f"~ {p}: {json.dumps(a)[:200]} -> {json.dumps(b)[:200]}"


st = [l.split("\t") for l in git("diff", "--no-renames", "--name-status", A, B, "--", "behavior_pack").splitlines()]
ad = [n for s, n in st if s == "A"]
de = [n for s, n in st if s == "D"]
mo = [n for s, n in st if s == "M"]
print("ADDED")
[print(" ", n[14:]) for n in ad]
print("REMOVED")
[print(" ", n[14:]) for n in de]
old = blobs(mo, A)
new = blobs(mo, B)
groups = collections.defaultdict(list)
for n in mo:
    if not n.endswith(".json"):
        groups[(n.split("/")[1], "(not JSON)")].append(n[14:])
        continue
    try:
        d = list(diff(json.loads(strip(old[n])), json.loads(strip(new[n]))))
    except Exception as e:
        d = [f"unparsed {e}"]
    groups[(n.split("/")[1], "\n      ".join(d) or "(text only)")].append(n[14:])
print("CHANGED", len(mo))
for (f, d), ns in sorted(groups.items()):
    print(f"  [{len(ns)}] {', '.join(ns[:6])}{' …' if len(ns) > 6 else ''}\n      {d}")
