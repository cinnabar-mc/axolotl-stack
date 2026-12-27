"""Which loot tables of the vanilla packs changed between two versions.

    python tools/bds-sweep/loot_tables.py OLD_SERVER NEW_SERVER OUT.json

The server layers its packs: `vanilla`, then `vanilla_1.14` and so on, a later one replacing the files of the ones
before. Compared is the table each path has in the end, by content. Only paths are written, no table.
Most blocks have none: what they drop is built into the server (`in_packs` tells).
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path


def version(pack: Path) -> tuple[int, ...] | None:
    match = re.fullmatch(r'vanilla(?:_([\d.]+))?', pack.name)
    return tuple(map(int, match[1].split('.'))) if match and match[1] else () if match else None


def tables(server: Path) -> dict[str, object]:
    """The table each path under `loot_tables/` has once every vanilla pack is applied."""
    packs = sorted((pack for pack in (server / 'behavior_packs').iterdir() if version(pack) is not None), key=version)
    found = {}
    for pack in packs:
        root = pack / 'loot_tables'
        for path in root.rglob('*.json') if root.exists() else ():
            text = re.sub(r'(?m)^\s*//.*$', '', path.read_text(encoding='utf-8-sig'))
            found[path.relative_to(root).with_suffix('').as_posix()] = json.loads(text)
    return found


def main() -> int:
    old, new = (tables(Path(arg)) for arg in sys.argv[1:3])
    both = old.keys() & new.keys()
    out = {'same': sorted(p for p in both if old[p] == new[p]), 'changed': sorted(p for p in both if old[p] != new[p]),
           'new': sorted(new.keys() - old.keys()), 'gone': sorted(old.keys() - new.keys())}
    Path(sys.argv[3]).write_text('{\n' + ',\n'.join(f' {json.dumps(k)}: {json.dumps(v)}' for k, v in out.items()) + '\n}\n',
                                 encoding='utf-8', newline='\n')
    print({k: len(v) for k, v in out.items()}, 'changed:', out['changed'], 'gone:', out['gone'])
    return 0


if __name__ == '__main__':
    sys.exit(main())
