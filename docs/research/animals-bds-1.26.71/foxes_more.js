// How long a fox eats and what the food does, its raids, and whether one that was fed trusts.
import { attempt, each, far, place, round, short } from './animals.js';
const S = {};
const box = (a) => { const { x, z } = a.at([0, 0, 0]); return `x=${x},y=-62,z=${z},dx=${a.size[0] - 1},dy=8,dz=${a.size[2] - 1}`; };
const put = (a, kind, item) => a.run(`replaceitem entity @e[type=${kind},${box(a)}] slot.weapon.mainhand 0 ${item}`, false);
const has = (a, kind, item) => attempt(() => a.dimension.runCommand(`testfor @e[type=${kind},${box(a)},hasitem={item=${item},location=slot.weapon.mainhand}]`).successCount) ?? 0;
const mouth = (a, items) => a.change('fox', 'mouth', items.find((i) => has(a, 'fox', i)) ?? null);
for (const [item, n] of [['apple', 8], ['golden_apple', 2], ['chorus_fruit', 4], ['dried_kelp', 2], ['honey_bottle', 1], ['milk_bucket', 1], ['mushroom_stew', 1], ['poisonous_potato', 1], ['spider_eye', 1], ['glow_berries', 2], ['cake', 1], ['emerald', 1]])
  S[`eats ${item}`] = { repeat: n, run: async (a) => {
    const m = await a.grown('fox', [8, 0, 8], { label: 'fox' }); await a.wait(3 + a.serial % 11); m.getComponent('minecraft:health').setCurrentValue(4);
    put(a, 'fox', item); a.note('given', has(a, 'fox', item)); await each(a, 240, () => mouth(a, [item, 'glass_bottle', 'bowl', 'bucket']));
  } };
// Food it took itself, with a player near and without.
S['eats what it picked up'] = { repeat: 4, run: async (a) => {
  const m = await a.grown('fox', [8, 0, 8], { label: 'fox' }); put(a, 'fox', 'air'); await a.wait(5);
  a.dimension.spawnItem(a.item('apple', 2), a.middle([9, 0, 8])); await each(a, 300, () => mouth(a, ['apple']));
} };
for (const growth of [3, 2]) for (const start of ['air', 'stone', 'apple']) S[`picks ${growth} ${start}`] = { repeat: 4, time: 1000, blocks: [[10, 0, 8], [10, 0, 8]], ticks: 2300, build: (a) => a.set([10, 0, 8], 'sweet_berry_bush', { growth }), run: async (a) => {
  await a.grown('fox', [6, 0, 8], { label: 'fox' }); put(a, 'fox', start); await each(a, 2290, () => mouth(a, ['sweet_berries', 'stone', 'apple']));
} };
S['picks cave vines'] = { repeat: 3, blocks: [[10, 1, 8], [10, 1, 8]], ticks: 2300, build: (a) => { a.set([10, 2, 8], 'stone'); a.set([10, 1, 8], 'cave_vines_head_with_berries'); }, run: async (a) => { await a.grown('fox', [6, 0, 8], { label: 'fox' }); put(a, 'fox', 'air'); await each(a, 2290, () => mouth(a, ['glow_berries'])); } };
S['fed ones defend'] = { rules: { pvp: true }, run: async (a) => {
  const p = a.player([3, 0, 3], { label: 'player' }); p.isSneaking = true;
  const one = await a.grown('fox', [6, 0, 6], { label: 'one' }); a.hold(p, a.item('sweet_berries', 8)); await a.wait(1); p.interactWithEntity(one); a.run(`clear "${p.name}"`, false); await a.wait(20);
  const f = await a.grown('cow', [12, 0, 6], { label: 'foe' }); a.note('hurt'); p.applyDamage(1, { cause: 'entityAttack', damagingEntity: f }); await a.wait(60); p.isSneaking = false; a.note('near'); await each(a, 80, () => a.change('one', 'near', far(one.location, p.location)));
} };
// Two players fed one parent each; a third one is a stranger.
S['cub trusts'] = { repeat: 2, size: [32, 8, 16], rules: { pvp: true }, run: async (a) => {
  const A = a.player([3, 0, 3], { label: 'first' }), B = a.player([4, 0, 3], { label: 'second' }), C = a.player([28, 0, 12], { label: 'stranger' }); A.isSneaking = B.isSneaking = C.isSneaking = true;
  const one = await a.grown('fox', [6, 0, 6], { label: 'one' }); const two = await a.grown('fox', [7, 0, 6], { label: 'two' }); await a.wait(3);
  for (const [p, m] of [[A, one], [B, two]]) { a.hold(p, a.item('sweet_berries', 8)); await a.wait(1); p.interactWithEntity(m); a.run(`clear "${p.name}"`, false); }
  const foxes = () => a.dimension.getEntities({ type: 'minecraft:fox', location: a.at([0, 0, 0]), volume: { x: 32, y: 6, z: 16 } });
  if (!await a.until(() => foxes().length > 2, 300)) return a.note('no cub');
  const cub = foxes().find((f) => f.id !== one.id && f.id !== two.id); a.label(cub); a.note('cub', a.labels.get(cub.id)); one.remove(); two.remove();
  const f = await a.grown('cow', [14, 0, 8], { label: 'foe' }); f.addEffect('resistance', 9999, { amplifier: 4 });
  // The cub itself, not grown.
  for (const [n, p] of [['first', A], ['second', B], ['stranger', C], ['first grown', A]]) {
    if (n === 'first grown') { cub.triggerEvent('minecraft:ageable_grow_up'); await a.wait(5); }
    place(a, cub, [14.5, 0, 4.5]); a.note(`hurt ${n}`); p.applyDamage(1, { cause: 'entityAttack', damagingEntity: f }); await a.wait(30); a.note('target', attempt(() => a.labels.get(cub.target?.id)) ?? null);
    f.remove === undefined; attempt(() => cub.triggerEvent('minecraft:fox_configure_docile_night')); await a.wait(110);
  }
} };
export const scenarios = S;
