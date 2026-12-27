// Pairs with stats of their own and what their young draw: health, speed, jump, strength, coat, markings.
import { attempt, save, tame, value } from './lib.js';

const FOOD = { horse: 'golden_carrot', donkey: 'golden_carrot', llama: 'hay_block', camel: 'cactus' };
const read = (e) => [attempt(() => e.getComponent('minecraft:health').effectiveMax), value(e, 'movement'), value(e, 'strength'), value(e, 'variant'), value(e, 'mark_variant')];
const pairs = (one, two, repeat, hurt = 0) => ({
  repeat, size: [16, 6, 16],
  run: async (a) => {
    const player = a.player([2, 0, 2]);
    const born = [];
    for (let n = 0; n < 14 && a.t < 2100; n++) {
      const pair = [await a.grown(one, [7, 0, 8], { label: 'parent' }), await a.grown(two, [9, 0, 8], { label: 'parent' })];
      await a.wait(2);
      for (const parent of pair) tame(parent, player);
      await a.wait(2);
      for (const parent of pair) {
        a.hold(player, a.item(FOOD[parent.typeId.slice(10)], 5));
        await a.wait(1);
        player.interactWithEntity(parent);
        await a.wait(2);
      }
      if (hurt) (pair[0].applyDamage(hurt, { cause: 'fall' }), await a.wait(1), save(a, `hurt${a.serial}n${n}`, [0, 0, 0], [15, 5, 15]));
      const ids = new Set(pair.map((p) => p.id));
      let foal;
      const from = a.t;
      await a.until(() => (foal = a.dimension.getEntities({ location: a.at([-1, -1, -1]), volume: { x: 18, y: 8, z: 18 } })
        .find((e) => !ids.has(e.id) && ['horse', 'donkey', 'mule', 'llama', 'camel'].includes(e.typeId.slice(10)))), 220);
      if (foal) {
        await a.wait(1);
        born.push(foal.typeId.slice(10));
        save(a, `born${a.serial}n${n}`, [0, 0, 0], [15, 5, 15]);
        a.note('young', [pair.map(read), read(foal), a.t - from]);
      } else a.note('none', [pair.map(read), a.t - from]);
      for (const e of [...pair, foal]) e?.remove();
      a.run('kill @e[type=xp_orb,x=' + a.origin.x + ',y=-60,z=' + a.origin.z + ',r=30]', false);
      await a.wait(2);
    }
  },
});
// The spawn egg used on a grown mob: what its young takes after.
const egg = (kind, repeat) => ({
  repeat,
  run: async (a) => {
    const player = a.player([2, 0, 2]);
    for (let n = 0; n < 12; n++) {
      const parent = await a.grown(kind, [8, 0, 8], { label: 'parent' });
      if (kind === 'llama') tame(parent, player);
      a.hold(player, a.item(`${kind}_spawn_egg`, 5));
      await a.wait(2);
      player.interactWithEntity(parent);
      await a.wait(3);
      save(a, `egg${a.serial}n${n}`, [0, 0, 0], [15, 5, 15]);
      for (const e of a.dimension.getEntities({ type: `minecraft:${kind}`, location: a.at([-1, -1, -1]), volume: { x: 18, y: 8, z: 18 } })) e.remove();
      await a.wait(1);
    }
  },
});
export const scenarios = {
  'horse horse': pairs('horse', 'horse', 12), 'horse donkey': pairs('horse', 'donkey', 4), 'donkey donkey': pairs('donkey', 'donkey', 4),
  'llama llama': pairs('llama', 'llama', 12), 'camel camel': pairs('camel', 'camel', 1),
  'hurt horses': pairs('horse', 'horse', 2, 9), 'egg llama': egg('llama', 10), 'egg horse': egg('horse', 6),
};
