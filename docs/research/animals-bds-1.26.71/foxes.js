// Foxes: what they carry, eat, breed, trust, defend, pounce on and pick.
import { attempt, each, far, held, parts, place, round, short } from './animals.js';
const S = {};
const watch = (a, m, label = 'fox') => { a.change(label, 'mouth', held(m)); };
const give = (a, m, item) => { m.getComponent('minecraft:equippable')?.setEquipment('Mainhand', a.item(item)); };
for (const item of ['apple', 'golden_apple', 'chorus_fruit', 'rotten_flesh', 'emerald', 'suspicious_stew', 'enchanted_golden_apple'])
  S[`eats ${item}`] = { repeat: item === 'apple' ? 3 : 1, run: async (a) => {
    const m = await a.grown('fox', [8, 0, 8], { label: 'fox' }); await a.wait(5);
    a.run(`replaceitem entity @e[type=fox,x=${a.at([0, 0, 0]).x},y=-62,z=${a.at([0, 0, 0]).z},dx=16,dy=6,dz=16] slot.weapon.mainhand 0 ${item}`);
    a.note('given', held(m)); await each(a, 1000, () => watch(a, m));
  } };
S['picks up'] = { run: async (a) => {
  const m = await a.grown('fox', [8, 0, 8], { label: 'fox' }); await a.wait(5); a.note('born with', held(m));
  for (const item of ['emerald', 'apple', 'cooked_beef', 'stone']) { a.dimension.spawnItem(a.item(item, 3), a.middle([9, 0, 8])); a.note('dropped', item); await each(a, 120, () => watch(a, m)); }
} };
// Breeding. What the player does afterwards differs.
const breed = (kind, item, after, opts = {}) => ({ repeat: 2, run: async (a) => {
  const p = a.player([3, 0, 3], { label: 'player' });
  if (opts.sneak) p.isSneaking = true;
  const one = await a.grown(kind, [9, 0, 9], { label: 'one' }); const two = await a.grown(kind, [11, 0, 9], { label: 'two' });
  await a.wait(10);
  for (const m of [one, two]) { a.hold(p, a.item(item, 8)); await a.wait(1); a.note('fed', [p.interactWithEntity(m), a.carried(p)]); await a.wait(1); }
  a.run(`clear "${p.name}"`, false);
  await after?.(a, p);
  await each(a, 400, () => { if (one.isValid && two.isValid) a.change('pair', 'apart', far(one.location, two.location)); });
  a.note('young', a.dimension.getEntities({ type: `minecraft:${kind}`, location: a.at([0, 0, 0]), volume: { x: 16, y: 6, z: 16 } }).length - 2);
} });
Object.assign(S, {
  'breeds player stays': breed('fox', 'sweet_berries'), 'breeds player sneaks': breed('fox', 'sweet_berries', null, { sneak: true }),
  'breeds player gone': breed('fox', 'sweet_berries', (a, p) => p.disconnect()), 'breeds player spectates': breed('fox', 'sweet_berries', (a, p) => p.setGameMode('Spectator')),
  'breeds glow berries sneaks': breed('fox', 'glow_berries', null, { sneak: true }), 'breeds rabbit': breed('rabbit', 'carrot', null, { sneak: true }), 'breeds goat': breed('goat', 'wheat'), 'breeds camel': breed('camel', 'cactus'), 'breeds pig': breed('pig', 'carrot'),
});
// A cub of two foxes the player fed, grown up: whom it trusts and defends.
for (const [name, foe, how] of [['cow', 'cow', 0], ['zombie', 'zombie', 0], ['goat', 'goat', 0], ['wolf', 'wolf', 0], ['owner hits', 'cow', 1], ['far', 'cow', 2]]) S[`defends ${name}`] = { size: [32, 8, 16], rules: { pvp: true }, run: async (a) => {
  const p = a.player([3, 0, 3], { label: 'player' }); p.isSneaking = true; p.addEffect('regeneration', 9999, { amplifier: 1 });
  const one = await a.grown('fox', [5, 0, 5], { label: 'one' }); const two = await a.grown('fox', [6, 0, 5], { label: 'two' }); await a.wait(5);
  for (const m of [one, two]) { a.hold(p, a.item('sweet_berries', 8)); await a.wait(1); p.interactWithEntity(m); }
  a.run(`clear "${p.name}"`, false);
  const foxes = () => a.dimension.getEntities({ type: 'minecraft:fox', location: a.at([0, 0, 0]), volume: { x: 32, y: 6, z: 16 } });
  if (!await a.until(() => foxes().length > 2, 400)) { a.note('no cub'); return; }
  const cub = foxes().find((f) => f.id !== one.id && f.id !== two.id); a.label(cub, 'cub'); const name2 = a.labels.get(cub.id); a.note('cub', [name2, a.t]);
  one.remove(); two.remove(); await a.wait(20);
  cub.triggerEvent('minecraft:ageable_grow_up'); await a.wait(5); p.isSneaking = false; place(a, cub, [8.5, 0, 8.5]);
  a.note('grown'); await each(a, 60, () => a.change('cub', 'near', far(cub.location, p.location)));
  const f = await a.grown(foe, [how === 2 ? 30 : 14, 0, 10], { label: 'foe' }); if (how === 2) place(a, cub, [28.5, 0, 12.5]);
  a.note('hurt'); if (how === 1) p.attackEntity(f); else p.applyDamage(1, { cause: 'entityAttack', damagingEntity: f });
  await a.wait(120);
} };
for (const [prey, d] of [['rabbit', 9], ['chicken', 9], ['rabbit', 4], ['cod', 6], ['chicken', 14]]) for (const snow of prey === 'rabbit' ? [0, 1] : [0]) S[`hunts ${prey} ${d}${snow ? ' snow' : ''}`] = { repeat: 4, size: [32, 10, 16], time: 18000, build: (a) => { if (snow) a.fill([0, 0, 0], [31, 0, 15], 'snow_layer'); }, run: async (a) => {
  const m = await a.grown('fox', [4, 0, 8], { label: 'fox' }); give(a, m, 'stone'); const f = await a.grown(prey, [4 + d, 0, 8], { label: 'prey' }); f.addEffect('slowness', 9999, { amplifier: 9 }); f.addEffect('resistance', 9999, { amplifier: 1 });
  await a.wait(260);
} };
S['prefers'] = { repeat: 6, size: [32, 8, 16], time: 18000, run: async (a) => {
  const m = await a.grown('fox', [8, 0, 8], { label: 'fox' }); for (const [k, x, z] of [['cod', 10, 8], ['chicken', 8, 15]]) { const f = await a.grown(k, [x, 0, z], { label: k }); f.addEffect('slowness', 9999, { amplifier: 9 }); f.addEffect('resistance', 9999, { amplifier: 4 }); f.addEffect('water_breathing', 9999); } await a.wait(60);
} };
for (const [name, block, states] of [['bush 3', 'sweet_berry_bush', { growth: 3 }], ['bush 2', 'sweet_berry_bush', { growth: 2 }], ['bush 1', 'sweet_berry_bush', { growth: 1 }]]) for (const full of [0, 1]) S[`picks ${name}${full ? ' mouth full' : ''}`] = { repeat: 2, time: 18000, blocks: [[10, 0, 8], [10, 0, 8]], build: (a) => a.set([10, 0, 8], block, states), run: async (a) => {
  const m = await a.grown('fox', [6, 0, 8], { label: 'fox' }); a.run(`replaceitem entity @e[type=fox,x=${a.at([0, 0, 0]).x},y=-62,z=${a.at([0, 0, 0]).z},dx=16,dy=6,dz=16] slot.weapon.mainhand 0 ${full ? 'stone' : 'air'}`, false);
  await each(a, 700, () => watch(a, m));
} };
export const scenarios = S;
