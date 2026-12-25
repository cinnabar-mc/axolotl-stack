// One place with every kind of timed work, several of each, started a few ticks apart: whatever interrupts it
// (its player leaves, the server stops) meets each kind in every phase. 32 x 32 blocks on the floor.
export const blocks = {};
export const containers = {};
const builds = [];
// [ticks before the interruption, action]
const starts = [];
const facing = (side) => ({ 'minecraft:cardinal_direction': side });

for (let k = 0; k < 8; k++) {
  const x = 4 * k;
  // A repeater at its longest delay (8 ticks) before a lamp.
  builds.push((c) => (c.set([x + 1, 0, 1], 'unpowered_repeater', { ...facing('west'), repeater_delay: 3 }), c.set([x + 2, 0, 1], 'redstone_lamp')));
  starts.push([k + 1, (c) => c.set([x, 0, 1], 'redstone_block')]);
  blocks[`repeater${k + 1}`] = [x + 1, 0, 1];
  blocks[`lamp${k + 1}`] = [x + 2, 0, 1];
  // A piston pushing a stone up, and a sticky one pulling one down.
  builds.push((c) => (c.set([x + 1, 0, 4], 'piston', { facing_direction: 1 }), c.set([x + 1, 1, 4], 'stone')));
  starts.push([k + 1, (c) => c.set([x, 0, 4], 'redstone_block')]);
  blocks[`push${k + 1} low`] = [x + 1, 1, 4];
  blocks[`push${k + 1} high`] = [x + 1, 2, 4];
  builds.push((c) => (c.set([x + 1, 0, 7], 'sticky_piston', { facing_direction: 1 }), c.set([x + 1, 1, 7], 'stone'), c.set([x, 0, 7], 'redstone_block')));
  starts.push([k + 1, (c) => c.set([x, 0, 7], 'glass')]);
  blocks[`pull${k + 1} low`] = [x + 1, 1, 7];
  blocks[`pull${k + 1} high`] = [x + 1, 2, 7];
  // Still water, woken: it flows five ticks later.
  builds.push((c) => (c.fill([x, 0, 9], [x + 3, 0, 11], 'glass'), c.fill([x + 1, 0, 10], [x + 2, 0, 10], 'air'), c.set([x + 1, 0, 10], 'water')));
  starts.push([k + 1, (c) => c.set([x + 1, 1, 10], 'glass')]);
  blocks[`water${k + 1}`] = [x + 2, 0, 10];
  // An observer that sees a block change, before a lamp.
  builds.push((c) => (c.set([x + 1, 0, 13], 'observer', { 'minecraft:facing_direction': 'west' }), c.set([x + 2, 0, 13], 'redstone_lamp')));
  starts.push([k + 1, (c) => c.set([x, 0, 13], 'stone')]);
  blocks[`observer${k + 1}`] = [x + 1, 0, 13];
}
// Live coral out of water dies 45 ticks after it was set.
[5, 15, 25, 35, 43].forEach((before, i) => {
  starts.push([before, (c) => c.set([3 * i, 0, 16], 'tube_coral_block')]);
  blocks[`coral${before}`] = [3 * i, 0, 16];
});
// Sand in the air.
[1, 2, 3, 6, 10].forEach((before, i) => {
  starts.push([before, (c) => c.set([18 + 3 * i, 9, 16], 'sand')]);
  blocks[`sand${before} up`] = [18 + 3 * i, 9, 16];
  blocks[`sand${before} down`] = [18 + 3 * i, 0, 16];
});
// Dispensers fire four ticks after their power.
for (let k = 0; k < 5; k++) {
  const x = 12 + 4 * k;
  builds.push((c) => (c.set([x + 1, 0, 19], 'dropper', { facing_direction: 5 }), c.set([x + 2, 0, 19], 'chest'), c.put([x + 1, 0, 19], 0, 'stone', 5)));
  starts.push([k + 1, (c) => c.set([x, 0, 19], 'redstone_block')]);
  containers[`dropped${k + 1}`] = [x + 2, 0, 19];
}
// A hopper with a full stack over a chest, a furnace with work for 1,600 ticks.
builds.push((c) => (c.set([1, 0, 19], 'chest'), c.set([1, 1, 19], 'hopper', { facing_direction: 0 }), c.set([5, 0, 19], 'furnace')));
starts.push([30, (c) => c.put([1, 1, 19], 0, 'stone', 64)]);
starts.push([30, (c) => (c.put([5, 0, 19], 0, 'raw_iron', 8), c.put([5, 0, 19], 1, 'coal', 1))]);
containers.hopper = [1, 1, 19];
containers.chest = [1, 0, 19];
containers.furnace = [5, 0, 19];
blocks.furnace = [5, 0, 19];
// Hoppers that just passed an item on, eight ticks before the next.
for (let k = 0; k < 8; k++) {
  const x = 4 * k;
  builds.push((c) => (c.set([x, 0, 31], 'chest'), c.set([x + 1, 0, 31], 'hopper', { facing_direction: 4 })));
  starts.push([k + 1, (c) => c.put([x + 1, 0, 31], 0, 'stone', 3)]);
  containers[`passed${k + 1}`] = [x, 0, 31];
}
// Lit TNT, under water so that it breaks nothing.
builds.push((c) => (c.fill([1, 0, 22], [5, 2, 26], 'glass'), c.fill([2, 0, 23], [4, 2, 25], 'water')));
starts.push([20, (c) => c.summon('tnt', [3, 0, 24])]);
// Two observers that watch each other: a clock.
builds.push((c) => (c.set([10, 0, 22], 'redstone_lamp'), c.set([13, 0, 22], 'redstone_lamp')));
starts.push([20, (c) => (c.set([11, 0, 22], 'observer', { 'minecraft:facing_direction': 'east' }), c.set([12, 0, 22], 'observer', { 'minecraft:facing_direction': 'west' }))]);
blocks['clock a'] = [11, 0, 22];
blocks['clock b'] = [12, 0, 22];
// A pulse that runs around a ring of four repeaters.
builds.push((c) => {
  for (const [x, z] of [[17, 22], [19, 22], [19, 24], [17, 24]]) c.set([x, 0, z], 'redstone_wire');
  for (const [x, z, side] of [[18, 22, 'west'], [19, 23, 'north'], [18, 24, 'east'], [17, 23, 'south']])
    c.set([x, 0, z], 'unpowered_repeater', { ...facing(side), repeater_delay: 1 });
});
starts.push([24, (c) => c.set([16, 0, 22], 'redstone_block')]);
starts.push([20, (c) => c.run(`setblock ${c.text([16, 0, 22])} air`)]);
['a', 'b', 'c', 'd'].forEach((name, i) => (blocks[`ring ${name}`] = [[18, 0, 22], [19, 0, 23], [18, 0, 24], [17, 0, 23]][i]));
// A minecart on its way.
builds.push((c) => {
  c.fill([7, 0, 29], [31, 0, 29], 'rail ["rail_direction"=1]');
  c.set([6, 0, 29], 'stone');
  for (const x of [7, 12, 17]) {
    c.set([x, -1, 29], 'redstone_block');
    c.set([x, 0, 29], 'golden_rail', { rail_direction: 1, rail_data_bit: true });
  }
});
starts.push([12, (c) => c.summon('minecart', [7, 0, 29])]);

export const build = (c) => builds.forEach((act) => act(c));
export const lead = Math.max(...starts.map(([before]) => before));
// The actions by tick, for an interruption at tick `at`.
export const plan = (at) => {
  const by = {};
  for (const [before, act] of starts) (by[at - before] ??= []).push(act);
  return Object.fromEntries(Object.entries(by).map(([t, acts]) => [t, (c) => acts.forEach((act) => act(c))]));
};
export const entities = [[0, 0, 0], [31, 12, 31]];
