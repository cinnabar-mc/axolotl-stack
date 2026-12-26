// Tamed cats left alone among chests, beds and burning furnaces for five minutes: does one ever sit down on them?
import { attempt, pet, round } from './animals.js';
export const scenarios = { cats: { repeat: 32, ticks: 6000, build: (a) => {
  for (const [x, z, b] of [[3, 3, 'chest'], [12, 3, 'lit_furnace'], [3, 12, 'chest'], [12, 12, 'lit_furnace'], [8, 3, 'chest'], [8, 12, 'lit_furnace']]) a.set([x, 0, z], b);
  a.run(`setblock ${a.text([5, 0, 7])} bed["direction"=1,"head_piece_bit"=false]`, false); a.run(`setblock ${a.text([11, 0, 7])} bed["direction"=1,"head_piece_bit"=false]`, false);
}, run: async (a) => {
  const p = a.player([8, 0, 0], { label: 'owner' }); const m = await pet(a, 'cat', [8, 0, 8], p, 'cat'); let up = 0; const rests = [];
  a.read = () => {}; // Only what is noted: the way of a cat over five minutes is long.
  for (let i = 0; i < 5950; i++) { await a.wait(1); if (m.location.y - a.origin.y > 0.4 && m.isOnGround) up++; else { if (up > 60) rests.push([i, up, a.local(m.location).map(round)]); up = 0; } }
  a.note('rests', [rests, up]);
} } };
