// 40 shulkers on the floor and 8 in boats, nobody to shoot at: what their shells do for 2,400 ticks.
import { EYE, RULES, clean, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -50, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [], rules: RULES };
export const scenarios = {
  idle: {
    origin: [0, -60, 0], ticks: 2402,
    build(c) { clean(c); watch(c); c.all = []; },
    each(c, t) {
      tick(c, t);
      if (t === 1) for (let i = 0; i < 48; i++) {
        const at = [(i % 7) * 7 - 21, 0, Math.floor(i / 7) * 7 - 21];
        const one = shulker(c, at);
        if (i >= 40) { const boat = c.dimension.spawnEntity('minecraft:boat', c.at([at[0] + 0.5, 0, at[2] + 0.5])); c.note('boards', boat.getComponent('minecraft:rideable').addRider(one)); }
        c.all.push(one);
        c.note('is', [i, one.id, i < 40 ? 'floor' : 'boat']);
      }
      c.all.forEach((one, i) => c.change(`at ${i}`, one.isValid ? vec(one.location, c.origin) : null));
    },
  },
};
