// M2: what is left when something that carries a thing dies, what /kill does to one nothing hurts, and the health a wither
// ends its growth with. Each in a glass pen; everything on the floor 30 ticks after is told.
import { ItemStack } from '@minecraft/server';

export const options = { spacing: 9, columns: 6, settle: 20, first: [8, 8], time: 'midnight', rules: ['dofiretick false', 'mobgriefing false'] };
export const scenarios = {};
const box = (one) => one.getComponent('minecraft:inventory').container;
const put = (one, slot, item, amount = 1) => box(one).setItem(slot, new ItemStack(`minecraft:${item}`, amount));
const event = (name) => (c, e) => e.triggerEvent(name);
const kill = (c, e) => e.kill();
const command = (c, e) => (e.addTag('end'), c.run('kill @e[tag=end]', false));
const blow = (c, e) => e.applyDamage(10000, { cause: 'fall' });
const CASES = {
  'a donkey with a full chest': ['donkey', 'minecraft:spawn_tame_adult', [event('minecraft:on_chest'), (c, e) => put(e, 1, 'stone', 5), blow]],
  'a donkey with an empty chest': ['donkey', 'minecraft:spawn_tame_adult', [event('minecraft:on_chest'), blow]],
  'a mule with a chest': ['mule', undefined, [event('minecraft:on_tame'), event('minecraft:on_chest'), (c, e) => put(e, 1, 'stone', 5), blow]],
  'a llama with a chest and a carpet': ['llama', 'minecraft:spawn_tame_adult', [event('minecraft:on_chest'), (c, e) => (put(e, 0, 'blue_carpet'), put(e, 1, 'stone', 5)), blow]],
  'a trader llama with a chest': ['trader_llama', 'minecraft:spawn_tame_adult', [event('minecraft:on_chest'), (c, e) => put(e, 1, 'stone', 5), blow]],
  'a horse with saddle and armour': ['horse', 'minecraft:spawn_tame_adult', [(c, e) => (put(e, 0, 'saddle'), put(e, 1, 'iron_horse_armor')), blow]],
  'a pig with a saddle': ['pig', undefined, [event('minecraft:on_saddled'), blow]],
  'a pig whose saddle is off again': ['pig', undefined, [event('minecraft:on_saddled'), event('minecraft:on_unsaddled'), blow]],
  'a strider with a saddle': ['strider', 'minecraft:spawn_adult', [event('minecraft:on_saddled'), blow]],
  'an npc, a blow': ['npc', undefined, [blow]],
  'an npc, killed by a script': ['npc', undefined, [kill]],
  'an npc, /kill': ['npc', undefined, [command]],
  'a cushion, /kill': ['cushion', undefined, [command]],
  'a cushion, a blow': ['cushion', undefined, [blow]],
  'a raid captain': ['pillager', 'minecraft:promote_to_illager_captain', [blow]],
  'a sulfur cube with a block': ['sulfur_cube', undefined, [(c, e) => (e.addTag('now'), c.run('replaceitem entity @e[tag=now] slot.weapon.mainhand 0 stone'), e.removeTag('now')), blow]],
  'a wither that grows up': ['wither', undefined, []],
};
for (const [name, [kind, spawn, acts]] of Object.entries(CASES))
  scenarios[name] = {
    ticks: kind === 'wither' ? 300 : 90,
    build: (c) => c.fill([-3, 0, -3], [3, 5, 3], kind === 'wither' ? 'bedrock' : 'glass').fill([-2, 0, -2], [2, 4, 2], 'air'),
    at: {
      2(c) {
        c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 0.5]), spawn ? { spawnEvent: spawn } : undefined);
      },
      ...Object.fromEntries(acts.map((act, i) => [8 + 4 * i, (c) => c.one.isValid && act(c, c.one)])),
    },
    each(c, t) {
      if (t < 3) return;
      const health = c.one?.isValid ? c.one.getComponent('minecraft:health') : undefined;
      if (kind === 'wither') return void (t % 20 === 0 && c.change('health', health ? [health.currentValue, health.effectiveMax] : null));
      c.change('health', health ? health.currentValue : c.one?.isValid ? 'none' : 'gone');
      if (t === 80) {
        const near = c.entities([[-3, 0, -3], [3, 5, 3]]);
        c.note('left', near.filter((e) => e.typeId === 'minecraft:item').map((e) => c.stackOf(e)).sort());
        near.forEach((e) => e.remove());
      }
    },
  };
