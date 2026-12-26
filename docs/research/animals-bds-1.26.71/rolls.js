// How often a playful panda rolls: on open ground, in a narrow pen, on a pillar, and as a cub. A roll is four hops
// that only it makes: `vel` rises to 0.27 from the ground.
import { attempt, each, place } from './animals.js';
const S = {};
const panda = async (a, at, gene, baby) => { for (let i = 0; i < 80; i++) { const m = a.dimension.spawnEntity('minecraft:panda', a.middle(at), { initialPersistence: true, ...(baby && { spawnEvent: 'minecraft:entity_born' }) }); await a.wait(2); if ((attempt(() => m.getComponent('minecraft:variant')?.value) ?? 0) === 0 && Boolean(m.getComponent('minecraft:is_baby')) === baby) { a.note('is', a.label(m, 'panda')); if (gene) m.triggerEvent(gene); return m; } m.remove(); } };
const roll = (build, repeat, keep, baby = false) => ({ repeat, ticks: 1100, build, run: async (a) => { const m = await panda(a, [8, 4, 8], baby ? null : 'minecraft:panda_playful', baby); if (keep) await each(a, 1050, () => { if (Math.hypot(m.location.x - a.origin.x - 8.5, m.location.z - a.origin.z - 8.5) > 4) place(a, m, [8.5, 0, 8.5]); }); } });
S['open'] = roll(null, 10, true);
S['pit 3'] = roll((a) => { a.fill([6, 0, 6], [10, 5, 10], 'glass'); a.fill([7, 0, 7], [9, 5, 9], 'air'); }, 10);
S['pit 2'] = roll((a) => { a.fill([6, 0, 6], [10, 5, 10], 'glass'); a.fill([7, 0, 7], [8, 5, 8], 'air'); a.set([8, 0, 8], 'air'); }, 6);
S['pillar'] = roll((a) => a.fill([7, 0, 7], [9, 3, 9], 'stone'), 6);
export const scenarios = S;
