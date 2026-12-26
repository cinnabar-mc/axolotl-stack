// A fletcher that restocks (M13). MODE=day: it lives beside its bed and its table; the player sells it 16 times 32 sticks, looks at its screen every
// 300 ticks from morning to evening, and sells it out again whenever the uses are free. MODE=standing: its price before and after the player's blows, and
// after a death in the village.
import { bed } from './village.js';
import { shared } from './shared.js';

const P = 'BDSSweep';
// `days`: the night after the first day is skipped, and the second day is played as well.
const DAYS = shared.mode === 'days', DAY = shared.mode === 'day' || DAYS;
export const options = {
  players: [P], stand: [[8.5, -60, 8.5, -90, 0]], settle: 40, areas: [], time: DAY ? '0' : '3000', rules: [`dodaylightcycle ${DAY}`],
};
const people = (c, box = [[1, 0, -3], [9, 3, 3]]) => c.entities(box).filter((e) => e.typeId === 'minecraft:villager_v2');
const sticks = (c) => {
  for (let i = 9; i < 17; i++) c.run(`replaceitem entity ${P} slot.inventory ${i - 9} stick 64`, false);
};
// One trade a click: BDS refuses two (`Consumedtoomuchfromslot`).
const sell = (c, n) => c.order(P, `request auto offer:0 1 ; consume 32 inventory:${9 + (n >> 1)} ; take 1 created:50@self hotbar:8 ;`);
const look = (c, at, label) => {
  if (at === 0) c.mark(label);
  if (at === 4) c.order(P, 'interact-named f1');
};

const day = {
  ticks: DAYS ? 26000 : 13000,
  build(c) {
    c.fill([1, 0, -2], [6, 3, 2], 'barrier').fill([2, 0, -1], [5, 2, 1], 'air');
    c.set([5, 0, 1], 'fletching_table');
    bed(c, [4, 0, -1]);
    c.run(`gamemode survival ${P}`);
    c.order(P, 'select 4');
    sticks(c);
    c.run(`summon villager ${c.text([2, 0, 0])} 0 0 minecraft:spawn_from_village f1`);
  },
  each(c, t) {
    if (t === 13000) c.run('time set 24000');
    const one = people(c)[0];
    c.change('variant', one?.getComponent('minecraft:variant')?.value ?? 'gone');
    if (one && t % 10 === 0) c.change('fletcher at', [one.location.x, one.location.y, one.location.z].map((v, i) => Math.round((v - [c.origin.x, c.origin.y, c.origin.z][i]) * 10) / 10));
    c.change('emeralds', (c.carried(P)[8] ?? '').toString());
    // It takes its work in the morning; the first screen comes 600 ticks later.
    const at = (t - 900) % 300;
    if (t < 900) return;
    look(c, at, `look ${Math.floor((t - 900) / 300)}`);
    // Sixteen trades: what is sold out is refused, and nothing changes.
    if (at >= 24 && at < 24 + 16 * 6 && (at - 24) % 6 === 0) sell(c, (at - 24) / 6);
    if (at === 140) c.order(P, 'close-inventory');
    if (at === 160) (sticks(c), c.run(`replaceitem entity ${P} slot.hotbar 8 air`, false));
  },
};
const standing = {
  ticks: 2600,
  build(c) {
    c.fill([1, 0, -2], [6, 3, 2], 'barrier').fill([2, 0, -1], [5, 2, 1], 'air');
    c.set([5, 0, 1], 'fletching_table');
    bed(c, [4, 0, -1]);
    // The other one in a pen of its own with its own table: free, it took the first one's.
    c.fill([1, 0, 7], [6, 3, 11], 'barrier').fill([2, 0, 8], [5, 2, 10], 'air');
    c.set([5, 0, 10], 'fletching_table');
    bed(c, [4, 0, 8]);
    c.run(`gamemode survival ${P}`);
    c.order(P, 'select 4');
    c.run(`summon villager ${c.text([2, 0, 0])} 0 0 minecraft:spawn_from_village f1`);
    c.run(`summon villager ${c.text([4, 0, 10])} 0 0 minecraft:spawn_from_village f2`);
  },
  each(c, t) {
    const hit = (e, damage) => e?.applyDamage(damage, { cause: 'entityAttack', damagingEntity: c.player(P) });
    const heal = (e) => e?.getComponent('minecraft:health')?.resetToMaxValue();
    const [first] = people(c);
    c.change('variant', first?.getComponent('minecraft:variant')?.value ?? 'gone');
    const looks = [[800, 'before'], [1000, 'after 1 blow'], [1300, 'after 10 blows'], [1600, 'after 20 blows'], [1900, 'after a death'], [2300, 'later']];
    for (const [from, label] of looks) {
      if (t >= from && t < from + 10) look(c, t - from, label);
      if (t === from + 40) c.order(P, 'close-inventory');
    }
    if (t === 900) (hit(first, 1), heal(first));
    if (t > 1060 && t <= 1060 + 9 * 15 && (t - 1060) % 15 === 0) (hit(first, 1), heal(first));
    if (t > 1360 && t <= 1360 + 10 * 15 && (t - 1360) % 15 === 0) (hit(first, 1), heal(first));
    if (t === 1800) c.note('killed', people(c, [[-8, 0, 5], [16, 4, 16]]).slice(0, 1).map((e) => hit(e, 1000)));
  },
};
export const scenarios = { trading: { origin: [8, -60, 8], ...(DAY ? day : standing) } };
