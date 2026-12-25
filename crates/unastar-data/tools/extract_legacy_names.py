"""Write output/legacy_names.json: what the names and data values from before
the block and item flattening stand for today.

Usage: python tools/extract_legacy_names.py
Run from crates/unastar-data, with the submodule
crates/valentine_gen/bedrock-data checked out with its history.

Sources, all CC0 dumps of BDS by pmmp/BedrockData:

- r12_to_current_block_map.bin, one revision per game version from 1.16.0 to
  1.21.60: every block name and data value of 1.12 and the block and states BDS
  turned it into. Two versions joined on the 1.12 name and data value say what
  a name with its old states became. For each old name the last version that
  still had it is used, so its states are spelled as they last were.
- r16_to_current_item_map.json: item names and data values and their items now.

Names come from the captured command enums (output/available_commands.json):
every `Block` value that is no block of the native palette, every `Item` value
with an older name or a data value. The tool stops when a name is left over,
when a target is no block or item of 1.26.51, and when the measured tables
(data/measured/give_items.json, recipe_legacy_identities.json) disagree.
"""

import json
from pathlib import Path
import re
import struct
import subprocess

SUBMODULE = Path("../valentine_gen/bedrock-data")
BLOCK_MAP = "r12_to_current_block_map.bin"
ITEM_MAP = "r16_to_current_item_map.json"
OUTPUT = Path("output/legacy_names.json")
# Named after a rule the sources show 21 times over; the disc is newer than
# the item map.
NEWER_ITEMS = {"record_bounce": "music_disc_bounce"}
BYTE, INT, STRING, COMPOUND = 1, 3, 8, 10


def git(*args):
    return subprocess.run(
        ["git", "-C", str(SUBMODULE), *args], capture_output=True, check=True
    ).stdout


class Reader:
    """Network little-endian NBT, as far as block states use it."""

    def __init__(self, data):
        self.data, self.at = data, 0

    def take(self, count):
        self.at += count
        return self.data[self.at - count : self.at]

    def varint(self):
        value = shift = 0
        while True:
            byte = self.take(1)[0]
            value |= (byte & 0x7F) << shift
            shift += 7
            if byte < 0x80:
                return value

    def string(self):
        return self.take(self.varint()).decode()

    def tag(self, kind):
        if kind == BYTE:
            return bool(self.take(1)[0])
        if kind == INT:
            value = self.varint()
            return (value >> 1) ^ -(value & 1)
        if kind == STRING:
            return self.string()
        assert kind == COMPOUND, f"tag {kind}"
        compound = {}
        while (kind := self.take(1)[0]) != 0:
            name = self.string()
            compound[name] = self.tag(kind)
        return compound


def short(name):
    return name.removeprefix("minecraft:")


def block_map(revision):
    """(1.12 name, data value) -> (name, states) in this version."""
    reader, rows = Reader(git("show", f"{revision}:{BLOCK_MAP}")), {}
    while reader.at < len(reader.data):
        name = short(reader.string())
        data = struct.unpack("<H", reader.take(2))[0]
        kind = reader.take(1)[0]
        reader.string()
        state = reader.tag(kind)
        rows[name, data] = (short(state["name"]), state["states"])
    return rows


def palette():
    """Block name -> its states ({property: value}) from the native palette."""
    blocks, name = {}, None
    for line in Path("output/blocks.kdl").read_text(encoding="utf-8").splitlines():
        if match := re.match(r"block minecraft:(\S+) ", line):
            name = match[1]
            blocks[name] = []
        elif match := re.match(r'\s+state \d+ .*?properties_json="(.*?)" meas', line):
            properties = json.loads(match[1].replace('\\"', '"'))
            blocks[name].append(
                {
                    key: bool(value["byte"]) if "byte" in value else [*value.values()][0]
                    for key, value in properties.items()
                }
            )
    return blocks


def same(a, b):
    return type(a) is type(b) and a == b


def main():
    enums = json.loads(Path("output/available_commands.json").read_text(encoding="utf-8"))
    enums = {e["name"]: {short(v) for v in e["values"]} for e in enums["enums"]}
    blocks = palette()
    history = git("log", "--format=%h %s", "--", BLOCK_MAP).decode().splitlines()
    revisions = [line.split(" ")[0] for line in history if "Updated from 1." in line]
    maps = {revision: block_map(revision) for revision in revisions}
    newest = maps[revisions[0]]

    items = json.loads((SUBMODULE / ITEM_MAP).read_text(encoding="utf-8"))
    renamed_items = {short(k).lower(): short(v) for k, v in items["simple"].items()}
    renamed_items |= NEWER_ITEMS
    data_items = {
        short(name): {int(data): short(item) for data, item in values.items()}
        for name, values in items["complex"].items()
    }

    native = {
        short(i["identifier"]) for i in json.loads(Path("src/items.json").read_text("utf-8"))
    }
    # A data value the item map skips is the item of what the block became.
    for (name, data), (block, _) in newest.items():
        values = data_items.get(name, {})
        if data not in values and data < max(values, default=0) and block != name:
            assert block in native, (name, data, block)
            values[data] = block

    # Only for names no source has: a spelling without underscores.
    unspaced = {name.replace("_", ""): name for name in blocks}
    legacy = sorted(enums["Block"] - set(blocks))
    rows, renamed = {}, {}
    for name in legacy:
        for revision in revisions:
            found = [
                (key, states)
                for key, (block, states) in maps[revision].items()
                if block == name
            ]
            if found:
                break
        else:
            renamed[name] = renamed_items.get(name) or unspaced[name]
            continue
        # The lowest data value first: it is what the bare name means.
        variants = []
        for key, old in sorted(found, key=lambda row: (row[0][1], row[0][0])):
            block, states = newest[key]
            if all(variant["old"] != old for variant in variants):
                variants.append({"old": old, "block": block, "states": states})
        rows[name] = variants
    # The light block's data value is its level; the 1.12 map has only two.
    level = "block_light_level"
    assert all(v["block"] == f"light_block_{v['old'][level]}" for v in rows["light_block"])
    rows["light_block"] = [
        {"old": {level: data}, "block": block, "states": {}}
        for data, block in sorted(data_items["light_block"].items())
    ]

    given = json.loads(
        Path("data/measured/give_items.json").read_text(encoding="utf-8")
    )["given"]
    for name, target in renamed.items():
        assert target in blocks or target in rows, (name, target)
        assert f"minecraft:{name}" not in given, name
    for name, variants in rows.items():
        keys = set(variants[0]["old"])
        for variant in variants:
            assert set(variant["old"]) == keys, name
            assert any(
                all(same(state.get(k), v) for k, v in variant["states"].items())
                for state in blocks[variant["block"]]
            ), (name, variant)
        # Every combination of the old values is a variant.
        count = 1
        for key in keys:
            count *= len({variant["old"][key] for variant in variants})
        assert count == len(variants), (name, count, len(variants))
        measured = given.get(f"minecraft:{name}")
        assert measured is None or short(measured["item"]) == variants[0]["block"], name

    renamed_items = {k: v for k, v in renamed_items.items() if k in enums["Item"]}
    assert enums["Item"] <= native | set(renamed_items) | set(data_items)
    assert set(renamed_items.values()) <= native
    for name, values in data_items.items():
        assert set(values.values()) <= native, name
        measured = given.get(f"minecraft:{name}")
        assert measured is None or short(measured["item"]) == values.get(0, name), name
    recipes = json.loads(
        Path("data/measured/recipe_legacy_identities.json").read_text(encoding="utf-8")
    )
    compared = 0
    for name, identity in [*recipes["inputs"].items(), *recipes["outputs"].items()]:
        base, _, data = short(name).partition(":")
        if data.isdigit() and int(data) in data_items.get(base, {}):
            assert short(identity["name"]) == data_items[base][int(data)], name
            compared += 1
    assert compared > 80

    def table(entries):
        lines = [
            f"  {json.dumps(key)}: {json.dumps(value, separators=(',', ':'))}"
            for key, value in sorted(entries.items())
        ]
        return "{\n" + ",\n".join(lines) + "\n }"

    note = (
        "Generated by tools/extract_legacy_names.py; do not edit. blocks: old name to its "
        "variants, the bare name's first; renamed_*: old name to the name with the same "
        "states or data values; items: name and data value to the item."
    )
    source = {
        "repository": "https://github.com/pmmp/BedrockData",
        "revision": git("rev-parse", "HEAD").decode().strip(),
        "files": [BLOCK_MAP, ITEM_MAP],
    }
    with OUTPUT.open("w", encoding="utf-8", newline="\n") as out:
        out.write("{\n")
        out.write(f' "//": {json.dumps(note)},\n "source": {json.dumps(source)},\n')
        out.write(f' "renamed_blocks": {table(renamed)},\n')
        out.write(f' "blocks": {table(rows)},\n')
        out.write(f' "renamed_items": {table(renamed_items)},\n')
        out.write(f' "items": {table(data_items)}\n}}\n')
    print(len(rows), "blocks,", len(renamed), "renamed,", len(data_items), "items")


if __name__ == "__main__":
    main()
