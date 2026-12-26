// Pandas and their snacks, foxes that sleep, eat and wake, a goat's ram and sounds, all for a recording client.
import { attempt, each, held, place, far } from './animals.js';
const id = (a, label, m) => { a.label(m, label); a.note('id', [label, m.id]); return m; };
const panda = async (a, at, label) => { for (;;) { const m = await a.grown('panda', at, { label }); if ((m.getComponent('minecraft:variant')?.value ?? 0) === 0) { a.note('id', [label, m.id]); return m; } m.remove(); a.labels.delete(m.id); a.kinds[label] = 0; } };
export const scenarios = {
  snacks: { size: [48, 8, 40], each: (a) => a.mark(`t${a.t}`),
    build: (a) => { for (let i = 0; i < 48; i += 12) { a.fill([i + 11, 0, 0], [i + 11, 1, 39], 'glass'); } for (let i = 0; i < 40; i += 10) a.fill([0, 0, i + 9], [47, 1, i + 9], 'glass'); },
    run: async (a) => {
      a.observer([24, 12, 20]);
      const p = a.player([24, 3, 20], { label: 'player' }); p.setGameMode('Creative'); p.fly();
      const pen = (i) => [(i % 4) * 12 + 3, 0, Math.floor(i / 4) * 10 + 4];
      const at = (i, d) => { const [x, , z] = pen(i); return a.at([x + 0.5 + d, 0.2, z + 0.5]); };
      const m = {};
      for (const [i, l] of [[0, 'given'], [1, 'givenCake'], [2, 'givenTwice'], [3, 'near1'], [4, 'near3'], [5, 'near5'], [6, 'near6'], [7, 'near7'], [8, 'stick'], [9, 'hurt'], [10, 'wet'], [11, 'sword']]) m[l] = await panda(a, pen(i), l);
      const give = async (l, item) => { a.hold(p, a.item(item, 4)); await a.wait(1); a.mark(`give ${item} ${l}`); p.interactWithEntity(m[l]); await a.wait(1); a.note(`gave ${item} ${l}`, [held(m[l]), a.carried(p)]); };
      await a.wait(10);
      await give('given', 'bamboo'); await give('givenCake', 'cake'); await give('givenTwice', 'bamboo'); await a.wait(5); await give('givenTwice', 'cake'); await give('stick', 'stick'); await give('hurt', 'bamboo'); await give('wet', 'bamboo');
      p.setItem(a.item('stick'), 0, true); a.run(`clear "${p.name}"`);
      for (const [l, i, d] of [['near1', 3, 1.3], ['near3', 4, 3], ['near5', 5, 5.3], ['near6', 6, 6.4], ['near7', 7, 7.4]]) { const it = a.dimension.spawnItem(a.item('bamboo', 3), at(i, d)); it.clearVelocity(); }
      await a.wait(100); a.mark('hurt'); m.hurt.applyDamage(1, { cause: 'magic' });
      const [wx, , wz] = pen(10); a.fill([wx - 1, 0, wz - 1], [wx + 1, 0, wz + 1], 'water'); a.mark('wet');
      for (let i = 0; i < 1500; i++) { for (const [l, e] of Object.entries(m)) if (e.isValid) a.change(l, 'mouth', held(e)); await a.wait(1); }
    } },
};
