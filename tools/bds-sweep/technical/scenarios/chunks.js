// L1: the order in which the chunks of a ticking area take their turn, and command blocks in one chunk.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const names = Object.keys(shared.spots);
const board = () => world.scoreboard.getObjective('t') ?? world.scoreboard.addObjective('t', 't');
export const options = { areas: [[32, 32, 111, 111]] };
export const scenarios = {
  chunks: {
    origin: [0, -60, 0],
    unloaded: true,
    ticks: 100,
    build(c) {
      board();
      c.run('scoreboard players set seq t 0');
      for (const name of names) c.run(`structure load tech:at_${name} ${shared.spots[name].join(' ')}`);
    },
    each(c, t) {
      if (t > 0) {
        const seen = names.map((name) => [board().getScore(name), name]).sort((a, b) => a[0] - b[0]);
        c.change('order', seen.map(([, name]) => name).join(' '));
      }
      c.run('scoreboard players set seq t 0');
    },
  },
};
