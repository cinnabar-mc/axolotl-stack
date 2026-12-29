"""What the observer of a `flyer_sounds` run was sent: packets.py EXTRACTOR RUN.json writes `packets.json` into the run's folder,
which `distill.py` reads. EXTRACTOR is `bds-extractor` built for the protocol of that BDS."""
import json
import re
import subprocess
import sys
from pathlib import Path

DANCING = 51


def decoded(extractor, folder):
    out = folder / 'decoded.jsonl'
    subprocess.run([extractor, '--decode', str(folder / 'packets.jsonl'), '--only', 'AddActorPacket,SetActorDataPacket,LevelSoundEventPacket,TextPacket', '--output', str(out)],
                   check=True, stderr=subprocess.DEVNULL)
    rows = [json.loads(line) for line in out.read_text(encoding='utf-8').splitlines()]
    out.unlink()
    return rows


def dancing(packet):
    """Whether the actor data say that it dances; None when they do not say."""
    for item in packet['actor_data']['data']:
        if item['id'] == 0:
            return bool(item['payload']['DataItemInt64Payload']['value'] >> DANCING & 1)
    return None


def main():
    extractor, run = sys.argv[1], Path(sys.argv[2])
    folder = run.with_suffix('')
    arenas = json.loads(run.read_text(encoding='utf-8'))['arenas']
    marks, actors, sounds, mark, scene, scenes = [], {}, [], None, -1, []
    for row in decoded(extractor, folder):
        packet = row['packet']
        if row['name'] == 'TextPacket':
            if found := re.search(r'bds-sweep:mark (.*?) ;', json.dumps(packet)):
                mark = found[1]
                if mark == 'on' or mark.startswith('imitate'):
                    scenes.append({'actors': {}, 'sounds': [], 'began': row['t_ms']})
                if scenes:
                    scenes[-1][mark] = row['t_ms']
        elif row['name'] == 'AddActorPacket':
            actors[packet['target_runtime_id']['actor_runtime_id']] = packet['actor_type'].removeprefix('minecraft:')
        elif row['name'] == 'SetActorDataPacket' and scenes:
            id_ = packet['target_runtime_id']['actor_runtime_id']
            dances = dancing(packet)
            if dances is not None and id_ in actors:
                scenes[-1]['actors'].setdefault(id_, []).append([row['t_ms'], dances])
        elif row['name'] == 'LevelSoundEventPacket' and scenes and 'imitate' in str(packet['sound_event']):
            scenes[-1]['sounds'].append([row['t_ms'], packet['sound_event']])
    out, last = {}, 0
    for (name, arena), scene in zip(arenas.items(), scenes):
        case = name.split(' ', 1)[1]
        if case.startswith('dance'):
            kind = case.split()[1]
            # They were spawned in the order of their labels, and ids count up.
            labels = [label for label in arena['tracks'] if label.startswith(kind)]
            ids = sorted(i for i, k in actors.items() if k == kind and i > last)[:len(labels)]
            last = ids[-1]
            assert len(labels) == len(ids), (labels, ids)
            out[case] = {label.split()[1]: [[round(t - scene['on']), dances] for t, dances in scene['actors'].get(i, []) if t >= scene['on']] for label, i in zip(labels, ids)}
            out[case]['marks'] = {m: round(scene[m] - scene['on']) for m in ('moves', 'late', 'off') if m in scene}
        else:
            kinds = {}
            for _, sound in scene['sounds']:
                kinds[sound] = kinds.get(sound, 0) + 1
            out[case] = {'parrots': sum(label.startswith('parrot') for label in arena['tracks']), 'ticks': arena['ticks'], 'sounds': kinds}
    (folder / 'packets.json').write_text(json.dumps(out), encoding='utf-8')
    print(json.dumps(out)[:3500])


if __name__ == '__main__':
    main()
