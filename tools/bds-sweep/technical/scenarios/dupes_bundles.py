"""`BUNDLES_ONLY="target,event"` plays only the scenes whose names begin so."""
import os


def extras() -> dict:
    only = os.environ.get('BUNDLES_ONLY')
    return {'shared': {'only': only.split(',') if only else None}}
