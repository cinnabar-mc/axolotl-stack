// M5, first half: bubble columns. How one forms and goes, block by block, and what it does to each kind of thing that is
// let go in it: at the bottom over soul sand, at the top over magma, and in still water beside them.
export const options = { spacing: 6, columns: 12, settle: 20, first: [8, 8], rules: ['domobspawning false'] };
export const scenarios = {};
const HIGH = 10;
const shaft = (c, floor, water = HIGH) => {
  c.fill([-1, 0, -1], [1, HIGH + 4, 1], 'glass').fill([0, 1, 0], [0, HIGH + 4, 0], 'air').set([0, 0, 0], floor);
  if (water) c.fill([0, 1, 0], [0, water, 0], 'water');
};
const tower = Object.fromEntries([...Array(HIGH + 1)].map((_, y) => [`y${y}`, [0, y, 0]]));
for (const [name, floor, steps] of [
  ['soul sand set under water', 'dirt', { 4: (c) => c.set([0, 0, 0], 'soul_sand'), 90: (c) => c.set([0, 0, 0], 'dirt') }],
  ['magma set under water', 'dirt', { 4: (c) => c.set([0, 0, 0], 'magma'), 90: (c) => c.set([0, 0, 0], 'dirt') }],
  ['soul soil set under water', 'dirt', { 4: (c) => c.set([0, 0, 0], 'soul_soil') }],
  ['soul sand turned to magma', 'soul_sand', { 40: (c) => c.set([0, 0, 0], 'magma') }],
  ['a block put into the column', 'soul_sand', { 40: (c) => c.set([0, 5, 0], 'stone'), 80: (c) => c.set([0, 5, 0], 'air'), 120: (c) => c.set([0, 5, 0], 'water') }],
  ['a waterlogged block in the column', 'soul_sand', { 40: (c) => c.run(`setblock ${c.text([0, 5, 0])} oak_fence`), 80: (c) => c.set([0, 5, 0], 'water') }],
]) scenarios[name] = { ticks: 170, blocks: tower, build: (c) => shaft(c, floor), at: steps };
scenarios['water poured onto soul sand from above'] = { ticks: 170, blocks: tower, build: (c) => shaft(c, 'soul_sand', 0), at: { 4: (c) => c.set([0, HIGH, 0], 'water') } };
const THINGS = ['item', 'xp_orb', 'cow', 'chicken', 'zombie', 'villager_v2', 'cod', 'iron_golem', 'boat', 'minecart', 'chest_minecart', 'armor_stand', 'tnt', 'arrow', 'snowball', 'ender_pearl', 'falling block'];
const WIDE = { boat: 2, iron_golem: 2, minecart: 1 };
const put = (c, thing, y) => {
  if (thing === 'item') return void c.drop([0, y, 0], 'wooden_sword');
  if (thing === 'falling block') return void c.set([0, y, 0], 'sand');
  c.dimension.spawnEntity(`minecraft:${thing}`, { x: c.origin.x + 0.5, y: c.origin.y + y + (thing.includes('minecart') ? 0.46 : 0.1), z: c.origin.z + 0.5 });
};
for (const thing of THINGS)
  for (const [where, floor, y] of [['up, from the bottom', 'soul_sand', 1], ['down, from the top', 'magma', HIGH - 1], ['still water, from the bottom', 'dirt', 1]]) {
    const r = WIDE[thing] ?? 0;
    scenarios[`${thing}: ${where}`] = {
      ticks: 200,
      entities: [[-3, -1, -3], [3, HIGH + 6, 3]],
      build(c) {
        // A wide one gets a column of three by three.
        c.fill([-1 - r / 2, 0, -1 - r / 2].map(Math.floor), [1 + Math.ceil(r / 2), HIGH + 4, 1 + Math.ceil(r / 2)], 'glass');
        const s = r ? 1 : 0;
        c.fill([-s, 1, -s], [s, HIGH + 4, s], 'air').fill([-s, 0, -s], [s, 0, s], floor).fill([-s, 1, -s], [s, HIGH, s], 'water');
      },
      at: { 60: (c) => put(c, thing, y), 198: (c) => c.entities().forEach((e) => e.remove()) },
    };
  }
