"""The `leads_trident` group (backlog T2, B11): a trident in a block that a piston pushes."""


def extras() -> dict:
    players = ['BDSSweep', 'Placer1', 'Placer2', 'Placer3']
    return {'players': players, 'shared': {'players': players}}
