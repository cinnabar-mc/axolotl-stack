// One shulker on each side of a cell, one open at a target, one red, one hurt, and a bullet in flight, left where they are: the runner reads their records.
import { EYE, RULES, clean, loose, shulker, tick, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -50, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const SIDES = { below: [0, -1, 0], above: [0, 1, 0], north: [0, 0, -1], south: [0, 0, 1], west: [-1, 0, 0], east: [1, 0, 0] };
export const scenarios = { records: {
  origin: [0, -54, 0], ticks: 140,
  build(c) { clean(c); watch(c); c.all = {}; },
  each(c, t) {
    tick(c, t);
    if (t === 1) Object.entries(SIDES).forEach(([name, d], i) => c.set([i * 6 - 15 + d[0], d[1], d[2]], 'stone'));
    if (t === 5) {
      Object.keys(SIDES).forEach((name, i) => { (c.all[name] = shulker(c, [i * 6 - 15, 0, 0])).addTag(name); });
      c.fill([-12, -6, 8], [12, -6, 8], 'stone');
      (c.all.red = shulker(c, [-10, -5, 8], 'minecraft:turn_red')).addTag('red');
      (c.all.hurt = shulker(c, [-4, -5, 8])).addTag('hurt');
      (c.all.open = shulker(c, [4, -5, 8])).addTag('open');
      c.all.cow = c.dimension.spawnEntity('minecraft:cow', c.at([10.5, -5, 8.5]));
      c.all.cow.addEffect('slowness', 20000, { amplifier: 255 });
      Object.entries(c.all).forEach(([name, e]) => c.note('is', [name, e.id]));
    }
    if (t === 10) c.all.hurt.applyDamage(5, { cause: 'override' });
    if (t > 60 && t % 5 === 0 && c.all.open.isValid && !c.shot) { c.all.open.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.all.cow }); }
    if (t === 134) { c.shot = loose(c, 'shulker_bullet', [0.5, 30, -6.5]); c.shot.addTag('bullet'); }
  },
} };
