// L1, the rest: where in a tick a fire ages. The instruments of order.js note the first tick in which each sees that one of
// eight fires has another age: one that runs before the fire's work sees it a tick after one that runs behind it.
import { world } from '@minecraft/server';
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
export const options = { areas: [[0, 16, 79, 63]], settle: 40, rules: ['sendcommandfeedback false', 'dofiretick true', 'randomtickspeed 1'] };
export const scenarios = {
  fires: {
    origin,
    ticks: 500,
    build(c) {
      board();
      for (const who of instruments) for (const name of names) c.run(`scoreboard players set ${who}.${name} t 0`);
      for (const name of ['seq', 'now', 'armed', 'ready', 'direct']) c.run(`scoreboard players set ${name} t 0`);
      c.run(`structure load tech:see_block_here ${c.text([8, 0, 15])}`);
      c.run(`structure load tech:see_block_west ${c.text([-8, 0, 8])}`);
      c.run(`structure load tech:see_block_east ${c.text([24, 0, 8])}`);
      for (const [name, x] of [['here', 11], ['east', 27]]) {
        c.set([x, -1, 15], 'redstone_block');
        c.set([x, 0, 15], 'activator_rail', { rail_direction: 0 });
        c.run(`structure load tech:see_cart_${name} ${c.text([x, 0, 15])}`);
      }
      for (const [name, [x, y, z]] of Object.entries(at)) if (name.startsWith('rack')) c.set([x, y - 1, z], 'netherrack');
      c.run(`structure load tech:see_block_late ${c.text([5, 0, 15])}`);
    },
    at: {
      4(c) {
        for (const place of Object.values(at)) c.set(place, 'fire');
        c.run('scoreboard players set armed t 1');
      },
    },
    blocks: at,
    each(c, t) {
      if (t > 0) c.change('order', instruments.map((who) => [read(`order.${who}`), who]).sort((a, b) => a[0] - b[0]).map((x) => x[1]).join(' '));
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
