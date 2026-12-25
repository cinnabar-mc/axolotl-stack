// How many scheduled block events a chunk works off in a tick, and what the rest does (docs/research/block-event-queue.md).
// Living coral out of water dies 45 ticks after it was set, so a field of it set in one tick is due in one tick. No two of
// the field touch: nothing starts a wait anew. `died` says which of the field (numbered in the order they were set) are dead.
//   field      N in one chunk; spread over borders; set in another order; set in two ticks
//   mix        two kinds due in one tick
//   gone       some of the field replaced before their time
//   poke       blocks that are told of a change many times before a field is due
//   kind       one block of a kind beside a field of 1,000 that is being worked off (`jam`) and without it (`alone`)
import { place, range, spot, watch } from './fields.js';
import { shared } from './shared.js';

export const options = { spacing: 32, columns: 8, first: [0, 0], settle: 30, rules: shared.speed ? ['dofiretick true', `randomtickspeed ${shared.speed}`] : [] };
export const scenarios = {};
const add = (name, scenario) => {
  if (!shared.only || shared.only.some((part) => name.startsWith(part))) scenarios[name] = scenario;
};
const CORAL = 'tube_coral_block';
// Dead coral waits 45 ticks once more, for nothing.
const field = (spots, more = {}) => ({
  ticks: 80,
  ...more,
  at: { 5: (c) => place(c, CORAL, spots), ...more.at },
  each(c, t) {
    if (t > 5) watch(c, 'died', CORAL, spots);
    more.also?.(c, t);
  },
});

for (const n of [50, 99, 100, 101, 250, 1000]) add(`field ${n}`, field(range(0, n).map(spot)));
const over = (n, east, south = 0) => range(0, n).map((i) => {
  const [x, y, z] = spot(Math.floor(i / 2));
  return i % 2 ? [x + 16 * east, y, z + 16 * south] : [x, y, z];
});
add('field 200 over a border', field(over(200, 1)));
add('field 500 over a border', field(over(500, 1)));
add('field 500 over a corner', field(over(500, 1, 1)));
add('field 250 backwards', field(range(0, 250).map((i) => spot(249 - i))));
add('field 250 shuffled', field(range(0, 250).map((i) => spot((i * 97) % 250))));
{
  // The later half is set first but for one tick: does the due time or the place decide?
  const spots = range(0, 500).map(spot);
  add('field in two ticks', field(spots, { at: { 5: (c) => place(c, CORAL, spots.slice(250)), 6: (c) => place(c, CORAL, spots.slice(0, 250)) },
    }));
}
{
  // The first due while the field of 1,000 is worked off, set in the ticks after it.
  const spots = range(0, 1000).map(spot);
  const late = range(0, 5).map((i) => [i * 3, 0, 14]);
  add('field 1000 and later ones', field(spots, { also: (c, t) => {
    if (t >= 6 && t <= 10) place(c, CORAL, [late[t - 6]]);
    if (t > 10) watch(c, 'late', CORAL, late);
  } }));
}
// Two kinds of 80 due in one tick: the sand is set 2 ticks before the coral's time. In air it falls then.
const high = (at) => [at[0], at[1] + 12, at[2]];
for (const [name, wait, coral, sand] of [['coral 80 and sand 80', 2, 80, 80], ['coral 250 and sand 80', 2, 250, 80], ['sand 250', 2, 0, 250]]) {
  const corals = range(0, coral).map(spot);
  const sands = range(0, sand).map((i) => high(spot(i)));
  const spread = coral ? sands.map(([x, y, z]) => [x, y + 2, z]) : sands;
  add(`mix ${name}`, field(corals, { also: (c, t) => {
    if (t === 50 - wait) place(c, 'sand', spread);
    if (t > 50 - wait) watch(c, 'fell', 'sand', spread);
  } }));
}
for (const [what, by] of [['air', 'air'], ['stone', 'stone'], ['another coral', 'brain_coral_block']]) {
  const spots = range(0, 300).map(spot);
  add(`gone to ${what}`, field(spots, { at: { 30: (c) => place(c, by, spots.slice(0, 200)) }, also: (c, t) => {
    if (what === 'another coral' && t > 30) watch(c, 'other', by, spots.slice(0, 200));
  } }));
}
{
  // The same block taken away and set again: two waits, or one?
  const spots = range(0, 300).map(spot);
  add('set again', field(spots, { ticks: 110, at: { 30: (c) => { place(c, 'air', spots.slice(0, 200)); place(c, CORAL, spots.slice(0, 200)); } } }));
}
for (const pokes of [0, 1, 3]) {
  // A hundred blocks of sand on the ground, each told `pokes` times in tick 48 that a block beside it changed, and a field of 100 due in tick 50.
  const spots = range(0, 100).map((i) => high(spot(i)));
  const sand = range(0, 80).map((i) => [i % 16, 0, 12 + Math.floor(i / 16) * 0 + (Math.floor(i / 16) % 4)]).filter(([x], i) => i < 64 && x % 2 === 0);
  add(`poke ${pokes}`, field(spots, { at: {
    2: (c) => place(c, 'sand', sand),
    48: (c) => { for (let n = 0; n < pokes; n++) for (const [x, y, z] of sand) c.run(`setblock ${c.text([x, y + 1, z])} ${n % 2 ? 'air' : 'stone'}`); },
  } }));
}
// One of each kind, started in tick 48 (some earlier, by their wait), beside a field of 1,000 whose time comes in tick 50.
const Z = 13;
// A liquid set by a command lies still until a block beside it changes.
const trough = (liquid, woken) => ({
  build: (c) => { c.fill([0, 0, 12], [3, 1, 14], 'glass'); c.set([2, 0, Z], 'air').set([1, 0, Z], liquid); },
  at: { [woken]: (c) => c.set([1, 1, Z], 'stone') }, blocks: { cell: [2, 0, Z] },
});
const arrow = (c, at) => c.run(`summon arrow ${c.at(at).x + 0.5} ${c.at(at).y} ${c.at(at).z + 0.5}`);
const clear = (c) => { for (const e of c.entities([[0, 0, 12], [15, 6, 15]])) e.remove(); };
const stands = (name, height, ground, states = {}) => ({
  build: (c) => { c.set([1, 0, Z], ground); for (let y = 1; y <= height; y++) c.set([1, y, Z], name, states); },
  at: { 48: (c) => c.set([1, 0, Z], 'air') }, blocks: Object.fromEntries(range(1, height + 1).map((y) => [`y${y}`, [1, y, Z]])),
});
const falls = (name, states = {}) => ({ at: { 48: (c) => c.set([1, 3, Z], name, states) }, blocks: { here: [1, 3, Z] } });
const wired = (part, states, t = 48) => ({
  build: (c) => { c.set([2, 0, Z], part, states).set([1, 0, Z], 'redstone_lamp'); }, at: { [t]: (c) => c.set([3, 0, Z], 'redstone_block') },
  blocks: { part: [2, 0, Z], lamp: [1, 0, Z] },
});
const kinds = {
  sand: falls('sand'), anvil: falls('anvil'), egg: falls('dragon_egg'), powder: falls('white_concrete_powder'),
  water: trough('water', 47), lava: trough('lava', 22),
  'coral fan': { build: (c) => c.set([1, 0, Z], 'stone'), at: { 7: (c) => c.set([1, 1, Z], 'tube_coral_fan') }, blocks: { here: [1, 1, Z] } },
  // An arrow holds it; it looks again whether one does.
  'wooden button': { build: (c) => c.set([1, 0, Z], 'stone').set([1, 1, Z], 'wooden_button', { facing_direction: 1 }), at: { 20: (c) => arrow(c, [1, 2, Z]), 46: clear }, blocks: { here: [1, 1, Z] } },
  plate: { build: (c) => c.set([1, 0, Z], 'wooden_pressure_plate'), at: { 32: (c) => c.drop([1, 0, Z], 'stick'), 46: clear }, blocks: { here: [1, 0, Z] } },
  tripwire: { build: (c) => c.set([1, 0, Z], 'trip_wire'), at: { 44: (c) => c.drop([1, 0, Z], 'stick'), 50: clear }, blocks: { here: [1, 0, Z] } },
  target: { build: (c) => c.set([1, 0, Z], 'target').set([2, 0, Z], 'redstone_lamp'), at: { 26: (c) => arrow(c, [1, 2, Z]) }, blocks: { lamp: [2, 0, Z] }, power: { target: [1, 0, Z] } },
  path: { build: (c) => c.set([1, 0, Z], 'grass_path'), at: { 48: (c) => c.set([1, 1, Z], 'stone') }, blocks: { here: [1, 0, Z] } },
  repeater: wired('unpowered_repeater', { 'minecraft:cardinal_direction': 'east', repeater_delay: 3 }),
  comparator: wired('unpowered_comparator', { 'minecraft:cardinal_direction': 'east' }),
  'lamp off': { build: (c) => c.set([1, 0, Z], 'redstone_lamp').set([2, 0, Z], 'redstone_block'), at: { 48: (c) => c.set([2, 0, Z], 'air') }, blocks: { lamp: [1, 0, Z] } },
  observer: { build: (c) => c.set([2, 0, Z], 'observer', { 'minecraft:facing_direction': 'east' }).set([1, 0, Z], 'redstone_lamp'), at: { 48: (c) => c.set([3, 0, Z], 'stone') }, blocks: { part: [2, 0, Z], lamp: [1, 0, Z] } },
  torch: { build: (c) => c.set([1, 0, Z], 'stone').set([1, 1, Z], 'redstone_torch', { torch_facing_direction: 'top' }).set([2, 0, Z], 'unpowered_repeater', { 'minecraft:cardinal_direction': 'east' }), at: { 48: (c) => c.set([3, 0, Z], 'redstone_block') }, blocks: { here: [1, 1, Z] } },
  piston: { build: (c) => c.set([2, 0, Z], 'piston', { facing_direction: 5 }).set([1, 0, Z], 'glass'), at: { 48: (c) => c.set([2, 1, Z], 'redstone_block') }, blocks: { part: [2, 0, Z], pushed: [1, 0, Z] } },
  dropper: { build: (c) => { c.set([1, 1, Z], 'dropper', { facing_direction: 5 }); c.put([1, 1, Z], 0, 'stick', 1); }, at: { 48: (c) => c.set([1, 2, Z], 'redstone_block') }, containers: { dropper: [1, 1, Z] } },
  crafter: { build: (c) => { c.set([1, 1, Z], 'crafter', { orientation: 'east_up' }); c.run(`replaceitem block ${c.text([1, 1, Z])} slot.container 0 oak_log 1`); }, at: { 48: (c) => c.set([1, 2, Z], 'redstone_block') }, blocks: { here: [1, 1, Z] } },
  scaffolding: { build: (c) => { c.set([1, 0, Z], 'stone'); c.set([1, 1, Z], 'scaffolding').set([1, 2, Z], 'scaffolding').set([1, 3, Z], 'scaffolding'); }, at: { 48: (c) => c.set([1, 0, Z], 'air') }, blocks: { y1: [1, 1, Z], y2: [1, 2, Z], y3: [1, 3, Z] } },
  'sugar cane': { ...stands('reeds', 3, 'grass_block'), build: (c) => { c.set([1, 0, Z], 'grass_block').set([2, 0, Z], 'glass').set([0, 0, Z], 'glass'); c.set([1, 0, 12], 'glass').set([1, 0, 14], 'glass'); c.set([1, -1, Z], 'stone'); c.set([2, 0, Z], 'water'); c.set([3, 0, Z], 'glass').set([2, 0, 12], 'glass').set([2, 0, 14], 'glass'); for (let y = 1; y <= 3; y++) c.set([1, y, Z], 'reeds'); } },
  cactus: stands('cactus', 3, 'sand'), bamboo: stands('bamboo', 3, 'dirt'), chorus: stands('chorus_plant', 3, 'end_stone'),
  'twisting vines': stands('twisting_vines', 3, 'netherrack'),
  dripstone: { build: (c) => c.set([1, 5, Z], 'stone').set([1, 4, Z], 'pointed_dripstone', { hanging: true, dripstone_thickness: 'tip' }), at: { 48: (c) => c.set([1, 5, Z], 'air') }, blocks: { here: [1, 4, Z] } },
  'soul sand': { build: (c) => { c.fill([0, 0, 12], [2, 3, 14], 'glass'); c.fill([1, 1, Z], [1, 2, Z], 'water'); }, at: { 48: (c) => c.set([1, 0, Z], 'soul_sand') }, blocks: { y1: [1, 1, Z], y2: [1, 2, Z] } },
  magma: { build: (c) => { c.fill([0, 0, 12], [2, 3, 14], 'glass'); c.fill([1, 1, Z], [1, 2, Z], 'water'); }, at: { 48: (c) => c.set([1, 0, Z], 'magma') }, blocks: { y1: [1, 1, Z], y2: [1, 2, Z] } },
  composter: { at: { 34: (c) => c.set([1, 0, Z], 'composter', { composter_fill_level: 7 }) }, blocks: { here: [1, 0, Z] } },
  dripleaf: { build: (c) => c.set([1, 0, Z], 'clay').set([1, 1, Z], 'big_dripleaf', { big_dripleaf_head: true }), at: { 42: (c) => c.summon('cow', [1, 2, Z]) }, blocks: { here: [1, 1, Z] } },
  detector: { build: (c) => c.set([1, 0, Z], 'daylight_detector'), at: { 48: (c) => c.set([1, 1, Z], 'stone') }, blocks: { here: [1, 0, Z] } },
  bulb: { build: (c) => c.set([1, 0, Z], 'copper_bulb'), at: { 48: (c) => c.set([2, 0, Z], 'redstone_block') }, blocks: { here: [1, 0, Z] } },
  // Needs `EVENTS_SPEED`: 64 dry farmlands in the free rows turn to dirt by random ticks.
  random: { at: { 48: (c) => c.fill([0, 0, 12], [15, 0, 15], 'farmland') }, each: (c, t) => {
    if (t < 48) return;
    let left = 0;
    for (let x = 0; x < 16; x++) for (let z = 12; z < 16; z++) left += c.block([x, 0, z])?.typeId === 'minecraft:farmland';
    c.change('farmland', left);
  } },
  fire: { build: (c) => c.fill([0, 0, 12], [15, 0, 15], 'netherrack'), at: { 48: (c) => c.fill([0, 1, 12], [15, 1, 15], 'fire') }, each: (c, t) => {
    if (t < 48) return;
    let sum = 0;
    for (let x = 0; x < 16; x++) for (let z = 12; z < 16; z++) sum += c.block([x, 1, z])?.permutation.getState('age') ?? 0;
    c.change('ages', sum);
  } },
};
{
  const spots = range(0, 1000).map((i) => { const [x, y, z] = spot(i); return [x, y, z]; });
  Object.entries(kinds).forEach(([name, kind], n) => {
    for (const jam of [true, false])
      add(`kind ${name}, ${jam ? 'jam' : 'alone'}`, {
        shift: (n % 6) * 2,
        ticks: 100,
        ...kind,
        at: { ...kind.at, 5: (c) => { if (jam) place(c, CORAL, spots); } },
        each(c, t) {
          kind.each?.(c, t);
          if (jam && t > 5) watch(c, 'died', CORAL, spots, false);
        },
      });
  });
}
// On netherrack fire never ages (`fire_ages_3.json`), so it burns on grass here. A thousand fires lit in one tick, and beside a field of coral that is being worked off: a list of its own, with a bound of its own?
{
  const spots = range(0, 1000).map(spot);
  const over = ([x, y, z]) => [x + 1, y, z];
  for (const jam of [true, false])
    add(`fires 1000, ${jam ? 'jam' : 'alone'}`, {
      ticks: 200,
      build: (c) => place(c, 'grass_block', spots.map(over)),
      at: { 5: (c) => jam && place(c, CORAL, spots), 48: (c) => place(c, 'fire', spots.map(([x, y, z]) => [x + 1, y + 1, z])) },
      each(c, t) {
        if (jam && t > 5) watch(c, 'died', CORAL, spots, false);
        if (t < 48) return;
        let grown = 0;
        c.ages ??= new Map();
        spots.forEach(([x, y, z], i) => {
          const age = c.block([x + 1, y + 1, z])?.permutation.getState('age') ?? -1;
          if ((c.ages.get(i) ?? 0) !== age) grown++;
          c.ages.set(i, age);
        });
        if (grown) c.note('aged', grown);
      },
    });
}
// Lava with a way to the east, told of a change every tick from tick 5 on (`every`), or once: when does it act? The block in its way is taken again and again.
for (const every of [true, false])
  add(`lava told ${every ? 'every tick' : 'once'}`, {
    ticks: 140,
    build: (c) => { c.fill([0, 0, 0], [3, 1, 2], 'glass'); c.set([2, 0, 1], 'air').set([1, 0, 1], 'lava'); },
    each: (c, t) => {
      if (t === 5 || (every && t > 5)) c.set([1, 1, 1], t % 2 ? 'stone' : 'glass');
      const there = c.block([2, 0, 1]).typeId !== 'minecraft:air';
      if (there) { c.note('flowed', 1); c.set([2, 0, 1], 'air'); }
    },
  });
