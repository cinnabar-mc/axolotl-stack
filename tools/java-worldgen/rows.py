"""rows.py > rows.json: the catalog entries of the rows that the committed tables show three times, from what choose.py saw."""
import json, os, pathlib, re, sys, tomllib
ROOT = pathlib.Path(__file__).resolve().parents[2]
WORK = pathlib.Path(os.environ.get("JAVA_WORLDS", ROOT / ".cache/java"))
F = "crates/unastar/tests/fixtures/java_1_21_11_server_"; T = "crates/unastar/tests/java_server_parity.rs::"
TABLE = {"biome": ("biomes", ["biomes_are_where_java_has_them"]), "surface_rule": ("surface", ["surface_and_carvers_write_javas_blocks"]), "carver": ("surface", ["surface_and_carvers_write_javas_blocks"]),
         "feature": ("features", ["features_write_javas_blocks"]), "structure": ("structures", ["structures_write_javas_blocks", "structures_start_where_java_starts_them"])}
rows = tomllib.loads((ROOT / "docs/parity/worldgen.toml").read_text(encoding="utf-8")); out = {}
for row, (chunks, seeds) in json.loads((WORK / "seen.json").read_text()).items():
    old = rows["java/" + row]; ours = old.get("evidence", "").startswith(F)
    if chunks < 3 or (old["status"] == "verified" and not ours) or old.get("gaps") or old.get("provisional"): continue
    dim, kind, _ = row.split("/"); table, tests = TABLE[kind]
    if dim == "pool": table, tests = "structures", ["structures_write_javas_blocks"]
    said = re.sub(r"\s*(Reached with zero differences( in the \w+)? by the off-repo|Still not reached by the off-repo)[^.]*?\(README Compatibility Evidence\)\.", "", old.get("notes", "").replace("1.21.11", "1_21_11"))
    said = re.sub(r"Shared multi-noise biome source; this biome is absent from the committed seed-12345 fixtures\.\s*|\d+ chunks? of the official server[^.]*\.\s*", "", said).replace("1_21_11", "1.21.11").strip()
    seen = f"{chunks} chunks of the official server from {seeds} seed{'s' * (seeds > 1)} are equal block for block." if kind != "biome" else f"{chunks} chunks of the official server from {seeds} seed{'s' * (seeds > 1)} have the same biome in every cell."
    out["java/" + row] = {"status": "verified", "evidence": f"{F}{table}.json.gz", "no_recording": None, "tests": list(dict.fromkeys(old["tests"] + [T + t for t in tests])), "notes": (seen + " " + said).strip()}
json.dump(out, sys.stdout, indent=0)
