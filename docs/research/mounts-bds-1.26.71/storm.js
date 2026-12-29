// How often a storm's own lightning leaves a skeleton trap: 48 ticking areas of 100 chunks under thunder (a simulated player
// loads none). Play with `run.py --property transient_ticking_area_max_chunks=6000 --limit 26000 --timeout 1500`; `spawning off` is the control.
import { world, system } from '@minecraft/server';
import { attempt } from './lib.js';

const storm = (spawning, ticks, difficulty = 'Hard') => ({
  difficulty, rules: { doMobSpawning: spawning }, size: [16, 6, 16], ticks: ticks + 400,
  run: async (a) => {
    a.run('weather thunder 1000000', false);
    const areas = world.tickingAreaManager;
    for (let n = 0; n < 48; n++) {
      const [x, z] = [1600 + (n % 8) * 160, 1600 + Math.floor(n / 8) * 160];
      await areas.createTickingArea(`storm${n}`, { dimension: a.dimension, from: { x, y: 0, z }, to: { x: x + 159, y: 0, z: z + 159 } });
    }
    await a.wait(60);
    a.note('chunks', [areas.chunkCount, areas.maxChunkCount, attempt(() => a.dimension.getWeather())]);
    const count = { bolts: 0, traps: 0, seen: [] };
    const heard = world.afterEvents.entitySpawn.subscribe(({ entity }) => {
      if (!entity.isValid) return;
      if (entity.typeId === 'minecraft:lightning_bolt') count.bolts++;
      if (entity.typeId === 'minecraft:skeleton_horse') {
        count.traps++;
        count.seen.push(system.currentTick);
      }
    });
    for (let i = 0; i < ticks; i++) {
      await a.wait(1);
      if (i % 5 === 0) count.near = Math.max(count.near ?? 0, a.dimension.getEntities({ type: 'minecraft:lightning_bolt' }).length);
      if (i % 200 === 199) {
        // Nothing hostile piles up; a trap was counted when it came.
        for (const e of a.dimension.getEntities({ excludeTypes: ['minecraft:player'] })) attempt(() => e.remove());
      }
      if (i % 2000 === 1999) a.note('so far', [i + 1, count.bolts, count.traps]);
    }
    world.afterEvents.entitySpawn.unsubscribe(heard);
    for (let n = 0; n < 48; n++) areas.removeTickingArea(`storm${n}`);
    a.note('storm', [ticks, count.bolts, count.traps, count.near]);
  },
});
export const scenarios = { 'spawning on': storm(true, 24000), 'spawning off': storm(false, 12000), normal: storm(true, 24000, 'Normal'), short: storm(true, 400) };
