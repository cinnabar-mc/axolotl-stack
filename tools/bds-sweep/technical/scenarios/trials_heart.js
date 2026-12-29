// B3: creaking hearts: which logs root one, when it wakes and sleeps, when and where it calls a creaking and how near a player must be.
import { world } from '@minecraft/server';
import { PLAYERS, RULES, SPOTS, attempt, options as four, place, r, stand, sweep, vec } from './trials.js';

export const options = { ...four, time: 'noon', rules: [...RULES, 'domobspawning false'] };
const LOG = 'pale_oak_log';
const AXES = { x: [1, 0, 0], y: [0, 1, 0], z: [0, 0, 1] };
// Hearts out of reach of every player: axis of the heart, the block on either end and its axis.
const ROOTS = [
  [['y', LOG, 'y', LOG, 'y'], ['y', LOG, 'y', 'air', 'y'], ['x', LOG, 'x', LOG, 'x']],
  [['y', 'stripped_pale_oak_log', 'y', LOG, 'y'], ['y', LOG, 'x', LOG, 'x'], ['z', LOG, 'z', LOG, 'z']],
  [['y', 'pale_oak_wood', 'y', 'pale_oak_wood', 'y'], ['y', 'oak_log', 'y', 'oak_log', 'y'], ['y', 'stripped_pale_oak_wood', 'y', LOG, 'y']],
  [['y', LOG, 'y', LOG, 'x'], ['y', 'creaking_heart', 'y', LOG, 'y'], ['x', LOG, 'y', LOG, 'y']],
];
const spot = (n) => [44 + 4 * n, 3, 0];
const beside = (at, axis, side) => at.map((v, k) => v + side * AXES[axis][k]);
const root = (c, at, axis, one, a, two, b) => {
  for (const [side, name, along] of [[-1, one, a], [1, two, b]]) if (name !== 'air') c.set(beside(at, axis, side), name, { pillar_axis: along });
  c.set(at, 'creaking_heart', { pillar_axis: axis });
};
const kinds = (c, type = 'creaking', far = 60) => c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: far, type: `minecraft:${type}` });
// The player's distance from the heart, by phase: near for the calls, then ever farther.
const HEART = [0, 3, 0];
const FARS = [8, 24, 30, 31, 31.5, 32, 32.5, 33, 34, 36, 40];
const [WAKE, CALLS, RANGE, SLEEP] = [100, 360, 1900, 1900 + 11 * 100];
const END = SLEEP + 260;
export const scenarios = {};
PLAYERS.forEach((player, i) => {
  scenarios[`heart ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    ticks: END,
    build(c) {
      sweep(c);
      // It stands on a trunk; every other one three blocks higher over the ground.
      c.high = i % 2 ? 3 : 0;
      stand(c, player, [0.5, 0, -7.5]);
      c.heart = [0, 3 + c.high, 0];
      for (let y = 0; y < 6 + c.high; y++) if (y !== 3 + c.high) c.set([0, y, 0], LOG, { pillar_axis: 'y' });
      c.set(c.heart, 'creaking_heart', { pillar_axis: 'y' });
    },
    each(c, t) {
      if (t === 2) ROOTS[i].forEach((how, n) => root(c, spot(n), ...how));
      if (t % 10 === 0) c.dimension.getEntities({ location: c.at([0, 0, 0]), maxDistance: 70, excludeTypes: ['minecraft:player', 'minecraft:creaking'] }).forEach((e) => e.remove());
      if (i === 0) {
        if (t === WAKE) c.run('time set 12540', false), c.run('gamerule dodaylightcycle true', false);
        if (t === WAKE + 230) c.run('gamerule dodaylightcycle false', false), c.run('time set 18000', false);
        if (t === CALLS) c.run('gamerule domobspawning true', false);
        if (t === SLEEP) c.run('time set 23340', false), c.run('gamerule dodaylightcycle true', false);
      }
      const state = (at) => attempt(() => c.block(at).permutation.getState('creaking_heart_state')) ?? 'none';
      const clock = world.getTimeOfDay();
      const now = [state(c.heart), ...ROOTS[i].map((_, n) => state(spot(n)))];
      if (JSON.stringify(now) !== c.states) c.note('states', { clock, states: now });
      c.states = JSON.stringify(now);
      const middle = c.at(c.heart);
      const mine = kinds(c).filter((e) => e.location.x - c.origin.x < 60);
      for (const e of mine) {
        if (c.known?.has(e.id)) continue;
        (c.known ??= new Set()).add(e.id);
        c.since = t;
        c.note('called', { clock, at: vec(e.location, middle), yaw: r(e.getRotation().y, 1), state: e.getProperty('minecraft:creaking_state'), player: r(Math.hypot(...vec(c.player(player).location, middle)), 100) });
      }
      const gone = [...(c.known ?? [])].length;
      if (mine.length !== c.count) c.note('creakings', [clock, mine.length, gone]);
      c.count = mine.length;
      // It is taken away some ticks after it came (never the same number), and the next one is waited for.
      if (t > CALLS && t < SLEEP - 100 && mine.length && t - c.since >= 5 + ((c.known.size * 7 + i) % 23)) {
        mine.forEach((e) => e.remove());
        c.note('taken', t);
      }
      if (t === RANGE - 40) mine.forEach((e) => e.remove());
      if (t >= RANGE && t < SLEEP) {
        const k = (t - RANGE) % 100;
        const far = FARS[Math.floor((t - RANGE) / 100)];
        // From the middle of the heart to its feet.
        if (k === 0) {
          place(c, player, [0.5, 0, 0.5 - Math.sqrt(far ** 2 - (c.heart[1] + 0.5) ** 2)]);
          c.note('stands', far);
          mine.forEach((e) => e.remove());
        }
        if (k > 2 && k < 8) mine.forEach((e) => e.remove());
      }
      if (t === SLEEP - 100) place(c, player, [0.5, 0, -7.5]);
      if (t >= SLEEP) for (const e of mine) c.change('last one', [e.getProperty('minecraft:creaking_state'), clock]);
      if (t % 200 === 0 && i === 0) c.mark(`t${t}`);
    },
  };
});
