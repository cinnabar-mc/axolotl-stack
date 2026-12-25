"""`BORDER=off` lets both chunks tick."""
import os


def extras() -> dict:
    return {'shared': {'border': os.environ.get('BORDER') != 'off'}}
