// W1: `/place feature` of every Bedrock feature on prepared grounds. The pilot tries each on every ground and spot; the
// main run places each on the one that suits it, many times, and counts: how often BDS builds it, how many blocks of each
// kind, how high, how low and how wide. Blocks of a kind the ground itself has are not counted.
import { BlockVolume } from '@minecraft/server';
import { shared } from './shared.js';

const SIZE = 40;
const DEEP = 14;
const HIGH = 34;

const ARENAS = [[0, 0], [48, 0], [96, 0], [0, 48], [48, 48], [96, 48], [0, 96], [48, 96], [96, 96]].map(([x, z]) => ({ x, y: 40, z }));
export const options = { settle: 60, rules: ['dotiledrops false'], areas: ARENAS.map(({ x, z }) => [x, z, x + SIZE - 1, z + SIZE - 1]) };
// name: what lies where, from below; `at` the spots tried, from the arena's low corner, `level` 0 the first cell over the ground.
const G = shared.grounds;
const errors = {};
const place = (c, feature, { x, y, z }) => {
  try {
    return c.dimension.runCommand(`place feature ${feature} ${x} ${y} ${z}`).successCount > 0;
  } catch (error) {
    errors[feature] ??= `${error}`.slice(0, 160);
    return undefined;
  }
};
const fill = (c, o, [x0, y0, z0, x1, y1, z1], block) => c.dimension.runCommand(
  `fill ${o.x + x0} ${o.y + y0} ${o.z + z0} ${o.x + x1} ${o.y + y1} ${o.z + z1} ${block}`);
const lay = (c, o, ground) => {
  // `/fill` takes 32,768 blocks.
  for (let y = -DEEP; y < HIGH; y += 16) fill(c, o, [0, y, 0, SIZE - 1, Math.min(y + 15, HIGH - 1), SIZE - 1], 'air');
  for (const [box, block] of G[ground].blocks) {
    try {
      fill(c, o, box, block);
    } catch (error) {
      c.errors.push(`${ground} ${block}: ${error}`);
    }
  }
};
const read = (c, o, ground) => {
  const volume = new BlockVolume({ x: o.x, y: o.y - DEEP, z: o.z }, { x: o.x + SIZE - 1, y: o.y + HIGH - 1, z: o.z + SIZE - 1 });
  const list = c.dimension.getBlocks(volume, { excludeTypes: G[ground].kinds.map((name) => `minecraft:${name}`) }, true);
  const kinds = {};
  const low = [99, 99, 99];
  const high = [-99, -99, -99];
  for (const at of list.getBlockLocationIterator()) {
    const name = c.dimension.getBlock(at).typeId.slice(10);
    kinds[name] = (kinds[name] ?? 0) + 1;
    [at.x - o.x, at.y - o.y, at.z - o.z].forEach((v, i) => {
      low[i] = Math.min(low[i], v);
      high[i] = Math.max(high[i], v);
    });
  }
  return { kinds, low, high };
};
const spot = (o, [x, y, z]) => ({ x: o.x + x, y: o.y + y, z: o.z + z });
const count = (into, key) => (into[key] = (into[key] ?? 0) + 1);
const jobs = shared.jobs;
export const scenarios = Object.fromEntries(ARENAS.map((o, i) => [`features ${i}`, {
  origin: [o.x, o.y, o.z],
  ticks: shared.ticks,
  build(c) {
    c.n = i;
  },
  each(c) {
    // About 12 ms of work a tick over all arenas.
    const until = Date.now() + 5;
    while (Date.now() < until) {
      const job = jobs[c.n];
      if (!job) return void (c.over = true);
      const [feature, ground, at, tries] = job;
      if (!c.state) {
        if (c.ground !== ground || c.dirty) lay(c, o, ground);
        Object.assign(c, { ground, dirty: false, state: { tries: 0, placed: 0, silent: 0, kinds: {}, top: {}, bottom: {}, wide: {} } });
        return;
      }
      const s = c.state;
      const built = place(c, feature, spot(o, at));
      s.tries++;
      if (built) {
        const { kinds, low, high } = read(c, o, ground);
        s.placed++;
        if (high[0] < 0) s.silent++;
        else {
          for (const [name, n] of Object.entries(kinds)) {
            const sum = (s.kinds[name] ??= [0, 0, 0]);
            sum[0]++;
            sum[1] += n;
            sum[2] += n * n;
          }
          count(s.top, high[1] - at[1]);
          count(s.bottom, low[1] - at[1]);
          count(s.wide, Math.max(high[0] - low[0], high[2] - low[2]) + 1);
        }
        lay(c, o, ground);
      }
      if (built === undefined || s.tries >= tries) {
        c.note(`${feature} | ${ground} | ${at.join(' ')}`, built === undefined ? { refused: errors[feature] } : s);
        c.dirty = true;
        c.state = undefined;
        c.n += ARENAS.length;
      }
      if (built) return;
    }
  },
  over: (c) => c.over,
}]));

