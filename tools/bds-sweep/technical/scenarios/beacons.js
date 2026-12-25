// For #211: a beacon on 1 to 4 layers, paid for each power through its screen; which effects the payment is taken for, how
// often they come, how long and how far; and the same with the beam covered. One player pays and stands by, a second
// stands at the edges.
import { ItemStack } from '@minecraft/server';

const P = 'BDSSweep';
const W = 'BDSWatch';
export const options = { players: [P, W], stand: [[8.5, -60, 2.5], [8.5, -60, 1.5]], settle: 60, first: [8, 8], time: 'noon' };
export const scenarios = {};
const BEACON = [0, 4, 0];
// Effect ids: speed 1, haste 3, strength 5, jump boost 8, regeneration 10, resistance 11.
const POWERS = { speed: 1, haste: 3, resistance: 11, 'jump boost': 8, strength: 5, regeneration: 10, 'no power': 0 };
const effects = (c, name) => c.player(name).getEffects().map((e) => `${e.typeId.replace('minecraft:', '')} ${e.amplifier}`).sort();
const lasting = (c, name) => c.player(name).getEffects().map((e) => e.duration);
let shift = 0;
const scene = (name, ticks, at, each) => {
  const start = shift;
  shift += ticks + 2;
  scenarios[name] = {
    origin: [8, -60, 20],
    shift: start,
    ticks,
    at,
    each(c, t) {
      for (const who of [P, W]) {
        c.change(`${who} has`, effects(c, who));
        // A power that comes again starts its time anew.
        const [left] = lasting(c, who);
        if (left !== undefined && left > (c[who] ?? 0)) c.note(`${who} given`, left);
        c[who] = left;
      }
      each?.(c, t);
    },
  };
};
const pyramid = (c, layers) => {
  c.fill([-4, 0, -4], [4, 12, 4], 'air');
  for (let n = 1; n <= layers; n++) c.fill([-n, 4 - n, -n], [n, 4 - n, n], 'iron_block');
  c.set(BEACON, 'beacon');
};
const start = (c, layers) => {
  [P, W].forEach((who) => c.run(`effect ${who} clear`, false));
  pyramid(c, layers);
  // On a pillar beside the beacon, within reach of its screen.
  c.set([0, 3, -4], 'stone');
  c.run(`tp ${P} ${c.at([0, 4, -4]).x + 0.5} ${c.at([0, 4, -4]).y} ${c.at([0, 4, -4]).z + 0.5}`);
  c.run(`tp ${W} ${c.text([0, 0, -16])}`);
  const box = c.player(P).getComponent('minecraft:inventory').container;
  box.clearAll();
  box.setItem(0, new ItemStack('minecraft:iron_ingot', 32));
  c.order(P, 'select 1');
};
const pay = (at, first, second, label) => ({
  [at]: (c) => (c.note('pays for', label), [P, W].forEach((who) => c.run(`effect ${who} clear`, false)), c.order(P, `use-on ${c.text(BEACON)} 2`)),
  [at + 6]: (c) => c.order(P, 'request place 1 hotbar:0 beacon:27 ;'),
  [at + 12]: (c) => c.order(P, `request beacon ${first} ${second} ; destroy 1 beacon:27 ;`),
  [at + 18](c) {
    c.order(P, 'close-inventory');
    c.note('left', c.carried(P));
  },
});
// One payment after the other, each as long as it takes until the powers come again (four seconds).
const EACH = 104;
const PAIRS = [['speed', 'speed'], ['speed', 'regeneration'], ['speed', 'haste'], ['strength', 'strength'], ['regeneration', 'regeneration'], ['speed', 'haste'], ['jump boost', 'speed']];
for (const layers of [1, 2, 3, 4]) {
  const payments = [...Object.keys(POWERS).map((name) => [name, 'no power']), ...(layers > 2 ? PAIRS : PAIRS.slice(0, 1))];
  scene(`${layers} layers, each power`, 100 + EACH * payments.length, {
    0: (c) => (c.mark(`${layers} layers`), start(c, layers)),
    ...Object.assign({}, ...payments.map(([first, second], n) => pay(100 + n * EACH, POWERS[first], POWERS[second], second === 'no power' ? first : `${first} and ${second}`))),
  });
}
// How far, how long: the second player goes out step by step, then away and the effect runs out; the beam is covered and
// free again; a layer goes.
for (const layers of [1, 4]) {
  const reach = 10 + 10 * layers;
  scene(`${layers} layers, how far and how long`, 1900, {
    0: (c) => start(c, layers), ...pay(100, 1, 0, 'speed'),
    ...Object.fromEntries([[0, 0, -1.4], [0, 0, -1.6], [0, 0, -1.9], [0, 0, 0.4], [0, 0, 0.6], [0, 0, 1.4], [0, 0, 1.6], [1, 0, 1], [0, -1, 0]].map(([x, y, z], i) => [210 + i * 82, (c) => {
      // Out along an axis, by so much more than the reach; [1, 0, 1] is the corner, within reach on both axes.
      const at = [x ? reach - 1 : 0.5, y ? 4 : 0, x ? reach - 1 : z < 0 ? 0.5 - reach + z : z > 0 ? 0.5 + reach + z : 0.5 + reach];
      c.run(`tp ${W} ${c.at(at).x} ${c.at(at).y} ${c.at(at).z}`);
      c.run(`effect ${W} clear`, false);
      c.note('event', `the second player at ${at.map((n) => Math.round(n * 100) / 100).join(' ')} from the beacon's corner`);
    }])),
    950: (c) => (c.set([0, 9, 0], 'stone'), c.note('event', 'stone over the beam')),
    1130: (c) => (c.set([0, 9, 0], 'glass'), c.note('event', 'glass over the beam')),
    1300: (c) => (c.set([0, 9, 0], 'bedrock'), c.note('event', 'bedrock over the beam')),
    1470: (c) => (c.set([0, 9, 0], 'air'), c.note('event', 'the beam is free')),
    1650: (c) => (c.set([layers, 4 - layers, layers], 'air'), c.note('event', 'a block of the lowest layer goes')),
  });
}
