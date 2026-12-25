// L5: what a ticking area of 3 x 3 chunks keeps alive without any player, in each dimension: its middle, its
// corner, and one and two chunks outside. Mobs in the middle: whether any vanish, and whether new ones come.
import { chunk } from './kinds.js';

const AREAS = { overworld: [32, -64], nether: [32, 96], the_end: [32, 96] };
const summon = (c) => {
  for (let i = 0; i < 6; i++) for (const mob of ['zombie', 'cow']) c.summon(mob, [2 + 2 * i, 4, mob === 'cow' ? 13 : 15]);
};
export const options = {
  settle: 100,
  rules: ['randomtickspeed 200', 'domobspawning true', 'dodaylightcycle false'],
  areas: [],
  time: 'midnight',
};
export const scenarios = {};
for (const [dimension, [corner, y]] of Object.entries(AREAS)) {
  const floor = (c) => {
    c.fill([0, 4, 0], [15, 14, 15], 'air');
    c.fill([0, 3, 0], [15, 3, 15], 'stone');
  };
  const spots = { middle: [48, 48], corner: [32, 32], outside1: [80, 48], outside2: [96, 48] };
  for (const [name, [x, z]] of Object.entries(spots))
    scenarios[`${dimension}_${name}`] = {
      ...chunk([x, y, z], { dimension, floor, start: 150, ticks: 900}),
      build() {},
    };
  // The area is made, and the chunks are built on once they are there.
  const middle = scenarios[`${dimension}_middle`];
  middle.at = { ...middle.at, 0: (c) => c.run(`tickingarea add ${corner} 0 ${corner} ${corner + 47} 0 ${corner + 47} area_${dimension} true`) };
  for (const name of Object.keys(spots)) {
    const scenario = scenarios[`${dimension}_${name}`];
    const { build } = chunk([0, 0, 0], { floor });
    scenario.at = { ...scenario.at, 100: build };
  }
  // After the lit TNT is gone.
  for (const t of [300, 310, 890]) {
    middle.at[t] = (c) => {
      if (t === 300) return summon(c);
      const all = {};
      for (const entity of c.dimension.getEntities()) all[entity.typeId.slice(10)] = (all[entity.typeId.slice(10)] ?? 0) + 1;
      c.note('entities', all);
    };
  }
}
