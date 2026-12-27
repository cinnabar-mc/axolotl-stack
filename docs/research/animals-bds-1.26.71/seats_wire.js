// The same as seats_long, for a recording client: does a tamed cat ever show SITTING on a chest, furnace or bed?
import { attempt } from './animals.js';
export const scenarios = { seats: { size: [54, 8, 54], ticks: 6000, each: (a) => a.mark(`t${a.t}`), build: (a) => {
  for (let i = 8; i < 54; i += 9) { a.fill([i, 0, 0], [i, 2, 53], 'glass'); a.fill([0, 0, i], [53, 2, i], 'glass'); }
  for (let x = 0; x < 54; x += 9) for (let z = 0; z < 54; z += 9) { a.set([x + 1, 0, z + 1], 'chest'); a.set([x + 5, 0, z + 1], 'lit_furnace'); a.set([x + 1, 0, z + 5], 'lit_furnace'); a.run(`setblock ${a.text([x + 5, 0, z + 5])} bed["direction"=1,"head_piece_bit"=false]`, false); }
}, run: async (a) => {
  a.observer([27, 12, 27]); const p = a.player([27, 3, 27], { label: 'owner' }); p.setGameMode('Creative'); p.fly(); a.read = () => {};
  for (let i = 0; i < 36; i++) { const m = await a.grown('cat', [(i % 6) * 9 + 3, 0, Math.floor(i / 6) * 9 + 3], { label: `cat${i}` }); a.note('id', [`cat${i}`, m.id]); m.getComponent('minecraft:tameable').tame(p); }
  await a.wait(5); for (const m of a.dimension.getEntities({ type: 'minecraft:cat' })) { p.interactWithEntity(m); }
  await a.wait(5900);
} } };
