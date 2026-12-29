"""The `warden` group: `SET=player|noise|boom|life` picks the rounds; `warden_probe.py` plays it and reads the packets."""

import os

PLAYERS = ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))]


def one(way: str, away: float, ticks: int, **more) -> dict:
    extra = ', '.join(f'{key} {value}' for key, value in more.items() if key != 'balls')
    balls = more.get('balls')
    # /tp puts a whole number in the middle of its block: a half distance would be half a block more.
    away = away + 0.5 if away % 1 == 0.5 else away
    name = f'{way} at {away}' + (f', {extra}' if extra else '') + (f', balls {balls}' if balls else '')
    return {'way': way, 'away': away, 'ticks': ticks, 'name': name, **more}


def rounds() -> list[dict]:
    kind = os.environ.get('SET', 'player')
    if kind == 'player':
        return [one(way, away, 700) for way in ('still', 'sneak', 'walk') for away in (4, 6, 8, 16, 20)] + [
            one('walk', 8, 700, wall='white_wool'), one('walk', 8, 700, wall='glass'), one('still', 8, 700, wall='white_wool'),
            one('walk', 12, 700, wall='white_wool'), one('still', 23, 700), one('still', 26, 700), one('sneakwalk', 6, 700), one('sneakwalk', 12, 700),
            one('cownear', 14, 700)]
    if kind == 'noise':
        gaps = [(20,), (39,), (40,), (41,), (50,), (99,), (100,), (101,), (102,), (150,)]
        return [one('ball', 14, 300, balls=[[20, 5, 0]]), *(one('ball', 14, 300, balls=[[20, 5, 0], [20 + gap, 5, 0]]) for (gap,) in gaps),
                *(one('ball', away, 200, balls=[[20, 5, 0], [80, 5, 0]]) for away in (25, 29, 31, 35)),
                *(one('ball', 14, 100, balls=[[20, -x, 0, 'nobody']]) for x in (14, 15, 16, 17)),
                one('touch', 8, 200), one('cow', 14, 300), one('both', 12, 400), one('bothlate', 12, 400),
                *(one('shot', away, 200) for away in (4, 6, 12)), *(one('struck', away, 200) for away in (4, 12)),
                *(one('place', 20, 260, balls=[[20, 7, 0, 'nobody']], free=20 + after) for after in (60, 90, 98, 104, 110, 130))]
    if kind == 'boom':
        return [*(one('struck', away, 620) for away in (5, 8, 12, 14, 15, 16, 18, 20, 21)), one('struck', 8, 620, wall='stone', thick=3),
                one('struck', 8, 620, shield=1), one('struck', 8, 620, wear=1), *(one('struck', 8, 620, up=up) for up in (12, 19, 21)),
                one('pulled', 2, 620), one('pulledlate', 2, 620), one('flee', 12, 620), one('hunt', 12, 620),
                *(one('hunt', 14, 400, tower=tower) for tower in (3, 10, 19, 20, 21))]
    if kind == 'edges':
        return [*(one('arrow', away, 120) for away in (4, 6, 12, 28)), one('into', 8, 160), one('against', 3, 200), one('boomcow', 26, 320),
                *(one('struck', away, 260) for away in (14.5, 14.9, 15.1, 15.5)), *(one('struck', 2, 260, up=up) for up in (17, 18, 19)), one('struck', 10, 260, aside=10), one('struck', 10, 260, aside=12),
                *(one('still', away, 90) for away in (5.5, 5.9, 24.5, 24.7, 24.8)), one('still', 4, 90, wall='stone'), one('still', 4, 90, aside=4), one('still', 4, 90, aside=5), one('still', 20, 90, aside=20),
                *(one('still', 3, 90, up=up) for up in (12, 18, 19, 20, 22, 25)),
                *(one('ball', 14, 160, balls=[[20, 13, 0], [20 + gap, 2, 0]]) for gap in (30, 38, 39, 40, 42)), one('place', 20, 760, balls=[[20, 7, 0, 'nobody']], free=600),
                one('place', 20, 400, balls=[[20, 7, 0, 'nobody'], [70, -7, 0, 'nobody']], free=150)]
    if kind == 'more':
        return [one('dodge', 8, 420), one('lure', 14, 300, balls=[[20, -7, 0, 'nobody']]), one('choice', 14, 300), one('choice', 5, 300), one('touch', 8, 200), one('into', 8, 160), one('torn', 2, 420), one('tornlater', 2, 420)]
    if kind == 'life':
        return [*(one('rise', 26, 1650) for _ in range(3)), one('risenoisy', 10, 700), one('creative', 12, 500), one('spectator', 12, 500), one('adventure', 12, 500)]
    raise SystemExit(f'no set {kind}')


def extras() -> dict:
    # The longest first, each to the player with the least to do.
    own: list[list] = [[] for _ in PLAYERS]
    for number, round_ in enumerate(sorted(rounds(), key=lambda r: -r['ticks'])):
        min(own, key=lambda rows: sum(r['ticks'] + 12 for r in rows)).append({**round_, 'name': f'{round_["name"]}'})
    players = [name for name, rows in zip(PLAYERS, own) if rows]
    return {'players': players, 'shared': {'players': players, 'rounds': [rows for rows in own if rows]},
            'properties': {'view_distance': 5}}
