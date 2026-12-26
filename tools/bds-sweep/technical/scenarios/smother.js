// M1 again: when a mob inside a block is hurt first. Cells of three by three behind glass, all in one world.
//   made N        the stone is there, the mob is made in tick N: is it its age, or the world's clock?
//   stone at N    the mob was made in tick 2 and stands free, the stone comes in tick N
//   made N, stone at 120      many ages, one tick for the stone
//   moved at N    it is moved into stone instead
//   hit at N      it stands in stone from 2 on and is hit by something else in tick N
//   away          the stone goes at 60 and comes back at 60 + N
//   water ...     the same for drowning: made in water, water that comes, and water that comes back when its air is gone
import { system, world } from '@minecraft/server';
import { grown } from './actors.js';

export const options = { spacing: 8, columns: 24, settle: 20, first: [8, 8], time: 'midnight', rules: ['mobgriefing false', 'naturalregeneration false'] };
export const scenarios = {};
const told = new Map();
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => told.get(hurtEntity.id)?.note('hurt', [damageSource.cause, Math.round(damage * 100) / 100]));
};
const fill = (c, what) => c.fill([-1, 0, -1], [1, 4, 1], what);
const add = (name, kind, ticks, { made = 2, there, at = {} }) => {
  scenarios[`${kind}: ${name}`] = {
    ticks,
    build(c) {
      listen();
      c.fill([-2, 0, -2], [2, 5, 2], 'glass').fill([-1, 0, -1], [1, 4, 1], there ?? 'air');
    },
    at: {
      ...Object.fromEntries(Object.entries(at).map(([t, act]) => [t, act])),
      [made](c) {
        c.one = grown(c, kind, { x: 0.5, y: 0, z: 0.5 });
        c.one.addEffect('health_boost', 20000, { amplifier: 20, showParticles: false });
        c.one.getComponent('minecraft:health').resetToMaxValue();
        told.set(c.one.id, c);
        c.note('made', system.currentTick % 20);
        at[made]?.(c);
      },
      [ticks - 1]: (c) => c.one?.isValid && c.one.remove(),
    },
  };
};
for (const kind of ['cow', 'zombie', 'pig']) {
  for (let n = 0; n < 12; n++) {
    add(`made ${2 + n}`, kind, 60, { made: 2 + n, there: 'stone' });
    add(`stone at ${100 + n}`, kind, 170, { at: { [100 + n]: (c) => fill(c, 'stone') } });
    add(`made ${2 + n}, stone at 120`, kind, 170, { made: 2 + n, at: { 120: (c) => fill(c, 'stone') } });
  }
  for (let n = 0; n < 4; n++) {
    add(`moved at ${100 + 3 * n}`, kind, 170, {
      at: { 90: (c) => c.fill([-1, 0, -1], [1, 1, 1], 'air').fill([-1, 2, -1], [1, 4, 1], 'stone'), [100 + 3 * n]: (c) => c.one.teleport({ x: c.origin.x + 0.5, y: c.origin.y + 2, z: c.origin.z + 0.5 }) },
    });
    add(`hit at ${20 + 3 * n}`, kind, 80, { there: 'stone', at: { [20 + 3 * n]: (c) => c.note('hit', c.one.applyDamage(1, { cause: 'entityAttack' })) } });
    add(`away for ${3 * n + 2}`, kind, 130, { there: 'stone', at: { 60: (c) => fill(c, 'air'), [62 + 3 * n]: (c) => fill(c, 'stone') } });
  }
}
for (let n = 0; n < 12; n++) {
  add(`water, made ${2 + n}`, 'cow', 360, { made: 2 + n, there: 'water' });
  add(`water at ${40 + n}`, 'cow', 400, { at: { [40 + n]: (c) => fill(c, 'water') } });
  // Its air is gone at 302; it breathes for a moment and is under water again.
  add(`water, away for ${1 + n}`, 'cow', 400, { there: 'water', at: { 330: (c) => fill(c, 'air'), [331 + n]: (c) => fill(c, 'water') } });
}
