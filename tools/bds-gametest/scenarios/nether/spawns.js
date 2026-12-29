// What the Nether spawns by itself: every mob with its tick, place and biome, so that those of one tick close
// together are one herd. An arena here is a piece of the real Nether, 80 blocks across, with a player in the middle
// of it. Play with `--limit 4300`.
// It needs the terrain as it is. It was played with the harness of 49f8cb194, its arenas' origin put to y 40 and
// 576 blocks apart in the Nether. The harness after that clears a room for each arena there, `walls: false` or not
// (`Arena.build`): leave that out to play this one. See docs/research/nether-mobs-bds-1.26.71.md.
import { world } from '@minecraft/server';

const TICKS = 4000;
const scenarios = {};
for (let site = 1; site <= 6; site++)
  scenarios[`herds ${site}`] = {
    dimension: 'nether', walls: false, size: [80, 8, 80], rules: { doMobSpawning: true }, difficulty: 'Normal',
    run: async (a) => {
      const nether = a.dimension, middle = [40, 20, 40];
      // A small room to stand in, wherever the ground is.
      for (let i = -1; i <= 1; i++) for (let k = -1; k <= 1; k++) for (let j = -1; j < 3; j++)
        a.set([middle[0] + i, middle[1] + j, middle[2] + k], i || k || j === -1 || j === 2 ? 'glass' : 'air');
      const player = a.player(middle, { mode: 'Creative' });
      const here = player.location;
      let rows = [];
      const heard = world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => {
        try {
          const p = entity.location;
          if (entity.dimension.id !== nether.id || Math.hypot(p.x - here.x, p.z - here.z) > 100 || cause !== 'Spawned') return;
          const kind = entity.typeId.slice(10);
          if (kind === 'item' || kind === 'player') return;
          rows.push([a.t, kind, Math.floor(p.x - here.x), Math.floor(p.y), Math.floor(p.z - here.z), entity.hasComponent('minecraft:is_baby') ? 1 : 0, nether.getBiome?.(p)?.id.slice(10) ?? null]);
        } catch { /* gone in the tick it came */ }
      });
      while (a.t < TICKS) {
        await a.wait(100);
        // Room for the next ones: the population cap is not the question.
        for (const mob of nether.getEntities({ location: here, maxDistance: 100, excludeTypes: ['minecraft:player', 'minecraft:item'] })) mob.remove();
        if (rows.length) a.note('spawned', rows);
        rows = [];
      }
      world.afterEvents.entitySpawn.unsubscribe(heard);
    },
  };
export { scenarios };
