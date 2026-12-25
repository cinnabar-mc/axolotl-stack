// Villagers: what a fletcher's trade screen says as it is used, sold out, restocked and visited by a hero, and
// how a trade goes: from the screen's slots, by clicking the offer, past the last use, walking away.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5, -90, 0]], settle: 40 };

const steps = [];
let clock = 10;
const later = (wait, act) => {
  steps.push([clock, act]);
  clock += wait;
};
const open = (label) => {
  later(4, (c) => c.mark(label));
  later(16, (c) => c.order(P, 'interact-named f1'));
};
const close = () => later(10, (c) => c.order(P, 'close-inventory'));
const ask = (label, text, wait = 12) => {
  later(1, (c) => c.mark(label));
  later(wait, (c) => c.order(P, `request ${text}`));
};
// Sticks from the hotbar into the first trade slot, then the trade out of it.
const bySlots = (label, from, to) =>
  ask(label, `place 32 ${from} trade1:4 ; | craft offer:0 1 ; consume 32 trade1:4@prev ; take 1 created:50@self ${to} ;`);
// A click on the offer: paid straight from the inventory.
const byClick = (label, from, to, times = 1) =>
  ask(label, `auto offer:0 ${times} ; consume ${32 * times} ${from} ; take ${times} created:50@self ${to} ;`);
// The price is paid and nobody takes what it bought.
const nothingTaken = (label, from) => ask(label, `auto offer:0 1 ; consume 32 ${from} ;`);

later(30, (c) => {
  c.fill([1, 0, -1], [3, 2, 1], 'barrier');
  c.fill([2, 0, 0], [2, 1, 0], 'air');
  c.run(`gamemode survival ${P}`);
  for (let i = 0; i < 8; i++) c.run(`replaceitem entity ${P} slot.inventory ${i} stick 64`);
  c.run(`replaceitem entity ${P} slot.inventory 8 flint 64`);
  c.run(`replaceitem entity ${P} slot.hotbar 6 string 64`);
  // With an empty hand: a click with a stack that a trade changed is refused once.
  c.order(P, 'select 4');
  c.run(`replaceitem entity ${P} slot.hotbar 0 stick 64`);
  c.run(`replaceitem entity ${P} slot.hotbar 1 stick 64`);
  c.run(`summon villager f1 ${c.text([2, 0, 0])}`);
});
later(20, (c) => c.entities([[2, 0, 0], [2, 1, 0]]).filter((e) => e.typeId.includes('villager')).forEach((e) => e.triggerEvent('minecraft:become_fletcher')));
open('fresh');
bySlots('sell from the slots', 'hotbar:0', 'hotbar:8');
close();
open('after 1');
byClick('click 2', 'hotbar:0', 'hotbar:8');
byClick('click 3, two trades', 'hotbar:1', 'hotbar:8', 2);
byClick('click 5', 'inventory:9', 'hotbar:8');
byClick('click 6', 'inventory:9', 'hotbar:8');
byClick('click 7, two trades', 'inventory:10', 'hotbar:8', 2);
ask('from the slots, two trades', 'place 64 inventory:10 trade1:4 ; | craft offer:0 2 ; consume 64 trade1:4@prev ; take 2 created:50@self hotbar:8 ;');
close();
open('after 8');
for (let n = 0; n < 12; n++) byClick(`more ${n}`, n < 10 ? `inventory:${11 + (n >> 1)}` : 'hotbar:1', 'hotbar:8');
byClick('sold out', 'inventory:16', 'hotbar:8');
// Tier two is reached (16 trades of 2, it needs 10): its first offer is flint for an emerald.
ask('an offer of the next tier, same screen', 'auto offer:2 1 ; consume 26 inventory:17 ; take 1 created:50@self hotbar:7 ;');
close();
later(60, (c) => c.mark('closed after 16'));
open('after 16');
ask('an offer of tier two', 'auto offer:2 1 ; consume 26 inventory:17 ; take 1 created:50@self hotbar:7 ;');
ask('an offer of tier three', 'auto offer:4 1 ; consume 14 hotbar:6 ; take 1 created:50@self hotbar:5 ;');
close();
later(20, (c) => c.keepOne((e) => e.triggerEvent('minecraft:resupply_trades')));
open('restocked');
nothingTaken('after the restock, nothing taken', 'inventory:16');
close();
for (const [name, level] of [['I', 0], ['II', 1], ['III', 2], ['IV', 3], ['V', 4]]) {
  later(5, (c) => c.run(`effect ${P} village_hero 60 ${level} true`));
  open(`hero ${name}`);
  close();
  later(5, (c) => c.run(`effect ${P} clear`));
}
open('before walking away');
ask('sticks on the screen', 'place 32 inventory:16 trade1:4 ;');
later(40, (c) => (c.mark('away'), c.run(`tp ${P} 8.5 -60 30.5`)));
later(20, (c) => c.run(`tp ${P} 8.5 -60 8.5 -90 0`));
open('back');
ask('sticks on the screen again', 'place 32 inventory:16 trade1:4 ;');
close();
later(20, (c) => c.mark('end'));
open('last');
byClick('an amount of 96', 'hotbar:0', 'hotbar:8', 3);
later(20, () => {});

const at = {};
for (const [t, act] of steps) {
  const before = at[t];
  at[t] = before ? (c) => (before(c), act(c)) : act;
}
export const scenarios = {
  trading: {
    origin: [8, -60, 8],
    ticks: clock + 5,
    build(c) {
      c.keepOne = (act) => c.entities([[2, 0, 0], [2, 1, 0]]).filter((e) => e.typeId.includes('villager')).forEach(act);
    },
    at,
    each(c) {
      c.change('carried', c.carried(P));
      c.change('experience', c.player(P)?.getTotalXp());
      c.keepOne((e) => c.change('villager', [e.typeId.slice(10), e.getComponent('minecraft:variant')?.value, e.getComponent('minecraft:mark_variant')?.value]));
      const orbs = c.dimension.getEntities({ type: 'minecraft:xp_orb' }).length;
      c.change('orbs', orbs);
      c.change('items', c.dimension.getEntities({ type: 'minecraft:item' }).map((e) => c.stackOf(e)));
    },
  },
};
