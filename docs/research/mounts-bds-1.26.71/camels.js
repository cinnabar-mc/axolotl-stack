// Two fed camels; camels that sit down by themselves; what a sitting one does with a rider; horse armour; a horse in water.
import { attempt, board, equip, save, spot, value } from './lib.js';

const breed = (kind, food, { apart = 2, sit, event = 'minecraft:entity_spawned' } = {}) => ({
  run: async (a) => {
    const player = a.player([2, 0, 2]);
    const pair = [await a.grown(kind, [8 - apart / 2, 0, 8], { label: 'one' }), await a.grown(kind, [8 + apart / 2, 0, 8], { label: 'two' })];
    await a.wait(10);
    if (sit) for (const p of pair) attempt(() => p.triggerEvent('minecraft:start_sitting'));
    a.hold(player, a.item(food, 10));
    await a.wait(2);
    for (const p of pair) (a.note('fed', player.interactWithEntity(p)), await a.wait(3));
    a.note('left', attempt(() => player.getComponent('minecraft:inventory').container.getItem(0)?.amount));
    save(a, `breed${a.serial}`, [0, 0, 0], [15, 5, 15]);
    await a.wait(300);
    save(a, `breed${a.serial}end`, [0, 0, 0], [15, 5, 15]);
  },
});
// Many side by side: when each sits down and gets up again is in the events (`minecraft:start_sitting`).
const sits = (kind, { on, saddled, driven, wet } = {}) => ({
  size: [32, 6, 32], ticks: 1190, time: 14000,
  build: (a) => wet && a.fill([0, 0, 0], [31, 0, 31], 'water'),
  run: async (a) => {
    for (let x = 4; x < 32; x += 8) for (let z = 4; z < 32; z += 8) {
      const camel = await a.grown(kind, [x, 0, z], { label: 'camel' });
      if (!on) continue;
      const player = a.player([x + 2, 0, z], { label: 'on' });
      if (saddled) await equip(a, camel, player);
      if (!board(camel, player)) a.errors.push('nobody got on');
      if (driven) player.moveRelative(0, 1, 1);
    }
  },
});
const ARMOUR = [null, 'leather_horse_armor', 'copper_horse_armor', 'golden_horse_armor', 'iron_horse_armor', 'diamond_horse_armor', 'netherite_horse_armor'];
const armour = (kind) => ({
  time: 14000,
  run: async (a) => {
    for (const worn of ARMOUR) for (const [damage, cause] of [[5, 'entityAttack'], [12, 'entityAttack'], [5, 'fall']]) {
      const horse = await a.grown(kind, [8, 0, 8], { label: 'horse' });
      attempt(() => horse.triggerEvent('minecraft:on_tame'));
      await a.wait(2);
      if (worn) a.run(`replaceitem entity @e[type=${kind},x=${horse.location.x},y=${horse.location.y},z=${horse.location.z},r=2,c=1] slot.armor.body 0 ${worn}`);
      await a.wait(2);
      const from = value(horse, 'health');
      horse.applyDamage(damage, { cause });
      await a.wait(1);
      a.note('hit', [worn, damage, cause, Math.round((from - (attempt(() => value(horse, 'health')) ?? 0)) * 1000) / 1000]);
      horse.remove();
      await a.wait(1);
    }
  },
});
const swims = (kind) => ({
  size: [16, 12, 16], time: 14000,
  build: (a) => a.fill([0, 0, 0], [15, 5, 15], 'water'),
  run: async (a) => {
    const mob = await a.grown(kind, [8, 2, 8], { label: 'mob' });
    const rows = [];
    for (let i = 0; i < 160; i++) (rows.push([spot(a, mob, 3)[1], Math.round(mob.getVelocity().y * 1e4) / 1e4]), await a.wait(1));
    a.note('swims', rows);
  },
});
export const scenarios = {
  'breed camel cactus': breed('camel', 'cactus'), 'breed camel cactus apart': breed('camel', 'cactus', { apart: 6 }), 'breed camel cactus sitting': breed('camel', 'cactus', { sit: true }),
  'breed fox berries': breed('fox', 'sweet_berries'), 'breed cow wheat': breed('cow', 'wheat'),
  'sits camel': sits('camel'), 'sits camel_husk': sits('camel_husk'), 'sits camel ridden': sits('camel', { on: true }), 'sits camel saddled': sits('camel', { on: true, saddled: true }), 'sits camel driven': sits('camel', { on: true, saddled: true, driven: true }), 'sits camel wet': sits('camel', { wet: true }),
  'armour horse': armour('horse'), 'armour zombie_horse': armour('zombie_horse'),
  ...Object.fromEntries(['horse', 'donkey', 'mule', 'zombie_horse', 'skeleton_horse', 'camel', 'llama'].map((k) => [`swims ${k}`, swims(k)])),
};
