"""The `mounts` group (M10): eight scripted riders side by side. `MODE=steer | ground | off | on | seats | falls | temper | report | silent`, `--label mounts_MODE`."""

import os

RIDERS = [f'Rider{n}' for n in range(8)]


def extras() -> dict:
    return {'players': RIDERS, 'shared': {'mode': os.environ.get('MODE', 'steer')}}
