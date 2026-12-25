"""The `village_day` group: `MODE=day | rain | work` (`--label village_day --timeout 1500`)."""

import os


def extras() -> dict:
    return {'players': ['BDSSweep'], 'properties': {'view_distance': 14, 'tick_distance': 12}, 'shared': {'mode': os.environ.get('MODE', 'day')}}
