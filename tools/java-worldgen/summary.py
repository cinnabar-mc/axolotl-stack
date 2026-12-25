"""summary.py: what differs in raw/*.outcomes.json, by dimension and pair of blocks, and by row."""
import collections, sys
import choose
pairs = collections.defaultdict(collections.Counter); where = {}
rows = collections.defaultdict(lambda: [0, 0, 0]); total = collections.Counter()
for i in choose.read():
    if not i.o: continue
    k = (i.dim, "full" if i.w["features"] else "bare"); bad = i.o["blocks"] + i.o["biomes"] > 0
    total[k + ("chunks",)] += 1; total[k + ("differ",)] += bad; total[k + ("blocks",)] += i.o["blocks"]; total[k + ("biome cells",)] += i.o["biomes"]
    for r in i.entries: rows[r][0] += 1; rows[r][1] += not bad; rows[r][2] += i.o["blocks"]
    for e in i.o["examples"]:
        at, rest = e.split(": ", 1); pairs[k][rest] += 1; where.setdefault((k, rest), []).append((i.seed, at))
for k, v in sorted(total.items()): print(*k, v)
for k, c in pairs.items():
    print("==", *k)
    for rest, n in c.most_common(int(sys.argv[1]) if len(sys.argv) > 1 else 25): print(f"  {n:5} {rest}   e.g. {where[k, rest][:2]}")
print("rows with fewer than 3 exact chunks:", {r: v for r, v in sorted(rows.items()) if v[1] < 3})
print("rows never written:", sorted(r for r in choose.ROWS if r not in rows and "/biome/" not in r))
