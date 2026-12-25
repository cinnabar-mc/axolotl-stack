"""The `drops_kinds` group (backlog M2): every mob of `spoils`, killed `KILLS` times (240) by a player."""

import importlib.util
import os
from pathlib import Path

spec = importlib.util.spec_from_file_location('spoils', Path(__file__).with_name('spoils.py'))
spoils = importlib.util.module_from_spec(spec)
spec.loader.exec_module(spoils)

# Vehicles and what has no health are broken, not killed; a wither's skulls and a warden's anger spoil a place shared by eight.
NOT_KILLED = {'boat', 'chest_boat', 'minecart', 'chest_minecart', 'command_block_minecart', 'hopper_minecart', 'tnt_minecart', 'cushion', 'painting', 'wither'}


def extras() -> dict:
    kinds = sorted({path.stem for path in spoils.SUMMONS.glob('*.bin')} - spoils.LEFT_OUT - NOT_KILLED)
    return {'players': ['BDSSweep', *(f'Placer{n}' for n in range(1, 8))], 'shared': {'kinds': kinds, 'kills': int(os.environ.get('KILLS', '240'))}}
