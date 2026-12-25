// What an outpost and a swamp hut bring forth at night (M13): a creative player on a platform thirty blocks aside, ten minutes of midnight. Who is there when the
// chunks come, then every actor that comes: when, where from the corner of the structure's box, by which cause, and in which company.
import { system, world } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
const [X, Y, Z] = shared.at;
export const options = { players: [P], stand: [[X, 200, Z]], settle: 20, time: 'midnight', areas: [[X - 48, Z - 48, X + 95, Z + 95]], rules: ['domobspawning true', 'mobgriefing false'] };
const born = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => born.push([entity, cause]));
const LEFT_OUT = ['minecraft:item', 'minecraft:arrow', 'minecraft:xp_orb', 'minecraft:player'];
const round = (value) => Math.round(value * 10) / 10;
export const scenarios = {
  [shared.mode]: {
    origin: [X, Y, Z],
    unloaded: true,
    ticks: 12000,
    build(c) {
      // The player falls until there is ground under it.
      c.run(`gamemode creative ${P}`);
    },
    at: {
      100(c) {
        const spot = { x: X - 20, z: Z - 20 };
        const top = c.dimension.getTopmostBlock(spot)?.location.y ?? 100;
        c.run(`fill ${spot.x - 1} ${top + 3} ${spot.z - 1} ${spot.x + 1} ${top + 3} ${spot.z + 1} barrier`, false);
        c.run(`tp ${P} ${spot.x} ${top + 4} ${spot.z}`);
        c.note('stands at', [spot.x - X, top + 4 - Y, spot.z - Z]);
      },
    },
    each(c, t) {
      const place = ({ x, y, z }) => [round(x - X), round(y - Y), round(z - Z)];
      if (t === 200) {
        c.note('there', c.dimension.getEntities({ location: { x: X - 48, y: -64, z: Z - 48 }, volume: { x: 143, y: 384, z: 143 } }).filter((e) => !LEFT_OUT.includes(e.typeId)).map((e) => [e.typeId.slice(10), ...place(e.location)]));
        born.length = 0;
      }
      if (t < 200) return;
      const come = born.splice(0).filter(([e]) => e.isValid && !LEFT_OUT.includes(e.typeId));
      if (come.length) {
        c.note('come', come.map(([e, cause]) => [e.typeId.slice(10), cause, ...place(e.location), c.dimension.getBlock({ x: e.location.x, y: e.location.y - 0.5, z: e.location.z })?.typeId.slice(10) ?? '', e.getComponent('minecraft:is_illager_captain') ? 'captain' : '', e.getComponent('minecraft:variant')?.value ?? '']));
        (c.kept ??= []).push(...come.map(([e]) => [e, t]));
      }
      if (shared.take && c.kept) c.kept = c.kept.filter(([e, since]) => (t - since < 100 ? true : (e.isValid && e.remove(), false)));
      if (t % 200 === 0) {
        const count = {};
        for (const e of c.dimension.getEntities({ location: { x: X - 48, y: -64, z: Z - 48 }, volume: { x: 143, y: 384, z: 143 } })) if (!LEFT_OUT.includes(e.typeId)) count[e.typeId.slice(10)] = (count[e.typeId.slice(10)] ?? 0) + 1;
        c.change('count', count);
      }
    },
  },
};
