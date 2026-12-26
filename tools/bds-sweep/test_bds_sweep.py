"""Tests for the BDS-free parts of the sweep harness.

    python -m unittest discover -s tools/bds-sweep -p "test_*.py"
"""

import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import base64  # noqa: E402

import armor  # noqa: E402
import authority_fixture  # noqa: E402
import bds_runtime  # noqa: E402
import breaking_fixture  # noqa: E402
import combat_fixture  # noqa: E402
import experience_table  # noqa: E402
import items6_table  # noqa: E402
import food_table  # noqa: E402
import gameplay_tables  # noqa: E402
import capture  # noqa: E402
import commit_fixtures  # noqa: E402
import commit_protocol_fixtures  # noqa: E402
import effects_fixture  # noqa: E402
import enchanting  # noqa: E402
import hazards  # noqa: E402
import knockback_fixture  # noqa: E402
import light  # noqa: E402
import mob_fixture  # noqa: E402
import sleeping_fixture  # noqa: E402
import leveldb_append  # noqa: E402
import leveldb_read  # noqa: E402
import native  # noqa: E402
import pick_table  # noqa: E402
import player_fixture  # noqa: E402
import player_relay_fixture  # noqa: E402
import player_script  # noqa: E402
import protocol_probe  # noqa: E402
import pvp_fixture  # noqa: E402
import pvp_items  # noqa: E402
import range_fixture  # noqa: E402
import recipes  # noqa: E402
import replay  # noqa: E402
import replay_wire  # noqa: E402
import replication_fixture  # noqa: E402
import scenarios  # noqa: E402
import sight  # noqa: E402
import spawn_bonus_fixture  # noqa: E402
import subchunk_fixture  # noqa: E402
import subchunk_roundtrip  # noqa: E402
import tool_use_fixture  # noqa: E402
import summarize  # noqa: E402
import sweep  # noqa: E402
import unbreaking_table  # noqa: E402


class LootTableFit(unittest.TestCase):
    def test_identical_samples_fit_exactly_without_weights(self):
        table, fit = summarize.loot_table({'minecraft:cobblestone@0x1': 200})
        self.assertEqual(fit, 'exact')
        self.assertEqual(table, {'pools': [{'rolls': 1, 'entries': [
            {'type': 'item', 'name': 'minecraft:cobblestone'}]}]})

    def test_varied_samples_become_weighted_entries_per_item(self):
        # Fortune-like: separate one-item stacks, sometimes nothing.
        outcomes = {'': 1, 'minecraft:diamond@0x1': 2, 'minecraft:diamond@0x1;minecraft:diamond@0x1': 1,
                    'minecraft:dye@4x3': 1}
        table, fit = summarize.loot_table(outcomes)
        self.assertEqual(fit, 'empirical')
        diamond, dye = table['pools']
        self.assertEqual(diamond['entries'], [
            {'type': 'empty', 'weight': 2},
            {'type': 'item', 'name': 'minecraft:diamond', 'weight': 2},
            {'type': 'item', 'name': 'minecraft:diamond', 'weight': 1,
             'functions': [{'function': 'set_count', 'count': 2}]},
        ])
        self.assertEqual(dye['entries'][1], {
            'type': 'item', 'name': 'minecraft:dye', 'weight': 1,
            'functions': [{'function': 'set_count', 'count': 3}, {'function': 'set_data', 'data': 4}]})
        # Every pool's weights cover all samples.
        for pool in table['pools']:
            self.assertEqual(sum(entry['weight'] for entry in pool['entries']), 5)


class Repeatability(unittest.TestCase):
    def sweep_dir(self, root: Path, name: str, rows: list[dict]) -> Path:
        path = root / name
        path.mkdir()
        (path / 'job.json').write_text(json.dumps({'items': [{'key': r['key']} for r in rows]}))
        (path / 'results.jsonl').write_text(''.join(json.dumps(r) + '\n' for r in rows))
        return path

    def test_deterministic_cells_must_match_and_noise_is_tolerated(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            a = self.sweep_dir(root, 'a', [
                {'key': 'stone|hand', 'outcomes': {'': 200}},
                {'key': 'gravel|hand', 'outcomes': {'minecraft:flint@0x1': 21, 'minecraft:gravel@0x1': 179}},
            ])
            b = self.sweep_dir(root, 'b', [
                {'key': 'stone|hand', 'outcomes': {'minecraft:cobblestone@0x1': 200}},
                {'key': 'gravel|hand', 'outcomes': {'minecraft:flint@0x1': 26, 'minecraft:gravel@0x1': 174}},
            ])
            report = summarize.compare(a, b)
        self.assertEqual(report['deterministic_cells'], 1)
        self.assertEqual(report['random_cells'], 1)
        self.assertEqual(len(report['mismatches']), 1)
        self.assertTrue(report['mismatches'][0].startswith('deterministic stone|hand'))

    def test_unfinished_sweep_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            (path / 'job.json').write_text(json.dumps({'items': [{'key': 'a'}, {'key': 'b'}]}))
            (path / 'results.jsonl').write_text(json.dumps({'key': 'a'}) + '\n')
            with self.assertRaises(SystemExit):
                summarize.results(path)


class NativeNbt(unittest.TestCase):
    def test_compound_names_are_read_before_payloads(self):
        # "" { name: "minecraft:stone", states: { growth: int 7 } }, network
        # little endian (varint lengths, zigzag int).
        data = bytes([0x0a, 0x00, 0x08, 0x04]) + b'name' + bytes([0x0f]) + b'minecraft:stone'
        data += bytes([0x0a, 0x06]) + b'states' + bytes([0x03, 0x06]) + b'growth' + bytes([0x0e, 0x00, 0x00])
        reader = native._Reader(data)
        self.assertEqual(reader.byte(), 10)
        reader.string()
        self.assertEqual(reader.payload(10), {'name': 'minecraft:stone', 'states': {'growth': 7}})


class ToolSets(unittest.TestCase):
    def test_correct_tool_tiers_wrong_tool_shears_and_enchants(self):
        mining = {'minecraft:diamond_ore': {'effective': ['pickaxe'], 'harvest': ['pickaxe'], 'level': 2}}
        keys = [sweep.tool_key(t) for t in sweep.tools_for('minecraft:diamond_ore', mining)]
        self.assertEqual(keys, [
            'hand', 'wooden_pickaxe', 'stone_pickaxe', 'copper_pickaxe', 'iron_pickaxe', 'golden_pickaxe',
            'diamond_pickaxe', 'netherite_pickaxe', 'diamond_axe', 'shears', 'diamond_pickaxe+silk_touch1',
            'diamond_pickaxe+fortune1', 'diamond_pickaxe+fortune2', 'diamond_pickaxe+fortune3'])

    def test_blocks_without_a_tool_use_the_pickaxe_for_enchants(self):
        keys = [sweep.tool_key(t) for t in sweep.tools_for('minecraft:glass', {})]
        self.assertEqual(keys, ['hand', 'diamond_pickaxe', 'shears', 'diamond_pickaxe+silk_touch1',
                                'diamond_pickaxe+fortune1', 'diamond_pickaxe+fortune2',
                                'diamond_pickaxe+fortune3'])

    def test_state_keys_are_sorted_and_typed(self):
        self.assertEqual(sweep.state_key('minecraft:oak_log', {'pillar_axis': 'y', 'a': 1, 'b': False}),
                         'minecraft:oak_log[a=1,b=false,pillar_axis="y"]')


class CommandFeedback(unittest.TestCase):
    def test_commands_take_the_last_segment_above_them(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / 'commands.txt'
            lines = ['# intro', '/a', '# segment: one', '', '/b', '#note', '/c', '# segment: two', '/d']
            script.write_text('\n'.join(lines) + '\n', encoding='utf-8')
            self.assertEqual(commit_fixtures.script_segments(script),
                             [('', '/a'), ('one', '/b'), ('one', '/c'), ('two', '/d')])

    def test_world_packets_count_only_on_the_platform_or_at_the_origin(self):
        relevance = commit_fixtures.Relevance.__new__(commit_fixtures.Relevance)
        relevance.player_runtime, relevance.player_unique = 1, -5
        relevance.runtime, relevance.unique = {1}, {-5}
        event = {'position': {'x': 0.0, 'y': 0.0, 'z': 0.0}, 'event_id': 3001, 'data': 65535}
        self.assertTrue(relevance.keep('/weather rain', 'LevelEventPacket', event, 30))
        far = dict(event, position={'x': 100.5, 'y': 64.0, 'z': -28.5})
        self.assertFalse(relevance.keep('/weather rain', 'LevelEventPacket', far, 30))
        other = {'target_runtime_id': {'actor_runtime_id': 9}}
        self.assertFalse(relevance.keep('/time query day', 'SetActorDataPacket', other, 30))
        added = {'target_runtime_id': {'actor_runtime_id': 9}, 'target_actor_id': {'actor_unique_id': -9}}
        self.assertTrue(relevance.keep('/execute align xyz run summon pig ~ ~ ~', 'AddActorPacket', added, 50))
        self.assertTrue(relevance.keep('/damage @e 1', 'SetActorDataPacket', other, 30))
        self.assertFalse(relevance.keep('/damage @e 1', 'SetActorDataPacket', other, 400))
        self.assertFalse(relevance.keep('/say hi', 'NetworkChunkPublisherUpdatePacket', {}, 30))
        # A second client's own actor packets are kept from its point of view.
        alice = {'target_runtime_id': {'actor_runtime_id': 2}}
        self.assertFalse(relevance.keep('/effect @a speed', 'MobEffectPacket', alice, 400))
        self.assertTrue(relevance.keep('/effect @a speed', 'MobEffectPacket', alice, 400, viewer=2))
        self.assertTrue(relevance.keep('/effect @a speed', 'MobEffectPacket',
                                       {'runtime_entity_id': {'actor_runtime_id': 1}}, 30, viewer=2))

    def test_console_lines_become_records_without_timestamps(self):
        lines = ['[2026-11-10 16:24:48:388 INFO] §aList of all ticking areas in current dimension',
                 '- area1: 0 0 0 to 15 0 15', '1/10 ticking areas in use.',
                 ' [2026-11-10 16:24:32:789 ERROR] Syntax error: Unexpected "x": at "y"',
                 '[2026-11-10 16:24:34:382 INFO] There are 0/2 players online:', '']
        self.assertEqual(commit_fixtures.console_records(['stray line'] + lines), [
            {'level': 'INFO', 'text': '§aList of all ticking areas in current dimension\n'
                                      '- area1: 0 0 0 to 15 0 15\n1/10 ticking areas in use.'},
            {'level': 'ERROR', 'text': 'Syntax error: Unexpected "x": at "y"'},
            {'level': 'INFO', 'text': 'There are 0/2 players online:\n'},
        ])

    def test_directives_are_steps_of_their_segment(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / 'commands.txt'
            lines = ['# segment: two', '!join Alice', '/tp Alice 8 200 8', '!console kick Alice', '!leave Alice']
            script.write_text('\n'.join(lines) + '\n', encoding='utf-8')
            self.assertEqual([c for _, c in commit_fixtures.script_segments(script)], lines[1:])


class HeldAndEffectVariants(unittest.TestCase):
    def args(self, **overrides):
        import argparse
        values = dict(kind='mining', variants='tools', items='slice', blocks='slice', trials=1, mine_ticks=600,
                      gap=0, gamemode=None)
        values.update(overrides)
        return argparse.Namespace(**values)

    def test_non_tool_diggers_are_the_mining_class_items_without_a_digger_tag(self):
        names = sweep.non_tool_diggers()
        for expected in ('minecraft:apple', 'minecraft:bow', 'minecraft:iron_chestplate', 'minecraft:wooden_spear',
                         'minecraft:music_disc_13', 'minecraft:bundle'):
            self.assertIn(expected, names)
        for tool in ('minecraft:iron_pickaxe', 'minecraft:shears', 'minecraft:iron_sword', 'minecraft:dirt',
                     'minecraft:glow_stick'):
            self.assertNotIn(tool, names)

    def test_held_items_follow_a_three_trial_hand_reference_per_block(self):
        items = sweep.mining_items(self.args(variants='held', items='minecraft:apple,minecraft:bow',
                                             blocks='minecraft:dirt'))
        self.assertEqual([(i['key'], i['repeats']) for i in items], [
            ('minecraft:dirt[]|hand', 3), ('minecraft:dirt[]|apple', 1), ('minecraft:dirt[]|bow', 1)])
        self.assertEqual(items[2]['tool'], {'item': 'minecraft:bow'})

    def test_the_default_held_set_adds_every_tool_off_the_slice_blocks(self):
        items = sweep.mining_items(self.args(variants='held'))
        keys = {i['key'] for i in items}
        self.assertIn('minecraft:dirt[]|wooden_pickaxe', keys)
        self.assertIn('minecraft:netherrack[]|mace', keys)
        self.assertNotIn('minecraft:oak_leaves[persistent_bit=false,update_bit=false]|wooden_hoe', keys)
        self.assertIn('minecraft:oak_leaves[persistent_bit=false,update_bit=false]|apple', keys)

    def test_effect_levels_are_zero_based_amplifiers_on_the_hand(self):
        items = sweep.mining_items(self.args(variants='effects', trials=3))
        keys = {i['key']: i['commands'] for i in items}
        self.assertEqual(keys['minecraft:stone[]|hand+haste3'], ['effect {player} haste 1000 2 true'])
        self.assertEqual(keys['minecraft:dirt[]|hand+mining_fatigue2'],
                         ['effect {player} mining_fatigue 1000 1 true'])
        self.assertTrue(all(i['tool'] is None and i['repeats'] == 3 for i in items))

    def test_capture_cells_cover_every_breaking_situation_once(self):
        items = {i['key']: i for i in sweep.mining_items(self.args(variants='capture', mine_ticks=600))}
        self.assertEqual(len(items), 9)
        self.assertTrue(all(i['repeats'] == 1 for i in items.values()))
        self.assertEqual(items['minecraft:dirt[]|hand+predict10']['predict_after'], 10)
        self.assertEqual(items['minecraft:dirt[]|hand+abort5']['max_ticks'], 5)
        self.assertEqual(items['minecraft:dirt[]|hand+stone_above']['cleanup'], ['setblock 1 -58 0 air'])
        self.assertEqual(items['minecraft:stone[]|diamond_pickaxe']['tool'], {'item': 'minecraft:diamond_pickaxe'})

    def test_spears_join_the_attack_list_with_their_gap(self):
        items = sweep.attack_items(self.args(kind='attack', items='spears', gap=20))
        self.assertEqual(items[0], {'key': 'hand', 'tool': None})
        spears = [i for i in items if 'gap' in i]
        self.assertEqual([i['key'] for i in spears], [f'{tier}_spear' for tier in sweep.TIERS])
        self.assertTrue(all(i['gap'] == 20 for i in spears))


class ArmorWear(unittest.TestCase):
    def test_every_armour_piece_in_its_measured_slot(self):
        import argparse
        items = sweep.armor_wear_items(argparse.Namespace(items='slice'))
        slots = {item['item']: item['slot'] for item in items}
        self.assertEqual(slots['minecraft:iron_chestplate'], 'chest')
        self.assertEqual(slots['minecraft:turtle_helmet'], 'head')
        self.assertNotIn(None, slots)

    def test_summary_keys_wear_by_damage_amount(self):
        with tempfile.TemporaryDirectory() as tmp:
            sweep_dir = Path(tmp) / 'wear'
            sweep_dir.mkdir()
            (sweep_dir / 'job.json').write_text(json.dumps({'items': [{'key': 'minecraft:iron_boots'}]}))
            row = {'key': 'minecraft:iron_boots', 'item': 'minecraft:iron_boots', 'slot': 'feet',
                   'hits': [{'damage': 4, 'before': 0, 'after': 1, 'wear': 1},
                            {'damage': 8, 'before': 1, 'after': 3, 'wear': 2}]}
            (sweep_dir / 'results.jsonl').write_text(json.dumps(row) + '\n')
            (sweep_dir / 'runs.jsonl').write_text(json.dumps({'status': 'done'}) + '\n')
            written = {}
            with (mock.patch.object(summarize, 'write', lambda relative, value: written.setdefault(relative, value)),
                  mock.patch.object(summarize, 'update_manifest', lambda family, entry: None),
                  mock.patch.object(summarize, 'harness_revision', lambda: 'test')):
                summarize.summarize_armor_wear(sweep_dir)
        self.assertEqual(written['armor_wear.json'],
                         {'minecraft:iron_boots': {'slot': 'feet', 'wear': {'4': 1, '8': 2}}})


class PlantSoils(unittest.TestCase):
    def test_the_committed_soils_are_what_the_generator_writes(self):
        updates = summarize.MEASURED / 'block_updates'
        rows = json.loads((updates / 'soils.json').read_text(encoding='utf-8'))['rows']
        soils = summarize.plant_soils('soils', rows)
        self.assertEqual(soils, json.loads((updates / 'plant_soils.json').read_text(encoding='utf-8')))
        for plant in ('minecraft:cactus', 'minecraft:cactus_flower'):
            self.assertIn('minecraft:cactus', soils['plants'][plant])


class Wear(unittest.TestCase):
    def test_wear_is_the_damage_each_trial_added_and_none_once_broken(self):
        trials = [{'held_after': {'item': 'minecraft:golden_sword', 'damage': 1}},
                  {'held_after': {'item': 'minecraft:golden_sword', 'damage': 3}},
                  {'held_after': None}]
        self.assertEqual(summarize.wear_per_trial({'item': 'minecraft:golden_sword', 'damage': 0}, trials),
                         [1, 2, None])


def record(direction, packet_id, name, payload, seq=0):
    return {'seq': seq, 't_ms': seq, 'dir': direction, 'id': packet_id, 'name': name, 'hex': payload.hex()}


def auth_input(tick):
    """A PlayerAuthInput laid out as `combat_fixture.input_tick` reads it."""
    return bytes([144, 1]) + bytes(32) + bytes([0, 0, 0, 0]) + bytes(8) + bytes([tick])


class CombatFixture(unittest.TestCase):
    def test_windows_keep_inputs_actions_and_answers_but_not_ambient_sounds(self):
        sound = lambda name: bytes([123, len(name)]) + name  # noqa: E731
        rows = [
            record('c2s', 144, 'PlayerAuthInputPacket', auth_input(5)),
            record('c2s', 30, 'InventoryTransactionPacket', bytes([30])),
            record('c2s', 144, 'PlayerAuthInputPacket', auth_input(10)),
            record('c2s', 30, 'InventoryTransactionPacket', bytes([30])),
            record('s2c', 123, 'LevelSoundEventPacket', sound(b'item.iron_spear.attack_miss')),
            record('s2c', 123, 'LevelSoundEventPacket', sound(b'ambient')),
            record('s2c', 29, 'UpdateAttributesPacket', bytes([29, 1])),
            record('s2c', 29, 'UpdateAttributesPacket', bytes([29, 4])),
            record('s2c', 39, 'SetActorDataPacket', bytes([39, 1])),
            record('s2c', 13, 'AddActorPacket', bytes([13, 8])),
        ]
        kept = combat_fixture.cut(rows, windows=[(8, 20)])
        self.assertEqual([(r['name'], r['input']) for r in kept], [
            ('PlayerAuthInputPacket', 10), ('InventoryTransactionPacket', 10), ('LevelSoundEventPacket', 10),
            ('UpdateAttributesPacket', 10), ('SetActorDataPacket', 10), ('AddActorPacket', 10)])
        self.assertEqual(kept[3]['hex'], '1d04', "only other actors' attributes")

    def test_commands_keep_one_command_and_the_output_answering_each(self):
        request = lambda text: bytes([77, len(text)]) + text  # noqa: E731
        rows = [
            record('c2s', 77, 'CommandRequestPacket', request(b'/replaceitem entity @s slot.weapon.mainhand 0 iron_spear')),
            record('c2s', 77, 'CommandRequestPacket', request(b'/enchant @s sharpness 1')),
            record('s2c', 79, 'CommandOutputPacket', bytes([79, 1])),
            record('s2c', 79, 'CommandOutputPacket', bytes([79, 2])),
        ]
        kept = combat_fixture.cut(rows, commands='enchant')
        self.assertEqual([r['hex'] for r in kept], [request(b'/enchant @s sharpness 1').hex(), '4f02'])


class ExperienceTable(unittest.TestCase):
    def test_breaks_take_the_tool_the_script_gave_last(self):
        script = '\n'.join([
            '# comment',
            '30 /give @s netherite_pickaxe',
            '32 /enchant @s efficiency 5',
            '40 /setblock 1 -59 0 coal_ore',
            '50 /clear @s',
            '60 /setblock 1 -59 0 coal_ore',
            '61 /setblock 9 9 9 stone',
        ])
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'script.txt'
            path.write_text(script, encoding='utf-8')
            breaks = experience_table.schedule(path)
        self.assertEqual(breaks, [(40, 'minecraft:coal_ore', 'netherite_pickaxe+efficiency5'),
                                  (60, 'minecraft:coal_ore', 'hand')])


class BreakingFixture(unittest.TestCase):
    @staticmethod
    def rows(*specs):
        return [{'seq': i, 't_ms': t, 'dir': d, 'id': packet_id, 'name': name, 'hex': payload}
                for i, (t, d, packet_id, name, payload) in enumerate(specs)]

    def test_the_observer_is_moved_onto_the_players_clock_and_inputs(self):
        player = self.rows(
            (1000, 'c2s', 144, 'PlayerAuthInputPacket', '80'),
            (1040, 's2c', 21, 'UpdateBlockPacket', 'aa'),
            (1050, 'c2s', 144, 'PlayerAuthInputPacket', '81'),
            (1090, 's2c', 21, 'UpdateBlockPacket', 'bb'),
            (1100, 'c2s', 144, 'PlayerAuthInputPacket', '82'),
        )
        observer = self.rows(
            (3040, 's2c', 21, 'UpdateBlockPacket', 'aa'),
            (3060, 's2c', 123, 'LevelSoundEventPacket', 'cc'),
            (3090, 's2c', 21, 'UpdateBlockPacket', 'bb'),
            (3095, 's2c', 30, 'InventoryTransactionPacket', 'dd'),
        )
        # The inputs' ticks, without encoding real PlayerAuthInputs.
        with mock.patch.object(breaking_fixture, 'input_tick', int):
            self.assertEqual(breaking_fixture.clock_offset(player, observer), -2000)
            out = breaking_fixture.cut_observer(player, observer, [(80, 90)])
        self.assertEqual([(r['dir'], r['input'], r['t_ms'], r['hex']) for r in out],
                         [('s2o', 80, 1040, 'aa'), ('s2o', 81, 1060, 'cc'), ('s2o', 81, 1090, 'bb')])

    def test_captures_without_a_common_block_update_are_not_aligned(self):
        with self.assertRaises(SystemExit):
            breaking_fixture.clock_offset(self.rows((0, 's2c', 21, 'UpdateBlockPacket', 'aa')),
                                          self.rows((0, 's2c', 21, 'UpdateBlockPacket', 'bb')))

    def test_windows_parse(self):
        self.assertEqual(breaking_fixture.parse_windows('80-110,120-130'), [(80, 110), (120, 130)])


class FoodTable(unittest.TestCase):
    def test_each_use_runs_to_the_clear_after_it(self):
        script = '\n'.join([
            '# comment',
            '50 /effect @s hunger 6 63 true',
            '175 /effect @s clear',
            '177 /give @s apple 1 0',
            '180 use',
            '220 /effect @s clear',
            '225 /effect @s clear',
            '230 /give @s suspicious_stew 1 5',
            '235 use',
            '275 /effect @s clear',
        ])
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'script.txt'
            path.write_text(script, encoding='utf-8')
            foods = food_table.schedule(path)
        self.assertEqual(foods, [(180, 220, 'apple', 0), (235, 275, 'suspicious_stew', 5)])


class RuntimeSlotTest(unittest.TestCase):
    def test_only_processes_from_this_server_folder_belong_to_the_runtime(self):
        server = Path(tempfile.gettempdir()) / 'slot1' / 'server'
        self.assertTrue(bds_runtime.process_in_runtime(str(server / 'bedrock_server.exe'), server))
        other = Path(tempfile.gettempdir()) / 'slot2' / 'server' / 'bedrock_server.exe'
        self.assertFalse(bds_runtime.process_in_runtime(str(other), server))
        self.assertTrue(bds_runtime.process_in_runtime('?', server))

    def test_session_ports_follow_the_runtime_port(self):
        properties = bds_runtime.base_properties('level')
        self.assertEqual(properties['server-port'], bds_runtime.PORT)
        self.assertEqual(properties['server-portv6'], bds_runtime.PORT + 1)
        self.assertEqual(properties['enable-lan-visibility'], 'false')
        self.assertEqual(bds_runtime.ADDR, f'127.0.0.1:{bds_runtime.PORT}')

    def test_a_session_that_fell_behind_is_known(self):
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / 'bds.log'
            bds = bds_runtime.Bds({}, log, endstone=False)
            asked = []
            bds.command = asked.append
            bds.lines.put('[2026-12-26 13:44:18:501 INFO] Game time is 1000')
            clock, tick = bds._game_time()
            self.assertEqual((asked, tick), (['time query gametime'], 1000))
            for ticks, kept in ((1000 + 20 * 60, True), (1000 + 19 * 60, False)):
                bds._started = (clock - 60, 1000)
                bds.lines.put(f'[2026-12-26 13:45:18:501 INFO] Game time is {ticks}')
                bds._measure_pace()
                self.assertEqual(bds_runtime.kept_pace(Path(folder)), kept)

    def test_the_version_decides_the_transport(self):
        def session(**env: str) -> dict:
            code = ('import json, bds_runtime as r; print(json.dumps([r.CLIENT_ADDRESS, r.base_properties("level"), '
                    'r.EXPECTED_VERSION, r.CAPTURES.name]))')
            clean = {key: value for key, value in os.environ.items() if not key.startswith('BDS_')}
            out = subprocess.run([sys.executable, '-c', code], cwd=Path(bds_runtime.__file__).parent,
                                 env={**clean, 'BDS_PORT': '19140', **env}, capture_output=True, text=True, check=True)
            return json.loads(out.stdout)

        # The recordings of 1.26.51 stay repeatable: nothing new is said to the client or the server.
        address, properties, version, captures = session()
        self.assertEqual((address, version, captures), (['--addr', '127.0.0.1:19140'], '26.51', '1.26.51'))
        self.assertEqual(properties['server-portv6'], 19141)
        self.assertFalse({'transport', 'server-ip', 'server-udp-ports', 'allow-list'} & set(properties))

        address, properties, version, captures = session(BDS_VERSION='1.26.71')
        self.assertEqual(address, ['--addr', '127.0.0.1:19140', '--transport', 'nethernet'])
        self.assertEqual((version, captures), ('26.71', '1.26.71'))
        self.assertEqual((properties['server-ip'], properties['server-udp-ports']), ('127.0.0.1', 19140))
        self.assertFalse({'transport', 'server-portv6'} & set(properties))

        address, properties, *_ = session(BDS_TRANSPORT='nethernet')
        self.assertEqual((address[-1], properties['transport']), ('nethernet', 'nethernet'))


class Replay(unittest.TestCase):
    """When a scene played on another version says the same, and when it cannot know."""

    def test_break_times_may_be_a_tick_off_where_that_hides_nothing(self):
        def cell(*ticks: int) -> dict:
            return {'ticks': list(ticks), 'median': sorted(ticks)[1]}
        self.assertEqual(replay.ticks(cell(17, 18, 17), cell(18, 18, 17))[0], 'same')
        self.assertEqual(replay.ticks(cell(71, 71, 71), cell(49, 49, 49)), ('differs', '71 -> 49 ticks'))
        self.assertEqual(replay.ticks(cell(3, 3, 3), cell(3, 3, 3))[0], 'same')
        self.assertEqual(replay.ticks(cell(3, 3, 3), cell(4, 4, 4))[0], 'luck')

    def test_counts_are_two_samples_of_one_chance(self):
        def draw(hits: int, of: int) -> dict:
            return {'': of - hits, 'seed': hits}
        self.assertEqual(replay.counts({'x': 400}, {'x': 400}, 1000)[0], 'same')
        self.assertEqual(replay.counts({'x': 400}, {'y': 400}, 1000)[0], 'differs')
        # One in twenty of 400: luck cannot be told from a half.
        self.assertEqual(replay.counts(draw(20, 400), draw(14, 400), 1)[0], 'luck')
        # The same chance in 20,000: a half is a change, a little more or less is not.
        self.assertEqual(replay.counts(draw(1000, 20000), draw(1030, 20000), 1)[0], 'same')
        self.assertEqual(replay.counts(draw(1000, 20000), draw(500, 20000), 1)[0], 'differs')

    def test_a_right_rule_passes_and_a_halved_one_does_not(self):
        import random
        rng = random.Random(1)
        def draw(chance: float) -> dict:
            hits = sum(rng.random() < chance for _ in range(2000))
            return {'': 2000 - hits, 'seed': hits}
        alike = [replay.counts(draw(0.2), draw(0.2), 1)[0] for _ in range(300)]
        self.assertLessEqual(alike.count('differs'), 2)
        self.assertGreater(alike.count('same'), 290)
        halved = [replay.counts(draw(0.2), draw(0.1), 1)[0] for _ in range(100)]
        self.assertEqual(halved.count('differs'), 100)

    def test_a_script_differs_only_by_what_every_run_shows(self):
        from collections import Counter
        pig = 'AddActorPacket {"baby": false}'
        old = [Counter({'CommandOutputPacket {"id": "set"}': 1, pig: 1})] * 2
        new = Counter({'CommandOutputPacket {"id": "clock.set"}': 1, pig: 1})
        result, why, steady = replay_wire.compare(old, [new])
        self.assertEqual((result, why, steady), ('differs', ['CommandOutputPacket.id: "set" -> "clock.set"'], 2))
        # A pig that is young once and not the next time is luck.
        young = Counter({'CommandOutputPacket {"id": "set"}': 1, 'AddActorPacket {"baby": true}': 1})
        self.assertEqual(replay_wire.compare(old, [young, old[0]])[0], 'luck')
        self.assertEqual(replay_wire.compare(old, [old[0]])[0], 'same')

    def test_one_changed_cell_makes_the_subject_differ_and_no_other(self):
        scene = replay.Scene([], '', lambda _: {}, replay.plain(replay.exact))
        old = {'dirt': {'hand': 1, 'haste': 2}, 'stone': {'hand': 3}, 'gone': {'hand': 4}}
        new = {'dirt': {'hand': 1, 'haste': 9}, 'stone': {'hand': 3}, 'ice': {'hand': 4}}
        judged = replay.judge(scene, old, new)
        self.assertEqual(judged, {'same': {'stone': ''}, 'differs': {'dirt': 'haste: 2 -> 9'}, 'luck': {}})


class UnbreakingTable(unittest.TestCase):
    def test_damage_reads_the_first_stack_that_has_one(self):
        body = ('InventoryContentPacket { container_id: 0, slots: [{ id: 0, user_data_buffer: b"" }, '
                r'{ id: 301, user_data_buffer: b"\xff\xff\x01\n\0\0\x03\x06\0Damage\x05\0\0\0\0" }] }')
        self.assertEqual(unbreaking_table.damage(body), 5)
        self.assertEqual(unbreaking_table.damage('no stacks'), 0)

    def test_script_counts_hits_and_uses_per_marker(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / 'unbreaking.txt'
            script.write_text('\n'.join([
                '10 /say unbreaking armour 1', '11 /damage @s 8 entity_attack', '22 /damage @s 8 entity_attack',
                '30 /say unbreaking use 2', '31 use-on 2 -60 0 1',
                '40 /say unbreaking use 2', '41 use-on 2 -60 0 1', '43 use-on 2 -60 0 1',
                '50 /say unbreaking attack 3', '51 attack-named p1', '60 attack-named p2',
                '70 /say unbreaking elytra 3', '71 /tp @s 0.5 300 0.5 -90 0', '75 /tp @s 0.5 -60 0.5 -90 0',
                '80 /say unbreaking threshold mining 2030', '81 mine 1 -59 0 4 0',
            ]), encoding='utf-8')
            hits, uses, events = unbreaking_table.script_counts(script)
        self.assertEqual(hits, {'1': 2})
        self.assertEqual(uses, {'2': [1, 2]})
        self.assertEqual(events, {'elytra': {'3': 1}})

    def test_events_count_each_rise_of_the_damage_as_one_event(self):
        events = unbreaking_table.Events(5)
        for value in (2, 2, 4, 0, 2):
            events.saw(value)
        # The drop to 0 is a fresh item, not wear.
        self.assertEqual(events.row(), {'events': 5, 'worn': [2, 0, 3]})

    def test_broken_reads_an_empty_slot(self):
        self.assertTrue(unbreaking_table.broken('item: CerealizerNetworkItemStackDescriptorSerializedData { id: 0, '))
        self.assertFalse(unbreaking_table.broken('item: CerealizerNetworkItemStackDescriptorSerializedData { id: 7, '))


class Items6Table(unittest.TestCase):
    def test_food_counts_eats_and_effects_but_not_instant_heals(self):
        dump = [
            'TextPacket message: "[BDSSweep] items6 food chicken"',
            'CompletedUsingItemPacket { used_item_id: 1 }',
            'MobEffectPacket { event_id: Add, effect_id: 17, effect_amplifier: 0, effect_duration_ticks: 600 }',
            'CompletedUsingItemPacket { used_item_id: 1 }',
            'MobEffectPacket { event_id: Add, effect_id: 6, effect_amplifier: 10, effect_duration_ticks: 1 }',
            'TextPacket message: "[BDSSweep] items6 shield front_1"',
            'CompletedUsingItemPacket { used_item_id: 1 }',
        ]
        self.assertEqual(items6_table.food(dump), {'chicken': {'eats': 2, 'effects': {'17': 1}}})

    def test_cases_run_from_opener_to_opener_and_stop_before_the_deaths(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / 'items-6-totem.txt'
            script.write_text('\n'.join([
                '10 /clear @s', '14 /say items6 totem offhand', '15 /damage @s 40 entity_attack',
                '50 /clear @s', '54 /say items6 totem mainhand', '55 /damage @s 40 entity_attack',
                '90 /clear @s', '94 /say items6 totem void', '95 /damage @s 40 void',
            ]), encoding='utf-8')
            cases = items6_table.cases(script, 'totem')
        self.assertEqual(cases, [{'name': 'offhand', 'inputs': [10, 50]},
                                 {'name': 'mainhand', 'inputs': [50, 90]}])


class ToolUseFixture(unittest.TestCase):
    SCRIPT = [
        '10 /fill 1 -60 -1 3 -56 1 air', '12 /clear @s', '13 /gamemode creative @s',
        '15 /replaceitem entity @s slot.hotbar 0 iron_axe', '18 use',
        '23 /setblock 2 -60 0 oak_log ["pillar_axis"="x"]', '25 /setblock 2 -59 0 stone',
        '27 /say tooluse case axe_log', '30 use-on 2 -60 0 4',
        '42 /fill 1 -60 -1 3 -56 1 air', '45 /replaceitem entity @s slot.hotbar 0 honeycomb 4',
        '50 /setblock 2 -60 0 rooted_dirt', '52 /say tooluse case refused', '55 use-on 2 -60 0 1',
        '60 /say tooluse wear axe 3', '62 /setblock 2 -60 0 oak_log', '64 use-on 2 -60 0 1',
        '66 /setblock 2 -60 0 oak_log', '68 use-on 2 -60 0 1', '70 /setblock 2 -60 0 oak_log', '72 use-on 2 -60 0 1',
        '80 /say tooluse drops husk 0', '82 attack-named h0', '90 attack-named h1',
    ]

    def script(self, tmp):
        path = Path(tmp) / 'tool-use.txt'
        path.write_text('\n'.join(self.SCRIPT), encoding='utf-8')
        return path

    def test_cases_keep_the_setup_and_skip_refused_blocks(self):
        with tempfile.TemporaryDirectory() as tmp:
            cases = tool_use_fixture.cases(self.script(tmp))
        self.assertEqual(cases, [{
            'mode': 'creative', 'above': {'pos': [2, -59, 0], 'name': 'minecraft:stone', 'states': {}},
            'item': 'minecraft:iron_axe', 'count': 1,
            'block': {'pos': [2, -60, 0], 'name': 'minecraft:oak_log', 'states': {'pillar_axis': 'x'}},
            'name': 'axe_log', 'inputs': [27, 42], 'face': 4,
        }])

    def test_table_counts_each_use_and_the_dropped_items(self):
        def content(damage):
            return ('s2c InventoryContentPacket InventoryContentPacket { container_id: 0, slots: [{ id: 301, '
                    rf'user_data_buffer: b"\x03\x06\0Damage\x0{damage}\0\0\0" }}] }}')
        dump = [
            'TextPacket message: "[BDSSweep] tooluse wear axe 3"',
            content(0), content(1), content(1),
            'TextPacket message: "[BDSSweep] tooluse drops husk 0"',
            'AddItemActorPacket { item: CerealizerNetworkItemStackDescriptorSerializedData { id: 857, '
            r'user_data_buffer: b"\x03\x06\0Damage\x07\0\0\0" } }',
        ]
        with tempfile.TemporaryDirectory() as tmp:
            table = tool_use_fixture.table(self.script(tmp), dump)
        # Three uses: two resends seen (worn 1 and 0); the one with no
        # resend counts as unworn.
        self.assertEqual(table['wear'], {'axe': {'3': {'uses': 3, 'worn': [2, 1, 0]}}})
        self.assertEqual(table['drops'], {'husks': 2, 'items': [[857, 7]]})


class PairCaptureTest(unittest.TestCase):
    def test_guests_are_numbered_after_the_host(self):
        self.assertEqual(capture.guest_names(3), ['BDSExtractor2', 'BDSExtractor3', 'BDSExtractor4'])

    def test_overlapping_guests_stay_until_the_last_one_joined(self):
        # Taking turns: a short stay each.
        self.assertEqual([capture.guest_settle(i, 3, None) for i in range(3)], [3, 3, 3])
        # Started 7 s apart: the first stays 14 s longer than the last.
        self.assertEqual([capture.guest_settle(i, 3, 7.0) for i in range(3)], [17, 10, 3])

    def test_settle_is_passed_to_the_extractor(self):
        command = capture.extractor_command(Path('x.exe'), Path('out'), name='G', settle=4)
        self.assertEqual(command[command.index('--name') + 1], 'G')
        self.assertEqual(command[command.index('--settle') + 1], '4')
        self.assertNotIn('--commands', command)

    def test_a_session_does_not_tell_the_folders_of_who_recorded_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp).resolve() / 'member'
            out.mkdir()
            capture.describe(out, {}, capture.extractor_command(Path('x.exe'), out))
            told = json.loads((out / 'session.json').read_text(encoding='utf-8'))['extractor_command']
        self.assertEqual(told[told.index('--capture-dir') + 1], 'member')
        self.assertEqual(told[told.index('--addr') + 1], bds_runtime.ADDR)


class ProtocolProbeTest(unittest.TestCase):
    def test_client_data_images_match_their_dimensions(self):
        for data in [protocol_probe.client_data('classic'), protocol_probe.client_data('persona'),
                     *(protocol_probe.variant(kind) for kind in ('all-pieces', 'floats', 'odd'))]:
            width, height = data.get('SkinImageWidth', 64), data.get('SkinImageHeight', 64)
            self.assertEqual(len(base64.b64decode(data['SkinData'])), width * height * 4)
            self.assertEqual(len(base64.b64decode(data['CapeData'])), 64 * 32 * 4)

    def test_skin_cases_cover_every_type_once_for_pieces_and_tints(self):
        cases = protocol_probe.skin_cases()
        types = len(protocol_probe.PIECE_TYPES) + 1  # and persona_bogus
        self.assertEqual(sum(name.startswith('piece-') for name in cases), types)
        self.assertEqual(sum(name.startswith('tint-') for name in cases), types + 1)  # and bogus_type
        self.assertNotIn('persona_hands', protocol_probe.PIECE_TYPES)

    def test_extractor_command_passes_skins_and_the_blob_cache(self):
        command = capture.extractor_command(Path('x.exe'), Path('out'), client_data=Path('skin.json'),
                                            blob_cache=True)
        self.assertEqual(command[command.index('--client-data') + 1], 'skin.json')
        self.assertIn('--blob-cache', command)
        self.assertNotIn('--input', command)

    def test_extractor_command_sends_input_on_request(self):
        command = capture.extractor_command(Path('x.exe'), Path('out'), player_input=True)
        self.assertIn('--input', command)

    def test_fixture_timelines_start_after_the_join(self):
        with tempfile.TemporaryDirectory() as tmp:
            session, target = Path(tmp) / 'guest', Path(tmp) / 'out'
            session.mkdir()
            (session / 'manifest.json').write_text(json.dumps({'phases': {'join_end': 2}}), encoding='utf-8')
            records = [
                {'seq': 0, 't_ms': 0, 'dir': 's2c', 'name': 'EmotePacket', 'hex': '8a01'},
                {'seq': 2, 't_ms': 5, 'dir': 'c2s', 'name': 'EmotePacket', 'hex': '8a01'},
                {'seq': 3, 't_ms': 6, 'dir': 's2c', 'name': 'MoveActorDeltaPacket', 'hex': '6f'},
            ]
            (session / 'packets.jsonl').write_text(''.join(json.dumps(r) + '\n' for r in records),
                                                   encoding='utf-8')
            copied = commit_protocol_fixtures.copy_session(session, target, None, False)
            self.assertEqual(copied, 2)
            self.assertTrue((target / '00000-EmotePacket.bin').exists())
            self.assertTrue((target / 'sent' / '00002-EmotePacket.bin').exists())
            timeline = json.loads((target / 'timeline.json').read_text(encoding='utf-8'))
            self.assertEqual([entry[0] for entry in timeline], [2, 3])

    def test_sent_sizes_replace_the_sent_packets(self):
        with tempfile.TemporaryDirectory() as tmp:
            session, target = Path(tmp) / 'command', Path(tmp) / 'out'
            session.mkdir()
            records = [
                {'seq': 1, 't_ms': 0, 'dir': 'c2s', 'name': 'CommandRequestPacket', 'hex': '4d0102'},
                {'seq': 2, 't_ms': 1, 'dir': 's2c', 'name': 'PacketViolationWarningPacket', 'hex': '9c01'},
            ]
            (session / 'packets.jsonl').write_text(''.join(json.dumps(r) + '\n' for r in records),
                                                   encoding='utf-8')
            copied = commit_protocol_fixtures.copy_session(session, target, None, False, sent_sizes=True)
            self.assertEqual(copied, 1)
            self.assertFalse((target / 'sent').exists())
            sizes = json.loads((target / 'sent.json').read_text(encoding='utf-8'))
            self.assertEqual(sizes, [[1, 'CommandRequestPacket', 3]])

    def test_size_commands_have_the_exact_byte_length(self):
        for length in (480, 507, 508, 540):
            for fill in ('a', 'é'):
                self.assertEqual(len(protocol_probe.say(length, fill).encode()), length)
        scripts = protocol_probe.size_scripts()
        self.assertIn('!command-request ' + 'r' * 40 + ' say hi', scripts['request-id'])
        self.assertTrue(all(script.startswith(('!wait', '/gamerule')) for script in scripts.values()))


class PlayerScript(unittest.TestCase):
    def test_steps_and_properties_parse(self):
        properties, steps = player_script.parse('\n'.join([
            'property difficulty=peaceful',
            '# comment',
            'launch Mover 00000000-0000-0000-0000-000000000001',
            'wait 1.5',
            'cmd tp Mover 0.5 -60 0.5',
            'order Mover move 1 0',
            'mark walk  # trailing comment',
            "expect 'Teleported Mover' 10",
            'quit Mover',
        ]))
        self.assertEqual(properties, {'difficulty': 'peaceful'})
        self.assertEqual(steps, [
            ['launch', 'Mover', '00000000-0000-0000-0000-000000000001'],
            ['wait', '1.5'],
            ['cmd', 'tp Mover 0.5 -60 0.5'],
            ['order', 'Mover', 'move 1 0'],
            ['mark', 'walk'],
            ['expect', 'Teleported Mover', '10'],
            ['quit', 'Mover'],
        ])

    def test_unknown_steps_and_bad_values_are_refused(self):
        for text in ('walk 3', 'property difficulty', 'wait soon'):
            with self.assertRaises(ValueError):
                player_script.parse(text)

    def test_packs_are_installed_in_the_order_they_are_named(self):
        script = 'pack behavior order-a\npack behavior order-b 9.0.0  # comment\npack resource looks\nwait 1'
        self.assertEqual(player_script.parse(script)[1], [['wait', '1']])
        with tempfile.TemporaryDirectory() as folder:
            world = Path(folder)
            player_script.install(world, player_script.packs(script))
            listed = json.loads((world / 'world_behavior_packs.json').read_text(encoding='utf-8'))
            self.assertEqual([pack['version'] for pack in listed], [[1, 0, 0], [9, 0, 0]])
            self.assertTrue((world / 'behavior_packs' / 'order-a' / 'manifest.json').is_file())
            self.assertTrue((world / 'world_resource_packs.json').is_file())
        for text in ('pack behavior', 'pack data order-a', 'pack behavior nothing'):
            with self.assertRaises(ValueError):
                player_script.packs(text)

    def test_every_committed_player_script_parses(self):
        scripts = sorted((Path(player_script.__file__).parent / 'scripts').glob('packs-*.txt'))
        self.assertGreaterEqual(len(scripts), 8)
        for script in scripts:
            text = script.read_text(encoding='utf-8')
            _, steps = player_script.parse(text)
            self.assertTrue(steps, script.name)
            player_script.packs(text)

    def test_orders_are_tellraw_to_one_player(self):
        self.assertEqual(player_script.tellraw('Mover', 'jump 3'),
                         'tellraw Mover {"rawtext": [{"text": "bds-sweep:jump 3"}]}')


class PlayerFixture(unittest.TestCase):
    SPEC = {'client': 'Subject', 'subject': 'Subject'}

    def test_only_packets_about_the_subject_carry_its_ticks(self):
        about = player_fixture.about_subject
        mine = 'MovePlayerPacket { player_runtime_id: ActorRuntimeId { actor_runtime_id: 1 }, tick: 5 }'
        other = 'MovePlayerPacket { player_runtime_id: ActorRuntimeId { actor_runtime_id: 2 }, tick: 5 }'
        correction = 'CorrectPlayerMovePredictionPacket { tick: PlayerInputTick { inputtick: 5 } }'
        self.assertTrue(about(mine, 1, self.SPEC))
        self.assertFalse(about(other, 1, self.SPEC))
        self.assertTrue(about(correction, 1, self.SPEC))
        self.assertFalse(about(correction, 1, {'client': 'Viewer', 'subject': 'Subject'}))

    def test_attribute_values_are_read_by_name(self):
        body = ('attribute_list: [AttributeData { min_value: 0.0, max_value: 20.0, current_value: 19.0, '
                'default_min_value: 0.0, default_max_value: 20.0, default_value: 20.0, '
                'name: "minecraft:health", modifiers: [] }, AttributeData { min_value: 0.0, '
                'max_value: 20.0, current_value: 1.3973968, default_min_value: 0.0, '
                'default_max_value: 20.0, default_value: 0.0, name: "minecraft:player.exhaustion", '
                'modifiers: [] }]')
        self.assertEqual(player_fixture.ATTRIBUTE.findall(body), [
            ('19.0', 'minecraft:health'), ('1.3973968', 'minecraft:player.exhaustion')])

    def test_teleports_and_corrections_are_read_from_their_packets(self):
        teleport = ('MovePlayerPacket { player_runtime_id: ActorRuntimeId { actor_runtime_id: 1 }, '
                    'position: Vec3 { x: 4.5, y: -58.37999, z: 4.5 }, rotation: Vec2 { x: 0.0, y: 0.0 }, '
                    'y_head_rotation: 0.0, position_mode: Teleport, on_ground: true, '
                    'riding_runtime_id: ActorRuntimeId { actor_runtime_id: 0 }, teleport_data: '
                    'Some(MovePlayerTeleportData { teleportation_cause: 3, source_actor_type: 1 }), '
                    'tick: PlayerInputTick { inputtick: 66 } }')
        self.assertEqual(player_fixture.MOVE.search(teleport).groups(),
                         ('4.5', '-58.37999', '4.5', 'Teleport', '66'))
        correction = ('CorrectPlayerMovePredictionPacket { prediction_type: Player, pos: Vec3 { x: 0.5, '
                      'y: -58.37999, z: 8.5 }, pos_delta: Vec3 { x: 0.0, y: -0.0784, z: 0.0 }, rotation: '
                      'Vec2 { x: 0.0, y: 0.0 }, vehicle_angular_velocity: None, on_ground: true, '
                      'tick: PlayerInputTick { inputtick: 201 } }')
        self.assertEqual(player_fixture.CORRECTION.search(correction).groups(),
                         ('0.5', '-58.37999', '8.5', '0.0', '-0.0784', '0.0', 'true', '201'))


class AuthorityFixture(unittest.TestCase):
    def test_inputs_and_relays_are_read_from_their_packets(self):
        body = ('PlayerAuthInputPacket { player_rotation: Vec2 { x: 1.5, y: -90.0 }, position: Vec3 { '
                'x: 0.5, y: -58.37999, z: 0.7 }, move_vector: Vec2 { x: 0.0, y: 1.0 }, '
                'player_head_rotation: -90.0, input_data: [Up, Handledteleport, Verticalcollision], '
                'input_mode: Mouse, client_tick: PlayerInputTick { inputtick: 167 } }')
        pitch, yaw, x, y, z, strafe, forward = authority_fixture.INPUT.search(body).groups()
        self.assertEqual((pitch, yaw, x, y, z, strafe, forward),
                         ('1.5', '-90.0', '0.5', '-58.37999', '0.7', '0.0', '1.0'))
        flags = authority_fixture.FLAGS.search(body).group(1).split(', ')
        self.assertEqual([f for f in flags if f in authority_fixture.KEPT],
                         ['Handledteleport', 'Verticalcollision'])
        relay = ('MovePlayerPacket { player_runtime_id: ActorRuntimeId { actor_runtime_id: 1 }, position: '
                 'Vec3 { x: 0.5, y: -58.37999, z: 0.5 }, rotation: Vec2 { x: 0.0, y: 0.0 }, '
                 'y_head_rotation: 0.0, position_mode: Normal, on_ground: true, riding_runtime_id: '
                 'ActorRuntimeId { actor_runtime_id: 0 }, teleport_data: None, '
                 'tick: PlayerInputTick { inputtick: 86 } }')
        self.assertEqual(authority_fixture.RELAY.search(relay).groups(),
                         ('0.5', '-58.37999', '0.5', 'Normal', 'true'))

    def test_whole_numbers_are_written_as_integers(self):
        self.assertEqual(authority_fixture.number('-58.0'), -58)
        self.assertIsInstance(authority_fixture.number('-58.0'), int)
        self.assertEqual(authority_fixture.number('-58.37999'), -58.37999)


class KnockbackTrials(unittest.TestCase):
    def items(self, which: str) -> list[dict]:
        return sweep.knockback_items(type('Args', (), {'items': which})())

    def test_sets_have_unique_keys_and_hits_after_the_settle(self):
        sets = {which: self.items(which) for which in ('slice', 'air', 'far', 'all')}
        self.assertEqual([len(sets[which]) for which in ('slice', 'air', 'far')], [8, 7, 8])
        self.assertEqual(len(sets['all']), 23)
        keys = [item['key'] for item in sets['all']]
        self.assertEqual(len(keys), len(set(keys)))
        for item in sets['all']:
            self.assertTrue(item['hits'] or 'player' in item, item['key'])
            for hit in item['hits']:
                self.assertEqual(set(hit), {'from', 'yaw', 'tick'})

    def test_unknown_set_is_refused(self):
        with self.assertRaises(SystemExit):
            self.items('every')

    def test_cadence_sets_place_both_viewers_and_time_their_commands(self):
        items = self.items('cadence') + self.items('cadence2')
        self.assertEqual(len(items), 20)
        keys = [item['key'] for item in items]
        self.assertEqual(len(keys), len(set(keys)))
        for item in items:
            self.assertEqual(len(item['observer']), 4, item['key'])
            self.assertTrue(item['hits'] or 'player' in item, item['key'])
            for action in item.get('actions', []):
                self.assertEqual(set(action), {'t', 'commands'})
                self.assertTrue(action['commands'] and all(isinstance(c, str) for c in action['commands']))

    def test_cadence3_rests_vehicles_twice_and_shoots_from_dispensers(self):
        items = self.items('cadence3')
        vehicles = [item for item in items if item['mob'] in ('minecraft:minecart', 'minecraft:boat')]
        self.assertEqual(len(vehicles), 2)
        for item in vehicles:
            self.assertEqual([action['t'] for action in item['actions']], [40, 80])
        shots = [item for item in items if 'spawn_commands' in item]
        self.assertEqual(len(shots), 4)
        for item in shots:
            self.assertTrue(any(line.startswith('setblock 20 ') and 'dispenser' in line for line in item['setup']))
            self.assertTrue(item['spawn_commands'][0].endswith('redstone_block'))

    def test_range_walks_one_block_per_step_out_and_back(self):
        items = sweep.range_items(type('Args', (), {'items': 'all'})())
        self.assertEqual([item['key'] for item in items],
                         ['east-out', 'east-in', 'diagonal-out', 'diagonal-in', 'west-out', 'west-in', 'jump'])
        east = items[0]['path']
        self.assertEqual(len(east), 73)
        self.assertEqual(east[0], [48.5, 8.5])
        self.assertEqual(east[1][0] - east[0][0], 1)
        self.assertEqual(items[1]['path'], east[::-1])
        self.assertEqual(items[-1]['ticks'], 60)
        self.assertEqual(len(sweep.range_items(type('Args', (), {'items': 'pilot'})())), 1)

    def test_reload_phases_name_the_same_zombies(self):
        def items(which):
            return sweep.reload_items(type('Args', (), {'items': which})())
        spawn, reload = items('spawn'), items('reload')
        self.assertEqual([i['key'] for i in spawn], [i['key'] for i in reload])
        self.assertEqual({i['phase'] for i in spawn} | {i['phase'] for i in reload}, {'spawn', 'reload'})
        # Away from the world spawn, so they load only once the player is there.
        self.assertTrue(all(i['at'][0] >= 200 for i in spawn))
        with self.assertRaises(SystemExit):
            items('slice')


def varint(value: int) -> bytes:
    out = bytearray()
    while value >= 0x80:
        out.append(value & 0x7F | 0x80)
        value >>= 7
    out.append(value)
    return bytes(out)


class KnockbackFixture(unittest.TestCase):
    def capture(self, records: list[tuple[int, int, bytes]]) -> Path:
        path = Path(tempfile.mkdtemp()) / 'packets.jsonl'
        lines = [json.dumps({'t_ms': t, 'dir': 's2c', 'id': pid, 'hex': (varint(pid) + body).hex()})
                 for t, pid, body in records]
        path.write_text('\n'.join(lines) + '\n', encoding='utf-8')
        return path

    def test_position_updates_and_motion_are_tied_to_their_samples(self):
        # MoveActorDelta: runtime id, three optional f32 positions, three
        # optional rotation bytes, on-ground and three force flags, ticks.
        delta = (varint(2) + b'\x01' + struct.pack('<f', 2.75) + b'\x01' + struct.pack('<f', -59.5) + b'\x00'
                 + b'\x00' * 3 + b'\x00\x00\x00\x00' + varint(0))
        motion = varint(2) + struct.pack('<3f', 0.21875, 0.3125, 0.0) + varint(0)
        rotation_only = varint(2) + b'\x00' * 3 + b'\x01\x05' + b'\x00' * 2 + b'\x01\x00\x00\x00' + varint(0)
        capture = list(knockback_fixture.packets(self.capture(
            [(100, 111, rotation_only), (150, 111, delta), (152, 40, motion)])))
        trial = {'key': 'cow', 'runtime_id': 2}
        samples = [{'mob': {'pos': [2.5, -60.0, 0.5]}}, {'mob': {'pos': [2.75, -59.5, 0.5]}}]
        wire = knockback_fixture.wire_for(trial, capture, samples)
        self.assertEqual(wire, [
            {'sample': 1, 'delta': [2.75, -59.5, None], 'ground': False, 'ticks': 0},
            {'sample': 1, 'motion': [0.21875, 0.3125, 0.0], 'tick': 0},
        ])

    def test_motion_before_the_mob_was_added_is_refused(self):
        motion = varint(2) + struct.pack('<3f', 0.1, 0.0, 0.0) + varint(0)
        capture = list(knockback_fixture.packets(self.capture([(10, 40, motion)])))
        with self.assertRaises(SystemExit):
            knockback_fixture.wire_for({'key': 'cow', 'runtime_id': 2}, capture, [{'mob': {'pos': [0, 0, 0]}}])

    def test_a_far_mobs_motion_without_an_update_counts_ticks_from_the_last_one(self):
        add_actor = varint(4) + varint(2) + varint(len(b'minecraft:cow')) + b'minecraft:cow'
        motion = varint(2) + struct.pack('<3f', 0.0, -0.25, 0.0) + varint(0)
        capture = list(knockback_fixture.packets(self.capture([(1000, 13, add_actor), (1148, 40, motion)])))
        samples = [{'mob': {'pos': [0.5, -40.0, 0.5]}} for _ in range(5)]
        wire = knockback_fixture.wire_for({'key': 'cow', 'runtime_id': 2}, capture, samples)
        self.assertEqual(wire, [{'sample': 3, 'motion': [0.0, -0.25, 0.0], 'tick': 0}])


class ReplicationFixture(unittest.TestCase):
    capture = KnockbackFixture.capture

    def test_timed_packets_stay_with_their_batch_or_between_anchors(self):
        add_actor = (varint(4) + varint(2) + varint(len(b'minecraft:cow')) + b'minecraft:cow'
                     + struct.pack('<6f', 0.5, -40.0, 0.5, 0.0, -1e-5, 0.0))
        rotation_only = varint(2) + b'\x00' * 3 + b'\x00\x01\x05\x00' + b'\x00' * 4 + varint(3)
        delta = (varint(2) + b'\x00' + b'\x01' + struct.pack('<f', -40.5) + b'\x00' + b'\x00' * 3
                 + b'\x00' * 4 + varint(0))
        motion = varint(2) + struct.pack('<3f', 0.0, -0.25, 0.0) + varint(0)
        capture = list(replication_fixture.packets(self.capture([
            (1000, 13, add_actor), (1001, 111, rotation_only),
            # Arrives 77 ms after the AddActor batch but 31 ms before the
            # batch of the next matched update: it belongs to the tick before.
            (1077, 40, motion), (1108, 111, delta), (1109, 40, motion)])))
        samples = [{'mob': {'pos': [0.5, y, 0.5]}} for y in (-40.0, -40.0, -40.2, -40.5, -41.0)]
        wire = replication_fixture.wire_for(2, capture, samples)
        self.assertEqual([(event['sample'], event.get('timed', False)) for event in wire],
                         [(0, False), (1, True), (2, True), (3, False), (3, True)])
        self.assertEqual(wire[0]['add'], {'pos': [0.5, -40.0, 0.5], 'vel': [0.0, -1e-05, 0.0]})
        self.assertEqual(wire[1]['rot'], [None, 5, None])
        self.assertEqual(wire[1]['ticks'], 3)
def nbt_string(text: str) -> bytes:
    return struct.pack('<H', len(text)) + text.encode()


def palette_entry(name: str, states: bytes = b'') -> bytes:
    """`{name, states, version}` as BDS 1.26.51 saves a palette entry."""
    return (b'\x0a' + nbt_string('') + b'\x08' + nbt_string('name') + nbt_string(name)
            + b'\x0a' + nbt_string('states') + states + b'\x00'
            + b'\x03' + nbt_string('version') + struct.pack('<i', 18168865) + b'\x00')


class SubchunkRecords(unittest.TestCase):
    def test_two_bit_persistent_storage_decodes_in_xzy_order(self):
        words = b''.join(struct.pack('<I', sum(((w * 16 + i) % 3) << (2 * i) for i in range(16)))
                         for w in range(256))
        axis = b'\x08' + nbt_string('pillar_axis') + nbt_string('x')
        value = (bytes([9, 1, 0xFC, 2 << 1]) + words + struct.pack('<i', 3) + palette_entry('minecraft:air')
                 + palette_entry('minecraft:stone') + palette_entry('minecraft:oak_log', axis))
        (layer,) = subchunk_fixture.subchunk(value)
        self.assertEqual(layer['bits'], 2)
        cells = subchunk_fixture.layer_states(layer)
        self.assertEqual(cells[0], ('minecraft:air', ()))
        self.assertEqual(cells[4095], ('minecraft:air', ()))  # 4095 % 3 == 0
        self.assertEqual(subchunk_fixture.cell(cells[2]), 'minecraft:oak_log|pillar_axis=sx')
        with self.assertRaises(ValueError):
            subchunk_fixture.subchunk(value + b'\x00')  # bytes after the last storage

    def test_zero_bit_storage_has_no_palette_length(self):
        (layer,) = subchunk_fixture.subchunk(bytes([9, 1, 1, 0]) + palette_entry('minecraft:end_stone'))
        self.assertEqual(layer['palette'], [('minecraft:end_stone', ())])
        self.assertEqual(set(layer['indices']), {0})

    def test_runtime_form_and_out_of_palette_indices_are_rejected(self):
        with self.assertRaises(ValueError):
            subchunk_fixture.subchunk(bytes([9, 1, 0, 1, 2]))
        words = struct.pack('<I', 1) + bytes(4 * 127)
        with self.assertRaises(ValueError):
            subchunk_fixture.subchunk(bytes([9, 1, 0, 2]) + words + struct.pack('<i', 1)
                                      + palette_entry('minecraft:air'))

    def test_keys_name_dimension_chunk_and_y(self):
        key = subchunk_fixture.chunk_key(1, -2, 3, -4)
        self.assertEqual(len(key), 14)
        self.assertEqual(subchunk_fixture.parse_key(key), (1, -2, 3, -4))
        self.assertEqual(subchunk_fixture.parse_key(subchunk_fixture.chunk_key(0, 5, 6, 7)), (0, 5, 6, 7))


class LevelDbLog(unittest.TestCase):
    def test_newest_write_and_deletions_win(self):
        def batch(sequence: int, writes: list) -> bytes:
            body = struct.pack('<QI', sequence, len(writes))
            for key, value in writes:
                body += bytes([0 if value is None else 1, len(key)]) + key
                if value is not None:
                    body += bytes([len(value)]) + value
            return struct.pack('<IHB', 0, len(body), 1) + body  # one FULL record
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / '000003.log'
            log.write_bytes(batch(1, [(b'a', b'old'), (b'b', b'gone')]) + batch(3, [(b'a', b'new'), (b'b', None)]))
            self.assertEqual(leveldb_read.read_db(tmp), {b'a': b'new'})

    def test_an_appended_log_is_newer_than_all_there_is(self):
        # The check value of CRC-32C for `123456789`, masked as LevelDB stores it.
        crc = 0xE3069283
        self.assertEqual(leveldb_append._checksum(b'123456789'), ((crc >> 15 | crc << 17) + 0xA282EAD8) & 0xFFFFFFFF)
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / 'MANIFEST-000004').write_bytes(b'')
            long = bytes(70_000)  # over two blocks of the log
            leveldb_append.write(tmp, {b'a': b'old', b'b': b'gone', b'c': long})
            added = leveldb_append.write(tmp, {b'a': b'new', b'b': None})
            self.assertEqual(added.name, '000006.log')
            self.assertEqual(leveldb_read.read_db(tmp), {b'a': b'new', b'c': long})


class SubchunkRoundTrip(unittest.TestCase):
    def test_writes_follow_setblock_layers(self):
        water = subchunk_roundtrip.WATER
        source = {}  # the section has no record: air
        plan = [
            {'dim': 0, 'pos': [1, 1, 1], 'state': water, 'measure': False},
            {'dim': 0, 'pos': [1, 1, 1], 'state': subchunk_roundtrip.SLAB, 'measure': False},
            {'dim': 0, 'pos': [2, 1, 1], 'state': water, 'measure': False},
            {'dim': 0, 'pos': [2, 1, 1], 'state': subchunk_roundtrip.GLASS, 'measure': False},
            {'dim': 0, 'pos': [3, 1, 1], 'state': subchunk_roundtrip.STONE, 'measure': True},
        ]
        sections, writes = subchunk_roundtrip.apply_plan(source, plan, include_measure=False)
        first, liquid = sections[(0, 0, 0, 0)]
        slab, glass = subchunk_roundtrip.index(1, 1, 1), subchunk_roundtrip.index(2, 1, 1)
        self.assertEqual((first[slab], liquid[slab]), (subchunk_roundtrip.SLAB, water))
        self.assertEqual((first[glass], liquid[glass]), (subchunk_roundtrip.GLASS, subchunk_fixture.AIR))
        self.assertEqual([w[0] for w in writes], [0, 1, 2, 3])  # the measure-only edit is BDS's alone
        plan.append({'dim': 0, 'pos': [1, 1, 1], 'state': subchunk_roundtrip.STONE, 'measure': False})
        sections, _ = subchunk_roundtrip.apply_plan(source, plan, include_measure=False)
        self.assertEqual(sections[(0, 0, 0, 0)][1][slab], subchunk_fixture.AIR)

    def test_sparse_records_rebuild_from_placements_in_palette_order(self):
        # Cells 0 and 300 hold entry 2, cell 5 entry 1, the rest air.
        indices = [0] * 4096
        indices[0], indices[300], indices[5] = 2, 2, 1
        words = b''.join(struct.pack('<I', sum(indices[w * 16 + i] << (2 * i) for i in range(16)))
                         for w in range(256))
        value = (bytes([9, 1, 0, 2 << 1]) + words + struct.pack('<i', 3) + palette_entry('minecraft:air')
                 + palette_entry('minecraft:stone') + palette_entry('minecraft:dirt'))
        self.assertEqual(subchunk_roundtrip.sparse_build(value), [(5, 1), (0, 2), (300, 2)])
        unused = (bytes([9, 1, 0, 2 << 1]) + words + struct.pack('<i', 4) + palette_entry('minecraft:air')
                  + palette_entry('minecraft:stone') + palette_entry('minecraft:dirt')
                  + palette_entry('minecraft:gold_block'))
        self.assertIsNone(subchunk_roundtrip.sparse_build(unused))

    def test_fill_edits_cover_their_box(self):
        edit = {'dim': 0, 'fill': [[0, 0, 0], [1, 2, 0]], 'state': subchunk_fixture.AIR, 'measure': False}
        self.assertEqual(len(subchunk_roundtrip.plan_cells(edit)), 6)
        self.assertEqual(subchunk_roundtrip.plan_column({'dim': 2, 'pos': [-1, 5, 17], 'state': None}), (2, -1, 1))


class VehicleWireOffset(unittest.TestCase):
    capture = KnockbackFixture.capture

    def test_a_minecart_is_matched_0_35_above_its_sampled_position(self):
        add_actor = (varint(4) + varint(2) + varint(len(b'minecraft:minecart')) + b'minecraft:minecart'
                     + struct.pack('<6f', 32.5, -54.0, 0.5, 0.0, 0.0, 0.0))
        delta = (varint(2) + b'\x00' + b'\x01' + struct.pack('<f', -54.04) + b'\x00' + b'\x00' * 3
                 + b'\x00' * 4 + varint(10))
        capture = list(replication_fixture.packets(self.capture([(1000, 13, add_actor), (1001, 111, delta)])))
        samples = [{'mob': {'pos': [32.5, -54.35, 0.5]}}, {'mob': {'pos': [32.5, -54.39, 0.5]}}]
        offset = replication_fixture.wire_offset(2, capture, samples)
        self.assertAlmostEqual(offset, 0.35, places=4)
        wire = replication_fixture.wire_for(2, capture, samples, offset)
        self.assertEqual([(event['sample'], event.get('timed', False)) for event in wire], [(0, False), (1, False)])
        self.assertEqual(wire[1]['ticks'], 10)


class RangeFixture(unittest.TestCase):
    def test_actor_packets_are_put_on_the_last_mark_before_them(self):
        def text(message: str) -> bytes:
            body = message.encode()
            return varint(9) + b'\x00' + varint(len(body)) + body
        remove = varint(14) + varint(9)  # unique id -5, zigzag
        add_actor = varint(13) + varint(7) + varint(3)
        records = [
            {'t_ms': 1, 'dir': 's2c', 'id': 14, 'hex': remove.hex()},
            {'t_ms': 2, 'dir': 's2c', 'id': 9, 'hex': text('bds-sweep:mark east-out 4 104').hex()},
            {'t_ms': 3, 'dir': 's2c', 'id': 13, 'hex': add_actor.hex()},
            {'t_ms': 50, 'dir': 's2c', 'id': 9, 'hex': text('bds-sweep:mark east-out 4 105').hex()},
            {'t_ms': 51, 'dir': 's2c', 'id': 14, 'hex': remove.hex()},
        ]
        path = Path(tempfile.mkdtemp()) / 'packets.jsonl'
        path.write_text('\n'.join(json.dumps(record) for record in records) + '\n', encoding='utf-8')
        events = list(range_fixture.actor_events(path))
        self.assertEqual(events, [
            (('east-out', 4, 104), 'add', ('unique', -4)),
            (('east-out', 4, 105), 'remove', ('unique', -5)),
        ])


class SpawnBonusFixture(unittest.TestCase):
    def test_nbt_compounds_lists_and_binary_strings_are_read(self):
        def named(kind: int, name: str, payload: bytes) -> bytes:
            return bytes([kind]) + struct.pack('<H', len(name)) + name.encode() + payload
        modifier = (named(5, 'Amount', struct.pack('<f', 1.25)) + named(3, 'Operation', struct.pack('<i', 2))
                    + b'\x00')
        attribute = (named(8, 'Name', struct.pack('<H', 22) + b'minecraft:follow_range')
                     + named(9, 'Modifiers', bytes([10]) + struct.pack('<i', 1) + modifier) + b'\x00')
        root = named(10, '', named(8, 'identifier', struct.pack('<H', 16) + b'minecraft:zombie')
                     + named(8, 'Key', struct.pack('<H', 2) + b'\xff\x00')
                     + named(9, 'Attributes', bytes([10]) + struct.pack('<i', 1) + attribute) + b'\x00')
        record = spawn_bonus_fixture.read_nbt(root)
        self.assertEqual(record['identifier'], 'minecraft:zombie')
        self.assertEqual(record['Key'], 'hex:ff00')
        self.assertEqual(record['Attributes'][0]['Modifiers'][0], {'Amount': {'Float': 1.25}, 'Operation': {'Int': 2}})


class PlayerRelayFixture(unittest.TestCase):
    def test_inputs_are_read_by_their_tick(self):
        body = (varint(144) + struct.pack('<2f', -2.0, 5.0) + struct.pack('<3f', 0.5, -58.38, 0.5)
                + struct.pack('<2f', 0.0, 1.0) + struct.pack('<f', 5.0) + varint(1) + varint(20) + varint(1)
                + varint(0) + varint(2) + struct.pack('<2f', 0.0, 0.0) + varint(800))
        path = Path(tempfile.mkdtemp()) / 'packets.jsonl'
        path.write_text(json.dumps({'t_ms': 0, 'dir': 'c2s', 'id': 144, 'hex': body.hex()}) + '\n', encoding='utf-8')
        self.assertEqual(player_relay_fixture.inputs(path), {800: {'pitch': -2.0, 'yaw': 5.0, 'head': 5.0}})


class EffectTrials(unittest.TestCase):
    def args(self, items: str = 'slice', difficulty: str = 'easy'):
        return type('Args', (), {'items': items, 'difficulty': difficulty})()

    def test_mob_and_player_items_time_their_effects_after_the_spawn(self):
        mobs = sweep.effect_items(self.args('mobs'))
        players = sweep.effect_items(self.args('players'))
        everything = sweep.effect_items(self.args())
        self.assertEqual(len(everything), len(mobs) + len(players))
        keys = [item['key'] for item in everything]
        self.assertEqual(len(keys), len(set(keys)))
        for item in mobs:
            self.assertTrue(item['mob'].startswith('minecraft:'), item['key'])
            self.assertTrue(all(action['t'] < item['ticks'] for action in item['actions']), item['key'])
            for action in item['actions']:
                for command in action['commands']:
                    self.assertNotIn('@T', command)
                    if command.startswith('effect') or command.startswith('damage'):
                        self.assertIn(item['mob'], command)
        for item in players:
            self.assertIsNone(item['mob'])
            self.assertIn('gamemode survival', item['setup'][0])
            self.assertIn('gamemode creative', item['cleanup'][-1])

    def test_unknown_effect_set_is_refused(self):
        with self.assertRaises(SystemExit):
            sweep.effect_items(self.args('every'))

    def test_ranged_items_protect_the_survival_player(self):
        items = sweep.ranged_items(self.args())
        self.assertEqual([item['key'] for item in items],
                         ['skeleton|shoot-8', 'skeleton|shoot-15', 'stray|shoot-8', 'bogged|shoot-8',
                          'parched|shoot-8'])
        for item in items:
            self.assertTrue(item['frozen'])
            self.assertTrue(any('resistance 100000 4' in line for line in item['setup']))

    def test_ranged_item_sets_pin_geometry_spread_damage_and_avoidance(self):
        geometry = sweep.ranged_items(self.args('geometry'))
        self.assertEqual(len({tuple(item['at'][:3]) for item in geometry}), len(geometry))
        for item in geometry:
            self.assertEqual(item['mob'], 'minecraft:' + item['key'].split('|')[0])
            self.assertTrue(any('resistance 100000 4' in line for line in item['setup']))
        spread = sweep.ranged_items(self.args('spread'))
        for item in spread:
            # Every barrier the setup places, the cleanup clears.
            placed = [line for line in item['setup'] if line.endswith(' barrier')]
            self.assertEqual(len(placed), 3)
            for line in placed:
                self.assertIn(line.replace(' barrier', ' air'), item['cleanup'])
        damage = sweep.ranged_items(self.args('damage'))
        for item in damage:
            self.assertFalse(any('resistance' in line for line in item['setup']))
            self.assertTrue(any('health_boost' in line for line in item['setup']))
        avoid = sweep.ranged_items(self.args('avoid'))
        for item in avoid:
            self.assertFalse(item['frozen'])
            self.assertTrue(any('summon minecraft:wolf' in line for line in item['setup']))
        with self.assertRaises(SystemExit):
            sweep.ranged_items(self.args('every'))

    def test_ranged_fixture_structures_setup_and_scripted_commands(self):
        import ranged_fixture
        self.assertEqual(ranged_fixture.block_change('fill 0 -60 -1 1 -58 -1 barrier'),
                         {'from': [0, -60, -1], 'to': [1, -58, -1], 'block': 'minecraft:barrier'})
        self.assertEqual(ranged_fixture.block_change('setblock 1 -56 0 dispenser ["facing_direction"=0]'),
                         {'from': [1, -56, 0], 'to': [1, -56, 0], 'block': 'minecraft:dispenser',
                          'states': {'facing_direction': 0}})
        self.assertIsNone(ranged_fixture.block_change('gamemode survival "BDSSweep"'))
        actions = [{'t': 5, 'commands': ['replaceitem entity @e[type=minecraft:skeleton] slot.weapon.mainhand 0 '
                                         'minecraft:air', 'event entity @e[type=minecraft:skeleton] '
                                                          'minecraft:spring_trap']},
                   {'t': 65, 'commands': ['tp "BDSSweep" 0.5 -60 0.5 -90 0']}]
        self.assertEqual(ranged_fixture.scripted(actions),
                         {'hand': [{'t': 5, 'item': None}], 'teleports': [{'t': 65, 'to': [0.5, -60.0, 0.5]}],
                          'fired_events': [{'t': 5, 'event': 'minecraft:spring_trap'}]})

    def test_silverfish_items_restore_every_block_they_place(self):
        merge = sweep.silverfish_items(self.args('merge'))
        self.assertEqual(len(merge), 10)
        wake = sweep.silverfish_items(self.args('wake'))
        for item in wake:
            placed = [line for line in item['setup'] if line.endswith(' infested_stone')]
            self.assertTrue(placed)
            for line in placed:
                self.assertIn(line.replace(' infested_stone', ' air'), item['cleanup'])
            self.assertEqual(item['actions'][0]['t'], 40)
        nogrief = sweep.silverfish_items(self.args('wake-nogrief'))
        self.assertTrue(all('gamerule mobgriefing false' in item['setup'] for item in nogrief))
        self.assertTrue(all('gamerule mobgriefing true' in item['cleanup'] for item in nogrief))
        pits = sweep.silverfish_items(self.args('blocks'))
        self.assertIn('silverfish|blocks-deepslate-0', [item['key'] for item in pits])
        self.assertIn('silverfish|blocks-deepslate-x-0', [item['key'] for item in pits])
        for item in pits + sweep.silverfish_items(self.args('pit')) + sweep.silverfish_items(self.args('griefing')):
            self.assertIn('fill 4 -61 0 6 -58 2 air', item['cleanup'])
        with self.assertRaises(SystemExit):
            sweep.silverfish_items(self.args('every'))

    def test_silverfish_fixture_reads_the_pit_block_and_its_states(self):
        import silverfish_fixture
        result = {'key': 'silverfish|blocks-deepslate-0', 'spec': {'setup': [
            'fill 4 -61 0 6 -58 2 deepslate ["pillar_axis"="x"]', 'fill 5 -60 1 5 -59 1 air']}}
        self.assertEqual(silverfish_fixture.setup_block(result), ('minecraft:deepslate', {'pillar_axis': 'x'}))
        result['spec']['setup'][0] = 'fill 4 -61 0 6 -58 2 stone'
        self.assertEqual(silverfish_fixture.setup_block(result), ('minecraft:stone', {}))

    def test_creeper_fixture_reads_actor_data_by_id(self):
        import creeper_fixture
        entries = [{'id': 0, 'payload': {'DataItemInt64Payload': {'type_': 'Int64', 'value': 1 << 10}}},
                   {'id': 55, 'payload': {'DataItemIntPayload': {'type_': 'Int', 'value': 29}}}]
        self.assertEqual(creeper_fixture.data_items(entries), {0: 1 << 10, 55: 29})

    def test_creeper_items_rebuild_the_floor_and_pick_items_by_name(self):
        items = sweep.creeper_items(self.args())
        keys = [item['key'] for item in items]
        self.assertIn('creeper|flint', keys)
        for item in items:
            self.assertIn('fill -8 -61 -8 14 -61 8 grass_block', item['cleanup'])
            self.assertIn('gamerule mobgriefing true', item['cleanup'])
        flint = next(item for item in items if item['key'] == 'creeper|flint')
        self.assertEqual([action['t'] for action in flint['actions'] if action.get('order') == 'interact'], [10, 20])
        alone = next(item for item in items if item['key'] == 'creeper|flint-alone')
        self.assertNotIn('gamemode survival "BDSSweep"', alone['setup'])
        chosen = sweep.creeper_items(self.args('cancel,sight'))
        self.assertEqual([item['key'] for item in chosen], ['creeper|cancel', 'creeper|sight'])
        with self.assertRaises(SystemExit):
            sweep.creeper_items(self.args('nothing'))

    def test_tracked_mob_items_summon_with_their_event_and_clean_up(self):
        bears = sweep.polar_bear_items(self.args('all'))
        keys = [item['key'] for item in bears]
        self.assertIn('polar_bear|stomp-22', keys)
        self.assertIn('polar_bear|swim-push-0', keys)
        for item in bears:
            self.assertTrue(any(line.startswith('summon minecraft:polar_bear') for line in item['setup']))
            self.assertEqual(item['track'], ['minecraft:polar_bear'])
            if sweep.PEN[0] in item['setup']:
                self.assertIn(sweep.UNPEN[0], item['cleanup'])
        attack = next(item for item in bears if item['key'] == 'polar_bear|attack-0')
        self.assertTrue(attack['setup'][-1].endswith('minecraft:ageable_grow_up'))
        self.assertIn('damage @e[type=minecraft:polar_bear]', attack['actions'][1]['commands'][0])
        bats = sweep.bat_items(self.args('room'))
        self.assertEqual(len(bats), 4)
        self.assertEqual(bats[0]['setup'][-1], 'summon minecraft:bat 20.5 -56 0.5 0 0')
        self.assertEqual(bats[0]['cleanup'][-2:], sweep.UNROOM)
        low = sweep.bat_items(self.args('low'))
        self.assertEqual(len(low), 8)
        self.assertEqual([action['t'] for action in low[0]['actions']], [20, 120, 220, 320])
        self.assertEqual(low[0]['cleanup'][-2:], sweep.UNLOW)
        canopy = sweep.bat_items(self.args('canopy'))
        self.assertEqual(canopy[1]['actions'][0]['commands'], ['tp "BDSSweep" 18.4 -60 0.5'])
        tadpoles = sweep.tadpole_items(self.args('all'))
        self.assertEqual(len(tadpoles), 7)
        # The tadpole's grow-up event has no namespace.
        self.assertEqual(tadpoles[-1]['setup'][-1], 'summon minecraft:tadpole 11.5 -57 0.5 90 0 ageable_grow_up')
        self.assertEqual(tadpoles[-1]['track'], ['minecraft:tadpole', 'minecraft:frog'])
        vexes = sweep.vex_items(self.args('all'))
        self.assertEqual([item['key'] for item in vexes],
                         ['vex|idle-0', 'vex|idle-1'] + [f'vex|charge-{n}' for n in range(6)]
                         + ['vex|look-0', 'vex|look-1', 'vex|decay-0', 'vex|decay-1'])
        self.assertTrue(vexes[-1]['setup'][-1].endswith('minecraft:add_damage_timer'))
        # The player follows the decaying vex so it stays in view.
        self.assertEqual(vexes[-1]['actions'][0]['commands'],
                         ['execute at @e[type=minecraft:vex] run tp "BDSSweep" ~ ~4 ~'])
        goats = sweep.goat_items(self.args('all'))
        self.assertEqual(len(goats), 19)
        self.assertEqual(goats[0]['actions'][0]['commands'][-1],
                         'event entity @e[type=minecraft:goat] minecraft:born_screamer')
        self.assertEqual(sweep.goat_items(self.args('horn'))[0]['track'], ['minecraft:goat', 'minecraft:item'])
        self.assertEqual(len(sweep.ghast_items(self.args('all'))), 2)
        with self.assertRaises(SystemExit):
            sweep.polar_bear_items(self.args('nothing'))

    def test_mob_fixture_reads_flag_words_and_flag_changes(self):
        import mob_fixture
        word = {'id': 0, 'payload': {'DataItemInt64Payload': {'type_': 'Int64', 'value': 1 << 39}}}
        self.assertEqual(mob_fixture.flags_of(mob_fixture.data_items([word]), None), 1 << 39)
        rows = [(3, {'name': 'AddActorPacket', 'packet': {
                    'target_runtime_id': {'actor_runtime_id': 7}, 'target_actor_id': {'actor_unique_id': -7},
                    'actor_data': {'data': [{'id': 0, 'payload': {'DataItemInt64Payload': {'value': 0}}}]}}}),
                (5, {'name': 'SetActorDataPacket', 'packet': {
                    'target_runtime_id': {'actor_runtime_id': 7}, 'actor_data': {'data': [word]}}}),
                (6, {'name': 'ActorEventPacket', 'packet': {
                    'target_runtime_id': {'actor_runtime_id': 7}, 'event_id': 'StartAttacking', 'data': 0}})]
        out = mob_fixture.actor_packets(rows, {7}, {})[7]
        self.assertEqual(out['added'], 3)
        self.assertEqual(out['flag_changes'], [{'t': 5, 'flag': 39, 'set': True}])
        self.assertEqual(out['events'], [{'t': 6, 'event': 'StartAttacking', 'data': 0}])
        # An AddActor before the item's first mark still gives the flags
        # its changes are counted from.
        adds = mob_fixture.added_flags([rows[0][1]])
        self.assertEqual(adds, {7: 0})
        late = mob_fixture.actor_packets(rows[1:], {7}, adds)[7]
        self.assertEqual(late['flags'], '0')
        self.assertEqual(late['flag_changes'], [{'t': 5, 'flag': 39, 'set': True}])

    def test_mooshroom_items_interact_twice_with_the_held_item(self):
        items = sweep.mooshroom_items(self.args())
        self.assertEqual([item['hold']['item'] for item in items],
                         ['minecraft:bowl', 'minecraft:allium', 'minecraft:shears'])
        for item in items:
            orders = [action['t'] for action in item['actions'] if action.get('order') == 'interact']
            self.assertEqual(orders, [10, 30])

    def test_melee_effect_items_keep_the_player_alive_without_resistance(self):
        items = sweep.melee_effect_items(self.args())
        self.assertEqual([item['key'] for item in items], ['husk|hits'])
        husk = items[0]
        self.assertFalse(husk['frozen'])
        self.assertTrue(any('health_boost' in line for line in husk['setup']))
        self.assertFalse(any('resistance' in line for line in husk['setup']))
        self.assertIn('effect "BDSSweep" clear', husk['cleanup'])

    def test_mooshroom_geometry_items_move_the_player_and_restore_the_block(self):
        items = sweep.mooshroom_items(self.args('geometry'))
        self.assertEqual([item['key'] for item in items],
                         ['mooshroom|allium-raised', 'mooshroom|allium-baby', 'mooshroom|suspicious-stew'])
        raised = items[0]
        self.assertIn('setblock 0 -60 3 stone', raised['setup'])
        self.assertIn('setblock 0 -60 3 air', raised['cleanup'])
        self.assertEqual(raised['player'][:3], [0.5, -59, 3.5])
        stew = items[2]
        orders = sorted(action['t'] for action in stew['actions'] if action.get('order') == 'interact')
        self.assertEqual(orders, [10, 30, 50, 60])
        with self.assertRaises(SystemExit):
            sweep.mooshroom_items(self.args('every'))

    def test_resist_set_hits_the_resistant_mobs_like_the_slice(self):
        items = sweep.knockback_items(type('Args', (), {'items': 'resist'})())
        self.assertEqual([item['mob'] for item in items],
                         ['minecraft:zoglin', 'minecraft:hoglin', 'minecraft:iron_golem'])
        self.assertTrue(all(item['frozen'] and len(item['hits']) == 3 for item in items))


class EffectFixture(unittest.TestCase):
    def test_packets_are_put_on_their_mark_and_attributed_to_mob_or_player(self):
        def text(message):
            return {'name': 'TextPacket', 'packet': {'body': {'MessageOnly': {'message': message}}}}

        def data(rid, rows):
            return {'name': 'SetActorDataPacket', 'packet': {
                'target_runtime_id': {'actor_runtime_id': rid},
                'actor_data': {'data': [{'id': key, 'payload': {'DataItemInt64Payload': {'value': value}}}
                                        for key, value in rows]}}}

        records = [
            text('bds-sweep:mark cow|poison 9'),
            data(2, [(131, 99)]),
            text('bds-sweep:mark cow|poison 10'),
            data(2, [(131, 38), (7, 300)]),
            data(1, [(131, 2)]),
            data(5, [(131, 4)]),
            {'name': 'ActorEventPacket', 'packet': {'target_runtime_id': {'actor_runtime_id': 2},
                                                    'event_id': 'Hurt', 'data': 14}},
            text('bds-sweep:mark other 0'),
            data(2, [(131, 0)]),
        ]
        result = {'key': 'cow|poison', 'mob': 'minecraft:cow', 'runtime_id': 2, 'player_runtime_id': 1,
                  'first_tick': 100, 'spec': {}, 'failed_commands': [],
                  'damage': [[130, 'minecraft:cow', 1.0, 'magic']],
                  'samples': [{'player': {'health': 20}, 'mob': {'health': 10, 'pos': [1, 2, 3], 'ground': True}}]}
        item = effects_fixture.distil(result, records)
        self.assertEqual(item['packets'], [
            {'t': 9, 'about': 'mob', 'kind': 'data', 'data': {'131': 99}},
            {'t': 10, 'about': 'mob', 'kind': 'data', 'data': {'131': 38}},
            {'t': 10, 'about': 'player', 'kind': 'data', 'data': {'131': 2}},
            {'t': 10, 'about': 'mob', 'kind': 'event', 'event': 'Hurt', 'data': 14},
        ])
        self.assertEqual(item['damage'], [{'t': 30, 'about': 'mob', 'damage': 1.0, 'cause': 'magic'}])
        self.assertNotIn('mob_positions', item)


class PvpItems(unittest.TestCase):
    def test_sets_repeat_every_item_under_its_own_key(self):
        items = pvp_items.pvp_items('hurt', 2, False)
        keys = [item['key'] for item in items]
        self.assertEqual(len(keys), len(set(keys)))
        self.assertIn('burst|up|batch#1', keys)
        burst = next(item for item in items if item['key'] == 'burst|up|batch#0')
        self.assertEqual(burst['script']['5'], '[o0=select:1,a0>1,o0=select:2,a0>1,o0=select:3,a0>1,'
                                               'o0=select:4,a0>1,o0=select:5,a0>1,i0] i1 i2')

    def test_strict_reach_items_are_named_apart_and_unknown_keys_refused(self):
        keys = {item['key'] for item in pvp_items.pvp_items('reach', 1, True)}
        self.assertIn('strict|reach|survival|6.7#0', keys)
        with self.assertRaises(SystemExit):
            pvp_items.pvp_items('nonsense', 1, False)
        self.assertEqual([i['key'] for i in pvp_items.pvp_items('weapon|hand', 1, False)], ['weapon|hand#0'])


class PvpFixture(unittest.TestCase):
    def test_server_packets_decode_to_values(self):
        motion = varint(2) + struct.pack('<3f', 0.4, 0.4, 0.0) + varint(273)
        self.assertEqual(pvp_fixture.decode_out(40, motion),
                         {'packet': 'SetActorMotion', 'about': 2, 'motion': [0.400000006, 0.400000006, 0.0],
                          'tick': 273})
        self.assertEqual(pvp_fixture.decode_out(27, bytes([2, 2, 4, 0])),
                         {'packet': 'ActorEvent', 'about': 2, 'event': 2, 'data': 2})
        animate = varint(4) + varint(2) + struct.pack('<f', 55.0)
        self.assertEqual(pvp_fixture.decode_out(44, animate),
                         {'packet': 'Animate', 'about': 2, 'action': 4, 'data': 55.0})
        sound = varint(13) + b'attack.strong' + struct.pack('<3f', 0.5, -59.1, 0.5)
        self.assertEqual(pvp_fixture.decode_out(123, sound)['sound'], 'attack.strong')

    def test_an_attack_joins_its_lines_input_or_the_next(self):
        result = {'spec': {'script': {'5': 'a0>1 i0 i1 i2', '6': 'i0 a0>1 i1 i2', '8': 'o0=select:3 a0>1 i0'}},
                  'names': ['A', 'B', 'C'], 'first_tick': 0, 'events': [], 'fired': []}
        consumption = {'A': {5: 6, 7: 8, 8: 10}, 'B': {}, 'C': {}}
        attempts = pvp_fixture.attempts_of(result, consumption, [])
        self.assertEqual([(a['joins'], a['consumed'], a['slot']) for a in attempts],
                         [(5, 6, 0), (7, 8, 0), (8, 10, 3)])
        self.assertEqual([a['t'] for a in attempts], [5, 7, 9])

    def test_landed_hits_keep_bds_order_within_a_tick(self):
        result = {'spec': {'script': {'5': 'a0>1 i0 a2>1 i2 i1'}}, 'names': ['A', 'B', 'C'], 'first_tick': 0,
                  'events': [], 'fired': []}
        consumption = {'A': {5: 6}, 'B': {}, 'C': {5: 6}}
        hits = [{'t': 6, 'attacker': 'A', 'victim': 'B'}, {'t': 6, 'attacker': 'C', 'victim': 'B'}]
        attempts = pvp_fixture.attempts_of(result, consumption, hits)
        self.assertEqual([(a['attacker'], a['landed']) for a in attempts], [('A', 0), ('C', 1)])
        attempts = pvp_fixture.attempts_of(result, consumption, hits[1:])
        self.assertEqual([(a['attacker'], a['landed'], a['t']) for a in attempts], [('C', 0, 6), ('A', None, 6)])

    def test_trials_take_their_own_run_of_marked_inputs(self):
        rows = [(-89.99, [], 1, [0.0, 0.0, 0.0]), (-89.98, ['Sprinting'], 2, [0.0, 0.0, 0.0]),
                (-90.0, [], 3, [0.0, 0.0, 0.0]), (-89.99, [], 4, [0.0, 0.0, 0.0]),
                (-89.98, [], 5, [0.0, -0.0784, 0.0])]
        inputs = pvp_fixture.Inputs(rows)
        self.assertEqual({line: row[2] for line, row in inputs.take(-90.0, 40).items()}, {0: 1, 1: 2})
        self.assertEqual({line: row[2] for line, row in inputs.take(-90.0, 40).items()}, {0: 4, 1: 5})
        self.assertEqual(inputs.by_tick[2][1], ['Sprinting'])


class MobFixture(unittest.TestCase):
    def test_teleports_carried_blocks_and_player_turns_are_kept(self):
        def add(rid):
            return {'name': 'AddActorPacket', 'packet': {
                'target_runtime_id': {'actor_runtime_id': rid}, 'target_actor_id': {'actor_unique_id': -rid},
                'actor_type': 'minecraft:enderman', 'actor_data': {'data': []}}}

        rows = [
            (0, add(2)),
            (3, {'name': 'MoveActorDeltaPacket', 'packet': {'move_data': {
                'actor_runtime_id': {'actor_runtime_id': 2}, 'force_move': True, 'ticks': 0,
                'is_on_ground': True}}}),
            (3, {'name': 'MoveActorDeltaPacket', 'packet': {'move_data': {
                'actor_runtime_id': {'actor_runtime_id': 2}, 'force_move': False, 'ticks': 2,
                'is_on_ground': True}}}),
            (3, {'name': 'LevelEventGenericPacket', 'packet': {'event_id': 2023, '__ctd__': {'Count': 128}}}),
            (3, {'name': 'LevelEventGenericPacket', 'packet': {'event_id': 9801, '__ctd__': {}}}),
            (5, {'name': 'MobEquipmentPacket', 'packet': {
                'target_runtime_id': {'actor_runtime_id': 2}, 'container_id': 0, 'slot': 0,
                'item': {'id': 2, 'stacksize': 1, 'block_runtime_id': 77}}}),
        ]
        result = {'key': 'enderman|look-x', 'mob': 'minecraft:enderman', 'runtime_id': 2,
                  'player_runtime_id': 1, 'first_tick': 0, 'damage': [],
                  'spec': {'at': [1, 2, 3, 90], 'player': [0, 0, 0, 0], 'frozen': True, 'ticks': 9,
                           'actions': [{'t': 10, 'commands': ['tp "BDSSweep" 0.5 -60 0.5 -86.000 -9.500',
                                                              'tp @e[type=minecraft:enderman] 1 2 3 90 0']}]},
                  'samples': [{'t': 0, 'player': {'pos': [0, 0, 0]}, 'mob': {'pos': [1, 2, 3], 'ground': True}}]}
        item = mob_fixture.distil_events(result, rows, 'normal')
        self.assertEqual(item['player_turns'], [{'t': 10, 'feet': [0.5, -60.0, 0.5], 'yaw': -86.0,
                                                 'pitch': -9.5}])
        events = [e for e in item['events'] if e['event'] != 'add']
        self.assertEqual(events, [
            {'t': 3, 'event': 'forced_move', 'ticks': 0, 'on_ground': True},
            {'t': 3, 'event': 'level_event_generic', 'id': 2023, 'data': {'Count': 128}},
            {'t': 5, 'event': 'equipment', 'container': 0, 'slot': 0, 'item': 2, 'count': 1, 'block': 77},
        ])


class GameplayQuestions(unittest.TestCase):
    """The item builders of `infested.py`, `powder.py`, `light.py`, `tile_drops.py`, `sight.py`, `recipes.py` and
    `hazards.py`, without a BDS."""

    PLAYER = '"BDSSweep"'

    def test_family_keys_are_unique_and_every_family_has_one_layout(self):
        for name in ('infested_creative', 'infested_destroy', 'infested_blast', 'liquids_powder_place',
                     'liquids_powder_click', 'liquids_powder_land', 'liquids_powder_flow', 'liquids_powder_sealed',
                     'liquids_powder_sink', 'light_crops', 'light_grass', 'light_open', 'tile_drops',
                     'tile_drops_blast', 'creeper_hits', 'creeper_player', 'pistons_fliers'):
            items = scenarios.items(name)
            self.assertEqual(len(items), len({item['key'] for item in items}), name)
            self.assertIsInstance(scenarios.layout(name), str)

    def test_job_keys_are_unique(self):
        for items in (sight.melee_sight(self.PLAYER, 'slice'), sight.melee_sight(self.PLAYER, 'zombie:feet:crawl_from'),
                      sight.door_halves(self.PLAYER), recipes.recipe_items(self.PLAYER), light.spawn_items(800),
                      enchanting.enchanting_items(self.PLAYER), armor.cause_items('slice'), armor.equip_items(self.PLAYER),
                      hazards.enderman_more(self.PLAYER, {'desert': [0, 80, 0]}), hazards.drowned_ambient(self.PLAYER)):
            self.assertTrue(items)
            self.assertEqual(len(items), len({item['key'] for item in items}))

    def test_a_run_with_a_refused_command_is_no_result(self):
        sweep = Path('sweep')
        gameplay_tables.refuse_spoiled(sweep, {'key': 'a', 'command_failures': []})
        gameplay_tables.refuse_spoiled(sweep, {'key': 'a', 'failed_commands': [{'t': 0, 'command': 'clear "P"'}]},
                                       r'clear "P"')
        with self.assertRaises(SystemExit):
            gameplay_tables.refuse_spoiled(sweep, {'key': 'a', 'command_failures': ['clear "P"', 'fill 0 stone']},
                                           r'clear "P"')
        with self.assertRaises(KeyError):
            gameplay_tables.refuse_spoiled(sweep, {'key': 'a'})

    def test_a_spawn_item_fills_the_layers_the_one_before_did_not(self):
        items = {item['key']: item for item in light.spawn_items(800)}
        roofed = {key: item for key, item in items.items() if '|roof-' in key}
        self.assertEqual(gameplay_tables.new_layers(roofed), dict.fromkeys(roofed, 1))
        self.assertEqual(gameplay_tables.new_layers({key: items[key] for key in ('light|open-none', 'light|open-0')}),
                         {'light|open-none': 0, 'light|open-0': 1})

    def test_causes_by_name_leave_a_helmet_alone_and_off(self):
        items = {item['key']: item for item in armor.cause_items('swap,anvil')}
        self.assertEqual(set(items['anvil|helmet']['worn']), {'head'})
        self.assertEqual(set(items['anvil|no_helmet']['worn']), {'chest', 'legs', 'feet'})
        self.assertEqual({item['cause'] for item in items.values()}, {'anvil'})
        with self.assertRaises(SystemExit):
            armor.cause_items('anvill')

    def test_the_light_tunnels_end_where_the_next_cell_begins(self):
        spacing = sweep.ARENAS['cells'][0]['spacing']
        for item in light.light_crops():
            _, low, high, _ = item['steps'][0]
            self.assertLessEqual(high[0] - low[0], spacing)

    def test_a_mob_and_its_player_stand_within_reach_and_apart(self):
        for item in sight.melee_sight(self.PLAYER, 'slice'):
            half = sight.WIDTHS[item['key'].split('|')[0]] / 2
            gaps = [abs(item['at'][k] - item['player'][k]) - half - 0.3 for k in (0, 2)]
            self.assertLess(max(gaps), 0.8, item['key'])
            self.assertGreater(max(gaps), 0, item['key'])

    def test_the_blocks_between_them_leave_as_they_came(self):
        for item in sight.melee_sight(self.PLAYER, 'zombie'):
            commands = {action['t']: action['commands'] for action in item['actions']}
            for placed in sight.PLACED:
                put = [c.split()[1:7] for c in commands[placed] if c.startswith('fill')]
                take = [c.split()[1:7] for c in commands[placed + sight.HELD] if c.startswith('fill')]
                self.assertEqual(put, take, item['key'])

    def test_the_posts_stand_apart_and_in_the_teleport_cube(self):
        for count in (24, 96):
            posts = hazards.posts(count)
            self.assertEqual(posts, hazards.posts(count))
            self.assertEqual(len(set(posts)), count)
            for x, z in posts:
                self.assertTrue(abs(x - 4) < hazards.CUBE and abs(z) < hazards.CUBE)
                self.assertFalse(any((x + dx, z + dz) in posts for dx in (-1, 0, 1) for dz in (-1, 0, 1) if dx or dz))


if __name__ == '__main__':
    unittest.main()

class PickTable(unittest.TestCase):
    @staticmethod
    def slot(item_id, user_data='00000000000000000000'):
        return {'id': item_id, 'auxvalue': 0, 'user_data_buffer': user_data}

    def test_summons_become_items_data_and_actors_without_one(self):
        def row(name, packet):
            return {'name': name, 'packet': packet}
        empty = {'id': 0, 'auxvalue': 0, 'user_data_buffer': ''}
        rows = [
            row('CommandRequestPacket', {'command': '/summon cow ~ ~ ~3'}),
            row('AddActorPacket', {'actor_type': 'minecraft:cow'}),
            row('ActorPickRequestPacket', {'with_data': False}),
            row('GuiDataPickItemPacket', {'item_name': 'item.spawn_egg.entity.cow.name', 'slot': 0}),
            row('InventoryContentPacket', {'container_id': 0, 'slots': [self.slot(440)]}),
            row('ActorPickRequestPacket', {'with_data': True}),
            row('GuiDataPickItemPacket', {'item_name': 'item.spawn_egg.entity.cow.name', 'slot': 0}),
            row('InventoryContentPacket', {'container_id': 0, 'slots': [self.slot(440)]}),
            row('CommandRequestPacket', {'command': '/summon chest_minecart ~ ~ ~3'}),
            row('AddActorPacket', {'actor_type': 'minecraft:chest_minecart'}),
            row('ActorPickRequestPacket', {'with_data': False}),
            row('GuiDataPickItemPacket', {'item_name': 'item.chest_minecart.name', 'slot': 0}),
            row('InventoryContentPacket', {'container_id': 0, 'slots': [self.slot(9)]}),
            row('ActorPickRequestPacket', {'with_data': True}),
            row('GuiDataPickItemPacket', {'item_name': 'item.chest_minecart.name', 'slot': 1}),
            row('InventoryContentPacket', {'container_id': 0, 'slots': [self.slot(9), self.slot(9, 'ffff')]}),
            row('CommandRequestPacket', {'command': '/summon tnt ~ ~ ~3'}),
            row('AddActorPacket', {'actor_type': 'minecraft:tnt'}),
            row('ActorPickRequestPacket', {'with_data': False}),
            row('InventoryContentPacket', {'container_id': 120, 'slots': [empty]}),
            row('CommandRequestPacket', {'command': '/summon painting ~ ~ ~3'}),
        ]
        actors, no_item = pick_table.table(pick_table.summons(rows),
                                           {440: 'minecraft:cow_spawn_egg', 9: 'minecraft:chest_minecart'})
        self.assertEqual(actors['minecraft:cow'],
                         {'item': 'minecraft:cow_spawn_egg', 'aux': 0, 'name': 'item.spawn_egg.entity.cow.name'})
        self.assertEqual(actors['minecraft:chest_minecart']['item'], 'minecraft:chest_minecart')
        self.assertEqual(actors['minecraft:chest_minecart']['data_user_data'], 'ffff')
        self.assertEqual(no_item, ['minecraft:tnt'])



class PlacementCases(unittest.TestCase):
    def test_keys_are_unique_marker_safe_and_grouped(self):
        import placements
        items = placements.items()
        keys = [item['key'] for item in items]
        self.assertEqual(len(keys), len(set(keys)))
        self.assertTrue(all(re.fullmatch(r'[A-Za-z0-9_-]+', key) for key in keys))
        self.assertEqual({item['group'] for item in items}, set(placements.GROUPS))
        signs = placements.items('signs')
        self.assertTrue(all(item['group'] == 'signs' for item in signs))
        steps = {step[0] for item in items for step in item.get('after', [])}
        self.assertLessEqual(steps, {'wait', 'hand', 'use', 'sign'})


class CaptureMarkers(unittest.TestCase):
    def test_packets_are_cut_per_marker_with_hex_only_where_decoded(self):
        import summarize

        def text(message: str) -> str:
            return (bytes([9, 0, 0, 0]) + message.encode()).hex()

        records = [
            {'dir': 's2c', 'name': 'TextPacket', 'hex': text('bds-sweep:mark case_1')},
            {'dir': 'c2s', 'name': 'InventoryTransactionPacket', 'hex': 'aa'},
            {'dir': 's2c', 'name': 'MoveActorDeltaPacket', 'hex': 'bb'},
            {'dir': 's2c', 'name': 'UpdateAttributesPacket', 'hex': 'cc'},
            {'dir': 's2c', 'name': 'TextPacket', 'hex': text('bds-sweep:mark end')},
            {'dir': 's2c', 'name': 'UpdateBlockPacket', 'hex': 'dd'},
        ]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'packets.jsonl'
            path.write_text('\n'.join(json.dumps(r) for r in records), encoding='utf-8')
            cut = summarize.capture_by_marker(path)
        self.assertEqual(cut, {'case_1': [
            {'dir': 'c2s', 'name': 'InventoryTransactionPacket', 'hex': 'aa'},
            {'dir': 's2c', 'name': 'UpdateAttributesPacket'},
        ]})


class RoundTwoScenarios(unittest.TestCase):
    def test_round_two_families_are_registered_and_small_enough(self):
        import scenarios
        for name in ('stairs_blocks', 'connections_blocks', 'wall_heights_blocks', 'multiface_support', 'rails',
                     'soils_more', 'coral_death'):
            self.assertIn(name, scenarios.FAMILIES)
        rails = scenarios.FAMILIES['rails']()
        self.assertEqual(len(rails), 4 * 81 * 2)
        self.assertEqual(len({item['key'] for item in rails}), len(rails))


class RoundThree(unittest.TestCase):
    """Circuit and random tick families and the wave signature."""

    def test_measured_families_have_unique_keys_and_one_layout(self):
        import circuits
        import random_ticks
        for family in list(circuits.MEASURED) + list(random_ticks.FAMILIES):
            items = scenarios.FAMILIES[family]()
            keys = [item['key'] for item in items]
            self.assertEqual(len(keys), len(set(keys)), family)
            self.assertTrue(all(key.startswith(family + '|') for key in keys), family)
        self.assertEqual(scenarios.layout(','.join(circuits.MEASURED)), 'circuits')
        self.assertEqual(scenarios.layout(','.join(random_ticks.FAMILIES)), 'fields')
        with self.assertRaises(SystemExit):
            scenarios.layout('redstone_dust,random_crops')

    def test_tnt_round2_families_use_the_blast_layout_and_players_run_alone(self):
        import tnt
        sys.path.insert(0, str(Path(__file__).parent / 'endstone-sweep' / 'src'))
        from endstone_bds_sweep import jobs
        self.assertEqual(scenarios.layout(','.join(tnt.ROUND2)), 'blast')
        for family in tnt.ROUND2:
            items = scenarios.FAMILIES[family]()
            keys = [item['key'] for item in items]
            self.assertEqual(len(keys), len(set(keys)), family)
            signatures = [jobs.step_signature(item) for item in items]
            for item, signature in zip(items, signatures):
                if item.get('solo'):
                    # The scripted player stands in one cell at a time.
                    self.assertEqual(signatures.count(signature), 1, item['key'])

    def test_coral_families_share_the_spaced_layout(self):
        import coral
        for family in list(coral.FAMILIES) + ['coral_death']:
            keys = [item['key'] for item in scenarios.FAMILIES[family]()]
            self.assertEqual(len(keys), len(set(keys)), family)
        self.assertEqual(scenarios.layout('coral_death,coral_water,coral_timing'), 'coral')
        spacing = coral.LAYOUT['spacing']
        (low_x, _, low_z), (high_x, _, high_z) = coral.LAYOUT['clear_box']
        # Water flows 7 blocks: two cells' boxes never overlap.
        self.assertGreater(min(spacing), max(high_x - low_x, high_z - low_z))

    def test_leftover_clicks_end_with_the_normal_difficulty_cases(self):
        import placements
        items = placements.items('leftovers')
        keys = [item['key'] for item in items]
        self.assertEqual(len(keys), len(set(keys)))
        changes = [i for i, item in enumerate(items) if item.get('before')]
        self.assertEqual(changes, [len(items) - 2, len(items) - 1])

    def test_signature_splits_clicks_and_commands_into_their_own_waves(self):
        sys.path.insert(0, str(Path(__file__).resolve().parent / 'endstone-sweep' / 'src'))
        from endstone_bds_sweep import jobs
        click = {'key': 'f|a', 'steps': [['build', []], ['timeline', 10, 't', [[1, ['use', [0, 0, 0], 1,
                                                                                     [0, 0, 0]]]], []]]}
        plain = {'key': 'f|b', 'steps': [['build', []], ['timeline', 10, 't', [[1, ['set', [0, 0, 0],
                                                                                     'minecraft:air', {}, True]]],
                                                         []]]}
        fast = {'key': 'f|c', 'steps': [['cmd', 'gamerule randomtickspeed 8', [0, 0, 0]]]}
        slow = {'key': 'f|d', 'steps': [['cmd', 'gamerule randomtickspeed 128', [0, 0, 0]]]}
        for item in (click, plain, fast, slow):
            self.assertEqual(list(jobs.step_signature(item)), scenarios.signature(item))
        self.assertIn('f|a', jobs.step_signature(click)[1])
        self.assertEqual(jobs.step_signature(plain)[1], 'timeline10')
        self.assertNotEqual(jobs.step_signature(fast), jobs.step_signature(slow))

    def test_circuit_rows_derive_conductors_cuts_and_climbing(self):
        trace_lit = [[0, 1, 'unpowered_repeater', {}], [0, 2, 'stone', {}], [0, 3, 'redstone_lamp', {}],
                     [4, 1, 'powered_repeater', {}], [4, 3, 'lit_redstone_lamp', {}]]
        trace_late = [[0, 1, 'unpowered_repeater', {}], [0, 2, 'bell', {}], [0, 3, 'redstone_lamp', {}],
                      [4, 1, 'powered_repeater', {}], [8, 3, 'lit_redstone_lamp', {}]]
        cut = [[0, 2, 'redstone_wire', {'redstone_signal': 0}], [0, 3, 'stone', {}],
               [5, 1, 'redstone_wire', {'redstone_signal': 15}]]
        climb = [[0, 3, 'redstone_wire', {'redstone_signal': 0}], [4, 3, 'redstone_wire', {'redstone_signal': 14}],
                 [6, 3, 'air', {}]]
        derived = summarize.circuit_blocks({
            'redstone_conductors': [[['block', 'stone', {}], 2, [], trace_lit],
                                    [['block', 'bell', {}], 2, [], trace_late]],
            'redstone_dust_cut': [[['cut', 'stone', {}], 2, [], cut]],
            'redstone_dust_blocks': [[['climb', 'acacia_trapdoor', {'open_bit': False}], 2, [], climb]],
        })
        self.assertEqual(derived['conductors'], ['minecraft:stone'])
        self.assertEqual(derived['cuts'], ['minecraft:stone'])
        # Ever lit: the dust on top popped later.
        self.assertEqual(derived['rows'], [['minecraft:acacia_trapdoor', {'open_bit': False}, True, False]])


class SleepingFixtureTests(unittest.TestCase):
    def test_sleeping_event_counts_decode_from_the_dumped_compound(self):
        body = ('LevelEventGenericPacket { event_id: 9801, __ctd__: NbtCompoundBody(b"\x03\x0bableToSleep'
                '\x02\x03\x14overworldPlayerCount\x04\x03\x13sleepingPlayerCount\x02\0") })')
        self.assertEqual(sleeping_fixture.sleeping_event(body), [2, 1])

    def test_actor_rows_keep_keys_types_and_values(self):
        body = ('data: [DataItemEntry { id: 26, payload: DataItemBytePayload(DataItemBytePayload { type_: Byte, '
                'value: 2 }) }, DataItemEntry { id: 28, payload: DataItemPosPayload(DataItemPosPayload { type_: Pos, '
                'value: BlockPos { x: 2, y: -60, z: 0 } }) }, DataItemEntry { id: 133, payload: '
                'DataItemVec3Payload(DataItemVec3Payload { type_: Vec3, value: Vec3 { x: 0.5, y: -58.37999, '
                'z: 0.5 } }) }]')
        self.assertEqual(sleeping_fixture.actor_rows(body), [
            [26, 'byte', 2], [28, 'pos', [2, -60, 0]], [133, 'vec3', [0.5, -58.37999, 0.5]]])

    def test_every_kept_click_names_a_use_on_line_of_its_script(self):
        for name, scenarios in sleeping_fixture.SCENARIOS.items():
            lines = sleeping_fixture.script_clicks(Path(__file__).resolve().parent / 'scripts' / f'{name}.txt')
            self.assertTrue(set(scenarios) <= set(lines), name)
