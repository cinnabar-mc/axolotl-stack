"""choose.py <java_server_compare>: the committed tables from raw/*.json.gz and their outcomes.
Greedy: the fewest bytes in which every row occurs three times, over as many seeds as have it."""
import collections, gzip, json, os, pathlib, re, subprocess, sys
ROOT = pathlib.Path(__file__).resolve().parents[2]
WORK = pathlib.Path(os.environ.get("JAVA_WORLDS", ROOT / ".cache/java"))
OUT = ROOT / "crates/unastar/tests/fixtures"
WANT = 3
ROWS = set(re.findall(r'^"java/([^"]+)" =', (ROOT / "docs/parity/worldgen.toml").read_text(encoding="utf-8"), re.M))
SURFACE = {(m[1], m[2]): r for r in ROWS if (m := re.fullmatch(r"(\w+)/surface_rule/(\d+)-\w+", r))}
def load(p):
    with gzip.open(p, "rt") as f: return json.load(f)
def save(name, table):
    data = json.dumps(table, separators=(",", ":")).encode()
    with open(OUT / name, "wb") as f, gzip.GzipFile(fileobj=f, mode="wb", compresslevel=9, mtime=0, filename="") as g: g.write(data)
    print(name, (OUT / name).stat().st_size // 1024, "KB", *([] if "palette" not in table else [sum(len(s["chunks"]) for w in table["worlds"] for s in w["sites"]), "chunks", sum(len(s["order"]) for w in table["worlds"] for s in w["sites"]), "decorated"]))
def row_of(dim, entry):
    kind, name = entry.split(" ", 1)
    if kind == "surface_rule": return SURFACE.get((dim, re.search(r"#(\d+) ", entry)[1]))
    name = name.removeprefix("minecraft:")
    kind = {"placed_feature": "feature"}.get(kind, kind)
    for r in (f"{dim}/{kind}/{name}", f"pool/{kind}/{name}"):
        if r in ROWS: return r
class Item: pass
def read():
    for p in sorted((WORK / "raw").glob("*-*.json.gz")):
        if p.name.startswith("starts"): continue
        t = load(p); out = pathlib.Path(str(p) + ".outcomes.json")
        found = json.loads(out.read_text())[0] if out.exists() else []
        by = {tuple(o["pos"]): o for o in found}
        for w in t["worlds"]:
            for si, s in enumerate(w["sites"]):
                for c in s["chunks"]:
                    i = Item(); i.t, i.w, i.site, i.c, i.key = t, w, s, c, (p.name, si)
                    i.o = by.get(tuple(c["pos"])); i.dim = w["dimension"]; i.seed = w["seed"]
                    i.entries = {r for e in (i.o or {"entries": []})["entries"] if (r := row_of(i.dim, e))}
                    i.size = len(c["blocks"]) + 300
                    i.cells = collections.Counter()
                    for b, n in zip(c["biomes"][::2], c["biomes"][1::2]): i.cells[t["biomes"][b]] += n
                    yield i
def pick(items, rows_of):
    """Exact chunks first: one that differs is taken only for a row that has no three exact ones."""
    need = collections.Counter(); have = collections.Counter(); seeds = collections.defaultdict(set); taken = []; sites = set()
    for i in items:
        i.rows = rows_of(i)
        for r in i.rows: need[r] = min(WANT, need[r] + 1)
    left = list(items)
    for exact in (True, False):
        while True:
            def worth(i):
                w = sum((1 + (i.seed not in seeds[r])) for r in i.rows if have[r] < need[r])
                return w / (i.size + (0 if i.key in sites or not i.w["features"] else 9000))
            pool = [i for i in left if bool(i.o and i.o["blocks"] + i.o["biomes"] == 0) == exact]
            best = max(pool, key=worth, default=None)
            if best is None or worth(best) == 0: break
            taken.append(best); left = [i for i in left if (i.seed, i.dim, i.w["features"], i.c["pos"]) != (best.seed, best.dim, best.w["features"], best.c["pos"])]; sites.add(best.key)
            for r in best.rows: have[r] += 1; seeds[r].add(best.seed)
    return taken, have, seeds
def table(items, reach={}, blocks=True, features=None):
    states, biomes, worlds = {}, {}, {}
    for i in items:
        f = i.w["features"] if features is None else features
        w = worlds.setdefault((i.seed, i.dim, f), {"seed": i.seed, "dimension": i.dim, "features": f, "sites": {}})
        s = w["sites"].setdefault(i.key if f else (i.key, tuple(i.c["pos"])), {"order": i.site["order"] if f else [], "chunks": []})
        def again(a, names, index): return [index.setdefault(names[v], len(index)) if n % 2 == 0 else v for n, v in enumerate(a)]
        s["chunks"].append({"pos": i.c["pos"], "blocks": again(i.c["blocks"], i.t["palette"], states) if blocks else [], "biomes": again(i.c["biomes"], i.t["biomes"], biomes), "rows": sorted(i.rows)})
    for (seed, dim, f), w in worlds.items():
        for key, s in w["sites"].items():
            r = reach.get(f"{seed} {dim} {s['chunks'][0]['pos']}", 1)
            if f: s["order"] = [o for o in s["order"] if any(max(abs(o[0] - c["pos"][0]), abs(o[1] - c["pos"][1])) <= r + o[2] for c in s["chunks"])]
        w["sites"] = list(w["sites"].values())
    return {"version": "1.21.11", "palette": list(states), "biomes": list(biomes), "worlds": list(worlds.values())}
def starts():
    """Every start the server decided about; the pieces of WANT starts of each structure and seed."""
    worlds, full, met = [], collections.Counter(), collections.defaultdict(set)
    for p in sorted((WORK / "raw").glob("starts-*.json.gz")):
        for w in load(p)["worlds"]:
            for s in sorted(w["starts"], key=lambda s: (s["built"], len(s["pieces"]))):
                k = (w["dimension"], s["structure"], w["seed"], s["built"]); full[k] += 1; s.pop("ids")
                met[f"{k[0]}/structure/{k[1]}"].add((w["seed"], *s["pos"]))
                if full[k] > WANT: s["pieces"] = []
            worlds.append(w)
    save("java_1_21_11_server_starts.json.gz", {"version": "1.21.11", "worlds": worlds})
    return {r: len(v) for r, v in met.items()}
def write(items, reach):
    seen = {}
    def report(kinds, have, seeds):
        for r in sorted(ROWS):
            if r.split("/")[1] in kinds: seen[r] = [max(have[r], seen.get(r, [0, 0])[0]), max(len(seeds[r]), seen.get(r, [0, 0])[1])]
    bio = [i for i in items]
    t, h, s = pick(bio, lambda i: {f"{i.dim}/biome/{b.removeprefix('minecraft:')}" for b, n in i.cells.items() if n >= 8}); report({"biome"}, h, s); save("java_1_21_11_server_biomes.json.gz", table(t, blocks=False, features=False))
    bare = [i for i in items if not i.w["features"]]
    t, h, s = pick(bare, lambda i: {r for r in i.entries if r.split("/")[1] in ("surface_rule", "carver")}); report({"surface_rule", "carver"}, h, s); save("java_1_21_11_server_surface.json.gz", table(t))
    full = [i for i in items if i.w["features"]]
    t, h, s = pick(full, lambda i: {r for r in i.entries if r.split("/")[1] == "feature" and not r.startswith("pool")}); a = h, s; save("java_1_21_11_server_features.json.gz", table(t, reach))
    t, h, s = pick(full, lambda i: {r for r in i.entries if r.split("/")[1] == "structure" or r.startswith("pool")})
    report({"feature"}, a[0] + h, {r: a[1][r] | s[r] for r in ROWS}); report({"structure"}, h, s); save("java_1_21_11_server_structures.json.gz", table(t, reach))
    print("starts", starts())
    (WORK / "seen.json").write_text(json.dumps(seen, indent=0))
    few = {r: v for r, v in seen.items() if v[0] < WANT}
    print("rows", len(ROWS), "three times", sum(v[0] >= WANT for v in seen.values()), "fewer", few)
def main(compare):
    """A chunk depends on what was decorated around it, and that on what was around that: each site gets as much of the
    recorded order as makes it equal, or keeps all of it."""
    items = list(read()); print(len(items), "chunks"); reach = {}
    for _ in range(8):
        write(items, reach); more = 0
        for name in ("features", "structures"):
            p = OUT / f"java_1_21_11_server_{name}.json.gz"; t = load(p); out = pathlib.Path(str(p) + ".outcomes.json")
            subprocess.run([compare, str(p)], check=True, stdout=subprocess.DEVNULL); found = json.loads(out.read_text()); out.unlink()
            for w, o in zip(t["worlds"], found):
                by = {tuple(c["pos"]): c for c in o}
                for s in w["sites"]:
                    good = all(by[tuple(c["pos"])]["blocks"] == 0 and set(c["rows"]) <= {row_of(w["dimension"], e) for e in by[tuple(c["pos"])]["entries"]} for c in s["chunks"])
                    k = f"{w['seed']} {w['dimension']} {s['chunks'][0]['pos']}"
                    if not good and reach.get(k, 1) < 99: reach[k] = {1: 2, 2: 3, 3: 5}.get(reach.get(k, 1), 99); more += 1
                    elif not good: print("differs in the whole order too:", k)
        print("sites that need more of the order:", more)
        if not more: return
if __name__ == "__main__": main(sys.argv[1])
