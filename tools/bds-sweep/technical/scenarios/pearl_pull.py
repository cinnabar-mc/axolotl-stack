"""The `pearl_pull` group (backlog T2, C17): from how far a pearl in a chamber pulls, and whether a script's touch changes it."""

CASES = [{'name': 'untouched, 30 blocks away', 'away': 30}, {'name': 'untouched, 700 blocks away', 'away': 700}, {'name': 'untouched, 2,000 blocks away', 'away': 2000},
         {'name': 'untouched, 5,000 blocks away', 'away': 5000}, {'name': 'stopped by the script, 30 blocks away', 'away': 30, 'touch': 'stopped'},
         {'name': 'moved and stopped by the script, 30 blocks away', 'away': 30, 'touch': 'moved'}]


def extras() -> dict:
    players = ['BDSSweep', *(f'Placer{n}' for n in range(1, len(CASES) + 1))]
    return {'players': players, 'shared': {'players': players, 'cases': CASES}, 'properties': {'view_distance': 8, 'tick_distance': 6}}
