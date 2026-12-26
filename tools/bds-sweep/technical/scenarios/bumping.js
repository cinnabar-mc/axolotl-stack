// M3: every actor walked into: a cow half inside it, a minecart with a chest that comes at 0.4 blocks a tick, and an empty
// one, which may seat it. Both are followed for 30 ticks, with their speeds in the first ones. What lives is held still
// until the other is there; `alone` is the control for what moves by itself.
import { THROWN, follow, grown, hold, make } from './actors.js';
import { shared } from './shared.js';

export const options = { spacing: 12, columns: 13, settle: 20, first: [8, 8], time: 'midnight', rules: ['tntexplodes false', 'mobgriefing false'] };
export const scenarios = {};
const MET = 6;
const speed = (c, name, one) => {
  if (!one?.isValid) return;
  const { x, y, z } = one.getVelocity();
  c.change(`${name} speed`, [x, y, z].map((v) => Math.round(v * 1e4) / 1e4));
};
const end = (c) => [c.one, c.other].forEach((e) => e?.isValid && e.remove());
for (const kind of [...shared.kinds, ...shared.shot]) {
  const flies = THROWN.includes(kind) || shared.shot.includes(kind);
  const at = { x: 0.5, y: flies ? 0.6 : 0, z: 0.5 };
  for (const way of ['a cow in', 'alone:'])
    scenarios[`${way} ${kind}`] = {
      ticks: 40,
      at: {
        2: (c) => !flies && (c.one = grown(c, kind, at)),
        [MET](c) {
          if (flies) c.one = grown(c, kind, at);
          if (way !== 'alone:') c.other = grown(c, 'cow', { x: 0, y: 0, z: 0.5 });
        },
        39: end,
      },
      each(c, t) {
        if (t >= 2 && t <= MET) hold(c, c.one, at);
        if (t < MET || t >= 39) return;
        follow(c, 'at', c.one);
        follow(c, 'cow', c.other);
        if (t < MET + 5) (speed(c, 'at', c.one), speed(c, 'cow', c.other));
      },
    };
  if (flies) continue;
  // It lands half in an empty boat: does the boat seat it?
  scenarios[`a boat beside ${kind}`] = {
    ticks: 40,
    at: {
      2: (c) => (c.other = make(c, 'boat', { x: 0.7, y: 0, z: 0.7 })),
      6: (c) => (c.one = grown(c, kind, { x: 1.6, y: 0, z: 0.7 })),
      39: end,
    },
    each(c, t) {
      if (t < 6 || t >= 39 || !c.one?.isValid) return;
      // An actor in a seat has none of its own speed and stays where the seat is.
      c.change('rides', c.one.getComponent('minecraft:riding')?.entityRidingOn?.typeId ?? null);
    },
  };
  for (const cart of ['minecart', 'chest_minecart'])
    scenarios[`${cart} into ${kind}`] = {
      ticks: 60,
      build(c) {
        c.fill([-6, 0, 0], [3, 0, 0], 'rail ["rail_direction"=1]');
        c.fill([-6, 0, 0], [-4, 0, 0], 'golden_rail ["rail_direction"=1]').fill([-6, -1, 0], [-4, -1, 0], 'redstone_block');
        c.set([-7, 0, 0], 'stone');
      },
      at: {
        2: (c) => (c.one = grown(c, kind, { x: 1.5, y: kind.includes('minecart') ? 0.1 : 0.07, z: 0.5 })),
        8: (c) => (c.other = make(c, cart, { x: -5.5, y: 0.1, z: 0.5 })),
        59: end,
      },
      each(c, t) {
        if (t < 5 || t >= 59) return;
        // Until the cart is near.
        if (!c.near && c.other?.isValid && c.other.location.x > c.origin.x - 0.6) c.near = true;
        if (!c.near) hold(c, c.one, { x: 1.5, y: 0.07, z: 0.5 });
        follow(c, 'at', c.one);
        follow(c, 'cart', c.other);
        if (c.one?.isValid) c.change('rides', c.one.getComponent('minecraft:riding')?.entityRidingOn?.typeId ?? null);
      },
    };
}
