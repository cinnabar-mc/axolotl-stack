// Armadillos that roll up, bears that stomp, sniffers that dig and carry eggs, pigs that are ridden.
import { attempt, each, far, parts, place, round, short } from './animals.js';
const S = {};
const state = (a, m, label = 'armadillo') => { if (m.isValid) a.change(label, 'state', m.getProperty('minecraft:armadillo_state')); };
const roll = (act, ticks = 200, opts = {}) => ({ size: [32, 8, 16], ...opts, run: async (a) => { const m = await a.grown('armadillo', [16, 0, 8], { label: 'armadillo' }); m.addEffect('slowness', 9999, { amplifier: 9 }); await a.wait(20); place(a, m, [16.5, 0, 8.5]); await a.wait(5); const doing = act(a, m); await each(a, ticks, () => state(a, m)); await doing; } });
// The box is 7 across and 2 up from the mob: a frozen zombie steps closer from 9 blocks by a tenth.
const nearer = (kind, axis) => roll(async (a, m) => {
  const z = kind === 'player' ? a.player([4, 0, 8], { label: 'threat' }) : await a.grown(kind, [4, 0, 8], { label: 'threat' }); if (kind !== 'player') z.addEffect('slowness', 9999, { amplifier: 9 }); z.addEffect('resistance', 9999, { amplifier: 4 });
  if (kind === 'player') m.applyDamage(1, { cause: 'entityAttack', damagingEntity: z });
  if (kind === 'player') { await a.wait(1); a.note('state', m.getProperty('minecraft:armadillo_state')); return; }
  for (let i = 0; i < 60; i++) { const d = 9 - i * 0.05; const p = axis === 'x' ? [16.5 - d, 0, 8.5] : [16.5, 5 - i * 0.05, 8.5]; if (axis === 'y') { attempt(() => z.addEffect('levitation', 1)); } place(a, z, p); z.clearVelocity(); a.change('threat', 'gap', round(axis === 'x' ? d : 5 - i * 0.05)); await a.wait(5); if (m.getProperty('minecraft:armadillo_state') !== 'unrolled') { a.note('rolled at', a.last.get('threat gap')); return; } }
}, 320);
S['roll zombie across'] = nearer('zombie', 'x'); S['roll zombie above'] = nearer('zombie', 'y'); S['roll spider across'] = nearer('spider', 'x'); S['roll hurt by player'] = nearer('player', 'x');
S['roll zombie corner'] = roll(async (a) => { const z = await a.grown('zombie', [4, 0, 1], { label: 'threat' }); z.addEffect('slowness', 9999, { amplifier: 9 }); for (let i = 0; i < 40; i++) { const d = 8.6 - i * 0.05; place(a, z, [16.5 - d, 0, 8.5 - d + 0.01 > 0.4 ? 8.5 - Math.min(d, 7.9) : 0.6]); a.change('threat', 'gap', round(d)); await a.wait(5); } }, 210);
S['roll sprint'] = roll(async (a) => { const p = a.player([30, 0, 8], { label: 'threat' }); await a.wait(20); p.isSprinting = true; p.move(-1, 0, 1); await a.wait(40); a.note('pass'); }, 260);
S['roll walk'] = roll(async (a) => { const p = a.player([30, 0, 8], { label: 'threat' }); await a.wait(20); p.move(-1, 0, 1); await a.wait(60); }, 160);
S['roll spectator hit'] = roll(async (a, m) => { const p = a.player([14, 0, 8], { label: 'threat' }); await a.wait(5); p.attackEntity(m); await a.wait(3); p.setGameMode('Spectator'); a.note('spectates'); }, 400);
S['roll hit then stays'] = roll(async (a, m) => { const p = a.player([14, 0, 8], { label: 'threat' }); await a.wait(5); p.attackEntity(m); a.note('hit'); }, 600);
S['roll hit then leaves'] = roll(async (a, m) => { const p = a.player([14, 0, 8], { label: 'threat' }); await a.wait(5); p.attackEntity(m); a.note('hit'); await a.wait(3); place(a, p, [30.5, 0, 8.5]); }, 400);
S['roll cow hit'] = roll(async (a, m) => { const c = await a.grown('cow', [14, 0, 8], { label: 'threat' }); m.applyDamage(1, { cause: 'entityAttack', damagingEntity: c }); a.note('hit'); }, 300);
S['roll rides'] = roll(async (a, m) => { const p = a.player([18, 0, 8], { label: 'threat' }); await a.wait(20); const c = a.spawn('minecart', [18, 0, 9]); c.getComponent('minecraft:rideable').addRider(p); a.note('rides'); }, 160);
for (const cause of ['entityAttack', 'fall', 'fire', 'magic', 'projectile', 'contact', 'none']) S[`rolled damage ${cause}`] = { run: async (a) => {
  const m = await a.grown('armadillo', [8, 0, 8], { label: 'armadillo' }); const h = m.getComponent('minecraft:health'); const c = await a.grown('zombie', [12, 0, 8], { label: 'threat' }); c.addEffect('slowness', 9999, { amplifier: 9 }); await a.until(() => m.getProperty('minecraft:armadillo_state') !== 'unrolled', 60); const out = [];
  for (const d of [1, 2, 3, 4, 5, 7, 10]) { h.resetToMaxValue(); await a.wait(12); const b = h.currentValue; const did = attempt(() => m.applyDamage(d, cause === 'entityAttack' ? { cause, damagingEntity: c } : { cause })); await a.wait(1); out.push([d, did, m.isValid ? round(b - h.currentValue) : 'dead', m.isValid && m.getProperty('minecraft:armadillo_state')]); if (!m.isValid) break; } a.note('took', out);
} };
// A bear beside a wall of glass and in the open.
S['bear stomps'] = { repeat: 3, size: [32, 6, 16], run: async (a) => { const p = a.player([14, 0, 8], { label: 'player' }); p.addEffect('resistance', 9999, { amplifier: 4 }); const b = await a.grown('polar_bear', [4, 0, 8], { label: 'bear' }); await a.wait(3); p.attackEntity(b); await a.wait(200); } };
S['bear glass'] = { repeat: 3, size: [32, 6, 16], build: (a) => a.fill([8, 0, 0], [8, 3, 15], 'glass'), run: async (a) => { const p = a.player([9, 0, 8], { label: 'player' }); const b = await a.grown('polar_bear', [6, 0, 8], { label: 'bear' }); await a.wait(3); p.attackEntity(b); await a.wait(200); } };
S['bear wall'] = { repeat: 3, size: [32, 6, 16], build: (a) => a.fill([8, 0, 0], [8, 3, 15], 'stone'), run: async (a) => { const p = a.player([9, 0, 8], { label: 'player' }); const b = await a.grown('polar_bear', [6, 0, 8], { label: 'bear' }); await a.wait(3); p.attackEntity(b); await a.wait(200); } };
for (const d of [10, 14, 18, 22, 30, 40]) S[`bear cub ${d}`] = { size: [48, 6, 16], ticks: 300, run: async (a) => { const b = await a.grown('polar_bear', [2, 0, 8], { label: 'bear' }); a.spawn('polar_bear', [2, 0, 11], { spawnEvent: 'minecraft:entity_born', label: 'cub' }); a.player([2 + d, 0, 8], { label: 'player' }); } };
for (const d of [14, 18, 24, 34, 44]) S[`bear keeps ${d}`] = { size: [48, 6, 16], run: async (a) => { const b = await a.grown('polar_bear', [1, 0, 8], { label: 'bear' }); const p = a.player([3, 0, 8], { label: 'player' }); p.addEffect('resistance', 9999, { amplifier: 4 }); b.addEffect('slowness', 9999, { amplifier: 9 }); await a.wait(3); p.attackEntity(b); await a.wait(5); place(a, p, [1.5 + d, 0, 8.5]); a.note('off'); await a.wait(120); } };
export const scenarios = S;
