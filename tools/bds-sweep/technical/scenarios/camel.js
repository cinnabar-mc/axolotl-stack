// Camels: the path of a ridden camel that jumps with the key held 2, 10 and 20 ticks, standing and walking; and a
// sitting camel that is mounted.
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, -4.5, -90, 0]], spacing: 60, columns: 1, first: [8, 8], settle: 40, areas: [] };
export const scenarios = {};
const LENGTH = 200;
const place = (c, n = 3) => (e) => {
  const { x, y, z } = e.location;
  const v = e.getVelocity();
  const at = (value) => Math.round(value * 10 ** n) / 10 ** n;
  return [at(x - c.origin.x), at(y - c.origin.y), at(z - c.origin.z), at(v.x), at(v.y), at(v.z)];
};
const jumps = [];
for (const walking of [false, true]) for (const held of [2, 10, 20]) jumps.push([held, walking]);
const start = (c) => {
  c.run('kill @e[type=camel]', false);
  c.run(`tp ${P} ${c.text([0, 0, -3])} -90 0`);
};
const find = (c) => (c.camel = c.dimension.getEntities({ type: 'minecraft:camel', location: c.at([0, 0, 0]), maxDistance: 6 })[0]);
jumps.forEach(([held, walking], i) => {
  scenarios[`jump ${held}${walking ? ' walking' : ''}`] = {
    origin: [8, -60, 8],
    shift: i * LENGTH,
    ticks: LENGTH - 5,
    at: {
      0: start,
      10: (c) => c.run(`summon camel ${c.text([0, 0, 0])} -90 0 minecraft:spawn_adult`),
      12: (c) => (find(c), c.camel.triggerEvent('minecraft:camel_saddled')),
      20: (c) => c.note('rides', c.camel.getComponent('minecraft:rideable').addRider(c.player(P))),
      30: (c) => c.order(P, 'look -90 0'),
      40: (c) => walking && c.order(P, 'move 1 0'),
      80: (c) => (c.mark(`jump ${held}`), c.order(P, `jump ${held}`)),
      170: (c) => (c.order(P, 'move 0 0'), c.camel.getComponent('minecraft:rideable').ejectRiders()),
    },
    each(c, t) {
      if (t >= 75 && c.camel?.isValid) c.change('camel', place(c)(c.camel));
    },
  };
});
scenarios['sits, then is mounted'] = {
  origin: [8, -60, 8],
  shift: jumps.length * LENGTH,
  ticks: 320,
  at: {
    0: start,
    10: (c) => c.run(`summon camel ${c.text([0, 0, 0])} -90 0 minecraft:spawn_adult`),
    12: (c) => (find(c), c.camel.triggerEvent('minecraft:camel_saddled')),
    30: (c) => (c.mark('sits'), c.camel.triggerEvent('minecraft:start_sitting')),
    130: (c) => (c.mark('mounted'), c.note('rides', c.camel.getComponent('minecraft:rideable').addRider(c.player(P)))),
    180: (c) => (c.mark('moves'), c.order(P, 'move 1 0')),
    300: (c) => c.order(P, 'move 0 0'),
  },
  each(c, t) {
    if (t < 25 || !c.camel?.isValid) return;
    c.change('camel', place(c)(c.camel));
    const rider = c.player(P);
    if (t > 130) c.change('rider over it', Math.round((rider.location.y - c.camel.location.y) * 1e3) / 1e3);
  },
};
