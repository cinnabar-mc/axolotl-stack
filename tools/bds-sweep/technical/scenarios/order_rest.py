"""The `order_rest` group: who goes first of two works of one chunk in one tick. `ONLY=shared,coral` plays those parts."""

import os


def extras() -> dict:
    only = [part for part in os.environ.get('ONLY', '').split(',') if part]
    return {'shared': {'only': only or None}}
