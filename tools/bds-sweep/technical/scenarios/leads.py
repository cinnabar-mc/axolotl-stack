"""The `leads` group (backlog M4) needs eight players."""


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))]}
