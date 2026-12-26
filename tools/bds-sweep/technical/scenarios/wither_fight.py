"""The `wither_fight` group: one player for each of `SHARES` (of full health), on `DIFFICULTY`, for `TICKS`.
It gets there as `HOWS` say in turn: `set`, `blow` (one) or `blows` (of `BLOW`, every ten ticks); `BESIDE` adds so many points."""

import os


def extras() -> dict:
    shares = [float(share) for share in os.environ.get('SHARES', '1,0.75,0.55,0.48,0.35,0.25,0.1,0.03').split(',')]
    difficulty = os.environ.get('DIFFICULTY', 'normal')
    return {
        'players': ['BDSSweep', *(f'Wither{n}' for n in range(1, len(shares)))],
        'shared': {'shares': shares, 'hows': os.environ.get('HOWS', 'blows').split(','), 'blow': float(os.environ.get('BLOW', '20')), 'beside': [int(n) for n in os.environ.get('BESIDE', '').split(',') if n],
                   'difficulty': difficulty, 'ticks': int(os.environ.get('TICKS', '1500'))},
        'properties': {'difficulty': difficulty, 'max_players': 10},
    }
