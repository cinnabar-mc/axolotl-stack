"""What the runner does without a BDS: python -m unittest discover -s tools/bds-gametest"""

import argparse
import contextlib
import importlib.util
import io
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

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


    def test_two_files_of_one_name_are_refused_before_anything_else(self):
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(slot, 'use') as use:
            for name in ('a', 'b'):
                (Path(folder) / name).mkdir()
                (Path(folder) / name / 'same.js').write_text('export const scenarios = {};')
            files = [str(Path(folder) / name / 'same.js') for name in ('a', 'b')]
            with self.assertRaisesRegex(SystemExit, 'two scenario files are named same'):
                harness.run(argparse.Namespace(scenarios=files))
            use.assert_not_called()


class Process:
    """What the harness asks of a process; `code` is None while it runs."""

    def __init__(self, code=None):
        self.code, self.stdin, self.terminated = code, io.StringIO(), False

    returncode = property(lambda self: self.code)

    def poll(self):
        return self.code

    def wait(self, timeout=None):
        self.code = self.code or 0
        return self.code

    def terminate(self):
        self.terminated = True


def row(**fields) -> str:
    row.serial = getattr(row, 'serial', 0) + 1
    return f'[x WARN] [Scripting] GT {row.serial} 1/1 {json.dumps(fields)}'


def ended(name: str, errors=()) -> str:
    return row(arena=name, rows=[[0, 'cow', 'hp', 10]], events=[], notes=[], errors=list(errors), ticks=30)


STARTED = '[x INFO] Server started.'
PLANNED = row(planned=['f one', 'f two'])
WAVE = row(phase={'difficulty': 'Hard'}, arenas=['f one'], start=90)
SECOND = row(phase={'difficulty': 'Easy'}, arenas=['f two'], start=190)


class Slot(unittest.TestCase):
    """The real `bds_runtime` on a slot in a temporary folder; only the server process is made up."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.server = Path(folder.name).resolve() / 'server'
        # The world of a run with --keep-world.
        (self.server / 'worlds' / slot.LEVEL / 'db').mkdir(parents=True)
        for name, text in {'version.txt': '26.71', 'server.properties': 'mine=1\n', 'allowlist.json': '[]',
                           f'worlds/{slot.LEVEL}/db/kept': 'kept'}.items():
            (self.server / name).write_text(text)
        with mock.patch.dict(os.environ, {'BDS_RUNTIME': folder.name, 'BDS_PORT': '19990', 'BDS_VERSION': '1.26.71'}):
            os.environ.pop('BDS_TRANSPORT', None)
            spec = importlib.util.spec_from_file_location('bds_runtime_of_the_test', slot.SWEEP / 'bds_runtime.py')
            self.runtime = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(self.runtime)
        self.process, self.console = Process(), [STARTED]
        self.started = False
        test = self

        def start(bds):
            test.started = True
            test.assertTrue((test.server / 'worlds' / slot.LEVEL / 'behavior_packs').is_dir())
            (test.server / 'allowlist.json').write_text('rewritten')
            bds.process = test.process
            for line in test.console:
                bds.lines.put(line)

        for target, name, value in ((self.runtime, 'bds_processes', lambda: []), (self.runtime, 'udp_port_bound', lambda port: False),
                                    (self.runtime, 'tcp_port_listening', lambda port: False), (self.runtime.Bds, '_start', start),
                                    (slot, 'lower_priority', lambda: None), (slot, 'use', lambda *_: self.runtime)):
            patch = mock.patch.object(target, name, value)
            patch.start()
            self.addCleanup(patch.stop)

    def files(self) -> dict[str, bytes]:
        return {path.relative_to(self.server).as_posix(): path.read_bytes() for path in self.server.rglob('*') if path.is_file()}

    def assert_restored(self):
        self.assertEqual(self.files(), {'version.txt': b'26.71', 'server.properties': (self.server / 'server.properties').read_bytes(),
                                        'allowlist.json': b'[]'})
        self.assertEqual((self.server / 'server.properties').read_text(), 'mine=1\n')
        self.assertFalse((self.server / 'worlds' / slot.LEVEL).exists())

    def session(self):
        return slot.Session(self.runtime, self.server.parent / 'log', {'gametest': (harness.MODULES, {'scripts/main.js': ''})})

    def play(self, *console: str, timeout: float = 20, observer=None) -> tuple[int, dict, str]:
        """The exit code, the written result and what was printed."""
        self.console = list(console)
        out = self.server.parent / 'result.json'
        args = argparse.Namespace(change=[], wait=0, scenarios=['fights'], slot=None, port=None, version='1.26.71', out=out, together=40, limit=9,
                                  only='', keep_world=False, observer=observer, timeout=timeout)
        with contextlib.redirect_stdout(io.StringIO()) as told:
            code = harness.run(args)
        self.assert_restored()
        return code, json.loads(out.read_text()), told.getvalue()


class Sessions(Slot):
    def test_a_start_that_fails_leaves_the_slot_as_it_was(self):
        self.process.code, self.console = 3, []
        with self.assertRaisesRegex(RuntimeError, 'BDS exited with 3'), self.session():
            self.fail('it did not start')
        self.assertTrue(self.started)
        self.assert_restored()

    def test_an_interrupted_start_is_cleaned_up_too(self):
        with mock.patch.object(self.runtime.Bds, 'wait_for', side_effect=KeyboardInterrupt):
            with self.assertRaises(KeyboardInterrupt), self.session():
                self.fail('it did not start')
        self.assert_restored()

    def test_a_stop_that_fails_is_cleaned_up_too(self):
        with mock.patch.object(self.runtime.Bds, '__exit__', side_effect=OSError('stuck')):
            with self.assertRaisesRegex(OSError, 'stuck'), self.session():
                pass
        # The runtime's own copy, which its `__exit__` did not come to remove.
        self.runtime.BACKUP.unlink()
        self.assert_restored()

    def test_a_busy_slot_or_port_is_not_touched(self):
        (self.server / 'server.properties.bds-sweep-backup').write_text('of the session that runs')
        before = self.files()
        for name, value in (('bds_processes', ['bedrock_server.exe']), ('udp_port_bound', True), ('tcp_port_listening', True)):
            with self.subTest(name), mock.patch.object(self.runtime, name, lambda *_: value):
                with self.assertRaises(self.runtime.Busy), self.session():
                    self.fail('it did start')
                with self.assertRaisesRegex(SystemExit, 'Nothing was played'):
                    self.play()
                self.assertEqual(self.files(), before)
                self.assertFalse((self.server.parent / 'result.json').exists())
        self.assertFalse(self.started)


class Runs(Slot):
    def test_a_whole_run_is_complete(self):
        code, result, _ = self.play(STARTED, PLANNED, WAVE, ended('f one'), SECOND, ended('f two'), row(done=2, ticks=99))
        self.assertEqual((code, result['complete'], result['failed'], result['trouble']), (0, True, {}, []))
        self.assertEqual((result['planned'], result['server_ticks'], list(result['arenas'])), (['f one', 'f two'], 99, ['f one', 'f two']))

    def test_an_error_of_an_arena_is_a_failure_of_a_complete_run(self):
        code, result, told = self.play(STARTED, PLANNED, WAVE, ended('f one', ['t=3 no']), SECOND, ended('f two'), row(done=2))
        self.assertEqual((code, result['complete'], result['failed']), (1, True, {'f one': ['t=3 no']}))
        self.assertIn('! f one: t=3 no', told)

    def test_a_wave_that_fails_keeps_the_waves_before_it(self):
        error = '[x ERROR] [Scripting] TypeError: early'
        code, result, told = self.play(STARTED, PLANNED, error, WAVE, ended('f one'), row(failed='LocationInUnloadedChunkError'))
        self.assertEqual((code, result['complete'], result['failed']), (1, False, {'f two': ['did not start']}))
        self.assertEqual(result['trouble'], [error, 'failed: LocationInUnloadedChunkError'])
        self.assertEqual(result['arenas']['f one']['ticks'], 30)
        for line in (error, 'LocationInUnloadedChunkError', 'f two: did not start', 'not complete'):
            self.assertIn(line, told)

    def test_a_timeout_writes_what_there_is(self):
        error = '[x ERROR] [Scripting] TypeError: early'
        code, result, told = self.play(STARTED, PLANNED, error, WAVE, timeout=0.6)
        self.assertEqual((code, result['complete'], result['failed']), (1, False, {'f one': ['did not end'], 'f two': ['did not start']}))
        self.assertEqual(result['trouble'][0], error)
        self.assertRegex(result['trouble'][1], 'TimeoutError: not done after')
        self.assertIn(error, told)

    def test_a_crash_writes_what_there_is(self):
        self.process.code = 5
        code, result, told = self.play(STARTED, PLANNED, WAVE, ended('f one'))
        self.assertEqual((code, result['complete'], result['failed']), (1, False, {'f two': ['did not start']}))
        self.assertIn('BDS exited with 5', told)

    def test_a_start_that_fails_is_written_with_the_script_errors(self):
        self.process.code = 5
        error = '[x ERROR] [Scripting] SyntaxError: x'
        code, result, _ = self.play(error)
        self.assertEqual((code, result['complete'], result['planned'], result['arenas']), (1, False, None, {}))
        self.assertEqual(result['trouble'][0], error)
        self.assertIn('BDS exited with 5', result['trouble'][1])

    def test_an_observer_that_is_gone_ends_the_run(self):
        observer = Process(7)
        with mock.patch.object(harness.subprocess, 'Popen', return_value=observer):
            code, result, _ = self.play(STARTED, PLANNED, observer=Path('client.exe'), timeout=60)
        self.assertEqual((code, result['complete']), (1, False))
        self.assertIn('the observer exited with 7', result['trouble'][0])
        self.assertLess(result['seconds']['whole'], 10)

    def test_an_observer_that_is_gone_ends_a_run_that_keeps_talking(self):
        bds = self.runtime.Bds({}, Path('log'), endstone=False)
        bds.process = Process()

        def lines():
            for line in harness.follow(bds, 60, Process(7)):
                yield line
                if len(seen) < 3:
                    bds.lines.put('more')
        seen: list[str] = []
        bds.lines.put('first')
        with self.assertRaisesRegex(RuntimeError, 'the observer exited with 7'):
            for line in lines():
                seen.append(line)
        self.assertEqual(seen, ['first', 'more', 'more'])

    def test_an_observer_that_stays_is_stopped_at_the_end(self):
        observer = Process()
        with mock.patch.object(harness.subprocess, 'Popen', return_value=observer):
            code, _, _ = self.play(STARTED, PLANNED, WAVE, ended('f one'), SECOND, ended('f two'), row(done=2), observer=Path('client.exe'))
        self.assertEqual((code, observer.terminated), (0, True))


# The script API as far as an empty arena needs it. It prints the commands and ticking areas as it goes.
API = """
const quiet = () => new Proxy(() => {}, { get: (_, key) => (key === 'then' ? undefined : quiet()), apply: () => undefined });
const say = (row) => console.log(JSON.stringify(row));
const dimension = (id) => {
  const blocks = new Map();
  return {
    id,
    runCommand(command) {
      say({ command, id });
      const [, x, y, z, X, Y, Z, name] = command.split(' ');
      for (const at of [[x, y, z], [X, Y, Z]]) blocks.set(at.join(' '), `minecraft:${name}`);
      return { successCount: 1 };
    },
    getBlock: ({ x, y, z }) => ({ typeId: blocks.get(`${x} ${y} ${z}`) }),
    getEntities: () => [],
  };
};
const later = () => new Promise((resolve) => setTimeout(resolve));
export const system = { currentTick: 0, waitTicks: later, runInterval: (go) => setInterval(() => (system.currentTick++, go())), clearRun: clearInterval };
export const world = {
  gameRules: {}, setDifficulty() {}, setTimeOfDay() {}, getAllPlayers: () => [], getPlayers: () => [], getDimension: dimension,
  tickingAreaManager: { createTickingArea: async (_, { from, to }) => say({ from, to }), removeTickingArea() {} },
  afterEvents: new Proxy({}, { get: (_, key) => (key === 'worldLoad' ? { subscribe: (go) => setTimeout(go) } : quiet()) }),
  beforeEvents: quiet(),
};
export const BlockPermutation = quiet(), EnchantmentType = quiet(), EquipmentSlot = {}, ItemStack = quiet();
export const spawnSimulatedPlayer = quiet();
"""
JS = shutil.which('node') or shutil.which('bun')


class Changes(unittest.TestCase):
    def test_one_value_of_a_vanilla_definition_is_replaced(self):
        files = harness.changed([['entities/player.json', 'days_until_insomnia', '0']])
        vanilla = (harness.VANILLA / 'entities/player.json').read_text(encoding='utf-8')
        self.assertEqual(files, {'entities/player.json': vanilla.replace('"days_until_insomnia": 3', '"days_until_insomnia": 0')})
        head = slot.manifest('one', {}, data=True)
        self.assertEqual([module['type'] for module in head['modules']], ['script', 'data'])

    def test_a_value_that_is_not_there_once_is_refused(self):
        for key in ('nothing', 'horizontal_power'):
            with self.subTest(key), self.assertRaises(SystemExit):
                harness.changed([['entities/player.json', key, '1']])


@unittest.skipUnless(JS, 'needs node or bun')
class Probe(unittest.TestCase):
    """The scripts of the pack, outside BDS."""

    def probe(self, scenarios: str) -> tuple[list[dict], harness.Watch]:
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'package.json').write_text('{"type": "module"}')
            for path in (harness.HERE / 'pack').glob('*.js'):
                shutil.copy(path, root)
            options = {'together': 40, 'spacing': 96, 'settle': 1, 'limit': 5, 'only': '', 'wait': 0}
            (root / 'plan.js').write_text(f'export const options = {json.dumps(options)};\nexport const scenarios = {scenarios};')
            for name in harness.MODULES:
                module = root / 'node_modules' / name
                module.mkdir(parents=True)
                (module / 'package.json').write_text('{"type": "module", "main": "index.js"}')
                (module / 'index.js').write_text(API)
            ran = subprocess.run([JS, str(root / 'main.js')], capture_output=True, text=True, encoding='utf-8', timeout=60)
        self.assertEqual(ran.returncode, 0, ran.stderr)
        watch = harness.Watch()
        for line in ran.stderr.splitlines():
            watch.take(line)
        return [json.loads(line) for line in ran.stdout.splitlines()], watch

    def test_an_arena_stands_over_the_floor_of_its_dimension(self):
        said, watch = self.probe("{ o: {}, n: { dimension: 'nether' }, e: { dimension: 'minecraft:the_end' } }")
        result = watch.result()
        self.assertEqual((result['complete'], result['planned'], result['failed']), (True, ['o', 'n', 'e'], {}))
        self.assertEqual([said_['from']['y'] for said_ in said if 'from' in said_], [-60, 64, 64])
        fills = {one: [said_['command'] for said_ in said if said_.get('id') == one] for one in ('overworld', 'nether', 'minecraft:the_end')}
        # Only where there is terrain a floor, nine layers of room and a lid; four walls everywhere.
        self.assertEqual([len(commands) for commands in fills.values()], [4, 1 + 9 + 1 + 4, 1 + 9 + 1 + 4])
        self.assertEqual((fills['nether'][0], fills['nether'][1]), ('fill 95 63 -1 112 63 16 stone', 'fill 95 64 -1 112 64 16 air'))
        self.assertEqual(fills['nether'][10], 'fill 95 73 -1 112 73 16 barrier')
        for commands, low, top in zip(fills.values(), (-64, 0, 0), (320, 128, 256)):
            for command in commands:
                _, _, y, _, _, high, *_ = command.split(' ')
                self.assertTrue(low <= int(y) <= int(high) < top, command)

    def test_an_arena_that_cannot_stand_there_is_an_error(self):
        for scenario, wanted in (("{ dimension: 'nether', size: [16, 63, 16] }", 'does not fit into nether'),
                                 ("{ dimension: 'moon' }", 'no dimension moon')):
            with self.subTest(wanted):
                _, watch = self.probe(f'{{ one: {scenario} }}')
                self.assertRegex(watch.trouble[0], wanted)
                self.assertEqual((watch.result()['complete'], watch.result()['failed']), (False, {'one': ['did not start']}))


if __name__ == '__main__':
    unittest.main()
