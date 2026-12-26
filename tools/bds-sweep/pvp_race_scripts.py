"""Scripts of the PvP race matrix for `order_probe` (see `pvp_race.py`).

Every trial starts from the same arena: a flat survival world, A at
(0.5,-60,0.5) facing east, B two blocks east facing west, C two blocks south
of B facing north, everyone at full health with no effects. A trial is
marked `case=CASE variant=VARIANT trial=N`; its race happens on the marked
tick, and the next trial starts 40 ticks later (well past every hurt window
and knockback).
"""

from __future__ import annotations

import itertools

A_POS = (0.5, -60, 0.5)
B_POS = (2.5, -60, 0.5)
C_POS = (2.5, -60, 2.5)
# Ticks from a trial's reset to its race; long enough for every teleport to
# be acknowledged and every motion to settle.
SETTLE = 25
TRIAL = 45

SETUP = [
    'cmd /gamerule sendcommandfeedback false',
    'cmd /gamerule naturalregeneration false',
    'cmd /gamerule domobspawning false',
    'cmd /gamerule dodaylightcycle false',
    'cmd /gamerule doweathercycle false',
    'cmd /time set 6000',
    'cmd /difficulty normal',
]


class Script:
    def __init__(self) -> None:
        self.lines: list[tuple[int, str]] = []
        self.tick = 40
        for line in SETUP:
            self.at(self.tick, 'A', line)
            self.tick += 1
        self.tick += 10

    def at(self, tick: int, who: str, action: str) -> None:
        self.lines.append((tick, f'{who} {action}'))

    def reset(self, start: int, a=A_POS, b=B_POS, c=C_POS, a_yaw=-90, b_yaw=90, c_yaw=180) -> None:
        """Teleports, heals and clears everyone at `start`."""
        self.at(start, 'A', 'cmd /effect @a clear')
        self.at(start + 1, 'A', 'cmd /effect @a instant_health 1 10 true')
        self.at(start + 2, 'A', f'cmd /tp RaceA {a[0]} {a[1]} {a[2]} {a_yaw} 0')
        self.at(start + 2, 'A', f'cmd /tp RaceB {b[0]} {b[1]} {b[2]} {b_yaw} 0')
        self.at(start + 2, 'A', f'cmd /tp RaceC {c[0]} {c[1]} {c[2]} {c_yaw} 0')
        self.at(start + 3, 'A', 'cmd /effect @a instant_health 1 10 true')

    def trial(self, case: str, variant: str, n: int, build, **reset) -> None:
        """One trial: reset, settle, then `build(script, race_tick)`."""
        start = self.tick
        self.reset(start, **reset)
        # What a trial does before its race tick starts after the reset.
        before = getattr(build, 'before', 0)
        race = start + SETTLE + before
        self.lines.append((race, f'* mark case={case} variant={variant} trial={n}'))
        build(self, race)
        self.tick = start + TRIAL + before + getattr(build, 'extra', 0)

    def text(self) -> str:
        self.lines.append((self.tick + 20, '* exit'))
        # Stable sort keeps the order lines were added within one tick.
        ordered = sorted(enumerate(self.lines), key=lambda item: (item[1][0], item[0]))
        return ''.join(f'{tick} {line}\n' for _, (tick, line) in ordered)


def variants(spec: dict[str, object]):
    return spec.items()


# ── Generic order (no combat): a burst and cross-player order ──────────────

def order_cases():
    """Where A is when a command runs: the command copies A's position onto
    C (C lands two blocks south of A). A walks east with `move`."""
    probe = 'cmd /execute as RaceA at @s run tp RaceC ~ ~ ~2'
    walk = 'input move=0,1 flags=up'

    def walk_then_read(s, t):
        for k in range(4):
            s.at(t + k, 'A', walk)
            s.at(t + k, 'A', probe)

    def read_then_walk(s, t):
        for k in range(4):
            s.at(t + k, 'A', probe)
            s.at(t + k, 'A', walk)

    def walk_batch_read(s, t):
        for k in range(4):
            s.at(t + k, 'A', f'{walk} ; {probe}')

    def cross_walk_then_read(s, t):
        for k in range(4):
            s.at(t + k, 'A', walk)
            s.at(t + k, 'B', probe)

    def cross_read_then_walk(s, t):
        for k in range(4):
            s.at(t + k, 'B', probe)
            s.at(t + k, 'A', walk)

    def burst(s, t):
        # Three walking inputs at once, a read between the first two.
        s.at(t - 1, 'A', 'noinput')
        s.at(t - 2, 'A', 'noinput')
        s.at(t, 'A', walk)
        s.at(t, 'A', probe)
        s.at(t, 'A', walk)
        s.at(t, 'A', walk)
        s.at(t + 1, 'A', probe)

    return {
        'walk-then-read': walk_then_read,
        'read-then-walk': read_then_walk,
        'walk-batch-read': walk_batch_read,
        'cross-walk-then-read': cross_walk_then_read,
        'cross-read-then-walk': cross_read_then_walk,
        'burst': burst,
    }


# ── H1/H2: do attacks wait for their player's next input? ──────────────────

RESIST = 'cmd /effect RaceB resistance 2 4 true'


def queue_cases():
    def attack_no_input(s, t):
        s.at(t, 'A', 'attack B')
        for k in range(5):
            s.at(t + k + 1, 'A', 'noinput')

    def attack_chat_no_input(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', 'say order-probe')
        for k in range(5):
            s.at(t + k + 1, 'A', 'noinput')

    def swing_attack_no_input(s, t):
        s.at(t, 'A', 'swing')
        s.at(t, 'A', 'attack B')
        for k in range(5):
            s.at(t + k + 1, 'A', 'noinput')

    def attack_then_resist(s, t):
        # Applied on arrival, the hit lands before the resistance.
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', RESIST)

    def resist_then_attack(s, t):
        s.at(t, 'A', RESIST)
        s.at(t, 'A', 'attack B')

    def attack_then_victim_resist(s, t):
        # The victim's own command, after the attack, A silent for 3 ticks.
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'cmd /effect @s resistance 2 4 true')
        for k in range(3):
            s.at(t + k + 1, 'A', 'noinput')

    def attack_then_turn(s, t):
        # The input after the attack turns A away from B.
        s.at(t, 'A', 'attack B')
        s.at(t + 1, 'A', 'input rot=0,90')

    def turn_then_attack(s, t):
        s.at(t, 'A', 'input rot=0,90')
        s.at(t, 'A', 'attack B')

    def attack_input_batch(s, t):
        s.at(t, 'A', 'attack B ; input')
        for k in range(3):
            s.at(t + k + 1, 'A', 'noinput')

    return {
        'attack-no-input': attack_no_input,
        'attack-chat-no-input': attack_chat_no_input,
        'swing-attack-no-input': swing_attack_no_input,
        'attack-then-resist': attack_then_resist,
        'resist-then-attack': resist_then_attack,
        'attack-then-victim-resist': attack_then_victim_resist,
        'attack-then-turn': attack_then_turn,
        'turn-then-attack': turn_then_attack,
        'attack-input-batch': attack_input_batch,
    }


# ── H5: a lagging player's inputs arriving together ────────────────────────

def lag_cases():
    def silent(s, t, ticks):
        for k in range(ticks):
            s.at(t - ticks + k, 'A', 'noinput')

    def burst_two_hits(s, t):
        # Twelve inputs at once, a hit after the first and after the eleventh.
        silent(s, t, 12)
        lines = ['input', 'attack B'] + ['input'] * 10 + ['attack B', 'input']
        for line in lines:
            s.at(t, 'A', line)

    def burst_two_hits_batch(s, t):
        silent(s, t, 12)
        s.at(t, 'A', ' ; '.join(['input', 'attack B'] + ['input'] * 10 + ['attack B', 'input']))

    def hit_then_burst(s, t):
        # The hit before the burst of inputs.
        silent(s, t, 6)
        s.at(t, 'A', 'attack B')
        for _ in range(6):
            s.at(t, 'A', 'input')

    return {'burst-two-hits': burst_two_hits, 'burst-two-hits-batch': burst_two_hits_batch,
            'hit-then-burst': hit_then_burst}


# ── H4: both at one health, hitting each other in the same tick ────────────

def both_low_cases():
    def weaken(s, t):
        s.at(t - 20, 'A', 'cmd /damage RaceA 19')
        s.at(t - 20, 'A', 'cmd /damage RaceB 19')

    def a_first(s, t):
        weaken(s, t)
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'attack A')

    def b_first(s, t):
        weaken(s, t)
        s.at(t, 'B', 'attack A')
        s.at(t, 'A', 'attack B')

    def a_first_b_inputs_first(s, t):
        # Attacks A then B; in the next tick B's input arrives before A's.
        weaken(s, t)
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'attack A')
        s.at(t + 1, 'B', 'input')
        s.at(t + 1, 'A', 'input')

    def b_first_a_inputs_first(s, t):
        weaken(s, t)
        s.at(t, 'B', 'attack A')
        s.at(t, 'A', 'attack B')
        s.at(t + 1, 'A', 'input')
        s.at(t + 1, 'B', 'input')

    def batched_b_first(s, t):
        # Each attack batched with its player's input, B's batch first.
        weaken(s, t)
        s.at(t, 'B', 'attack A ; input')
        s.at(t, 'A', 'attack B ; input')

    def batched_a_first(s, t):
        weaken(s, t)
        s.at(t, 'A', 'attack B ; input')
        s.at(t, 'B', 'attack A ; input')

    return {'a-first': a_first, 'b-first': b_first,
            'a-first-b-inputs-first': a_first_b_inputs_first,
            'b-first-a-inputs-first': b_first_a_inputs_first,
            'batched-a-first': batched_a_first, 'batched-b-first': batched_b_first}


# ── M1 or M2: applied on arrival, or with the next input? ───────────────────

def model_cases():
    def silent(s, t, ticks=6):
        for k in range(ticks):
            s.at(t + k + 1, 'A', 'noinput')

    def snowballs(s, t):
        s.at(t - 20, 'A', 'cmd /replaceitem entity RaceA slot.hotbar 0 snowball 16')

    def use_no_input(s, t):
        snowballs(s, t)
        s.at(t, 'A', 'useitem')
        s.at(t, 'A', 'say order-probe')
        silent(s, t)

    def interact_no_input(s, t):
        s.at(t, 'A', 'interact')
        s.at(t, 'A', 'say order-probe')
        silent(s, t)
        # Close it again so the next trial can open it.
        s.at(t + 12, 'A', 'close')

    def attack_chat_input(s, t):
        # Attack, chat, then the input, all in one tick.
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', 'say order-probe')
        s.at(t, 'A', 'input')
        silent(s, t)

    def attack_then_face_away(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', 'input rot=0,90')

    def face_away_then_attack(s, t):
        s.at(t, 'A', 'input rot=0,90')
        s.at(t, 'A', 'attack B')

    def away_attack_then_face(s, t):
        # A faces away for a while; the input after the attack faces B.
        for k in range(1, 4):
            s.at(t - k, 'A', 'input rot=0,90')
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', 'input rot=0,-90')

    def away_face_then_attack(s, t):
        for k in range(1, 4):
            s.at(t - k, 'A', 'input rot=0,90')
        s.at(t, 'A', 'input rot=0,-90')
        s.at(t, 'A', 'attack B')

    return {'use-no-input': use_no_input, 'interact-no-input': interact_no_input,
            'attack-chat-input': attack_chat_input,
            'attack-then-face-away': attack_then_face_away,
            'face-away-then-attack': face_away_then_attack,
            'away-attack-then-face': away_attack_then_face,
            'away-face-then-attack': away_face_then_attack}


def follow_up_cases():
    def sword_c(s, t):
        s.at(t - 20, 'A', 'cmd /replaceitem entity RaceC slot.weapon.mainhand 0 wooden_sword')

    def fist_then_sword(s, t):
        sword_c(s, t)
        s.at(t, 'A', 'attack B')
        s.at(t, 'C', 'attack B')

    def sword_then_fist(s, t):
        sword_c(s, t)
        s.at(t, 'C', 'attack B')
        s.at(t, 'A', 'attack B')

    def fist_then_sword_later(s, t):
        sword_c(s, t)
        s.at(t, 'A', 'attack B')
        s.at(t + 5, 'C', 'attack B')

    def attacker_teleport_then_hit(s, t):
        # A's own teleport, then A's attack in the same tick.
        s.at(t, 'A', 'cmd /tp RaceA 0.5 -60 0.6 -90 0')
        s.at(t, 'A', 'attack B')

    return {'fist-then-sword': fist_then_sword, 'sword-then-fist': sword_then_fist,
            'fist-then-sword-5-ticks': fist_then_sword_later,
            'attacker-teleport-then-hit': attacker_teleport_then_hit}


# ── Order across players: every pair at one health hits each other ───────

def pair_cases():
    names = {'A': 'RaceA', 'B': 'RaceB', 'C': 'RaceC'}

    def pair(first, second, batched):
        def build(s, t):
            s.at(t - 20, 'A', f'cmd /damage {names[first]} 19')
            s.at(t - 20, 'A', f'cmd /damage {names[second]} 19')
            if batched:
                s.at(t, first, f'attack {second} ; input')
                s.at(t, second, f'attack {first} ; input')
            else:
                s.at(t, first, f'attack {second}')
                s.at(t, second, f'attack {first}')
        return build

    cases = {}
    for first, second in [('A', 'B'), ('B', 'C'), ('A', 'C')]:
        for a, b in [(first, second), (second, first)]:
            cases[f'{a}{b}'] = pair(a, b, False)
            cases[f'{a}{b}-batched'] = pair(a, b, True)
    return cases


# ── 1. Mutual hit ──────────────────────────────────────────────────────────

def mutual_cases():
    def a_first(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'attack A')

    def b_first(s, t):
        s.at(t, 'B', 'attack A')
        s.at(t, 'A', 'attack B')

    def batched_a_first(s, t):
        s.at(t, 'A', 'input ; attack B')
        s.at(t, 'B', 'input ; attack A')

    def batched_b_first(s, t):
        s.at(t, 'B', 'input ; attack A')
        s.at(t, 'A', 'input ; attack B')

    return {'a-first': a_first, 'b-first': b_first,
            'batched-a-first': batched_a_first, 'batched-b-first': batched_b_first}


# ── 2. Victim input vs hit ─────────────────────────────────────────────────

def victim_input_cases():
    def input_first(s, t):
        s.at(t, 'B', 'input')
        s.at(t, 'A', 'attack B')

    def hit_first(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'input')

    def hit_no_input(s, t):
        # B sends nothing for three ticks after the hit.
        s.at(t, 'A', 'attack B')
        for k in range(0, 3):
            s.at(t + k, 'B', 'noinput')

    def attacker_batch(s, t):
        # A's input and attack in one batch, B's input after.
        s.at(t, 'A', 'input ; attack B')
        s.at(t, 'B', 'input')

    return {'input-first': input_first, 'hit-first': hit_first,
            'hit-no-input': hit_no_input, 'attacker-batch': attacker_batch}


# ── 3. Attacker sprint toggle ──────────────────────────────────────────────

SPRINT = 'flags=startsprinting|sprinting|sprintdown|up move=0,1'
SPRINTING = 'flags=sprinting|sprintdown|up move=0,1'


def sprint_cases():
    def sprint_up(s, t):
        s.at(t - 3, 'A', f'input {SPRINT}')
        s.at(t - 2, 'A', f'input {SPRINTING}')
        s.at(t - 1, 'A', f'input {SPRINTING}')

    def stop_then_hit(s, t):
        sprint_up(s, t)
        s.at(t, 'A', 'input flags=stopsprinting')
        s.at(t, 'A', 'attack B')

    def hit_then_stop(s, t):
        sprint_up(s, t)
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', 'input flags=stopsprinting')

    def sprint_hit(s, t):
        sprint_up(s, t)
        s.at(t, 'A', f'input {SPRINTING}')
        s.at(t, 'A', 'attack B')

    def start_then_hit(s, t):
        s.at(t, 'A', f'input {SPRINT}')
        s.at(t, 'A', 'attack B')

    def hit_then_start(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', f'input {SPRINT}')

    def two_sprint_hits(s, t):
        # Sprint reset: a second hit (after the hurt window) while still
        # holding sprint, without a new start.
        sprint_up(s, t)
        s.at(t, 'A', f'input {SPRINTING}')
        s.at(t, 'A', 'attack B')
        for k in range(1, 13):
            s.at(t + k, 'A', f'input {SPRINTING}')
        s.at(t + 12, 'A', 'attack B')

    def stop_batch_hit(s, t):
        sprint_up(s, t)
        s.at(t, 'A', 'input flags=stopsprinting ; attack B')

    def hit_batch_stop(s, t):
        sprint_up(s, t)
        s.at(t, 'A', 'attack B ; input flags=stopsprinting')

    def start_batch_hit(s, t):
        s.at(t, 'A', f'input {SPRINT} ; attack B')

    def hit_batch_start(s, t):
        s.at(t, 'A', f'attack B ; input {SPRINT}')

    def sneak_then_hit(s, t):
        s.at(t, 'A', 'input flags=startsneaking|sneaking')
        s.at(t, 'A', 'attack B')

    def hit_then_sneak(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', 'input flags=startsneaking|sneaking')

    def sneaking_hit(s, t):
        s.at(t - 2, 'A', 'input flags=startsneaking|sneaking')
        s.at(t - 1, 'A', 'input flags=sneaking')
        s.at(t, 'A', 'input flags=sneaking')
        s.at(t, 'A', 'attack B')

    def victim_sneak_then_hit(s, t):
        s.at(t, 'B', 'input flags=startsneaking|sneaking')
        s.at(t, 'A', 'attack B')

    def hit_then_victim_sneak(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'input flags=startsneaking|sneaking')

    # A starts 1.5 blocks further west so its sprint stays in reach.
    return {'stop-batch-hit': stop_batch_hit, 'hit-batch-stop': hit_batch_stop,
            'start-batch-hit': start_batch_hit, 'hit-batch-start': hit_batch_start,
            'sneak-then-hit': sneak_then_hit, 'hit-then-sneak': hit_then_sneak,
            'sneaking-hit': sneaking_hit, 'victim-sneak-then-hit': victim_sneak_then_hit,
            'hit-then-victim-sneak': hit_then_victim_sneak,'stop-then-hit': stop_then_hit, 'hit-then-stop': hit_then_stop,
            'sprint-hit': sprint_hit, 'start-then-hit': start_then_hit,
            'hit-then-start': hit_then_start, 'two-sprint-hits': two_sprint_hits}


# ── 4. Reach by order ──────────────────────────────────────────────────────

def reach_sweep_cases(low: float = 2.5, high: float = 4.5):
    """B at increasing distance east of A, in tenths from `low` to `high`;
    one attack each."""
    cases = {}
    for tenths in range(round(low * 10), round(high * 10) + 1):
        def build(s, t):
            s.at(t, 'A', 'attack B')
        cases[f'd={tenths / 10:.1f}'] = (build, tenths / 10)
    return cases


def reach_order_cases(edge: float):
    """`edge`: the largest distance at which a standing hit lands."""
    out = edge + 0.05

    def move_then_hit(s, t):
        s.at(t, 'A', 'input move=0,1 flags=up')
        s.at(t, 'A', 'attack B')

    def hit_then_move(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', 'input move=0,1 flags=up')

    def victim_leaves_then_hit(s, t):
        s.at(t, 'B', 'input move=0,-1 flags=down')
        s.at(t, 'A', 'attack B')

    def hit_then_victim_leaves(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'input move=0,-1 flags=down')

    def spoofed_from(s, t):
        # Out of reach, but the transaction claims a position next to B.
        s.at(t, 'A', f'attack B from={B_POS[0] - 1.0},{-60 + 1.62},{B_POS[2]}')

    # The same, with the input also claiming the step (0.1 block, a little more than
    # one walking tick), since BDS takes a client position close to its own.
    def claim_then_hit(s, t):
        s.at(t, 'A', 'input move=0,1 flags=up dpos=0.1,0,0')
        s.at(t, 'A', 'attack B')

    def hit_then_claim(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'A', 'input move=0,1 flags=up dpos=0.1,0,0')

    def victim_claims_leave_then_hit(s, t):
        s.at(t, 'B', 'input move=0,-1 flags=down dpos=0.1,0,0')
        s.at(t, 'A', 'attack B')

    def hit_then_victim_claims_leave(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'input move=0,-1 flags=down dpos=0.1,0,0')

    return {
        'claim-then-hit': (claim_then_hit, out),
        'hit-then-claim': (hit_then_claim, out),
        'victim-claims-leave-then-hit': (victim_claims_leave_then_hit, edge - 0.02),
        'hit-then-victim-claims-leave': (hit_then_victim_claims_leave, edge - 0.02),
        'move-then-hit': (move_then_hit, out),
        'hit-then-move': (hit_then_move, out),
        'victim-leaves-then-hit': (victim_leaves_then_hit, edge - 0.02),
        'hit-then-victim-leaves': (hit_then_victim_leaves, edge - 0.02),
        'spoofed-from': (spoofed_from, out + 1.0),
    }


# ── 5. Autoclicker burst ───────────────────────────────────────────────────

def burst_cases():
    def separate(s, t):
        for _ in range(5):
            s.at(t, 'A', 'attack B')

    def one_batch(s, t):
        s.at(t, 'A', ' ; '.join(['attack B'] * 5))

    def across_ticks(s, t):
        for k in range(5):
            s.at(t + k, 'A', 'attack B')

    return {'separate': separate, 'one-batch': one_batch, 'across-ticks': across_ticks}


# ── 6. Two attackers ───────────────────────────────────────────────────────

def two_attacker_cases():
    def a_then_c(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'C', 'attack B')

    def c_then_a(s, t):
        s.at(t, 'C', 'attack B')
        s.at(t, 'A', 'attack B')

    def sword_c(s, t):
        s.at(t - 20, 'A', 'cmd /replaceitem entity RaceC slot.weapon.mainhand 0 wooden_sword')

    def fist_then_sword(s, t):
        sword_c(s, t)
        s.at(t, 'A', 'attack B')
        s.at(t, 'C', 'attack B')

    def sword_then_fist(s, t):
        sword_c(s, t)
        s.at(t, 'C', 'attack B')
        s.at(t, 'A', 'attack B')

    def fist_then_sword_later(s, t):
        sword_c(s, t)
        s.at(t, 'A', 'attack B')
        s.at(t + 5, 'C', 'attack B')

    return {'a-then-c': a_then_c, 'c-then-a': c_then_a,
            'fist-then-sword': fist_then_sword, 'sword-then-fist': sword_then_fist,
            'fist-then-sword-5-ticks': fist_then_sword_later}


# ── 7. Hurt window edge ────────────────────────────────────────────────────

def window_cases():
    cases = {}
    for k in range(8, 13):
        def build(s, t, k=k):
            s.at(t, 'A', 'attack B')
            s.at(t + k, 'A', 'attack B')
        cases[f'second-at+{k}'] = build
    return cases


# ── 8. Kill race ───────────────────────────────────────────────────────────

def kill_cases():
    def weaken(s, t):
        s.at(t - 20, 'A', 'cmd /damage RaceB 19')

    def kill_then_hit(s, t):
        weaken(s, t)
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'attack A')

    def hit_then_kill(s, t):
        weaken(s, t)
        s.at(t, 'B', 'attack A')
        s.at(t, 'A', 'attack B')

    def kill_then_hit_next_tick(s, t):
        weaken(s, t)
        s.at(t, 'A', 'attack B')
        s.at(t + 1, 'B', 'attack A')

    return {'kill-then-hit': kill_then_hit, 'hit-then-kill': hit_then_kill,
            'kill-then-hit-next-tick': kill_then_hit_next_tick}


# ── 9. Critical hits ───────────────────────────────────────────────────────

def crit_cases():
    """A drops from 1.5 blocks up; it attacks at a tick after the drop, with
    that tick's input before or after the attack."""
    cases = {}
    for k in range(1, 12):
        def before(s, t, k=k):
            s.at(t - k, 'A', 'cmd /tp RaceA 0.5 -58.5 0.5 -90 0')
            s.at(t, 'A', 'input')
            s.at(t, 'A', 'attack B')

        def after(s, t, k=k):
            s.at(t - k, 'A', 'cmd /tp RaceA 0.5 -58.5 0.5 -90 0')
            s.at(t, 'A', 'attack B')
            s.at(t, 'A', 'input')
        cases[f'input-then-hit+{k}'] = before
        cases[f'hit-then-input+{k}'] = after
    return cases


# ── 10. Pending teleport or correction ─────────────────────────────────────

def pending_cases():
    def teleport_then_hit(s, t):
        s.at(t, 'A', 'cmd /tp RaceB 2.5 -60 1.0 90 0')
        s.at(t, 'A', 'attack B')

    def teleport_unacknowledged(s, t):
        s.at(t, 'A', 'cmd /tp RaceB 2.5 -60 1.0 90 0')
        for k in range(0, 4):
            s.at(t + k, 'B', 'noinput')
        s.at(t + 2, 'A', 'attack B')

    def correction_then_hit(s, t):
        # B claims a position half a block off; BDS corrects it.
        s.at(t, 'B', 'input dpos=0,0,0.5')
        s.at(t, 'A', 'attack B')

    def hit_then_correction(s, t):
        s.at(t, 'A', 'attack B')
        s.at(t, 'B', 'input dpos=0,0,0.5')

    return {'teleport-then-hit': teleport_then_hit,
            'teleport-unacknowledged': teleport_unacknowledged,
            'correction-then-hit': correction_then_hit,
            'hit-then-correction': hit_then_correction}


# ── 11. The other packets of a tick (batch 8): the hotbar switch, reach, attacks without inputs ──

def item(slot: int, name: str, count: int = 1) -> str:
    return f'cmd /replaceitem entity RaceA slot.hotbar {slot} {name} {count}'


def orders(switch: str, act: str, plain: str = 'input') -> dict[str, list[str]]:
    """Every order of a hotbar switch (E), an act (K) and an input (I), named by it."""
    words = {'E': switch, 'K': act, 'I': plain}
    return {''.join(order): [words[letter] for letter in order] for order in itertools.permutations('EKI')}


def switched(act, prepare, tidy=None, batches=True):
    """The orders of a switch from slot 0 to slot 1, `act` and an input, the act naming the old or the new slot, on
    lines of their own or in one batch. `back`: the switch is undone before the input."""
    cases = {}

    def add(name, lines, batched=False, silent=0, later=()):
        def build(s, t):
            for line in prepare:
                s.at(t - 21, 'A', line)
            s.at(t - 12, 'A', 'select 0')
            for line in [' ; '.join(lines)] if batched else lines:
                s.at(t, 'A', line)
            for k in range(silent):
                s.at(t + 1 + k, 'A', 'noinput')
                if k + 1 in later:
                    s.at(t + 1 + k, 'A', later[k + 1])
            for line in tidy or []:
                s.at(t + 19, 'A', line)
        cases[name] = build

    for slot, claim in ((0, 'old'), (1, 'new')):
        for name, lines in orders('select 1', act(slot)).items():
            add(f'{name}-{claim}', lines)
            if batches:
                add(f'{name}-{claim}-batch', lines, batched=True)
        add(f'EKE0I-{claim}', ['select 1', act(slot), 'select 0', 'input'])
        add(f'KEE0I-{claim}', [act(slot), 'select 1', 'select 0', 'input'])
        add(f'EK-{claim}-silent', ['noinput', 'select 1', act(slot)], silent=5)
        add(f'KE-{claim}-silent', ['noinput', act(slot), 'select 1'], silent=5)
        add(f'EKE0-{claim}-silent', ['noinput', 'select 1', act(slot), 'select 0'], silent=5)
        # The switch back comes two ticks later, still before any input.
        add(f'EK-E0-{claim}-silent', ['noinput', 'select 1', act(slot)], silent=5, later={2: 'select 0'})
        add(f'K-E-{claim}-silent', ['noinput', act(slot)], silent=5, later={2: 'select 1'})
    # A switch alone, with no attack held and no input after it.
    add('E-silent', ['noinput', 'select 1'], silent=5)
    return cases


# The last cow goes far away first: its experience would come to the players.
NO_COW = ['cmd /tp @e[type=cow] 45 -60 45', 'cmd /kill @e[type=cow]']
SWORDS = [item(0, 'air'), item(1, 'diamond_sword')]
THROWN = [item(0, 'snowball', 16), item(1, 'egg', 16)]
# BDS goes on mining until the client stops, also a block set there later.
STOP = 'input act=abort:-1,-60,0,5'
# West of A, out of everybody's way.
SPOT = '-1,-61,0'
SPOT_UP = '-1 -60 0'
# A sheep eats the grass the packet names, and nothing is placed then; a hatched chicken stands in the way.
BLOCKS = [item(0, 'cobblestone', 16), item(1, 'planks', 16), f'cmd /setblock {SPOT_UP} air', 'cmd /setblock -1 -61 0 grass_block', 'cmd /kill @e[type=!player]']


def switch_attack_cases():
    cases = switched(lambda slot: f'attack B slot={slot}', SWORDS)
    # The slot and the item an attack names, apart: after the switch and without one.
    for name, first, lines in (('named-new-slot-old-item', 0, ['select 1', 'attack B slot=1 item=0']), ('named-old-slot-new-item', 0, ['select 1', 'attack B slot=0 item=1']),
                               ('unswitched-other-slot', 0, ['attack B slot=1']), ('unswitched-other-item', 0, ['attack B slot=0 item=1']),
                               ('unswitched-sword', 1, ['attack B slot=1']), ('unswitched-hand', 0, ['attack B slot=0'])):
        def build(s, t, first=first, lines=lines):
            for line in SWORDS:
                s.at(t - 21, 'A', line)
            s.at(t - 12, 'A', f'select {first}')
            for line in lines:
                s.at(t, 'A', line)
        cases[name] = build
    return cases


def switch_attack_mob_cases():
    cow = [*NO_COW, 'cmd /summon cow 2.5 -60 -0.5', 'cmd /effect @e[type=cow] slowness 30 255 true']
    cases = switched(lambda slot: f'attack @cow slot={slot}', SWORDS + cow, batches=False)
    return {name: build for name, build in cases.items() if 'silent' not in name}


def switch_use_cases():
    return switched(lambda slot: f'useitem slot={slot}', THROWN, tidy=['cmd /kill @e[type=snowball]', 'cmd /kill @e[type=egg]'], batches=False)


def switch_place_cases():
    return switched(lambda slot: f'place {SPOT},1 block=grass_block slot={slot}', BLOCKS, tidy=[f'cmd /setblock {SPOT_UP} air'], batches=False)


def switch_break_cases():
    """Leaves break at once with shears and give themselves, by hand they take 6 ticks and give nothing. Stone takes a diamond pickaxe 6 ticks."""
    leaves = [f'cmd /setblock {SPOT_UP} air', f'cmd /setblock {SPOT_UP} oak_leaves ["persistent_bit"=true]', 'cmd /kill @e[type=item]']
    stone = [f'cmd /setblock {SPOT_UP} air', f'cmd /setblock {SPOT_UP} stone', 'cmd /kill @e[type=item]']
    at = '-1,-60,0,5'
    both = f'input act=start:{at}|predict:{at}'
    cases = {}

    def quick(name, first, lines, batched=False):
        def build(s, t):
            for line in [item(0, 'air'), item(1, 'shears'), *leaves]:
                s.at(t - 21, 'A', line)
            s.at(t - 12, 'A', f'select {first}')
            for line in [' ; '.join(lines)] if batched else lines:
                s.at(t, 'A', line)
            s.at(t + 17, 'A', STOP)
            s.at(t + 19, 'A', 'cmd /kill @e[type=item]')
        cases[name] = build

    for batched in (False, True):
        tail = '-batch' if batched else ''
        quick(f'leaves-to-shears-EI{tail}', 0, ['select 1', both], batched)
        quick(f'leaves-to-shears-IE{tail}', 0, [both, 'select 1'], batched)
        quick(f'leaves-to-hand-EI{tail}', 1, ['select 0', both], batched)
        quick(f'leaves-to-hand-IE{tail}', 1, [both, 'select 0'], batched)
    quick('leaves-shears', 1, [both])
    quick('leaves-hand', 0, [both])

    def slow(name, first, other, order):
        """Started with one slot, the other selected around the last input."""
        def build(s, t):
            for line in [item(0, 'air'), item(1, 'diamond_pickaxe'), *stone]:
                s.at(t - 21, 'A', line)
            s.at(t - 12, 'A', f'select {first}')
            s.at(t, 'A', f'input act=start:{at}')
            for k in range(1, 8):
                s.at(t + k, 'A', f'input act=continue:{at}')
            last = f'input act=predict:{at}'
            for line in {'EI': [f'select {other}', last], 'IE': [last, f'select {other}'], 'I': [last]}[order]:
                s.at(t + 8, 'A', line)
            s.at(t + 17, 'A', STOP)
            s.at(t + 19, 'A', 'cmd /kill @e[type=item]')
        cases[name] = build

    slow('stone-pickaxe', 1, 1, 'I')
    slow('stone-pickaxe-then-hand-EI', 1, 0, 'EI')
    slow('stone-pickaxe-then-hand-IE', 1, 0, 'IE')
    slow('stone-hand-then-pickaxe-EI', 0, 1, 'EI')
    slow('stone-hand-then-pickaxe-IE', 0, 1, 'IE')
    return cases


def switch_stack_cases():
    """A diamond sword comes into the held slot, for a wooden one, by a stack request (S), with no hotbar switch. The attack names the item the
    slot had before (`old`) or the one that comes (`new`)."""
    cases = {}

    def add(name, lines, silent=0):
        def build(s, t):
            for line in [item(0, 'wooden_sword'), 'cmd /replaceitem entity RaceA slot.inventory 0 diamond_sword 1']:
                s.at(t - 21, 'A', line)
            s.at(t - 12, 'A', 'select 0')
            s.at(t - 10, 'A', 'interact')
            for line in lines:
                s.at(t, 'A', line)
            for k in range(silent):
                s.at(t + 1 + k, 'A', 'noinput')
            s.at(t + 12, 'A', 'close')
        cases[name] = build

    for claim, named in (('old', 0), ('new', 9)):
        words = {'S': 'swap 9 0', 'K': f'attack B item={named}', 'I': 'input'}
        for order in itertools.permutations('SKI'):
            add(f"{''.join(order)}-{claim}", [words[letter] for letter in order])
        add(f'KS-{claim}-silent', ['noinput', words['K'], words['S']], silent=5)
    add('S-silent', ['noinput', 'swap 9 0'], silent=5)
    return cases


def command_after_input_cases():
    """`/setblock` of stone and the input that breaks the leaves there with shears, in both orders."""
    at = '-1,-60,0,5'
    both = f'input act=start:{at}|predict:{at}'
    stone = f'cmd /setblock {SPOT_UP} stone'
    cases = {}
    for name, lines in {'input-command': [both, stone], 'command-input': [stone, both], 'input-command-batch': [f'{both} ; {stone}'],
                        'command-input-batch': [f'{stone} ; {both}']}.items():
        def build(s, t, lines=lines):
            for line in [item(0, 'air'), item(1, 'shears'), f'cmd /setblock {SPOT_UP} air',
                         f'cmd /setblock {SPOT_UP} oak_leaves ["persistent_bit"=true]', 'cmd /kill @e[type=item]']:
                s.at(t - 21, 'A', line)
            s.at(t - 12, 'A', 'select 1')
            for line in lines:
                s.at(t, 'A', line)
            s.at(t + 17, 'A', STOP)
            s.at(t + 19, 'A', 'cmd /kill @e[type=item]')
        cases[name] = build
    return cases


COW = ['cmd /effect @e[type=cow] slowness 30 255 true']


def step_cases(edge: float, whom: str):
    """`edge`: the largest distance at which a standing hit lands. A claims a step of 0.1 over it, in or out."""
    cases = {}
    for way, sign, start in (('in', 1, edge + 0.05), ('out', -1, edge - 0.05)):
        step = f'input move=0,{sign} flags={"up" if sign > 0 else "down"} dpos={sign * 0.1},0,0'
        for name, ticks in {'step-attack': [[step, 'K']], 'attack-step': [['K', step]], 'step-then-attack': [[step], ['K', 'input']],
                            'step-then-attack-after-input': [[step], ['input', 'K']], 'attack-then-step': [['input', 'K'], [step]],
                            'attack-input-then-step': [['K', 'input'], [step]]}.items():
            def build(s, t, ticks=ticks, start=start):
                if whom == '@cow':
                    for line in [*NO_COW, f'cmd /summon cow {A_POS[0] + start:.2f} -60 0.5', *COW]:
                        s.at(t - 20, 'A', line)
                for k, lines in enumerate(ticks):
                    for line in lines:
                        s.at(t + k, 'A', f'attack {whom}' if line == 'K' else line)
            cases[f'{way}-{name}'] = (build, start)
    return cases


def silent_cases():
    """Attacks every so many ticks while the attacker sends no input, then one input on the race tick."""
    cases = {}

    def add(name, whom, every, count, health='', last=1, chat=False):
        length = every * count

        def build(s, t):
            s.at(t - length - 21, 'A', item(0, 'air'))
            s.at(t - length - 20, 'A', 'select 0')
            if whom == '@cow':
                for line in [*NO_COW, 'cmd /summon cow 2.5 -60 -0.5', *COW]:
                    s.at(t - length - 18, 'A', line)
            if health:
                s.at(t - length - 18, 'A', f'cmd /effect {health} health_boost 60 60 true')
                s.at(t - length - 16, 'A', f'cmd /effect {health} instant_health 1 20 true')
            for k in range(length):
                if k % every == 0:
                    s.at(t - length + k, 'A', f'attack {whom}')
                s.at(t - length + k, 'A', 'noinput')
                # A client that still talks.
                if chat and k % 5 == 0:
                    s.at(t - length + k, 'A', f'say order-probe {k}')
            for k in range(last):
                s.at(t, 'A', 'input')
            for k in range(1, 6):
                s.at(t + k, 'A', 'noinput')
        build.before = length + 5
        cases[name] = build

    add('10x6', 'B', 10, 6)
    add('11x6', 'B', 11, 6)
    add('20x6', 'B', 20, 6)
    add('5x12', 'B', 5, 12)
    add('1x60', 'B', 1, 60)
    add('10x6-cow', '@cow', 10, 6)
    add('11x6-cow', '@cow', 11, 6)
    add('11x40', 'B', 11, 40, 'RaceB')
    add('11x6-two-inputs', 'B', 11, 6, last=2)
    add('11x6-chat', 'B', 11, 6, chat=True)

    def pair(name, whom, second, first_held=0, second_held=0):
        """Two attacks `second` ticks apart, each held for so many ticks more than usual: which gap counts for the hurt time."""
        def build(s, t):
            s.at(t - 21, 'A', item(0, 'air'))
            s.at(t - 20, 'A', 'select 0')
            if whom == '@cow':
                for line in [*NO_COW, 'cmd /summon cow 2.5 -60 -0.5', *COW]:
                    s.at(t - 20, 'A', line)
            for at, held in ((t, first_held), (t + second, second_held)):
                s.at(at, 'A', f'attack {whom}')
                for k in range(held):
                    s.at(at + 1 + k, 'A', 'noinput')
        cases[name] = build

    for whom, tail in (('B', ''), ('@cow', '-cow')):
        pair(f'arrive-9-resolve-14{tail}', whom, 9, second_held=5)
        pair(f'arrive-12-resolve-6{tail}', whom, 12, first_held=6)
        pair(f'arrive-14-resolve-14{tail}', whom, 14)
        pair(f'arrive-9-resolve-9{tail}', whom, 9)
    return cases


def fire_cases():
    """A stands in a fire block for 140 ticks from the race tick on: with an input every tick, with none for the first 100, with two every second tick."""
    cases = {}

    def add(name, fire, floor, inputs):
        def build(s, t):
            for line in ('cmd /gamerule dofiretick false', f'cmd /setblock 0 -61 0 {floor}', 'cmd /effect RaceA health_boost 60 9 true'):
                s.at(t - 20, 'A', line)
            s.at(t - 18, 'A', 'cmd /effect RaceA instant_health 1 10 true')
            s.at(t, 'A', f'cmd /setblock 0 -60 0 {fire}')
            for k in range(140):
                for line in inputs(k):
                    s.at(t + k, 'A', line)
            # Water ends the burning.
            s.at(t + 140, 'A', 'cmd /setblock 0 -60 0 water')
            s.at(t + 143, 'A', 'cmd /setblock 0 -60 0 air')
            s.at(t + 143, 'A', 'cmd /setblock 0 -61 0 grass_block')
        build.extra = 130
        cases[name] = build

    add('an-input-a-tick', 'fire', 'netherrack', lambda k: ['input'])
    add('no-input-for-100', 'fire', 'netherrack', lambda k: ['noinput'] if k < 100 else ['input'])
    add('two-every-second', 'fire', 'netherrack', lambda k: ['noinput'] if k % 2 else ['input', 'input'])
    add('soul-fire', 'soul_fire', 'soul_soil', lambda k: ['input'])
    return cases


def break_time_cases():
    """What moves a break on, and what ends it: stone with a diamond pickaxe takes 6 ticks, dirt by hand 15."""
    at = '-1,-60,0,5'
    cases = {}

    def add(name, block, lines):
        """`lines`: what A sends each tick from the race tick on, idle inputs afterwards."""
        def build(s, t):
            for line in [item(0, 'air'), item(1, 'diamond_pickaxe'), f'cmd /setblock {SPOT_UP} air', f'cmd /setblock {SPOT_UP} {block}', 'cmd /kill @e[type=item]']:
                s.at(t - 21, 'A', line)
            s.at(t - 12, 'A', f'select {int(block == "stone")}')
            for k, line in enumerate(lines):
                for one in line if isinstance(line, list) else [line]:
                    s.at(t + k, 'A', one)
            s.at(t + 42, 'A', STOP)
            s.at(t + 44, 'A', 'cmd /kill @e[type=item]')
        build.extra = 25
        cases[name] = build

    start, on = f'input act=start:{at}', f'input act=continue:{at}'
    silent = ['noinput'] * 10
    for block, before, after in (('stone', 3, 8), ('dirt', 5, 14)):
        begun = [start] + [on] * (before - 1)
        add(f'{block}-steady', block, begun + [on] * after)
        add(f'{block}-start-only', block, [start])
        add(f'{block}-silent-10', block, begun + silent + [on] * after)
        # The inputs of the silence come after it, all in one tick.
        add(f'{block}-silent-10-then-all', block, begun + silent + [[on] * 11] + [on] * after)
        for end, act in (('stop-named', f'stop:{at}'), ('stop-default', 'stop:0,0,0,0'), ('abort-named', f'abort:{at}'), ('abort-default', 'abort:0,0,0,0')):
            add(f'{block}-{end}', block, begun + [f'input act={act}'])
    return cases


ORDERED = {
    'fire': fire_cases, 'break-time': break_time_cases,
    'switch-attack': switch_attack_cases, 'switch-attack-cow': switch_attack_mob_cases, 'switch-use': switch_use_cases, 'switch-place': switch_place_cases,
    'switch-break': switch_break_cases, 'switch-stack': switch_stack_cases, 'command-after-input': command_after_input_cases, 'silent': silent_cases,
}
# What one session plays.
ORDER_CASES = {'switch-hit': ['switch-attack', 'switch-attack-cow'], 'switch-other': ['switch-use', 'switch-place', 'switch-break', 'switch-stack', 'command-after-input'],
               'breaks': ['switch-break', 'switch-stack', 'command-after-input'], 'silent': ['silent'], 'fire': ['fire'], 'break-time': ['break-time'], 'place': ['switch-place'], 'pilot': list(ORDERED)}


def script(case: str, trials: int, edge: float = 3.0) -> str:
    s = Script()

    def run(cases, **reset):
        for n in range(trials):
            for variant, build in cases.items():
                s.trial(case, variant, n, build, **reset)

    if case == 'order':
        run(order_cases())
    elif case == 'queue':
        run(queue_cases())
    elif case == 'lag':
        run(lag_cases())
    elif case == 'both-low':
        run(both_low_cases())
    elif case == 'pairs':
        run(pair_cases())
    elif case == 'model':
        run(model_cases())
    elif case == 'follow-up':
        run(follow_up_cases())
    elif case == 'mutual':
        run(mutual_cases())
    elif case == 'victim-input':
        run(victim_input_cases())
    elif case == 'sprint':
        run(sprint_cases(), a=(-1.0, -60, 0.5), b=(2.0, -60, 0.5))
    elif case.startswith('reach-sweep'):
        bounds = case.split('=')[1].split(':') if '=' in case else ('2.5', '4.5')
        for n in range(trials):
            for variant, (build, d) in reach_sweep_cases(float(bounds[0]), float(bounds[1])).items():
                s.trial('reach-sweep', variant, n, build, b=(A_POS[0] + d, -60, 0.5))
    elif case.startswith('reach-order'):
        edge = float(case.split('=')[1]) if '=' in case else edge
        for n in range(trials):
            for variant, (build, d) in reach_order_cases(edge).items():
                s.trial('reach-order', variant, n, build, b=(A_POS[0] + d, -60, 0.5))
    elif case.startswith('step'):
        # `step=6.75:7.0`: the edges for a player and a cow.
        edges = [float(value) for value in case.split('=')[1].split(':')]
        for n in range(trials):
            for name, whom, at in (('step', 'B', edges[0]), ('step-cow', '@cow', edges[1])):
                for variant, (build, d) in step_cases(at, whom).items():
                    s.trial(name, variant, n, build, b=(A_POS[0] + d, -60, 0.5) if whom == 'B' else (2.5, -60, 6.5))
    elif case.startswith('cow-sweep'):
        low, high = (float(value) for value in case.split('=')[1].split(':'))
        for n in range(trials):
            for hundredths in range(round(low * 100), round(high * 100) + 1, 5):
                def build(s, t, d=hundredths / 100):
                    for line in [*NO_COW, f'cmd /summon cow {A_POS[0] + d:.2f} -60 0.5', *COW]:
                        s.at(t - 20, 'A', line)
                    s.at(t, 'A', 'attack @cow')
                s.trial('cow-sweep', f'd={hundredths / 100:.2f}', n, build, b=(2.5, -60, 6.5))
    elif case in ORDER_CASES:
        for name in ORDER_CASES[case]:
            for n in range(trials):
                for variant, build in ORDERED[name]().items():
                    s.trial(name, variant, n, build)
    elif case == 'burst':
        run(burst_cases())
    elif case == 'two-attackers':
        run(two_attacker_cases())
    elif case == 'window':
        run(window_cases())
    elif case == 'kill':
        run(kill_cases())
    elif case == 'crit':
        run(crit_cases())
    elif case == 'pending':
        run(pending_cases())
    else:
        raise SystemExit(f'unknown case {case}')
    return s.text()
