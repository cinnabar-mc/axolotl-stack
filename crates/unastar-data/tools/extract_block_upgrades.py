"""Writes `output/block_upgrades.json`: what blocks and items of older worlds are today.

    python crates/unastar-data/tools/extract_block_upgrades.py <BedrockBlockUpgradeSchema> <BedrockItemUpgradeSchema> [<BedrockBlockPaletteArchive>]

The arguments are checkouts of the repositories of that name of https://github.com/pmmp, all
three CC0-1.0. Only the steps up to 1.26.70 are taken.

With the third one every block state of every archived palette (1.9 to 1.26.70) is taken through
the steps as `src/block_upgrade.rs` takes it, and has to end as a state of the 1.26.70 palette;
one state of each old name goes to `tests/fixtures/old_block_states.json` for the Rust test.

`output/old_block_numbers.json` is written too: what the canonical numbers of 1.26.51 are today,
for what this server saved by number then. Both palettes are protocolgen's native ones.
"""

import gzip
import json
import pathlib
import struct
import subprocess
import sys

CRATE = pathlib.Path(__file__).resolve().parents[1]
LAST_BLOCK_STEP, LAST_ITEM_STEP = 371, 301
TODAY = "1.26.70.nbt"
CURRENT_VERSION = 18168865
NATIVE = CRATE.parent / "valentine_gen/protocolgen/data/source/inputs"
# Only 1.26.60 had it, and no step says what became of it: such a block is kept as unknown.
GONE = {"minecraft:disc_press"}


class Nbt:
    """Little-endian NBT, with variable numbers (network) or fixed ones."""

    def __init__(self, data, at=0, fixed=False):
        self.data, self.at, self.fixed = data, at, fixed

    def varuint(self):
        value = shift = 0
        while True:
            byte = self.data[self.at]
            self.at += 1
            value |= (byte & 127) << shift
            shift += 7
            if byte < 128:
                return value

    def unpack(self, form):
        (value,) = struct.unpack_from(form, self.data, self.at)
        self.at += struct.calcsize(form)
        return value

    def int(self):
        if self.fixed:
            return self.unpack("<i")
        value = self.varuint()
        return (value >> 1) ^ -(value & 1)

    def text(self):
        length = self.unpack("<H") if self.fixed else self.varuint()
        self.at += length
        return self.data[self.at - length : self.at].decode()

    def value(self, tag):
        """A byte becomes a bool: every byte of a block state is 0 or 1."""
        if tag == 1:
            return as_bool(self.unpack("<B"))
        if tag == 2:
            return self.unpack("<h")
        if tag == 3:
            return self.int()
        if tag == 8:
            return self.text()
        assert tag == 10, tag
        fields = {}
        while (tag := self.unpack("<B")) != 0:
            name = self.text()
            fields[name] = self.value(tag)
        return fields

    def root(self):
        tag = self.unpack("<B")
        self.text()
        return self.value(tag)


def as_bool(byte):
    assert byte in (0, 1), byte
    return byte == 1


def value(tagged):
    ((kind, value),) = tagged.items()
    return as_bool(value) if kind == "byte" else value


def values(tagged):
    return {name: value(one) for name, one in (tagged or {}).items()}


def flattened(rule):
    return {
        "prefix": rule["prefix"],
        "property": rule["flattenedProperty"],
        "suffix": rule["suffix"],
        "values": rule.get("flattenedValueRemaps", {}),
    }


def block_step(schema):
    version = 0
    for part in ("Major", "Minor", "Patch", "Revision"):
        version = version << 8 | schema[f"maxVersion{part}"]
    renamed = schema.get("renamedProperties", {})
    remapped = schema.get("remappedPropertyValues", {})
    index = {
        name: [[value(row["old"]), value(row["new"])] for row in rows]
        for name, rows in schema.get("remappedPropertyValuesIndex", {}).items()
    }
    changed = {}
    for block in sorted({*renamed, *remapped}):
        names, tables = renamed.get(block, {}), remapped.get(block, {})
        changed[block] = {
            old: {"name": names.get(old, old), "values": index[tables[old]] if old in tables else []}
            for old in sorted({*names, *tables})
        }
    states = {}
    for block, rows in schema.get("remappedStates", {}).items():
        states[block] = []
        for row in rows:
            to = {"old": values(row["oldState"]), "new": values(row["newState"]), "copied": row.get("copiedState", [])}
            if "newName" in row:
                to["name"] = row["newName"]
            else:
                to["flattened"] = flattened(row["newFlattenedName"])
            states[block].append(to)
    return {
        "version": version,
        "renamed": schema.get("renamedIds", {}),
        "added": {block: values(rows) for block, rows in schema.get("addedProperties", {}).items()},
        "removed": schema.get("removedProperties", {}),
        "changed": changed,
        "flattened": {block: flattened(rule) for block, rule in schema.get("flattenedProperties", {}).items()},
        "states": states,
    }


def steps(folder, last, convert):
    files = sorted(folder.glob("*.json"))
    return [convert(json.loads(file.read_text("utf8"))) for file in files if int(file.name[:4]) <= last]


def data_values(file):
    """`{block: {data value: states}}` of 1.12, the last version that saved numbers."""
    nbt, table = Nbt(file.read_bytes()), {}
    for _ in range(nbt.varuint()):
        name, rows = nbt.text(), {}
        for _ in range(nbt.varuint()):
            data = nbt.varuint()
            entry = Nbt(nbt.data, nbt.at, fixed=True)
            state = entry.root()
            nbt.at = entry.at
            rows[data] = {"name": state["name"], "states": state["states"]}
            table.setdefault("version", state["version"])
            assert state["version"] == table["version"]
        table.setdefault("blocks", {})[name] = rows
    # Blocks of Education Edition, which have a number but no row. BDS reads all five as they
    # are here (tools/bds-sweep/old_chunks.py).
    for name in ("allow", "deny", "border_block", "structure_void", "camera"):
        name = f"minecraft:{name}"
        assert name not in table["blocks"]
        states = {"wall_post_bit": False} if name == "minecraft:border_block" else {}
        if states:
            states |= {f"wall_connection_type_{side}": "none" for side in ("east", "north", "south", "west")}
        table["blocks"][name] = {0: {"name": name, "states": states}}
    return table


def flat_name(rule, states):
    if rule["property"] not in states:
        return None
    old = states[rule["property"]]
    text = str(int(old)) if isinstance(old, bool) else str(old)
    return rule["prefix"] + rule["values"].get(text, text) + rule["suffix"]


def take(step, name, states):
    for row in step["states"].get(name, []):
        if all(states.get(key) == old and key in states for key, old in row["old"].items()):
            new = row.get("name") or flat_name(row["flattened"], states)
            if new is not None:
                return new, row["new"] | {key: states[key] for key in row["copied"] if key in states}
    new, out = step["renamed"].get(name, name), dict(states)
    if rule := step["flattened"].get(name):
        if (flat := flat_name(rule, states)) is not None:
            new = flat
            del out[rule["property"]]
    out = step["added"].get(name, {}) | out
    for key in step["removed"].get(name, []):
        out.pop(key, None)
    for key, change in step["changed"].get(name, {}).items():
        if key in out:
            old = out.pop(key)
            same = [after for before, after in change["values"] if before == old and type(before) is type(old)]
            out[change["name"]] = same[0] if same else old
    return new, out


def upgrade(table, name, states, version):
    """A version that several steps share says not which of them were taken, so all are."""
    for step, shared, names in with_names(table):
        if name in names and (version < step["version"] or (version == step["version"] and shared)):
            name, states = take(step, name, states)
    return name, states


def with_names(table, made={}):
    """Each step, whether another has its version, and the names it changes."""
    if id(table) not in made:
        versions = [step["version"] for step in table]
        parts = ("renamed", "added", "removed", "changed", "flattened", "states")
        made[id(table)] = [
            (step, versions.count(step["version"]) > 1, {name for part in parts for name in step[part]}) for step in table
        ]
    return made[id(table)]


def palette(file):
    data = file.read_bytes()
    nbt = Nbt(gzip.decompress(data) if data[:2] == b"\x1f\x8b" else data)
    while nbt.at < len(nbt.data):
        entry = nbt.root()
        yield entry["name"], entry.get("states", {}), entry.get("version", 0)


def main():
    blocks, items = map(pathlib.Path, sys.argv[1:3])
    commit = lambda folder: subprocess.check_output(["git", "-C", folder, "rev-parse", "HEAD"], text=True).strip()
    numbers = json.loads((blocks / "block_legacy_id_map.json").read_text("utf8"))
    data = data_values(blocks / "id_meta_to_nbt" / "1.12.0.bin")
    out = {
        "source": f"pmmp/BedrockBlockUpgradeSchema {commit(blocks)}, pmmp/BedrockItemUpgradeSchema {commit(items)} (CC0-1.0)",
        "steps": steps(blocks / "nbt_upgrade_schema", LAST_BLOCK_STEP, block_step),
        "data_values": data,
        "numbers": {str(number): name for name, number in numbers.items() if 0 <= number < 256},
        "items": steps(
            items / "id_meta_upgrade_schema",
            LAST_ITEM_STEP,
            lambda schema: {"renamed": schema.get("renamedIds", {}), "data_values": schema.get("remappedMetas", {})},
        ),
        "item_numbers": {
            str(number): name
            for name, number in json.loads((items / "item_legacy_id_map.json").read_text("utf8")).items()
        },
    }
    text = json.dumps(out, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    (CRATE / "output" / "block_upgrades.json").write_text(text + "\n", "utf8", newline="\n")
    print(f"{len(out['steps'])} block steps, {len(out['items'])} item steps, {len(text)} bytes")
    numbers_of_1_26_51(out["steps"])
    if len(sys.argv) > 3:
        check(pathlib.Path(sys.argv[3]), out["steps"], data)


def key(name, states):
    return name, tuple(sorted((k, str(type(v)), v) for k, v in states.items()))


def numbers_of_1_26_51(table):
    """Runs `[length, number today]` of numbers that stayed together, from number 0 on."""
    native = lambda version: palette(NATIVE / version / "native" / "canonical_block_states.nbt")
    today = {key(name, states): number for number, (name, states, _) in enumerate(native("1.26.70"))}
    runs = []
    for old, (name, states, version) in enumerate(native("1.26.51")):
        # As the server reads a name: one there still is stays, or a step 1.26.51 had behind
        # it would be taken again.
        new = today.get(key(name, states))
        if new is None:
            new = today[key(*upgrade(table, name, states, version))]
        if runs and sum(runs[-1]) == new:
            runs[-1][0] += 1
        else:
            runs.append([1, new])
    text = json.dumps(runs, separators=(",", ":"))
    (CRATE / "output" / "old_block_numbers.json").write_text(text + "\n", "utf8", newline="\n")
    print(f"{old + 1} numbers of 1.26.51 in {len(runs)} runs")


def check(archive, table, data):
    today = {key(name, states) for name, states, _ in palette(archive / TODAY)}
    seen, samples = 0, {}
    old = [
        (row["name"], row["states"], data["version"]) for rows in data["blocks"].values() for row in rows.values()
    ]
    for file in sorted(archive.glob("*.nbt")):
        old += palette(file)
    for name, states, version in old:
        if name in GONE:
            continue
        after = upgrade(table, name, states, version)
        assert key(*after) in today, (name, states, version, after)
        seen += 1
        if key(name, states) not in today or version != CURRENT_VERSION:
            # The last state of a name, the one with the most unlike values.
            samples[(name, version)] = [name, states, version, *after]
    newest = {}
    for (name, version), sample in samples.items():
        for age in ("first", "last"):
            kept = newest.get((name, age))
            if kept is None or (version < kept[2]) == (age == "first"):
                newest[(name, age)] = sample
    rows = sorted({json.dumps(row, sort_keys=True) for row in newest.values()})
    fixture = CRATE / "tests" / "fixtures" / "old_block_states.json"
    fixture.parent.mkdir(exist_ok=True)
    fixture.write_text("[\n" + ",\n".join(rows) + "\n]\n", "utf8", newline="\n")
    print(f"{seen} old states end in the palette of today; {len(rows)} written")


if __name__ == "__main__":
    main()
