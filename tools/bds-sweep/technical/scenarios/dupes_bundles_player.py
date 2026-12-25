"""`BUNDLES_ONLY="take from it, chest"` plays only the scenes whose names begin so. Needs `bds-sweep-client`."""
import os


def extras() -> dict:
    only = os.environ.get('BUNDLES_ONLY')
    return {'players': ['BDSSweep'], 'shared': {'only': only.split(';') if only else None}}
