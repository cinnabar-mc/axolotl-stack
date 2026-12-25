"""The `world_spawn` group (backlog T2, C15): whether the spawn of a fresh world stays loaded or ticks, with nobody near and nobody
online, before and after a restart."""


def extras() -> dict:
    return {'restart': True, 'properties': {'view_distance': 6, 'tick_distance': 4, 'player_idle_timeout': 0}}
