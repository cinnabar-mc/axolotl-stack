"""One BDS slot for script runs: a disposable flat world with the script experiment on, packs inside
the world folder, BDS below normal priority, and the slot as it was afterwards.

Built on `tools/bds-sweep/bds_runtime.py`, which reads the slot from the environment when it is
imported: call `use(slot, port, version)` first.
"""

from __future__ import annotations

import ctypes
import json
import os
import shutil
import struct
import sys
import uuid
from pathlib import Path

SWEEP = Path(__file__).resolve().parents[1] / 'bds-sweep'
sys.path.insert(0, str(SWEEP))
import le_nbt  # noqa: E402

LEVEL = 'bds-gametest'
# What `level.dat` calls the "Beta APIs" toggle.
EXPERIMENTS = ('gametest',)
BELOW_NORMAL = 0x4000
# Top-level files of the server folder BDS may rewrite; larger ones it only reads.
SMALL = 1 << 20


def use(slot: str | None, port: int | None, version: str):
    """The runtime module bound to `slot`. There is no default slot: every lane has its own."""
    slot = slot or os.environ.get('BDS_RUNTIME')
    port = port or int(os.environ.get('BDS_PORT', 0))
    if not slot or not port:
        raise SystemExit('name your own slot: --slot DIR --port N (or BDS_RUNTIME and BDS_PORT)')
    if port in (19132, 19133):
        raise SystemExit('19132 is the port people play on: give the slot its own')
    os.environ.update(BDS_RUNTIME=slot, BDS_PORT=str(port), BDS_VERSION=version)
    import bds_runtime
    return bds_runtime


def level_dat(experiments: tuple[str, ...]) -> bytes:
    """A `level.dat` with nothing but the experiments: BDS fills in the rest from server.properties."""
    byte = le_nbt.BYTE
    toggles = [(name, (byte, 1)) for name in experiments]
    if toggles:
        toggles += [('experiments_ever_used', (byte, 1)), ('saved_with_toggled_experiments', (byte, 1))]
    flat = {'biome_id': 1, 'block_layers': [{'block_name': f'minecraft:{name}', 'count': count} for name, count
                                            in (('bedrock', 1), ('dirt', 2), ('grass_block', 1))],
            'encoding_version': 6, 'structure_options': None, 'world_version': 'version.post_1_18'}
    body = le_nbt.write('', (le_nbt.COMPOUND, [
        ('experiments', (le_nbt.COMPOUND, toggles)),
        ('Generator', (le_nbt.INT, 2)),
        ('FlatWorldLayers', (le_nbt.STRING, json.dumps(flat))),
        ('StorageVersion', (le_nbt.INT, 10)),
    ]))
    return struct.pack('<ii', 10, len(body)) + body


def manifest(name: str, modules: dict[str, str], data: bool = False) -> dict:
    ids = [str(uuid.uuid5(uuid.NAMESPACE_URL, f'bds-gametest-{name}-{part}')) for part in ('pack', 'script', 'data')]
    return {
        'format_version': 2,
        'header': {'name': name, 'description': 'measurement', 'uuid': ids[0], 'version': [1, 0, 0],
                   'min_engine_version': [1, 21, 0]},
        'modules': [{'type': 'script', 'language': 'javascript', 'uuid': ids[1], 'version': [1, 0, 0],
                     'entry': 'scripts/main.js'}] + [{'type': 'data', 'uuid': ids[2], 'version': [1, 0, 0]}] * data,
        'dependencies': [{'module_name': module, 'version': version} for module, version in modules.items()],
    }


def new_world(server: Path, packs: dict[str, tuple[dict[str, str], dict[str, str | bytes]]],
              experiments: tuple[str, ...] = EXPERIMENTS) -> Path:
    """A new world with `packs`: name to (script modules, files by their path in the pack)."""
    world = server / 'worlds' / LEVEL
    remove_world(server)
    world.mkdir(parents=True)
    (world / 'level.dat').write_bytes(level_dat(experiments))
    (world / 'levelname.txt').write_text(LEVEL, encoding='utf-8')
    listed = []
    for name, (modules, files) in packs.items():
        folder = world / 'behavior_packs' / name
        head = manifest(name, modules, any(not path.startswith('scripts/') for path in files))
        for path, content in {**files, 'manifest.json': json.dumps(head)}.items():
            (folder / path).parent.mkdir(parents=True, exist_ok=True)
            (folder / path).write_bytes(content if isinstance(content, bytes) else content.encode())
        listed.append({'pack_id': head['header']['uuid'], 'version': [1, 0, 0]})
    (world / 'world_behavior_packs.json').write_text(json.dumps(listed), encoding='utf-8')
    return world


def remove_world(server: Path) -> None:
    world = server / 'worlds' / LEVEL
    if world.is_symlink() or world.is_junction():
        raise RuntimeError(f'{world} is a link: not removed')
    if world.exists():
        shutil.rmtree(world)


def lower_priority() -> None:
    """Windows hands a below-normal priority on to the processes one starts."""
    kernel = ctypes.windll.kernel32
    kernel.GetCurrentProcess.restype = ctypes.c_void_p
    if not kernel.SetPriorityClass(ctypes.c_void_p(kernel.GetCurrentProcess()), BELOW_NORMAL):
        raise RuntimeError('could not lower the priority')


class Session:
    """BDS on a new world with `packs` (see `new_world`): `with Session(...) as bds`. A slot in use is
    refused before anything in it changes. Afterwards, also when BDS did not start, the small files BDS
    rewrites are put back and the world, with the packs in it, is removed."""

    def __init__(self, runtime, log: Path, packs: dict, experiments: tuple[str, ...] = EXPERIMENTS,
                 keep_world: bool = False, **properties: object):
        self.runtime, self.packs, self.experiments, self.keep_world = runtime, packs, experiments, keep_world
        values = {'level_type': 'FLAT', 'gamemode': 'survival', 'difficulty': 'normal', 'view_distance': 5,
                  'tick_distance': 4, 'max_players': 60, 'content_log_console_output_enabled': 'true',
                  'content_log_level': 'info', **properties}
        self.bds = runtime.Bds(runtime.base_properties(LEVEL, **values), log, endstone=False)

    def __enter__(self):
        server = self.runtime.SERVER
        self.runtime.require_free(self.bds.port)
        self.runtime.restore_properties()
        self.before = {path: path.read_bytes() for path in server.iterdir()
                       if path.is_file() and path.stat().st_size < SMALL}
        # Python calls no `__exit__` for a `with` whose `__enter__` raised.
        try:
            new_world(server, self.packs, self.experiments)
            lower_priority()
            return self.bds.__enter__()
        except BaseException:
            self.clean()
            raise

    def __exit__(self, *exc) -> None:
        try:
            self.bds.__exit__(*exc)
        finally:
            self.clean()

    def clean(self) -> None:
        try:
            for path, content in self.before.items():
                if not path.exists() or path.read_bytes() != content:
                    path.write_bytes(content)
        finally:
            if not self.keep_world:
                remove_world(self.runtime.SERVER)
