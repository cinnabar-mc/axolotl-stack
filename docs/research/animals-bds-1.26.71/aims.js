// Where a player looks who hits a filled sulfur cube, and where it goes: `on` the cube (across, up from its foot), from how
// far, on level ground, from a block up, and looking away.
import { place } from './animals.js';
import { fill, grown } from './cubes.js';
const S = {};
const hit = (name, from, aim, item = 'clay') => { S[`aim ${name}`] = { size: [16, 8, 16], run: async (a) => {
  const m = grown(a, [8, 0, 8]); await a.wait(2); fill(a, item); await a.wait(20); place(a, m, [8.5, 0, 8.5]);
  if (from[1] > 0) a.set([Math.floor(from[0]), from[1] - 1, Math.floor(from[2])], 'stone');
  const p = a.player([Math.floor(from[0]), from[1], Math.floor(from[2])], { label: 'player' }); await a.wait(3);
  p.lookAtLocation(a.at(aim)); a.hold(p, 'iron_sword'); await a.wait(4);
  a.note('eye', a.local(p.getHeadLocation())); a.note('view', p.getViewDirection()); a.note('go', a.local(m.location)); p.attackEntity(m); await a.wait(5);
} }; };
for (const up of [0, 0.15, 0.3, 0.49, 0.7, 0.85, 0.97]) hit(`up ${up}`, [6, 0, 8], [8.02, up, 8.5]);
for (const by of [-0.4, -0.2, 0.2, 0.4]) hit(`by ${by}`, [6, 0, 8], [8.02, 0.49, 8.5 + by]);
for (const x of [7, 5]) for (const up of [0.1, 0.49, 0.8]) hit(`from ${x} up ${up}`, [x, 0, 8], [8.02, up, 8.5]);
for (const up of [0.2, 0.6]) hit(`corner up ${up}`, [6, 0, 6], [8.02, up, 8.3]);
for (const x of [8.1, 8.3, 8.5, 8.8]) hit(`top ${x}`, [6, 2, 8], [x, 0.98, 8.5]);
hit('away', [6, 0, 8], [6.5, 1.62, 14]); hit('back', [6, 0, 8], [0, 1.62, 8.5]); hit('over', [6, 0, 8], [8.5, 1.8, 8.5]);
hit('wood', [6, 0, 8], [8.02, 0.49, 8.5], 'oak_planks'); hit('ice', [6, 0, 8], [8.02, 0.49, 8.5], 'packed_ice');
export const scenarios = S;
