"""Writes the random action lists both servers can play: `python lists.py OUT SEED [SEED ...]`.

The generator is `crates/unastar/src/server/game/conservation/steps.rs`, which needs nothing but the standard library: `rustc`
builds it alone, with the shape for BDS (`Shape::both`), so no server has to be built for it."""

from __future__ import annotations

import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
STEPS = REPO / 'crates/unastar/src/server/game/conservation/steps.rs'
MAIN = '''mod play {
    #[path = "%s"]
    #[allow(dead_code)]
    pub mod steps;
    pub fn list(seed: u64) -> String {
        steps::generate(&steps::Shape::both(seed)).to_string()
    }
}

fn main() {
    let mut words = std::env::args().skip(1);
    let out = std::path::PathBuf::from(words.next().unwrap());
    for seed in words {
        let list = play::list(seed.parse().unwrap());
        std::fs::write(out.join(format!("seed-{seed}.steps")), list).unwrap();
    }
}
'''


def main() -> None:
    out = Path(sys.argv[1]).resolve()
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as folder:
        source = Path(folder) / 'lists.rs'
        source.write_text(MAIN % STEPS.as_posix(), encoding='utf-8')
        program = Path(folder) / 'lists.exe'
        subprocess.run(['rustc', '--edition', '2024', '-O', str(source), '-o', str(program)], cwd=REPO, check=True)
        subprocess.run([str(program), str(out), *sys.argv[2:]], check=True)


if __name__ == '__main__':
    main()
