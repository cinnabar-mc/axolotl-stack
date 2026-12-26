// M5: what a wither is built of: the T standing, hanging, lying and on its side, which skull comes last and who puts it,
// what may stand beside the foot, and how low in the world. The wither is taken away in the tick it comes; its place is
// told from the foot's corner.
import { world } from '@minecraft/server';
import { aim, give, options as eight, shifts } from './clicks.js';

export const options = { ...eight, rules: ['mobgriefing false'] };
const came = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => {
  if (!entity.isValid || entity.typeId !== 'minecraft:wither') return;
  came.push({ ...entity.location });
  entity.remove();
});
const LENGTH = 24;
// A pose: the foot, the three of the beam and the three skulls, and the block and face a player clicks for each skull.
const POSES = {
  standing: { foot: [0, 0, 3], beam: [[-1, 1, 3], [0, 1, 3], [1, 1, 3]], skulls: [[-1, 2, 3], [0, 2, 3], [1, 2, 3]], beside: [[-1, 0, 3], [1, 0, 3]] },
  hanging: { foot: [0, 2, 3], beam: [[-1, 1, 3], [0, 1, 3], [1, 1, 3]], skulls: [[-1, 0, 3], [0, 0, 3], [1, 0, 3]], beside: [[-1, 2, 3], [1, 2, 3]] },
  lying: { foot: [0, 0, 5], beam: [[-1, 0, 4], [0, 0, 4], [1, 0, 4]], skulls: [[-1, 0, 3], [0, 0, 3], [1, 0, 3]], beside: [[-1, 0, 5], [1, 0, 5]] },
  'lying across': { foot: [1, 0, 3], beam: [[0, 0, 2], [0, 0, 3], [0, 0, 4]], skulls: [[-1, 0, 2], [-1, 0, 3], [-1, 0, 4]], beside: [[1, 0, 2], [1, 0, 4]] },
  'on its side': { foot: [1, 1, 3], beam: [[0, 0, 3], [0, 1, 3], [0, 2, 3]], skulls: [[-1, 0, 3], [-1, 1, 3], [-1, 2, 3]], beside: [[1, 0, 3], [1, 2, 3]] },
  'standing along': { foot: [0, 0, 3], beam: [[0, 1, 2], [0, 1, 3], [0, 1, 4]], skulls: [[0, 2, 2], [0, 2, 3], [0, 2, 4]], beside: [[0, 0, 2], [0, 0, 4]] },
};
// The other ways round, which only a player's hand can finish.
const MORE = {
  'hanging along': { foot: [0, 2, 3], beam: [[0, 1, 2], [0, 1, 3], [0, 1, 4]], skulls: [[0, 0, 2], [0, 0, 3], [0, 0, 4]], beside: [[0, 2, 2], [0, 2, 4]] },
  'lying away': { foot: [0, 0, 2], beam: [[-1, 0, 3], [0, 0, 3], [1, 0, 3]], skulls: [[-1, 0, 4], [0, 0, 4], [1, 0, 4]], beside: [[-1, 0, 2], [1, 0, 2]] },
  'lying across, the other way': { foot: [-1, 0, 3], beam: [[0, 0, 2], [0, 0, 3], [0, 0, 4]], skulls: [[1, 0, 2], [1, 0, 3], [1, 0, 4]], beside: [[-1, 0, 2], [-1, 0, 4]] },
  'on its side, the other way': { foot: [-1, 1, 3], beam: [[0, 0, 3], [0, 1, 3], [0, 2, 3]], skulls: [[1, 0, 3], [1, 1, 3], [1, 2, 3]], beside: [[-1, 0, 3], [-1, 2, 3]] },
  'on its side, away': { foot: [0, 1, 2], beam: [[0, 0, 3], [0, 1, 3], [0, 2, 3]], skulls: [[0, 0, 4], [0, 1, 4], [0, 2, 4]], beside: [[0, 0, 2], [0, 2, 2]] },
  'on its side, near': { foot: [0, 1, 4], beam: [[0, 0, 3], [0, 1, 3], [0, 2, 3]], skulls: [[0, 0, 2], [0, 1, 2], [0, 2, 2]], beside: [[0, 0, 4], [0, 2, 4]] },
};
Object.assign(POSES, MORE);
const cases = [];
const add = (name, pose, more = {}) => cases.push({ name, pose, last: 2, by: 'setblock', sand: 'soul_sand', ...more });
for (const pose of Object.keys(POSES).filter((pose) => !(pose in MORE))) {
  for (const last of [0, 1, 2]) add(`${pose}, skull ${last} last, by a dispenser`, pose, { by: 'dispenser', last });
  for (const side of [0, 1]) for (const block of ['stone', 'glass', 'short_grass', 'water']) add(`${pose}, ${block} beside the foot (${side})`, pose, { by: 'dispenser', beside: [side, block] });
}
for (const last of [0, 1, 2]) add(`standing, skull ${last} last, by a player`, 'standing', { by: 'player', last });
for (const pose of Object.keys(POSES).filter((pose) => pose !== 'standing')) for (const last of [0, 2]) add(`${pose}, skull ${last} last, by a player`, pose, { by: 'player', last });
add('standing, by /setblock', 'standing');
add('lying, by /setblock', 'lying');
add('standing, soul soil', 'standing', { by: 'dispenser', sand: 'soul_soil' });
add('standing, soul soil and soul sand', 'standing', { by: 'dispenser', sand: 'soul_sand', foot: 'soul_soil' });
add('standing, one of stone', 'standing', { by: 'dispenser', foot: 'stone' });
add('standing, one skull of a skeleton', 'standing', { by: 'dispenser', other: 'skeleton_skull' });
for (const down of [1, 2, 3, 4]) add(`standing, foot at y ${-60 - down}`, 'standing', { by: 'dispenser', down });
add('standing, foot at y -60, high skulls', 'standing', { by: 'dispenser' });

export const scenarios = shifts('wither', cases, LENGTH, () => {}, (c, one, k, player) => {
  const { foot, beam, skulls, beside } = POSES[one.pose];
  const down = one.down ?? 0;
  const at = ([x, y, z]) => [x, y - down, z];
  if (k === 0) {
    c.fill([-3, -4, 1], [3, 6, 7], 'air').fill([-3, -4, 1], [3, -1, 7], 'stone');
    if (down) c.fill([-3, -down, 1], [3, -1, 7], 'air');
    c.run(`tp ${player} ${c.at([0, 0, 0]).x + 0.5} ${c.origin.y} ${c.origin.z + 0.5}`, false);
    if (one.by === 'player') give(c, player, 'minecraft:wither_skeleton_skull');
  }
  if (k === 3) {
    for (const spot of beam) c.set(at(spot), one.sand);
    c.set(at(foot), one.foot ?? one.sand);
    if (one.beside) c.set(at(beside[one.beside[0]]), one.beside[1]);
    skulls.forEach((spot, i) => i !== one.last && c.set(at(spot), i === (one.last + 1) % 3 && one.other ? one.other : 'wither_skeleton_skull', { facing_direction: 1 }));
    if (one.by === 'player') aim(c, player, { yaw: 0, pitch: 20 });
  }
  if (k === 8) {
    const spot = at(skulls[one.last]);
    if (one.by === 'setblock') c.set(spot, 'wither_skeleton_skull', { facing_direction: 1 });
    else if (one.by === 'player') {
      const under = [spot[0], spot[1] - 1, spot[2]];
      c.order(player, `use-on ${c.text(under)} 1`);
    } else {
      // A dispenser beside the last skull's cell, away from the T, that looks at it.
      const [x, y, z] = spot;
      const middle = at(skulls[1]);
      const [sides, facing] = one.last === 1 ? [[2 * x - at(beam[1])[0], 2 * y - at(beam[1])[1], 2 * z - at(beam[1])[2]], undefined] : [[2 * x - middle[0], 2 * y - middle[1], 2 * z - middle[2]], undefined];
      const way = [x - sides[0], y - sides[1], z - sides[2]];
      const face = { '0,-1,0': 0, '0,1,0': 1, '0,0,-1': 2, '0,0,1': 3, '-1,0,0': 4, '1,0,0': 5 }[way.join(',')];
      c.set(sides, 'dispenser', { facing_direction: facing ?? face });
      c.put(sides, 0, 'wither_skeleton_skull', 1);
      const behind = [sides[0] - way[0], sides[1] - way[1], sides[2] - way[2]];
      c.set(behind, 'redstone_block');
    }
  }
  if (k === LENGTH - 1) {
    const mine = came.filter(({ x, z }) => Math.abs(x - c.origin.x) < 9 && Math.abs(z - c.origin.z - 3) < 9);
    for (const place of mine) came.splice(came.indexOf(place), 1);
    const corner = c.at(at(foot));
    c.note(one.name, [mine.map(({ x, y, z }) => [x - corner.x, y - corner.y, z - corner.z].map((n) => Math.round(n * 1e4) / 1e4)), c.describe(at(foot)).split('[')[0], c.describe(at(skulls[one.last])).split('[')[0]]);
  }
});
