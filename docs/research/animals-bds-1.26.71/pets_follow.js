// When a pet walks to its owner, when it teleports, where it lands and how often it looks for a way.
import { attempt, each, far, pet, place, round } from './animals.js';
const S = {};
// The pets' positions are recorded every tick: the scenario only sets the places.
for (const kind of ['wolf', 'cat']) for (const d of [9.5, 10.2, 13, 14, 15, 16, 17, 20])
  S[`off ${kind} ${d}`] = { size: [32, 6, 16], run: async (a) => {
    const p = a.player([4, 0, 8], { label: 'owner' });
    const m = await pet(a, kind, [6, 0, 8], p, 'pet', kind === 'wolf');
    a.note('off'); place(a, m, [4.5 + d, 0, 8.5]);
    await a.wait(80);
  } };
export const scenarios = S;
