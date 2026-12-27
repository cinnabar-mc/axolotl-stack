#!/usr/bin/env python3
"""Where each Overworld biome and jigsaw structure of a seed is, from the committed climate
data alone, for a BDS session that saves one natural place of each:

    overworld_sites.py SEED [SEED ...] --out FILE [--radius BLOCKS] [--packs BDS/behavior_packs]

The climate is `worldgen_data`'s noise router, the points are Java's with the ones BDS has
beyond them (`java_data/biome_parameters_overworld*.json`). Of 22 chunks BDS saved at seed
12345 it gives 96.5 % of all quarter positions their biome; the rest lie on borders, which
BDS makes ragged. All seven places `/locate biome` named at that seed have the biome.

`--packs` adds the starts of `worldgen/structure_sets`: one per grid cell, drawn from Java's
48-bit random as in all 32 places `/locate` named at seeds 12345 and 1. Where a biome suits
several camps the start may hold another of them. Needs numpy.
"""

import argparse
import hashlib
import json
import os
import re
import struct
from pathlib import Path

import numpy as np

NOISE = Path(__file__).resolve().parents[2] / 'crates/unastar_noise'
DATA = Path(os.environ['UNASTAR_JAVA_DATA_DIR'])
WORLDGEN, JAVA_DATA = DATA / 'worldgen_data', DATA / 'java_data'
IDS = NOISE.parent / 'valentine_gen/protocolgen/data/source/inputs/1.26.51/native/biome_id_map.json'
CAVES = ('minecraft:sulfur_caves', 'minecraft:dripstone_caves', 'minecraft:lush_caves', 'minecraft:deep_dark')
MASK = (1 << 64) - 1


def rotate(x, k):
    return ((x << k) | (x >> (64 - k))) & MASK


def stafford(z):
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
    return z ^ (z >> 31)


class Xoroshiro:
    def __init__(self, low, high):
        self.low, self.high = (low, high) if low | high else (0x9E3779B97F4A7C15, 0x6A09E667F3BCC909)

    @classmethod
    def seeded(cls, seed):
        low = (seed & MASK) ^ 0x6A09E667F3BCC909
        return cls(stafford(low), stafford((low + 0x9E3779B97F4A7C15) & MASK))

    def long(self):
        low, high = self.low, self.high
        out = (rotate((low + high) & MASK, 17) + low) & MASK
        high ^= low
        self.low = rotate(low, 49) ^ high ^ ((high << 21) & MASK)
        self.high = rotate(high, 28)
        return out

    def below(self, bound):
        product = (self.long() & 0xFFFFFFFF) * bound
        if (product & 0xFFFFFFFF) < bound:
            while (product & 0xFFFFFFFF) < (2**32 - bound) % bound:
                product = (self.long() & 0xFFFFFFFF) * bound
        return product >> 32

    def double(self):
        return (self.long() >> 11) * 2.0**-53

    def fork(self):
        """What makes a random from a name."""
        low, high = self.long(), self.long()

        def named(name):
            a, b = struct.unpack('>QQ', hashlib.md5(name.encode()).digest())
            return Xoroshiro(a ^ low, b ^ high)
        return named


GRADIENTS = np.array([
    [1, 1, 0], [-1, 1, 0], [1, -1, 0], [-1, -1, 0], [1, 0, 1], [-1, 0, 1], [1, 0, -1], [-1, 0, -1],
    [0, 1, 1], [0, -1, 1], [0, 1, -1], [0, -1, -1], [1, 1, 0], [0, -1, 1], [-1, 1, 0], [0, -1, -1]], float)


def lerp(t, a, b):
    return a + t * (b - a)


class Improved:
    def __init__(self, random):
        self.offsets = [random.double() * 256 for _ in range(3)]
        table = list(range(256))
        for i in range(256):
            j = i + random.below(256 - i)
            table[i], table[j] = table[j], table[i]
        self.table = np.array(table)

    def __call__(self, *at):
        at = [value + offset for value, offset in zip(at, self.offsets)]
        cell = [np.floor(value) for value in at]
        near = [value - floor for value, floor in zip(at, cell)]
        i, j, k = (floor.astype(np.int64) for floor in cell)
        fade = [v * v * v * (v * (v * 6 - 15) + 10) for v in near]

        def corner(dx, dy, dz):
            pick = self.table
            slope = GRADIENTS[pick[pick[pick[i + dx & 255] + j + dy & 255] + k + dz & 255] & 15]
            return sum(slope[..., axis] * (near[axis] - d) for axis, d in enumerate((dx, dy, dz)))
        sides = [lerp(fade[1], *(lerp(fade[0], corner(0, y, z), corner(1, y, z)) for y in (0, 1))) for z in (0, 1)]
        return lerp(fade[2], *sides)


class Octaves:
    def __init__(self, random, first, amplitudes):
        named, count = random.fork(), len(amplitudes)
        self.layers = [(2.0**(first + i), amplitude * 2.0**(count - 1 - i) / (2.0**count - 1), Improved(named(f'octave_{first + i}')))
                       for i, amplitude in enumerate(amplitudes) if amplitude]

    def __call__(self, *at):
        def wrap(value):
            return value - np.floor(value / 2**25 + 0.5) * 2**25
        return sum(factor * noise(*(wrap(value * scale) for value in at)) for scale, factor, noise in self.layers)


class Normal:
    def __init__(self, random, first, amplitudes):
        self.pair = [Octaves(random, first, amplitudes) for _ in range(2)]
        used = [i for i, amplitude in enumerate(amplitudes) if amplitude]
        self.factor = (1 / 6) / (0.1 * (1 + 1 / (used[-1] - used[0] + 1)))

    def __call__(self, *at):
        return (self.pair[0](*at) + self.pair[1](*(value * 1.0181268882175227 for value in at))) * self.factor


class Climate:
    """Temperature, humidity, continentalness, erosion, depth and weirdness of places, times 10,000."""

    AXES = ('temperature', 'vegetation', 'continents', 'erosion', 'depth', 'ridges')

    def __init__(self, seed):
        self.named, self.noises, self.functions = Xoroshiro.seeded(seed).fork(), {}, {}
        self.router = json.loads((WORLDGEN / 'noise_settings/overworld.json').read_text('utf-8'))['noise_router']

    def __call__(self, x, y, z):
        at, seen = [np.asarray(value, float) for value in (x, y, z)], {}
        values = [np.broadcast_to(self.value(self.router[axis], at, seen), at[0].shape) for axis in self.AXES]
        return np.trunc(np.stack(values, -1).astype(np.float32) * np.float32(10000)).astype(np.int64)

    def noise(self, name, *at):
        if name not in self.noises:
            data = json.loads((WORLDGEN / f'noise/{name.removeprefix("minecraft:")}.json').read_text('utf-8'))
            self.noises[name] = Normal(self.named(name), data['firstOctave'], data['amplitudes'])
        return self.noises[name](*at)

    def value(self, function, at, seen):
        if isinstance(function, (int, float)):
            return function
        if isinstance(function, str):
            if function not in self.functions:
                path = WORLDGEN / f'density_function/{function.removeprefix("minecraft:")}.json'
                self.functions[function] = json.loads(path.read_text('utf-8'))
            if function not in seen:
                seen[function] = self.value(self.functions[function], at, seen)
            return seen[function]
        x, y, z = at

        def part(key):
            return self.value(function[key], at, seen)
        match function['type'].removeprefix('minecraft:'):
            case 'flat_cache' | 'cache_2d' | 'cache_once' | 'interpolated' | 'blend_density':
                return part('argument')
            case 'shift_a':
                return self.noise(function['argument'], x / 4, 0 * x, z / 4) * 4
            case 'shift_b':
                return self.noise(function['argument'], z / 4, x / 4, 0 * x) * 4
            case 'shifted_noise':
                flat, high = function['xz_scale'], function['y_scale']
                return self.noise(function['noise'], x * flat + part('shift_x'), y * high + part('shift_y'), z * flat + part('shift_z'))
            case 'add':
                return part('argument1') + part('argument2')
            case 'mul':
                return part('argument1') * part('argument2')
            case 'abs':
                return np.abs(part('argument'))
            case 'blend_offset':
                return 0.0
            case 'blend_alpha':
                return 1.0
            case 'y_clamped_gradient':
                low, high = function['from_y'], function['to_y']
                return lerp(np.clip((y - low) / (high - low), 0, 1), function['from_value'], function['to_value'])
            case 'spline':
                return self.spline(function['spline'], at, seen)
            case other:
                raise ValueError(f'density function {other} is not known here')

    def spline(self, spline, at, seen):
        shape = at[0].shape
        if isinstance(spline, (int, float)):
            return np.full(shape, float(spline))
        where = np.broadcast_to(self.value(spline['coordinate'], at, seen), shape)
        points = spline['points']
        places, slopes = [p['location'] for p in points], [p['derivative'] for p in points]
        values = [self.spline(p['value'], at, seen) for p in points]
        before, out = np.searchsorted(places, where, side='right') - 1, np.zeros(shape)
        for i in np.unique(before):
            here = before == i
            if i in (-1, len(points) - 1):
                end = max(i, 0)
                out[here] = values[end][here] + slopes[end] * (where[here] - places[end])
                continue
            width = places[i + 1] - places[i]
            t, a, b = (where[here] - places[i]) / width, values[i][here], values[i + 1][here]
            bend = lerp(t, slopes[i] * width - (b - a), (b - a) - slopes[i + 1] * width)
            out[here] = lerp(t, a, b) + t * (1 - t) * bend
        return out


class Points:
    """The biome of a climate: the nearest of the parameter boxes."""

    def __init__(self):
        rows = {}
        for name in ('biome_parameters_overworld.json', 'biome_parameters_overworld_bedrock.json'):
            data = json.loads((JAVA_DATA / name).read_text('utf-8'))
            rows |= {tuple(map(float, row[1:])): data['biomes'][row[0]] for row in data['points']}
        java_ids = json.loads((NOISE / 'java_data/bedrock_biomes.json').read_text('utf-8'))
        bedrock = {number: name for name, number in json.loads(IDS.read_text('utf-8')).items()}
        names = [bedrock[java_ids[name]] for name in rows.values()]
        self.names = sorted(set(names))
        self.biome = np.array([self.names.index(name) for name in names])
        box = np.trunc(np.array(list(rows), np.float32) * np.float32(10000))
        self.low, self.high, self.offset = box[:, 0:12:2], box[:, 1:12:2], box[:, 12] ** 2
        self.cuts = [np.unique(np.concatenate([self.low[:, i], self.high[:, i] + 1])) for i in range(6)]

    def nearest(self, climates):
        climates = climates.reshape(-1, 6).astype(np.float32)
        out = np.zeros(len(climates), int)
        for at in range(0, len(climates), 512):
            some = climates[at:at + 512, None]
            away = np.maximum(np.maximum(self.low - some, some - self.high), 0)
            out[at:at + 512] = self.biome[((away * away).sum(-1) + self.offset).argmin(1)]
        return out

    def surface(self, climates):
        """At depth 0 every climate lies in a box, so equal bins have equal biomes."""
        climates = climates.reshape(-1, 6).copy()
        climates[:, 4] = 0
        bins = np.stack([np.searchsorted(cut, climates[:, i], side='right') for i, cut in enumerate(self.cuts)], -1)
        _, first, back = np.unique(bins, axis=0, return_index=True, return_inverse=True)
        return self.nearest(climates[first])[back.ravel()]


def place(names, biomes, x, y, z, wanted):
    """Per wanted biome the place nearest to (0, 0) with the same biome all around, or
    without that (`wide` false) the nearest at all."""
    out = {}
    around = np.ones(biomes.shape, bool)
    for shift in ((1, 0), (-1, 0), (0, 1), (0, -1)):
        around &= np.roll(biomes, shift, (0, 1)) == biomes
    around[[0, -1]] = around[:, [0, -1]] = False
    for name in wanted:
        here = biomes == names.index(name)
        if not here.any():
            continue
        wide = bool((here & around).any())
        at = np.where(here & around if wide else here, np.hypot(x, z), np.inf).argmin()
        out[name] = {'x': int(x.flat[at]), 'y': int(y.flat[at]), 'z': int(z.flat[at]), 'wide': wide}
    return out


def sites(seed, points, radius):
    climate = Climate(seed)
    axis = np.arange(-radius, radius, 32) + 8
    x, z = np.meshgrid(axis, axis, indexing='ij')
    y = np.full(x.shape, 64)
    out = place(points.names, points.surface(climate(x, y, z)).reshape(x.shape), x, y, z,
                [name for name in points.names if name not in CAVES])
    axis = np.arange(-2400, 2400, 80) + 8
    x, z, y = np.meshgrid(axis, axis, (-48, -16, 16, 40), indexing='ij')
    return out | place(points.names, points.nearest(climate(x, y, z)).reshape(x.shape), x, y, z, CAVES)


def pack_files(packs, family):
    """The JSON files of a family; a later pack's replace an earlier one's."""
    out = {}
    version = lambda path: tuple(map(int, re.findall(r'\d+', path.name)))  # noqa: E731
    for pack in sorted(packs.glob('vanilla*'), key=version):
        archive = pack / '__brarchive' / f'{family}.brarchive'
        if not archive.exists():
            continue
        data = archive.read_bytes()
        count = struct.unpack_from('<I', data, 8)[0]
        for at in range(16, 16 + count * 256, 256):
            name = data[at + 1:at + 1 + data[at]].decode()
            offset, size = struct.unpack_from('<II', data, at + 248)
            text = data[16 + count * 256 + offset:][:size].decode('utf-8-sig')
            if text:
                out[name] = json.loads(re.sub(r'("(?:\\.|[^"\\])*")|//[^\n]*', lambda m: m[1] or '', text))
    return out


def starts(seed, points, packs, cells=8, most=3):
    """Per structure the nearest starts the structure sets give and the biome there."""
    tags = {}
    for file in pack_files(packs, 'biomes').values():
        biome = file['minecraft:biome']
        tags[biome['description']['identifier']] = biome['components'].get('minecraft:tags', {}).get('tags', [])
    structures = {file['minecraft:jigsaw']['description']['identifier']: file['minecraft:jigsaw']['biome_filters']
                  for file in pack_files(packs, 'worldgen/structures').values()}
    climate, out = Climate(seed), {}
    for file in pack_files(packs, 'worldgen/structure_sets').values():
        placement = file['minecraft:structure_set']['placement']
        spacing, span = placement['spacing'], placement['spacing'] - placement['separation']
        if placement['spread_type'] != 'linear':
            raise ValueError('only linear sets are known')
        found = []
        for cell_x in range(-cells, cells):
            for cell_z in range(-cells, cells):
                mixed = cell_x * 341873128712 + cell_z * 132897987541 + seed + placement['salt']
                draws = java_draws(mixed, span)
                found.append([(cell * spacing + draw) * 16 + 8 for cell, draw in zip((cell_x, cell_z), draws)])
        found = np.array(sorted(found, key=lambda at: np.hypot(*at)))
        biomes = points.surface(climate(found[:, 0], np.full(len(found), 64), found[:, 1]))
        for entry in file['minecraft:structure_set']['structures']:
            name = entry['structure']
            good = [(int(x), int(z), points.names[biome]) for (x, z), biome in zip(found, biomes)
                    if all(test['value'] in tags[points.names[biome]] for test in structures[name])]
            if good:
                out[name] = [{'x': x, 'z': z, 'biome': biome} for x, z, biome in good[:most]]
    return out


def java_draws(seed, bound, count=2):
    """The first `nextInt(bound)` of a `java.util.Random`; `bound` is no power of two."""
    state, out = (seed ^ 0x5DEECE66D) & (1 << 48) - 1, []
    while len(out) < count:
        state = (state * 0x5DEECE66D + 0xB) & (1 << 48) - 1
        bits = state >> 17
        if bits - bits % bound + bound - 1 < 1 << 31:
            out.append(bits % bound)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('seeds', type=int, nargs='+')
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--radius', type=int, default=6400)
    parser.add_argument('--packs', type=Path)
    args = parser.parse_args()
    points = Points()
    result = {}
    for seed in args.seeds:
        result[seed] = {'biomes': sites(seed, points, args.radius)}
        if args.packs:
            result[seed]['structures'] = starts(seed, points, args.packs)
        missing = [name for name in points.names if name not in result[seed]['biomes']]
        print(seed, len(result[seed]['biomes']), 'biomes, without', missing)
    lines = []
    for seed, kinds in result.items():
        parts = [f'  "{kind}": {{\n' + ',\n'.join(f'   "{name}": {json.dumps(site)}' for name, site in sorted(found.items())) + '\n  }'
                 for kind, found in kinds.items()]
        lines.append(f' "{seed}": {{\n' + ',\n'.join(parts) + '\n }')
    args.out.write_text('{\n' + ',\n'.join(lines) + '\n}\n', 'utf-8', newline='\n')


if __name__ == '__main__':
    main()
