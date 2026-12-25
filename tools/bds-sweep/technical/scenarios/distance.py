"""The `distance` group: how far from a player things go on. Simulation distance 4, view distance 10."""


def extras() -> dict:
    return {'players': ['BDSSweep'], 'properties': {'view_distance': 10, 'tick_distance': 4},
            'blocks': {'beat': [('repeating_command_block', 'setblock ~ ~2 ~ stone')]}}
