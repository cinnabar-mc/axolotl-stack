"""The `trample` group: `GRIEF=off` turns the game rule mobGriefing off."""

import os


def extras() -> dict:
    return {'shared': {'grief': 'false' if os.environ.get('GRIEF') == 'off' else 'true'}}
