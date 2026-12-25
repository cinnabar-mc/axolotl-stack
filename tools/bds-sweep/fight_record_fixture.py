"""The saved dragon fight at every stage, from the five worlds of a run of
`dimensions.py fight-record`:

    python tools/bds-sweep/fight_record_fixture.py CAPTURES_DIR

takes the newest `dimensions-record-{before,during,dying,after,respawn}-*` in
the folder, prints the world database's `TheEnd` value of each with its types, whatever else in the
database or in `level.dat` changed with the fight, and writes
`crates/unastar/tests/fixtures/bds_1_26_51_dragon_record.json` (the records in hex and flat).
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import le_nbt  # noqa: E402
import level_data  # noqa: E402
import leveldb_read  # noqa: E402

STAGES = {'before': 'the End generated, nobody was ever there', 'during': 'the fight 18 s after the first arrival, the dragon hurt',
          'dying': '3 s after /kill, the dragon still fading', 'after': 'the dragon dead for good, the exit portal open',
          'respawn': 'four end crystals placed on the exit portal'}
OUT = Path(__file__).resolve().parents[2] / 'crates' / 'unastar' / 'tests' / 'fixtures' / 'bds_1_26_51_dragon_record.json'
KEY = b'TheEnd'


def main() -> int:
    fixture, level = {}, {}
    for stage, note in STAGES.items():
        runs = sorted(Path(sys.argv[1]).glob(f'dimensions-record-{stage}-*'))
        if not runs or not (runs[-1] / 'world').exists():
            raise SystemExit(f'no saved run of the stage {stage} in {sys.argv[1]}')
        world = runs[-1] / 'world'
        db = leveldb_read.read_db(world / 'db')
        value = db.get(KEY)
        flat = le_nbt.flat(le_nbt.read(value)[1]) if value else []
        fixture[stage] = {'note': note, 'hex': value.hex() if value else None, 'values': flat}
        print(f'== {stage}: {note}', *([f'   {line}' for line in flat] or ['   no record']), sep='\n')
        print('   other keys:', sorted(key.decode('latin1') for key in db if not level_data.is_chunk_key(key)
                                       and not key.startswith((b'actorprefix', b'digp', b'player', b'tickingarea', b'map_'))))
        level[stage] = set(le_nbt.flat(level_data.read_level_dat(world / 'level.dat')[1]))
    stages = list(level)
    for old, new in zip(stages, stages[1:]):
        print(f'level.dat {old} -> {new}:', sorted(level[new] - level[old]))
    OUT.write_text(json.dumps({'source': 'BDS 1.26.51, tools/bds-sweep/dimensions.py fight-record, seed 12345', 'key': KEY.decode(),
                               'stages': fixture}, indent=1) + '\n', encoding='utf-8', newline='\n')
    return 0


if __name__ == '__main__':
    sys.exit(main())
