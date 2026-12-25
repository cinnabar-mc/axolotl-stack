// T2, C15 and C16: how long does a place stay loaded when its player has gone? Everyone leaves in the same tick; an armor stand in the
// chunk of each, which has ticked, is found by its id until the chunk goes.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const { players, things } = shared;
const HOME = [-3000, -60, -3000];
export const options = { players, stand: players.map(() => HOME), settle: 40, areas: [], live: true };
const place = (i) => [2000 + 1000 * i, 2000];
const at = (i, dx = 0, dz = 0) => `${place(i)[0] + dx} -60 ${place(i)[1] + dz}`;
const LEAVE = shared.leave;
const CLICK = shared.click;
const nether = () => world.getDimension('nether');
const high = (i, dx = 0, dy = 0, dz = 0) => `${place(i)[0] + dx} ${101 + dy} ${place(i)[1] + dz}`;
const DO = {
  'nothing': () => {},
  'a map taken along': (c, i) => c.run(`give ${players[i]} filled_map`),
  'a map in a frame': (c, i) => {
    c.run(`setblock ${at(i, 5)} stone`);
    c.run(`setblock ${at(i, 4)} frame ["facing_direction"=4]`);
    c.run(`give ${players[i]} filled_map`);
    c.order(players[i], 'select 0');
    c.click = { i, order: `use-on ${at(i, 4)} 4` };
  },
  'the own bed': (c, i) => {
    c.player(players[i]).getComponent('minecraft:inventory').container.setItem(0, c.item('bed'));
    c.order(players[i], 'select 0');
    c.first = { i, order: `use-on ${at(i, 4, -1).replace('-60', '-61')} 1` };
    c.click = { i, order: `use-on ${at(i, 4, -1)} 1` };
  },
  'the own respawn anchor': (c, i) => {
    c.click = { i, order: `use-on ${high(i, 4)} 4` };
  },
  'the own spawn point': (c, i) => c.run(`spawnpoint ${players[i]} ${at(i, 4, 4)}`),
};
const stands = [];
const gone = [];
export const scenarios = {
  [things.join(' + ')]: {
    origin: HOME,
    unloaded: true,
    ticks: LEAVE + shared.ticks,
    build(c) {
      c.run('gamemode creative @a');
      // Nobody's spawn point is where nobody expects it.
      c.run(`spawnpoint @a ${HOME.join(' ')}`);
    },
    each(c, t) {
      if (t === 0) things.forEach((name, i) => c.run(name.includes('anchor') ? `execute in nether run tp ${players[i]} ${high(i, 2)}` : `tp ${players[i]} ${at(i, 2, 0)} -90 40`));
      // The Nether is rock there: a room of glass with a charged anchor.
      if (t === 100) things.forEach((name, i) => {
        if (!name.includes('anchor')) return;
        nether().runCommand(`fill ${high(i, 0, -1, -2)} ${high(i, 6, 3, 2)} glass`);
        nether().runCommand(`fill ${high(i, 1, 0, -1)} ${high(i, 5, 2, 1)} air`);
        nether().runCommand(`setblock ${high(i, 4)} respawn_anchor ["respawn_anchor_charge"=2]`);
        c.run(`execute in nether run tp ${players[i]} ${high(i, 2)} -90 30`);
        stands[i] = nether().spawnEntity('minecraft:armor_stand', { x: place(i)[0] + 2.5, y: 101, z: place(i)[1] + 1.5 }).id;
      });
      if (t === 60) things.forEach((name, i) => {
        if (!name.includes('anchor')) stands[i] = c.dimension.spawnEntity('minecraft:armor_stand', { x: place(i)[0] + 8, y: -60, z: 2008 }).id;
        DO[name](c, i);
      });
      if (t === CLICK - 20 && c.first) c.order(players[c.first.i], c.first.order);
      if (t === CLICK && c.click) c.order(players[c.click.i], c.click.order);
      if (t === LEAVE - 5) things.forEach((name, i) => {
        if (name.includes('frame')) c.note('frame', c.dimension.getBlock({ x: place(i)[0] + 4, y: -60, z: 2000 }).permutation.getState('item_frame_map_bit'));
        const point = c.player(players[i]).getSpawnPoint();
        c.note(`${name}: spawn point`, point && [point.dimension.id.slice(10), point.x - place(i)[0], point.y, point.z - place(i)[1]]);
      });
      if (t === LEAVE) things.forEach((_, i) => c.run(`execute in overworld run tp ${players[i]} ${HOME.join(' ')}`));
      if (t <= LEAVE + 1) return;
      things.forEach((name, i) => {
        if (gone[i] || world.getEntity(stands[i])) return;
        gone[i] = true;
        c.note(name, t - LEAVE);
      });
      if (t === LEAVE + shared.ticks - 1) things.forEach((name, i) => !gone[i] && c.note(name, `still loaded after ${shared.ticks}`));
    },
    over: () => things.every((_, i) => gone[i]),
  },
};
