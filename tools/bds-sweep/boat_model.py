"""How BDS 1.26.51 moves a rowed boat, as a formula, and what of the `boats` group it explains.

BDS moves the boat itself, once for every input of its driver, from the movement keys alone. `python boat_model.py
RUN.json` follows every trial of a `boats` run with the formula, prints how far apart the two get, and writes
`boats_by_input-*.json` beside the run: the same rows, counted in inputs instead of ticks, which is what two runs share
(`technical.py fixture boats A B` takes these)."""

import json
import math
import sys
from pathlib import Path

# What is under the boat: how much of its speed (and of its turning) each of the two drags of an input leaves.
DRAG = {'water': 0.9, 'lake': 0.9, 'land': 0.6, 'stone': 0.6, 'ice': 0.98, 'packed_ice': 0.98, 'packed_lake': 0.98, 'blue_ice': 0.989}
# Keys (forward, side) of the trials.
KEYS = {
    'forward and both paddles': (1, 0), 'forward, no paddle': (1, 0), 'forward, the client turns': (1, 0), 'back': (-1, 0),
    'key left': (0, -1), 'key forward and left': (1, -1), 'key back and right': (-1, 1),
}
# The push along the bow (blocks), the turn (degrees), and what every tenth input adds to each: a stroke.
PUSH = {
    (1, 0): (0.07975, 0, 0.00275, 0), (-1, 0): (0.009625, 0, 0.00275, 0),
    (0, 1): (0.039875, 1.19625, 0.001375, 0.04125),
    (1, 1): (0.0625625, 1.0717, 0.00275, 0), (-1, 1): (0.00525, 0.13125, 0.00275, 0),
}
SLOW = 0.1


class Boat:
    def __init__(self, x: float, z: float, yaw: float = 0) -> None:
        self.x, self.z, self.yaw = x, z, yaw
        self.vx = self.vz = self.turning = 0.0

    def step(self, drag: float, forward: int, side: int, held: int) -> None:
        """One input; `held` counts the inputs since the keys were pressed. Yaw 0 points along +x."""
        push, turn, more_push, more_turn = PUSH.get((forward, abs(side)), (0, 0, 0, 0))
        if held % 10 == 0:
            push, turn = push + more_push, turn + more_turn
        vx, vz = self.vx * drag, self.vz * drag
        # A slow boat turns harder and moves less by the keys to the side.
        if side and math.hypot(vx, vz) < SLOW:
            push, turn = push * drag, turn * 1.6
        self.turning = (self.turning * drag + turn * side) * drag
        self.yaw += self.turning
        if forward < 0:
            push = -push
        self.vx = (vx + push * math.cos(math.radians(self.yaw))) * drag
        self.vz = (vz + push * math.sin(math.radians(self.yaw))) * drag
        self.x += self.vx
        self.z += self.vz


def by_tick(rows: list, what: str) -> dict[int, object]:
    seen = {t: value for t, name, value in rows if name == what}
    out, last = {}, None
    for t in range(min(seen), max(max(seen) + 1, 210)):
        last = out[t] = seen.get(t, last)
    return out


PRESSED, LET_GO, COURSE = 85, 165, 62


def follow(name: str, rows: list) -> tuple[list, float]:
    """The rows by input, and the furthest the formula gets from BDS while the boat is on its course."""
    surface, keys = name.split(', ', 1)
    boats, yaws = by_tick(rows, 'boat'), by_tick(rows, 'yaw')
    model = Boat(boats[PRESSED][0], boats[PRESSED][2])
    inputs, out, worst = 0, [], 0.0
    for t in range(PRESSED, LET_GO):
        x, _, z, vx, _, vz = boats[t + 1]
        if x > COURSE or (surface in ('water', 'packed_ice') and x < -1.5):
            break
        best = None
        # No input, one or more of them reach BDS within a tick.
        for count in range(4):
            far = math.hypot(model.x - x, model.z - z)
            if best is None or far < best[0] - 1e-7:
                best = (far, dict(vars(model)), count)
            model.step(DRAG[surface], *KEYS[keys], inputs + count)
        far, state, count = best
        vars(model).update(state)
        inputs += count
        worst = max(worst, far)
        if count:
            out.append([inputs, 'boat', [x, z, vx, vz, round((yaws[t + 1] + 180) % 360 - 180, 3)]])
    return out, worst


def main() -> None:
    for run in map(Path, sys.argv[1:]):
        cases = json.loads(run.read_text(encoding='utf-8'))
        for name, case in list(cases.items()):
            if name.startswith('corrections: '):
                if name.split(': ')[1] not in ('water, forward and both paddles', 'lake, key left'):
                    del cases[name]
            elif name.split(', ', 1)[1] in KEYS:
                case['rows'], worst = follow(name, case['rows'])
                print(f'{name:40} {case["rows"][-1][0]:3} inputs, at most {worst:.5f} blocks apart')
            else:
                # Paddles without keys: the boat stays, and only bobs.
                case['rows'] = [row for row in case['rows'] if row[1] != 'boat'] + [row for row in case['rows'] if row[1] == 'boat'][-1:]
        target = run.with_name(run.name.replace('boats-', 'boats_by_input-'))
        target.write_text(json.dumps(cases, indent=1), encoding='utf-8')
        print(target)


if __name__ == '__main__':
    main()
