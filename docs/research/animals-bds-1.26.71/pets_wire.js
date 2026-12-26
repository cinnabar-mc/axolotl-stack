// What a client is told of pets (played with --observer): poses, begging, sounds, armour.
import { attempt, each, held, place } from './animals.js';
const ids = (a, all) => { for (const [label, e] of Object.entries(all)) a.note('id', [label, e.id]); };
export const scenarios = {
  tamed: {
    size: [48, 8, 32],
    each: (a) => a.mark(`t${a.t}`),
    run: async (a) => {
      a.observer([24, 10, 16]);
      const p = a.player([24, 0, 8], { label: 'owner' });
      const m = {};
      let x = 2;
      for (const [label, kind] of [['wolfApi', 'wolf'], ['catApi', 'cat'], ['wolfItem', 'wolf'], ['catItem', 'cat'], ['wolfHurt', 'wolf'], ['catHurt', 'cat'], ['wolfFed', 'wolf']]) {
        a.fill([x - 1, 0, 0], [x - 1, 1, 6], 'glass');
        m[label] = await a.grown(kind, [x + 1, 0, 3], { label });
        x += 6;
      }
      a.fill([x - 1, 0, 0], [x - 1, 1, 6], 'glass'); a.fill([1, 0, 6], [x - 1, 1, 6], 'glass');
      ids(a, { ...m, owner: p });
      await a.wait(40);
      const tame = (l) => { a.mark(`tame ${l}`); m[l].getComponent('minecraft:tameable').tame(p); };
      tame('wolfApi'); tame('catApi');
      await a.wait(20);
      for (const [l, item] of [['wolfItem', 'bone'], ['catItem', 'cod']]) {
        for (let i = 0; i < 40 && m[l].getComponent('minecraft:tameable'); i++) {
          a.hold(p, a.item(item, 64)); await a.wait(1); a.mark(`feed ${l}`); p.interactWithEntity(m[l]); await a.wait(3);
        }
      }
      p.setItem(undefined ?? a.item('stick'), 0, true); a.run(`clear "${p.name}"`);
      await a.wait(20);
      for (const l of ['wolfApi', 'catApi', 'wolfItem', 'catItem']) for (let i = 0; i < 2; i++) { a.mark(`click ${l}`); p.interactWithEntity(m[l]); await a.wait(12); }
      for (const [l, sit] of [['wolfHurt', 0], ['catHurt', 0]]) { tame(l); await a.wait(5); }
      // Sat down by a click, or by the taming, both kinds are hurt while they sit.
      for (const l of ['wolfHurt', 'catHurt']) { a.mark(`click ${l}`); p.interactWithEntity(m[l]); await a.wait(10); }
      for (let i = 0; i < 2; i++) for (const l of ['wolfHurt', 'catHurt']) { a.mark(`hurt ${l}`); m[l].applyDamage(1, { cause: 'magic' }); await a.wait(12); a.mark(`click ${l}`); p.interactWithEntity(m[l]); await a.wait(12); }
      for (const l of ['wolfHurt', 'catHurt']) { a.mark(`owner hits ${l}`); p.attackEntity(m[l]); await a.wait(20); a.mark(`owner hits ${l} again`); p.attackEntity(m[l]); await a.wait(20); }
      // Armour.
      tame('wolfFed'); await a.wait(5);
      const w = m.wolfFed;
      a.hold(p, 'wolf_armor'); await a.wait(1); a.mark('armour'); a.note('armour', p.interactWithEntity(w)); await a.wait(5);
      for (const cause of ['entityAttack', 'fall', 'fire', 'fireTick', 'lava', 'projectile', 'blockExplosion', 'entityExplosion', 'contact', 'drowning', 'freezing', 'suffocation', 'magic', 'thorns', 'wither', 'starve', 'void', 'override', 'selfDestruct', 'lightning', 'anvil', 'fallingBlock', 'stalactite', 'stalagmite', 'magma', 'campfire', 'soulCampfire', 'flyIntoWall', 'piston', 'sonicBoom', 'ramAttack', 'maceSmash', 'temperature', 'none']) {
        if (!w.isValid) break;
        const h = w.getComponent('minecraft:health'); h.resetToMaxValue(); await a.wait(12);
        const before = h.currentValue; a.mark(`armour ${cause}`);
        const did = attempt(() => w.applyDamage(2.5, { cause })); await a.wait(1);
        const worn = attempt(() => w.getComponent('minecraft:equippable')?.getEquipment('Body')?.getComponent('minecraft:durability')?.damage);
        a.note('armour took', [cause, did ?? 'threw', w.isValid ? h.currentValue - before : 'dead', worn ?? 'unread']);
      }
      await a.wait(5);
    },
  },
};
