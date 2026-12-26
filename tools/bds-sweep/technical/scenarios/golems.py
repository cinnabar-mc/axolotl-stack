"""The `golems` group (backlog M14) needs eight players."""


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))]}
