// M9: goats, rabbits, foxes, pandas, sniffers, armadillos and cats without a player. Each scene in a walled pen of its own, 14 by 14, side by side.
import { hold } from './actors.js';
import { items, loot, n, pens, put, step, tell, way } from './pens.js';

export const options = { spacing: 16, columns: 28, settle: 20, first: [8, 8], time: 'noon', rules: ['mobgriefing true', 'domobloot true', 'naturalregeneration false'] };
export const scenarios = {};
const add = pens(scenarios);

// A goat and a cow that is put back all the time. `ram` [ticks since it stood, blocks run, longest step]; the cow's push is its speed the tick after.
// With a wall the cow is taken aside as soon as the goat runs, so that it runs on into the wall behind.
const WALLS = ['stone', 'oak_log', 'packed_ice', 'coal_ore', 'iron_ore', 'copper_ore', 'emerald_ore', 'oak_planks', 'dirt', 'cobblestone'];
const ram = (name, { wall, between, screams = true }) =>
  add(name, 1200, {
    build: (c) => wall && c.fill([5, 0, -7], [6, 2, 6], wall),
    act: {
      2(c) {
        c.one = put(c, 'goat', 'goat', [-5.5, 0, 0.5], { event: screams ? 'minecraft:born_screamer' : undefined });
        c.cow = put(c, 'cow', 'cow', [4.2, 0, 0.5], { still: true });
        c.cow.addEffect('health_boost', 20000, { amplifier: 100, showParticles: false });
        c.cow.getComponent('minecraft:health').resetToMaxValue();
        if (between) c.pig = put(c, 'pig', 'pig', [0.5, 0, 0.5], { still: true });
      },
    },
    each(c, t) {
      if (!c.one.isValid) return c.change('gone', true);
      const { at, flat, up } = step(c, c.one);
      const pushed = c.cow.getVelocity();
      const push = Math.hypot(pushed.x, pushed.z);
      if (push > 0.3) c.note('push', [n(push), n(pushed.y)]);
      if (flat > 0.4) {
        c.run_ ??= { t, far: 0, most: 0 };
        c.run_.far += flat;
        c.run_.most = Math.max(c.run_.most, flat);
      } else if (c.run_) {
        c.note('ram', [t - c.run_.t, n(c.run_.far), n(c.run_.most), n(at.x - c.origin.x), n(at.z - c.origin.z)]);
        c.run_ = undefined;
      }
      if (up > 0.3) c.note('up', n(up));
      if (wall && c.run_) c.aside = t + 30;
      hold(c, c.cow, t < (c.aside ?? 0) ? { x: 4.2, y: 0, z: 6.2 } : { x: 4.2, y: 0, z: 0.5 });
      if (c.pig) hold(c, c.pig, { x: 0.5, y: 0, z: 0.5 });
      loot(c);
    },
  });
for (const copy of [1, 2, 3]) ram(`goat rams a cow ${copy}`, {});
for (const copy of [1, 2]) ram(`plain goat rams a cow ${copy}`, { screams: false });
for (const copy of [1, 2]) ram(`goat rams past a pig ${copy}`, { between: true });
for (const wall of WALLS) ram(`goat rams into ${wall}`, { wall });

// Pillars of one to four blocks to jump onto: `jump` [first step up, first step aside, ticks, rise, blocks aside].
for (let copy = 1; copy <= 8; copy++)
  add(`goat jumps ${copy}`, 1800, {
    lid: undefined,
    high: 19,
    build(c) {
      for (let i = 0; i < 9; i++) c.fill([-6 + 5 * (i % 3), 0, -6 + 5 * Math.floor(i / 3)], [-5 + 5 * (i % 3), (i + copy) % 4, -5 + 5 * Math.floor(i / 3)], 'stone');
    },
    act: { 2: (c) => (c.one = put(c, 'goat', 'goat', [-1.5, 0, -1.5])) },
    each(c, t) {
      if (!c.one.isValid) return c.change('gone', true);
      const { at, flat, up } = step(c, c.one);
      const ground = c.one.isOnGround;
      if (c.jump) {
        c.jump.top = Math.max(c.jump.top, at.y);
        if (ground || t - c.jump.t > 60) {
          c.note('jump', [c.jump.up, c.jump.flat, t - c.jump.t, n(c.jump.top - c.jump.from.y), n(at.y - c.jump.from.y), n(Math.hypot(at.x - c.jump.from.x, at.z - c.jump.from.z))]);
          c.jump = undefined;
        }
      } else if (!ground && up > 0.45) c.jump = { t, up: n(up), flat: n(flat), from: { ...at, y: at.y - up }, top: at.y };
    },
  });

// `hop` [ticks on the ground before it, first step up, ticks in the air, rise, blocks aside].
const hops = (c, t) => {
  if (!c.one.isValid) return c.change('gone', true);
  const { at, flat, up } = step(c, c.one);
  const ground = c.one.isOnGround;
  if (c.hop) {
    c.hop.top = Math.max(c.hop.top, at.y);
    if (ground) {
      c.note('hop', [c.hop.t - (c.landed ?? c.hop.t), c.hop.up, t - c.hop.t, n(c.hop.top - c.hop.from.y), n(Math.hypot(at.x - c.hop.from.x, at.z - c.hop.from.z))]);
      c.hop = undefined;
      c.landed = t;
    }
  } else if (!ground && up > 0.05) c.hop = { t, up: n(up), from: { x: at.x, y: at.y - up, z: at.z }, top: at.y, flat };
};
for (let copy = 1; copy <= 6; copy++) add(`rabbit alone ${copy}`, 1200, { act: { 2: (c) => (c.one = put(c, 'rabbit', 'rabbit', [0.5, 0, 0.5])) }, each: hops });
for (let copy = 1; copy <= 6; copy++)
  add(`rabbit and wolf ${copy}`, 600, {
    act: { 2: (c) => ((c.one = put(c, 'rabbit', 'rabbit', [2.5, 0, 0.5])), (c.wolf = put(c, 'wolf', 'wolf', [0.5, 0, 0.5], { still: true }))) },
    each: (c, t) => (hold(c, c.wolf, { x: 0.5, y: 0, z: 0.5 }), hops(c, t)),
  });
for (const growth of [7, 6, 3])
  for (const copy of [1, 2, 3])
    add(`rabbit and carrots ${growth} ${copy}`, 1800, {
      build(c) {
        c.fill([2, -1, -1], [4, -1, 1], 'farmland');
        for (let x = 2; x <= 4; x++) for (let z = -1; z <= 1; z++) c.set([x, 0, z], 'carrots', { growth });
      },
      act: { 2: (c) => (c.one = put(c, 'rabbit', 'rabbit', [-4.5, 0, 0.5])) },
      each(c) {
        for (let x = 2; x <= 4; x++) for (let z = -1; z <= 1; z++) c.change(`${x} ${z}`, c.describe([x, 0, z]));
        loot(c);
      },
    });

for (const roof of ['a roof', 'half a roof', 'no roof'])
  for (const copy of [1, 2, 3])
    add(`fox by day under ${roof} ${copy}`, 1800, {
      lid: undefined,
      build: (c) => roof !== 'no roof' && c.fill([-7, 4, -7], [roof === 'a roof' ? 6 : -1, 4, 6], 'stone'),
      act: {
        2: (c) => (c.one = put(c, 'fox', 'fox', [0.5, 0, 0.5])),
        // Somebody comes: from how far is it woken?
        1200: (c) => (c.guest = put(c, 'cow', 'cow', [5.5, 0, 5.5], { still: true })),
      },
      each(c) {
        c.change('asleep', c.one.isSleeping);
        if (c.one.location) c.change('at', [Math.floor(c.one.location.x - c.origin.x), Math.floor(c.one.location.z - c.origin.z)]);
      },
    });

for (const gene of ['playful', 'weak'])
  for (const copy of [1, 2, 3, 4])
    add(`panda cub, ${gene} ${copy}`, 2400, {
      act: {
        2(c) {
          c.one = c.dimension.spawnEntity('minecraft:panda', c.at([0.5, 0, 0.5]), { spawnEvent: 'minecraft:entity_born' });
          c.one.triggerEvent(`minecraft:panda_${gene}`);
          tell(c, 'cub', c.one);
          if (gene === 'weak') c.old = put(c, 'panda', 'panda', [3.5, 0, 3.5], { still: true });
        },
      },
      each(c) {
        if (c.one.isValid) {
          const { flat, up } = step(c, c.one);
          if (up > 0.2 || (flat > 0.09 && c.one.isOnGround === false)) c.note('cub', [n(flat), n(up)]);
        }
        if (c.old?.isValid) c.change('old', n(c.old.location.y - c.origin.y));
        loot(c);
      },
    });
for (const food of ['bamboo', 'cake', 'wheat'])
  for (const copy of [1, 2])
    add(`panda and ${food} ${copy}`, 1500, {
      act: { 2: (c) => ((c.one = put(c, 'panda', 'panda', [-3.5, 0, 0.5])), c.drop([3, 0, 0], food, 5)) },
      each: (c) => c.change('left', items(c).map((e) => c.stackOf(e)).sort()),
    });

for (let copy = 1; copy <= 8; copy++)
  add(`sniffer digs ${copy}`, 3600, { floor: 'grass_block', act: { 2: (c) => (c.one = put(c, 'sniffer', 'sniffer', [0.5, 0, 0.5])), ...Object.fromEntries([40, 1000, 2000, 3000].map((t) => [t, (c) => c.one.triggerEvent('on_scenting_success')])) }, each: (c, t) => (loot(c), c.one.isValid && (c.now = step(c, c.one)), c.change('walks', c.now.flat > 0.01), t % 20 === 0 && way(c, 'at', c.one)) });

// Never two of these side by side: a zombie of the next pen is as near as its own.
const armadillos = [];
const armadillo = (...what) => armadillos.push(what);
const state = (c) => c.one.isValid && c.change('state', c.one.getProperty('minecraft:armadillo_state'));
for (const [other, far, up] of [['zombie', 5, 0], ['zombie', 6.5, 0], ['zombie', 7.2, 0], ['zombie', 7.6, 0], ['zombie', 8.5, 0], ['zombie', 3, 1.8], ['zombie', 3, 2.4], ['zombie', 3, 3.2], ['skeleton', 5, 0], ['spider', 5, 0], ['wolf', 5, 0], ['cow', 5, 0]])
  for (const copy of [1, 2])
    armadillo(`armadillo and ${other} ${far}, ${up} up ${copy}`, 700, {
      lid: 'stone',
      high: 6,
      act: { 2: (c) => (c.one = put(c, 'armadillo', 'armadillo', [-5.5, 0, 0.5], { still: true })), 60: (c) => (c.other = put(c, other, other, [-5.5 + far, up, 0.5], { still: true })), 300: (c) => c.other.isValid && c.other.remove() },
      each: (c) => (hold(c, c.one, { x: -5.5, y: 0, z: 0.5 }), c.other?.isValid && hold(c, c.other, { x: -5.5 + far, y: up, z: 0.5 }), state(c)),
    });
const others = Object.entries(scenarios).filter(([name]) => /^(rabbit|goat|panda|sniffer)/.test(name));
for (const [name] of others) delete scenarios[name];
while (others.length || armadillos.length) {
  if (others.length) scenarios[others[0][0]] = others.shift()[1];
  if (armadillos.length) add(...armadillos.shift());
}
