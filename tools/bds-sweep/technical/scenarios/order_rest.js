// L1, the rest (docs/research/block-work-order.md): who goes first of two works of one chunk that fall due in one tick.
// Every scene sets one work to a known tick and walks the other past it, a tick a scene: where the outcome turns from
// one to the other they met. Four repeats each in chunks of their own: an outcome that differs among them is chance.
//   coral, sand    scheduled ticks among themselves: water against live coral, water against sand
//   fire           the ticks its age changes in, and fire against water that flows into its block
//   jukebox        a record that ends, against the hopper below and the comparator beside
//   shared         a hopper that empties a chest, against the piston that carries the chest off: one order or two
// Campfires need a player's hand: order_campfire.js. Written and not tried on BDS.
export const options = { spacing: 16, columns: 10, settle: 30, rules: ['dofiretick true'] };
export const scenarios = {};
const add = (name, scenario) => {
  for (let n = 0; n < 4; n++) scenarios[`${name}, ${n}`] = scenario();
};
const at = (...events) => {
  const by = {};
  for (const [t, act] of events) {
    const before = by[t];
    by[t] = before ? (c) => (before(c), act(c)) : act;
  }
  return by;
};
// Still water at [0, 0, 0] in glass, with a way to the east. Woken, it flows into [1, 0, 0] five ticks later (`order_ticks`).
const basin = (c) => {
  c.fill([-1, -1, -1], [3, 1, 1], 'glass');
  c.set([0, 0, 0], 'water');
};
const wake = (c) => c.set([0, 1, 0], 'stone');

// Coral set in tick 10 dies 45 ticks later unless water touches it then; the water comes beside it about that tick.
for (let shift = -3; shift <= 3; shift++)
  add(`coral, water let out ${50 + shift}`, () => ({
    ticks: 80,
    states: ['liquid_depth'],
    build: basin,
    at: at([10, (c) => c.set([2, 0, 0], 'tube_coral_block')], [50 + shift, (c) => c.set([1, 0, 0], 'air')]),
    blocks: { coral: [2, 0, 0], cell: [1, 0, 0] },
  }));
// Sand in the water's way loses its ground in tick 20. When the water looks first it finds sand and flows ticks later.
for (let shift = 0; shift <= 8; shift++)
  add(`sand, water woken ${12 + shift}`, () => ({
    ticks: 50,
    states: ['liquid_depth'],
    build(c) {
      basin(c);
      c.fill([0, -3, -1], [2, -2, 1], 'glass');
      c.set([1, -2, 0], 'air');
      c.set([1, -1, 0], 'stone');
      c.set([1, 0, 0], 'sand');
    },
    at: at([20, (c) => c.set([1, -1, 0], 'air')], [12 + shift, wake]),
    blocks: { cell: [1, 0, 0], ground: [1, -1, 0], below: [1, -2, 0] },
    entities: [[1, -2, 0], [1, 1, 0]],
  }));
add('fire alone', () => ({
  ticks: 400,
  build: (c) => c.set([4, -1, 0], 'netherrack'),
  at: at([10, (c) => (c.set([0, 0, 0], 'fire'), c.set([4, 0, 0], 'fire'))]),
  blocks: { grass: [0, 0, 0], netherrack: [4, 0, 0] },
}));
for (let shift = 0; shift < 10; shift++)
  add(`fire, water woken ${30 + shift}`, () => ({
    ticks: 90,
    build(c) {
      basin(c);
      c.set([1, -1, 0], 'grass_block');
      c.set([1, 0, 0], 'stone');
    },
    at: at([9, (c) => c.set([1, 0, 0], 'fire')], [30 + shift, wake]),
    blocks: { cell: [1, 0, 0] },
  }));
// "11" runs for 71 seconds. A hopper pulls a record only once it is over, a comparator reads 11 while it is in.
for (const start of [10, 11])
  add(`jukebox, started ${start}`, () => ({
    ticks: 1700,
    build(c) {
      c.set([0, 0, 0], 'hopper', { facing_direction: 0 });
      c.set([0, 1, 0], 'jukebox');
      c.set([1, 0, 0], 'stone');
      c.set([1, 1, 0], 'unpowered_comparator', { 'minecraft:cardinal_direction': 'west' });
      c.set([2, 1, 0], 'redstone_lamp');
    },
    at: at([start, (c) => c.set([0, 2, 0], 'hopper', { facing_direction: 0 })], [start + 2, (c) => c.put([0, 2, 0], 0, 'music_disc_11', 1)]),
    blocks: { comparator: [1, 1, 0], lamp: [2, 1, 0] },
    containers: { above: [0, 2, 0], hopper: [0, 0, 0] },
  }));
// A chest over a hopper gets one item about the tick in which the piston beside it starts (one tick after its circuit
// update). The hopper has the item when its turn came first, else it rides off with the chest. Sixteen of each phase.
for (let item = 19; item <= 24; item++)
  for (let k = 0; k < 4; k++)
    add(`shared, item ${item}, ${k}`, () => ({
      ticks: 60,
      build(c) {
        c.set([0, 0, 0], 'hopper', { facing_direction: 0 });
        c.set([0, 1, 0], 'chest', { 'minecraft:cardinal_direction': 'north' });
        c.set([-1, 1, 0], 'piston', { facing_direction: 5 });
      },
      at: at([20, (c) => c.set([-1, 2, 0], 'redstone_block')], [item, (c) => c.container([0, 1, 0]) && c.put([0, 1, 0], 0, 'stone', 1)]),
      blocks: { from: [0, 1, 0], to: [1, 1, 0] },
      containers: { hopper: [0, 0, 0], chest: [1, 1, 0] },
    }));
