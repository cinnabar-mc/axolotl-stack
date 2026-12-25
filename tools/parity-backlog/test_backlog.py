"""python -m unittest discover -s tools/parity-backlog -p "test_*.py" """

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import backlog  # noqa: E402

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
ask = ["at most"]
'''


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
        found = backlog.assign(rows(STATUS), backlog.Sessions(SESSIONS))
        self.assertEqual(found, {'blocks:minecraft:kelp': [('G', 'grows'), ('ours', 'at most 5 a tick')],
                                 'blocks:dead_bush': [('G', None)]})
        self.assertEqual(backlog.tally(found)['G'], {'rows': 2, 'closes': 2, 'recheck': 1, 'texts': 1})

    def test_a_branch_adds_and_drops_only_what_it_changed(self):
        now = rows(STATUS)
        before = rows(STATUS.replace('"grows"', '"grows", "answered since"'))
        after = rows(STATUS.replace('"grows"', '"answered since", "sways"'))
        backlog.merge(now, before, after)
        self.assertEqual(now['blocks:minecraft:kelp']['provisional'], ['at most 5 a tick', 'sways'])

    def test_every_open_question_of_the_catalog_has_a_session(self):
        sessions = backlog.Sessions((Path(backlog.__file__).parent / 'sessions.toml').read_text(encoding='utf-8'))
        found = backlog.assign(backlog.catalog([]), sessions)
        self.assertEqual([row for row, asked in found.items() if any(home is None for home, _ in asked)], [])


if __name__ == '__main__':
    unittest.main()
