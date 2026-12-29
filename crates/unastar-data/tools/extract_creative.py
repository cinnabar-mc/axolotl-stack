"""Write data/measured/creative_inventory.json from the CreativeContent BDS sends at login.

Usage: python tools/extract_creative.py path/to/00048-CreativeContentPacket.json
Run from crates/unastar-data. `cargo run -p unastar-data --example recorded_json` makes the JSON of the recorded
packet. Same form as `tools/bds-sweep/backlog_tables.py creative`, which reads the log of a sweep.
"""

import json
import re
import sys
from pathlib import Path

capture = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
names = {row["network_id"]: row["identifier"] for row in json.loads(Path("src/items.json").read_text(encoding="utf-8"))}
# The network hash names the state of the block, as an unsigned number.
states, block = {}, None
for line in Path("output/blocks.kdl").read_text(encoding="utf-8").splitlines():
    if named := re.match(r'block "?(\S+?)"? ', line):
        block = named[1]
    elif state := re.match(r'\s+state \d+ network_hash=(\d+) properties_json="((?:[^"\\]|\\.)*)"', line):
        values = json.loads(json.loads(f'"{state[2]}"'))
        states[int(state[1])] = [
            block,
            {key: bool(v["byte"]) if "byte" in v else next(iter(v.values())) for key, v in values.items()},
        ]


def item(stack):
    assert stack["stacksize"] in (0, 1), stack
    data = stack["user_data_buffer"]
    placed = states[stack["block_runtime_id"] % 2**32] if stack["block_runtime_id"] else None
    return {
        "item": names[stack["id"]] if stack["id"] else None,
        **({"aux": stack["auxvalue"]} if stack["auxvalue"] else {}),
        **({"block": placed} if placed else {}),
        **({"user_data": data} if data.strip("0") else {}),
    }


def icon(stack):
    shown = item(stack)
    return {"icon": shown["item"], **({"icon_data": shown["user_data"]} if "user_data" in shown else {})}


groups = [
    {"category": group["creative_category"], "name": group["name"], **icon(group["group_icon_item"])}
    for group in capture["groups"]
]
items = [{"group": entry["group_index"], **item(entry["item_instance"])} for entry in capture["entries"]]
body = lambda rows: ",\n  ".join(json.dumps(row, separators=(", ", ": ")) for row in rows)
text = f'{{\n "groups": [\n  {body(groups)}\n ],\n "items": [\n  {body(items)}\n ]\n}}\n'
Path("data/measured/creative_inventory.json").write_text(text, encoding="utf-8", newline="\n")
print(f"{len(items)} items in {len(groups)} groups")
