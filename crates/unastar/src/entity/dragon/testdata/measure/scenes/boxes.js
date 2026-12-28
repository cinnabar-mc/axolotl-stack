// Which cells a dragon clears: a slab of wool is put around every dragon that is `perched` or flies, and what is gone a tick later is noted.
import { crystals, dragons, end, health, mark, round, run, stand, wait, say, attempt } from './main.js';
import { BlockVolume } from '@minecraft/server';
import { shared } from './shared.js';

export function* scene() {
  for (const one of crystals()) one.remove();
  stand(0.5, 130, 90.5);
  run('fill -1 129 89 1 129 91 bedrock');
  stand(0.5, 130, 90.5);
  mark('boxes');
  const wool = new Map();
  for (let t = 0, n = 0; n < shared.samples && t < shared.ticks; t++) {
    const one = dragons()[0];
    const { x, y, z } = one.location;
    const before = shared.last;
    const still = before && Math.hypot(x - before.x, y - before.y, z - before.z) < 1e-4;
    const perched = still && y < 72;
    shared.last = { x, y, z };
    const want = shared.when === 'perched' ? perched : !perched && y > 74 && Math.hypot(x, z) > 14 && Math.hypot(x, z) < 36;
    if (want && t % shared.every === 0) {
      const [a, b, c] = [Math.floor(x), Math.floor(y), Math.floor(z)];
      const low = { x: a - 12, y: b - 4, z: c - 12 };
      const high = { x: a + 12, y: b + 8, z: c + 12 };
      end.fillBlocks(new BlockVolume(low, high), 'minecraft:white_wool', { blockFilter: { includeTypes: ['minecraft:air'] } });
      const put = [];
      for (let i = low.x; i <= high.x; i++) for (let j = low.y; j <= high.y; j++) for (let k = low.z; k <= high.z; k++)
        if (attempt(() => end.getBlock({ x: i, y: j, z: k }).typeId) === 'minecraft:white_wool') put.push([i, j, k]);
      say('filled', n, round(x, 1e4), round(y, 1e4), round(z, 1e4), round(one.getRotation().y, 1e3), put.length);
      yield;
      const gone = put.filter(([i, j, k]) => end.getBlock({ x: i, y: j, z: k }).typeId === 'minecraft:air').map(([i, j, k]) => [i - a, j - b, k - c]);
      const now = one.location;
      say('gone', n, round(now.x, 1e4), round(now.y, 1e4), round(now.z, 1e4), round(one.getRotation().y, 1e3), gone);
      end.fillBlocks(new BlockVolume(low, high), 'minecraft:air', { blockFilter: { includeTypes: ['minecraft:white_wool'] } });
      n++;
    }
    yield;
  }
}
