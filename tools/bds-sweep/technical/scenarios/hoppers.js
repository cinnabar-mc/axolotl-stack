// R5: hoppers, tick by tick. A hopper's facing is 0 down, 2 north, 3 south, 4 west, 5 east.
export const options = { spacing: 8, columns: 12, settle: 24 };
export const scenarios = {};
const HOPPER = 'hopper';
const at = (c, offset, facing) => c.set(offset, HOPPER, { facing_direction: facing });

// Pulled and pushed in one go: a chest over a hopper over a chest, from both phases of the clock.
for (const phase of [0, 1])
  scenarios[`through, phase ${phase}`] = {
    ticks: 60,
    build: (c) => (c.set([0, 0, 0], 'chest'), at(c, [0, 1, 0], 0), c.set([0, 2, 0], 'chest')),
    at: { [4 + phase]: (c) => c.put([0, 2, 0], 0, 'stone', 5) },
    containers: { above: [0, 2, 0], hopper: [0, 1, 0], below: [0, 0, 0] },
  };
// A row of four: when each hands on.
for (const direction of [5, 4])
  scenarios[`row towards ${direction === 5 ? 'east' : 'west'}`] = {
    ticks: 80,
    build(c) {
      for (let i = 0; i < 4; i++) at(c, [i, 0, 0], direction);
      c.set([direction === 5 ? 4 : -1, 0, 0], 'chest');
    },
    at: { 4: (c) => c.put([direction === 5 ? 0 : 3, 0, 0], 0, 'stone', 3) },
    containers: { a: [0, 0, 0], b: [1, 0, 0], c: [2, 0, 0], d: [3, 0, 0], end: [direction === 5 ? 4 : -1, 0, 0] },
  };
// Two hoppers that push into each other: the hopper clock.
scenarios['two that face each other'] = {
  ticks: 60,
  build: (c) => (at(c, [0, 0, 0], 5), at(c, [1, 0, 0], 4)),
  at: { 4: (c) => c.put([0, 0, 0], 0, 'stone', 1) },
  containers: { a: [0, 0, 0], b: [1, 0, 0] },
};
// Several hoppers beside one chest, which has one item at a time: which of them gets it, by the order they were
// made in. All pull from the chest over them.
const PLACES = [[0, 0, 0], [1, 0, 0]];
for (const [n, order] of [[0, [0, 1]], [1, [1, 0]]])
  for (const phase of [0, 1])
    scenarios[`two under one double chest, made ${order.map((i) => 'ab'[i]).join(' ')}, phase ${phase}`] = {
      ticks: 90,
      build(c) {
        c.set([0, 1, 0], 'chest', { 'minecraft:cardinal_direction': 'north' });
        c.set([1, 1, 0], 'chest', { 'minecraft:cardinal_direction': 'north' });
        for (const i of order) at(c, PLACES[i], 0);
      },
      at: Object.fromEntries([0, 1, 2, 3].map((k) => [6 + phase + 20 * k, (c) => c.put([0, 1, 0], 0, 'stone', 1)])),
      containers: { a: PLACES[0], b: PLACES[1], chest: [0, 1, 0] },
    };
// One under and one pushing in from the side: a hopper that is filled from above and from beside in one tick.
scenarios['filled from above and from the side'] = {
  ticks: 60,
  build: (c) => (at(c, [0, 0, 0], 0), c.set([0, 1, 0], 'chest'), at(c, [1, 0, 0], 4)),
  at: { 4: (c) => (c.put([0, 1, 0], 0, 'stone', 4), c.put([1, 0, 0], 0, 'dirt', 4)) },
  containers: { hopper: [0, 0, 0], above: [0, 1, 0], side: [1, 0, 0] },
};
scenarios['an item on it and a chest beside'] = {
  ticks: 60,
  build: (c) => (at(c, [0, 0, 0], 0), at(c, [1, 0, 0], 4)),
  at: { 4: (c) => (c.drop([0, 1, 0], 'dirt', 12), c.put([1, 0, 0], 0, 'stone', 4)) },
  containers: { hopper: [0, 0, 0], side: [1, 0, 0] },
  entities: [[-1, 0, -1], [2, 3, 1]],
};
// Locked: power comes `t` ticks after a hand-over, and goes again.
for (let t = 0; t < 10; t++)
  scenarios[`locked ${t} ticks after the start`] = {
    ticks: 90,
    build: (c) => (c.set([0, 0, 0], 'chest'), at(c, [0, 1, 0], 0)),
    at: { 4: (c) => c.put([0, 1, 0], 0, 'stone', 8), [20 + t]: (c) => c.set([1, 1, 0], 'redstone_block'), [60 + t]: (c) => c.set([1, 1, 0], 'glass') },
    containers: { hopper: [0, 1, 0], below: [0, 0, 0] },
    blocks: { hopper: [0, 1, 0] },
    states: ['toggle_bit'],
  };
// Order of slots, both ways, and what cannot be stacked.
scenarios['slots'] = {
  ticks: 90,
  build: (c) => (c.set([0, 0, 0], 'chest'), at(c, [0, 1, 0], 0), c.set([0, 2, 0], 'chest')),
  at: {
    4(c) {
      ['stone', 'dirt', 'iron_sword', 'sand'].forEach((item, i) => c.put([0, 2, 0], 3 + 2 * i, item, item === 'iron_sword' ? 1 : 2));
      c.put([0, 0, 0], 5, 'dirt', 63);
      c.put([0, 0, 0], 0, 'dirt', 64);
    },
  },
  containers: { above: [0, 2, 0], hopper: [0, 1, 0], below: [0, 0, 0] },
};
// Where it pushes to when its target is full, and what a full hopper still pulls.
scenarios['target full'] = {
  ticks: 60,
  build: (c) => (c.set([0, 0, 0], 'dropper', { facing_direction: 1 }), at(c, [0, 1, 0], 0), c.set([0, 2, 0], 'chest')),
  at: { 4: (c) => { for (let i = 0; i < 9; i++) c.put([0, 0, 0], i, 'stone', 64); for (let i = 0; i < 5; i++) c.put([0, 1, 0], i, 'dirt', i === 4 ? 62 : 64); c.put([0, 2, 0], 0, 'dirt', 5); } },
  containers: { above: [0, 2, 0], hopper: [0, 1, 0], below: [0, 0, 0] },
};
// What a hopper fills and empties besides chests.
const FED = { furnace: 'raw_iron', blast_furnace: 'raw_iron', smoker: 'beef', brewing_stand: 'nether_wart', composter: 'wheat_seeds', undyed_shulker_box: 'stone',
  trapped_chest: 'stone', barrel: 'stone', dispenser: 'stone', dropper: 'stone', crafter: 'stone', jukebox: 'music_disc_13', decorated_pot: 'stone', chiseled_bookshelf: 'book', lectern: 'writable_book', ender_chest: 'stone', beehive: 'stone' };
for (const [block, item] of Object.entries(FED))
  for (const side of [false, true])
    scenarios[`into ${block} ${side ? 'from the side' : 'from above'}`] = {
      ticks: 40,
      build(c) {
        c.set([0, 0, 0], block);
        side ? at(c, [1, 0, 0], 4) : at(c, [0, 1, 0], 0);
      },
      at: { 4: (c) => c.put(side ? [1, 0, 0] : [0, 1, 0], 0, item, item === 'music_disc_13' || item === 'writable_book' ? 1 : 3) },
      containers: { hopper: side ? [1, 0, 0] : [0, 1, 0], target: [0, 0, 0] },
      blocks: { target: [0, 0, 0] },
    };
// Hopper minecarts and chest minecarts over and under hoppers.
const rails = (c, y) => c.set([0, y, 0], 'rail');
scenarios['chest minecart over a hopper'] = {
  ticks: 60, holds: true, entities: [[0, 0, 0], [0, 3, 0]],
  build: (c) => (c.set([0, 0, 0], 'chest'), at(c, [0, 1, 0], 0), rails(c, 2), c.summon('chest_minecart', [0, 2, 0])),
  at: { 4: (c) => c.entities()[0]?.getComponent('minecraft:inventory').container.setItem(0, c.item('stone', 4)) },
  containers: { hopper: [0, 1, 0], below: [0, 0, 0] },
};
scenarios['hopper minecart under a chest, over a hopper'] = {
  ticks: 60, holds: true, entities: [[0, 0, 0], [0, 3, 0]],
  build: (c) => (at(c, [0, 0, 0], 0), rails(c, 1), c.set([0, 2, 0], 'chest'), c.summon('hopper_minecart', [0, 1, 0])),
  at: { 4: (c) => c.put([0, 2, 0], 0, 'stone', 6) },
  containers: { chest: [0, 2, 0], hopper: [0, 0, 0] },
};
