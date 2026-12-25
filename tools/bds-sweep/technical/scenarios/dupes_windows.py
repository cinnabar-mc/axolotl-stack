"""The `dupes_windows` group (D3, D4, D6): four pairs of scripted players."""


def extras() -> dict:
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))]}
