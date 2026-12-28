// B3: when a breeze cannot jump and what it does instead: roofs over it, over where it would land and in its way, a player far off;
// and whether a creaking hits through a pane, a fence and a slab it stands against.
import { world } from '@minecraft/server';
import { shared } from './shared.js';
import { PLAYERS, SPOTS, options as four, place, r, stand, sweep, vec } from './trials.js';

export const options = four;
const made = [];
const hurts = [];
world.afterEvents.entitySpawn.subscribe(({ entity }) => entity.isValid && entity.typeId === 'minecraft:breeze_wind_charge_projectile' && made.push(entity));
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource: { cause } }) => hurts.push([hurtEntity.id, r(damage), cause]));
const LAND = 'land';
// [name, how high the roof is over everything / over the landing side only, blocks between].
const rounds = [
  ['roof 3 over all', { all: 3 }], ['roof 4 over all', { all: 4 }], ['roof 5 over all', { all: 5 }], ['roof 6 over all', { all: 6 }], ['roof 8 over all', { all: 8 }], ['roof 12 over all', { all: 12 }],
  ['roof 2 where it lands', { land: 2 }], ['roof 4 where it lands', { land: 4 }], ['roof 5 over it alone', { start: 5 }], ['roof 6 over it alone', { start: 6 }],
  ['a fence 2 high before the player', { wall: 2 }], ['water where it lands', { floor: 'water' }], ['nothing where it lands', { floor: 'air' }], ['player 18 off', { far: 18 }], ['player 21 off', { far: 21 }], ['player 23 off', { far: 23 }],
];
const ONE = 420;
const own = PLAYERS.map((_, i) => (shared.part === 'against' ? [] : rounds).filter((_, n) => n % 4 === i));
export const scenarios = {};
PLAYERS.forEach((player, i) => {
  scenarios[`narrow ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    ticks: own[i].length * ONE + 5,
    each(c, t) {
      const round = own[i][Math.floor(t / ONE)];
      const k = t % ONE;
      if (!round) return;
      const [name, { all, land, start, wall, floor, far = 7 }] = round;
      if (k === 0) {
        sweep(c);
        c.fill([-14, 0, -14], [14, 14, 14], 'air').fill([-14, -1, -14], [14, -1, 14], 'stone').fill([-14, -2, -14], [14, -2, 14], 'stone');
        if (all) c.fill([-14, all, -14], [14, all, 14], 'stone');
        if (land) c.fill([-14, land, -14], [14, land, -1], 'stone');
        if (start) c.fill([-14, start, 3], [14, start, 14], 'stone');
        if (wall) c.fill([-14, 0, 2], [14, wall - 1, 2], 'oak_fence');
        if (floor === 'water') c.fill([-14, -1, -14], [14, -1, -1], 'water');
        if (floor === 'air') c.fill([-14, -2, -14], [14, -1, -1], 'air');
        stand(c, player);
        c.path = [];
        c.told = [];
        made.length = 0;
      }
      if (k === 10) c.one = c.dimension.spawnEntity('minecraft:breeze', c.at([0.5, 0, 0.5 + far]));
      if (k < 11 || !c.one.isValid) return;
      place(c, player, [0.5, 0, 0.5], 0);
      for (let n = made.length - 1; n >= 0; n--) if (!made[n].isValid) made.splice(n, 1);
        else if (Math.abs(made[n].location.x - c.origin.x) < 60) c.told.push([k, 'shot']), made.splice(n, 1)[0].remove();
      const ground = c.one.isOnGround;
      if (c.ground && !ground && c.one.getVelocity().y > 0.15) c.told.push([k, 'up', r(c.one.getVelocity().y)]);
      if (!c.ground && ground) c.told.push([k, 'down', ...vec(c.one.location, c.origin)]);
      c.ground = ground;
      if (k % 5 === 0) c.path.push([k, ...vec(c.one.location, c.origin).map((n) => r(n, 100))]);
      if (k === ONE - 1) c.note(name, { told: c.told, path: c.path });
    },
  };
});
// A creaking pressed against what stands before its player.
// Both touch it: it is as thick as a fence at most, in the middle of its block.
const WAYS = ['air', 'glass_pane', 'oak_fence', 'iron_bars', 'air', 'purple_stained_glass_pane', 'spruce_fence', 'iron_bars'];
PLAYERS.forEach((player, i) => {
  scenarios[`against ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    shift: own[0].length * ONE + 10,
    ticks: 2 * 150,
    each(c, t) {
      const way = WAYS[i + 4 * Math.floor(t / 150)];
      const k = t % 150;
      if (k === 0) {
        sweep(c);
        c.fill([-14, 0, -14], [14, 14, 14], 'air');
        stand(c, player);
        c.told = [];
      }
      if (k === 3) c.one = c.dimension.spawnEntity('minecraft:creaking', c.at([0.5, 0, 2.2]));
      if (k === 12) {
        c.fill([-1, 0, -1], [1, 3, 1], 'stone').fill([0, 0, 0], [0, 3, 0], 'air').fill([0, 0, 1], [0, 3, 1], 'air').fill([0, 0, 1], [0, 2, 1], way);
        place(c, player, [0.5, 0, 1.06], 180);
        c.one.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 2.09 });
      }
      if (k > 12 && k % 5 === 0) place(c, player, [0.5, 0, 1.06], 180);
      for (let n = hurts.length - 1; n >= 0; n--) if (hurts[n][0] === c.player(player).id) c.told.push([k, ...hurts.splice(n, 1)[0].slice(1)]);
      if (k === 149) c.note(`through ${way}`, { told: c.told, at: c.one.isValid ? vec(c.one.location, c.origin) : 'gone', state: c.one.isValid ? c.one.getProperty('minecraft:creaking_state') : '' });
    },
  };
});
