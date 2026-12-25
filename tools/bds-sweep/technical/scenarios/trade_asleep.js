// A fletcher that goes to bed, clicked at every 30 ticks from dusk on, then asleep from beside the bed, from further off, from the bed's foot and by a player who was put onto it
// the tick before; then in the morning. Each click is a mark; `state` is what the villager was then: asleep, on the ground, how high it lay, how far the player's eyes were.
// Called `trading` for `technical_wire.py trading`, which lists the screens by mark.
import { bed } from './village.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5, 0, 0]], settle: 20, areas: [], time: '3000', rules: ['dodaylightcycle false'] };
export const scenarios = {};
const round = (n) => Math.round(n * 100) / 100;
const one = (c) => c.dimension.getEntities({ type: 'minecraft:villager_v2', location: c.at([0, 0, 0]), maxDistance: 20 })[0];
const at = {
  0(c) {
    // A pen of four by five: the bed at one end, the table at the other.
    c.fill([-1, 0, -1], [4, 2, 5], 'glass').fill([0, 0, 0], [3, 2, 4], 'air');
    bed(c, [0, 0, 0]);
    c.set([3, 0, 4], 'fletching_table');
    c.run(`gamemode survival ${P}`);
    c.run(`clear ${P}`, false);
    c.order(P, 'select 4');
    c.run(`tp ${P} ${c.text([2.5, 0, 2.5])} 180 20`);
  },
  5: (c) => c.run(`summon villager f1 ${c.text([1.5, 0, 2.5])}`),
  15: (c) => one(c).triggerEvent('minecraft:become_fletcher'),
};
let clock = 200;
const click = (label, { before, wait = 30 } = {}) => {
  at[clock] = (c) => before?.(c);
  at[clock + 1] = (c) => {
    const e = one(c);
    const eyes = c.player(P).getHeadLocation();
    c.note('state', [label, e.isSleeping ?? 'unknown', e.isOnGround, round(e.location.y - c.origin.y), round(Math.hypot(e.location.x - eyes.x, e.location.y - eyes.y, e.location.z - eyes.z))]);
    c.mark(label);
    c.order(P, 'interact-named f1');
  };
  at[clock + 14] = (c) => c.order(P, 'close-inventory');
  clock += wait;
};
click('by day');
at[clock] = (c) => (c.run('gamerule dodaylightcycle true'), c.run('time set 11900'));
clock += 10;
for (let n = 0; n < 24; n++) click(`dusk ${n}`);
// Asleep by now.
const stand = (x, z, y = 0) => ({ before: (c) => c.run(`tp ${P} ${c.text([x, y, z])} facing ${c.text([0.5, 0.6, 0.5])}`), wait: 40 });
for (const n of [0, 1]) {
  click(`asleep, from beside the bed ${n}`, stand(1.5, 1.6));
  click(`asleep, from across the pen ${n}`, stand(3.5, 3.5));
  click(`asleep, from on the bed ${n}`, stand(1.5, 0.5, 0.6));
  // The player is put onto it, and clicks with the next tick.
  click(`asleep, put onto it the tick before ${n}`, { before: (c) => c.run(`tp ${P} @e[type=villager_v2,c=1]`), wait: 40 });
}
at[clock] = (c) => c.run('time set 23900');
clock += 20;
for (let n = 0; n < 8; n++) click(`morning ${n}`);
scenarios.trading = {
  origin: [8, -60, 8],
  ticks: clock + 20,
  at,
  each(c, t) {
    if (t < 10) return;
    const e = one(c);
    if (e) c.change('villager', [e.isSleeping ?? 'unknown', e.isOnGround, ...['x', 'y', 'z'].map((axis) => round(e.location[axis] - c.origin[axis]))]);
  },
};
