// How soon a rabbit and a fox go for a garden, by how much is ripe in it: one plant is found once in minutes.
import { attempt, each, place } from './animals.js';
const S = {};
const plants = { rabbit: ['carrots', { growth: 7 }, 'farmland'], fox: ['sweet_berry_bush', { growth: 3 }, 'grass_block'] };
for (const [kind, [block, states, soil]] of Object.entries(plants)) for (const side of [1, 3, 6, 10]) S[`${kind} ${side * side}`] = { repeat: side === 1 ? 2 : 4, time: 18000, ticks: 1200, build: (a) => {
  for (let x = 0; x < side; x++) for (let z = 0; z < side; z++) { a.set([5 + x, -1, 5 + z], soil); a.set([5 + x, 0, 5 + z], block, states); }
}, run: async (a) => {
  const m = await a.grown(kind, [2, 0, 2], { label: 'mob' }); await a.wait(1); a.note('start');
  const count = () => { let n = 0; for (let x = 0; x < side; x++) for (let z = 0; z < side; z++) { const g = a.block([5 + x, 0, 5 + z])?.permutation.getState('growth') ?? 0; n += g === states.growth ? 1 : 0; } return n; };
  await each(a, 1190, (i) => { if (i % 5 === 0) a.change('garden', 'ripe', count()); });
} };
export const scenarios = S;
