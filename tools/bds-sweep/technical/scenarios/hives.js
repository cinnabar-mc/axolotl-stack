// M12, without players: bees and their hives: how many go in and for how long, with and without nectar, by day, at night and in the rain
// they are not asked; what honey they leave; what bees with nectar do to the plants under them; and who comes out of a hive that goes.
export const options = { settle: 60, areas: [[0, 0, 110, 90]], rules: ['mobgriefing true', 'dodaylightcycle false', 'doweathercycle false', 'dofiretick false'], time: 'noon' };
export const scenarios = {};
const TICKS = 3600;
const HIVE = [4, 3, 1];
let n = 0;
const cell = (name, build, each, at = {}, ticks = TICKS) => {
  const i = n++;
  scenarios[name] = {
    origin: [4 + 14 * (i % 7), -58, 4 + 14 * Math.floor(i / 7)],
    ticks,
    build: (c) => c.fill([-1, -2, -1], [9, 7, 9], 'glass').fill([0, 0, 0], [8, 6, 8], 'air'),
    at: { 10: build, ...at, [ticks - 1]: (c) => bees(c).forEach((e) => e.remove()) },
    each: (c, t) => t > 10 && each(c, t),
  };
};
const bees = (c) => c.entities([[-1, 0, -1], [9, 7, 9]]).filter((e) => e.typeId === 'minecraft:bee');
const bring = (c, many, event) => {
  for (let i = 0; i < many; ) {
    const one = c.dimension.spawnEntity('minecraft:bee', c.at([2.5 + i, 3, 4.5]));
    if (one.hasComponent('minecraft:is_baby')) {
      one.remove();
      continue;
    }
    for (const what of event) one.triggerEvent(what);
    i += 1;
  }
};
const watch = (c) => {
  c.change('bees outside', bees(c).length);
  c.change('honey', c.describe(HIVE).match(/honey_level=(\d)/)?.[1] ?? 'no hive');
};
const hive = (c, block = 'beehive') => c.run(`setblock ${c.text(HIVE)} ${block} ["direction"=0,"honey_level"=0]`);
const NECTAR = ['collected_nectar', 'find_hive_event'];
for (const block of ['beehive', 'bee_nest']) cell(`4 with nectar, ${block}`, (c) => (hive(c, block), bring(c, 4, NECTAR)), watch);
for (const i of [0, 1, 2]) cell(`3 with nectar, ${i}`, (c) => (hive(c), bring(c, 3, NECTAR)), watch);
for (const i of [0, 1]) cell(`3 without nectar, ${i}`, (c) => (hive(c), bring(c, 3, ['find_hive_event'])), watch);
const GONE = 500;
for (const [name, act] of Object.entries({
  'by /setblock destroy': (c) => c.run(`setblock ${c.text(HIVE)} air destroy`),
  'by /setblock': (c) => c.run(`setblock ${c.text(HIVE)} air`),
  'by an explosion': (c) => c.dimension.createExplosion(c.at([4.5, 3.5, 1.5]), 1, { breaksBlocks: true }),
  'by a piston': (c) => (c.run(`setblock ${c.text([4, 1, 1])} redstone_block`), c.run(`setblock ${c.text([4, 2, 1])} piston ["facing_direction"=1]`)),
  'not at all, fire beside it': (c) => (c.set([5, 2, 1], 'netherrack'), c.run(`setblock ${c.text([5, 3, 1])} fire`)),
  'not at all, a campfire under it': (c) => c.run(`setblock ${c.text([4, 1, 1])} campfire`),
}))
  cell(`gone, ${name}`, (c) => (hive(c), bring(c, 3, NECTAR)), watch, { [GONE]: act }, 1500);
// The ceiling keeps the bee within reach of the plants.
for (const [plant, soil] of [['wheat', 'farmland'], ['carrots', 'farmland'], ['potatoes', 'farmland'], ['beetroot', 'farmland'], ['melon_stem', 'farmland'], ['pumpkin_stem', 'farmland'], ['sweet_berry_bush', 'grass_block'], ['torchflower_crop', 'farmland'], ['pitcher_crop', 'farmland'], ['nether_wart', 'soul_sand'], ['cocoa', 'jungle_log'], ['bamboo_sapling', 'grass_block']])
  cell(`over ${plant}`, (c) => {
    c.fill([0, 2, 0], [8, 2, 8], 'glass').fill([0, -1, 0], [8, -1, 8], soil).fill([0, 0, 0], [8, 0, 8], plant);
    c.stage = {};
    for (let i = 0; i < 3; i++) c.dimension.spawnEntity('minecraft:bee', c.at([2.5 + i, 1, 4.5]), { spawnEvent: 'minecraft:spawn_adult' }).triggerEvent('collected_nectar');
  }, (c, t) => {
    if (t > 1200) return;
    const at = bees(c).map((e) => [Math.floor(e.location.x - c.origin.x), Math.round((e.location.y - c.origin.y) * 100) / 100, Math.floor(e.location.z - c.origin.z)]);
    for (let x = 0; x < 9; x++)
      for (let z = 0; z < 9; z++) {
        const now = c.describe([x, 0, z]);
        const was = c.stage[`${x} ${z}`];
        if (was !== undefined && was !== now) c.note('grew', [was, now, at.filter(([bx, , bz]) => bx === x && bz === z).map(([, y]) => y)]);
        c.stage[`${x} ${z}`] = now;
      }
  }, {}, 1300);
options.areas = [[0, 0, 110, 14 * Math.ceil(n / 7) + 12]];
