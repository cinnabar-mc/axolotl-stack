// L1: where in a tick each kind of work is done (see order.py for the instruments).
import { system, world } from '@minecraft/server';
import { shared } from './shared.js';

const { at, instruments, names, origin } = shared;
const board = () => world.scoreboard.getObjective('t') ?? world.scoreboard.addObjective('t', 't');
const read = (name) => {
  try {
    return board().getScore(name);
  } catch (error) {
    return undefined;
  }
};

export const options = {
  areas: [[0, 16, 79, 63]],
  settle: 40,
  rules: ['sendcommandfeedback false'],
};
export const scenarios = {
  order: {
    origin,
    ticks: 140,
    build(c) {
      board();
      for (const who of instruments) for (const name of names) c.run(`scoreboard players set ${who}.${name} t 0`);
      for (const name of ['seq', 'now', 'armed', 'ready', 'direct']) c.run(`scoreboard players set ${name} t 0`);
      // The same instrument in this chunk, in the one west and in the one east.
      c.run(`structure load tech:see_block_here ${c.text([8, 0, 15])}`);
      c.run(`structure load tech:see_block_west ${c.text([-8, 0, 8])}`);
      c.run(`structure load tech:see_block_east ${c.text([24, 0, 8])}`);
      for (const [name, x] of [['here', 11], ['east', 27]]) {
        c.set([x, -1, 15], 'redstone_block');
        c.set([x, 0, 15], 'activator_rail', { rail_direction: 0 });
        c.run(`structure load tech:see_cart_${name} ${c.text([x, 0, 15])}`);
      }
      // What waits for its input.
      c.set([6, 0, 1], 'unpowered_repeater', { 'minecraft:cardinal_direction': 'west', repeater_delay: 1 });
      c.set(at.lamp, 'redstone_lamp');
      c.set([1, 0, 4], 'piston', { facing_direction: 1 });
      c.set(at.left, 'stone');
      c.set(at.furnace, 'furnace');
      c.set([7, 0, 4], 'hopper', { facing_direction: 0 });
      c.fill([9, 0, 3], [12, 0, 5], 'glass');
      c.set([10, 0, 4], 'air');
      c.set(at.water, 'air');
      for (const name of ['wheat1', 'wheat2', 'wheat3']) {
        const [x, y, z] = at[name];
        c.set([x, y - 1, z], 'farmland', { moisturized_amount: 7 });
        c.set([x, y, z], 'wheat', { growth: 0 });
      }
      c.set([9, 0, 8], 'dispenser', { facing_direction: 1 });
      c.put([9, 0, 8], 0, 'stone', 5);
      c.set(at.plate, 'wooden_pressure_plate');
      c.set([9, 0, 11], 'chest');
      c.set(at.comparator, 'unpowered_comparator', { 'minecraft:cardinal_direction': 'west' });
      // The same instrument again, made after everything it watches.
      c.run(`structure load tech:see_block_late ${c.text([5, 0, 15])}`);
    },
    at: {
      4(c) {
        c.run('scoreboard players set armed t 1');
        c.set(at.coral, 'tube_coral_block');
        c.set(at.sand, 'sand');
        c.set([5, 0, 1], 'redstone_block');
        c.set([0, 0, 4], 'redstone_block');
        c.put(at.furnace, 0, 'raw_iron', 1);
        c.put(at.furnace, 1, 'coal', 1);
        c.drop([7, 3, 4], 'stone');
        c.set([10, 0, 4], 'water');
        c.set([10, 1, 4], 'glass');
        c.summon('tnt', at.tnt);
        c.run('gamerule randomtickspeed 400');
        c.set([8, 0, 8], 'redstone_block');
        c.drop([10, 2, 1], 'stone');
        c.put([9, 0, 11], 0, 'stone', 64);
        c.run('scoreboard players set ready t 1');
      },
    },
    each(c, t) {
      // The order of the tick before.
      if (t > 0) c.change('order', instruments.map((who) => [read(`order.${who}`), who]).sort((a, b) => a[0] - b[0]).map((x) => x[1]).join(' '));
      if (t > 0) c.change('direct', read('direct'));
      for (const name of names) for (const who of instruments) {
        const seen = read(`${who}.${name}`);
        if (seen) c.change(`${name} ${who}`, seen);
      }
      c.run('scoreboard players set seq t 0');
      c.run(`scoreboard players set now t ${t}`);
      c.run('function tech/see_script');
    },
  },
};
