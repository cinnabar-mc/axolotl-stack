// Shulkers on the ground, on walls and under ceilings, each with a cow to shoot at (blamed for a blow): where bullets start and how they go to
// a target whose place is its feet, round a pillar, and after a target that dies, that is gone or that turns up elsewhere.
import { EYE, RULES, attempt, born, clean, hurts, shulker, tick, vec, watch } from './shulkers.js';
export const options = { players: [EYE], stand: [[0.5, -60, 0.5, 0, 0]], settle: 40, time: 'midnight', areas: [[-80, -64, 79, 63]], rules: RULES };
// name: [the holder's cell from the shulker's, the cow from the shulker, blocks of stone, what happens to the target]
const CASES = {
  'ground, west': [[0, -1, 0], [-8, 0, 0]], 'ground, diagonal': [[0, -1, 0], [-7, 0, 5]], 'ground, up': [[0, -1, 0], [-6, 5, 0]], 'ground, near': [[0, -1, 0], [-2, 0, 0]],
  'east wall, west': [[1, 0, 0], [-8, 0, 0]], 'east wall, diagonal': [[1, 0, 0], [-5, 0, 6]], 'west wall, diagonal': [[-1, 0, 0], [6, -3, 4]], 'south wall': [[0, 0, 1], [5, 0, -6]],
  'north wall': [[0, 0, -1], [-6, 2, 4]], 'ceiling, down': [[0, 1, 0], [-5, -4, 3]], 'ceiling, level': [[0, 1, 0], [-7, 0, 0]],
  'round a pillar': [[0, -1, 0], [-7, 0, 2], [[-4, 0, 0], [-4, 2, 0]]], 'over a wall': [[0, -1, 0], [-8, 2, 0], [[-4, 0, -2], [-4, 1, 2]]],
  'it dies': [[0, -1, 0], [-9, 0, 0], undefined, 'kill'], 'it goes': [[0, -1, 0], [-9, 0, 0], undefined, 'remove'], 'it moves': [[0, -1, 0], [-9, 0, 0], undefined, 'move'],
};
Object.assign(CASES, { 'ground, east': [[0, -1, 0], [8, 0, 0], [[0, -1, 0], [8, -1, 0]]], 'ground, west over stone': [[0, -1, 0], [-8, 0, 0], [[-8, -1, 0], [0, -1, 0]]], 'ground, south over stone': [[0, -1, 0], [0, 0, 8], [[0, -1, 0], [0, -1, 8]]], 'ground, north over stone': [[0, -1, 0], [0, 0, -8], [[0, -1, -8], [0, -1, 0]]],
  'west under stone': [[0, -1, 0], [-8, 0, 0], [[-8, 1, 0], [-2, 1, 0]]] });
const names = ['ground, diagonal', 'ground, up', 'west wall, diagonal', 'round a pillar', 'over a wall', 'ground, east', 'ground, west over stone', 'ground, south over stone', 'ground, north over stone', 'west under stone'];
export const scenarios = {};
names.forEach((name, i) => {
  const [holder, off, wall, then] = CASES[name];
  scenarios[`${name} ${Math.floor(i / names.length)}`] = {
    origin: [(i % 4) * 24 - 34, -54, Math.floor(i / 4) * 24 - 26], ticks: 1200,
    build(c) { if (i === 0) { clean(c, 150); watch(c); } c.shots = new Map(); },
    each(c, t) {
      if (i === 0) tick(c, t);
      const cow = [off[0], off[1], off[2]];
      if (t === 1) {
        c.set(holder, 'stone'); c.set([cow[0], cow[1] - 1, cow[2]], 'stone');
        // The cow is held by a roof and by posts at its back.
        c.set([cow[0], cow[1] + 2, cow[2]], 'glass');
        if (wall) c.fill(wall[0], wall[1], 'stone');
      }
      if (t === 6) { c.one = shulker(c, [0, 0, 0]); c.note('is', c.one.id); }
      if (t < 8) return;
      if (c.one.isValid && t % 20 === 8) {
        if (!c.cow?.isValid || c.cow.dead) { c.cow = c.dimension.spawnEntity('minecraft:cow', c.at([cow[0] + 0.5, cow[1], cow[2] + 0.5])); c.cow.addEffect('slowness', 20000, { amplifier: 255 }); if (then !== 'kill') c.cow.addEffect('resistance', 20000, { amplifier: 4 }); c.one.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.cow }); }
        c.one.getComponent('minecraft:health').setCurrentValue(30);
      }
      if (c.cow?.isValid && !c.cow.dead && !(then === 'move' && c.moved === t)) { attempt(() => c.cow.removeEffect('levitation')); attempt(() => c.cow.teleport(c.at([cow[0] + 0.5 + (c.shift ?? 0), cow[1], cow[2] + 0.5]))); }
      for (let n = born.length - 1; n >= 0; n--) {
        const [e] = born[n];
        if (!e.isValid) { born.splice(n, 1); continue; }
        if (e.typeId !== 'minecraft:shulker_bullet') continue;
        const d = vec(e.location, c.at([0.5, 0.5, 0.5]));
        if (d.every((v) => Math.abs(v) < 2.5)) { c.shots.set(e.id, { e, from: t, path: [] }); born.splice(n, 1); }
      }
      for (const [id, shot] of c.shots) {
        if (shot.e.isValid) shot.path.push([...vec(shot.e.location, c.origin), ...vec(shot.e.getVelocity())]);
        const end = !shot.e.isValid || t === 1199;
        if (shot.e.isValid && then && t - shot.from === 15) {
          if (then === 'kill') { c.cow.kill(); c.cow.dead = true; } else if (then === 'remove') { c.cow.remove(); } else { c.shift = c.shift ? 0 : 4; }
          c.note('then', [t, then]);
        }
        if (end) { c.note('shot', { from: shot.from, to: t, alive: shot.e.isValid, path: shot.path }); c.shots.delete(id); }
      }
      for (let n = hurts.length - 1; n >= 0; n--) if (hurts[n][0] === c.cow?.id) c.note('hurt', hurts.splice(n, 1)[0].slice(2));
      if (c.one.isValid) c.change('shulker', vec(c.one.location, c.origin));
    },
  };
});
