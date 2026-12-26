// Cats: the seats they take, the bed of a sleeping owner, the morning's present, fish and young.
import { attempt, each, far, held, parts, pet, place, round, short } from './animals.js';
const S = {};
// A tamed standing cat between seats: where it rests, by the ticks its feet are over the floor.
const seats = (put, { ticks = 2300, dist = 4 } = {}) => ({ repeat: 2, size: [16, 6, 16], ticks, build: (a) => put(a), run: async (a) => { const p = a.player([8, 0, 14], { label: 'owner' }); const m = await pet(a, 'cat', [8, 0, 8 - 0], p, 'cat'); await a.wait(ticks - 20); } });
const four = (name, states) => (a) => { for (const [x, z] of [[4, 4], [11, 4], [4, 10], [11, 10]]) a.set([x, 0, z], name, states); };
Object.assign(S, {
  'seat chest': seats(four('chest')), 'seat trapped chest': seats(four('trapped_chest')), 'seat ender chest': seats(four('ender_chest')), 'seat barrel': seats(four('barrel')),
  'seat lit furnace': seats(four('lit_furnace')), 'seat furnace': seats(four('furnace')), 'seat lit smoker': seats(four('lit_smoker')), 'seat lit blast furnace': seats(four('lit_blast_furnace')), 'seat copper chest': seats(four('copper_chest')),
  'seat stone': seats(four('stone')), 'seat carpet': seats(four('white_carpet')),
  'seat bed': seats((a) => { for (const [x, z] of [[4, 4], [11, 4], [4, 10], [11, 10]]) a.run(`setblock ${a.text([x, 0, z])} bed["direction"=0,"head_piece_bit"=false]`); for (const [x, z] of [[4, 4], [11, 4], [4, 10], [11, 10]]) a.run(`setblock ${a.text([x, 0, z + 1])} bed["direction"=0,"head_piece_bit"=true]`); }),
});
// Nights: every arena of the world has its owner asleep at once, and the morning comes for all.
S['nights'] = { repeat: 30, time: 13500, rules: { doDayLightCycle: true, playersSleepingPercentage: 100, doMobLoot: true }, ticks: 900, build: (a) => { a.run(`setblock ${a.text([8, 0, 8])} bed["direction"=0,"head_piece_bit"=false]`); a.run(`setblock ${a.text([8, 0, 9])} bed["direction"=0,"head_piece_bit"=true]`); }, run: async (a) => {
  const p = a.player([6, 0, 8], { label: 'owner' }); const cat = await pet(a, 'cat', [3 + a.serial % 8, 0, 3], p, 'cat'); await a.wait(20);
  a.note('bed', p.interactWithBlock(a.at([8, 0, 8]))); let slept = false;
  await each(a, 860, () => { const s = Boolean(attempt(() => p.isSleeping)); a.change('owner', 'sleeps', s); });
} };
for (const kind of ['cat', 'wolf']) S[`young ${kind} sitting`] = { repeat: 4, run: async (a) => {
  const p = a.player([3, 0, 3], { label: 'owner' }); const item = kind === 'cat' ? 'cod' : 'beef'; const gap = [1, 1, 3, 3][Number(a.name.split('@')[1]) - 1];
  const x = await pet(a, kind, [8, 0, 8], p, 'one', true), y = await pet(a, kind, [8 + gap, 0, 8], p, 'two', true); if (kind === 'wolf') for (const m of [x, y]) { p.interactWithEntity(m); await a.wait(2); }
  a.note('dyes'); for (const [m, d] of [[x, 'red_dye'], [y, 'yellow_dye']]) { a.hold(p, d); await a.wait(1); p.interactWithEntity(m); await a.wait(1); }
  for (const m of [x, y]) { m.getComponent('minecraft:health').resetToMaxValue(); a.hold(p, a.item(item, 4)); await a.wait(1); a.note('fed', p.interactWithEntity(m)); await a.wait(1); }
  a.run(`clear "${p.name}"`, false); await a.wait(300);
  const all = a.dimension.getEntities({ type: `minecraft:${kind}`, location: a.at([0, 0, 0]), volume: { x: 16, y: 6, z: 16 } }); const kid = all.find((e) => e.id !== x.id && e.id !== y.id);
  a.note('young', kid ? { colour: kid.getComponent('minecraft:color')?.value, parents: [x, y].map((e) => e.getComponent('minecraft:color')?.value), tamed: Boolean(kid.getComponent('minecraft:is_tamed')), variant: kid.getComponent('minecraft:variant')?.value, of: [x, y].map((e) => e.getComponent('minecraft:variant')?.value) } : null);
} };
// Heads of families: what a baby's coat and collar are drawn from.
for (const kind of ['cat', 'wolf']) for (const [one, two] of kind === 'cat' ? [['cat_white', 'cat_black']] : [[null, null]]) S[`coats ${kind}`] = { repeat: 10, run: async (a) => {
  const p = a.player([3, 0, 3], { label: 'owner' }); const item = kind === 'cat' ? 'cod' : 'beef'; const out = [];
  const dye = ['red', 'yellow', 'blue', 'white', 'green', 'black']; const i = Number(a.name.split('@')[1]) - 1; const [c, d] = [[0, 1], [0, 3], [1, 2], [2, 4], [0, 0], [3, 5], [0, 4], [1, 4], [2, 3], [0, 5]][i];
  const x = await pet(a, kind, [8, 0, 8], p, 'one', kind === 'wolf'), y = await pet(a, kind, [9, 0, 8], p, 'two', kind === 'wolf');
  if (kind === 'wolf') { y.triggerEvent('minecraft:spawn_wild_black'); }
  for (const [m, k] of [[x, c], [y, d]]) { a.hold(p, `${dye[k]}_dye`); await a.wait(1); p.interactWithEntity(m); await a.wait(1); }
  for (const m of [x, y]) m.addEffect('regeneration', 9999, { amplifier: 5 });
  const v = (e, n) => e.getComponent(`minecraft:${n}`)?.value;
  a.note('dyes', [dye[c], dye[d]]);
  await a.wait(10);
  for (const m of [x, y]) { a.hold(p, a.item(item, 4)); await a.wait(1); p.interactWithEntity(m); await a.wait(1); }
  await a.wait(110);
  const kid = a.dimension.getEntities({ type: `minecraft:${kind}`, location: a.at([0, 0, 0]), volume: { x: 16, y: 6, z: 16 } }).find((e) => e.id !== x.id && e.id !== y.id);
  a.note('young', kid ? { colour: v(kid, 'color'), parents: [v(x, 'color'), v(y, 'color')], variant: v(kid, 'variant'), of: [v(x, 'variant'), v(y, 'variant')] } : null);
} };
export const scenarios = S;
