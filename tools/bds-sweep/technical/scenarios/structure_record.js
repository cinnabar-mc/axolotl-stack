// Does BDS spawn a fortress's mobs by the record it saved with the chunk (tag 119)? The first session builds a plain floor of nether
// brick far from any fortress and puts a player on it, and another one into a real fortress; `structure_record.py` changes the
// records while the server is down. The second session notes everything that comes by itself near either player, and takes it away.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const [FLOOR, FORT] = ['OnFloor', 'InFortress'];
export const options = { players: [FLOOR, FORT], stand: [[0.5, 150, 0.5], [4.5, 150, 0.5]], areas: [], stop: 700, back: true };
const HALF = 48;
const { floor, fort } = shared;
const cell = (c, [x, y, z]) => {
  c.fill([x - 1, y, z - 1], [x + 1, y + 2, z + 1], 'glass').fill([x, y, z], [x, y + 1, z], 'air');
};
const go = (c, name, [x, y, z]) => c.run(`execute in nether run tp ${name} ${x + 0.5} ${y} ${z + 0.5}`);
const spawned = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => shared.session === 2 && spawned.push([entity, cause]));
export const scenarios = {
  mobs: {
    dimension: 'nether',
    origin: [0, 0, 0],
    unloaded: true,
    ticks: shared.session === 2 ? shared.ticks : 760,
    at: {
      0: (c) => (go(c, FLOOR, floor), go(c, FORT, fort)),
      // They fall into whatever is there: creative, and moved again once the place is built.
      300(c) {
        const [x, y, z] = floor;
        const slab = (low, high, name) => c.fill([x - HALF, low, z - HALF], [x + HALF, high, z + HALF], name);
        slab(y - 1, y - 1, 'nether_brick');
        // `quarters`: the south half is no brick (and the east half's records have no piece).
        if (shared.quarters) c.fill([x - HALF, y - 1, z], [x + HALF, y - 1, z + HALF], 'netherrack');
        slab(y, y + 2, 'air');
        slab(y + 3, y + 5, 'air');
        slab(y + 6, y + 6, 'netherrack');
        for (const [a, b] of [[[-HALF, -HALF], [HALF, -HALF]], [[-HALF, HALF], [HALF, HALF]], [[-HALF, -HALF], [-HALF, HALF]], [[HALF, -HALF], [HALF, HALF]]])
          c.fill([x + a[0], y, z + a[1]], [x + b[0], y + 5, z + b[1]], 'nether_brick');
        cell(c, floor);
        cell(c, fort);
      },
      320: (c) => (go(c, FLOOR, floor), go(c, FORT, fort)),
    },
    each(c, t) {
      if (shared.session !== 2) return void (t === 690 && c.note('they are at', [FLOOR, FORT].map((name) => Object.values(c.player(name).location).map(Math.round))));
      const mobs = () => c.dimension.getEntities({ excludeTypes: ['minecraft:player'] });
      if (t === 0) c.run('gamerule domobspawning false', false);
      if (t < 200) return void (t % 20 === 0 && mobs().forEach((e) => e.remove()));
      if (t === 200) {
        spawned.length = 0;
        c.note('they are at', [FLOOR, FORT].map((name) => Object.values(c.player(name)?.location ?? {}).map(Math.round)));
        c.run('gamerule domobspawning true', false);
      }
      for (const [entity, cause] of spawned.splice(0)) {
        if (!entity.isValid || entity.dimension.id !== 'minecraft:nether' || ['minecraft:item', 'minecraft:xp_orb', 'minecraft:player'].includes(entity.typeId)) continue;
        const { x, y, z } = entity.location;
        const [near, away] = [['floor', floor], ['fortress', fort]].map(([name, p]) => [name, Math.hypot(x - p[0] - 0.5, y - p[1], z - p[2] - 0.5)]).sort((a, b) => a[1] - b[1])[0];
        const on = [1, 2, 3].map((down) => c.describe([Math.floor(x), Math.floor(y + 0.01) - down, Math.floor(z)]).split('[')[0]).find((name) => name !== 'air') ?? 'air';
        const p = near === 'floor' ? floor : fort;
        c.note(`${near}: ${entity.typeId.slice(10)}`, [cause, Math.round(away), on, Math.floor(x) - p[0], Math.floor(y + 0.01) - p[1], Math.floor(z) - p[2]]);
        entity.remove();
      }
    },
  },
};
