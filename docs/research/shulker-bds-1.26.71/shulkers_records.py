"""What BDS saves of a shulker on every side, and of a bullet in flight."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import records


def extras():
    return {'players': ['BDSSweep'], 'after': records.records, 'actors': {'shulker_bullet': 'shulker_bullet'}, 'properties': {'difficulty': 'normal'}}
