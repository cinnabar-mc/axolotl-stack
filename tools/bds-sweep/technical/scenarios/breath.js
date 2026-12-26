// M1: at what height every mob breathes, and in which blocks it does not. It has no air to lose (breath.py), so a hurt says that
// it cannot breathe. First it sinks into water (or is lifted out of it, if water is what it breathes) a 200th of its height a
// tick, then into stone, whose top is exact; then one block after the other is set where its head is, each for 24 ticks.
import { world } from '@minecraft/server';
import { grown } from './actors.js';
import { shared } from './shared.js';

export const options = { spacing: 9, columns: 16, settle: 20, first: [8, 8], time: 'midnight', rules: ['dofiretick false', 'mobgriefing false'] };
export const scenarios = {};
const STEPS = 210;
const EACH = 24;
const BLOCKS = ['air', 'stone', 'ice', 'packed_ice', 'glass', 'farmland', 'grass_path', 'oak_leaves', 'soul_sand', 'mud', 'honey_block', 'slime', 'chest', 'smooth_stone_slab', 'iron_bars', 'piston', 'glowstone', 'tnt', 'barrier',
  'redstone_block', 'sandstone', 'mob_spawner', 'observer', 'hopper', 'oak_stairs', 'fence', 'web', 'powder_snow', 'scaffolding', 'cactus', 'water', 'flowing_water', 'kelp', 'seagrass', 'wet slab', 'wet fence', 'bubble_column', 'lava'];
const hurts = new Map();
let listening = false;
const listen = () => {
  if (listening) return;
  listening = true;
  world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource }) => hurts.get(hurtEntity.id)?.push([Math.round(damage * 100) / 100, damageSource.cause]));
};
const put = (c, block) => {
  const at = c.text([1, c.cell, 1]);
  c.run(`setblock ${at} air`, false);
  c.run(`setblock ${at} air`, false);
  if (['kelp', 'seagrass', 'wet slab', 'wet fence'].includes(block)) c.run(`setblock ${at} water`, false);
  if (block !== 'air') c.run(`setblock ${at} ${{ 'wet slab': 'smooth_stone_slab', 'wet fence': 'oak_fence', fence: 'oak_fence' }[block] ?? block}`, false);
};
for (const kind of shared.kinds) {
  const [air, water] = shared.way[kind];
  // Water is what it needs: it starts below and comes out.
  const up = water && !air;
  scenarios[kind] = {
    ticks: 10 + 2 * STEPS + 20 + BLOCKS.length * EACH + 5,
    build(c) {
      listen();
      // The pool is dug, so that a mob sinks from the floor's height.
      c.fill([-3, -3, -3], [5, -1, 5], 'glass').fill([-2, -3, -2], [4, -1, 4], 'water');
      c.fill([-3, 0, -3], [5, 5, 5], 'glass').fill([-2, 0, -2], [4, 5, 4], 'air');
    },
    at: {
      2(c) {
        c.one = grown(c, kind, { x: 1.5, y: 0.1, z: 1.5 });
        const { extent } = c.one.getAABB();
        c.tall = extent.y * 2;
        c.note('box', [Math.round(extent.x * 2e4) / 1e4, Math.round(c.tall * 1e4) / 1e4, Math.round((c.one.getHeadLocation().y - c.one.location.y) * 1e4) / 1e4]);
        hurts.set(c.one.id, (c.hurt = []));
      },
      [10 + STEPS](c) {
        c.fill([-2, -3, -2], [4, -1, 4], 'stone');
        c.first = undefined;
      },
      [10 + 2 * STEPS](c) {
        // Dry again, with the head in the middle of a block well over the pool.
        c.fill([-2, 0, -2], [4, 5, 4], 'air');
        c.cell = 3;
        c.now = undefined;
      },
    },
    each(c, t) {
      if (t < 3 || !c.one?.isValid) return t > 3 && c.change('gone', true);
      const health = c.one.getComponent('minecraft:health');
      health.resetToMaxValue();
      let y;
      const blocks = t - 10 - 2 * STEPS;
      const stone = t >= 10 + STEPS;
      const out = up && !stone;
      if (blocks < 0) {
        const step = Math.max(0, (t - 10) % STEPS) / 200;
        // The water's surface is at -1/9: from the feet on it to the whole of it under, or back.
        y = (stone ? 0 : -1 / 9) - (out ? 1 - step : step) * Math.min(c.tall, 2.8);
      } else {
        y = c.cell + 0.5 - (c.head ?? 0.85 * c.tall);
        const k = Math.floor(blocks / EACH);
        if (k < BLOCKS.length && blocks % EACH === 0) {
          put(c, BLOCKS[k]);
          c.now = BLOCKS[k];
        }
      }
      const said = c.hurt.splice(0);
      for (const [damage, cause] of said) {
        if (c.now === undefined) {
          // What it lacked in the tick it came, or as the stone was set, is no answer.
          if (c.first === undefined && t > 12 && (t < 10 + STEPS || t > 12 + STEPS)) {
            c.first = c.was;
            c.note(stone ? 'in stone at' : 'in water at', [Math.round(c.was * 1e4) / 1e4, damage, cause]);
          }
        } else if (blocks % EACH > 1) c.change(`in ${c.now}`, [damage, cause]);
      }
      c.was = y;
      c.one.teleport({ x: c.origin.x + 1.5, y: c.origin.y + y, z: c.origin.z + 1.5 });
      c.one.clearVelocity();
    },
  };
}
