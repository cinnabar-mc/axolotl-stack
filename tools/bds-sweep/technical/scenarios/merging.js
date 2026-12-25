// M6: stacks on the ground. How near two must be to become one, in which tick, what of their time is kept, and how long
// a stack and an orb lie there.
export const options = { spacing: 4, columns: 24, settle: 20, first: [8, 8], rules: ['domobspawning false'] };
export const scenarios = {};
const LIFE = 6000;
const pen = (c) => c.fill([-1, 0, -1], [2, 2, 2], 'glass').fill([0, 0, 0], [1, 2, 1], 'air');
const lay = (c, item, amount, [x, y, z]) => {
  const one = c.drop([0, 0, 0], item, amount);
  one.teleport({ x: c.origin.x + x, y: c.origin.y + y, z: c.origin.z + z });
  one.clearVelocity();
  return one;
};
const watch = { entities: [[-1, -1, -1], [2, 3, 2]] };
const add = (name, scenario) => (scenarios[name] = { build: pen, ...watch, ...scenario });
for (const apart of [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1, 1.2])
  add(`apart ${apart} along x`, { ticks: 100, at: { 4: (c) => (lay(c, 'dirt', 1, [0.3, 0, 0.5]), lay(c, 'dirt', 1, [0.3 + apart, 0, 0.5])) } });
for (const apart of [0.2, 0.3, 0.4, 0.5, 0.6, 0.8])
  add(`apart ${apart} on both`, { ticks: 100, at: { 4: (c) => (lay(c, 'dirt', 1, [0.3, 0, 0.3]), lay(c, 'dirt', 1, [0.3 + apart, 0, 0.3 + apart])) } });
for (const high of [0.25, 0.5, 0.75, 1])
  add(`one ${high} above the other`, {
    ticks: 100,
    build: (c) => (pen(c), high === 0.5 && c.set([1, 0, 0], 'smooth_stone_slab'), high === 1 && c.set([1, 0, 0], 'stone')),
    at: { 4: (c) => (lay(c, 'dirt', 1, [0.85, 0, 0.5]), lay(c, 'dirt', 1, [high === 0.5 || high === 1 ? 1.15 : 0.85, high, 0.5])) },
  });
for (const [name, item, a, b] of [['20 and 30', 'dirt', 20, 30], ['40 and 24', 'dirt', 40, 24], ['40 and 25', 'dirt', 40, 25], ['64 and 1', 'dirt', 64, 1], ['63 and 1', 'dirt', 63, 1], ['16 snowballs and 1', 'snowball', 16, 1], ['two swords', 'wooden_sword', 1, 1]])
  add(`stacks of ${name}`, { ticks: 100, at: { 4: (c) => (lay(c, item, a, [0.4, 0, 0.5]), lay(c, item, b, [0.6, 0, 0.5])) } });
add('the second comes 10 ticks later', { ticks: 100, at: { 4: (c) => lay(c, 'dirt', 5, [0.4, 0, 0.5]), 14: (c) => lay(c, 'dirt', 1, [0.6, 0, 0.5]) } });
add('the smaller lay there first', { ticks: 100, at: { 4: (c) => lay(c, 'dirt', 1, [0.4, 0, 0.5]), 14: (c) => lay(c, 'dirt', 5, [0.6, 0, 0.5]) } });
add('five in one tick', { ticks: 100, at: { 4: (c) => [0, 1, 2, 3, 4].forEach((i) => lay(c, 'dirt', i + 1, [0.4 + i * 0.05, 0, 0.5])) } });
add('one falls past the other', { ticks: 100, at: { 4: (c) => (lay(c, 'dirt', 1, [0.5, 0, 0.5]), lay(c, 'dirt', 1, [0.5, 2.5, 0.5])) } });
add('two orbs', { ticks: 100, at: { 4: (c) => [0.4, 0.6].forEach((x) => c.dimension.spawnEntity('minecraft:xp_orb', { x: c.origin.x + x, y: c.origin.y, z: c.origin.z + 0.5 })) } });
// Told once in a while, not every tick: these only count the ticks to the end.
const alone = { entities: undefined, ticks: 2 * LIFE + 200 };
const until = (c) => c.change('left', c.entities([[-1, -1, -1], [2, 3, 2]]).map((e) => c.stackOf(e) || e.typeId.slice(10)));
for (const [name, at] of [
  ['a stack alone', { 4: (c) => lay(c, 'dirt', 1, [0.5, 0, 0.5]) }],
  ['a stack of a sword', { 4: (c) => lay(c, 'wooden_sword', 1, [0.5, 0, 0.5]) }],
  ['an orb', { 4: (c) => c.dimension.spawnEntity('minecraft:xp_orb', c.at([0.5, 0, 0.5])) }],
  ['a second joins at 3000', { 4: (c) => lay(c, 'dirt', 1, [0.4, 0, 0.5]), 3004: (c) => lay(c, 'dirt', 1, [0.6, 0, 0.5]) }],
  ['a larger second joins at 3000', { 4: (c) => lay(c, 'dirt', 1, [0.4, 0, 0.5]), 3004: (c) => lay(c, 'dirt', 9, [0.6, 0, 0.5]) }],
  ['an arrow', { 4: (c) => c.dimension.spawnEntity('minecraft:arrow', c.at([0.5, 1, 0.5])) }],
  ['a trident', { 4: (c) => c.dimension.spawnEntity('minecraft:thrown_trident', c.at([0.5, 1, 0.5])) }],
])
  add(`lasts: ${name}`, { ...alone, at, each: until });
