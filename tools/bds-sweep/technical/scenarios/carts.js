// V2: empty and ridden minecarts, tick by tick, over powered, unpowered and detector rails, slopes, curves and off the
// end of the rail. Rail directions: 0 north-south, 1 east-west, 2 to 5 rising east, west, north, south, 6 to 9 curves
// (south-east, south-west, north-west, north-east).
export const options = { spacing: [], settle: 30, areas: [[0, 0, 143, 159]] };
export const scenarios = {};
const EAST = 'rail ["rail_direction"=1]';
let row = 0;
const track = (name, build, { rider, ticks = 200, push, start = [1, 0, 0] } = {}) => {
  scenarios[`${name}${rider ? `, ${rider} in it` : ''}`] = {
    origin: [8, -60, 4 + 6 * row++],
    ticks,
    build(c) {
      c.fill([0, 0, 0], [0, 0, 0], 'stone');
      build(c);
    },
    at: {
      0(c) {
        c.summon('minecart', start);
        c.cart = c.entities([[start[0], start[1], start[2]], [start[0], start[1] + 1, start[2]]]).find((e) => e.typeId === 'minecraft:minecart');
        if (rider) c.cart.getComponent('minecraft:rideable').addRider(c.dimension.spawnEntity(`minecraft:${rider}`, c.cart.location));
      },
      10: (c) => push && c.cart.applyImpulse({ x: push, y: 0, z: 0 }),
    },
    each(c) {
      if (!c.cart?.isValid) return c.change('cart', null);
      const n = (v) => Math.round(v * 1e5) / 1e5;
      const { x, y, z } = c.cart.location;
      const v = c.cart.getVelocity();
      c.change('cart', [n(x - c.origin.x), n(y - c.origin.y), n(z - c.origin.z), n(v.x), n(v.y), n(v.z)]);
      c.change('yaw', Math.round(c.cart.getRotation().y * 10) / 10);
    },
  };
};
const powered = (c, xs, y = 0, direction = 1) => xs.forEach((x) => {
  c.set([x, y - 1, 0], 'redstone_block');
  c.set([x, y, 0], 'golden_rail', { rail_direction: direction, rail_data_bit: true });
});
const flat = (c, from, to, y = 0) => c.fill([from, y, 0], [to, y, 0], EAST);
const base = (c, from, to, y) => c.fill([from, 0, 0], [to, y - 1, 0], 'stone');

for (const rider of [undefined, 'pig', 'zombie']) {
  track('one powered rail, then flat', (c) => (flat(c, 1, 60), powered(c, [1])), { rider });
  track('six powered rails, then flat', (c) => (flat(c, 1, 120), powered(c, [1, 2, 3, 4, 5, 6])), { rider, ticks: 400 });
  track('powered all the way', (c) => powered(c, [...Array(50)].map((_, i) => i + 1)), { rider, ticks: 160 });
  track('unpowered golden rails brake', (c) => (flat(c, 1, 60), powered(c, [1, 2, 3, 4]), c.fill([12, 0, 0], [16, 0, 0], 'golden_rail ["rail_direction"=1]')), { rider });
  track('up five and down again', (c) => {
    flat(c, 1, 50);
    powered(c, [1, 2, 3, 4, 5, 6]);
    for (let i = 0; i < 5; i++) (base(c, 12 + i, 12 + i, i || 1), c.set([12 + i, i, 0], 'rail', { rail_direction: 2 }));
    c.fill([17, 0, 0], [20, 4, 0], 'stone');
    flat(c, 17, 20, 5);
    for (let i = 0; i < 5; i++) (4 - i && base(c, 21 + i, 21 + i, 4 - i), c.set([21 + i, 4 - i, 0], 'rail', { rail_direction: 3 }));
  }, { rider });
}
track('down a long slope from rest', (c) => {
  c.set([1, 11, 0], 'stone');
  c.set([1, 12, 0], 'rail', { rail_direction: 1 });
  for (let i = 0; i < 12; i++) (11 - i && base(c, 2 + i, 2 + i, 11 - i), c.set([2 + i, 11 - i, 0], 'rail', { rail_direction: 3 }));
  flat(c, 14, 70);
}, { start: [4, 9, 0], ticks: 300 });
track('detector rails', (c) => (flat(c, 1, 60), powered(c, [1, 2]), c.fill([8, 0, 0], [10, 0, 0], 'detector_rail ["rail_direction"=1]')));
track('round a curve', (c) => {
  flat(c, 1, 8);
  powered(c, [1, 2, 3]);
  c.set([9, 0, 0], 'rail', { rail_direction: 7 });
  c.fill([9, 0, 1], [9, 0, 4], 'rail ["rail_direction"=0]');
});
track('off the end onto grass', (c) => (flat(c, 1, 8), powered(c, [1, 2, 3])));
track('off the end over an edge', (c) => (c.fill([0, 0, 0], [8, 3, 0], 'stone'), c.set([0, 4, 0], 'stone'), flat(c, 1, 8, 4), powered(c, [1, 2, 3], 4)), { start: [1, 4, 0] });
track('into a stone', (c) => (flat(c, 1, 12), powered(c, [1, 2, 3]), c.set([13, 0, 0], 'stone')));
track('a push of 0.5 on flat rail', (c) => flat(c, 1, 60), { push: 0.5, start: [2, 0, 0] });
// Speed over the cap, and against a powered rail.
track('a push of 1.5 on flat rail', (c) => flat(c, 1, 60), { push: 1.5, start: [2, 0, 0] });
track('a push of 0.1 west onto powered rails', (c) => (flat(c, 1, 30), powered(c, [2, 3, 4, 5])), { push: -0.1, start: [8, 0, 0] });
track('a push of 0.5 on grass', () => {}, { push: 0.5, start: [2, 0, 0] });
