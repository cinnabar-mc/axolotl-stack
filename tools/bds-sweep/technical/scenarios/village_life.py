"""The `village_life` group: `MODE=bounds PART=0..7 | players PART=0..2, 4, 6 | children | golems (PART=1 and 2: what one takes) | cats` (`--label village_bounds_0`), `TAKE=1` to take what
a village brings forth away, `NEAR=20` for one village of so many beds and villagers around the player, whose cats do not despawn, `TICKS=8000` for golems and cats. The villages BDS saved are read out of the world after the stop."""

import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402


def villages(world: Path) -> dict:
    """Every `VILLAGE_*` record, by the village's number and what it is about."""
    found: dict[str, dict] = {}
    for key, value in leveldb_read.read_db(world / 'db').items():
        if not key.startswith(b'VILLAGE_'):
            continue
        # VILLAGE_[Overworld_]ID_INFO | DWELLERS | PLAYERS | POI
        *_, number, about = key.decode().split('_')
        found.setdefault(number, {})[about] = le_nbt.plain(le_nbt.read(value)[1])
    # In the order of their place, not of their random ids.
    order = sorted(found, key=lambda number: (found[number].get('INFO', {}).get('X0', 0), found[number].get('INFO', {}).get('Z0', 0)))
    return {'villages': len(order), **{f'village {n} {about}': record for n, number in enumerate(order) for about, record in sorted(found[number].items())}}


def extras() -> dict:
    env = os.environ
    mode = env.get('MODE', 'bounds')
    players = ['BDSSweep']
    if mode == 'players':
        players = [['Hits1', 'Hits2', 'Hits5', 'Hits10', 'Hits14', 'Hits15', 'Hits20', 'Watches'], ['Kills', 'Kills3', 'Child1', 'Child4', 'KillsChild', 'Golem3', 'KillsGolem', 'Watches']][int(env.get('PART', '0')) % 2]
    return {'players': players, 'after': villages, 'properties': {'view_distance': 14, 'tick_distance': 12, 'max_players': 10},
            'shared': {'mode': mode, 'part': int(env.get('PART', '0')), 'take': env.get('TAKE') == '1', 'near': int(env.get('NEAR', '0')), 'ticks': int(env.get('TICKS', '8000'))}}
