// Hits that ignore armour at every health: which make a shulker teleport, when and where to. On open ground only the ground itself has cells that
// fit; between glass plates two cells of three do.
import { EYE, RULES, clean, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -60, 0.5, 0, 0]], settle: 60, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
// Health before, damage.
const HITS = [[30, 1], [22, 1], [17, 1], [16.5, 1], [16, 1], [15.5, 1], [15, 1], [12, 1], [8, 1], [3, 1], [30, 16], [30, 25]];
const ROUND = 14;
const arena = (name, x0, y0, plates) => ({
  origin: [x0, -60, 0], ticks: 1402,
  build(c) {
    if (name === 'ground') { clean(c); watch(c); }
    for (const y of plates) for (const [a, b] of [[-19, 0], [1, 19]]) c.fill([a, y, -30], [b, y, 30], 'glass');
    c.all = [];
  },
  each(c, t) {
    if (name === 'ground') tick(c, t);
    const k = t % ROUND;
    const round = Math.floor(t / ROUND);
    for (let i = 0; i < 24; i++) {
      const at = [(i % 4) * 9 - 14, y0, Math.floor(i / 4) * 9 - 22];
      const s = (c.all[i] ??= {});
      if (k === 0) {
        if (!s.one?.isValid || s.moved) { if (s.one?.isValid) s.one.remove(); s.one = shulker(c, at); s.home = s.one.location; s.moved = false; }
      }
      if (!s.one?.isValid) continue;
      if (k === 6) {
        const [health, damage] = HITS[(round + i) % HITS.length];
        s.hit = [health, damage];
        s.one.getComponent('minecraft:health').setCurrentValue(health);
        s.was = t; s.told = false;
        s.one.applyDamage(damage, { cause: 'override' });
      }
      if (k >= 6 && s.hit && !s.moved) {
        const d = vec(s.one.location, s.home);
        if (Math.abs(d[0]) + Math.abs(d[1]) + Math.abs(d[2]) > 0.2) { s.moved = true; c.note('flees', [...s.hit, t - s.was, ...d]); s.told = true; }
      }
      if (k === ROUND - 1 && s.hit && !s.moved) c.note('stays', [...s.hit, s.one.getComponent('minecraft:health').currentValue]);
    }
  },
});
export const scenarios = { ground: arena('ground', -40, 0, []), plates: arena('plates', 40, 9, [2, 5, 8, 11, 14, 17, 20]) };
