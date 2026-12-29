"""`EVENTS_ONLY="field,mix"` plays only the scenes whose names begin so; `EVENTS_SPEED=20` sets `randomtickspeed` (0 without it)."""
import os


def extras() -> dict:
    only = os.environ.get('EVENTS_ONLY')
    return {'shared': {'only': only.split(',') if only else None,
                       'speed': os.environ.get('EVENTS_SPEED')}}
