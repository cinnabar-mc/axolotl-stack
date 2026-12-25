// M9: foxes by night, when they hunt and look for berries. Pens as in `wilds`.
import { hold } from './actors.js';
import { loot, pens, put, way } from './pens.js';

export const options = { spacing: 16, columns: 28, settle: 20, first: [8, 8], time: 'midnight', rules: ['mobgriefing true', 'domobloot true'] };
export const scenarios = {};
const add = pens(scenarios);

for (const [name, height] of [['level', 0], ['a block up', 1]])
  for (const copy of [1, 2, 3, 4, 5, 6])
    add(`fox and chicken, ${name} ${copy}`, 500, {
      build: (c) => height && c.fill([2, 0, -7], [6, 0, 6], 'stone'),
      act: { 2: (c) => ((c.one = put(c, 'fox', 'fox', [-5.5, 0, 0.5])), (c.prey = put(c, 'chicken', 'chicken', [4.5, height, 0.5], { still: true }))) },
      each: (c) => (c.prey.isValid && hold(c, c.prey, { x: 4.5, y: height, z: 0.5 }), way(c, 'fox', c.one), loot(c)),
    });
for (const growth of [3, 2, 1])
  for (const copy of [1, 2])
    add(`fox and berries ${growth} ${copy}`, 1500, {
      floor: 'grass_block',
      build: (c) => [[3, -3], [3, 0], [3, 3]].forEach(([x, z]) => c.set([x, 0, z], 'sweet_berry_bush', { growth })),
      act: { 2: (c) => (c.one = put(c, 'fox', 'fox', [-4.5, 0, 0.5])) },
      each: (c) => ([[3, -3], [3, 0], [3, 3]].forEach(([x, z]) => c.change(`${x} ${z}`, c.describe([x, 0, z]))), loot(c)),
    });
