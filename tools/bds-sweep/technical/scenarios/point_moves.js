// T2, C15: what the land kept for an own spawn point does when the point moves, is cleared, when its player walks away on foot or is in
// another dimension; and what a zombie there does. Every player is at a place of natural terrain that has ticked, with an
// armor stand in the chunks that are watched; at the end a scout comes to the points nobody ever was at.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const Y = 200;
const HOME = [-6000, Y, -6000];
const { players } = shared;
const SCOUT = players.at(-1);
export const options = { players, stand: players.map(() => HOME), settle: 100, areas: [], live: true };
const WHO = ['moved', 'cleared', 'walks away', 'in the Nether', 'zombie'];
const spot = (n) => [4000 + 4000 * n, 4000];
const NEW = [4000, 12000];
const NETHER_NEW = [12000, 12000];
const tp = (c, who, x, z, more = '') => c.run(`execute in overworld run tp ${who} ${x} ${Y} ${z} ${more}`);
const point = (c, who, [x, z]) => c.run(`spawnpoint ${who} ${x + 8} ${Y} ${z + 8}`);
const LEAVE = 320;
const CHANGE = 700;
const END = 3200;
const LOOK = 160;
const watched = [];
const reached = (c, x, z) => {
  try {
    return !!c.dimension.getBlock({ x, y: Y, z });
  } catch (error) {
    return false;
  }
};
const watch = (c, name, x, z, kind = 'armor_stand') => watched.push({ name, id: c.dimension.spawnEntity(`minecraft:${kind}`, { x: x + 0.5, y: Y, z: z + 0.5 }).id });
export const scenarios = {
  points: {
    origin: HOME,
    unloaded: true,
    ticks: END + 2 * LOOK + 5,
    build: (c) => c.run('gamemode creative @a'),
    each(c, t) {
      if (t === 0) WHO.forEach((_, n) => tp(c, players[n], spot(n)[0] + 8, spot(n)[1] + 8));
      if (t === 220) WHO.forEach((name, n) => {
        const [x, z] = spot(n);
        c.run(`fill ${x + 2} ${Y - 1} ${z + 2} ${x + 13} ${Y - 1} ${z + 13} stone`);
        tp(c, players[n], x + 8, z + 8);
        watch(c, name, x + 4, z + 4);
        point(c, players[n], spot(n));
        if (name === 'zombie') watch(c, 'the zombie itself', x + 10, z + 4, 'zombie');
      });
      if (t === LEAVE) WHO.forEach((name, n) => {
        if (name === 'walks away') return;
        if (name === 'in the Nether') return c.run(`execute in nether run tp ${players[n]} 300 120 300`);
        tp(c, players[n], ...[HOME[0], HOME[2]]);
      });
      // On foot: 2 chunks every 40 ticks, a stand every 6 chunks.
      const step = (t - LEAVE) / 40;
      if (Number.isInteger(step) && step >= 1 && step <= 12) {
        const [x, z] = spot(2);
        tp(c, players[2], x + step * 32 + 8, z + 8);
        if (step % 3 === 0) c.standing = [t + 30, x + step * 32 + 8, z + 8, step * 2];
      }
      if (c.standing?.[0] === t) {
        const [, x, z, far] = c.standing;
        c.run(`fill ${x - 3} ${Y - 1} ${z - 3} ${x + 3} ${Y - 1} ${z + 3} stone`);
        watch(c, `${far} chunks along the way`, x, z);
      }
      if (t === LEAVE + 540) tp(c, players[2], HOME[0], HOME[2]);
      if (t === CHANGE) {
        c.note('step', 'the points change');
        point(c, players[0], NEW);
        c.run(`clearspawnpoint ${players[1]}`);
      }
      if (t === CHANGE + 400) point(c, players[3], NETHER_NEW);
      if (t > LEAVE + 1 && t < END) for (const one of watched) {
        const there = !!world.getEntity(one.id);
        if (there !== one.there && (one.there !== undefined || !there)) c.note(one.name, [there ? 'there again' : 'gone', t]);
        one.there = there;
      }
      if (t === END - 1) {
        c.note('still there', watched.filter((one) => world.getEntity(one.id)).map((one) => one.name));
        c.note('where they are', players.map((name) => c.player(name)?.dimension.id.slice(10) ?? 'gone'));
      }
      const n = Math.floor((t - END) / LOOK);
      if (n < 0 || n > 1) return;
      const [x, z] = [NEW, NETHER_NEW][n];
      const k = (t - END) % LOOK;
      if (k === 0) (c.first = {}), tp(c, SCOUT, x + 8, z + 8);
      else for (let dx = -4; dx <= 4; dx++) for (let dz = -4; dz <= 4; dz++) if (!(`${dx} ${dz}` in c.first) && reached(c, x + dx * 16 + 8, z + dz * 16 + 8)) c.first[`${dx} ${dz}`] = k;
      if (k === LOOK - 1) c.note(['the new point, nobody was there', 'a point set while its player is in the Nether, nobody was there'][n], c.first);
    },
  },
};
