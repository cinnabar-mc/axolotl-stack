// Whether a kill still pays experience some time after the last hit of an owner, a pet or nobody.
import { attempt, pet } from './animals.js';
const S = {};
const later = (who, wait) => async (a) => { const p = a.player([3, 0, 8], { label: 'owner' }); const m = who === 'pet' ? await pet(a, 'wolf', [5, 0, 8], p, 'pet', true) : null; const c = await a.grown('cow', [9, 0, 8], { label: 'foe' }); c.addEffect('resistance', 9, { amplifier: 1 }); await a.wait(2); if (who === 'owner') p.attackEntity(c); if (who === 'pet') { c.applyDamage(1, { cause: 'entityAttack', damagingEntity: m }); m.remove(); } await a.wait(wait); a.note('kill'); c.applyDamage(99, { cause: 'fall' }); await a.wait(30); };
for (const who of ['nobody', 'owner', 'pet']) for (const wait of [90, 98, 102, 110, 150, 400]) S[`${who} ${wait}`] = { repeat: 2, rules: { doMobLoot: true }, run: later(who, wait) };
for (const who of ['owner', 'pet']) for (const wait of [190, 198, 199, 200, 201, 202, 210, 240, 280, 298, 300, 302, 320, 360]) S[`fine ${who} ${wait}`] = { ...S[`${who} 90`], repeat: 1, run: later(who, wait) };
export const scenarios = S;
