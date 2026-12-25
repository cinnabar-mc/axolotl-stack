// Whether each kind of work goes on in a chunk: a scenario of its own for one chunk, `at` its corner.
// Every kind of work, one of each in a chunk; the cell's origin is the chunk's corner at the floor.
export const kinds = {
  command: { build: (c, x) => c.run(`structure load tech:beat ${c.text([x + 1, 4, 1])}`), done: (c, x) => c.describe([x + 1, 6, 1]) .startsWith('stone') },
  sand: { start: (c, x) => c.set([x + 4, 8, 1], 'sand'), done: (c, x) => c.describe([x + 4, 8, 1]) === 'air' },
  landed: { done: (c, x) => c.describe([x + 4, 4, 1]).startsWith('sand') },
  lamp: {
    build: (c, x) => {
      c.set([x + 7, 4, 1], 'unpowered_repeater', { 'minecraft:cardinal_direction': 'west' });
      c.set([x + 8, 4, 1], 'redstone_lamp');
    },
    start: (c, x) => c.set([x + 6, 4, 1], 'redstone_block'),
    done: (c, x) => c.describe([x + 8, 4, 1]).startsWith('lit'),
  },
  power: { done: (c, x) => c.block([x + 8, 4, 1]).getRedstonePower() > 0 },
  piston: {
    build: (c, x) => (c.set([x + 12, 4, 1], 'piston', { facing_direction: 1 }), c.set([x + 12, 5, 1], 'stone')),
    start: (c, x) => c.set([x + 11, 4, 1], 'redstone_block'),
    done: (c, x) => c.describe([x + 12, 6, 1]) .startsWith('stone'),
  },
  hopper: {
    build: (c, x) => (c.set([x + 1, 4, 5], 'chest'), c.set([x + 1, 5, 5], 'hopper', { facing_direction: 0 })),
    start: (c, x) => c.put([x + 1, 5, 5], 0, 'stone', 1),
    done: (c, x) => c.container([x + 1, 4, 5]).getItem(0) !== undefined,
  },
  furnace: {
    build: (c, x) => c.set([x + 4, 4, 5], 'furnace'),
    start: (c, x) => (c.put([x + 4, 4, 5], 0, 'raw_iron', 1), c.put([x + 4, 4, 5], 1, 'coal', 1)),
    done: (c, x) => c.describe([x + 4, 4, 5]).startsWith('lit'),
  },
  water: {
    build: (c, x) => (c.fill([x + 6, 4, 4], [x + 9, 4, 6], 'glass'), c.fill([x + 7, 4, 5], [x + 8, 4, 5], 'air')),
    start: (c, x) => (c.set([x + 7, 4, 5], 'water'), c.set([x + 7, 5, 5], 'glass')),
    done: (c, x) => c.describe([x + 8, 4, 5]).startsWith('water'),
  },
  random: {
    build: (c, x) => c.fill([x, 4, 8], [x + 15, 4, 9], 'farmland ["moisturized_amount"=7]'),
    done: (c, x) => {
      for (let i = 0; i < 16; i++) if (c.block([x + i, 4, 8]).permutation.getState('moisturized_amount') !== 7) return true;
      return false;
    },
  },
  item: {
    start: (c, x) => c.keep.set(`item${x}`, c.drop([x + 3, 12, 12], 'stone')),
    done: (c, x) => c.keep.get(`item${x}`).location.y < c.origin.y + 11,
  },
  pig: {
    start: (c, x) => c.keep.set(`pig${x}`, c.dimension.spawnEntity('minecraft:pig', c.at([x + 8, 12, 12]))),
    done: (c, x) => c.keep.get(`pig${x}`).location.y < c.origin.y + 11,
  },
  tnt: {
    start: (c, x) => c.keep.set(`tnt${x}`, c.dimension.spawnEntity('minecraft:tnt', c.at([x + 13, 4, 13]))),
    done: (c, x) => !c.keep.get(`tnt${x}`).isValid,
  },
};

// The scenario of one chunk: what of `kinds` was done, and in which tick.
export const chunk = (origin, { start = 10, ticks = 200, floor, more = {}, ...rest } = {}) => ({
  origin,
  unloaded: true,
  ticks,
  ...rest,
  build(c) {
    c.keep = new Map();
    if (!c.block([0, 0, 0])) return;
    floor?.(c);
    for (const kind of Object.values({ ...kinds, ...more })) kind.build?.(c, 0);
  },
  at: {
    [start](c) {
      if (c.block([0, 0, 0])) for (const kind of Object.values({ ...kinds, ...more })) kind.start?.(c, 0);
    },
  },
  each(c, t) {
    if (t <= start) return;
    if (!c.block([0, 0, 0])) return c.change('loaded', false);
    c.change('loaded', true);
    for (const [kind, { done }] of Object.entries({ ...kinds, ...more })) {
      let state;
      try {
        state = done(c, 0);
      } catch (error) {
        state = `${error}`.slice(0, 60);
      }
      if (state) c.change(kind, state);
    }
  },
});
