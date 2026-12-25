// L1: where in a tick a player's clicks, breaks and drops are carried out.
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
const P = 'BDSSweep';
const click = (offset, face = 1) => (c) => c.order(P, `use-on ${c.text(offset)} ${face}`);
const slot = (n) => (c) => c.order(P, `select ${n}`);

export const options = { players: [P], stand: [[37.5, -60, 37.5]], settle: 60 };
export const scenarios = {
  player: {
    origin,
    ticks: 180,
    build(c) {
      board();
      for (const who of instruments) for (const name of names) c.run(`scoreboard players set ${who}.${name} t 0`);
      for (const name of ['seq', 'now', 'ready', 'direct']) c.run(`scoreboard players set ${name} t 0`);
      c.run('scoreboard players set armed t 1');
      c.run(`structure load tech:see_block_here ${c.text([8, 0, 15])}`);
      c.run(`structure load tech:see_block_late ${c.text([6, 0, 15])}`);
      c.run(`structure load tech:see_block_west ${c.text([-8, 0, 8])}`);
      c.run(`structure load tech:see_block_east ${c.text([24, 0, 8])}`);
      for (const [name, x] of [['here', 11], ['east', 27]]) {
        c.set([x, -1, 15], 'redstone_block');
        c.set([x, 0, 15], 'activator_rail', { rail_direction: 0 });
        c.run(`structure load tech:see_cart_${name} ${c.text([x, 0, 15])}`);
      }
      for (let n = 0; n < 3; n++) c.set(at[`broken${n}`], 'slime');
      c.set(at.opened, 'trapdoor');
      c.run(`replaceitem entity ${P} slot.hotbar 0 stone 16`);
      c.run(`replaceitem entity ${P} slot.hotbar 1 diamond 4`);
      c.run(`gamemode survival ${P}`);
      slot(0)(c);
    },
    at: {
      20: click([4, -1, 6]), 35: click([5, -1, 6]), 50: click([6, -1, 6]),
      65: (c) => c.order(P, `mine ${c.text(at.broken0)} 1 0`), 80: (c) => c.order(P, `mine ${c.text(at.broken1)} 1 0`),
      95: (c) => c.order(P, `mine ${c.text(at.broken2)} 1 0`),
      105: (c) => c.order(P, 'stop'), 110: slot(1),
      120: (c) => c.order(P, 'drop hotbar 1 1'),
      140: slot(5), 150: click(at.opened),
    },
    each(c, t) {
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
