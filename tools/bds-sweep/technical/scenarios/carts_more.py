"""The `carts_more` group (M11, and M10 of the technical list): `MODE=board | meet | hopper | power` (`--label carts_board`). No player."""

import os


def extras() -> dict:
    return {'shared': {'mode': os.environ.get('MODE', 'board')}}
