"""The `shrieker` group: `SET=calls|near|fade` picks the rounds; `warden_probe.py` plays it and reads the packets."""

import os

PLAYERS = ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))]


def one(name: str, ticks: int, steps: list, **more) -> dict:
    return {'name': name, 'ticks': ticks, 'steps': steps, **more}


def extras() -> dict:
    kind = os.environ.get('SET', 'calls')
    if kind == 'calls':
        # Stepped on all the time, over and over: what the spacing is, what each warning brings and where the warden comes.
        own = [[one(f'all the time {n}', 3000, [[0, 3000]], **more)] for n, more in enumerate(
            ({}, {}, {}, {}, {'shelf': 5}, {'pit': 4}, {'placed': True}, {'stays': True}))]
    elif kind == 'near':
        near = [[20, 0, 0], [23, 0, 0], [24, 0, 0], [25, 0, 0], [26, 0, 0], [30, 0, 0], [40, 0, 0], [47, 0, 0], [48, 0, 0], [49, 0, 0], [24, 0, 24], [30, 0, 30], [0, 23, 5], [0, 25, 5], [0, 40, 5], [0, 50, 5]]
        far = [10, 30, 39, 40, 41, 45]
        own = [[] for _ in PLAYERS]
        for n, at in enumerate(near):
            own[n % 8].append(one(f'a warden at {at}', 240, [[10, 30]], warden=at))
        for n, away in enumerate(far):
            own[n % 8].append(one(f'{away} blocks off at its end', 320, [[200, 204]], away=away))
    elif kind == 'fade':
        # A first warning, a wait, another: which growl it is tells the level then. Two at the start for the last four.
        own = [[one(f'{twice + 1} warnings, again {wait} later', wait + 700, [[0, 5], *([[260, 265]] if twice else []), [wait + 260 * twice, wait + 260 * twice + 5]])]
               for twice in (0, 1) for wait in (5900, 11900, 12050, 12500)]
    elif kind == 'places':
        # Four warnings first; then a warden is due at every call.
        own = [[one('four warnings', 860, [[0, 860]]), *(one(f'{name}, {n}', 300, [[150, 154]], **more) for n in (1, 2))]
               for name, more in (('a floor 6 up', {'shelf': 6}), ('a floor 7 up', {'shelf': 7}), ('a floor 5 down', {'high': 5}), ('a floor 6 down', {'high': 6}),
                                  ('a floor 7 down', {'high': 7}), ('a floor 8 down', {'high': 8}))]
    elif kind == 'share':
        own = [rows for visit in (10, 15.8, 16.2, 24) for rows in ([one(f'calls, another {visit} off', 700, [[10, 14]])], [one(f'was {visit} off', 700, [[300, 304]], visit=visit)])]
    else:
        raise SystemExit(f'no set {kind}')
    players = [name for name, rows in zip(PLAYERS, own) if rows]
    return {'players': players, 'shared': {'players': players, 'rounds': [rows for rows in own if rows]},
            'properties': {'view_distance': 5}}
