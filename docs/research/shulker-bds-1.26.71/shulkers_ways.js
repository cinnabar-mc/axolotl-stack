// Which block beside a bullet's way ends its course: a line of stone along the way on every side of it, and one in its way; the cow 8 blocks west, north or above. All in the air.
import { EYE, RULES, attempt, born, clean, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -50, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
const TO = { x: [-8, 0, 0], z: [0, 0, -8], y: [3, 7, 0] };
const SIDES = { x: { below: [0, -1, 0], north: [0, 0, -1], south: [0, 0, 1] }, z: { below: [0, -1, 0], above: [0, 1, 0], west: [-1, 0, 0], east: [1, 0, 0] }, y: { north: [0, 0, -1], south: [0, 0, 1], west: [-1, 0, 0] } };
const list = [];
for (const axis of 'xzy') for (const [side, o] of Object.entries(SIDES[axis])) list.push([axis, side, o]);
list.push(['z', 'ahead', null], ['x', 'below glass', [0, -1, 0]], ['x', 'below slab', [0, -1, 0]], ['x', 'below leaves', [0, -1, 0]], ['x', 'below water', [0, -1, 0]], ['x', 'beneath by two', [0, -2, 0]]);
const WHAT = { 'below glass': 'glass', 'below slab': 'smooth_stone_slab', 'below leaves': 'oak_leaves', 'below water': 'water' };
export const scenarios = Object.fromEntries(list.map(([axis, side, o], i) => [`${axis}, ${side}`, {
  origin: [(i % 4) * 20 - 26, -56, Math.floor(i / 4) * 20 - 32], ticks: 900,
  build(c) { if (i === 0) { clean(c); watch(c); } c.shots = new Map(); },
  each(c, t) {
    if (i === 0) tick(c, t);
    const to = TO[axis], what = WHAT[side] ?? 'stone';
    if (t === 1) {
      c.set([0, axis === 'y' ? -1 : 1, 0], 'stone');
      c.set([to[0], to[1] - 1, to[2]], 'stone');
      if (o) for (let n = 2; n < 7; n++) c.set(axis === 'x' ? [-n + o[0], o[1], o[2]] : axis === 'z' ? [o[0], o[1], -n + o[2]] : [1 + o[0], n + o[1] - 1, o[2]], what);
      else c.set([0, 0, -4], 'stone'), c.set([1, 0, -4], 'air');
    }
    if (t === 3) c.one = shulker(c, [0, 0, 0]);
    if (t < 5) return;
    if (!c.foe?.isValid) { c.foe = c.dimension.spawnEntity('minecraft:cow', c.at([to[0] + 0.5, to[1], to[2] + 0.5])); for (const e of ['slowness', 'resistance']) c.foe.addEffect(e, 20000, { amplifier: 255 }); }
    if (t % 20 === 6 && c.one.isValid) { c.one.getComponent('minecraft:health').setCurrentValue(30); c.one.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.foe }); }
    attempt(() => c.foe.removeEffect('levitation')); attempt(() => c.foe.teleport(c.at([to[0] + 0.5, to[1], to[2] + 0.5])));
    for (let n = born.length - 1; n >= 0; n--) {
      const [e] = born[n];
      if (!e.isValid) { born.splice(n, 1); continue; }
      if (e.typeId === 'minecraft:shulker_bullet' && vec(e.location, c.at([0.5, 0.5, 0.5])).every((v) => Math.abs(v) < 2.5)) { c.shots.set(e.id, { e, path: [] }); born.splice(n, 1); }
    }
    for (const [id, s] of c.shots) if (s.e.isValid) s.path.push([...vec(s.e.location, c.origin), ...vec(s.e.getVelocity())]); else { c.note('shot', { path: s.path }); c.shots.delete(id); }
  },
}]));
