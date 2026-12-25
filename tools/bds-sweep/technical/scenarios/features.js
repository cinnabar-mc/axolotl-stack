// W1: `/place feature` of every Bedrock feature on prepared grounds. The pilot tries each on every ground and spot; the
// main run places each on the one that suits it, many times, and counts: how often BDS builds it, how many blocks of each
// kind, how high, how low and how wide. Blocks of a kind the ground itself has are not counted. An arena keeps its ground:
// after a placement only what changed is put back.
import { BlockVolume } from '@minecraft/server';
import { shared } from './shared.js';

const { size: SIZE, deep: DEEP, high: HIGH, grounds, arenas } = shared;
const STEP = SIZE + 8;
const ORIGINS = arenas.map((_, i) => ({ x: (i % 5) * STEP, y: 40, z: Math.floor(i / 5) * STEP }));
export const options = {
  settle: 100,
  rules: ['dotiledrops false'],
  areas: [[0, 0, 5 * STEP - 1, Math.ceil(arenas.length / 5) * STEP - 1]],
};
const errors = {};
// Milliseconds of work a tick for all arenas together: the watchdog ends a server that hangs.
const BUDGET = 30;
let now = { tick: -1, until: 0 };

// What the ground has at a cell, from its boxes; the last box wins.
const plan = (ground) => {
  const cells = new Array(SIZE * SIZE * (DEEP + HIGH)).fill('air');
  for (const [[x0, y0, z0, x1, y1, z1], block] of ground.blocks)
    for (let x = x0; x <= x1; x++) for (let z = z0; z <= z1; z++) for (let y = y0; y <= y1; y++) cells[(x * SIZE + z) * (DEEP + HIGH) + y + DEEP] = block;
  return (x, y, z) => cells[(x * SIZE + z) * (DEEP + HIGH) + y + DEEP];
};
// `/place` wants an admin: a function has that level (`function-permission-level`), a script has not. What came of it
// shows beside the untouched copy, a tick later.
const place = (c, feature, at) => {
  try {
    // A name /place does not know is refused before anybody asks for rights.
    if (!(feature in errors)) {
      errors[feature] = undefined;
      c.dimension.runCommand(`place feature ${feature} ${c.text(at)}`);
    }
    if (errors[feature]) return false;
    c.dimension.runCommand(`execute positioned ${c.text(at)} run function tech/${feature.slice(10).replace(/\W/g, '_')}`);
    return true;
  } catch (error) {
    errors[feature] = `${error}`.slice(0, 160);
    return false;
  }
};
const box = (c, y0, y1) => new BlockVolume(c.at([0, y0, 0]), c.at([SIZE - 1, y1, SIZE - 1]));
// The blocks of kinds the ground has not, and the ground put back.
const read = (c) => {
  const kinds = {};
  const low = [99, 99, 99];
  const high = [-99, -99, -99];
  const cells = [];
  const list = c.dimension.getBlocks(box(c, -DEEP, HIGH - 1), { excludeTypes: c.kinds }, true);
  for (const at of list.getBlockLocationIterator()) {
    const name = c.dimension.getBlock(at).typeId.slice(10);
    kinds[name] = (kinds[name] ?? 0) + 1;
    const cell = [at.x - c.origin.x, at.y - c.origin.y, at.z - c.origin.z];
    cells.push(cell);
    cell.forEach((v, i) => {
      low[i] = Math.min(low[i], v);
      high[i] = Math.max(high[i], v);
    });
  }
  return { kinds, low, high, cells };
};
const COPY = 64;
const alike = (c) => {
  try {
    const command = `testforblocks ${c.text([0, -DEEP, 0])} ${c.text([SIZE - 1, HIGH - 1, SIZE - 1])} ${c.text([0, COPY - DEEP, 0])} all`;
    return c.dimension.runCommand(command).successCount > 0;
  } catch (error) {
    return false;
  }
};
const mend = (c, cells) => {
  // From the top, so that nothing loses its hold and nothing falls.
  cells.sort((a, b) => b[1] - a[1]);
  for (const cell of cells) c.block(cell).setType(`minecraft:${c.plan(...cell)}`);
  // One kind of the ground in the place of another shows only beside the untouched copy; finding it takes every cell.
  if (alike(c)) return;
  for (const kind of c.kinds) {
    const list = c.dimension.getBlocks(box(c, -DEEP, HIGH - 1), { includeTypes: [kind] }, true);
    const name = kind.slice(10);
    const wrong = [];
    for (const at of list.getBlockLocationIterator()) {
      const cell = [at.x - c.origin.x, at.y - c.origin.y, at.z - c.origin.z];
      if (c.plan(...cell) !== name) wrong.push(cell);
    }
    for (const cell of wrong) c.block(cell).setType(`minecraft:${c.plan(...cell)}`);
  }
};
const count = (into, key) => (into[key] = (into[key] ?? 0) + 1);
export const scenarios = Object.fromEntries(arenas.map(({ ground, jobs }, i) => [`features ${i}`, {
  origin: [ORIGINS[i].x, ORIGINS[i].y, ORIGINS[i].z],
  ticks: shared.ticks,
  build(c) {
    c.plan = plan(grounds[ground]);
    c.kinds = grounds[ground].kinds.map((name) => `minecraft:${name}`);
    c.n = 0;
    c.lay = [0, COPY].flatMap((up) => grounds[ground].blocks.map(([[x0, y0, z0, x1, y1, z1], block]) => [[x0, y0 + up, z0, x1, y1 + up, z1], block]));
  },
  each(c, t) {
    if (now.tick !== t) now = { tick: t, until: Date.now() + BUDGET };
    // One arena is laid a tick, a box of at most 32,768 blocks at a time.
    if (c.lay.length) {
      if (t % arenas.length !== i) return;
      const [[x0, y0, z0, x1, y1, z1], block] = c.lay.shift();
      const layers = Math.floor(32768 / ((x1 - x0 + 1) * (z1 - z0 + 1)));
      const top = Math.min(y1, y0 + layers - 1);
      c.run(`fill ${c.text([x0, y0, z0])} ${c.text([x1, top, z1])} ${block}`, false);
      if (top < y1) c.lay.unshift([[x0, top + 1, z0, x1, y1, z1], block]);
      return;
    }
    if (!c.checked) {
      c.checked = true;
      if (!alike(c)) c.errors.push(`${ground}: the ground and its copy differ`);
    }
    // Every arena gets its turn first in some tick.
    const mine = (t + i) % arenas.length === 0;
    while (mine || Date.now() < now.until) {
      const job = jobs[c.n];
      if (!job) return void (c.over = true);
      const [feature, at, tries] = job;
      const s = (c.state ??= { tries: 0, placed: 0, silent: 0, kinds: {}, top: {}, bottom: {}, wide: {} });
      if (!c.waits) {
        if (place(c, feature, at)) c.waits = t;
        else {
          c.note(`${feature} | ${ground} | ${at.join(' ')}`, { refused: errors[feature] });
          c.state = undefined;
          c.n++;
        }
        return;
      }
      if (c.waits === t) return;
      c.waits = 0;
      s.tries++;
      if (!alike(c)) {
        const { kinds, low, high, cells } = read(c);
        s.placed++;
        if (!cells.length) s.silent++;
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
        mend(c, cells);
      }
      if (s.tries >= tries) {
        c.note(`${feature} | ${ground} | ${at.join(' ')}`, s);
        c.state = undefined;
        c.n++;
      }
      if (mine || Date.now() >= now.until) return;
    }
  },
  over: (c) => c.over,
}]));
