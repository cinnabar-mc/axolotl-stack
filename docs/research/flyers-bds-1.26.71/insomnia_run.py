"""`flyer_insomnia`'s scenes with clients that log in: insomnia_run.py CLIENT <arguments of harness.py>. CLIENT is `bds-sweep-client`.

Eight clients join once BDS listens and stay until it stops; the play begins when all are there (`--wait 8`)."""
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'tools' / 'bds-gametest'))
import harness  # noqa: E402

CLIENT = sys.argv.pop(1)
COUNT = 8
clients = []
play = harness.play


def joined(bds, watch, runtime, args, folder):
    folder.mkdir(parents=True, exist_ok=True)

    def join():
        for i in range(COUNT):
            told = (folder / f'awake{i}.log').open('w', encoding='utf-8')
            clients.append(subprocess.Popen([CLIENT, *runtime.CLIENT_ADDRESS, '--name', f'Awake{i}', '--capture-dir', str(folder / f'awake{i}')], stdout=told, stderr=subprocess.STDOUT))
            # BDS refuses a login from the same address right after another.
            time.sleep(8)

    threading.Thread(target=join, daemon=True).start()
    try:
        play(bds, watch, runtime, args, folder)
    finally:
        for client in clients:
            client.terminate()
            client.wait(timeout=10)
        # What they were sent is not asked here, and it is much.
        for i in range(COUNT):
            shutil.rmtree(folder / f'awake{i}', ignore_errors=True)


harness.play = joined
sys.argv += ['--wait', str(COUNT)]
raise SystemExit(harness.main())
