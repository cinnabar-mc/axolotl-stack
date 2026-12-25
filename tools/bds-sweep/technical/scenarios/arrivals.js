// T2, C15 and C16: which chunks are loaded without ticking? Neither commands, scripts nor actors show one that never ticked, and the files
// hold only what changed. But a chunk that is there ticks at once when a player comes, and one that has to be generated does
// not. A scout is put some chunks (`OFF`) east and south of the middle of one place after another in natural terrain, and how many ticks each
// chunk around it needs is noted: where an area ends, the times jump. The control is the home of the other players: what is around them and
// does not tick is there at once.
import { shared } from './shared.js';

const Y = 200;
const HOME = [-6000, Y, -6000];
const { players, places } = shared;
const SCOUT = players.at(-1);
export const options = { players, stand: players.map(() => HOME), settle: 100, areas: [], live: true };
const at = (n, dx = 0) => `${places[n][1] + 8 + dx} ${Y} ${places[n][2] + 8}`;
const visited = places.map((_, n) => n).filter((n) => places[n][3] !== undefined && places[n][4]);
const who = (n) => players[places[n][3]];
const numbered = (text) => places.findIndex(([name]) => name.includes(text));
const LOOK = 160;
const FROM = 900;
const reached = (c, x, z) => {
  try {
    return !!c.dimension.getBlock({ x, y: Y, z });
  } catch (error) {
    return false;
  }
};
export const scenarios = {
  arrivals: {
    origin: HOME,
    unloaded: true,
    ticks: FROM + places.length * LOOK + 5,
    build() {},
    each(c, t) {
      if (t === 0) {
        c.run('gamemode creative @a');
        const [far, own] = [numbered('never there'), numbered('own spawn point')];
        c.run(`spawnpoint ${who(far)} ${at(far)}`);
        c.run(`setworldspawn ${at(numbered('world spawn'))}`);
        for (const n of visited) c.run(`tp ${who(n)} ${at(n)} -90 60`);
        c.own = own;
      }
      if (t === 200) for (const n of visited) {
        c.run(`fill ${places[n][1] + 6} ${Y - 1} ${places[n][2] + 6} ${places[n][1] + 12} ${Y - 1} ${places[n][2] + 10} stone`);
        c.run(`tp ${who(n)} ${at(n)} -90 60`);
      }
      const [framed, taken] = [numbered('in a frame'), numbered('taken along')];
      if (t === 220) {
        for (const n of [framed, taken]) c.run(`give ${who(n)} filled_map`);
        c.run(`setblock ${at(framed, 2)} stone`);
        c.run(`setblock ${at(framed, 1)} frame ["facing_direction"=4]`);
        c.order(who(framed), 'select 0');
        c.run(`spawnpoint ${who(c.own)} ${at(c.own)}`);
      }
      if (t === 250) c.order(who(framed), `use-on ${at(framed, 1)} 4`);
      if (t === 300) {
        c.note('the frame', c.dimension.getBlock({ x: places[framed][1] + 9, y: Y, z: places[framed][2] + 8 }).permutation.getState('item_frame_map_bit'));
        for (const n of visited) c.run(`tp ${who(n)} ${HOME.join(' ')}`);
      }
      const n = Math.floor((t - FROM) / LOOK);
      if (n < 0 || n >= places.length) return;
      const k = (t - FROM) % LOOK;
      const [name, x, z] = places[n];
      if (k === 0) {
        c.first = {};
        c.run(`tp ${SCOUT} ${x + shared.off * 16 + 8} ${Y} ${z + shared.off * 16 + 8}`);
      } else for (let dx = shared.off - 4; dx <= shared.off + 4; dx++) for (let dz = shared.off - 4; dz <= shared.off + 4; dz++) {
        const key = `${dx} ${dz}`;
        if (!(key in c.first) && reached(c, x + dx * 16 + 8, z + dz * 16 + 8)) c.first[key] = k;
      }
      if (k === LOOK - 1) c.note(name, c.first);
    },
  },
};
