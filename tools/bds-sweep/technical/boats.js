// What the boat groups share: a course of one surface, a boat on it with the scripted client at its paddles, and
// the boat's place, speed and yaw on BDS every tick.
export const RIDER = 'BDSSweep';
export const WATCHER = 'BDSWatch';
export const SURFACES = {
  water: (c) => (c.fill([-4, -2, -3], [66, -1, 3], 'glass'), c.fill([-3, -2, -2], [65, -1, 2], 'water')),
  land: (c) => c.fill([-4, -1, -3], [66, -1, 3], 'grass_block'),
  stone: (c) => c.fill([-4, -1, -3], [66, -1, 3], 'stone'),
  ice: (c) => c.fill([-4, -1, -3], [66, -1, 3], 'ice'),
  packed_ice: (c) => c.fill([-4, -1, -3], [66, -1, 3], 'packed_ice'),
  blue_ice: (c) => c.fill([-4, -1, -3], [66, -1, 3], 'blue_ice'),
};
const PADDLES = { both: 'paddlingleft,paddlingright', left: 'paddlingleft', right: 'paddlingright', none: 'none' };
// Hold the keys of a rower: forward, and the paddles.
export const row = (c, forward, paddles) => {
  c.order(RIDER, `move ${forward} 0`);
  c.order(RIDER, `held-flags ${PADDLES[paddles]}`);
};
const place = (c, e, digits = 5) => {
  const n = (v) => Math.round(v * 10 ** digits) / 10 ** digits;
  const { x, y, z } = e.location;
  const v = e.getVelocity();
  return [n(x - c.origin.x), n(y - c.origin.y), n(z - c.origin.z), n(v.x), n(v.y), n(v.z)];
};
// Trials one after the other: `acts` by tick, from the boat's 30th on (it lies still by then).
export const trials = (list, { yaw = 0, start = [0, 0, 0] } = {}) => {
  const scenarios = {};
  let shift = 0;
  list.forEach(({ name, surface, acts, ticks, first = start, facing = yaw }, i) => {
    const at = {
      0(c) {
        c.run('kill @e[type=boat]', false);
        c.run(`tp ${RIDER} ${c.text([-2, 1, 0])}`);
        c.run(`tp ${WATCHER} ${c.text([20, 6, 6])}`);
        row(c, 0, 'none');
        c.order(RIDER, 'ride server 0 0 0');
        c.order(RIDER, `ride yaw ${facing * 1000} 0`);
      },
      10: (c) => c.run(`summon boat ${c.text([first[0], first[1] + (surface === 'water' ? 0 : 0), first[2]])} ${facing} 0`),
      12(c) {
        [c.boat] = c.dimension.getEntities({ type: 'minecraft:boat' });
      },
      30: (c) => (c.mark(name), c.note('sits', c.boat.getComponent('minecraft:rideable').addRider(c.player(RIDER)))),
    };
    for (const [t, act] of Object.entries(acts)) at[40 + Number(t)] = act;
    scenarios[name] = {
      origin: [8, -60, 8 + 12 * Object.keys(SURFACES).indexOf(surface)],
      unloaded: true,
      shift,
      ticks: 40 + ticks,
      build: (c) => list.findIndex((other) => other.surface === surface) === i && SURFACES[surface](c),
      at,
      each(c, t) {
        if (t < 28 || !c.boat?.isValid) return;
        c.change('boat', place(c, c.boat));
        c.change('yaw', Math.round(c.boat.getRotation().y * 1e3) / 1e3);
        c.change('rider', Math.round((c.player(RIDER).location.y - c.boat.location.y) * 1e4) / 1e4);
      },
    };
    shift += 42 + ticks;
  });
  return scenarios;
};
