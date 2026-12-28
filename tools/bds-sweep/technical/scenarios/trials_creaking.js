// B3: when a creaking counts as looked at: by distance, turn, what is between, whose look it is; and how it hits.
import { world } from '@minecraft/server';
import { PLAYERS, SPOTS, attempt, hold, options as four, place, r, stand, sweep, vec } from './trials.js';

export const options = four;
const hurts = [];
world.afterEvents.entityHurt.subscribe(({ hurtEntity, damage, damageSource: { cause, damagingEntity } }) => hurts.push([hurtEntity.id, hurtEntity.typeId.slice(10), r(damage), cause, attempt(() => damagingEntity?.typeId.slice(10)) ?? '']));
const looks = [];
const look = (name, more) => looks.push({ name, far: 8, yaw: 0, pitch: 0, ...more });
for (const far of [1, 2, 3, 5, 8, 11, 12, 13, 16, 20, 22, 23, 23.5, 24, 24.5, 25, 30, 40]) look(`${far} blocks`, { far });
for (const far of [4, 10, 20]) for (const yaw of [30, 45, 52, 56, 58, 59, 60, 61, 62, 64, 68, 75, 90, 120, 150, 180, -58, -62]) look(`${far} blocks, turned ${yaw}`, { far, yaw });
for (const pitch of [-90, -75, -65, -60, -55, -50, -40, 40, 50, 55, 60, 65, 75, 90]) look(`8 blocks, pitch ${pitch}`, { pitch });
const WALLS = ['glass', 'tinted_glass', 'red_stained_glass', 'glass_pane', 'iron_bars', 'oak_leaves', 'pale_oak_leaves', 'stone', 'barrier', 'ice', 'water', 'web', 'oak_fence', 'cobblestone_wall', 'smooth_stone_slab', 'tall_grass', 'sugar_cane',
  'powder_snow', 'slime', 'honey_block', 'chest', 'scaffolding', 'oak_stairs', 'dirt_path', 'soul_sand', 'mangrove_roots', 'beacon', 'mob_spawner', 'end_rod', 'cactus', 'wool', 'portal', 'pale_hanging_moss', 'lantern', 'copper_grate', 'lava', 'snow', 'grass_block', 'hopper', 'composter', 'azalea', 'bamboo', 'chain', 'wooden_door', 'trapdoor', 'fence_gate', 'anvil', 'light_block_0', 'structure_void'];
for (const wall of WALLS) look(`behind ${wall}`, { wall });
// A wall right before the creaking with one row of holes: which of its points can be seen through each.
for (const holes of [[0], [1], [2], [3], [0, 1], [1, 2], []]) look(`stone before it, open in rows ${holes.join(' and ') || 'none'}`, { holes });
for (const holes of [[0], [1], [2]]) look(`stone before it, open in rows ${holes.join(' and ')}, 4 blocks`, { holes, far: 4 });
for (const high of [1, 2, 3]) look(`stone ${high} high in the middle`, { high });
for (const mode of ['creative', 'spectator', 'adventure', 'pumpkin', 'invisible', 'blind', 'sneaking', 'skull']) look(`8 blocks, ${mode}`, { mode });
const ONE = 16;
// Every look twice, by different players.
const own = PLAYERS.map((_, i) => [...looks.filter((_, n) => n % 4 === i), ...looks.filter((_, n) => n % 4 === (i + 1) % 4)]);
export const scenarios = {};
const calm = (c, player) => {
  c.fill([-3, 0, -3], [3, 5, 45], 'air');
  sweep(c);
  stand(c, player);
  c.order(player, 'sneak off');
  c.run(`replaceitem entity ${player} slot.armor.head 0 air`, false);
};
// A hostile one that stands where it is put.
const angry = (c, z = 4.5) => {
  c.one = c.dimension.spawnEntity('minecraft:creaking', c.at([0, 0, 0]));
  c.one.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + z });
  hold(c.one);
};
const mood = (c) => (c.one?.isValid ? c.one.getProperty('minecraft:creaking_state') : 'gone');
PLAYERS.forEach((player, i) => {
  scenarios[`looks ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    ticks: own[i].length * (ONE + 14) + 5,
    build: (c) => calm(c, player),
    each(c, t) {
      const l = own[i][Math.floor(t / (ONE + 14))];
      const k = t % (ONE + 14);
      if (!l) return;
      if (k === 0) calm(c, player);
      if (k === 3) angry(c);
      if (k === 12) c.first = mood(c);
      if (k === 13) {
        if (l.wall) c.fill([-3, 0, 4], [3, 5, 4], l.wall);
        if (l.high) c.fill([-3, 0, 4], [3, l.high - 1, 4], 'stone');
        if (l.holes) {
          c.fill([-3, 0, Math.floor(l.far) - 1], [3, 4, Math.floor(l.far) - 1], 'stone');
          for (const row of l.holes) c.fill([-3, row, l.far - 1], [3, row, l.far - 1], 'air');
        }
        if (['creative', 'spectator', 'adventure'].includes(l.mode)) c.run(`gamemode ${l.mode} ${player}`);
        if (l.mode === 'pumpkin') c.run(`replaceitem entity ${player} slot.armor.head 0 carved_pumpkin`);
        if (l.mode === 'skull') c.run(`replaceitem entity ${player} slot.armor.head 0 skeleton_skull`);
        if (l.mode === 'invisible') c.run(`effect ${player} invisibility 60 0 true`);
        if (l.mode === 'blind') c.run(`effect ${player} blindness 60 0 true`);
        if (l.mode === 'sneaking') c.order(player, 'sneak on');
        place(c, player, [0.5, 0, 0.5], l.yaw, l.pitch);
        if (c.one.isValid) c.one.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 0.5 + l.far });
        c.seen = [];
      }
      if (k > 13) c.seen.push(mood(c));
      if (k === ONE + 13) c.note(l.name, { first: c.first, moods: c.seen, wall: l.wall && attempt(() => c.block([0, 1, 4]).typeId.slice(10)), at: c.one.isValid ? vec(c.one.location, c.origin) : null, turn: [r(c.player(player).getRotation().y, 10), r(c.player(player).getRotation().x, 10)] });
    },
  };
});
const first = Math.max(...own.map((mine) => mine.length)) * (ONE + 14) + 20;
// A neutral one: from how far a look wakes it, and how soon.
PLAYERS.forEach((player, i) => {
  const fars = [[4, 9, 11.5, 13], [6, 10, 12, 16], [2, 11, 12.5, 20], [8, 11.8, 12.2, 24]][i];
  scenarios[`wakes ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    shift: first,
    ticks: fars.length * 40,
    each(c, t) {
      const far = fars[Math.floor(t / 40)];
      const k = t % 40;
      if (k === 0) calm(c, player);
      if (k === 1) place(c, player, [0.5, 0, 0.5], 180, 0);
      if (k === 4) {
        angry(c, far + 0.5);
        c.seen = [];
      }
      if (k === 20) place(c, player, [0.5, 0, 0.5], 0, 0);
      if (k > 4) c.seen.push(mood(c));
      if (k === 39) c.note(`${far} blocks`, c.seen);
    },
  };
});
const second = first + 170;
// It comes and hits: free to walk, its player looking away; through a pane and through a wall as well.
const FIGHT = 260;
PLAYERS.forEach((player, i) => {
  const fights = [[['open', 8], ['pane', 2]], [['open', 5], ['slab wall', 2]], [['open', 3], ['open, watched on tick 100', 6]], [['shield', 4], ['inside it', 0]]][i];
  scenarios[`fights ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    shift: second,
    ticks: FIGHT * 2,
    each(c, t) {
      const [way, far] = fights[Math.floor(t / FIGHT)];
      const k = t % FIGHT;
      if (k === 0) {
        calm(c, player);
        c.path = [];
        c.told = [];
        c.last = undefined;
        c.mark(way);
      }
      if (k === 3) angry(c, 4.5);
      if (k === 15) {
        if (way === 'pane') c.fill([-3, 0, 1], [3, 3, 1], 'glass_pane').fill([-3, 0, -1], [-1, 3, 1], 'glass').fill([1, 0, -1], [3, 3, 1], 'glass').fill([-1, 0, -1], [1, 3, -1], 'glass');
        if (way === 'slab wall') c.fill([-1, 0, -1], [1, 3, 1], 'stone').fill([0, 0, 0], [0, 2, 0], 'air').set([0, 0, 1], 'air').set([0, 0, 1], 'smooth_stone_slab');
        place(c, player, [0.5, 0, 0.5], 180, 0);
        c.one.removeEffect('slowness');
        c.one.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 0.5 + far });
      }
      if (way.includes('watched') && k === 100) place(c, player, [0.5, 0, 0.5], 0, 0);
      if (way.includes('watched') && k === 140) place(c, player, [0.5, 0, 0.5], 180, 0);
      if (k > 15 && k % 20 === 0 && !way.includes('inside')) place(c, player, [0.5, 0, 0.5], way.includes('watched') && k >= 100 && k < 140 ? 0 : 180, 0);
      if (way.includes('inside') && k > 15 && c.one.isValid && k % 5 === 0) c.one.teleport(c.player(player).location);
      const who = c.player(player);
      if (c.one?.isValid && k > 15) {
        c.path.push([k, ...vec(c.one.location, c.origin), r(c.one.getRotation().y, 1), r(who.location.z - c.origin.z, 100)]);
      }
      const now = mood(c);
      if (now !== c.last) c.told.push([k, (c.last = now)]);
      for (let n = hurts.length - 1; n >= 0; n--) if (hurts[n][0] === who.id || hurts[n][0] === c.one?.id) c.told.push([k, 'hurt', ...hurts.splice(n, 1)[0].slice(1)]);
      if (k === FIGHT - 1) c.note(`${way}, ${far} blocks`, { path: c.path, told: c.told });
    },
  };
});
const third = second + FIGHT * 2 + 10;
// Two players: Placer1 beside BDSSweep, Placer3 beside Placer2. [first one's distance and turn, second one's].
const PAIRS = [[[4, 0], [8, 0]], [[4, 180], [8, 0]], [[4, 0], [8, 180]], [[4, 180], [8, 180]], [[8, 180], [4, 0]], [[8, 0], [4, 180]], [[6, 180], [6, 0]], [[6, 0], [6, 180]], [[4, 180], [20, 0]], [[10, 180], [11, 0]]];
for (const [i, a, b] of [[0, PLAYERS[0], PLAYERS[1]], [2, PLAYERS[2], PLAYERS[3]]]) {
  scenarios[`pairs ${i}`] = {
    origin: [SPOTS[i][0], -60, SPOTS[i][1]],
    shift: third,
    ticks: PAIRS.length * 40 + 60,
    each(c, t) {
      if (t === 0) {
        calm(c, a);
        stand(c, b, [2.5, 0, 0.5]);
      }
      if (t < 60) return;
      const pair = PAIRS[Math.floor((t - 60) / 40)];
      const k = (t - 60) % 40;
      if (k === 0) {
        sweep(c);
        place(c, a, [-0.5, 0, 0.5]);
        place(c, b, [1.5, 0, 0.5]);
      }
      if (k === 4) angry(c, 5.5);
      if (k === 18) {
        // The creaking in the middle, the two on opposite sides of it.
        c.one.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 25.5 });
        place(c, a, [0.5, 0, 25.5 - pair[0][0]], pair[0][1]);
        place(c, b, [0.5, 0, 25.5 + pair[1][0]], 180 + pair[1][1]);
        c.seen = [];
      }
      if (k > 18) c.seen.push([mood(c), attempt(() => c.one.target?.name) ?? 'none']);
      if (k === 39) c.note(`first ${pair[0].join(' off, turned ')}; second ${pair[1].join(' off, turned ')}`, c.seen);
    },
  };
}
