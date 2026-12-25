// M6: who hunts whom and who runs from whom: two mobs, six blocks apart in a pen of nine by nine, for 300 ticks. `hits` [first tick, how many,
// damage, cause] by the first on the second, `hits back` the other way, `near` the least distance, `far` the mean one of ticks 100 to 300.
import { world } from '@minecraft/server';
import { grown } from './actors.js';
import { shared } from './shared.js';

export const options = { spacing: 11, columns: 40, settle: 20, first: [8, 8], time: 'midnight', rules: ['mobgriefing false', 'domobloot false', 'tntexplodes false'] };
export const scenarios = {};
const LONG = 300;
const cells = new Map();
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => {
    const c = cells.get(hurtEntity.id);
    if (!c) return;
    const by = damageSource.damagingEntity?.id;
    const other = hurtEntity.id === c.ids[0] ? c.ids[1] : c.ids[0];
    if (by !== other) return;
    const list = hurtEntity.id === c.ids[1] ? c.hits : c.back;
    list.push([c.t, Math.round(damage * 100) / 100, damageSource.cause]);
  });
};
for (const kind of shared.kinds)
  for (const other of shared.panel)
    scenarios[`${kind} and ${other}`] = {
      ticks: LONG + 10,
      build(c) {
        listen();
        c.fill([-5, 0, -5], [5, 4, 5], 'glass').fill([-4, 0, -4], [4, 3, 4], 'air');
      },
      at: {
        2(c) {
          c.pair = [grown(c, kind, { x: -2.5, y: 0, z: 0.5 }), grown(c, other, { x: 3.5, y: 0, z: 0.5 })];
          c.pair.forEach((one) => one.removeEffect('slowness'));
          c.ids = c.pair.map((one) => one.id);
          c.ids.forEach((id) => cells.set(id, c));
          [c.hits, c.back, c.least, c.sum, c.count] = [[], [], 99, 0, 0];
        },
        [LONG + 5](c) {
          const told = (list) => [list[0][0] - 2, list.length, [...new Set(list.map((hit) => hit[1]))].sort().slice(0, 4), list[0][2]];
          if (c.hits.length) c.note('hits', told(c.hits));
          if (c.back.length) c.note('hits back', told(c.back));
          c.note('near', Math.round(c.least * 10) / 10);
          if (c.count > 100) c.note('far', Math.round((c.sum / c.count) * 10) / 10);
          c.ids.forEach((id) => cells.delete(id));
          c.pair.forEach((one) => one.isValid && one.remove());
        },
      },
      each(c, t) {
        if (t < 3 || t > LONG + 4 || !c.pair.every((one) => one.isValid)) return;
        const [a, b] = c.pair.map((one) => one.location);
        const far = Math.hypot(a.x - b.x, a.z - b.z);
        c.least = Math.min(c.least, far);
        if (t >= 100) (c.sum += far, c.count++);
      },
    };
