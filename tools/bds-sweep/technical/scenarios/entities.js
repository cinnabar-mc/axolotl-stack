// L1: the order in which entities take their turn: by age, by place or by chunk.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const names = [...Object.keys(shared.carts), ...Object.keys(shared.later)];
const board = () => world.scoreboard.getObjective('t') ?? world.scoreboard.addObjective('t', 't');
const cart = ([x, z]) => `@e[type=command_block_minecart,x=${x},y=-60,z=${z},r=1.5]`;
const make = (c, name) => {
  const [x, z] = shared.carts[name] ?? shared.later[name];
  c.set([x - 16, -1, z - 16], 'redstone_block');
  c.set([x - 16, 0, z - 16], 'activator_rail');
  c.run(`structure load tech:at_${name} ${x} -60 ${z}`);
};
export const options = { areas: [[16, 16, 63, 63]], settle: 40 };
export const scenarios = {
  carts: {
    origin: [16, -60, 16],
    ticks: 270,
    build(c) {
      board();
      for (const name of [...names, 'seq']) c.run(`scoreboard players set ${name} t 0`);
      for (const name of Object.keys(shared.carts)) make(c, name);
    },
    at: {
      // What is made, killed or moved within the area, and what leaves it.
      20: (c) => c.summon('armor_stand', [30, 0, 30]),
      40: (c) => c.run('kill @e[type=armor_stand]'),
      60: (c) => c.run(`tp ${cart(shared.carts.i)} 41 -55 43`),
      80: (c) => c.run(`tp ${cart(shared.carts.e)} 26 -55 57`),
      100: (c) => c.run(`kill ${cart(shared.carts.c)}`),
      120: (c) => make(c, 'm'),
      140: (c) => c.run(`tp ${cart(shared.carts.a)} 40.5 -55 72.5`),
      160: (c) => make(c, 'n'),
      180: (c) => c.run(`kill ${cart(shared.carts.d)}`),
      200: (c) => c.run(`tp ${cart(shared.carts.b)} 40.5 -55 74.5`),
      220: (c) => make(c, 'o'),
      240: (c) => c.summon('pig', [30, 0, 30]),
      250: (c) => c.run('tp @e[type=pig] 40.5 -55 76.5'),
    },
    each(c, t) {
      const seen = names.map((name) => [board().getScore(name), name]).filter(([n]) => n).sort((a, b) => a[0] - b[0]);
      c.change('order', seen.map(([, name]) => name).join(' '));
      for (const name of [...names, 'seq']) c.run(`scoreboard players set ${name} t 0`);
    },
  },
};
