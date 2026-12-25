"""python -m unittest discover -s tools/parity-backlog -p "test_*.py" """

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import backlog  # noqa: E402
import settle  # noqa: E402

STATUS = '''# Parity status: Blocks (blocks).

# plants (2)
"minecraft:kelp" = { status = "done", provisional = ["grows", "at most 5 a tick"] }
dead_bush = { status = "done", tests = ["a.rs::b"] }

# stone (1)
"minecraft:stone" = { status = "verified", evidence = "a.json" }
'''
SESSIONS = '''
[[session]]
id = "G"
title = "garden"
work = 1
ask = ["kelp"]
recheck = ["^blocks:"]
[[session]]
id = "ours"
title = "limits"
'''
OURS = frozenset(['at most 5 a tick'])


def rows(text: str) -> dict:
    return backlog.parse('blocks', backlog.split('blocks', text))


class Backlog(unittest.TestCase):
    def test_rows_stand_under_their_family(self):
        self.assertEqual({row: entry['family'] for row, entry in rows(STATUS).items()},
                         {'blocks:minecraft:kelp': 'plants', 'blocks:dead_bush': 'plants',
                          'blocks:minecraft:stone': 'stone'})

    def test_a_row_over_two_lines_is_refused(self):
        with self.assertRaises(SystemExit):
            backlog.split('blocks', STATUS + '  tests = []\n')

    def test_what_is_ours_is_no_question_wherever_it_stands_in_the_file(self):
        found = backlog.assign(rows(STATUS), backlog.Sessions(SESSIONS, OURS))
        self.assertEqual(found, {'blocks:minecraft:kelp': [('G', 'grows'), ('ours', 'at most 5 a tick')],
                                 'blocks:dead_bush': [('G', None)]})
        self.assertEqual(backlog.tally(found)['G'], {'rows': 2, 'closes': 2, 'recheck': 1, 'texts': 1})

    def test_a_row_that_needs_no_recording_is_no_question_until_a_value_is_open(self):
        shown = STATUS.replace('tests = ["a.rs::b"]', 'tests = ["a.rs::b"], no_recording = "ungiven"')
        entry = rows(shown)['blocks:dead_bush']
        self.assertEqual(backlog.column(entry), 'done, no recording needed')
        self.assertNotIn('blocks:dead_bush', backlog.assign(rows(shown), backlog.Sessions(SESSIONS)))
        self.assertEqual(backlog.column({**entry, 'provisional': ['a radius']}), 'done, provisional')

    def test_a_text_is_a_limit_only_word_for_word(self):
        sessions = backlog.Sessions(SESSIONS, OURS)
        self.assertEqual(sessions.asks('blocks:minecraft:kelp', 'at most 5 a tick'), 'ours')
        self.assertEqual(sessions.asks('blocks:minecraft:kelp', 'at most 5 a tick, not measured'), 'G')

    def test_an_item_bds_refuses_to_give_is_asked_by_picking_its_block(self):
        text = STATUS.replace('dead_bush', '"minecraft:oak_double_slab"')
        found = backlog.assign(backlog.parse('items', backlog.split('items', text)), backlog.Sessions(SESSIONS))
        self.assertEqual(found['items:minecraft:oak_double_slab'], [('B11', None)])

    def test_settling_moves_our_limits_and_keeps_everything_else(self):
        text, moved = settle.settled('blocks', STATUS, backlog.Sessions(SESSIONS, OURS), set())
        self.assertEqual(moved, {'blocks:minecraft:kelp': ['limit: at most 5 a tick']})
        self.assertEqual(text, STATUS.replace('provisional = ["grows", "at most 5 a tick"]',
                                              'provisional = ["grows"], limits = ["at most 5 a tick"]'))

    def test_settling_marks_done_rows_of_ungiven_items_only(self):
        text = STATUS.replace('dead_bush', '"minecraft:water/fuel"').replace('status = "verified"', 'status = "partial"')
        settled, moved = settle.settled('items', text, backlog.Sessions(SESSIONS), {'minecraft:water', 'minecraft:stone'})
        self.assertIn('"minecraft:water/fuel" = { status = "done", tests = ["a.rs::b"], no_recording = "ungiven" }', settled)
        self.assertEqual([row for row, what in moved.items() if 'ungiven' in what], ['items:minecraft:water/fuel'])

    def test_a_branch_adds_and_drops_only_what_it_changed(self):
        now = rows(STATUS)
        before = rows(STATUS.replace('"grows"', '"grows", "answered since"'))
        after = rows(STATUS.replace('"grows"', '"answered since", "sways"'))
        backlog.merge(now, before, after)
        self.assertEqual(now['blocks:minecraft:kelp']['provisional'], ['at most 5 a tick', 'sways'])

    def test_every_open_question_of_the_catalog_has_a_session(self):
        catalog = backlog.catalog([])
        found = backlog.assign(catalog, backlog.read_sessions(catalog))
        self.assertEqual([row for row, asked in found.items() if any(home is None for home, _ in asked)], [])


if __name__ == '__main__':
    unittest.main()
