// A player works in a bundle in a dropper's window in the ticks about the one the dropper fires it in (tick 26 or 27):
// takes from it, adds to it, takes the bundle, or puts the last stack back into it. All that is there is counted, `sum`.
// BDS names a bundle's container by a count of those it showed; nobody tells a script which, so an order goes to all of them
// and BDS refuses the wrong ones. `BUNDLES_ONLY="take from it, chest"` plays the scenes whose names begin so.
import { shared } from './shared.js';

const P = 'BDSSweep';
const LENGTH = 46;
// How long the window stays open where nothing races: `late`.
const LATE = 160;
export const options = { players: [P], stand: [[8.5, -60, 8.5, 0, 0]], settle: 40, first: [8, 8] };
export const scenarios = {};
// A bundle left behind in one scene can still be taken from in the next, so each scene has two items of its own, and only
// those count.
const ITEMS = ['diamond', 'emerald', 'gold_ingot', 'iron_ingot', 'coal', 'stick', 'feather', 'bone', 'string', 'leather', 'flint', 'brick'];
const pair = (c) => [ITEMS[c.scenario.n % 12], ITEMS[(c.scenario.n + 1 + Math.floor(c.scenario.n / 12) % 11) % 12]];
const tally = (box, all, c) => {
  for (let i = 0; box && i < box.size; i++) {
    const stack = box.getItem(i);
    if (stack) count(stack, all, c);
  }
};
const count = (stack, all, c) => {
  const name = stack.typeId.slice(10);
  if (name === 'apple' || name.includes('bundle') || pair(c).includes(name)) all[name] = (all[name] ?? 0) + stack.amount;
  const component = name.includes('bundle') ? stack.getComponent('minecraft:inventory') : undefined;
  tally(component?.container, all, c);
};
const sum = (c) => {
  const all = {};
  for (const at of [[0, 0, 2], [0, 1, 2], [1, 0, 2]]) tally(c.block(at)?.getComponent('minecraft:inventory')?.container, all, c);
  for (const e of c.dimension.getEntities({ location: c.at([0, 0, 2]), maxDistance: 40 })) {
    const item = e.getComponent('minecraft:item')?.itemStack;
    if (item) count(item, all, c);
    else tally(e.getComponent('minecraft:inventory')?.container, all, c);
    const held = e.getComponent('minecraft:cursor_inventory')?.item;
    if (held) count(held, all, c);
  }
  return Object.entries(all).sort().map(([k, v]) => `${k}*${v}`).join(' ');
};
const bundle = (c, name, items) => {
  const stack = c.item(name);
  const component = stack.getComponent('minecraft:inventory');
  items.forEach(([item, n]) => component.container.addItem(c.item(item, n)));
  return stack;
};
const all = (c, make) => {
  for (let from = 179; from > 0; from -= 60)
    c.order(P, `request ${Array.from({ length: 60 }, (_, i) => `${make(from - i)} ;`).join(' | ')}`);
};
const ACTS = {
  'take from it': (c) => all(c, (id) => `take 7 dynamic#${id}:0 hotbar:3`),
  'add to it': (c) => all(c, (id) => `place 5 hotbar:0 dynamic#${id}:1`),
  'take it': (c) => c.order(P, 'request take 1 level:0 hotbar:4 ;'),
  'swap in it': (c) => all(c, (id) => `swap hotbar:0 dynamic#${id}:0`),
  'drop from it': (c) => all(c, (id) => `drop 7 dynamic#${id}:0`),
};
const TARGETS = { air: () => {}, chest: (c) => c.set([1, 0, 2], 'chest'), hopper: (c) => c.set([1, 0, 2], 'hopper', { facing_direction: 0 }) };
let n = 0;
for (const [act, does] of Object.entries(ACTS))
  for (const [target, build] of Object.entries(TARGETS))
    for (let shift = 0; shift <= 8; shift++) {
      const name = `${act}, ${target}, ${shift}`;
      if (shared.only && !shared.only.some((part) => name.startsWith(part))) continue;
      scenarios[name] = {
        origin: [8, -60, 8],
        n,
        shift: n++ * LENGTH,
        ticks: LENGTH - 1,
        at: {
          0(c) {
            c.run(`gamemode survival ${P}`, false);
            c.run(`clear ${P}`, false);
            c.fill([-1, 0, 2], [2, 1, 3], 'air');
            for (const e of c.dimension.getEntities({ type: 'minecraft:item' })) e.remove();
            c.set([0, 0, 2], 'dropper', { facing_direction: 5 });
            build(c);
            c.container([0, 0, 2]).setItem(0, bundle(c, 'bundle', [[pair(c)[0], 7], [pair(c)[1], 3]]));
            c.player(P).getComponent('minecraft:inventory').container.setItem(0, c.item('apple', 20));
          },
          4: (c) => c.order(P, 'resync'),
          8: (c) => c.order(P, `use-on ${c.text([0, 0, 2])} 1`),
          20: (c) => c.set([0, 1, 2], 'redstone_block'),
          [20 + shift]: (c) => { if (shift === 0) c.set([0, 1, 2], 'redstone_block'); does(c); },
          36: (c) => c.order(P, 'close-inventory'),
        },
        // Each look into a bundle uses up one of BDS's numbers: only before and after.
        each(c, t) {
          if (t === 3) c.first = sum(c);
          if (t === 34 || t === 44) c.note(sum(c) === c.first ? 'same' : 'OTHER', t === 34 ? '' : `${c.first} | ${sum(c)}`);
          if (t >= 3) c.change('carried', c.carried(P));
        },
        containers: { dropper: [0, 0, 2] },
      };
    }
// Long after: the window stays open, the bundle is gone. `twice` takes both stacks, `by a hopper` has a hopper under a chest or
// dropper take the bundle instead of a shot, `reopened` closes the window and opens it again before it takes.
const both = (c) => { all(c, (id) => `take 7 dynamic#${id}:0 hotbar:3`); all(c, (id) => `take 3 dynamic#${id}:1 hotbar:5`); };
const LATER = {
  'late, one stack': [TARGETS.chest, ACTS['take from it']],
  'late, twice': [TARGETS.chest, both],
  'late, added': [TARGETS.chest, ACTS['add to it']],
  'late, swapped': [TARGETS.chest, ACTS['swap in it']],
  'late, dropped': [TARGETS.chest, ACTS['drop from it']],
  'late, the bundle taken': [TARGETS.chest, ACTS['take it']],
  'late, reopened': [TARGETS.chest, ACTS['take from it'], 'reopened'],
  'late, by a hopper': [(c) => c.set([0, 0, 2], 'hopper', { facing_direction: 0 }), ACTS['take from it'], 'hopper dropper'],
  'late, by a hopper from a chest': [(c) => c.set([0, 0, 2], 'hopper', { facing_direction: 0 }), ACTS['take from it'], 'hopper chest'],
};
for (const [name, [build, does, how = '']] of Object.entries(LATER)) {
  if (shared.only && !shared.only.some((part) => name.startsWith(part))) continue;
  const at = how.startsWith('hopper') ? [0, 1, 2] : [0, 0, 2];
  const start = n;
  n += Math.ceil(LATE / LENGTH);
  scenarios[name] = {
    origin: [8, -60, 8],
    n: start,
    shift: start * LENGTH,
    ticks: LATE - 1,
    at: {
      0(c) {
        c.run(`gamemode survival ${P}`, false);
        c.run(`clear ${P}`, false);
        c.fill([-1, 0, 2], [2, 2, 3], 'air');
        for (const e of c.dimension.getEntities({ type: 'minecraft:item' })) e.remove();
        build(c);
        c.set(at, how === 'hopper chest' ? 'chest' : 'dropper', how === 'hopper chest' ? {} : { facing_direction: 5 });
        // A redstone block holds the hopper until the window is open.
        if (how.startsWith('hopper')) c.set([1, 0, 2], 'redstone_block');
        c.player(P).getComponent('minecraft:inventory').container.setItem(0, c.item('apple', 20));
      },
      4(c) { c.container(at).setItem(0, bundle(c, 'bundle', [[pair(c)[0], 7], [pair(c)[1], 3]])); c.order(P, 'resync'); },
      8: (c) => c.order(P, `use-on ${c.text(at)} 1`),
      20: (c) => (how.startsWith('hopper') ? c.set([1, 0, 2], 'air') : c.set([0, 1, 2], 'redstone_block')),
      60: (c) => how === 'reopened' && c.order(P, 'close-inventory'),
      70: (c) => how === 'reopened' && c.order(P, `use-on ${c.text(at)} 1`),
      100: does,
      140: (c) => c.order(P, 'close-inventory'),
    },
    each(c, t) {
      const look = () => {
        const seen = {};
        for (const spot of [[0, 0, 2], [0, 1, 2], [1, 0, 2]]) tally(c.block(spot)?.getComponent('minecraft:inventory')?.container, seen, c);
        return `${sum(c)} / in the boxes: ${JSON.stringify(seen)}`;
      };
      if ([10, 90, 120, 150].includes(t)) c.note('sum', look());
      if (t >= 3) c.change('carried', c.carried(P));
    },
  };
}
