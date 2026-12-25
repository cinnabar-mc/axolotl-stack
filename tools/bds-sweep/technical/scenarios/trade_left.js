// Villagers, D3: 64 sticks on the trade screen of a client that closes it without taking them back: are they still in
// the slot, and what a distance, the villager's death and the player's own death do to them.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 8.5, -90, 0]], settle: 40, first: [8, 8] };
const steps = [];
let clock = 5;
const later = (wait, act) => {
  steps.push([clock, act]);
  clock += wait;
};
const mark = (label) => later(2, (c) => c.mark(label));
const order = (text, wait = 12) => later(wait, (c) => c.order(P, text));
const open = () => order('interact-named f1', 14);
const place = (label) => (mark(label), order('request place 64 inventory:9 trade1:4 ;'));
const back = () => (mark('taken back'), order('request take 64 trade1:4 inventory:9 ;'));
const fresh = () => later(8, (c) => c.run(`replaceitem entity ${P} slot.inventory 0 stick 64`));

later(20, (c) => {
  c.fill([1, 0, -1], [3, 2, 1], 'barrier');
  c.fill([2, 0, 0], [2, 1, 0], 'air');
  c.run(`gamemode survival ${P}`);
  c.run('gamerule keepinventory true');
  c.order(P, 'select 4');
  c.run(`summon villager f1 ${c.text([2, 0, 0])}`);
});
later(15, (c) => c.entities([[2, 0, 0], [2, 1, 0]]).forEach((e) => e.triggerEvent('minecraft:become_fletcher')));
fresh();
open();
place('closed with sticks on it');
order('close-inventory');
later(20, () => {});
open();
back();
order('close-inventory');
fresh();
open();
place('44 blocks away, then closed');
later(30, (c) => c.run(`tp ${P} 8.5 -60 52.5`));
order('close-inventory', 20);
later(20, (c) => c.run(`tp ${P} 8.5 -60 8.5 -90 0`));
open();
back();
order('close-inventory');
fresh();
open();
place('the villager dies');
later(40, (c) => c.run('kill @e[name=f1]'));
order('close-inventory', 20);
later(20, (c) => (c.mark('another villager'), c.run(`summon villager f1 ${c.text([2, 0, 0])}`)));
later(15, (c) => c.entities([[2, 0, 0], [2, 1, 0]]).forEach((e) => e.triggerEvent('minecraft:become_fletcher')));
open();
back();
order('close-inventory');
fresh();
open();
place('the player dies');
later(80, (c) => c.run(`kill ${P}`));
later(20, (c) => c.run(`tp ${P} 8.5 -60 8.5 -90 0`));
open();
back();
order('close-inventory', 20);

const at = Object.fromEntries(steps);
export const scenarios = {
  trading: {
    ticks: clock + 5,
    at,
    each(c) {
      c.change('carried', c.carried(P));
      c.change('items', c.dimension.getEntities({ type: 'minecraft:item' }).map((e) => c.stackOf(e)).sort());
    },
  },
};
