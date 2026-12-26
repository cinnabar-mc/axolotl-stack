// A thunderstorm over the whole world: foxes that look for cover, worried pandas under the sky and under a roof.
import { attempt, each, place } from './animals.js';
const S = {}; const roof = (a) => a.fill([10, 4, 0], [15, 4, 15], 'stone');
for (const kind of ['fox', 'panda']) for (const [where, x] of [['sky', 4], ['roof', 13]]) S[`${kind} ${where}`] = { repeat: 4, build: roof, run: async (a) => { const m = await a.grown(kind, [x, 0, 8], { label: 'mob' }); await a.wait(2); if (kind === 'panda') m.triggerEvent('minecraft:panda_worried'); await a.wait(40); a.run('weather thunder', false); a.note('storm'); await a.wait(400); a.run('weather clear', false); } };
export const scenarios = S;
