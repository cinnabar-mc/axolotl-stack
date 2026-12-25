// T2: leads about contraptions, each in cells side by side. Hoppers and items at a
// chunk's border, what a dispenser drops into stairs, TNT inside a block, a full composter over a hopper.
export const options = { spacing: 8, columns: 16, settle: 20, first: [8, 8], areas: [[0, 0, 143, 63], [-16, 64, 79, 159]] };
export const scenarios = {};
const round = (n) => Math.round(n * 1e4) / 1e4;
const spot = (c, x, y, z) => ({ x: c.origin.x + x, y: c.origin.y + y, z: c.origin.z + z });
const follow = (c, name, one) => {
  if (!one?.isValid) return c.change(name, 'gone');
  const { x, y, z } = one.location;
  c.change(name, [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z)]);
};

// B8. Hoppers in the last column of a chunk, in the first of the next and in the middle of one; an item lies on the hopper or
// the block beside it, its middle in steps of 1/16.
const COLUMN = { 'the last column': 15, 'the first column': 0, 'the middle': 8 };
let row = 0;
for (const [where, x] of Object.entries(COLUMN)) for (const side of [1, -1]) for (let n = 6; n <= 11; n++) {
  scenarios[`hopper in ${where}, item ${side * n}/16 from its middle`] = {
    origin: [Math.floor(row / 18) * 32, -60, 84 + (row++ % 18) * 4],
    ticks: 60,
    build(c) {
      c.fill([x - 2, 0, 0], [x + 2, 0, 0], 'stone');
      c.set([x, 0, 0], 'hopper', { facing_direction: 0 });
    },
    at: {
      5: (c) => {
        c.one = c.dimension.spawnItem(c.item('stone', 1), spot(c, x + 0.5 + (side * n) / 16, 1.02, 0.5));
        c.one.clearVelocity();
      },
    },
    containers: { hopper: [x, 0, 0] },
    each: (c, t) => t >= 5 && follow(c, 'item', c.one),
  };
}

// B12. A dispenser and a dropper over stairs.
for (const from of ['dispenser', 'dropper']) for (const half of [false, true]) for (let way = 0; way < 4; way++) scenarios[`${from} over stairs ${half ? 'upside down' : 'upright'}, direction ${way}`] = {
  ticks: 60,
  build(c) {
    c.set([0, 0, 0], 'oak_stairs', { weirdo_direction: way, upside_down_bit: half });
    c.set([0, 1, 0], from, { facing_direction: 0 });
    c.put([0, 1, 0], 0, 'stone', 1);
  },
  at: { 5: (c) => c.set([0, 2, 0], 'redstone_block') },
  entities: [[-3, -1, -3], [3, 3, 3]],
};

// B13. TNT made in the middle of a block of a 3 x 3 x 3 cube, made beside it and moved into it at a tick of its life.
for (const [name, at] of [['made in it', 0], ['moved in at its tick 1', 1], ['moved in at its tick 2', 2], ['moved in at its tick 20', 20]]) for (const [depth, x] of [['the middle', 0], ['the outer block', 1]]) scenarios[`TNT in ${depth}, ${name}`] = {
  ticks: 70,
  build: (c) => c.fill([-1, 0, -1], [1, 2, 1], 'stone'),
  at: { 5: (c) => (c.one = c.dimension.spawnEntity('minecraft:tnt', at ? spot(c, 3.5, 1.2, 0.5) : spot(c, x + 0.5, 1.2, 0.5))) },
  each(c, t) {
    if (t < 5) return;
    if (at && t === 5 + at) c.one.teleport(spot(c, x + 0.5, 1.2, 0.5));
    follow(c, 'tnt', c.one);
    if (t === 69 && c.one.isValid) c.one.remove();
  },
};

// B14.
for (const [name, slots, item] of [['an empty hopper', 0], ['a full hopper', 5, 'stone'], ['a hopper full of bone meal but one', 5, 'bone_meal']]) scenarios[`a full composter over ${name}`] = {
  ticks: 80,
  build(c) {
    c.set([0, 0, 0], 'hopper', { facing_direction: 0 });
    for (let slot = 0; slot < slots; slot++) c.put([0, 0, 0], slot, item, item === 'bone_meal' && slot === 4 ? 63 : 64);
  },
  at: { 5: (c) => c.set([0, 1, 0], 'composter', { composter_fill_level: 8 }) },
  blocks: { composter: [0, 1, 0] },
  containers: { hopper: [0, 0, 0] },
  entities: [[-2, 0, -2], [2, 3, 2]],
};
