// A dispenser in the last chunk that ticks, with shears, and before it a mob in the loaded chunk beside, which does not
// (reported by the Helix project's public issues; asked here of BDS 1.26.51). It fires SHOTS times; then the chunk ticks
// again and everything is counted. `BORDER=off` plays the same with both chunks ticking.
import { shared } from './shared.js';

const MOBS = { sheep: 'sheep', mooshroom: 'mooshroom', 'snow golem': 'snow_golem', bogged: 'bogged' };
const SHOTS = 6;
const AWAY = 40;
const BACK = 140;
const mobs = Object.entries(MOBS);
export const options = {
  areas: [[0, 0, 15, mobs.length * 2 * 16 - 1], [16, 0, 31, mobs.length * 2 * 16 - 1]],
  settle: 40,
  rules: ['domobloot true'],
};
export const scenarios = {};
const count = (c) => {
  const items = {};
  for (const e of c.dimension.getEntities({ type: 'minecraft:item', location: c.at([8, 0, 8]), maxDistance: 14 })) {
    const stack = e.getComponent('minecraft:item').itemStack;
    items[stack.typeId.slice(10)] = (items[stack.typeId.slice(10)] ?? 0) + stack.amount;
  }
  return items;
};
mobs.forEach(([name, type], m) => {
  for (let n = 0; n < 2; n++)
    scenarios[`${name} ${n}`] = {
      origin: [8, -60, (m * 2 + n) * 16],
      ticks: 190,
      build(c) {
        c.fill([7, -1, 7], [9, 3, 9], 'glass');
        c.fill([8, 0, 8], [8, 2, 8], 'air');
        c.set([7, 0, 8], 'dispenser', { facing_direction: 5 });
        // Every second pair of shears breaks at its fourth use.
        const shears = c.item('shears');
        if (n) shears.getComponent('minecraft:durability').damage = 235;
        c.container([7, 0, 8]).setItem(0, shears);
        c.summon(type, [8, 0, 8]);
      },
      at: {
        ...(shared.border ? { [AWAY]: (c) => { if (c.name === 'sheep 0') c.run('tickingarea remove tech1'); },
          [BACK]: (c) => { if (c.name === 'sheep 0') c.run(`tickingarea add 16 0 0 31 0 ${mobs.length * 2 * 16 - 1} tech1 true`); } } : {}),
        ...Object.fromEntries(Array.from({ length: SHOTS }, (_, i) => [
          [60 + 12 * i, (c) => c.set([7, 1, 8], 'redstone_block')], [66 + 12 * i, (c) => c.set([7, 1, 8], 'glass')]]).flat()),
      },
      blocks: { beside: [8, 0, 8] },
      each(c) {
        try { c.change('shears', c.container([7, 0, 8]).getItem(0)?.amount ?? 0); } catch { c.change('shears', 'away'); }
        try { c.change('items', count(c)); } catch { c.change('items', 'away'); }
        let mob = 'none';
        try {
          for (const e of c.entities([[7, 0, 7], [9, 3, 9]])) if (e.typeId === `minecraft:${type}`) mob = e.hasComponent('minecraft:is_sheared') ? 'sheared' : 'whole';
        } catch { mob = 'away'; }
        c.change('mob', mob);
      },
    };
});
