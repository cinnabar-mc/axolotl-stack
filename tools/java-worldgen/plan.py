"""plan.py: full.json and bare.json, what the server is asked to look for: every biome and structure with a parity row."""
import json, os, pathlib, re
ROOT = pathlib.Path(__file__).resolve().parents[2]
WORK = pathlib.Path(os.environ.get("JAVA_WORLDS", ROOT / ".cache/java"))
t = (ROOT / "docs/parity/worldgen.toml").read_text(encoding="utf-8")
rows = re.findall(r'^"java/(\w+)/(biome|structure)/(\w+)"', t, re.M)
D = {"overworld": "minecraft:overworld", "nether": "minecraft:the_nether", "end": "minecraft:the_end"}
def far(d, ox, oz): return (ox + 3000, oz) if d == "end" else (ox, oz)
def plan(kinds, origins):
    out = []
    for ox, oz in origins:
        for d, k, n in rows:
            if k in kinds and not (d == "end" and n == "the_end"): out.append([D[d], k, "minecraft:" + n, *far(d, ox, oz)])
    return out
end = [["minecraft:the_end", x, z] for x, z in [(0, 0), (3, 0), (-3, 1), (0, -3), (1, 3)]]
json.dump({"locate": plan(("biome", "structure"), [(0, 0), (24000, -24000)]), "chunks": end}, open(WORK / "full.json", "w"))
json.dump({"locate": plan(("biome",), [(0, 0)]), "chunks": end[:1]}, open(WORK / "bare.json", "w"))
print(len(rows), len(json.load(open(WORK / "full.json"))["locate"]), len(json.load(open(WORK / "bare.json"))["locate"]))
