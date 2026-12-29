"""Overworld chunks BDS generates, at chosen biomes and structures (session W2 of
docs/research/verification-backlog.md):

    overworld.py run PLACES --seed 12345 [--only TEXT]   # locate, generate, save the world
    overworld.py fixtures RUN [RUN]                      # cut the fixtures; two runs are compared
    overworld.py carved RUN -- X,Z X,Z ...               # what noise, aquifers and carvers left of some chunks

PLACES is docs/research/bedrock-overworld-places.json (`overworld_sites.py`): per
seed one place a biome and the first starts of each structure. The run asks
`/locate` for the structures from 200 blocks beside those starts, and for two
biomes from ten points; loads 5 x 5 chunks (7 x 7 at a camp, 11 x 11 at trail
ruins) with nobody online, random ticks at 0, and copies the world. The answers
of `/locate` are in RUN/sites.json.

`fixtures` writes, below `crates/unastar/tests/fixtures/`:

* `bds_1_26_51_seed_S_biomes_N.json`: the 3 x 3 chunks around each biome's place as
  `bds_1_26_51_seed_12345.json` holds them, with the biome each was saved for;
  `cave_biomes` holds the biomes of every 4 x 4 x 4 blocks (x, z, y) there;
* `bds_1_26_51_seed_S_BIOME.json`: every block of those chunks, for the biomes in WHOLE
  (the format of `region_fixture.py`, from y -64, `liquid` for the second layer);
* `bds_1_26_51_seed_S_camps.json`: the chunks a structure stands in, from `y0` on, with
  their block entities.

`carved RUN X,Z...` writes `bds_1_26_51_seed_S_carved.json`: of each chunk named what every block is (`cells`, x, z, y order: 1
bare rock, 2 air, 3 water, 4 lava, 0 anything else) and its biome up to y 59 (`biomes`, the same order). Above the topmost
sub-chunk with a block BDS saves the biomes of the one below again, so what it calculated there is not in a world.

BDS does not build the same world twice: `two_runs_differ` counts, by place, the blocks (`first | second`) that two runs
of one seed saved differently (glow lichen, sculk, moss, cave vines, dripstone, coral, now and then cinnabar and sulfur).
"""

from __future__ import annotations

import argparse
import base64
import collections
import json
import re
import struct
import sys
import time
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dimensions  # noqa: E402
import saved_world  # noqa: E402
import subchunk_fixture  # noqa: E402

FIXTURES = Path(__file__).resolve().parents[2] / 'crates' / 'unastar' / 'tests' / 'fixtures'
WHOLE = ('minecraft:dappled_forest', 'minecraft:sulfur_caves')
CAVES = ('minecraft:lush_caves', 'minecraft:dripstone_caves', 'minecraft:deep_dark', 'minecraft:sulfur_caves')
FROM = [(0, 0), (900, 0), (-900, 0), (0, 900), (0, -900), (2500, 2500), (-2500, 2500), (2500, -2500), (-2500, -2500), (5000, 0)]
MIN_Y, HEIGHT = -64, 384
# What noise, surface rules and ore veins make (`is_terrain_block` of examples/bds_worldgen_reference.rs).
TERRAIN = {f'minecraft:{name}' for name in (
    'stone deepslate dirt coarse_dirt grass_block podzol mycelium sand red_sand sandstone red_sandstone gravel terracotta snow ice packed_ice '
    'powder_snow calcite mud bedrock tuff granite raw_iron_block raw_copper_block iron_ore copper_ore deepslate_iron_ore deepslate_copper_ore').split()}


def around(x: int, z: int, radius: int) -> tuple[int, int, int, int]:
    return (x >> 4) - radius, (z >> 4) - radius, (x >> 4) + radius, (z >> 4) + radius


def generate(s: dimensions.Session, areas: list[tuple[int, int, int, int]]) -> None:
    """Ten areas at a time (at most 100 chunks each); a chunk is saved for certain only once a block in it changed."""
    parts = []
    for x0, z0, x1, z1 in areas:
        deep = 100 // (x1 - x0 + 1)
        parts += [(x0, z, x1, min(z + deep - 1, z1)) for z in range(z0, z1 + 1, deep)]
    for first in range(0, len(parts), 10):
        batch = parts[first:first + 10]
        for area in batch:
            s.load_chunks('overworld', *area)
        for x0, z0, x1, z1 in batch:
            s.await_loaded('overworld', [(x * 16, z * 16) for x in range(x0, x1 + 1) for z in range(z0, z1 + 1)], 400)
        time.sleep(4)
        for x0, z0, x1, z1 in batch:
            s.cmd(*(f'fill {x0 * 16} 319 {z0 * 16} {x1 * 16 + 15} 319 {z1 * 16 + 15} {name}' for name in ('glass', 'air')))
        s.await_loaded('overworld', [(batch[0][0] * 16, batch[0][1] * 16)])
        s.cmd('tickingarea remove_all')
        time.sleep(2)
        print(f'{min(first + 10, len(parts))} of {len(parts)} areas', flush=True)


def run(args: argparse.Namespace) -> None:
    places = json.loads(args.places.read_text(encoding='utf-8'))[str(args.seed)]
    wanted = lambda name: not args.only or re.search(args.only, name)
    with dimensions.Session(f'overworld-{args.seed}', None, snapshot=True, level_type='DEFAULT', level_seed=args.seed) as s:
        s.cmd(*dimensions.QUIET, 'gamerule dofiretick false', 'gamerule dodaylightcycle false', 'gamerule doweathercycle false')
        sites = {'seed': args.seed, 'biomes': {name: place for name, place in places['biomes'].items() if wanted(name)}, 'structures': {}, 'answers': []}

        # BDS prints its banner after it says that it started; an answer has to name what was asked.
        time.sleep(5)

        def ask(line: str) -> str:
            text = s.ask(line, rf"nearest {re.escape(line.split()[-1])} is|ould not find|Syntax error", 120).string.strip()
            text = re.sub(r'^\[[^\]]*\]\s*', '', text)
            sites['answers'].append([line, text])
            return text

        for name, starts in places['structures'].items():
            if not wanted(name):
                continue
            start = starts[0]
            text = ask(f"execute positioned {start['x'] + 200} 64 {start['z']} run locate structure {name}")
            if at := re.search(r'at block (-?\d+), \S+, (-?\d+)', text):
                sites['structures'][name] = {'x': int(at[1]), 'z': int(at[2]), 'predicted': starts}
        for name in ('minecraft:deep_warm_ocean', *WHOLE):
            if wanted(name):
                for x, z in FROM:
                    ask(f'execute positioned {x} 64 {z} run locate biome {name}')
        (s.out / 'sites.json').write_text(json.dumps(sites, indent=1), encoding='utf-8')
        areas = [around(place['x'], place['z'], 2) for name, place in sorted(sites['biomes'].items(), key=lambda item: item[0] not in WHOLE)]
        areas += [around(place['x'], place['z'], 5 if 'trail_ruins' in name else 3) for name, place in sites['structures'].items()]
        generate(s, areas)
        time.sleep(20)


class Column:
    """The blocks and biomes of a saved chunk."""

    def __init__(self, world: saved_world.SavedWorld, cx: int, cz: int):
        self.world, self.cx, self.cz = world, cx, cz
        self.layers = [world.layers(0, cx, cz, cy) for cy in range(-4, 20)]
        self.biomes = world.biomes(0, cx, cz)
        self.finalized = world.record(0, cx, cz, 0x36)

    def block(self, x: int, y: int, z: int, layer: int = 0) -> tuple:
        layers = self.layers[(y - MIN_Y) >> 4]
        if layer >= len(layers):
            return saved_world.AIR
        palette, indices = layers[layer]
        return palette[indices[x << 8 | z << 4 | (y & 15)]]

    def biome(self, x: int, y: int, z: int) -> int:
        return self.biomes[min((y - MIN_Y) >> 4, len(self.biomes) - 1)][x << 8 | z << 4 | (y & 15)]

    def summary(self, palette: dict[str, int]) -> dict:
        """The record of `bds_1_26_51_seed_12345.json`: z before x, heights as y."""
        surface, terrain, blocks, biomes = [], [], [], []
        counts: collections.Counter = collections.Counter()
        for layers in self.layers:
            if layers:
                names, indices = layers[0]
                for index, number in collections.Counter(indices).items():
                    counts[names[index][0]] += number
        for z in range(16):
            for x in range(16):
                top = next((y for y in range(319, -65, -1) if self.block(x, y, z)[0] != 'minecraft:air'), MIN_Y)
                ground = next((y for y in range(top, -65, -1) if (name := self.block(x, y, z)[0]) in TERRAIN or name.endswith('_terracotta')), MIN_Y - 1)
                surface.append(top)
                terrain.append(ground)
                blocks.append(palette.setdefault(self.block(x, top, z)[0], len(palette)))
                biomes.append(self.biome(x, top, z))
        counts.pop('minecraft:air', None)
        return {'x': self.cx, 'z': self.cz, 'finalized': struct.unpack('<i', self.finalized)[0] if self.finalized else 0,
                'surface': surface, 'terrain': terrain, 'surface_block': blocks, 'surface_biome': biomes, 'histogram': dict(sorted(counts.items()))}

    def cells(self, palette: dict[str, int], y0: int, y1: int, layer: int = 0) -> list[int]:
        return [palette.setdefault(subchunk_fixture.cell(self.block(x, y, z, layer)), len(palette)) for x in range(16) for z in range(16) for y in range(y0, y1)]


def packed(cells: list[int]) -> str:
    return base64.b64encode(zlib.compress(b''.join(cell.to_bytes(2, 'little') for cell in cells), 9)).decode()


def write(name: str, head: dict, lists: dict[str, list]) -> None:
    text = '{\n' + ',\n'.join([f'{json.dumps(key)}: {json.dumps(value)}' for key, value in head.items()] + [
        f'{json.dumps(key)}: [\n' + ',\n'.join(json.dumps(row, separators=(',', ':')) for row in rows) + '\n]' for key, rows in lists.items()]) + '\n}\n'
    (FIXTURES / name).write_text(text, encoding='utf-8', newline='\n')
    print(name, {key: len(rows) for key, rows in lists.items()}, len(text) // 1024, 'KB')


def whole(columns: list[Column], palette: dict[str, int], y0: int, y1: int) -> list[dict]:
    out = []
    for column in columns:
        row = {'x': column.cx, 'z': column.cz, 'blocks': packed(column.cells(palette, y0, y1))}
        liquid = column.cells(palette, y0, y1, 1)
        if any(cell != palette[subchunk_fixture.cell(saved_world.AIR)] for cell in liquid):
            row['liquid'] = packed(liquid)
        if entities := [entity for entity in column.world.block_actors(0, column.cx, column.cz) if y0 <= entity['y'] < y1]:
            row['block_entities'] = sorted(entities, key=lambda entity: (entity['x'], entity['y'], entity['z']))
        out.append(row)
    return out


def square(world: saved_world.SavedWorld, x: int, z: int, radius: int) -> list[Column]:
    x0, z0, x1, z1 = around(x, z, radius)
    return [Column(world, cx, cz) for cx in range(x0, x1 + 1) for cz in range(z0, z1 + 1)]


def differing(runs: list[Path], places: list[tuple[str, int, int, int]]) -> dict[str, dict]:
    """How many blocks of the kept chunks two runs saved differently, by place and pair of blocks."""
    out = {}
    one, two = (saved_world.SavedWorld(path / 'world') for path in runs)
    for name, x, z, radius in places:
        found = collections.Counter()
        for a, b in zip(square(one, x, z, radius), square(two, x, z, radius)):
            for cy, (first, second) in enumerate(zip(a.layers, b.layers)):
                if first == second or not first or not second:
                    found['a sub-chunk only one has'] += bool(first) != bool(second)
                    continue
                for i in range(4096):
                    p, q = first[0][0][first[0][1][i]], second[0][0][second[0][1][i]]
                    if p != q:
                        found[f'{p[0]} | {q[0]}'.replace('minecraft:', '')] += 1
        found = +found
        if found:
            out[name] = dict(found.most_common())
    return out


def fixtures(args: argparse.Namespace) -> None:
    sites = json.loads((args.runs[0] / 'sites.json').read_text(encoding='utf-8'))
    if args.biomes_only:
        sites['structures'] = {}
    if args.structures_only:
        sites['biomes'] = {}
    seed, world = sites['seed'], saved_world.SavedWorld(args.runs[0] / 'world')
    head = {'source': 'BDS 1.26.51, tools/bds-sweep/overworld.py', 'seed': seed}
    vary: dict[str, dict] = {}
    if len(args.runs) > 1:
        vary = differing(args.runs, [(name, p['x'], p['z'], 1) for name, p in sites['biomes'].items()] + [(name, p['x'], p['z'], 2) for name, p in sites['structures'].items()])
    groups = sorted(sites['biomes'])
    size = 28
    for number, first in enumerate(range(0, len(groups), size), 1):
        palette: dict[str, int] = {}
        chunks, caves = [], []
        for name in groups[first:first + size]:
            place = sites['biomes'][name]
            for column in square(world, place['x'], place['z'], 1):
                chunks.append({'for': name, **column.summary(palette)})
                if name in CAVES:
                    ids = [column.biome(x, y, z) for x in range(2, 16, 4) for z in range(2, 16, 4) for y in range(MIN_Y + 2, MIN_Y + HEIGHT, 4)]
                    caves.append({'x': column.cx, 'z': column.cz, 'ids': base64.b64encode(zlib.compress(bytes(ids), 9)).decode()})
        write(f'bds_1_26_51_seed_{seed}_biomes_{number}.json', {**head, 'palette': list(palette), 'two_runs_differ': {name: vary[name] for name in groups[first:first + size] if name in vary}}, {'chunks': chunks, 'cave_biomes': caves})
    air = subchunk_fixture.cell(saved_world.AIR)
    for name in WHOLE:
        if place := sites['biomes'].get(name):
            palette = {air: 0}
            rows = whole(square(world, place['x'], place['z'], 1), palette, MIN_Y, MIN_Y + HEIGHT)
            write(f"bds_1_26_51_seed_{seed}_{name.removeprefix('minecraft:')}.json",
                  {**head, 'dimension': 'overworld', 'y0': MIN_Y, 'height': HEIGHT, 'wide': True, 'two_runs_differ': vary.get(name, {}), 'palette': list(palette)}, {'chunks': rows})
    palette, camps = {air: 0}, []
    for name, place in sites['structures'].items():
        ruins = 'trail_ruins' in name
        columns = square(world, place['x'], place['z'], 4 if ruins else 2)
        middle = columns[len(columns) // 2].summary({})['terrain']
        low, high = min(middle), max(middle)
        y0, y1 = (low - 32, high + 8) if ruins else (low - 8, high + 24)
        rows = [row for row in whole(columns, palette, y0, y1)]
        camps.append({'structure': name, 'at': [place['x'], place['z']], 'predicted': place['predicted'][0], 'y0': y0, 'height': y1 - y0, 'chunks': rows})
    if camps:
        write(f'bds_1_26_51_seed_{seed}_camps.json', {**head, 'wide': True, 'two_runs_differ': {name: vary[name] for name in sites['structures'] if name in vary}, 'palette': list(palette), 'locate': sites['answers']}, {'structures': camps})


ROCK = ('stone', 'deepslate', 'granite', 'diorite', 'andesite', 'tuff')
CELLS = {**{f'minecraft:{name}': 1 for name in ROCK}, 'minecraft:air': 2, 'minecraft:water': 3, 'minecraft:lava': 4}
BIOMES_TO = 60


def carved(args: argparse.Namespace) -> None:
    seed = json.loads((args.run / 'sites.json').read_text(encoding='utf-8'))['seed']
    world, chunks = saved_world.SavedWorld(args.run / 'world'), []

    def packed(values: bytes) -> str:
        return base64.b64encode(zlib.compress(values, 9)).decode()

    for place in args.chunks:
        cx, cz = map(int, place.split(','))
        cells = bytearray([2]) * (256 * HEIGHT)
        for cy in range(HEIGHT // 16):
            layers = world.layers(0, cx, cz, cy + (MIN_Y >> 4))
            if not layers:
                continue
            palette, indices = layers[0]
            kinds = [CELLS.get(block[0], 0) for block in palette]
            for i, index in enumerate(indices):
                cells[(i >> 4) * HEIGHT + cy * 16 + (i & 15)] = kinds[index]
        sections = world.biomes(0, cx, cz)
        biomes = [sections[y >> 4][column << 4 | y & 15] for column in range(256) for y in range(BIOMES_TO - MIN_Y)]
        chunks.append({'x': cx, 'z': cz, 'cells': packed(bytes(cells)), 'biomes': packed(bytes(biomes))})
    head = {'source': 'BDS 1.26.51, tools/bds-sweep/overworld.py carved', 'seed': seed, 'y0': MIN_Y, 'height': HEIGHT, 'biomes_to': BIOMES_TO}
    write(f'bds_1_26_51_seed_{seed}_carved.json', head, {'chunks': chunks})


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest='action', required=True)
    p = sub.add_parser('run')
    p.add_argument('places', type=Path)
    p.add_argument('--seed', type=int, required=True)
    p.add_argument('--only', default='', help='a regular expression for the names')
    p.set_defaults(do=run)
    p = sub.add_parser('fixtures')
    p.add_argument('runs', type=Path, nargs='+')
    p.add_argument('--biomes-only', action='store_true')
    p.add_argument('--structures-only', action='store_true')
    p.set_defaults(do=fixtures)
    p = sub.add_parser('carved')
    p.add_argument('run', type=Path)
    p.add_argument('chunks', nargs='+', metavar='X,Z')
    p.set_defaults(do=carved)
    args = parser.parse_args()
    args.do(args)
    return 0


if __name__ == '__main__':
    sys.exit(main())
