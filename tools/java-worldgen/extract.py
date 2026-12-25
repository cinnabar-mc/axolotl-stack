"""extract.py <world dir name>: region files + flight recording -> raw/<name>-<dimension>.json.gz and raw/starts-<name>.json.gz"""
import collections, gzip, json, os, pathlib, re, subprocess, sys
import numpy as np
import nbt
ROOT = pathlib.Path(__file__).resolve().parents[2]
WORK = pathlib.Path(os.environ.get("JAVA_WORLDS", ROOT / ".cache/java"))
name = sys.argv[1]; kind, seed = name.split("_")[:2]; W = WORK / "worlds" / name; bare = kind == "bare"
JFR = os.environ.get("JFR", "jfr")                             # of the JDK, often not on the path
jf = max([*(W / "debug").glob("*.jfr"), *W.glob("*.jfr")], key=lambda p: p.stat().st_size)
if not (W / "gen.json").exists():
    with open(W / "gen.json", "w") as f: subprocess.run([JFR, "print", "--json", "--events", "minecraft.ChunkGeneration", str(jf)], stdout=f, check=True)
DIMS = {"minecraft:overworld": ("overworld", "", -4, 24), "minecraft:the_nether": ("nether", "DIM-1", 0, 16), "minecraft:the_end": ("end", "DIM1", 0, 16)}
def secs(s):   # one recording, one day: seconds of the day suffice (a run over midnight is refused below)
    m = re.search(r"T(\d+):(\d+):(\d+)(?:\.(\d+))?", s); return int(m[1]) * 3600 + int(m[2]) * 60 + int(m[3]) + float("0." + (m[4] or "0"))
def length(d):
    m = re.fullmatch(r"PT(?:(\d+)M)?(?:([\d.E-]+)S)?", d); return int(m[1] or 0) * 60 + float(m[2] or 0)
order = collections.defaultdict(list)
recorded = [e["values"] for e in json.load(open(W / "gen.json"))["recording"]["events"]]
events = [e for e in recorded if e["status"] == "minecraft:features"]
# Light storage is asked for when an event begins and seen by features once it ends, seconds later.
lights = collections.defaultdict(list)
for e in recorded:
    if e["status"] == "minecraft:initialize_light": lights[e["level"]].append((secs(e["startTime"]), secs(e["startTime"]) + length(e["duration"]), e["chunkPosX"], e["chunkPosZ"]))
events.sort(key=lambda e: secs(e["startTime"]))
for e in events: order[e["level"]].append((secs(e["startTime"]), length(e["duration"]), e["chunkPosX"], e["chunkPosZ"]))
def unpack(section, key, count, least):
    c = section.get(key); p = c["palette"]
    if len(p) == 1: return p, np.zeros(count, np.int64)
    bits = max(least, (len(p) - 1).bit_length()); per = 64 // bits
    longs = np.array(c["data"], np.int64).view(np.uint64)
    out = (longs[:, None] >> (np.arange(per, dtype=np.uint64) * np.uint64(bits))) & np.uint64((1 << bits) - 1)
    return p, out.reshape(-1)[:count].astype(np.int64)
def text(s):
    q = s.get("Properties"); return s["Name"] + ("[" + ",".join(f"{k}={q[k]}" for k in sorted(q)) + "]" if q else "")
def rle(a):
    cut = np.flatnonzero(np.diff(a)) + 1; at = np.concatenate([[0], cut]); n = np.diff(np.concatenate([at, [len(a)]]))
    return np.stack([a[at], n], 1).reshape(-1).tolist()
starts_out = []
(WORK / "raw").mkdir(exist_ok=True)
for level, (dim, folder, low, sections) in DIMS.items():
    states, biomes, pal, bio = {"minecraft:air": 0}, {}, ["minecraft:air"], []
    chunks, scanned, starts = {}, [], []
    for rf in sorted((W / "world" / folder / "region").glob("*.mca")):
        for c in nbt.region(rf):
            x, z, status = c["xPos"], c["zPos"], c["Status"]
            if status != "minecraft:empty":
                scanned.append((x, z))
                for sid, s in c["structures"]["starts"].items():
                    if s["id"] == "INVALID": continue
                    starts.append({"structure": sid.split(":")[1], "pos": [x, z], "built": status not in ("minecraft:structure_starts", "minecraft:structure_references", "minecraft:biomes", "minecraft:noise", "minecraft:surface", "minecraft:carvers"),
                                   "ids": [p["id"] for p in s["Children"]], "pieces": [list(p["BB"]) for p in s["Children"]]})
            # Only a chunk that is complete and was never next to a ticking one is as it was generated.
            if status != "minecraft:full": continue
            by = {s["Y"]: s for s in c["sections"]}
            blocks = np.zeros((sections, 4096), np.int64); cells = np.zeros((sections, 64), np.int64)
            for i in range(sections):
                s = by[low + i]
                p, d = unpack(s, "block_states", 4096, 4)
                names = [text(e) for e in p]
                used = set(np.unique(d).tolist())
                if all(names[u] in ("minecraft:air", "minecraft:cave_air", "minecraft:void_air") for u in used): pass  # reads as air
                else:
                    look = np.array([states.setdefault(n, len(states)) if u in used else 0 for u, n in enumerate(names)]); blocks[i] = look[d]
                p, d = unpack(s, "biomes", 64, 1)
                cells[i] = np.array([biomes.setdefault(n, len(biomes)) for n in p])[d]
            chunks[x, z] = {"pos": [x, z], "blocks": rle(blocks.reshape(-1)), "biomes": rle(cells.reshape(-1)), "post": sum(map(len, c.get("PostProcessing", [])))}
    # A force-loaded chunk ticks and so do its eight neighbours: only the ring around them is untouched.
    forced = {(x, z) for d, _, _, x, z in json.load(open(W / "places.json")) if d == level}
    ticked = {(x + a, z + b) for x, z in forced for a in (-1, 0, 1) for b in (-1, 0, 1)}
    clean = {p for p in chunks if p not in ticked and any(max(abs(p[0] - x), abs(p[1] - z)) == 2 for x, z in forced)}
    seq = order[level]; at = {}
    for i, (t, d, x, z) in enumerate(seq): assert (x, z) not in at, "decorated twice"; at[x, z] = i
    bad = sum(a[0] + a[1] > b[0] + 1e-6 and max(abs(a[2] - b[2]), abs(a[3] - b[3])) <= 2 for a, b in zip(seq, seq[1:]))
    assert all(a[0] <= b[0] for a, b in zip(seq, seq[1:]))
    sites, seen = [], set()
    made = {(x, z): end for _, end, x, z in lights[level]}
    if bare: sites = [{"order": [], "chunks": [chunks[p]]} for p in sorted(clean)]
    else:
        for first in sorted(at):
            if first in seen: continue
            stack, group = [first], []; seen.add(first)
            while stack:
                x, z = stack.pop(); group.append((x, z))
                for a in range(-2, 3):
                    for b in range(-2, 3):
                        q = (x + a, z + b)
                        if q in at and q not in seen: seen.add(q); stack.append(q)
            mine = [chunks[p] for p in sorted(clean & set(group))]
            if mine: sites.append({"order": [[x, z, k] for _, k, x, z in sorted([(seq[at[p]][0], 0, *p) for p in group] + [(made[p], 1, *p) for p in group if p in made])], "chunks": mine})
    table = {"version": "1.21.11", "palette": list(states), "biomes": list(biomes), "worlds": [{"seed": int(seed), "dimension": dim, "features": not bare, "sites": sites}]}
    with gzip.open(WORK / f"raw/{name}-{dim}.json.gz", "wt", compresslevel=3) as f: json.dump(table, f)
    print(name, dim, "full", len(chunks), "clean", sum(len(s["chunks"]) for s in sites), "sites", len(sites), "largest", max(map(lambda s: len(s["order"]), sites), default=0), "decorated", len(seq), "overlaps", bad, "biomes", len(biomes), flush=True)
    rows = []
    for x, z in sorted(scanned):
        if rows and rows[-1][0] == x and rows[-1][1] + rows[-1][2] == z: rows[-1][2] += 1
        else: rows.append([x, z, 1])
    starts_out.append({"seed": int(seed), "dimension": dim, "scanned": rows, "starts": starts})
if not bare:
    with gzip.open(WORK / f"raw/starts-{name}.json.gz", "wt", compresslevel=3) as f: json.dump({"version": "1.21.11", "worlds": starts_out}, f)
    print("starts", {w["dimension"]: len(w["starts"]) for w in starts_out})
