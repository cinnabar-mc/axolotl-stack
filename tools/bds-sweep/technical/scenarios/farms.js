// Machines players build, whole, each in a cell of its own: clocks, smelters, sorters, crop, cane, bamboo, melon and kelp
// farms, streams, lifts, a drop tower, a cannon, a cobblestone generator, dispensers at work. Their containers, moving parts
// and items tick by tick: a server that copies BDS gives the same out of the same.
export const options = { spacing: 24, columns: 10, settle: 40, first: [24, 24], time: 'noon', rules: ['randomtickspeed 0', 'tntexplodes true'] };
export const scenarios = {};
const add = (name, build, more = {}) => (scenarios[name] = { ticks: 400, build, ...more });
const put = (c, at, text) => c.run(`setblock ${c.text(at)} ${text}`, false);
const facing = { down: 0, up: 1, north: 2, south: 3, west: 4, east: 5 };
const hopper = (c, at, to = 'down') => put(c, at, `hopper ["facing_direction"=${facing[to]}]`);
const dispenser = (c, at, to, kind = 'dispenser') => put(c, at, `${kind} ["facing_direction"=${facing[to]}]`);
const repeater = (c, at, from, delay = 0) => put(c, at, `unpowered_repeater ["minecraft:cardinal_direction"="${from}","repeater_delay"=${delay}]`);
const observer = (c, at, sees) => put(c, at, `observer ["minecraft:facing_direction"="${sees}"]`);
const piston = (c, at, to, kind = 'piston') => put(c, at, `${kind} ["facing_direction"=${{ east: 4, west: 5, north: 3, south: 2, up: 1, down: 0 }[to]}]`);
const grow = (speed) => (c) => c.run(`gamerule randomtickspeed ${speed}`);

// Clocks: when the lamp at their end changes.
add('two observers face to face', (c) => (observer(c, [0, 0, 0], 'east'), observer(c, [1, 0, 0], 'west'), put(c, [-1, 0, 0], 'redstone_lamp')), { blocks: { lamp: [-1, 0, 0] } });
for (const delay of [0, 1, 3])
  add(`a ring of two repeaters, delay ${delay + 1}`, (c) => {
    c.fill([0, 0, 0], [3, 0, 2], 'redstone_wire').fill([1, 0, 1], [2, 0, 1], 'stone');
    repeater(c, [1, 0, 0], 'west', delay);
    repeater(c, [2, 0, 2], 'east', delay);
    put(c, [4, 0, 1], 'redstone_lamp');
  }, { blocks: { lamp: [4, 0, 1] }, at: { 10: (c) => put(c, [-1, 0, 1], 'redstone_block'), 12: (c) => put(c, [-1, 0, 1], 'air') } });
add('a comparator that subtracts from itself', (c) => {
  put(c, [0, 0, 0], 'redstone_block');
  put(c, [1, 0, 0], 'unpowered_comparator ["minecraft:cardinal_direction"="west","output_subtract_bit"=true]');
  c.fill([2, 0, 0], [2, 0, 1], 'redstone_wire');
  put(c, [1, 0, 1], 'redstone_wire');
  put(c, [3, 0, 0], 'redstone_lamp');
}, { blocks: { lamp: [3, 0, 0], comparator: [1, 0, 0] } });
add('a hopper clock of five items', (c) => {
  hopper(c, [0, 0, 0], 'east');
  hopper(c, [1, 0, 0], 'west');
  put(c, [0, 0, 1], 'unpowered_comparator ["minecraft:cardinal_direction"="north"]');
  put(c, [0, 0, 2], 'redstone_lamp');
}, { blocks: { lamp: [0, 0, 2] }, containers: { one: [0, 0, 0], other: [1, 0, 0] }, at: { 2: (c) => c.put([0, 0, 0], 0, 'stone', 5) }, ticks: 300 });
// Smelters.
for (const kind of ['furnace', 'blast_furnace', 'smoker'])
  add(`a ${kind} fed and emptied by hoppers`, (c) => {
    put(c, [0, 1, 0], kind);
    hopper(c, [0, 2, 0]);
    hopper(c, [1, 1, 0], 'west');
    hopper(c, [0, 0, 0]);
  }, { containers: { above: [0, 2, 0], fuel: [1, 1, 0], [kind]: [0, 1, 0], below: [0, 0, 0] }, ticks: 1900,
    at: { 2: (c) => (c.put([0, 2, 0], 0, kind === 'smoker' ? 'beef' : 'raw_iron', 8), c.put([1, 1, 0], 0, 'coal', 2)) } });
// A sorter: forty-one of its item in the first slot and four fillers hold the filter; its comparator opens the hopper below.
add('an item sorter', (c) => {
  hopper(c, [0, 3, 0], 'east');
  hopper(c, [1, 3, 0], 'east');
  put(c, [2, 3, 0], 'chest');
  hopper(c, [0, 2, 0], 'south');
  put(c, [0, 2, 1], 'stone');
  put(c, [0, 1, -1], 'stone');
  put(c, [0, 2, -1], 'unpowered_comparator ["minecraft:cardinal_direction"="south"]');
  c.fill([0, 1, -3], [0, 1, -1], 'stone').fill([0, 0, -3], [0, 0, -2], 'stone');
  c.fill([0, 2, -3], [0, 2, -2], 'redstone_wire');
  put(c, [0, 0, -1], 'redstone_torch ["torch_facing_direction"="north"]');
  hopper(c, [0, 1, 0]);
  put(c, [0, 0, 0], 'chest');
}, {
  containers: { filter: [0, 2, 0], 'into the store': [0, 1, 0], store: [0, 0, 0], rest: [2, 3, 0], line: [0, 3, 0] }, blocks: { torch: [0, 0, -1] }, ticks: 1200,
  at: { 2: (c) => (c.put([0, 2, 0], 0, 'iron_ingot', 41), [1, 2, 3, 4].forEach((slot) => c.put([0, 2, 0], slot, 'stick', 1))), 10: (c) => (c.put([0, 3, 0], 0, 'iron_ingot', 32), c.put([0, 3, 0], 1, 'dirt', 32)) },
});
// Farms, at random tick speed 100: what lies in the chest after two minutes.
const collect = (c, x0, x1, z) => {
  for (let x = x0; x <= x1; x++) hopper(c, [x, -1, z], x === x0 ? 'down' : 'west');
  put(c, [x0, -2, z], 'chest');
};
const plant = (name, floor, stem, height, item) =>
  add(name, (c) => {
    collect(c, 0, 7, 1);
    for (let x = 0; x < 8; x++) {
      put(c, [x, -1, 0], floor);
      put(c, [x, -1, -1], stem === 'reeds' ? 'water' : 'stone');
      put(c, [x, 0, 0], stem);
      put(c, [x, height - 1, -1], 'stone');
      piston(c, [x, height - 1, -1], 'south');
      observer(c, [x, height, -1], 'south');
      put(c, [x, height, -2], 'redstone_wire');
      put(c, [x, height - 1, -2], 'stone');
    }
    c.fill([-1, 0, 2], [8, height + 1, 2], 'glass').fill([-1, 0, 0], [-1, height + 1, 1], 'glass').fill([8, 0, 0], [8, height + 1, 1], 'glass');
  }, { containers: { store: [0, -2, 1] }, ticks: 2400, at: { 5: grow(100) }, blocks: { 'first plant': [0, 1, 0], 'first piston': [0, height - 1, -1] } });
plant('a sugar cane farm of eight', 'sand', 'reeds', 2);
plant('a bamboo farm of eight', 'dirt', 'bamboo', 2);
add('a melon farm with observers', (c) => {
  collect(c, 0, 3, 1);
  for (let x = 0; x < 4; x += 2) {
    put(c, [x, -1, 0], 'farmland ["moisturized_amount"=7]');
    put(c, [x, 0, 0], 'melon_stem ["growth"=7]');
    put(c, [x, -1, -1], 'water');
    put(c, [x + 1, -1, 0], 'dirt');
    piston(c, [x + 1, 1, 0], 'down');
    observer(c, [x + 1, 0, -1], 'south');
    c.fill([x + 1, 1, -1], [x + 1, 1, -1], 'stone');
  }
}, { containers: { store: [0, -2, 1] }, blocks: { 'first fruit': [1, 0, 0], piston: [1, 1, 0] }, ticks: 2400 });
add('wheat washed away by a dispenser', (c) => {
  c.fill([0, -1, -4], [7, -1, 4], 'farmland ["moisturized_amount"=7]').fill([0, 0, -4], [7, 0, 4], 'wheat ["growth"=7]');
  c.fill([-1, 0, -5], [8, 1, -5], 'glass').fill([-1, 0, 5], [8, 1, 5], 'glass').fill([8, -1, -5], [8, 1, 5], 'glass');
  for (let z = -4; z <= 4; z++) dispenser(c, [-1, 0, z], 'east');
}, {
  ticks: 300, entities: undefined,
  at: { 5: (c) => { for (let z = -4; z <= 4; z++) c.put([-1, 0, z], 0, 'water_bucket', 1); }, 20: (c) => c.fill([-2, 0, -4], [-2, 0, 4], 'redstone_block'), 24: (c) => c.fill([-2, 0, -4], [-2, 0, 4], 'air') },
  each: (c, t) => t % 20 === 0 && c.change('items', c.entities([[-2, -2, -6], [10, 3, 6]]).filter((e) => e.typeId === 'minecraft:item').reduce((all, e) => ({ ...all, [c.stackOf(e).split('*')[0]]: (all[c.stackOf(e).split('*')[0]] ?? 0) + Number(c.stackOf(e).split('*')[1]) }), {})),
});
add('a kelp farm of one stalk', (c) => {
  c.fill([-1, 0, -1], [1, 9, 1], 'glass').fill([0, 0, 0], [0, 9, 0], 'water');
  put(c, [0, 0, 0], 'kelp ["kelp_age"=0]');
}, { ticks: 1200, at: { 5: grow(100) }, each: (c, t) => t % 20 === 0 && c.change('height', Array.from({ length: 10 }, (_, y) => c.describe([0, y, 0])).filter((text) => text.startsWith('kelp')).length) });
// Items on the move: where one is, every tick.
const mover = (name, build, start, ticks = 160, velocity) =>
  add(name, build, { ticks, at: { 20: (c) => (c.one = c.drop(start, 'stone', 1, velocity)) }, each: (c, t) => t > 20 && c.change('item', c.one?.isValid ? ['x', 'y', 'z'].map((axis) => Math.round((c.one.location[axis] - c.origin[axis]) * 1e3) / 1e3) : 'gone') });
const channel = (c, floor) => (c.fill([-1, -1, -1], [9, -1, 1], floor), c.fill([-1, 0, -1], [9, 1, -1], 'glass').fill([-1, 0, 1], [9, 1, 1], 'glass'), put(c, [-1, 0, 0], 'glass'));
for (const floor of ['stone', 'packed_ice', 'blue_ice', 'soul_sand', 'slime', 'honey_block'])
  mover(`an item in a stream over ${floor}`, (c) => (channel(c, floor), put(c, [0, 0, 0], 'water')), [0, 0, 0]);
for (const [name, foot] of [['up on soul sand', 'soul_sand'], ['down on magma', 'magma'], ['in still water', 'stone']])
  mover(`an item in a column ${name}`, (c) => (c.fill([-1, 0, -1], [1, 12, 1], 'glass'), put(c, [0, 0, 0], foot), c.fill([0, 1, 0], [0, 11, 0], 'water')), foot === 'magma' ? [0, 10, 0] : [0, 1, 0], 200);
for (const floor of ['stone', 'ice', 'packed_ice', 'blue_ice', 'slime', 'honey_block', 'soul_sand'])
  mover(`an item that slides on ${floor}`, (c) => c.fill([-1, -1, -1], [12, -1, 1], floor), [0, 0, 0], 100, { x: 0.4, y: 0, z: 0 });
// Dispensers at work.
const works = (name, item, build, watch, more = {}) =>
  add(`a dispenser with ${name}`, (c) => (dispenser(c, [0, 0, 0], 'east'), build?.(c)), {
    containers: { dispenser: [0, 0, 0] }, blocks: { front: [1, 0, 0], ...watch }, ticks: 80,
    at: { 5: (c) => c.put([0, 0, 0], 0, item, more.amount ?? 1), 20: (c) => put(c, [-1, 0, 0], 'redstone_block'), 24: (c) => put(c, [-1, 0, 0], 'air'), 40: (c) => put(c, [-1, 0, 0], 'redstone_block'), 44: (c) => put(c, [-1, 0, 0], 'air') },
    entities: [[1, 0, -1], [6, 3, 1]],
  });
works('a water bucket', 'water_bucket');
works('a lava bucket', 'lava_bucket');
works('an empty bucket before water', 'bucket', (c) => (c.fill([1, 0, -1], [3, 0, 1], 'glass'), put(c, [1, 0, 0], 'water')));
works('flint and steel before TNT', 'flint_and_steel', (c) => put(c, [1, 0, 0], 'tnt'));
works('flint and steel', 'flint_and_steel', (c) => put(c, [1, -1, 0], 'netherrack'));
works('bone meal before wheat', 'bone_meal', (c) => (put(c, [1, -1, 0], 'farmland'), put(c, [1, 0, 0], 'wheat ["growth"=0]')), {}, { amount: 8 });
works('shears before a sheep', 'shears', (c) => c.summon('sheep', [1, 0, 0]));
works('a shulker box', 'undyed_shulker_box');
works('a carved pumpkin', 'carved_pumpkin');
works('a minecart before a rail', 'minecart', (c) => put(c, [1, 0, 0], 'rail'));
works('a boat before water', 'oak_boat', (c) => (c.fill([1, -1, -1], [3, -1, 1], 'water')));
works('TNT', 'tnt');
works('a spawn egg', 'cow_spawn_egg');
works('a honeycomb before copper', 'honeycomb', (c) => put(c, [1, 0, 0], 'copper_block'));
works('a glass bottle before water', 'glass_bottle', (c) => (c.fill([1, 0, -1], [3, 0, 1], 'glass'), put(c, [1, 0, 0], 'water')));
works('a helmet before a zombie', 'iron_helmet', (c) => c.summon('zombie', [1, 0, 0]));
// A cannon: four charges in water behind a shot, lit six repeater steps before it.
add('a TNT cannon of four charges', (c) => {
  c.fill([-5, 0, -1], [1, 1, 1], 'obsidian').fill([-4, 0, 0], [0, 1, 0], 'air');
  put(c, [-4, 0, 0], 'water');
  put(c, [1, 0, 0], 'smooth_stone_slab');
}, {
  ticks: 200,
  at: {
    10(c) {
      c.shots = [];
      for (let x = -4; x < 0; x++) c.shots.push(c.dimension.spawnEntity('minecraft:tnt', c.at([x + 0.5, 0, 0.5])));
    },
    34: (c) => (c.shot = c.dimension.spawnEntity('minecraft:tnt', c.at([1.5, 0.5, 0.5]))),
  },
  each: (c, t) => t > 34 && c.change('shot', c.shot?.isValid ? ['x', 'y', 'z'].map((axis) => Math.round((c.shot.location[axis] - c.origin[axis]) * 1e2) / 1e2) : 'gone'),
});
add('a cobblestone generator', (c) => {
  c.fill([-3, 0, -1], [4, 1, 1], 'stone').fill([-2, 0, 0], [3, 1, 0], 'air');
  put(c, [0, -1, 0], 'air');
  put(c, [-2, 0, 0], 'water');
  put(c, [3, 0, 0], 'lava');
}, { ticks: 1200, blocks: { stone: [1, 0, 0], beside: [0, 0, 0], 'on the other side': [2, 0, 0] }, each: (c, t) => t > 100 && t % 40 === 0 && ['cobblestone', 'stone'].includes(c.describe([1, 0, 0]).split('[')[0]) && (c.note('mined', (c.mined = (c.mined ?? 0) + 1)), put(c, [1, 0, 0], 'air')) });
add('a drop tower of 23 blocks over hoppers', (c) => {
  c.fill([-1, 0, -1], [2, 24, 2], 'glass').fill([0, 0, 0], [1, 24, 1], 'air').fill([0, -1, 0], [1, -1, 1], 'hopper');
  c.boxes = [[0, -1, 0], [1, -1, 0], [0, -1, 1], [1, -1, 1]];
}, {
  ticks: 300, containers: { a: [0, -1, 0], b: [1, -1, 0], c: [0, -1, 1], d: [1, -1, 1] },
  at: { 10: (c) => (c.mobs = ['zombie', 'skeleton', 'creeper', 'spider', 'cow'].map((kind) => c.dimension.spawnEntity(`minecraft:${kind}`, c.at([1, 23, 1])))) },
  each: (c, t) => t > 10 && c.mobs.forEach((e, i) => c.change(`mob ${i}`, e.isValid ? Math.round(e.getComponent('minecraft:health').currentValue) : 'gone')),
});
add('eggs from a dispenser', (c) => dispenser(c, [0, 1, 0], 'east'), { ticks: 900, at: { 5: (c) => c.put([0, 1, 0], 0, 'egg', 16) },
  each: (c, t) => (t > 10 && t % 20 < 2 && put(c, [-1, 1, 0], t % 20 ? 'air' : 'redstone_block'), t % 20 === 10 && c.change('chicks', c.entities([[0, -1, -10], [22, 4, 10]]).filter((e) => e.typeId === 'minecraft:chicken').length)) });
