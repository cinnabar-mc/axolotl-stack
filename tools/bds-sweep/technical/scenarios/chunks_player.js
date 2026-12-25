// L1: the order in which the chunks around a player take their turn, standing and after moving two chunks.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const names = Object.keys(shared.spots);
const board = () => world.scoreboard.getObjective('t') ?? world.scoreboard.addObjective('t', 't');
export const options = { players: ['BDSSweep'], stand: [[3.5, -60, 3.5]], settle: 60 };
export const scenarios = {
  chunks: {
    origin: [0, -60, 0],
    ticks: 160,
    build(c) {
      board();
      for (const name of names) {
        c.run(`scoreboard players set ${name} t 0`);
        c.run(`structure load tech:at_${name} ${shared.spots[name][1].join(' ')}`);
      }
      c.run('scoreboard players set seq t 0');
    },
    at: { 80: (c) => c.run('tp BDSSweep 35.5 -60 3.5') },
    each(c, t) {
      if (t > 0) {
        const seen = names.map((name) => [board().getScore(name), shared.spots[name][0]]).filter(([n]) => n);
        c.change('order', seen.sort((a, b) => a[0] - b[0]).map(([, spot]) => spot).join(' '));
      }
      for (const name of [...names, 'seq']) c.run(`scoreboard players set ${name} t 0`);
    },
  },
};
