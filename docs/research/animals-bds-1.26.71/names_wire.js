// When a client is told that a baby has the voice of one (`ambient.baby`): babies born on different ticks.
import { attempt } from './animals.js';
export const scenarios = { names: { size: [48, 6, 48], each: (a) => a.mark(`t${a.t}`), run: async (a) => {
  a.observer([24, 8, 24]); let n = 0;
  for (let i = 0; i < 9; i++) { for (const k of ['panda', 'pig', 'chicken', 'polar_bear', 'cat', 'wolf']) { const m = a.dimension.spawnEntity(`minecraft:${k}`, a.middle([2 + i * 5, 0, 2 + (n++ % 6) * 7]), { initialPersistence: true, spawnEvent: 'minecraft:entity_born' }); a.note('id', [`${k}@${a.t}`, m.id]); } await a.wait(13); }
  await a.wait(200);
} } };
