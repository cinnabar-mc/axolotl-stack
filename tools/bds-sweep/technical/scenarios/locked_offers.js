// Villagers: whether BDS sells the offers of a tier a fresh fletcher has not reached (the client's screen shows them
// locked): each of its ten offers asked for once, the price paid in full.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5, -90, 0]], settle: 40, first: [8, 8] };
const PAID = [['stick', 32], ['emerald', 64], ['flint', 26], ['emerald', 64], ['string', 14], ['emerald', 64], ['feather', 24], ['emerald', 64], ['tripwire_hook', 8], ['emerald', 64]];
const COST = [32, 1, 26, 2, 14, 3, 24, 0, 8, 0];
export const scenarios = {
  trading: {
    ticks: 60 + 25 * PAID.length + 40,
    build(c) {
      c.fill([1, 0, -1], [3, 2, 1], 'barrier');
      c.fill([2, 0, 0], [2, 1, 0], 'air');
      c.run(`gamemode survival ${P}`);
      c.order(P, 'select 4');
      PAID.forEach(([item, count], i) => c.run(`replaceitem entity ${P} slot.inventory ${i} ${item} ${count}`));
      c.run(`summon villager f1 ${c.text([2, 0, 0])}`);
    },
    at: {
      5: (c) => c.entities([[2, 0, 0], [2, 1, 0]]).forEach((e) => e.triggerEvent('minecraft:become_fletcher')),
      30: (c) => c.mark('fresh'),
      32: (c) => c.order(P, 'interact-named f1'),
      // The enchanted offers have a price of their own, and gravel comes with the second: left out.
      ...Object.fromEntries(PAID.flatMap(([item], i) => (i === 1 || !COST[i] ? [] : [
        [55 + 25 * i, (c) => c.mark(`offer ${i}`)],
        [56 + 25 * i, (c) => c.order(P, `request auto offer:${i} 1 ; consume ${COST[i]} inventory:${9 + i} ; take 1 created:50@self hotbar:${i % 4} ;`)],
      ]))),
      [60 + 25 * PAID.length]: (c) => c.order(P, 'close-inventory'),
      [66 + 25 * PAID.length]: (c) => c.mark('after'),
      [68 + 25 * PAID.length]: (c) => c.order(P, 'interact-named f1'),
    },
    each(c) {
      c.change('carried', c.carried(P));
    },
  },
};
