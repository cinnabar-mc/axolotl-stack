"""Plays the scenes of this folder over tools/bds-gametest (PR #368, 452a1ac7b) and reads the entities they saved.

    python run.py HARNESS --slot DIR --port N SCENE [SCENE ...] [--only REGEX] [--observer CLIENT] [--timeout S] [--limit T]

HARNESS is a checkout's `tools/bds-gametest`. A scene saves entities with `/structure save`; the world is kept until they are read,
then removed. The result is the harness's JSON with `records`: structure name to the plain NBT of its entities.
"""

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
parser = argparse.ArgumentParser()
parser.add_argument('harness', type=Path)
parser.add_argument('--slot', required=True)
parser.add_argument('--port', type=int, required=True)
parser.add_argument('scenes', nargs='+')
parser.add_argument('--only', default='')
parser.add_argument('--observer', type=Path)
parser.add_argument('--timeout', type=float, default=600)
parser.add_argument('--limit', type=int, default=2400)
parser.add_argument('--players', type=int, default=400)
parser.add_argument('--property', action='append', default=[])
args = parser.parse_args()
sys.path.insert(0, str(args.harness))
import harness  # noqa: E402
import slot  # noqa: E402

runtime = slot.use(args.slot, args.port, '1.26.71')
import le_nbt  # noqa: E402
import leveldb_read  # noqa: E402

# More simulated players than the harness allows by itself.
start = slot.Session.__init__
more = {'max_players': args.players, **dict(p.split('=', 1) for p in args.property)}
slot.Session.__init__ = lambda self, *a, **k: start(self, *a, **{**more, **k})
out = runtime.CAPTURES / 'gametest' / f'mounts-{"+".join(args.scenes)}-{harness.dt.datetime.now():%H%M%S}.json'
line = ['--slot', args.slot, '--port', str(args.port), 'run', *(str(HERE / f'{scene}.js') for scene in args.scenes), '--only', args.only,
        '--timeout', str(args.timeout), '--limit', str(args.limit), '--out', str(out), '--keep-world', *(['--observer', str(args.observer)] if args.observer else [])]
sys.argv = ['harness.py', *line]
# It ends with SystemExit when the slot is in use: the world there is another run's then, and stays.
code = harness.main()
try:
    records = {}
    for key, value in leveldb_read.read_db(runtime.SERVER / 'worlds' / slot.LEVEL / 'db').items():
        if key.startswith(b'structuretemplate_gt:'):
            root = le_nbt.plain(le_nbt.read(value)[1])
            records[key.decode().split(':', 1)[1]] = root['structure']['entities']
    result = json.loads(out.read_text(encoding='utf-8'))
    out.write_text(json.dumps({**result, 'records': records}, separators=(',', ':')), encoding='utf-8')
    print(len(records), 'structures read')
finally:
    slot.remove_world(runtime.SERVER)
raise SystemExit(code)
