"""What BDS does with an input that has a number in it that is none, field by field (for #313).

    python tools/bds-sweep/odd_numbers.py OUT_DIR
    python tools/bds-sweep/odd_numbers.py --commit OUT_DIR OUT_DIR

`order_probe` sends ten such inputs in a row, standing and walking, after ten good ones and before ten more. A variant that ends the connection is noted and the
rest go on in a new session. Per variant: whether the player stayed connected, how far BDS's own copy of it went during the ten good inputs, the ten odd ones and the
ten after (what the bystander was told), and how often BDS corrected it.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import pvp_race  # noqa: E402
import pvp_race_scripts as scripts  # noqa: E402

Y = -58.37999
ODD = {
    'good': '', 'pitch NaN': 'turn=NaN,-90', 'pitch inf': 'turn=inf,-90', 'pitch -inf': 'turn=-inf,-90', 'yaw NaN': 'turn=0,NaN', 'yaw inf': 'turn=0,inf', 'head yaw NaN': 'head=NaN', 'head yaw inf': 'head=inf',
    'position x NaN': f'at=NaN,{Y},0.5', 'position x inf': f'at=inf,{Y},0.5', 'position y NaN': 'at=0.5,NaN,0.5', 'position y inf': 'at=0.5,inf,0.5',
    'pos_delta y NaN': 'delta=0,NaN,0', 'pos_delta y inf': 'delta=0,inf,0', 'move_vector y NaN': 'move=0,NaN', 'move_vector y inf': 'move=0,inf',
    'interact_rotation NaN': 'interact=NaN,NaN', 'analog_move_vector NaN': 'analog=NaN,NaN', 'raw_move_vector NaN': 'raw=NaN,NaN', 'camera_orientation NaN': 'camera=NaN,NaN,NaN', 'vehicle_rotation NaN': 'vehicle=NaN,NaN',
}


def variants() -> dict[str, tuple[str, str]]:
    return {f'{way}, {name}': (walk, odd) for way, walk in (('standing', ''), ('walking', 'move=0,1 flags=up')) for name, odd in ODD.items()}


def script(names: list[str]) -> str:
    s = scripts.Script()
    for name in names:
        walk, odd = variants()[name]

        def build(s, t, walk=walk, odd=odd):
            # The move vector is the odd one's own where it has one.
            wrong = ' '.join(part for part in walk.split() if not (part.startswith('move=') and 'move=' in odd))
            for k in range(-10, 20):
                s.at(t + k, 'A', f'input {f"{wrong} {odd}" if 0 <= k < 10 else walk}'.rstrip())
        s.trial('odd-numbers', name.replace(' ', '_'), 0, build, b=(2.5, -60, 8.5), c=(2.5, -60, 10.5))
    return s.text()


def read(events: Path) -> dict[str, dict]:
    """What each variant came to; the last one of a session that broke off is the one that ended it."""
    found: dict[str, dict] = {}
    me, name, race, at = '1', None, 0, {}
    for line in events.open(encoding='utf-8'):
        record = json.loads(line)
        if 'mark' in record:
            if record['mark'].startswith('runtime id A'):
                me = record['mark'].split()[-1]
            elif 'variant=' in record['mark']:
                name, race = record['mark'].split('variant=')[1].split(' trial=')[0].replace('_', ' '), record['tick']
                found[name] = {'corrections': 0, 'x': {}}
            continue
        if record['dir'] != 's2c':
            continue
        if record['player'] == 'C' and record['name'] == 'MovePlayerPacket' and f'player_runtime_id: ActorRuntimeId {{ actor_runtime_id: {me} }}' in record['debug']:
            at[record['tick']] = float(re.search(r'position: Vec3 \{ x: ([-\w.]+)', record['debug'])[1])
        if name and record['player'] == 'A' and record['name'] == 'CorrectPlayerMovePredictionPacket' and 0 <= record['tick'] - race < 22:
            found[name]['corrections'] += 1
        if name:
            found[name]['race'] = race
    for row in found.values():
        race = row.pop('race')
        where = lambda tick: at[max(t for t in at if t <= tick)]  # noqa: E731
        # An input is told of a tick or two later.
        marks = [where(race + k) for k in (-9, 1, 11, 21)]
        row['went'] = [round(b - a, 2) for a, b in zip(marks, marks[1:])]
        del row['x']
    return found


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('out', type=Path, nargs='?')
    parser.add_argument('--commit', type=Path, nargs=2)
    args = parser.parse_args()
    if args.commit:
        import backlog_tables
        one, two = (json.loads((folder / 'odd-numbers.json').read_text(encoding='utf-8')) for folder in args.commit)
        text = '{\n' + ',\n'.join(f' {json.dumps(name)}: {json.dumps([one[name], two[name]])}' for name in one) + '\n}\n'
        backlog_tables.commit('technical_odd_numbers', 'technical/odd_numbers.json', text, len(one), args.commit,
                              'ten inputs in a row with one field that is no number, after ten good ones and before ten more, by a player that stands or walks to +x: whether it stayed connected, how often BDS corrected it, '
                              'and how far its own copy went in the ten good, the ten odd and the ten good ones after (read a step early or late now and then), one entry a session')
        return
    left, table = list(variants()), {}
    for session in range(12):
        if not left:
            break
        out = args.out.resolve() / f'session{session}'
        args.out.mkdir(parents=True, exist_ok=True)
        plan = args.out / f'session{session}.txt'
        plan.write_text(script(left), encoding='utf-8', newline='\n')
        pvp_race.run(plan.resolve(), out, 600)
        found = read(out / 'events.jsonl')
        ended = re.search(r'RaceA disconnected: (.*)', (out / 'probe.log').read_text(encoding='utf-8', errors='replace'))
        last = list(found)[-1]
        for name, row in found.items():
            table[name] = {'connected': not (ended and name == last), **row}
        print(session, len(found), 'variants;', f'ended by {last}: {ended[1][:120]}' if ended else 'to the end', flush=True)
        if not ended and len(found) < len(left):
            raise SystemExit(f'the session broke off after {last}, see {out / "probe.log"}')
        left = left[len(found):]
    text = '{\n' + ',\n'.join(f' {json.dumps(name)}: {json.dumps(row)}' for name, row in table.items()) + '\n}\n'
    (args.out / 'odd-numbers.json').write_text(text, encoding='utf-8', newline='\n')
    print(text)


if __name__ == '__main__':
    main()
