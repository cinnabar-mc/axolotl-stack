// B2: what a survival player places with every block item: a click on top of the floor with four yaws and looking
// steeply down and up, on the four sides a wall turns to the player, and under a ceiling with four yaws. Stone holds
// it everywhere. Every changed block around the click is read three ticks later, and what is left in the hand.
import { ItemStack } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5, 0, 0]], settle: 40, first: [8, 8] };
// name: the clicked block, its face (0 down, 1 up, 2 north, 3 south, 4 west, 5 east), yaw, pitch.
const TRIES = [
  ['floor 0', [0, -1, 2], 1, 0, 45], ['wall south', [0, 1, -3], 3, 180, 0], ['ceiling 0', [2, 3, 2], 0, 0, -45],
  ['floor 90', [0, -1, 2], 1, 90, 45], ['wall west', [3, 1, 0], 4, -90, 0], ['ceiling 90', [2, 3, 2], 0, 90, -45],
  ['floor 180', [0, -1, 2], 1, 180, 45], ['wall north', [0, 1, 4], 2, 0, 0], ['ceiling 180', [2, 3, 2], 0, 180, -45],
  ['floor 270', [0, -1, 2], 1, -90, 45], ['wall east', [-3, 1, 0], 5, 90, 0], ['ceiling 270', [2, 3, 2], 0, -90, -45],
  ['floor down', [0, -1, 2], 1, 0, 85], ['', [0, -1, -2], 1, 0, 0], ['', [0, -1, -2], 1, 0, 0],
  ['floor up', [0, -1, 2], 1, 0, -85],
];
const SIDE = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
const STEP = 3;
const LENGTH = TRIES.length * STEP + 6;
const LOW = [-5, -1, -5];
const HIGH = [5, 5, 6];
const arena = (c) => {
  c.fill([LOW[0], 0, LOW[2]], HIGH, 'air');
  c.fill([LOW[0], -1, LOW[2]], [HIGH[0], -1, HIGH[2]], 'stone');
  for (const [name, at] of TRIES) if (name.startsWith('wall') || name.startsWith('ceiling')) c.set(at, 'stone');
};
const near = (at) => {
  const cells = [];
  for (let x = -1; x <= 1; x++) for (let y = -1; y <= 1; y++) for (let z = -1; z <= 1; z++) cells.push([at[0] + x, at[1] + y, at[2] + z]);
  return cells;
};
export const scenarios = {
  placing: {
    ticks: shared.items.length * LENGTH + 5,
    build(c) {
      arena(c);
      c.run(`gamemode survival ${P}`);
      c.order(P, 'select 0');
    },
    each(c, t) {
      const n = Math.floor(t / LENGTH);
      const item = shared.items[n];
      if (!item) return;
      const k = t % LENGTH;
      const box = c.player(P).getComponent('minecraft:inventory').container;
      if (k === 0) {
        c.found = {};
        c.dimension.getEntities({ type: 'minecraft:item' }).forEach((e) => e.remove());
      }
      const now = TRIES[Math.floor(k / STEP)];
      if (now?.[0] && k % STEP === 0) {
        box.clearAll();
        try {
          box.setItem(0, new ItemStack(item, Math.min(2, new ItemStack(item, 1).maxAmount)));
        } catch (error) {
          c.found.error = `${error}`.slice(0, 80);
        }
        c.had = box.getItem(0)?.amount ?? 0;
        c.order(P, `look ${now[3]} ${now[4]}`);
      }
      if (now?.[0] && k % STEP === 1) c.order(P, `use-on ${c.text(now[1])} ${now[2]}`);
      // Three ticks after its click a try is read and taken away again.
      const past = TRIES[Math.floor((k - STEP - 1) / STEP)];
      if (past?.[0] && (k - STEP - 1) % STEP === 0) {
        const cell = past[1].map((v, i) => v + SIDE[past[2]][i]);
        const seen = {};
        for (const at of near(cell)) {
          const text = c.describe(at);
          const stone = at[1] === -1 || TRIES.some(([name, spot]) => name && spot.join() === at.join());
          if (text !== (stone ? 'stone' : 'air') && !text.startsWith(stone ? 'stone[' : 'air[')) seen[at.map((v, i) => v - cell[i]).join(' ')] = text;
        }
        c.found[past[0]] = seen;
        for (const at of near(cell)) {
          const stone = at[1] === -1 || TRIES.some(([name, spot]) => name && spot.join() === at.join());
          if (seen[at.map((v, i) => v - cell[i]).join(' ')]) c.run(`setblock ${c.text(at)} ${stone ? 'stone' : 'air'}`, false);
        }
      }
      if (k === LENGTH - 1) {
        // One text a distinct result: most tries give the same block.
        c.note(item, c.found);
        if (n % 40 === 39) arena(c);
      }
    },
  },
};
