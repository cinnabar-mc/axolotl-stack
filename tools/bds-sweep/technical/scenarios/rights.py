"""The `rights` group: who may run commands after a permission request, a deop, a leave and a new login under
the same name. The clients log in without an XUID."""


def extras() -> dict:
    def line(x: int) -> list[str]:
        # What needs an operator, what needs whoever runs it, and who that is.
        return [f'setblock {x} -50 40 stone', f'execute as @s run setblock {x} -49 40 stone',
                f'execute at @s run setblock {x} -48 40 stone', f'say function {x} run by @s']
    return {
        'players': ['RightsA', 'RightsB'],
        'properties': {'default_player_permission_level': 'member', 'max_players': 6},
        # `at_39` tries what only the console may.
        'functions': {f'at_{x}': line(x) for x in range(30, 39)} | {'at_39': [*line(39), 'op RightsB']},
    }
