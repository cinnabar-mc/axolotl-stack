"""The `trials_narrow` group: four players; a breeze in tight places, a creaking at a pane
(`PART=against`: only that)."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep', 'Placer1', 'Placer2', 'Placer3'], 'shared': {'part': os.environ.get('PART', 'all')}}
