// The instruments of note blocks. A field of cells beside a player: a block, a note block on it, and a block of redstone set
// beside that; every block of the palette in turn. What does not stay on the floor is tried on others, then as the upper half
// over a lower one, and last between four walls under a note block that is there first. Then one block of
// each instrument, and each head on top of a note block over dirt and over gold, struck and tuned by a player. What BDS
// sends is in the client's capture; the notes here say which block stood under which place in which tick.
import { BlockPermutation } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: ['BDSSweep', 'Placer1'], stand: [[8.5, -60, 8.5], [8.5, -60, 60.5]], settle: 60, rules: ['randomtickspeed 0', 'dotiledrops false', 'dofiretick false', 'tntexplodes false'] };
const WIDE = 7;
const STEP = 3;
const CELLS = [];
for (let x = 0; x < WIDE; x++) for (let z = 0; z < WIDE; z++) if (x !== 3 || z !== 3) CELLS.push([x * STEP - 9, z * STEP - 9]);
const ROUND = 12;
const LOW = [-11, -1, -11];
const HIGH = [11, 3, 11];
let left = shared.blocks.map((name) => [name, 0]);
const lost = [];
const set = (c, at, name) => {
  try {
    c.block(at).setPermutation(BlockPermutation.resolve(`minecraft:${name}`));
    return true;
  } catch (error) {
    return `${error}`.slice(0, 80);
  }
};
// The last two ways to keep a block: as an upper half, and between walls, on every side of it that a state names.
const UPPER = shared.floors.length;
const WALLED = UPPER + 1;
const wayOf = (c, [x, z], name, way) => {
  if (way === UPPER) {
    set(c, [x, -2, z], 'dirt');
    const half = (bit) => BlockPermutation.resolve(`minecraft:${name}`, { upper_block_bit: bit });
    try {
      c.block([x, -1, z]).setPermutation(half(false));
      c.block([x, 0, z]).setPermutation(half(true));
      return true;
    } catch (error) {
      return `${error}`.slice(0, 80);
    }
  }
  if (way !== WALLED) return way && set(c, [x, -1, z], shared.floors[way]), set(c, [x, 0, z], name);
  for (const [dx, dz] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) set(c, [x + dx, 0, z + dz], name === 'cocoa' ? 'jungle_log' : 'stone');
  set(c, [x, 1, z], 'noteblock');
  let block = BlockPermutation.resolve(`minecraft:${name}`);
  for (const [state, value] of [['facing_direction', 2], ['coral_direction', 0], ['torch_facing_direction', 'west'], ['vine_direction_bits', 15], ['multi_face_direction_bits', 63]])
    if (state in block.getAllStates()) block = block.withState(state, value);
  c.block([x, 0, z]).setPermutation(block);
  return true;
};
let done = false;
export const scenarios = {
  powered: {
    origin: [8, -60, 8],
    ticks: 4000,
    build(c) {
      c.run(`gamemode survival ${P}`);
      c.run(`effect ${P} resistance infinite 255 true`);
      c.run(`effect ${P} fire_resistance infinite 255 true`);
    },
    each(c, t) {
      if (done) return;
      const k = t % ROUND;
      if (k === 0) {
        if (!left.length) {
          done = true;
          c.note('lost', lost);
          return;
        }
        for (const e of c.dimension.getEntities({ excludeTypes: ['minecraft:player'] })) e.remove();
        for (const _ of [1, 2]) c.fill([LOW[0], 0, LOW[2]], HIGH, 'air');
        c.fill(LOW, [HIGH[0], -1, HIGH[2]], 'stone').fill([LOW[0], -2, LOW[2]], [HIGH[0], -2, HIGH[2]], 'dirt');
        c.batch = left.splice(0, CELLS.length);
        c.run(`tp ${P} ${c.text([0, 0, 0])}`);
      }
      const each = (act) => c.batch.forEach((job, n) => act(CELLS[n], job));
      if (k === 1) each(([x, z], [name, floor]) => {
        let said;
        try {
          said = wayOf(c, [x, z], name, floor);
        } catch (error) {
          said = `${error}`.slice(0, 80);
        }
        if (said !== true) lost.push([name, said]);
      });
      if (k === 3) each(([x, z], [, way]) => way !== WALLED && set(c, [x, 1, z], 'noteblock'));
      if (k === 5) {
        const under = {};
        each(([x, z], job) => {
          const now = c.block([x, 0, z]).typeId.slice(10);
          if (now === job[0] && c.block([x, 1, z]).typeId === 'minecraft:noteblock') under[c.text([x, 1, z])] = now;
          else if (job[1] < WALLED) left.push([job[0], job[1] + 1]);
          else lost.push([job[0], now]);
        });
        c.mark(`strike ${t}`);
        c.note(`strike ${t}`, under);
        each(([x, z]) => set(c, [x + 1, 1, z], 'redstone_block'));
      }
    },
  },
};
// A second place, for the hand: struck once, tuned three times and struck again; then a head put on it, struck and powered.
const TOPS = [undefined, ...shared.heads, 'stone', 'glass', 'torch', 'water'];
const PLAYS = [...shared.struck.map((name) => [name, undefined]), ...(shared.tops ? ['dirt', 'gold_block', 'copper_block'] : []).flatMap((name) => TOPS.slice(1).map((top) => [name, top]))];
const EACH = 40;
const HAND = 'Placer1';
scenarios.struck = {
  origin: [8, -60, 60],
  ticks: PLAYS.length * EACH,
  build: (c) => c.run(`gamemode survival ${HAND}`),
  each(c, t) {
    const play = PLAYS[Math.floor(t / EACH)];
    if (!play) return;
    const [name, top] = play;
    const k = t % EACH;
    if (k === 0) {
      for (const _ of [1, 2]) c.fill([-2, 0, 1], [2, 3, 4], 'air');
      set(c, [0, 0, 2], name);
      set(c, [0, 1, 2], 'noteblock');
      if (top) set(c, [0, 2, 2], top);
      c.run(`tp ${HAND} ${c.text([0, 0, 0])} 0 10`);
      c.order(HAND, 'look 0 10');
    }
    const say = (what) => (c.mark(`${what} ${name} ${top ?? '-'}`), c.note(`${what} ${t}`, [name, top ?? '-', c.text([0, 1, 2]), c.describe([0, 0, 2]), c.describe([0, 2, 2])]));
    if (k === 6 || k === 24) {
      say(k === 6 ? 'hit' : 'hit again');
      c.order(HAND, `mine ${c.text([0, 1, 2])} 2 0`);
    }
    if (k === 9 || k === 27) c.order(HAND, 'stop');
    if ([13, 16, 19].includes(k)) {
      if (k === 13) say('tune');
      c.order(HAND, `use-on ${c.text([0, 1, 2])} 2`);
    }
    if (k === 32) {
      say('power');
      set(c, [1, 1, 2], 'redstone_block');
    }
  },
};
scenarios.powered.over = () => done;
scenarios.struck.over = (c) => c.t >= PLAYS.length * EACH - 1;
