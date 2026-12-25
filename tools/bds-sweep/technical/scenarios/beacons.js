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
  box.setItem(0, new ItemStack('minecraft:iron_ingot', 8));
  c.order(P, 'select 1');
};
const pay = (first, second) => ({
  // The pyramid is looked at every four seconds.
  100: (c) => c.order(P, `use-on ${c.text(BEACON)} 2`),
  106: (c) => c.order(P, 'request place 1 hotbar:0 beacon:27 ;'),
  112: (c) => c.order(P, `request beacon ${first} ${second} ; destroy 1 beacon:27 ;`),
  118(c) {
    c.order(P, 'close-inventory');
    c.note('left', c.carried(P));
  },
});
for (const layers of [1, 2, 3, 4])
  for (const [name, id] of Object.entries(POWERS)) {
    if (layers > 1 && layers < 4 && ['no power'].includes(name)) continue;
    scene(`${layers} layers, ${name}`, 210, { 0: (c) => (c.mark(name), start(c, layers)), ...pay(id, 0) });
  }
for (const [first, second] of [['speed', 'speed'], ['speed', 'regeneration'], ['speed', 'haste'], ['strength', 'strength'], ['regeneration', 'regeneration']])
  for (const layers of [3, 4])
    scene(`${layers} layers, ${first} and ${second}`, 210, { 0: (c) => start(c, layers), ...pay(POWERS[first], POWERS[second]) });
// How far, how long: the second player goes out step by step, then away and the effect runs out; the beam is covered and
// free again; a layer goes.
for (const layers of [1, 4]) {
  const reach = 10 + 10 * layers;
  scene(`${layers} layers, how far and how long`, 2700, {
    0: (c) => start(c, layers), ...pay(1, 0),
    ...Object.fromEntries([-2, -1, -0.5, 0, 0.5, 1, 1.5, 2].flatMap((more, i) => [[200 + i * 200, (c) => {
      c.run(`tp ${W} ${c.at([0, 0, 0]).x + 0.5} ${c.at([0, 0, 0]).y} ${c.at([0, 0, 0]).z + 0.5 - reach - more}`);
      c.run(`effect ${W} clear`, false);
      c.note('event', `the second player ${reach + more} from the middle, on an axis`);
    }]])),
    1800: (c) => (c.set([0, 9, 0], 'stone'), c.note('event', 'stone over the beam')),
    2000: (c) => (c.set([0, 9, 0], 'glass'), c.note('event', 'glass over the beam')),
    2150: (c) => (c.set([0, 9, 0], 'bedrock'), c.note('event', 'bedrock over the beam')),
    2300: (c) => (c.set([0, 9, 0], 'air'), c.note('event', 'the beam is free')),
    2500: (c) => (c.set([layers, 4 - layers, layers], 'air'), c.note('event', 'a block of the lowest layer goes')),
  });
}
