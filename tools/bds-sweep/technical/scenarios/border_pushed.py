"""The `border_pushed` group (backlog B14): does a border block's column hold what pistons, slime and a shulker lid push?"""


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 5))]}
