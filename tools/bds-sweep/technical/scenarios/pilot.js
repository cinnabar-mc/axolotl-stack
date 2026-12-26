// Whether the probe itself works: a hopper under a chest, a lamp switched on, a falling item.
export const options = {};
export const scenarios = {
  hopper: {
    ticks: 40,
    build(c) {
      c.set([0, 0, 0], 'chest');
      c.set([0, 1, 0], 'hopper', { facing_direction: 0 });
      c.put([0, 1, 0], 0, 'stone', 3);
    },
    containers: { chest: [0, 0, 0], hopper: [0, 1, 0] },
  },
  lamp: {
    ticks: 12,
    build(c) {
      c.set([1, 0, 0], 'redstone_lamp');
    },
    at: { 2: (c) => c.set([0, 0, 0], 'redstone_block') },
    blocks: { lamp: [1, 0, 0] },
    power: { lamp: [1, 0, 0] },
  },
  item: {
    ticks: 20,
    at: { 0: (c) => c.drop([0, 3, 0], 'stone', 2) },
    entities: [[-2, 0, -2], [2, 5, 2]],
  },
};
