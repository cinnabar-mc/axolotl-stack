// Camels: the path of a ridden camel that jumps with the key held 1 to 40 ticks, standing and walking; one that is asked to dash
// every 12 ticks. A horse that jumps with each hold. (`minecraft:start_sitting` does not seat a camel, a goal of its own does.)
const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, -4.5, -90, 0]], spacing: 60, columns: 1, first: [8, 8], settle: 40, areas: [] };
export const scenarios = {};
const LENGTH = 140;
const place = (c, n = 3) => (e) => {
  const { x, y, z } = e.location;
  const v = e.getVelocity();
  const at = (value) => Math.round(value * 10 ** n) / 10 ** n;
  return [at(x - c.origin.x), at(y - c.origin.y), at(z - c.origin.z), at(v.x), at(v.y), at(v.z)];
};
const start = (c) => {
  c.run('kill @e[type=camel]', false);
  c.run('kill @e[type=horse]', false);
  c.run(`tp ${P} ${c.text([0, 0, -3])} -90 0`);
};
const find = (c, kind = 'camel') => (c.camel = c.dimension.getEntities({ type: `minecraft:${kind}`, location: c.at([0, 0, 0]), maxDistance: 6 })[0]);
const mount = (c) => c.note('rides', c.camel.getComponent('minecraft:rideable').addRider(c.player(P)));
const leave = (c) => (c.order(P, 'move 0 0'), c.camel.getComponent('minecraft:rideable').ejectRiders());
const camel = {
  0: start,
  10: (c) => c.run(`summon camel ${c.text([0, 0, 0])} -90 0 minecraft:spawn_adult`),
  12: (c) => (find(c), c.camel.triggerEvent('minecraft:camel_saddled')),
};
let shift = 0;
const add = (name, ticks, scene) => {
  scenarios[name] = { origin: [8, -60, 8], shift, ticks: ticks - 5, ...scene };
  shift += ticks;
};
const see = (from) => (c, t) => void (t >= from && c.camel?.isValid && c.change('camel', place(c)(c.camel)));
for (const [held, walking] of [[1], [2], [5], [8], [9], [10], [11], [14], [20], [40], [10, true], [20, true]])
  add(`jump ${held}${walking ? ' walking' : ''}`, LENGTH, {
    at: {
      ...camel,
      20: mount,
      25: (c) => c.order(P, 'look -90 0'),
      30: (c) => walking && c.order(P, 'move 1 0'),
      50: (c) => (c.mark(`jump ${held}`), c.order(P, `jump ${held}`)),
      130: leave,
    },
    each: see(45),
  });
const again = {};
for (let t = 50; t < 230; t += 12) again[t] = (c) => (c.mark('jump 10'), c.order(P, 'jump 10'));
add('dashes again', 260, { at: { ...camel, 20: mount, 25: (c) => c.order(P, 'look -90 0'), ...again, 250: leave }, each: see(45) });
const HOLDS = [10, 1, 2, 5, 8, 9, 10, 11, 14, 20, 40, 10];
const jumps = {};
HOLDS.forEach((held, n) => (jumps[60 + 90 * n] = (c) => (c.mark(`jump ${held}`), c.order(P, `jump ${held}`))));
add('horse', 60 + 90 * HOLDS.length + 10, {
  at: {
    0: start,
    10: (c) => c.run(`summon horse ${c.text([0, 0, 0])} -90 0 minecraft:spawn_adult`),
    12: (c) => (find(c, 'horse'), c.camel.triggerEvent('minecraft:on_tame')),
    14: (c) => (c.camel.getComponent('minecraft:inventory'), c.run('replaceitem entity @e[type=horse] slot.saddle 0 saddle')),
    20: mount,
    25: (c) => c.order(P, 'look -90 0'),
    [60 + 90 * HOLDS.length]: leave,
  },
  each: see(55),
});
Object.assign(scenarios.horse.at, jumps);
