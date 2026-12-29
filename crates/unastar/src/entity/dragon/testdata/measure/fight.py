"""The ender dragon's fight, asked of BDS 1.26.71 tick by tick (findings: docs/research/dragon-bds-1.26.71.md).

    python crates/unastar/src/entity/dragon/testdata/measure/fight.py SCENE [KEY=JSON ...] [--label NAME]

`main.js` and `scenes/SCENE.js` go as a behaviour pack into a fresh world of plain BDS, one scripted
client joins and is taken to the End, and the scene plays. Rows `[tick, what, ...]` are written to
`<runtime>/captures/dragon/LABEL-<UTC>.json`, the client's packets beside them. `TOOLS` is `tools/bds-sweep`
of the branch that plays 1.26.71, `BDS_SWEEP_BIN` the folder of its built client; `BDS_RUNTIME`,
`BDS_PORT` and `BDS_VERSION` name the server.
"""

import datetime as dt
import json
import os
import re
import shutil
import subprocess
import sys
import time
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, os.environ.get('TOOLS', str(HERE.parents[6] / 'tools' / 'bds-sweep')))
import bds_runtime  # noqa: E402
from technical import collect  # noqa: E402

LEVEL = 'bds-sweep-dragon'


_running = bds_runtime.bds_processes


def _settled() -> list[str]:
    """Ours that run. One that is just starting, of any slot, has no readable path for a moment."""
    for _ in range(20):
        found = _running()
        if '?' not in found:
            break
        time.sleep(1)
    return found


bds_runtime.bds_processes = _settled


def install(world: Path, scene: str, shared: dict) -> None:
    pack = world / 'behavior_packs' / 'dragon'
    (pack / 'scripts').mkdir(parents=True)
    shutil.copyfile(HERE / 'main.js', pack / 'scripts' / 'main.js')
    shutil.copyfile(HERE / 'scenes' / f'{scene}.js', pack / 'scripts' / 'scene.js')
    (pack / 'scripts' / 'shared.js').write_text(f'export const shared = {json.dumps(shared)};\n', encoding='utf-8')
    ids = [str(uuid.uuid5(uuid.NAMESPACE_URL, f'dragon-{part}')) for part in ('pack', 'script')]
    (pack / 'manifest.json').write_text(json.dumps({
        'format_version': 2,
        'header': {'name': 'dragon', 'description': 'probe', 'uuid': ids[0], 'version': [1, 0, 0], 'min_engine_version': [1, 21, 0]},
        'modules': [{'type': 'script', 'language': 'javascript', 'uuid': ids[1], 'version': [1, 0, 0], 'entry': 'scripts/main.js'}],
        'dependencies': [{'module_name': '@minecraft/server', 'version': '2.0.0'}]}), encoding='utf-8')
    (world / 'world_behavior_packs.json').write_text(json.dumps([{'pack_id': ids[0], 'version': [1, 0, 0]}]), encoding='utf-8')


def play(scene: str, shared: dict, label: str, timeout: float = 1500) -> Path:
    stamp = dt.datetime.now(dt.timezone.utc).strftime('%Y%m%dT%H%M%SZ')
    out = bds_runtime.RUNTIME / 'captures' / 'dragon' / f'{label}-{stamp}'
    if bds_runtime.bds_processes():
        raise RuntimeError('one session at a time')
    out.mkdir(parents=True)
    world = bds_runtime.SERVER / 'worlds' / LEVEL
    shutil.rmtree(world, ignore_errors=True)
    install(world, scene, shared)
    properties = bds_runtime.base_properties(
        LEVEL, level_type='FLAT', gamemode='survival', difficulty=shared.get('difficulty', 'normal'), view_distance=5, tick_distance=4,
        level_seed=12345, content_log_console_output_enabled='true', max_players=2)
    client = None
    try:
        with bds_runtime.Bds(properties, out / 'bds.log', endstone=False) as bds:
            tool = Path(os.environ['BDS_SWEEP_BIN']) / 'bds-sweep-client.exe'
            with (out / 'client.log').open('w') as log:
                client = subprocess.Popen([str(tool), *bds_runtime.CLIENT_ADDRESS, '--name', 'BDSSweep', '--capture-dir', str(out / 'client'),
                                           '--uuid', '11111111-2222-4333-8444-555555555501'], stdout=log, stderr=subprocess.STDOUT)
            try:
                bds.wait_for(r'"(done|failed)":|ran with error', timeout)
            finally:
                client.terminate()
                client.wait()
    finally:
        shutil.rmtree(world, ignore_errors=True)
    rows = []
    for part in collect((out / 'bds.log').read_text(encoding='utf-8').splitlines()):
        if 'failed' in part:
            print('FAILED', part['failed'])
        rows += part.get('rows', [])
    (out / 'rows.json').write_text(json.dumps(rows, separators=(',', ':')), encoding='utf-8')
    pace = bds_runtime.pace_file(out / 'bds.log')
    print(out, len(rows), pace.read_text().strip() if pace.exists() else '')
    return out


if __name__ == '__main__':
    words = sys.argv[1:]
    label = words.pop(words.index('--label') + 1) if '--label' in words else words[0]
    words = [word for word in words if word != '--label']
    play(words[0], {k: json.loads(v) for k, v in (word.split('=', 1) for word in words[1:])}, label)
