// Hits that leave a shulker 11 of its health, between stone plates where two cells of three fit: dealt by the script, by /damage, by an arrow and by /damage from a cow. Where it goes.
import { EYE, RULES, attempt, clean, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -60, 0.5, 0, 0]], settle: 60, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const HOW = ['script', 'command', 'arrow', 'cow'];
const ROUND = 22;
export const scenarios = { plates: {
  origin: [0, -60, 0], ticks: 1410,
  build(c) {
    clean(c); watch(c);
    for (const y of [2, 5, 8, 11, 14, 17, 20]) for (const [a, b] of [[-36, -1], [0, 36]]) c.fill([a, y, -34], [b, y, 34], 'stone');
    c.all = [];
  },
  each(c, t) {
    tick(c, t);
    const k = t % ROUND;
    for (let i = 0; i < 36; i++) {
      const at = [(i % 6) * 10 - 25, 9, Math.floor(i / 6) * 10 - 25];
      const s = (c.all[i] ??= {});
      const how = HOW[i % 4];
      if (k === 0) {
        if (!s.one?.isValid || s.moved) { if (s.one?.isValid) s.one.remove(); s.one = shulker(c, at); s.one.addTag(`n${i}`); s.home = s.one.location; s.moved = false; c.note('is', [s.one.id, how]); }
        s.done = false;
      }
      if (!s.one?.isValid) continue;
      const hp = s.one.getComponent('minecraft:health');
      if (k === 5) {
        hp.setCurrentValue(how === 'arrow' ? 13 : 12);
        if (how === 'script') s.one.applyDamage(1, { cause: 'override' });
        if (how === 'command') c.run(`damage @e[tag=n${i}] 1 override`, false);
        if (how === 'cow') { const cow = c.dimension.spawnEntity('minecraft:cow', c.at([at[0] + 2, 12, at[2] + 2])); s.one.applyDamage(6, { cause: 'magic', damagingEntity: cow }); cow.remove(); }
        if (how === 'arrow') { const a = c.dimension.spawnEntity('minecraft:snowball', c.at([at[0] + 0.5, 9.5, at[2] + 2.5])); attempt(() => a.getComponent('minecraft:projectile').shoot({ x: 0, y: 0, z: -1 }, { uncertainty: 0 })); }
      }
      if (k >= 5 && !s.moved) {
        const d = vec(s.one.location, s.home);
        if (d.some((v) => Math.abs(v) > 0.2)) { s.moved = true; c.note('flees', [how, k - 5, ...d]); }
      }
      if (k === ROUND - 1 && !s.moved) c.note('stays', [how, hp.currentValue]);
    }
  },
} };
