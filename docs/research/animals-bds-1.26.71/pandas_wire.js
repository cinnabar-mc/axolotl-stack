// Pandas of every gene, each in a pen of its own under the eyes of a recording client (--observer): the poses are
// actor flags, which scripts do not see.
import { attempt, each, held } from './animals.js';
const GENES = { lazy: 'minecraft:panda_lazy', worried: 'minecraft:panda_worried', playful: 'minecraft:panda_playful', aggressive: 'minecraft:panda_aggressive', weak: 'minecraft:panda_weak', brown: 'minecraft:panda_brown', normal: null };
const born = async (a, at, gene, baby, label) => {
  for (let i = 0; i < 80; i++) {
    const m = a.dimension.spawnEntity('minecraft:panda', a.middle(at), baby ? { initialPersistence: true, spawnEvent: 'minecraft:entity_born' } : { initialPersistence: true });
    // What a panda is born as is drawn and shown a tick later: only the plain ones take a gene's group.
    await a.wait(2);
    const plain = (attempt(() => m.getComponent('minecraft:variant')?.value) ?? 0) === 0;
    if (plain && Boolean(m.getComponent('minecraft:is_baby')) === baby) { if (gene) m.triggerEvent(gene); a.label(m, label); a.note('id', [label, m.id]); return m; }
    m.remove();
  }
  throw new Error(`no ${label}`);
};
// `list` of [gene, baby], a pen of 5 x 5 each.
const pens = (list, ticks, extra) => ({
  size: [54, 8, 54],
  each: (a) => a.mark(`t${a.t}`),
  build: (a) => { for (let i = 0; i <= 54; i += 6) { if (i < 54) { a.fill([i + 5, 0, 0], [i + 5, 1, 53], 'glass'); a.fill([0, 0, i + 5], [53, 1, i + 5], 'glass'); } } },
  run: async (a) => {
    a.observer([26, 12, 26]);
    const all = [];
    let n = 0;
    all.push(...await Promise.all(list.map(([gene, baby]) => { const at = [(n % 9) * 6 + 2, 0, Math.floor(n / 9) * 6 + 2]; return born(a, at, GENES[gene], baby, `${gene}${baby ? 'Baby' : ''}#${n++}`); })));
    a.note('all born');
    await extra?.(a, all);
    await a.wait(ticks);
  },
});
const times = (n, ...of) => Array.from({ length: n }, () => of).flat();
export const scenarios = {
  poses: pens([...times(18, ['lazy', false], ['normal', false], ['playful', false]), ...times(12, ['weak', true]), ...times(12, ['normal', true]), ['worried', false], ['aggressive', false], ['brown', false]], 2300),
  sits: pens([...times(60, ['normal', false]), ...times(21, ['worried', false])], 2300),
};
