"""Rows of the generic per-tick job (`effects`) shared by the item builders."""

from __future__ import annotations


def track_row(kind: str, key: str, mob: str, event: str | None, at, player, ticks: int, setup=(), cleanup=(),
              actions=(), track=None) -> dict:
    """One item of the generic per-tick job: `mob` summoned at `at` (x, y, z,
    yaw), with the spawn `event` when given (`minecraft:` is added unless
    the name has a namespace or starts with `:`, for an event named without
    one), and every actor of a `track` type (the mob's by default) sampled
    every tick."""
    summon = f'summon minecraft:{mob} {at[0]} {at[1]} {at[2]} {at[3]} 0'
    if event:
        summon += ' ' + (event[1:] if event.startswith(':') else
                         event if ':' in event else f'minecraft:{event}')
    clean = ['kill @e[type=minecraft:item]', 'kill @e[type=minecraft:xp_orb]']
    return {'key': f'{kind}|{key}', 'mob': None, 'at': None, 'player': list(player), 'frozen': False,
            'ticks': ticks, 'setup': list(setup) + [summon], 'cleanup': clean + list(cleanup),
            'actions': list(actions), 'track': track or [f'minecraft:{mob}']}
