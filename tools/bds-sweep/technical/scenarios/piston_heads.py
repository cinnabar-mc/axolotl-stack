"""The `piston_heads` group: an extended piston that loses its head or its base; `MODE=player`: by a player's hand (`--label piston_heads_player`)."""

import os


def extras() -> dict:
    player = os.environ.get('MODE') == 'player'
    return {'shared': {'mode': 'player' if player else ''}, **({'players': ['BDSSweep']} if player else {})}
