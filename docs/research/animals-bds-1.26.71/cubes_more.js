// Sulfur cubes: harm, fire, redstone, magma, food, blocks taken and given back, and how the empty ones hop.
import { attempt, each, far, parts, place, round, short } from './animals.js';
import { KINDS, box, fill, grown } from './cubes.js';
const S = {};
const kind = (a, m) => { if (m.isValid) { a.change('cube', 'kind', m.getProperty('minecraft:sulfur_cube_archetype')); parts(a, m, 'cube', /./); } };
const cube = async (a, item, at = [8, 0, 8]) => { const m = grown(a, at); await a.wait(2); if (item) { fill(a, item); await a.wait(2); } return m; };
const CAUSES = ['anvil', 'blockExplosion', 'charging', 'contact', 'entityAttack', 'entityExplosion', 'fall', 'fallingBlock', 'freezing', 'piston', 'stalactite', 'stalagmite', 'thorns', 'magma', 'fire', 'fireTick', 'lava', 'drowning', 'suffocation', 'magic', 'wither', 'void', 'override', 'selfDestruct', 'lightning', 'starve', 'campfire', 'soulCampfire', 'ramAttack', 'sonicBoom', 'maceSmash', 'temperature', 'flyIntoWall', 'none'];
for (const item of ['clay', 'tnt', null]) S[`harm ${item}`] = { run: async (a) => {
  const out = []; const p = await a.grown('cow', [2, 0, 2], { label: 'cow' }); let m = await cube(a, item);
  for (const cause of CAUSES) { if (!m.isValid || m.getProperty('minecraft:sulfur_cube_archetype') !== (item === 'clay' ? 'regular' : item ? 'explosive' : 'none')) { attempt(() => m.remove()); m = await cube(a, item); }
    const h = m.getComponent('minecraft:health'); h.resetToMaxValue(); await a.wait(12); const b = h.currentValue; const did = attempt(() => m.applyDamage(2, ['entityAttack', 'entityExplosion', 'ramAttack', 'maceSmash'].includes(cause) ? { cause, damagingEntity: p } : { cause })); await a.wait(1); out.push([cause, did ?? 'threw', m.isValid ? round(b - h.currentValue) : 'dead']); await a.wait(1); if (item === 'tnt') { attempt(() => m.remove()); m = await cube(a, item); } }
  a.note('took', out);
} };
const lit = (act, item = 'tnt', rules) => ({ size: [16, 8, 16], rules, repeat: 3, blocks: [[5, -1, 5], [11, -1, 11]], run: async (a) => { const m = await cube(a, item); const p = a.player([3, 0, 8], { label: 'player' }); p.addEffect('resistance', 999, { amplifier: 4 }); await a.wait(5 + a.serial % 7); a.note('lit'); await act(a, m, p); const from = a.t; await a.until(() => !m.isValid, 260); a.note('gone', m.isValid ? null : a.t - from); } });
S['lit by flint'] = lit((a, m, p) => { a.hold(p, 'flint_and_steel'); a.note('use', p.interactWithEntity(m)); });
S['lit by redstone'] = lit((a) => { for (let x = 6; x < 11; x++) for (let z = 6; z < 11; z++) a.set([x, -1, z], 'redstone_block'); });
S['lit by torch beside'] = lit((a, m) => { place(a, m, [8.5, 0, 8.5]); a.set([9, 0, 8], 'redstone_torch', { torch_facing_direction: 'top' }); });
S['lit by explosion'] = lit((a) => { a.dimension.createExplosion(a.at([11.5, 0, 8.5]), 1, { breaksBlocks: false }); });
S['lit by fire'] = lit((a) => a.set([8, 0, 8], 'fire'));
S['lit by arrow'] = lit((a, m) => { const s = a.spawn('arrow', [5, 0, 8], { label: 'arrow' }); s.setOnFire(20); s.applyImpulse({ x: 2, y: 0.2, z: 0 }); });
S['lit by fire aspect'] = lit((a, m, p) => { a.hold(p, a.item('iron_sword', 1, { fire_aspect: 1 })); p.attackEntity(m); });
S['not lit by rule'] = lit((a, m, p) => { a.hold(p, 'flint_and_steel'); a.note('use', p.interactWithEntity(m)); }, 'tnt', { tntExplodes: false });
// Magma: how near, how much, how often, who is blamed; the victim stands still.
for (const d of [0.95, 1.1, 1.3, 1.4, 1.6]) for (const who of ['cow', 'player']) S[`hot ${who} ${d}`] = { run: async (a) => { const v = who === 'cow' ? await a.grown('cow', [12, 0, 8], { label: 'victim' }) : a.player([12, 0, 8], { label: 'victim' }); if (who === 'cow') v.addEffect('slowness', 9999, { amplifier: 9 }); const m = await cube(a, 'magma', [5, 0, 8]); await a.wait(20); place(a, v, [m.location.x - a.origin.x + d, 0, m.location.z - a.origin.z]); a.note('go'); for (let i = 0; i < 50; i++) { a.change('gap', 'x', [round(v.location.x - m.location.x), round(v.location.z - m.location.z)]); await a.wait(1); } } };
S['hot boots'] = { run: async (a) => { const v = a.player([12, 0, 8], { label: 'victim' }); a.wear(v, 'Feet', a.item('iron_boots', 1, { frost_walker: 1 })); await cube(a, 'magma', [5, 0, 8]); await a.wait(20); place(a, v, [6.45, 0, 8.5]); await a.wait(50); } };
// Items on the ground `d` blocks off, and blocks by hand, by shears and by swap.
for (const d of [3, 6, 7.5, 9]) S[`takes ${d}`] = { repeat: 2, size: [32, 8, 16], run: async (a) => { const m = await cube(a, null, [4, 0, 8]); const i = a.dimension.spawnItem(a.item('clay', 3), a.at([4.5 + d, 0.2, 8.5])); i.clearVelocity(); a.note('drop'); await each(a, 400, () => kind(a, m)); } };
S['by hand'] = { run: async (a) => { const m = await cube(a, null); const p = a.player([6, 0, 8], { label: 'player' }); const step = async (item, n = 1) => { a.hold(p, a.item(item, n)); await a.wait(1); a.note(item, [p.interactWithEntity(m), a.carried(p)]); await each(a, 8, () => kind(a, m)); a.note('then', [m.getProperty('minecraft:sulfur_cube_archetype'), a.carried(p)]); }; for (const i of ['clay', 'clay', 'tnt', 'stick', 'shears', 'oak_planks']) await step(i, i === 'shears' ? 1 : 2); await each(a, 120, () => kind(a, m)); a.dimension.spawnItem(a.item('clay'), m.location); a.note('drop'); await each(a, 120, () => kind(a, m)); } };
S['pickup wait'] = { repeat: 2, run: async (a) => { const m = await cube(a, 'clay'); const p = a.player([6, 0, 8], { label: 'player' }); a.hold(p, 'shears'); await a.wait(1); p.interactWithEntity(m); a.note('shorn'); await each(a, 260, () => kind(a, m)); } };
S['hops alone'] = { repeat: 4, ticks: 1200, run: async (a) => { await cube(a, null); } };
S['hops small'] = { repeat: 3, ticks: 1200, run: async (a) => { grown(a, [8, 0, 8], 'cube', 'minecraft:spawn_small'); } };
S['tempted'] = { repeat: 3, size: [32, 8, 16], run: async (a) => { const m = await cube(a, null, [10, 0, 8]); const p = a.player([4, 0, 8], { label: 'player' }); a.hold(p, 'clay'); a.note('go'); await each(a, 300, () => kind(a, m)); } };
S['tempted small'] = { repeat: 3, size: [32, 8, 16], run: async (a) => { grown(a, [10, 0, 8], 'cube', 'minecraft:spawn_small'); const p = a.player([4, 0, 8], { label: 'player' }); a.hold(p, 'slime_ball'); a.note('go'); await a.wait(300); } };
S['splits'] = { repeat: 6, run: async (a) => { const m = await cube(a, null); m.kill(); await a.wait(40); a.note('cubes', a.dimension.getEntities({ type: 'minecraft:sulfur_cube', location: a.at([0, 0, 0]), volume: { x: 16, y: 6, z: 16 } }).map((e) => [round(e.location.x - a.origin.x), round(e.location.z - a.origin.z), e.getComponent('minecraft:variant')?.value])); } };
S['cow pushes'] = { run: async (a) => { const m = await cube(a, 'clay'); await a.wait(20); const c = await a.grown('cow', [8, 0, 8], { label: 'cow' }); await a.wait(80); } };
S['kick stands'] = { run: async (a) => { const m = await cube(a, 'clay'); await a.wait(20); a.player([7, 0, 8], { label: 'player' }); await a.wait(80); } };
export const scenarios = S;
