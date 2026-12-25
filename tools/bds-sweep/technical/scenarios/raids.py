"""The `raids` group: `MODE=plain|join|away|restart|bell|guests|near|watchers` (`SHORT=1` leaves the walk out of `watchers`; `--label raid_easy --property difficulty=easy`); `STOP` is the
tick the first session of `restart` ends at."""

import os


def extras() -> dict:
    mode = os.environ.get('MODE', 'plain')
    stop = int(os.environ.get('STOP', '2400'))
    more = {'restart': True, 'back': True} if mode == 'restart' else {}
    others = ['Beside', 'Hitter', 'FarOne', 'Walker'] if mode == 'watchers' else []
    return {'players': ['BDSSweep', *others], 'shared': {'mode': mode, 'short': os.environ.get('SHORT') == '1', 'still': os.environ.get('STILL') == '1', 'from': os.environ.get('FROM', 'east'), 'spawning': 'false' if os.environ.get('SPAWNING') == 'off' else 'true', **({'stop': stop} if mode == 'restart' else {})}, **more}
