// V6: where /summon puts vehicles, on several places and yaws; and what /kill leaves of them.
export const options = { spacing: 6, columns: 12, settle: 20 };
export const scenarios = {};
const KINDS = ['boat', 'chest_boat', 'minecart', 'chest_minecart', 'pig', 'armor_stand'];
// Where in its block, and the yaw asked for.
const SPOTS = [[0.5, 0.5, undefined], [0.5, 0.5, 0], [0.5, 0.5, 90], [0.5, 0.5, 180], [0.5, 0.5, 45], [0, 0, undefined], [0.25, 0.75, undefined], [0.9, 0.1, undefined]];
for (const kind of KINDS)
  for (const [n, [dx, dz, yaw]] of SPOTS.entries())
    for (const ground of n < 2 && kind === 'boat' ? ['grass', 'water', 'air'] : ['grass'])
      scenarios[`${kind} at ${dx} ${dz}${yaw === undefined ? '' : ` yaw ${yaw}`}${ground === 'grass' ? '' : ` on ${ground}`}`] = {
        ticks: 50,
        build(c) {
          if (ground === 'water') (c.fill([-2, -1, -2], [2, 0, 2], 'glass'), c.fill([-1, 0, -1], [1, 0, 1], 'water'));
        },
        at: {
          2(c) {
            const { x, y, z } = c.at([0, ground === 'air' ? 5 : ground === 'water' ? 1 : 0, 0]);
            c.asked = [x + dx, y, z + dz];
            c.run(`summon ${kind} ${x + dx} ${y} ${z + dz}${yaw === undefined ? '' : ` ${yaw} 0`}`);
          },
          30: (c) => c.entities([[-3, -1, -3], [3, 8, 3]]).filter((e) => e.typeId === `minecraft:${kind}`).forEach((e) => e.kill()),
          45: (c) => c.note('left', c.entities([[-3, -1, -3], [3, 8, 3]]).map((e) => `${e.typeId.slice(10)} ${c.stackOf(e)}`.trim())),
        },
        each(c, t) {
          if (t < 2 || t > 12) return;
          const e = c.entities([[-3, -1, -3], [3, 8, 3]]).find((one) => one.typeId === `minecraft:${kind}`);
          if (!e) return c.change('aside', null);
          const n5 = (v) => Math.round(v * 1e4) / 1e4;
          c.change('aside', [n5(e.location.x - c.asked[0]), n5(e.location.y - c.asked[1]), n5(e.location.z - c.asked[2])]);
          c.change('yaw', n5(e.getRotation().y));
        },
      };
