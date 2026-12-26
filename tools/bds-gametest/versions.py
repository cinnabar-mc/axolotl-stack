"""Which versions of the script modules this BDS loads, with and without the experiment, and what
`/gametest` does on its console with nobody online.

    python tools/bds-gametest/versions.py --slot DIR --port N

Every version is a pack of its own in one world, so two starts of BDS answer everything. A pack that
loads prints its line; for the others the console says why.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import time

import slot

SERVER, GAMETEST = '@minecraft/server', '@minecraft/server-gametest'
SERVERS = ['1.19.0', '2.0.0', *(f'2.{n}.0' for n in range(8, 15)), '2.12.0-beta', '2.13.0-beta', '2.14.0-beta', 'beta']
GAMETESTS = ['0.1.0', '1.0.0', '0.1.0-beta', '1.0.0-beta', '1.1.0-beta', 'beta']


def packs() -> dict:
    made = {}
    for version in SERVERS:
        made[f'server {version}'] = ({SERVER: version}, {
            'scripts/main.js': "import { system } from '@minecraft/server';\n"
                               f"system.run(() => console.warn('LOADED server {version}'));\n"})
    for server in ('2.0.0', '2.12.0', '2.13.0-beta', 'beta'):
        for version in GAMETESTS if server == 'beta' else ('1.0.0-beta', 'beta'):
            name = f'gametest {version} with server {server}'
            made[name] = ({SERVER: server, GAMETEST: version}, {
                'scripts/main.js': "import { system } from '@minecraft/server';\n"
                                   "import * as gametest from '@minecraft/server-gametest';\n"
                                   f"system.run(() => console.warn('LOADED {name}'));\n"})
    made['command'] = ({SERVER: 'beta', GAMETEST: 'beta'}, {
        'scripts/main.js': '''import { StructureSaveMode, world } from '@minecraft/server';
import { register } from '@minecraft/server-gametest';
register('probe', 'walks', (test) => {
  const player = test.spawnSimulatedPlayer({ x: 1, y: 1, z: 1 }, 'walker');
  player.moveToBlock({ x: 3, y: 1, z: 3 });
  test.succeedWhen(() => { test.assertEntityInstancePresent(player, { x: 3, y: 1, z: 3 }); console.warn('WALKED'); });
}).structureName('probe:pad').maxTicks(100);
world.afterEvents.worldLoad.subscribe(() => world.structureManager.createEmpty('probe:pad', { x: 5, y: 5, z: 5 }, StructureSaveMode.Memory));
'''})
    return made


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--slot')
    parser.add_argument('--port', type=int)
    parser.add_argument('--version', default='1.26.71')
    args = parser.parse_args()
    runtime = slot.use(args.slot, args.port, args.version)
    out = runtime.CAPTURES / 'gametest'
    stamp = dt.datetime.now(dt.timezone.utc).strftime('%Y%m%dT%H%M%SZ')
    result = {}
    for label, experiments in (('experiment', slot.EXPERIMENTS), ('no experiment', ())):
        made = {name.replace(' ', '_'): pack for name, pack in packs().items()}
        slot.new_world(runtime.SERVER, made, experiments)
        with slot.Session(runtime, log := out / f'versions-{stamp}-{len(result)}.log') as bds:
            time.sleep(2)
            bds.command('gametest run probe:walks')
            time.sleep(6)
        text = log.read_text(encoding='utf-8')
        result[label] = {name: bool(re.search(rf'LOADED {re.escape(name)}\s*$', text, re.M)) for name in packs() if name != 'command'}
        print(f'{label}: log {log}\n  /gametest from the console: test ran to its end: {"WALKED" in text}')
    for name in result['experiment']:
        print(f'{name:<48}' + '  '.join(f'{label}: {"loads" if row[name] else "-":<6}' for label, row in result.items()))
    (out / f'versions-{stamp}.json').write_text(json.dumps(result, indent=1), encoding='utf-8')


if __name__ == '__main__':
    main()
