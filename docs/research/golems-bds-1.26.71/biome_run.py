"""`tools/bds-gametest/harness.py` on a flat world of another biome: biome_run.py BIOME_ID <arguments of harness.py>.

Legacy ids: 1 plains, 2 desert, 3 extreme hills, 5 taiga, 12 ice plains, 14 mushroom island, 21 jungle, 35 savanna.
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'tools' / 'bds-gametest'))
import harness  # noqa: E402
import slot  # noqa: E402

biome = int(sys.argv.pop(1))
dumps = slot.json.dumps


def with_biome(value, *args, **kwargs):
    if isinstance(value, dict) and 'biome_id' in value:
        value = {**value, 'biome_id': biome}
    return dumps(value, *args, **kwargs)


slot.json = type(sys)('json')
slot.json.dumps = with_biome
raise SystemExit(harness.main())
