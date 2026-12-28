// Blows and projectiles at shut and at open shulkers: what each costs, whether it bounces, and whether it moves the shulker. The observer in creative strikes
// some by hand (sword); a cow each is blamed for the first blow of the open ones, which so find a target.
import { EYE, RULES, attempt, clean, hurts, r, shulker, tick, vec, watch } from './shulkers.js';
import { give } from './clicks.js';
export const options = { players: [EYE], stand: [[0.5, -60, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const SHOT = ['arrow', 'arrow', 'arrow', 'thrown_trident', 'snowball', 'small_fireball', 'wither_skull', 'wind_charge_projectile', 'shulker_bullet', 'egg', 'llama_spit', 'fireworks_rocket'];
const CAUSE = ['entityAttack', 'contact', 'fire', 'magic', 'fall', 'blockExplosion', 'entityExplosion', 'projectile', 'lava', 'thorns', 'wither', 'freezing', 'suffocation', 'sonicBoom', 'anvil', 'void', 'override', 'maceSmash'];
const ROUND = 20;
const set = (open) => ({
  origin: [0, -60, open ? 24 : -24], ticks: 1402,
  build(c) { if (!open) { clean(c); watch(c); } c.all = []; },
  each(c, t) {
    if (!open) tick(c, t);
    const k = t % ROUND;
    const round = Math.floor(t / ROUND);
    for (let i = 0; i < 24; i++) {
      const at = [(i % 8) * 8 - 28, 0, Math.floor(i / 8) * 8 - 8];
      const s = (c.all[i] ??= {});
      if (k === 0) {
        if (!s.one?.isValid || vec(s.one.location, s.home).some((n) => Math.abs(n) > 0.2)) {
          if (s.one?.isValid) s.one.remove();
          s.one = shulker(c, at); s.home = s.one.location; s.fresh = true;
          c.note('is', [i, s.one.id]);
        }
        s.one.getComponent('minecraft:health').setCurrentValue(30);
        s.shot?.isValid && s.shot.remove();
        s.shot = undefined;
        if (open && (!s.cow || !s.cow.isValid)) { s.cow = c.dimension.spawnEntity('minecraft:cow', c.at([at[0] + 3.5, 0, at[2] + 0.5])); s.cow.addEffect('slowness', 20000, { amplifier: 255 }); s.cow.addEffect('resistance', 20000, { amplifier: 4 }); }
      }
      if (!s.one?.isValid) continue;
      const health = () => s.one.getComponent('minecraft:health').currentValue;
      if (s.fresh) { if (k === 1 && open) s.one.applyDamage(1, { cause: 'entityAttack', damagingEntity: s.cow }); if (k === ROUND - 1) s.fresh = false; continue; }
      const what = i % 2 ? CAUSE[(round + i) % CAUSE.length] : SHOT[(round + (i >> 1)) % SHOT.length];
      if (k === 4) {
        s.before = health();
        if (i % 2) attempt(() => s.one.applyDamage(8, { cause: what }));
        else {
          s.shot = attempt(() => c.dimension.spawnEntity(`minecraft:${what}`, c.at([at[0] + 0.5, 0.4, at[2] + 3])));
          attempt(() => s.shot.getComponent('minecraft:projectile').shoot({ x: 0, y: 0.05, z: -1.5 }, { uncertainty: 0 }));
          s.path = [];
        }
      }
      if (k === 5 && i % 2) c.note('cause', [what, s.one.id, r(s.before - health())]);
      if (k >= 4 && !(i % 2)) s.path.push(s.shot?.isValid ? [...vec(s.shot.location, s.home), ...vec(s.shot.getVelocity())] : null);
      if (k === ROUND - 1 && !(i % 2)) c.note('shot', [what, s.one.id, r(s.before - health()), s.path.slice(0, 8), vec(s.one.location, s.home)]);
    }
  },
});
export const scenarios = { shut: set(false), open: set(true) };
