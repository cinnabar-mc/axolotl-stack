// Whom a pet fights for its owner, how long after the hit, with what damage; and how panic and a fight bring it home.
import { attempt, each, far, pet, place, round } from './animals.js';
const S = {};
const foe = async (a, kind, at) => a.grown(kind, at, { label: 'foe' });
const OTHER = {
  cow: (a, at) => foe(a, 'cow', at), sheep: (a, at) => foe(a, 'sheep', at), creeper: (a, at) => foe(a, 'creeper', at), ghast: (a, at) => foe(a, 'ghast', at), happy_ghast: (a, at) => foe(a, 'happy_ghast', at),
  villager: (a, at) => foe(a, 'villager_v2', at), iron_golem: (a, at) => foe(a, 'iron_golem', at), armor_stand: async (a, at) => a.spawn('armor_stand', at, { label: 'foe' }),
  wild_wolf: (a, at) => foe(a, 'wolf', at), wild_horse: (a, at) => foe(a, 'horse', at), zombie: (a, at) => foe(a, 'zombie', at), enderman: (a, at) => foe(a, 'enderman', at), bat: (a, at) => foe(a, 'bat', at),
  other_player: async (a, at) => a.player(at, { label: 'foe' }),
  own_cat: (a, at, p) => pet(a, 'cat', at, p, 'foe'), own_wolf: (a, at, p) => pet(a, 'wolf', at, p, 'foe', true),
  others_cat: async (a, at) => pet(a, 'cat', at, a.player([1, 0, 1], { label: 'other' }), 'foe'),
  others_wolf: async (a, at) => pet(a, 'wolf', at, a.player([1, 0, 1], { label: 'other' }), 'foe', true),
  own_horse: async (a, at, p) => { const h = await foe(a, 'horse', at); h.getComponent('minecraft:tamemount').tameToPlayer(false, p); return h; },
  others_horse: async (a, at) => { const h = await foe(a, 'horse', at); h.getComponent('minecraft:tamemount').tameToPlayer(false, a.player([1, 0, 1], { label: 'other' })); return h; },
};
for (const [name, make] of Object.entries(OTHER)) for (const way of ['hits', 'is hit by']) S[`owner ${way} ${name}`] = { rules: { pvp: true }, run: async (a) => {
  const p = a.player([3, 0, 8], { label: 'owner' });
  p.addEffect('resistance', 4000, { amplifier: 4 });
  const m = await pet(a, 'wolf', [2, 0, 5], p, 'pet', true);
  const f = await make(a, [9, 0, 8], p);
  await a.wait(4);
  a.note('hit');
  if (way === 'hits') p.attackEntity(f);
  else { p.removeEffect('resistance'); p.applyDamage(1, { cause: 'entityAttack', damagingEntity: f }); }
  await a.wait(80);
} };
for (const pvp of [true, false]) for (const way of ['hits', 'is hit by']) S[`pvp ${pvp} owner ${way} player`] = { rules: { pvp }, run: async (a) => {
  const p = a.player([3, 0, 8], { label: 'owner' }); const m = await pet(a, 'wolf', [2, 0, 5], p, 'pet', true); const f = a.player([9, 0, 8], { label: 'foe' });
  await a.wait(4); a.note('hit'); if (way === 'hits') p.attackEntity(f); else a.note('did', p.applyDamage(1, { cause: 'entityAttack', damagingEntity: f })); await a.wait(80);
} };
// Sitting when the owner hits, told to stand `n` ticks later.
for (const n of [5, 30, 55, 65, 100, 200]) for (const way of ['hits', 'is hit by']) S[`stands ${n} after owner ${way}`] = { rules: { pvp: true }, run: async (a) => {
  const p = a.player([3, 0, 8], { label: 'owner' }); const m = await pet(a, 'wolf', [2, 0, 5], p, 'pet', true); const f = await foe(a, 'cow', [12, 0, 8]);
  p.interactWithEntity(m); await a.wait(5); a.note('hit'); if (way === 'hits') p.attackEntity(f); else p.applyDamage(1, { cause: 'entityAttack', damagingEntity: f });
  await a.wait(n); a.note('stand', p.interactWithEntity(m)); await a.wait(60);
} };
for (const [kind, foeKind] of [['wolf', 'cow'], ['cat', 'rabbit'], ['ocelot', 'chicken'], ['wolfwild', 'sheep']]) S[`bites ${kind}`] = { repeat: 3, rules: { pvp: true }, run: async (a) => {
  const wild = kind === 'wolfwild' || kind === 'ocelot' || kind === 'cat';
  const p = wild ? null : a.player([3, 0, 8], { label: 'owner' });
  const m = wild ? await a.grown(kind.replace('wild', ''), [2, 0, 8], { label: 'pet' }) : await pet(a, kind, [2, 0, 5], p, 'pet', true);
  const f = await foe(a, foeKind, [7, 0, 8]); f.addEffect('health_boost', 9999, { amplifier: 9 }); await a.wait(2); f.getComponent('minecraft:health').resetToMaxValue();
  if (p) p.attackEntity(f);
  await a.wait(220);
} };
S['cat tamed bites rabbit'] = { run: async (a) => { const p = a.player([3, 0, 8], { label: 'owner' }); const m = await pet(a, 'cat', [2, 0, 5], p, 'pet'); const f = await foe(a, 'rabbit', [7, 0, 8]); a.note('hit'); p.attackEntity(f); await a.wait(200); } };
// Panic and a fight far from the owner.
for (const kind of ['wolf', 'cat']) for (const d of [10, 13, 16]) S[`panic ${kind} ${d}`] = { size: [32, 6, 16], run: async (a) => {
  const p = a.player([4, 0, 8], { label: 'owner' }); const m = await pet(a, kind, [6, 0, 8], p, 'pet', kind === 'wolf');
  place(a, m, [4.5 + d, 0, 8.5]); a.note('off'); m.applyDamage(1, { cause: 'fire' }); await a.wait(100);
} };
for (const d of [20, 25, 28]) S[`fights at ${d}`] = { size: [48, 6, 16], run: async (a) => {
  const p = a.player([2, 0, 8], { label: 'owner' }); const m = await pet(a, 'wolf', [4, 0, 8], p, 'pet', true); const f = await foe(a, 'iron_golem', [2 + d + 3, 0, 8]);
  f.addEffect('slowness', 4000, { amplifier: 9 }); p.attackEntity(f); await a.wait(2); place(a, m, [2.5 + d, 0, 8.5]); a.note('off'); await a.wait(80);
} };
export const scenarios = S;
