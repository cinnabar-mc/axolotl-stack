"""The `census` group (backlog M2): every actor /summon makes, as it comes, as its young and named. `ONLY=wither` plays
one kind by itself (the dragon and the wither do not go together with others)."""

import os
from pathlib import Path

SUMMONS = Path(__file__).resolve().parents[4] / 'crates/bds-extractor/captures/1.26.51/operator/summons'
ALONE = {'ender_dragon', 'wither', 'lightning_bolt', 'tnt', 'ender_crystal'}


def extras() -> dict:
    only = os.environ.get('ONLY')
    kinds = only.split(',') if only else sorted({path.stem for path in SUMMONS.glob('*.bin')} - ALONE)
    return {'shared': {'kinds': kinds}}
