// T2, C15 and C16: how far around a spawn point does land stay that was loaded once? Each player walks from the middle of its place
// east, west, south, north and to two corners, chunk by chunk, and leaves an armor stand in each; then all go 5,000 blocks away, and
// the stands that a script still finds show the chunks that stayed.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const { players, things } = shared;
const HOME = [-6000, -60, -6000];
export const options = { players, stand: players.map(() => HOME), settle: 40, areas: [], live: true };
const place = (i) => [2000 + 2000 * i, 4000];
const FAR = 11;
const WAYS = [[1, 0], [-1, 0], [0, 1], [0, -1], [1, 1], [-1, -1]];
// `ring`: once around at 7 chunks, for the corners.
const R = 7;
const side = Array.from({ length: 2 * R }, (_, n) => n - R);
const RING = [[0, 0], ...side.map((n) => [n, -R]), ...side.map((n) => [R, n]), ...side.map((n) => [-n, R]), ...side.map((n) => [-R, -n])];
const PATH = shared.ring ? RING : [[0, 0], ...WAYS.flatMap(([dx, dz]) => [...Array.from({ length: FAR }, (_, n) => [dx * (n + 1), dz * (n + 1)]), [0, 0]])];
const STEP = 14;
const START = 60;
const LEAVE = START + PATH.length * STEP + 20;
const stands = things.map(() => new Map());
const at = (i, dx, dz, y = -60) => `${place(i)[0] + dx * 16 + 8} ${y} ${place(i)[1] + dz * 16 + 8}`;
const left = (i) => [...stands[i]].filter(([, id]) => world.getEntity(id)).map(([key]) => key.split(' ').map(Number));
export const scenarios = {
  box: {
    origin: HOME,
    unloaded: true,
    ticks: LEAVE + shared.after + 5,
    build(c) {
      c.run('gamemode creative @a');
      c.run(`spawnpoint @a ${HOME.join(' ')}`);
    },
    each(c, t) {
      if (t === 0) things.forEach((_, i) => c.run(`tp ${players[i]} ${at(i, 0, 0)} -90 40`));
      if (t === 40) things.forEach((name, i) => {
        if (name.includes('spawn point')) c.run(`spawnpoint ${players[i]} ${at(i, 0, 0)}`);
        if (name.includes('map')) c.run(`give ${players[i]} filled_map`);
        if (name.includes('frame')) {
          c.run(`setblock ${place(i)[0] + 11} -60 ${place(i)[1] + 8} stone`);
          c.run(`setblock ${place(i)[0] + 10} -60 ${place(i)[1] + 8} frame ["facing_direction"=4]`);
          c.order(players[i], 'select 0');
        }
      });
      if (t === 52) things.forEach((name, i) => name.includes('frame') && c.order(players[i], `use-on ${place(i)[0] + 10} -60 ${place(i)[1] + 8} 4`));
      const n = (t - START) / STEP;
      if (Number.isInteger(n) && n >= 0 && n < PATH.length) things.forEach((_, i) => c.run(`tp ${players[i]} ${at(i, ...PATH[n])} -90 40`));
      const m = (t - START - STEP + 1) / STEP;
      if (Number.isInteger(m) && m >= 0 && m < PATH.length) things.forEach((_, i) => {
        const [dx, dz] = PATH[m];
        if (stands[i].has(`${dx} ${dz}`)) return;
        try {
          stands[i].set(`${dx} ${dz}`, c.dimension.spawnEntity('minecraft:armor_stand', { x: place(i)[0] + dx * 16 + 5, y: -60, z: place(i)[1] + dz * 16 + 5 }).id);
        } catch (error) {
          c.note(`${things[i]}: no stand`, [dx, dz]);
        }
      });
      if (t === LEAVE) things.forEach((name, i) => {
        c.note(`${name}: when all leave`, left(i));
        c.run(`tp ${players[i]} ${HOME.join(' ')}`);
      });
      for (const after of [20, shared.after]) if (t === LEAVE + after) things.forEach((name, i) => c.note(`${name}: after ${after} ticks`, left(i)));
    },
  },
};
