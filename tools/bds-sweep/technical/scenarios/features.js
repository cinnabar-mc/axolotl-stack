// W1: `/place feature` of every Bedrock feature on prepared grounds. The pilot tries each on every ground and spot; the
// main run places each on the one that suits it, many times, and counts: how often BDS builds it, how many blocks of each
// kind, how high, how low and how wide. Blocks of a kind the ground itself has are not counted. An arena keeps its ground:
// after a placement only what changed is put back.
import { BlockPermutation, BlockVolume } from '@minecraft/server';
import { shared } from './shared.js';

const { size: SIZE, deep: DEEP, high: HIGH, grounds, arenas } = shared;
const STEP = SIZE + 8;
const ORIGINS = arenas.map((_, i) => ({ x: (i % 5) * STEP, y: 40, z: Math.floor(i / 5) * STEP }));
export const options = {
  settle: 100,
  rules: ['dotiledrops false'],
  areas: [[0, 0, 5 * STEP - 1, 2 * Math.ceil(arenas.length / 5) * STEP - 1]],
};
const errors = {};
// Milliseconds of work a tick for all arenas together: the watchdog ends a server that hangs.
const BUDGET = 30;
let now = { tick: -1, until: 0 };

const known = (c, feature) => {
  if (!(feature in errors)) {
    errors[feature] = '';
    try {
      // A name /place does not know is refused before anybody asks for rights.
      c.dimension.runCommand(`place feature ${feature} ${c.text([0, 0, 0])}`);
    } catch (error) {
      errors[feature] = `${error}`.slice(0, 160);
    }
  }
  return !errors[feature];
};
const box = (c, y0, y1) => new BlockVolume(c.at([0, y0, 0]), c.at([SIZE - 1, y1, SIZE - 1]));
// The blocks of kinds the ground has not, and the ground put back.
const read = (c) => {
  const kinds = {};
  const low = [99, 99, 99];
  const high = [-99, -99, -99];
  const cells = [];
  const list = c.dimension.getBlocks(box(c, -DEEP, HIGH - 1), c.others, true);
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
// The copy of a ground lies in chunks of its own: a root system that grows up from the ground once broke those above it.
const COPY = Math.ceil(arenas.length / 5) * STEP;
const alike = (c, low = [0, -DEEP, 0], high = [SIZE - 1, HIGH - 1, SIZE - 1]) => {
  try {
    const command = `testforblocks ${c.text(low)} ${c.text(high)} ${c.text([low[0], low[1], low[2] + COPY])} all`;
    return c.dimension.runCommand(command).successCount > 0;
  } catch (error) {
    return false;
  }
};
const copy = (c, [x0, y0, z0], [x1, y1, z1]) => c.run(
  `clone ${c.text([x0, y0, z0 + COPY])} ${c.text([x1, y1, z1 + COPY])} ${c.text([x0, y0, z0])} replace force`, false);
// Puts the ground back from its copy: the box around what was built, and what else is not as in the copy, which is found by
// halves: to copy a whole arena takes a second. Says what stood there.
const mend = (c, low, high) => {
  if (high[0] >= low[0]) {
    const within = (v, axis) => Math.max(axis === 1 ? -DEEP : 0, Math.min(axis === 1 ? HIGH - 1 : SIZE - 1, v));
    copy(c, low.map((v, axis) => within(v - 1, axis)), high.map((v, axis) => within(v + 1, axis)));
  }
  const stood = {};
  if (c.loose) return stood;
  const open = [[[0, -DEEP, 0], [SIZE - 1, HIGH - 1, SIZE - 1]]];
  while (open.length) {
    const [from, to] = open.pop();
    if (alike(c, from, to)) continue;
    const sides = to.map((v, axis) => v - from[axis]);
    const axis = sides.indexOf(Math.max(...sides));
    if (sides[axis] < 3) {
      for (let x = from[0]; x <= to[0]; x++) for (let y = from[1]; y <= to[1]; y++) for (let z = from[2]; z <= to[2]; z++) {
        const [now, was] = [c.describe([x, y, z]), c.describe([x, y, z + COPY])];
        if (now !== was) stood[`${now} for ${was}`] = (stood[`${now} for ${was}`] ?? 0) + 1;
      }
      copy(c, from, to);
      continue;
    }
    const half = from[axis] + Math.floor(sides[axis] / 2);
    open.push([from, to.map((v, i) => (i === axis ? half : v))], [from.map((v, i) => (i === axis ? half + 1 : v)), to]);
  }
  return stood;
};
const count = (into, key) => (into[key] = (into[key] ?? 0) + 1);
const empty = () => ({ tries: 0, placed: 0, silent: 0, same: {}, kinds: {}, top: {}, bottom: {}, wide: {} });
// What came of a try in an arena, added to `s`; the ground is put back.
const take = (c, at, s, last) => {
  s.tries++;
  const other = c.dimension.containsBlock(box(c, -DEEP, HIGH - 1), c.others, true);
  // Only kinds the ground has: that takes a look at every cell, so once a job, or always when nothing else was ever built.
  if (!other && !((last || shared.strict) && !c.loose && !alike(c))) return;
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
  const stood = mend(c, low, high);
  if (!cells.length) for (const [what, n] of Object.entries(stood)) s.same[what] = (s.same[what] ?? 0) + n;
};
const cells = [];
// Only the console may `/place`: no script may, nor a function at any `function-permission-level`. It takes one line a tick,
// so one line does it in every arena of a crew: a function the runner types places the feature at the spot of each, then
// sets a stone; once that is there, the features are, or never will be.
const crews = shared.crews.map((crew) => ({ ...crew, n: 0, tries: 0 }));
const turn = (crew, t) => {
  const job = crew.jobs[crew.n];
  if (!job) return void (crew.over = true);
  const [feature, tries, spots] = job;
  const members = crew.arenas.map((i) => cells[i]);
  const done = members[0].block([SIZE, 0, 0]);
  if (!crew.asked) {
    if (!known(members[0], feature)) {
      members[0].note(`${feature} | refused`, { refused: errors[feature] });
      crew.n++;
      return;
    }
    if (!crew.states) {
      crew.states = members.map(() => empty());
      return;
    }
    // Every try starts from the ground alone: what flows, falls or grows on after a try is no part of the next one.
    const soiled = members.filter((c, i) => spots[i] && c.dimension.containsBlock(box(c, -DEEP, HIGH - 1), c.others, true));
    if (soiled.length && (crew.wiped = (crew.wiped ?? 0) + 1) < 20) {
      for (const c of soiled) {
        const { low, high } = read(c);
        mend(c, low, high);
      }
      return;
    }
    if (soiled.length) soiled[0].errors.push(`${feature}: the ground of ${soiled.length} arenas does not come clean`);
    crew.wiped = 0;
    members[0].ask('console', `function tech/${crew.name}_${crew.n}`);
    members[0].rows.pop();
    crew.asked = true;
    return;
  }
  if (done.typeId !== 'minecraft:stone') return;
  done.setType('minecraft:air');
  crew.asked = false;
  crew.tries++;
  members.forEach((c, i) => spots[i] && take(c, spots[i], crew.states[i], crew.tries >= tries));
  if (crew.tries < tries) return;
  // Arenas of one ground and spot count together.
  const together = {};
  members.forEach((c, i) => {
    if (!spots[i]) return;
    const sum = (together[`${feature} | ${arenas[crew.arenas[i]].ground} | ${spots[i].join(' ')}`] ??= empty());
    const s = crew.states[i];
    for (const key of ['tries', 'placed', 'silent']) sum[key] += s[key];
    for (const [name, one] of Object.entries(s.kinds)) sum.kinds[name] = (sum.kinds[name] ?? [0, 0, 0]).map((v, k) => v + one[k]);
    for (const key of ['top', 'bottom', 'wide', 'same']) for (const [at, n] of Object.entries(s[key])) sum[key][at] = (sum[key][at] ?? 0) + n;
  });
  for (const [name, s] of Object.entries(together)) members[0].note(name, s);
  crew.states = undefined;
  crew.tries = 0;
  crew.n++;
};
export const scenarios = Object.fromEntries(arenas.map(({ ground }, i) => [`features ${i}`, {
  origin: [ORIGINS[i].x, ORIGINS[i].y, ORIGINS[i].z],
  ticks: shared.ticks,
  build(c) {
    cells[i] = c;
    // Leaves change their states by themselves.
    c.loose = grounds[ground].kinds.some((kind) => kind.endsWith('leaves'));
    // A type takes its old variants along (`stone` andesite, `dirt` coarse dirt), so the ground is left out state by state,
    // but for what has many states: water, logs and leaves.
    const many = (name) => /water|air|log|leaves/.test(name);
    const kinds = grounds[ground].kinds;
    c.others = {
      excludeTypes: kinds.filter(many).map((name) => `minecraft:${name}`),
      excludePermutations: kinds.filter((name) => !many(name)).map((name) => BlockPermutation.resolve(`minecraft:${name}`)),
    };
    c.lay = [0, COPY].flatMap((off) => grounds[ground].blocks.map(([[x0, y0, z0, x1, y1, z1], block]) => [[x0, y0, z0 + off, x1, y1, z1 + off], block]));
  },
  each(c, t) {
    if (now.tick !== t) now = { tick: t, until: Date.now() + BUDGET };
    // One arena is laid a tick, boxes of at most 32,768 blocks at a time.
    if (c.lay.length) {
      if (t % arenas.length !== i) return;
      do {
        const [[x0, y0, z0, x1, y1, z1], block] = c.lay.shift();
        const layers = Math.floor(32768 / ((x1 - x0 + 1) * (z1 - z0 + 1)));
        const top = Math.min(y1, y0 + layers - 1);
        c.run(`fill ${c.text([x0, y0, z0])} ${c.text([x1, top, z1])} ${block}`, false);
        if (top < y1) c.lay.unshift([[x0, top + 1, z0, x1, y1, z1], block]);
      } while (c.lay.length && Date.now() < now.until);
      return;
    }
    if (!c.ready) {
      c.ready = true;
      if (!c.loose && !alike(c)) c.errors.push(`${ground}: the ground and its copy differ`);
      return;
    }
    if (i === arenas.length - 1 && cells.every((cell) => cell.ready)) for (const crew of crews) if (!crew.over) turn(crew, t);
  },
  over: () => crews.every((crew) => crew.over),
}]));
