// Walled pens of 14 by 14 side by side, with named animals whose hurts are told (`wilds`, `wilds_night`, `cats`).
import { world } from '@minecraft/server';
import { grown } from './actors.js';

export const HALF = 7;
export const n = (v) => Math.round(v * 1e3) / 1e3;
const told = new Map();
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => {
    const c = told.get(hurtEntity.id);
    c?.note('hurt', [c.names.get(hurtEntity.id), n(damage), damageSource.cause, damageSource.damagingEntity?.typeId.slice(10) ?? '']);
  });
};
// A lid keeps the goats, which leap eleven blocks, from the neighbours; `high` pens have higher walls instead and those without a lid are open to the sky.
export const pens = (scenarios) => (name, ticks, { floor, build, act = {}, each, lid = 'glass', high = 4 }) => {
  scenarios[name] = {
    ticks: ticks + 6,
    build(c) {
      listen();
      c.names = new Map();
      c.fill([-HALF - 1, 0, -HALF - 1], [HALF, high, HALF], 'glass').fill([-HALF, 0, -HALF], [HALF - 1, high, HALF - 1], 'air');
      if (lid) c.fill([-HALF, high, -HALF], [HALF - 1, high, HALF - 1], lid);
      if (floor) c.fill([-HALF, -1, -HALF], [HALF - 1, -1, HALF - 1], floor);
      build?.(c);
    },
    at: { ...act, [ticks + 5]: (c) => c.entities([[-9, -2, -9], [8, 20, 8]]).forEach((e) => e.remove()) },
    each: (c, t) => t > 2 && t < ticks + 5 && each?.(c, t),
  };
};
// Its hurts are told from now on, under this name.
export const tell = (c, name, one) => {
  c.names.set(one.id, name);
  told.set(one.id, c);
  return one;
};
export const put = (c, name, kind, [x, y, z], { event, still = false } = {}) => {
  const one = grown(c, kind, { x, y, z });
  if (!still) one.removeEffect('slowness');
  if (event) one.triggerEvent(event);
  return tell(c, name, one);
};
export const step = (c, one) => {
  const at = one.location;
  const was = c.was ?? at;
  c.was = { ...at };
  return { at, flat: Math.hypot(at.x - was.x, at.z - was.z), up: at.y - was.y };
};
export const items = (c) => c.entities([[-9, -2, -9], [8, 20, 8]]).filter((e) => e.typeId === 'minecraft:item');
export const loot = (c) => {
  c.seenItems ??= new Set();
  for (const one of items(c))
    if (!c.seenItems.has(one.id)) {
      c.seenItems.add(one.id);
      const { x, y, z } = one.location;
      c.note('item', [c.stackOf(one), n(x - c.origin.x), n(y - c.origin.y), n(z - c.origin.z)]);
    }
};
export const way = (c, name, one) => {
  if (!one?.isValid) return c.change(name, 'gone');
  const { x, y, z } = one.location;
  c.change(name, [n(x - c.origin.x), n(y - c.origin.y), n(z - c.origin.z)]);
};
