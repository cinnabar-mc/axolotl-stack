#!/usr/bin/env python3
"""What a newer Java version's overworld climate points have beyond the pinned list.

    import_bedrock_biome_points.py REPORT --java-version 26.3 [--java-data DIR]

REPORT is `reports/biome_parameters/minecraft/overworld.json` of that version's data
generator (see `java_data/README.md`). BDS 1.26.51 has the biomes of Java 26.3, the pinned
Java 1.21.11 lacks two of them. Writes `biome_parameters_overworld_bedrock.json`: the points
that are new or have another biome, in the columns of `biome_parameters_overworld.json`. Fails
if a pinned point is gone, since the compiled table can only rename and add.
"""

import argparse
import json
from pathlib import Path

AXES = ("temperature", "humidity", "continentalness", "erosion", "depth", "weirdness")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("report", type=Path)
    parser.add_argument("--java-version", required=True)
    parser.add_argument("--java-data", type=Path, default=Path(__file__).resolve().parents[1] / "java_data")
    args = parser.parse_args()

    pinned = json.loads((args.java_data / "biome_parameters_overworld.json").read_text("utf-8"))
    before = {tuple(map(float, row[1:])): pinned["biomes"][row[0]] for row in pinned["points"]}
    names: list[str] = []
    points = []
    seen = set()
    for entry in json.loads(args.report.read_text("utf-8"), parse_float=str, parse_int=str)["biomes"]:
        spans = [entry["parameters"][axis] for axis in AXES]
        box = [v for span in spans for v in (span if isinstance(span, list) else [span, span])]
        box.append(entry["parameters"]["offset"])
        key = tuple(map(float, box))
        seen.add(key)
        if before.get(key) == entry["biome"]:
            continue
        if entry["biome"] not in names:
            names.append(entry["biome"])
        points.append([names.index(entry["biome"]), *box])
    if gone := before.keys() - seen:
        raise SystemExit(f"{len(gone)} pinned points are not in Java {args.java_version}")
    out = args.java_data / "biome_parameters_overworld_bedrock.json"
    rows = ",\n".join(json.dumps(row, separators=(",", ":")) for row in points)
    head = {"java_version": args.java_version, "columns": pinned["columns"], "biomes": names}
    out.write_text(json.dumps(head)[:-1] + ', "points": [\n' + rows + "\n]}\n", "utf-8", newline="\n")
    print(out.name, {name: sum(row[0] == i for row in points) for i, name in enumerate(names)})


if __name__ == "__main__":
    main()
