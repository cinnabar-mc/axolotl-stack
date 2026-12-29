// Do bundles double what is in them, or themselves, with droppers and dispensers? Everything in the cell is counted each
// tick, also inside of bundles in bundles: `sum` must stay. Reading a bundle out of a container needs the stack held in a
// variable: `getItem(0).getComponent('minecraft:inventory').container` in one go stops BDS 1.26.51.
// `BUNDLES_ONLY="target,event"` plays the scenes whose names begin so.
import { shared } from './shared.js';

export const options = { spacing: 11, columns: 18, settle: 30, first: [8, 8] };
export const scenarios = {};
const LOW = [-3, 0, -3];
const HIGH = [4, 4, 3];
// Nothing leaves a cell: it stands in barriers, which no explosion breaks.
const add = (name, scenario) => {
  if (shared.only && !shared.only.some((part) => name.startsWith(part))) return;
  scenarios[name] = {
    ...scenario,
    build(c) {
      c.fill([-4, -1, -4], [5, 5, 4], 'barrier');
      c.fill([-3, 0, -3], [4, 4, 3], 'air');
      scenario.build(c);
    },
  };
};
// Only these count: nothing else in a cell gives them.
const COUNTED = /bundle|diamond|emerald|egg|apple|feather/;
const inside = (stack) => {
  if (!stack?.typeId.includes('bundle')) return undefined;
  const component = stack.getComponent('minecraft:inventory');
  return component?.container;
};
const tally = (box, all) => {
  for (let i = 0; box && i < box.size; i++) {
    const stack = box.getItem(i);
    if (!stack) continue;
    const name = stack.typeId.slice(10);
    if (COUNTED.test(name)) all[name] = (all[name] ?? 0) + stack.amount;
    tally(inside(stack), all);
  }
};
const sum = (c) => {
  const all = {};
  for (let x = LOW[0]; x <= HIGH[0]; x++) for (let y = LOW[1]; y <= HIGH[1]; y++) for (let z = LOW[2]; z <= HIGH[2]; z++) {
    const block = c.block([x, y, z]);
    if (block && !block.isAir) tally(block.getComponent('minecraft:inventory')?.container, all);
  }
  for (const e of c.entities([LOW, HIGH])) {
    const stack = e.getComponent('minecraft:item')?.itemStack;
    if (stack) {
      const name = stack.typeId.slice(10);
      if (COUNTED.test(name)) all[name] = (all[name] ?? 0) + stack.amount;
      tally(inside(stack), all);
    } else tally(e.getComponent('minecraft:inventory')?.container, all);
  }
  return Object.entries(all).sort().map(([k, v]) => `${k}*${v}`).join(' ');
};
const bundle = (c, what, name = 'bundle') => {
  const stack = c.item(name);
  const box = stack.getComponent('minecraft:inventory').container;
  if (what === 'half') box.addItem(c.item('diamond', 32));
  if (what === 'full') box.addItem(c.item('diamond', 64));
  if (what === 'mixed') ['diamond', 'emerald', 'apple', 'egg', 'feather'].forEach((item) => box.addItem(c.item(item, 5)));
  if (what === 'nested') box.addItem(bundle(c, 'half', 'red_bundle'));
  return stack;
};
const put = (c, at, slot, stack) => c.container(at).setItem(slot, stack);
const fire = (c) => c.set([0, 1, 0], 'redstone_block');
const calm = (c) => c.set([0, 1, 0], 'glass');
const cart = (c, kind) => (c.set([1, 0, 0], 'rail'), c.dimension.spawnEntity(`minecraft:${kind}`, c.at([1.5, 0, 0.5])));
const fill = (c, at, but = 0) => {
  const box = c.container(at);
  for (let i = 0; i < box.size - but; i++) box.setItem(i, c.item('cobblestone', 64));
};
const TARGETS = {
  air: () => {},
  chest: (c) => c.set([1, 0, 0], 'chest'),
  'full chest': (c) => (c.set([1, 0, 0], 'chest'), fill(c, [1, 0, 0])),
  'one slot': (c) => (c.set([1, 0, 0], 'chest'), fill(c, [1, 0, 0], 1)),
  'chest with a bundle': (c) => (c.set([1, 0, 0], 'chest'), fill(c, [1, 0, 0], 1), put(c, [1, 0, 0], 26, bundle(c, 'half', 'blue_bundle'))),
  hopper: (c) => c.set([1, 0, 0], 'hopper', { facing_direction: 0 }),
  dropper: (c) => c.set([1, 0, 0], 'dropper', { facing_direction: 5 }),
  'dropper back': (c) => c.set([1, 0, 0], 'dropper', { facing_direction: 4 }),
  crafter: (c) => c.set([1, 0, 0], 'crafter', { orientation: 'up_east' }),
  'shulker box': (c) => c.set([1, 0, 0], 'undyed_shulker_box'),
  'decorated pot': (c) => c.set([1, 0, 0], 'decorated_pot'),
  furnace: (c) => c.set([1, 0, 0], 'furnace'),
  'chest cart': (c) => cart(c, 'chest_minecart'),
  'hopper cart': (c) => cart(c, 'hopper_minecart'),
};
const watch = (c, t) => t >= 5 && c.change('sum', sum(c));
const clean = (c) => c.entities([LOW, HIGH]).forEach((e) => e.remove());
const pulses = (first, n, every = 8) => Object.fromEntries(Array.from({ length: n }, (_, i) => [[first + every * i, fire], [first + 4 + every * i, calm]]).flat());
for (const machine of ['dropper', 'dispenser'])
  for (const what of ['empty', 'half', 'full', 'mixed', 'nested'])
    for (const [target, build] of Object.entries(TARGETS))
      add(`target ${machine}, ${what}, ${target}`, {
        ticks: 60,
        build(c) { c.set([0, 0, 0], machine, { facing_direction: 5 }); build(c); },
        at: { 5: (c) => { put(c, [0, 0, 0], 0, bundle(c, what)); put(c, [0, 0, 0], 4, bundle(c, what, 'green_bundle')); }, ...pulses(10, 4),
          // What a script cannot look into is opened.
          48: (c) => { if (['crafter', 'decorated pot'].includes(target)) c.run(`setblock ${c.text([1, 0, 0])} air destroy`); }, 59: clean },
        each: watch,
      });
// Something happens to the dropper or its bundle in a tick about the one it fires in (4 ticks after the pulse in tick 10).
const EVENTS = {
  broken: (c) => c.run(`setblock ${c.text([0, 0, 0])} air destroy`),
  replaced: (c) => c.run(`setblock ${c.text([0, 0, 0])} dropper ["facing_direction"=5] replace`, false),
  pushed: (c) => c.set([0, 0, 2], 'redstone_block'),
  exploded: (c) => c.dimension.createExplosion(c.at([0.5, 0.5, 1.5]), 3, { breaksBlocks: true }),
  'moved by a script': (c) => { const box = c.container([0, 0, 0]); const stack = box?.getItem(0); if (stack) box.setItem(1, stack), box.setItem(0, undefined); },
  'target broken': (c) => c.run(`setblock ${c.text([1, 0, 0])} air destroy`),
};
for (const target of ['air', 'chest', 'hopper'])
  for (const [event, act] of Object.entries(EVENTS))
    for (let shift = 1; shift <= 7; shift++)
      add(`event ${event}, ${target}, ${shift}`, {
        ticks: 50,
        build(c) {
          c.set([0, 0, 0], 'dropper', { facing_direction: 5 });
          TARGETS[target](c);
          if (event === 'pushed') c.set([0, 0, 1], 'piston', { facing_direction: 3 });
        },
        at: { 5: (c) => put(c, [0, 0, 0], 0, bundle(c, 'mixed')), 10: fire, [10 + shift]: act, 49: clean },
        each: watch,
        blocks: { dropper: [0, 0, 0], beside: [0, 0, -1] },
        states: [],
      });
// Hoppers take from the dropper and from its target while both fire; two droppers into one; loops with a clock.
for (let shift = 0; shift < 8; shift++) {
  add(`hopper under a dropper, ${shift}`, {
    ticks: 50,
    build: (c) => c.set([0, 0, 0], 'hopper', { facing_direction: 0 }).set([0, 1, 0], 'dropper', { facing_direction: 5 }).set([1, 1, 0], 'chest'),
    at: { [5 + shift]: (c) => put(c, [0, 1, 0], 0, bundle(c, 'mixed')), 10: (c) => c.set([0, 2, 0], 'redstone_block'), 49: clean }, each: watch,
  });
  add(`two droppers into one slot, ${shift}`, {
    ticks: 50,
    build(c) { c.set([0, 0, 0], 'dropper', { facing_direction: 5 }).set([2, 0, 0], 'dropper', { facing_direction: 4 }).set([1, 0, 0], 'chest'); fill(c, [1, 0, 0], 1); },
    at: { 5: (c) => { put(c, [0, 0, 0], 0, bundle(c, 'mixed')); put(c, [2, 0, 0], 0, bundle(c, 'half', 'red_bundle')); }, 10: (c) => (fire(c), c.set([2, 1, 0], 'redstone_block')), 49: clean }, each: watch,
  });
  add(`loop of a dropper and a hopper, ${shift}`, {
    ticks: 160,
    build: (c) => c.set([0, 0, 0], 'dropper', { facing_direction: 5 }).set([1, 0, 0], 'hopper', { facing_direction: 4 }),
    at: { 5: (c) => put(c, [0, 0, 0], 0, bundle(c, 'mixed')), ...Object.fromEntries(Array.from({ length: 24 }, (_, i) => [[10 + shift + 6 * i, fire], [13 + shift + 6 * i, calm]]).flat()), 159: clean }, each: watch,
  });
  add(`a comparator that fires its dropper, ${shift}`, {
    ticks: 160,
    build(c) {
      c.fill([-1, 0, -1], [3, 0, 2], 'stone');
      c.set([0, 1, 0], 'dropper', { facing_direction: 1 }).set([0, 2, 0], 'hopper', { facing_direction: 0 });
      c.set([1, 1, 0], 'unpowered_comparator', { 'minecraft:cardinal_direction': 'west', output_subtract_bit: false });
      for (const at of [[2, 1, 0], [2, 1, 1], [1, 1, 1], [0, 1, 1]]) c.set(at, 'redstone_wire');
    },
    at: { [5 + shift]: (c) => put(c, [0, 1, 0], 0, bundle(c, 'mixed')), 159: clean }, each: watch,
    containers: { dropper: [0, 1, 0], hopper: [0, 2, 0] },
  });
}
