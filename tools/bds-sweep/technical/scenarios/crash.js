// D8: the server is killed so many ticks after stones moved from a player into a chest, and from a chest into another
// player: how many there are when both are back. The world was saved in between by nothing but BDS itself.
import { shared } from './shared.js';

const PLAYERS = ['BDSSweep', 'Placer1'];
const MOVE = 700;
export const options = { players: PLAYERS, stand: [[8.5, -60, 6.5], [10.5, -60, 6.5]], settle: 40, first: [8, 8], stop: MOVE + shared.after, back: true };
const inventory = (c, name) => c.player(name)?.getComponent('minecraft:inventory')?.container;
const stones = (box) => {
  let all = 0;
  for (let i = 0; box && i < box.size; i++) if (box.getItem(i)?.typeId === 'minecraft:stone') all += box.getItem(i).amount;
  return box ? all : 'none';
};
const count = (c) => ({ 'the giver': stones(inventory(c, PLAYERS[0])), 'its chest': stones(c.container([0, 0, 0])), 'the taker': stones(inventory(c, PLAYERS[1])), "the taker's chest": stones(c.container([2, 0, 0])) });
export const scenarios = {
  crash: {
    ticks: MOVE + shared.after + 60,
    unloaded: true,
    build(c) {
      c.set([0, 0, 0], 'chest').set([2, 0, 0], 'barrel');
      PLAYERS.forEach((name) => inventory(c, name).clearAll());
      inventory(c, PLAYERS[0]).addItem(c.item('stone', 16));
      c.put([2, 0, 0], 0, 'stone', 16);
    },
    at: {
      [MOVE](c) {
        c.note('before', count(c));
        inventory(c, PLAYERS[0]).clearAll();
        c.put([0, 0, 0], 0, 'stone', 16);
        c.container([2, 0, 0]).clearAll();
        inventory(c, PLAYERS[1]).addItem(c.item('stone', 16));
      },
      [MOVE + 1]: (c) => c.note('moved', count(c)),
    },
    each(c, t) {
      if (shared.session !== 2) return;
      try {
        if (t === 40) c.note('after the restart', count(c));
      } catch (error) {
        c.note('after the restart', `${error}`);
      }
    },
  },
};
