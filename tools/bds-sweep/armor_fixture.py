"""What each client got when a player hid its armour, cut out of a recording of `scripts/armor-visibility.txt`.

    python tools/bds-sweep/armor_fixture.py CAPTURE/operator-commands OUT.json

Per client, in order: `[ms, direction, packet, hex]` of the requests, the rule changes, `AddPlayer`, armour and the
`SetActorData` that carry actor data 139 alone. The chat lines of the script say which step it was.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

KEPT = {'PlayerToggleArmorVisibilityRequestPacket', 'GameRulesChangedPacket', 'AddPlayerPacket', 'MobArmorEquipmentPacket', 'TextPacket'}
# One entry with id 139 (varuint 8b 01), type int64 (7).
HIDDEN = '018b0107'


def main() -> int:
    capture, out = map(Path, sys.argv[1:3])
    clients = {}
    for name, path in {'BDSExtractor': capture / 'packets.jsonl', 'Watcher': capture / 'clients' / 'Watcher.jsonl',
                       'Late': capture / 'clients' / 'Late.jsonl'}.items():
        records = map(json.loads, path.read_text(encoding='utf-8').splitlines())
        clients[name] = [[round(r['t_ms']), r['dir'], r['name'], r['hex']] for r in records if r['name'] in KEPT
                         or r['name'] == 'SetActorDataPacket' and HIDDEN in r['hex'][:14]]
    lines = ',\n'.join(f' {json.dumps(name)}: [\n  ' + ',\n  '.join(map(json.dumps, rows)) + ']' for name, rows in clients.items())
    out.write_text('{"source": "BDS 1.26.71, capture.py --commands scripts/armor-visibility.txt", "clients": {\n' + lines + '}}\n',
                   encoding='utf-8', newline='\n')
    print({name: len(rows) for name, rows in clients.items()}, out.stat().st_size)
    return 0


if __name__ == '__main__':
    sys.exit(main())
