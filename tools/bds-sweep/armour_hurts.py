"""How armour, enchantments and Resistance take part in what hurts a player, and in the hurt time (for #313 and the combat rows).

    python tools/bds-sweep/armour_hurts.py OUT_DIR
    python tools/bds-sweep/armour_hurts.py --commit OUT_DIR [OUT_DIR ...]

`order_probe` plays it, with an input every tick. `fire`: a player stands in a fire block for 80 ticks with each kind of protection. `one`: a `/damage` of 4 of
each cause, with an iron set and without. `two`: a second hurt four ticks after a first, of other amounts and causes: some go through armour and some do not, so the
amounts before and after it are in another order. Per trial, all times in ms from its first tick: every input sent (`[ms, number]`), every hurt told
(`[ms, cause]`), every `HurtArmor` (`[ms, cause, damage, slots]`), the health (`[ms, last input handled, health]`) and what each piece is worn at the end.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / 'movement-diff')]
import pvp_race  # noqa: E402
import pvp_race_scripts as scripts  # noqa: E402

SLOTS = {'head': 'helmet', 'chest': 'chestplate', 'legs': 'leggings', 'feet': 'boots'}
IRON = [f'cmd /replaceitem entity RaceA slot.armor.{slot} 0 iron_{piece}' for slot, piece in SLOTS.items()]
NONE: list[str] = []
WORN = {
    'nothing': NONE, 'iron set': IRON, 'iron chestplate': IRON[1:2],
    'chestplate, Protection IV': ['cmd /loot replace entity RaceA slot.armor.chest 0 loot "movement/iron_chestplate_protection_4"'],
    'chestplate, Fire Protection IV': ['cmd /loot replace entity RaceA slot.armor.chest 0 loot "movement/iron_chestplate_fire_protection_4"'],
    'Resistance I': ['cmd /effect RaceA resistance 60 0 true'], 'Resistance IV': ['cmd /effect RaceA resistance 60 3 true'], 'Resistance V': ['cmd /effect RaceA resistance 60 4 true'],
}
CAUSES = ['entity_attack', 'projectile', 'fire', 'fire_tick', 'lava', 'magic', 'fall', 'contact']
# (amount, cause) of the first and of the second hurt; `fist` is a blow of another player.
PAIRS = [((4, 'entity_attack'), (4, 'entity_attack')), ((4, 'entity_attack'), (3, 'entity_attack')), ((4, 'entity_attack'), (6, 'entity_attack')), ((4, 'projectile'), (4, 'entity_attack')),
         ((4, 'entity_attack'), (4, 'projectile')), ((4, 'entity_attack'), (3, 'magic')), ((4, 'entity_attack'), (1, 'magic')), ((4, 'entity_attack'), (4, 'magic')), ((2, 'magic'), (4, 'entity_attack')),
         ((2, 'magic'), (6, 'entity_attack')), ((1, 'fire'), (1, 'fire_tick')), ((1, 'fire_tick'), (1, 'fire')), ((2, 'fire'), (1, 'fire_tick')), ((1, 'fire_tick'), (2, 'fire')),
         ((1, 'fire'), (1, 'fist')), ((2, 'entity_attack'), (1, 'fist')), ((1, 'magic'), (1, 'fist'))]


def script() -> str:
    s = scripts.Script()

    def trial(case, name, n, wear, lines, length):
        def build(s_, t):
            for slot in SLOTS:
                s_.at(t - 21, 'A', f'cmd /replaceitem entity RaceA slot.armor.{slot} 0 air')
            for line in wear:
                s_.at(t - 20, 'A', line)
            s_.at(t - 16, 'A', 'cmd /effect RaceA instant_health 1 10 true')
            for tick, who, line in lines:
                s_.at(t + tick, who, line)
            # Any transaction has BDS send the whole inventory, the worn armour with it. Nobody is in reach.
            s_.at(t + length, 'A', 'attack C')
        build.extra = max(0, length - 15)
        s.trial(case, name.replace(' ', '_'), n, build, b=(2.5, -60, 0.5), c=(2.5, -60, 25.5))

    for n in range(2):
        for fire, floor in (('fire', 'netherrack'), ('soul_fire', 'soul_soil')):
            for name, wear in WORN.items():
                lines = [(-19, 'A', 'cmd /gamerule dofiretick false'), (-19, 'A', f'cmd /setblock 0 -61 0 {floor}'), (0, 'A', f'cmd /setblock 0 -60 0 {fire}'),
                         (80, 'A', 'cmd /setblock 0 -60 0 water'), (83, 'A', 'cmd /setblock 0 -60 0 air')]
                trial('fire', f'{fire}, {name}', n, wear, lines, 86)
        for worn in ('nothing', 'iron set'):
            damage = lambda amount, cause: 'attack A' if cause == 'fist' else f'cmd /damage RaceA {amount} {cause}'  # noqa: E731
            for cause in CAUSES:
                trial('one', f'4 {cause}, {worn}', n, WORN[worn], [(0, 'B', damage(4, cause))], 12)
            for first, second in PAIRS:
                trial('two', f'{first[0]} {first[1]} then {second[0]} {second[1]}, {worn}', n, WORN[worn], [(0, 'B', damage(*first)), (4, 'B', damage(*second))], 16)
    return s.text()


def read(events: Path) -> dict[str, list]:
    table: dict[str, list] = {}
    me, now, start = '1', None, 0
    for line in events.open(encoding='utf-8'):
        record = json.loads(line)
        if 'mark' in record:
            if record['mark'].startswith('runtime id A'):
                me = record['mark'].split()[-1]
            elif 'variant=' in record['mark']:
                now, start = {'inputs': [], 'hurts': [], 'HurtArmor': [], 'health': [], 'worn': None}, record['t_us']
                table.setdefault(record['mark'].split('variant=')[1].split(' trial=')[0].replace('_', ' ').replace('entity attack', 'entity_attack'), []).append(now)
                race = record['tick']
            continue
        if now is None or record['player'] != 'A' or record['tick'] - race > 95:
            continue
        ms, name, debug = round((record['t_us'] - start) / 1000), record['name'], record['debug']
        if record['dir'] == 'c2s':
            if name == 'PlayerAuthInputPacket' and now['worn'] is None:
                now['inputs'].append([ms, int(re.search(r'inputtick: (\d+)', debug)[1])])
        elif name == 'HurtArmorPacket':
            now['HurtArmor'].append([ms, *(int(re.search(rf'{field}: (-?\d+)', debug)[1]) for field in ('cause', 'damage', 'armor_slots'))])
        elif name == 'InventoryContentPacket' and 'container_id: 120' in debug and now['worn'] is None:
            # `Damage` of each piece: an int behind its name.
            pieces = debug.split('SerializedData { id: ')[1:5]
            now['worn'] = [wear(piece) for piece in pieces]
        elif f'actor_runtime_id: {me} ' in debug and now['worn'] is None:
            if name == 'ActorEventPacket' and (hurt := re.search(r'event_id: Hurt, data: (-?\d+)', debug)):
                now['hurts'].append([ms, int(hurt[1])])
            if name == 'UpdateAttributesPacket' and (health := re.search(r'current_value: ([-\d.e]+)(?:(?!current_value).)*?name: "minecraft:health"', debug)):
                now['health'].append([ms, int(re.search(r'inputtick: (\d+)', debug)[1]), round(float(health[1]), 4)])
    return table


def wear(piece: str) -> int | None:
    """How far a worn piece is worn, from the `Debug` form of its item; nothing if the slot is empty."""
    if piece.startswith('0,'):
        return None
    data = re.search(r'user_data_buffer: b"((?:[^"\\]|\\.)*)"', piece)[1].encode().decode('unicode_escape').encode('latin-1')
    at = data.find(b'Damage')
    return int.from_bytes(data[at + 6:at + 10], 'little', signed=True) if at >= 0 else 0


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('out', type=Path, nargs='?')
    parser.add_argument('--commit', type=Path, nargs='+')
    args = parser.parse_args()
    if args.commit:
        import backlog_tables
        table: dict[str, list] = {}
        for folder in args.commit:
            for name, rows in read(folder / 'events.jsonl').items():
                table.setdefault(name, []).extend(rows)
        text = '{\n' + ',\n'.join(f' {json.dumps(name)}: [\n' + ',\n'.join('  ' + json.dumps(row, separators=(',', ':')) for row in rows) + '\n ]' for name, rows in table.items()) + '\n}\n'
        backlog_tables.commit('technical_armour_hurts', 'technical/armour_hurts.json', text, len(table), args.commit,
                              'tools/bds-sweep/armour_hurts.py: a player in a fire block with each kind of protection, single hurts of 4 by cause, and pairs of hurts four ticks apart, natural regeneration off, an input every '
                              'tick; two trials a session. ms from the trial\'s first tick: inputs sent, hurts told, HurtArmor, health with the last input handled; `worn`: the wear of helmet, chestplate, leggings and boots at the end')
        return
    from bds_run import install_gear
    args.out.parent.mkdir(parents=True, exist_ok=True)
    plan = args.out.with_suffix('.txt')
    plan.write_text(script(), encoding='utf-8', newline='\n')
    code = pvp_race.run(plan.resolve(), args.out.resolve(), 900, prepare=lambda world: install_gear({'scenarios': [], 'worn': WORN}, world))
    print('probe exit', code)
    for name, rows in read(args.out / 'events.jsonl').items():
        print(name, '|', '; '.join(f"{[cause for _, cause in row['hurts']]} {[health for *_, health in row['health']]} worn {row['worn']} HurtArmor {[tuple(told[1:]) for told in row['HurtArmor']]}" for row in rows)[:300])


if __name__ == '__main__':
    main()
