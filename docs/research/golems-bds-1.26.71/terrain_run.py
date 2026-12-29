"""`tools/bds-gametest/harness.py` on a world with terrain (seed 12345) instead of the flat one: terrain_run.py <arguments of harness.py>."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'tools' / 'bds-gametest'))
import harness  # noqa: E402
import slot  # noqa: E402


def level_dat(experiments):
    byte = slot.le_nbt.BYTE
    toggles = [(name, (byte, 1)) for name in (*experiments, 'experiments_ever_used', 'saved_with_toggled_experiments')]
    body = slot.le_nbt.write('', (slot.le_nbt.COMPOUND, [
        ('experiments', (slot.le_nbt.COMPOUND, toggles)),
        ('Generator', (slot.le_nbt.INT, 1)),
        ('RandomSeed', (slot.le_nbt.LONG, 12345)),
        ('StorageVersion', (slot.le_nbt.INT, 10)),
    ]))
    return slot.struct.pack('<ii', 10, len(body)) + body


class Session(slot.Session):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, level_type='DEFAULT', level_seed='12345', **kwargs)


slot.level_dat = level_dat
harness.slot.Session = Session
raise SystemExit(harness.main())
