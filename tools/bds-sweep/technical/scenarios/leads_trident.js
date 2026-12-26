// T2, B11: a trident stands in the top of a block, some sixteenths from its edges, and a piston pushes the block north, south, east or
// west. Does the trident go along, stick anew, stay behind or fall? 20 ticks later the block where it now is becomes glass, then
// air: what holds it? Four players throw straight down from a sheet of glass, one for each way.
import { shared } from './shared.js';

const { players } = shared;
// The way it pushes: the piston's direction, and the axis and sign of the push.
const WAYS = { east: [4, 'x', 1], west: [5, 'x', -1], south: [2, 'z', 1], north: [3, 'z', -1] };
const names = Object.keys(WAYS);
const OFF = [1, 2, 4, 8, 12, 14, 15];
const EACH = 130;
export const options = { players, stand: players.map((_, i) => [8.5 + 16 * i, -60, 8.5]), settle: 60, live: true };
export const scenarios = {};
const round = (n) => Math.round(n * 1e3) / 1e3;
names.forEach((way, i) => {
  const [facing, axis, sign] = WAYS[way];
  const who = players[i];
  scenarios[way] = {
    origin: [8 + 16 * i, -60, 8],
    ticks: OFF.length * EACH,
    build: (c) => c.run(`gamemode survival ${who}`),
    each(c, t) {
      const off = OFF[Math.floor(t / EACH)];
      const k = t % EACH;
      const along = (n) => (axis === 'x' ? [n, 0, 0] : [0, 0, n]);
      const key = `${off}/16`;
      if (k === 0) {
        for (const e of c.dimension.getEntities({ type: 'minecraft:thrown_trident', location: c.at([0, 0, 0]), maxDistance: 8 })) e.remove();
        c.fill([-4, 0, -4], [4, 8, 4], 'air');
        c.set([0, 0, 0], 'stone');
        c.set(along(-sign), 'piston', { facing_direction: facing });
        // Beside the block, across the push: the thrower stands on its edge.
        c.set(axis === 'x' ? [0, 3, -1] : [-1, 3, 0], 'glass');
        const { x, y, z } = c.at([0, 4, 0]);
        const [px, pz] = axis === 'x' ? [x + off / 16, z + 0.2] : [x + 0.2, z + off / 16];
        c.run(`tp ${who} ${px} ${y} ${pz} 0 90`);
        c.player(who).getComponent('minecraft:inventory').container.setItem(0, c.item('trident'));
        c.order(who, 'select 0');
        c.order(who, 'look 0 90');
      }
      const tell = (text) => c.run(`tellraw ${who} {"rawtext":[{"text":"bds-sweep:${text}"}]}`);
      if (k === 15) tell('use');
      if (k === 35) tell('release-item');
      const one = c.dimension.getEntities({ type: 'minecraft:thrown_trident', location: c.at([0, 1, 0]), maxDistance: 6 })[0];
      const at = one && [round(one.location.x - c.origin.x), round(one.location.y - c.origin.y), round(one.location.z - c.origin.z)];
      if (k === 60) {
        c.note(`${key} stands`, at ?? 'no trident');
        c.last = JSON.stringify(at);
        c.set(along(-2 * sign), 'redstone_block');
      }
      if (k > 60 && JSON.stringify(at) !== c.last) {
        c.note(`${key} moves`, [k - 60, at ?? 'gone']);
        c.last = JSON.stringify(at);
      }
      if (k === 80 || k === 95) {
        const under = at ? [Math.floor(at[0]), 0, Math.floor(at[2])] : along(sign);
        c.note(`${key} on`, [k - 60, c.describe(under).split('[')[0], under]);
        c.set(along(sign), k === 80 ? 'glass' : 'air');
      }
    },
  };
});
