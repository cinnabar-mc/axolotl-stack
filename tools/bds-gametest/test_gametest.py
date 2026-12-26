"""What the runner does without a BDS: python -m unittest discover -s tools/bds-gametest"""

import json
import re
import tempfile
import unittest
from pathlib import Path

import harness
import slot
from slot import le_nbt


class Lines(unittest.TestCase):
    def test_a_row_in_parts_is_joined_whatever_comes_between(self):
        joiner = harness.Joiner()
        head = '[2026-12-26 16:00:00:000 WARN] [Scripting] GT '
        self.assertIsNone(joiner.feed(head + '7 1/2 {"done":'))
        self.assertIsNone(joiner.feed('[...] INFO] Server started.'))
        self.assertEqual(joiner.feed(head + '8 1/1 {"ticks":5}'), {'ticks': 5})
        self.assertEqual(joiner.feed(head + '7 2/2 3}'), {'done': 3})

    def test_a_script_that_does_not_load_is_noticed(self):
        for line in ('[x ERROR] [Scripting] Plugin [gametest - 1.0.0] - failed to create context.',
                     '[x ERROR] [Scripting] ReferenceError: a is not defined    at <anonymous> (main.js:1)'):
            self.assertRegex(line, harness.SCRIPT_ERROR)
        self.assertNotRegex('[x INFO] Server started.', harness.SCRIPT_ERROR)


class Results(unittest.TestCase):
    ROWS = [
        {'phase': {'difficulty': 'Hard'}, 'arenas': ['f one'], 'start': 90},
        {'arena': 'f one', 'rows': [[0, 'cow', 'type', 'cow'], [1, 'cow', 'hp', 10]], 'events': [], 'notes': [], 'errors': []},
        {'arena': 'f one', 'rows': [[20, 'cow', 'hp', 4]], 'events': [[20, 'entityHurt', {'who': 'cow', 'damage': 6}]],
         'notes': [[3, 'hello', None]], 'errors': [], 'ticks': 30},
        {'done': 1},
    ]

    def test_flushes_become_one_arena(self):
        arena = harness.assemble(self.ROWS)['f one']
        self.assertEqual(arena['phase'], {'difficulty': 'Hard'})
        self.assertEqual(arena['tracks']['cow'], {'type': [[0, 'cow']], 'hp': [[1, 10], [20, 4]]})
        self.assertEqual((len(arena['events']), len(arena['notes']), arena['ticks']), (1, 1, 30))

    def test_a_value_holds_until_the_next(self):
        track = harness.assemble(self.ROWS)['f one']['tracks']['cow']['hp']
        self.assertEqual([harness.value_at(track, tick) for tick in (0, 1, 19, 20, 99)], [None, 10, 10, 4, 4])


class World(unittest.TestCase):
    def test_level_dat_switches_the_experiment_on(self):
        data = slot.level_dat(slot.EXPERIMENTS)
        _, root, end = le_nbt.read(data, 8)
        self.assertEqual((int.from_bytes(data[4:8], 'little'), end), (len(data) - 8, len(data)))
        self.assertEqual(le_nbt.plain(root)['experiments'],
                         {'gametest': 1, 'experiments_ever_used': 1, 'saved_with_toggled_experiments': 1})

    def test_only_the_world_of_the_harness_goes(self):
        with tempfile.TemporaryDirectory() as folder:
            server = Path(folder)
            (server / 'worlds' / 'mine').mkdir(parents=True)
            world = slot.new_world(server, {'gametest': (harness.MODULES, {'scripts/main.js': '// x'})})
            head = json.loads((world / 'behavior_packs/gametest/manifest.json').read_text())
            self.assertEqual({d['module_name']: d['version'] for d in head['dependencies']}, harness.MODULES)
            self.assertEqual(json.loads((world / 'world_behavior_packs.json').read_text())[0]['pack_id'], head['header']['uuid'])
            slot.remove_world(server)
            self.assertEqual([path.name for path in (server / 'worlds').iterdir()], ['mine'])

    def test_a_slot_must_be_named_and_never_the_port_of_the_players(self):
        with self.assertRaises(SystemExit):
            slot.use('C:/x', 19132, '1.26.71')


class Plans(unittest.TestCase):
    def test_every_scenario_file_is_in_the_plan_and_nothing_it_imports_is_missing(self):
        paths = sorted((harness.HERE / 'scenarios').glob('*.js'))
        files = harness.plan(paths, {})
        for name, text in files.items():
            for wanted in re.findall(r"from '(\.[^']+)'", text):
                there = (Path('/') / name).parent.joinpath(wanted).as_posix()
                parts: list[str] = []
                for part in there.split('/'):
                    parts = parts[:-1] if part == '..' else parts if part in ('.', '') else [*parts, part]
                self.assertIn('/'.join(parts), files, f'{name} imports {wanted}')


if __name__ == '__main__':
    unittest.main()
