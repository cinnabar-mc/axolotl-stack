"""The `pushing` and `plates` groups (backlog M3): every actor /summon makes, and an item. `ONLY=cow,arrow` plays those."""

import os
from pathlib import Path

SUMMONS = Path(__file__).resolve().parents[4] / 'crates/bds-extractor/captures/1.26.51/operator/summons'
# They tear the place down, or are no body to push.
LEFT_OUT = {'ender_dragon', 'lightning_bolt', 'elder_guardian_ghost'}


def extras() -> dict:
    only = os.environ.get('ONLY')
    kinds = only.split(',') if only else [*sorted({path.stem for path in SUMMONS.glob('*.bin')} - LEFT_OUT), 'item', 'painting']
    return {'shared': {'kinds': kinds}}
