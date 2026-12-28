// What breaks a bullet: a fist, an arrow, a snowball, an explosion, /damage of every cause; whom it hits; what a hit gives that costs nothing. The bullets fly
// at a cow behind a long way, or are made by the script and hang or drift.
import { EYE, RULES, attempt, born, clean, hurts, loose, r, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -60, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const bullet = (c, at) => loose(c, 'shulker_bullet', at);
const throwAt = (c, kind, from, v) => { const e = c.dimension.spawnEntity(`minecraft:${kind}`, c.at(from)); attempt(() => e.getComponent('minecraft:projectile').shoot(v, { uncertainty: 0 })); return e; };
const ACTS = {
  nothing: () => {},
  fist: (c, b) => c.order(EYE, `attack-named ${b.id}`),
  arrow: (c, b) => { const { x, y, z } = b.location; const o = c.origin; throwAt(c, 'arrow', [x - o.x + 2.5, y - o.y + 0.2, z - o.z], { x: -1.2, y: 0, z: 0 }); },
  snowball: (c, b) => { const { x, y, z } = b.location; const o = c.origin; throwAt(c, 'snowball', [x - o.x + 2.5, y - o.y + 0.2, z - o.z], { x: -1.2, y: 0, z: 0 }); },
  explosion: (c, b) => { const { x, y, z } = b.location; c.dimension.createExplosion({ x: x + 1.5, y, z }, 2, { breaksBlocks: false }); },
  'small explosion far': (c, b) => { const { x, y, z } = b.location; c.dimension.createExplosion({ x: x + 3.5, y, z }, 2, { breaksBlocks: false }); },
  ...Object.fromEntries(['entityAttack', 'projectile', 'magic', 'fire', 'fall', 'override', 'entityExplosion', 'void'].map((cause) => [`damage ${cause}`, (c, b) => c.note('answers', attempt(() => b.applyDamage(1, { cause })) ?? 'refused')])),
  fire: (c, b) => c.note('answers', attempt(() => b.setOnFire(5)) ?? 'refused'),
};
const HITS = ['cow', 'zombie', 'armor_stand', 'boat', 'minecart', 'shulker', 'ender_crystal', 'iron_golem', 'cow resists', 'player resists', 'player shield', 'player creative', 'item', 'wall'];
const ROUND = 40;
const acts = Object.entries(ACTS);
export const scenarios = {
  broken: {
    origin: [0, -60, -8], ticks: acts.length * ROUND * 4 > 1400 ? 1400 : acts.length * ROUND * 4,
    build(c) { clean(c); watch(c); },
    each(c, t) {
      tick(c, t);
      const k = t % ROUND;
      const [name, act] = acts[Math.floor(t / ROUND) % acts.length];
      if (k === 0) { clean(c); c.b = bullet(c, [0.5, 3, 10.5]); c.path = []; c.run(`tp ${EYE} 0.5 -60 0.5 0 0`, false); c.mark(name.replaceAll(' ', '_')); }
      if (k === 4 && c.b.isValid) act(c, c.b);
      c.path.push(c.b.isValid ? [...vec(c.b.location, c.origin), ...vec(c.b.getVelocity())] : null);
      if (k === ROUND - 1) c.note(name, { gone: c.path.indexOf(null), path: c.path.slice(0, 12) });
    },
  },
  whom: {
    origin: [30, -60, 20], ticks: HITS.length * ROUND * 2,
    each(c, t) {
      const k = t % ROUND;
      const what = HITS[Math.floor(t / ROUND) % HITS.length];
      if (what.startsWith('player')) return;
      if (k === 0) {
        c.dimension.getEntities({ location: c.at([0.5, 1, 0.5]), maxDistance: 14, excludeTypes: ['minecraft:player'] }).forEach((e) => e.remove());
        c.fill([-1, 0, 2], [2, 3, 2], what === 'wall' ? 'stone' : 'air');
        const kind = what.split(' ')[0];
        c.one = kind === 'wall' ? undefined : kind === 'item' ? c.drop([0, 0, 0], 'stone', 3) : c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 0.5]));
        attempt(() => c.one.addEffect('slowness', 20000, { amplifier: 255 }));
        if (what === 'cow resists') c.one.addEffect('resistance', 20000, { amplifier: 4 });
        c.told = [];
      }
      if (k === 6) { c.b = bullet(c, [0.5, 0.5, what === 'wall' ? 1 : -2.5]); c.b.applyImpulse({ x: 0, y: 0, z: 0.6 }); c.was = attempt(() => c.one.getComponent('minecraft:health').currentValue); }
      if (k >= 6 && c.b) {
        c.told.push([k, c.b.isValid ? vec(c.b.location, c.origin) : 'gone', attempt(() => (c.one.isValid ? r(c.was - (c.one.getComponent('minecraft:health')?.currentValue ?? c.was)) : 'dead')), attempt(() => c.one.getEffect('levitation')?.duration) ?? 0, attempt(() => vec(c.one.location, c.origin))]);
      }
      if (k === ROUND - 1) c.note(what, c.told.slice(0, 14));
    },
  },
};
