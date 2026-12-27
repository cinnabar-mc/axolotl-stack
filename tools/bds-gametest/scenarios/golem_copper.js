// The copper golem: the chests it reaches, looks into and waits at, its rests, doors, flowers, statues and its clock.
import { ItemStack, world } from '@minecraft/server';
import { attempt, short } from '../arena.js';

export const scenarios = {};
const store = (a, at) => attempt(() => a.block(at).getComponent('minecraft:inventory').container);
const content = (box) => {
  const held = {};
  for (let i = 0; i < (box?.size ?? 0); i++) { const s = box.getItem(i); if (s) held[short(s.typeId)] = (held[short(s.typeId)] ?? 0) + s.amount; }
  return held;
};
const put = (a, at, items) => { const box = store(a, at); items.forEach(([slot, name, n]) => box.setItem(slot, new ItemStack(`minecraft:${name}`, n))); };
const chest = (a, at, kind = 'chest', items = []) => { a.set(at, kind); put(a, at, items); };
const pair = (a, [x, y, z], kind = 'chest') => {
  a.run(`setblock ${a.text([x, y, z])} ${kind} ["minecraft:cardinal_direction"="north"]`);
  a.run(`setblock ${a.text([x + 1, y, z])} ${kind} ["minecraft:cardinal_direction"="north"]`);
};
const golem = (a, at, options = {}) => a.spawn('copper_golem', at, { label: 'golem', spawnEvent: 'minecraft:from_player_default', ...options });
// What it shows and what the watched chests hold, each tick.
const watch = (...chests) => (a) => {
  for (const e of a.dimension.getEntities({ type: 'minecraft:copper_golem', location: a.at([-3, -4, -3]), volume: { x: a.size[0] + 5, y: a.size[1] + 10, z: a.size[2] + 5 } }))
    for (const p of ['chest_interaction', 'has_flower', 'oxidation_level']) a.change(a.label(e), p, e.getProperty(`minecraft:${p}`));
  for (const at of chests) { const box = store(a, at); if (box) a.change('chests', at.join(' '), content(box)); }
};
const hand = (a, item, n) => a.run(`replaceitem entity @e[type=copper_golem,x=${a.at([0, 0, 0]).x},y=${a.at([0, 0, 0]).y},z=${a.at([0, 0, 0]).z},dx=${a.size[0]},dy=9,dz=${a.size[2]}] slot.weapon.mainhand 0 ${item} ${n}`);

// From a platform four blocks up: a copper chest `by` blocks over the golem's feet, in the open or in a pit.
for (const by of [-4, -3, -2, -1, 0, 1, 2, 3, 4]) for (const what of ['take', 'put']) scenarios[`${what} at ${by}`] = {
  repeat: 3, ticks: 700, size: [11, 12, 11],
  build: (a) => { a.fill([0, 0, 0], [10, 4, 10], 'stone'); if (by < 0) a.fill([7, 5 + by, 5], [7, 4, 5], 'air'); if (by > 0) a.fill([7, 5, 5], [7, 4 + by, 5], 'stone'); },
  each: (a) => watch([7, 5 + by, 5])(a),
  run: async (a) => {
    chest(a, [7, 5 + by, 5], what === 'take' ? 'copper_chest' : 'chest', what === 'take' ? [[3, 'stone', 20]] : []);
    golem(a, [2, 5, 5]);
    if (what === 'put') { await a.wait(2); hand(a, 'stone', 5); }
  },
};
// The same with the pit as wide as the golem: a chest at the foot of a wall, so it can stand level with it only.
scenarios.carry = {
  repeat: 8, ticks: 900, size: [14, 8, 11], each: watch([2, 0, 5], [11, 0, 5]),
  run: async (a) => { chest(a, [2, 0, 5], 'copper_chest', [[3, 'stone', 40], [9, 'dirt', 3]]); chest(a, [11, 0, 5]); golem(a, [6, 0, 3]); },
};
// Chests of another item: how many it looks into before it rests. Single, and pairs.
const rows = (n, twin) => {
  const at = [];
  for (let i = 0; i < n; i++) at.push(twin ? [(i % 5) * 3, 0, i < 5 ? 1 : 7] : [(i % 7) * 2, 0, i < 7 ? 1 : 7]);
  return at;
};
for (const [name, n, twin] of [['14 single', 14, false], ['10 double', 10, true]]) scenarios[`rest after ${name}`] = {
  repeat: 1, ticks: 1900, size: [15, 8, 9],
  each: watch(),
  run: async (a) => {
    for (const at of rows(n, twin)) { if (twin) pair(a, at); else a.set(at, 'chest'); await a.wait(1); put(a, at, [[0, 'dirt', 1]]); }
    golem(a, [7, 0, 4]); await a.wait(2); hand(a, 'stone', 5);
  },
};
// Nothing to do: one empty copper chest. And none.
scenarios['rest empty'] = { repeat: 4, ticks: 900, size: [9, 8, 9], each: watch([6, 0, 4]), run: async (a) => { chest(a, [6, 0, 4], 'copper_chest'); golem(a, [3, 0, 4]); } };
scenarios['late chest'] = {
  repeat: 6, ticks: 700, size: [9, 8, 9], each: watch([6, 0, 4]),
  run: async (a) => { golem(a, [3, 0, 4]); await a.wait(150 + a.serial % 6 * 20); chest(a, [6, 0, 4], 'copper_chest', [[0, 'stone', 4]]); a.note('chest'); },
};
// Full: 27 stacks of 64 of what it carries, one place for three, and for a pair whose second half has room.
scenarios.full = {
  repeat: 2, ticks: 900, size: [12, 8, 11], each: watch([9, 0, 2], [9, 0, 8]),
  run: async (a) => {
    chest(a, [9, 0, 2], 'chest', Array.from({ length: 27 }, (_, i) => [i, 'stone', 64])); chest(a, [9, 0, 8], 'chest', Array.from({ length: 27 }, (_, i) => [i, 'stone', i === 13 ? 61 : 64]));
    golem(a, [2, 0, 5]); await a.wait(2); hand(a, 'stone', 5);
  },
};
// The chest changes while it looks in: is what a visit comes to settled at its start?
for (const change of ['emptied', 'filled', 'broken']) scenarios[`changed ${change}`] = {
  repeat: 3, ticks: 500, size: [9, 8, 9], each: watch([6, 0, 4]),
  run: async (a) => {
    chest(a, [6, 0, 4], 'copper_chest', change === 'filled' ? [] : [[0, 'stone', 4]]);
    const one = golem(a, [3, 0, 4]);
    await a.until(() => one.getProperty('minecraft:chest_interaction') !== 'none', 300);
    await a.wait(15);
    a.note(change);
    if (change === 'emptied') store(a, [6, 0, 4]).clearAll(); else if (change === 'filled') put(a, [6, 0, 4], [[0, 'stone', 4]]); else a.run(`setblock ${a.text([6, 0, 4])} air`);
  },
};
// A player looks into it, `for` ticks. Then two golems at one chest.
for (const ticks of [100, 400]) scenarios[`player open ${ticks}`] = {
  repeat: 3, ticks: 900, size: [12, 8, 9], each: watch([8, 0, 4]),
  run: async (a) => {
    chest(a, [8, 0, 4], 'copper_chest', [[0, 'stone', 40]]);
    const player = a.player([10, 0, 4]);
    await a.wait(5);
    player.lookAtBlock(a.at([8, 0, 4]));
    await a.wait(5);
    a.note('opens', player.interactWithBlock(a.at([8, 0, 4])));
    golem(a, [3, 0, 4]);
    await a.wait(ticks);
    a.note('leaves'); player.disconnect(); a.players.pop();
  },
};
for (const n of [2, 3]) scenarios[`${n} golems`] = {
  repeat: 4, ticks: 900, size: [12, 8, 9], each: watch([8, 0, 4], [1, 0, 1]),
  run: async (a) => { chest(a, [8, 0, 4], 'copper_chest', [[0, 'stone', 64]]); chest(a, [1, 0, 1]); for (let i = 0; i < n; i++) golem(a, [4, 0, 2 + i * 2]); },
};
// How far: a chest on the level at these distances, and higher or lower on a wall of its own.
for (const far of [10, 14, 16, 18, 20, 24, 28]) scenarios[`far ${far}`] = {
  repeat: 3, ticks: 800, size: [40, 8, 7], each: watch([3 + far, 0, 3]),
  run: async (a) => { chest(a, [3 + far, 0, 3], 'copper_chest', [[0, 'stone', 4]]); golem(a, [3, 0, 3]); },
};
// How high and low, as the search goes: a stair up to a chest so many blocks higher.
for (const high of [5, 7, 8, 9, 10]) scenarios[`stair ${high}`] = {
  repeat: 2, ticks: 700, size: [15, 16, 5], each: watch([high + 3, high, 2]),
  build: (a) => { for (let i = 1; i <= high; i++) a.fill([i + 1, i - 1, 0], [14, i - 1, 4], 'stone'); },
  run: async (a) => { chest(a, [high + 3, high, 2], 'copper_chest', [[0, 'stone', 4]]); golem(a, [0, 0, 2]); },
};
// A wall with a door between it and the chest: from where it opens, when it shuts.
scenarios.door = {
  repeat: 6, ticks: 900, size: [15, 8, 7], blocks: [[7, 0, 3], [7, 0, 3]], each: watch([12, 0, 3], [1, 0, 1]),
  build: (a) => { a.fill([7, 0, 0], [7, 4, 6], 'stone'); a.fill([7, 0, 3], [7, 1, 3], 'air'); a.run(`setblock ${a.text([7, 0, 3])} wooden_door ["minecraft:cardinal_direction"="north"]`); },
  run: async (a) => { chest(a, [12, 0, 3], 'copper_chest', [[0, 'stone', 40]]); chest(a, [1, 0, 1]); golem(a, [3, 0, 3]); },
};
// Oxidized: when it turns into a statue, and in what. Its cell is one block wide: nothing holds it but the walls.
for (const inside of ['air', 'short_grass', 'white_carpet', 'water', 'snow_layer', 'oak_slab', 'farmland', 'wooden_pressure_plate']) scenarios[`statue ${inside}`] = {
  repeat: inside === 'air' ? 12 : 3, limit: 1100, size: [1, 8, 1], blocks: [[0, -1, 0], [0, 1, 0]],
  run: async (a) => {
    if (inside === 'farmland') a.set([0, -1, 0], inside); else if (inside !== 'air') a.set([0, 0, 0], inside);
    await a.wait(2);
    const one = golem(a, [0, 0, 0], { spawnEvent: 'minecraft:from_player_oxidized' });
    await a.until(() => !one.isValid, 1000);
    a.note('gone', !one.isValid);
    await a.wait(2);
  },
};
// Its flower: an iron golem and a copper golem by day; whom else an iron golem may turn to.
for (const [name, other, time] of [['copper', 'copper_golem', 6000], ['night', 'copper_golem', 18000]]) scenarios[`flower ${name}`] = {
  repeat: 10, time, ticks: 2300, size: [15, 8, 15], each: watch(),
  run: async (a) => { a.spawn('iron_golem', [4, 0, 7], { label: 'iron' }); golem(a, [9, 0, 7]); },
};
// Nothing it does ever hurts: beside monsters and hurt by them.
scenarios.meek = {
  repeat: 3, ticks: 500, size: [9, 8, 9], difficulty: 'Hard',
  run: async (a) => { const one = golem(a, [4, 0, 4]); const foe = a.spawn('zombie', [6, 0, 4], { label: 'foe' }); for (let t = 0; t < 490; t += 20) { if (one.isValid && foe.isValid) one.applyDamage(1, { cause: 'entityAttack', damagingEntity: foe }); await a.wait(20); if (one.isValid) one.getComponent('minecraft:health').setCurrentValue(12); } },
};
