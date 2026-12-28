// The projectiles nobody may summon, flown at shut and at open shulkers.
import { EYE, RULES, attempt, clean, loose, r, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -60, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const KINDS = ['thrown_trident', 'wither_skull', 'fireball', 'llama_spit', 'shulker_bullet'];
const ROUND = 20;
export const scenarios = Object.fromEntries(Array.from({ length: 16 }, (_, i) => [`cell ${i}`, {
  origin: [(i % 4) * 20 - 30, -60, Math.floor(i / 4) * 20 - 30], ticks: 805,
  build(c) { if (i === 0) { clean(c); watch(c); } },
  each(c, t) {
    if (i === 0) tick(c, t);
    const k = t % ROUND, kind = KINDS[(Math.floor(t / ROUND) + i) % KINDS.length];
    if (k === 0) { c.dimension.getEntities({ location: c.at([0.5, 0, 0.5]), maxDistance: 9.5, excludeTypes: ['minecraft:player'] }).forEach((e) => (e.id === c.one?.id && vec(e.location, c.home).every((v) => Math.abs(v) < 0.1) ? 0 : e.remove())); if (!c.one?.isValid) { c.one = shulker(c, [0, 0, 0]); c.home = c.one.location; c.note('is', c.one.id); } c.one.getComponent('minecraft:health').setCurrentValue(30); }
    if (k === 4) { c.shot = loose(c, kind, [0.5, 0.4, 3]); c.pushed = attempt(() => (c.shot.getComponent('minecraft:projectile').shoot({ x: 0, y: 0.05, z: -1 }, { uncertainty: 0 }), true)) ?? attempt(() => (c.shot.applyImpulse({ x: 0, y: 0.05, z: -1 }), 'impulse')); c.path = []; }
    if (k >= 4 && c.path) c.path.push(c.shot?.isValid ? [...vec(c.shot.location, c.origin), ...vec(c.shot.getVelocity())] : null);
    if (k === ROUND - 1) c.note('shot', [kind, c.one.id, c.one.isValid ? r(30 - c.one.getComponent('minecraft:health').currentValue) : 'dead', c.path.slice(0, 9), vec(c.one.location, c.home), c.dimension.getEntities({ location: c.at([0.5, 0, 0.5]), maxDistance: 9.5, type: 'minecraft:shulker' }).length]);
  },
}]));
