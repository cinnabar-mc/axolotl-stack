// Sixteen kinds of target of different heights two blocks away, near enough that every bullet goes straight for them: how high it aims.
import { EYE, RULES, attempt, born, clean, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -60, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const KINDS = ['cow', 'pig', 'chicken', 'zombie', 'creeper', 'iron_golem', 'villager_v2', 'wolf', 'sheep', 'enderman', 'spider', 'husk', 'polar_bear', 'panda', 'snow_golem', 'armadillo'];
export const scenarios = Object.fromEntries(KINDS.map((kind, i) => [kind, {
  origin: [(i % 4) * 16 - 24, -60, Math.floor(i / 4) * 16 - 24], ticks: 400,
  build(c) { if (i === 0) { clean(c); watch(c); } c.shots = new Map(); },
  each(c, t) {
    if (i === 0) tick(c, t);
    if (t === 2) c.one = shulker(c, [0, 0, 0]);
    if (t < 4) return;
    if (!c.foe?.isValid) { c.foe = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([2.5, 0, 0.5])); for (const e of ['slowness', 'resistance', 'weakness']) c.foe.addEffect(e, 20000, { amplifier: 255 }); }
    if (t % 20 === 6) { c.one.getComponent('minecraft:health').setCurrentValue(30); c.one.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.foe }); }
    attempt(() => c.foe.removeEffect('levitation')); attempt(() => c.foe.teleport(c.at([2.5, 0, 0.5])));
    if (t === 10) c.note('height', [attempt(() => c.foe.getHeadLocation().y - c.foe.location.y), attempt(() => c.foe.getAABB().extent.y * 2)]);
    for (let n = born.length - 1; n >= 0; n--) {
      const [e] = born[n];
      if (!e.isValid) { born.splice(n, 1); continue; }
      if (e.typeId === 'minecraft:shulker_bullet' && vec(e.location, c.at([0.5, 0.5, 0.5])).every((v) => Math.abs(v) < 2.5)) { c.shots.set(e.id, { e, path: [] }); born.splice(n, 1); }
    }
    for (const [id, s] of c.shots) if (s.e.isValid) s.path.push([...vec(s.e.location, c.origin), ...vec(s.e.getVelocity())]); else { c.note('shot', { path: s.path }); c.shots.delete(id); }
  },
}]));
