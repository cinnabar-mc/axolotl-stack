// Sulfur cubes: what each kind of block does to their motion.
import { attempt, each, far, parts, place, round, short } from './animals.js';
// One block of every kind, by the item tags BDS sends.
export const KINDS = { bouncy: 'oak_planks', regular: 'clay', slow_bouncy: 'andesite', slow_flat: 'copper_block', fast_flat: 'carved_pumpkin', light: 'white_wool', fast_sliding: 'packed_ice', slow_sliding: 'mycelium', sticky: 'honeycomb_block', high_resistance: 'soul_sand', explosive: 'tnt', hot: 'magma' };
export const grown = (a, at, label = 'cube', event = 'minecraft:spawn_medium') => a.spawn('sulfur_cube', at, { spawnEvent: event, label });
export const box = (a) => { const { x, z } = a.at([0, 0, 0]); return `x=${x},y=-62,z=${z},dx=${a.size[0] - 1},dy=20,dz=${a.size[2] - 1}`; };
export const fill = (a, item) => a.run(`replaceitem entity @e[type=sulfur_cube,${box(a)}] slot.weapon.mainhand 0 ${item}`, false);
const S = {};
const still = async (a, m, at) => { place(a, m, at); m.clearVelocity(); await a.wait(1); };
for (const [kind, item] of [...Object.entries(KINDS), ['empty', null]]) {
  const scene = (name, size, build, act, ticks) => { S[`${name} ${kind}`] = { size, build, run: async (a) => {
    const m = grown(a, [4, 0, 8]); await a.wait(2); if (item) fill(a, item); await a.wait(25); a.note('kind', m.getProperty('minecraft:sulfur_cube_archetype')); await act(a, m); await a.wait(ticks);
  } }; };
  scene('drop', [16, 12, 16], null, async (a, m) => { place(a, m, [8.5, 6, 8.5]); a.note('go'); }, 110);
  scene('roll', [32, 8, 16], null, async (a, m) => { place(a, m, [3.5, 0, 8.5]); await a.wait(3); a.note('go'); m.applyImpulse({ x: 0.6, y: 0, z: 0 }); }, 110);
  scene('roll ice', [32, 8, 16], (a) => a.fill([0, -1, 5], [31, -1, 11], 'packed_ice'), async (a, m) => { place(a, m, [3.5, 0, 8.5]); await a.wait(3); a.note('go'); m.applyImpulse({ x: 0.4, y: 0, z: 0 }); }, 80);
  scene('fly', [32, 14, 16], null, async (a, m) => { place(a, m, [3.5, 9, 8.5]); a.note('go'); await a.wait(1); m.applyImpulse({ x: 0.6, y: 0.5, z: 0 }); }, 90);
  scene('wall', [16, 8, 16], (a) => a.fill([10, 0, 0], [10, 3, 15], 'stone'), async (a, m) => { place(a, m, [5.5, 0, 8.5]); await a.wait(3); a.note('go'); m.applyImpulse({ x: 0.8, y: 0, z: 0 }); }, 60);
  scene('water', [16, 8, 16], (a) => { a.fill([5, -3, 5], [11, -1, 11], 'water'); }, async (a, m) => { place(a, m, [8.5, 1, 8.5]); a.note('go'); }, 140);
  scene('kick walk', [32, 8, 16], null, async (a, m) => { place(a, m, [8.5, 0, 8.5]); const p = a.player([4, 0, 8], { label: 'player' }); await a.wait(5); a.note('go'); p.move(1, 0, 1); await a.wait(45); p.stopMoving(); }, 40);
  scene('kick sprint', [32, 8, 16], null, async (a, m) => { place(a, m, [8.5, 0, 8.5]); const p = a.player([3, 0, 8], { label: 'player' }); await a.wait(5); a.note('go'); p.isSprinting = true; p.move(1, 0, 1); await a.wait(35); p.stopMoving(); }, 40);
  scene('hit', [32, 8, 16], null, async (a, m) => { place(a, m, [8.5, 0, 8.5]); const p = a.player([6, 0, 8], { label: 'player', look: [8, 0, 8] }); await a.wait(5); a.note('go'); p.attackEntity(m); }, 60);
  scene('hit sword', [32, 8, 16], null, async (a, m) => { place(a, m, [8.5, 0, 8.5]); const p = a.player([6, 0, 8], { label: 'player', look: [8, 0, 8] }); a.hold(p, a.item('iron_sword', 1, { knockback: 1 })); await a.wait(5); a.note('go'); p.attackEntity(m); }, 60);
}
export const scenarios = S;
