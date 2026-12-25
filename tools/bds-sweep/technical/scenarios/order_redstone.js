// L1: where in a tick redstone components change, and when a circuit takes an input into account.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const { at, instruments, names, origin, inputs, blocks } = shared;
const board = () => world.scoreboard.getObjective('t') ?? world.scoreboard.addObjective('t', 't');
const read = (name) => {
  try {
    return board().getScore(name);
  } catch (error) {
    return undefined;
  }
};
const facing = { 'minecraft:cardinal_direction': 'west' };
const states = {
  repeater: facing, comparator: facing, piston: { facing_direction: 1 }, dispenser: { facing_direction: 1 },
  observer: { 'minecraft:facing_direction': 'west' }, rail: { rail_direction: 1 },
};
const right = ([x, y, z]) => [x + 1 - origin[0], y - origin[1], z - origin[2]];

export const options = { areas: [[0, 16, 95, 63]], settle: 40 };
export const scenarios = {
  order_redstone: {
    origin,
    ticks: 80,
    build(c) {
      board();
      for (const who of instruments) for (const name of names) c.run(`scoreboard players set ${who}.${name} t 0`);
      for (const name of ['seq', 'now', 'armed', 'ready', 'direct', 'go']) c.run(`scoreboard players set ${name} t 0`);
      c.run(`structure load tech:see_block_here ${c.text([8, 0, 15])}`);
      c.run(`structure load tech:see_block_west ${c.text([-8, 0, 8])}`);
      c.run(`structure load tech:see_block_east ${c.text([24, 0, 8])}`);
      for (const [name, x] of [['here', 11], ['east', 27]]) {
        c.set([x, -1, 15], 'redstone_block');
        c.set([x, 0, 15], 'activator_rail', { rail_direction: 0 });
        c.run(`structure load tech:see_cart_${name} ${c.text([x, 0, 15])}`);
      }
      for (const name of names) {
        const [x, y, z] = at[name];
        if (name === 'torch') c.set([x, y, z], blocks[name], { torch_facing_direction: 'west' });
        else if (name === 'dust2') {
          c.set([x, y, z], 'redstone_wire');
          c.set([x + 1, y, z], 'redstone_wire');
        } else c.set([x, y, z], blocks[name], states[name]);
      }
      c.run(`structure load tech:see_block_late ${c.text([5, 0, 15])}`);
      for (const spot of Object.values(inputs)) c.set(right(spot), 'redstone_wire');
    },
    at: {
      4(c) {
        c.run('scoreboard players set armed t 1');
        for (const name of names) {
          const [x, y, z] = at[name];
          c.set([x - 1, y, z], 'redstone_block');
        }
      },
      40: (c) => c.run('scoreboard players set go t 1'),
      41: (c) => c.run('scoreboard players set go t 0'),
      61: (c) => c.run('scoreboard players set go t 2'),
      62: (c) => c.run('scoreboard players set go t 0'),
    },
    each(c, t) {
      for (const name of names) for (const who of instruments) {
        const seen = read(`${who}.${name}`);
        if (seen) c.change(`${name} ${who}`, seen);
      }
      for (const [name, spot] of Object.entries(inputs)) {
        const wire = c.block(right(spot));
        const [who, go] = name.split('.');
        const since = t - (go === '1' ? 40 : 61);
        if (since >= 0) c.change(`input ${go} ${who} dust`, `${wire.permutation.getState('redstone_signal')} power ${wire.getRedstonePower()}`);
      }
      c.run('scoreboard players set seq t 0');
      c.run(`scoreboard players set now t ${t}`);
      c.run('function tech/see_script');
    },
  },
};
