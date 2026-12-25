// Villagers: the trade screen of a fletcher before its death by a zombie and after the player cured it.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5, -90, 0]], settle: 40, first: [8, 8], time: 'midnight' };
const open = (label) => ({ mark: (c) => c.mark(label), click: (c) => c.order(P, 'interact-named f1') });
const before = open('before');
const after = open('cured');
const inCell = (c) => c.entities([[2, 0, 0], [2, 2, 0]]);
export const scenarios = {
  trading: {
    ticks: 7600,
    build(c) {
      c.fill([1, 0, -1], [3, 3, 1], 'barrier');
      c.fill([2, 0, 0], [2, 2, 0], 'air');
      c.run(`gamemode survival ${P}`);
      c.run(`effect ${P} resistance 9999 4 true`);
      c.run(`replaceitem entity ${P} slot.hotbar 0 stick 64`);
      c.run(`replaceitem entity ${P} slot.hotbar 1 golden_apple 4`);
      c.run(`summon villager f1 ${c.text([2, 0, 0])}`);
    },
    at: {
      5: (c) => inCell(c).forEach((e) => e.triggerEvent('minecraft:become_fletcher')),
      20: before.mark, 22: before.click,
      40: (c) => c.order(P, 'request place 32 hotbar:0 trade1:4 ; | craft offer:0 1 ; consume 32 trade1:4@prev ; take 1 created:50@self hotbar:8 ;'),
      60: (c) => c.order(P, 'close-inventory'),
      80: (c) => c.summon('zombie', [2, 0, 0], '0 0 minecraft:as_adult'),
      560: (c) => c.dimension.getEntities({ type: 'minecraft:zombie' }).forEach((e) => e.remove()),
      600: (c) => c.dimension.getEntities({ type: 'minecraft:zombie_villager_v2' }).forEach((e) => ((e.nameTag = 'f1'), e.addEffect('weakness', 2000))),
      620: (c) => c.order(P, 'select 1'),
      640: (c) => (c.mark('apple'), c.order(P, 'interact-named f1')),
      660: (c) => c.order(P, 'select 0'),
    },
    each(c, t) {
      const kinds = inCell(c).map((e) => e.typeId.slice(10)).sort();
      c.change('in the cell', kinds);
      c.change('carried', c.carried(P));
      if (t > 700 && kinds.includes('villager_v2') && !c.curedAt) c.curedAt = t;
      if (c.curedAt && t === c.curedAt + 40) after.mark(c);
      if (c.curedAt && t === c.curedAt + 45) after.click(c);
      if (c.curedAt && t === c.curedAt + 80) c.order(P, 'close-inventory');
    },
  },
};
