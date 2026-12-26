"""The `trials_spawner` group: trial spawners: one player alone, two together, one alone with a skeleton."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))


def extras() -> dict:
    return {'players': ['BDSSweep', 'Placer1', 'Placer2', 'Placer3'], 'after': saved}


def saved(world) -> dict:
    """What the world keeps of its trial spawners and creaking hearts."""
    from records import records
    kept = records(world)
    return {'saved': [[actor['id'][1], actor] for actor in kept.get('block actors', []) if actor['id'][1] in ('TrialSpawner', 'CreakingHeart')],
            'creakings': kept.get('minecraft:creaking', [])}
