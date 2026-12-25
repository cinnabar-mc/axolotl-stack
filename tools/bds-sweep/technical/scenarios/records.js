// M2: the records BDS saves of every actor: as it comes, as its young, with a name, and holding what it can keep
// (`shared.kinds`); or many of one kind, for what a spawn draws by lot (`shared.many`). The runner reads the world
// after the stop; a tag tells which record is whose.
import { ItemStack, world } from '@minecraft/server';
import { shared } from './shared.js';

const TICKS = 160;
export const scenarios = {};
export const options = shared.many
  ? { settle: 20, first: [8, 8], time: 'midnight', areas: [[-160, -160, 159, 159]] }
  : { spacing: 7, columns: 22, settle: 20, first: [8, 8], time: 'midnight', rules: ['dofiretick false'] };
const part = (one, name) => one.getComponent(`minecraft:${name}`);
const box = (one) => part(one, 'inventory')?.container;
const put = (one, slot, item, amount = 1) => box(one).setItem(slot, new ItemStack(`minecraft:${item}`, amount));
const replace = (c, one, slot, index, item, amount = 1) => {
  one.addTag('now');
  c.run(`replaceitem entity @e[tag=now] ${slot} ${index} ${item} ${amount}`);
  one.removeTag('now');
};
const beside = (c, kind, x = 1.2) => c.dimension.spawnEntity(`minecraft:${kind}`, c.at([x, 0, 0.5]));
// name: [kind, spawn event, what is done to it at tick 6]
const CASES = {
  'a donkey with a chest': ['donkey', 'minecraft:spawn_tame_adult', (c, e) => e.triggerEvent('minecraft:on_chest'), (c, e) => (put(e, 1, 'stone', 5), put(e, 15, 'apple', 2))],
  'a mule with a chest': ['mule', undefined, (c, e) => e.triggerEvent('minecraft:on_tame'), (c, e) => e.triggerEvent('minecraft:on_chest'), (c, e) => put(e, 1, 'stone', 5)],
  'a llama with a chest and a carpet': ['llama', 'minecraft:spawn_tame_adult', (c, e) => e.triggerEvent('minecraft:on_chest'), (c, e) => (put(e, 0, 'blue_carpet'), put(e, 1, 'stone', 5))],
  'a horse with saddle and armour': ['horse', 'minecraft:spawn_tame_adult', (c, e) => (put(e, 0, 'saddle'), put(e, 1, 'iron_horse_armor'))],
  'a nautilus with saddle and armour': ['nautilus', 'minecraft:spawn_tame_adult', (c, e) => (put(e, 0, 'saddle'), put(e, 1, 'iron_nautilus_armor'))],
  'a zombie horse with a saddle': ['zombie_horse', undefined, (c, e) => part(e, 'tamemount') && e.triggerEvent('minecraft:on_tame'), (c, e) => put(e, 0, 'saddle')],
  'a camel with a saddle': ['camel', 'minecraft:spawn_adult', (c, e) => put(e, 0, 'saddle')],
  'a pig with a saddle': ['pig', undefined, (c, e) => e.triggerEvent('minecraft:on_saddled')],
  'a sheared sheep': ['sheep', undefined, (c, e) => e.triggerEvent('minecraft:on_sheared')],
  'a happy ghast with a harness': ['happy_ghast', 'minecraft:spawn_adult', (c, e) => replace(c, e, 'slot.armor.body', 0, 'blue_harness')],
  'a wolf with armour': ['wolf', undefined, (c, e) => replace(c, e, 'slot.armor.body', 0, 'wolf_armor')],
  'a piglin with gold': ['piglin', undefined, (c, e) => replace(c, e, 'slot.inventory', 0, 'gold_ingot', 3), (c, e) => replace(c, e, 'slot.inventory', 1, 'golden_sword')],
  'a villager with bread': ['villager_v2', undefined, (c, e) => replace(c, e, 'slot.inventory', 0, 'bread', 7)],
  'an allay with a cookie': ['allay', undefined, (c, e) => replace(c, e, 'slot.weapon.mainhand', 0, 'cookie'), (c, e) => replace(c, e, 'slot.inventory', 0, 'cookie', 3)],
  'a zombie in armour': ['zombie', undefined, ...['head', 'chest', 'legs', 'feet'].map((slot, i) => (c, e) => replace(c, e, `slot.armor.${slot}`, 0, `iron_${['helmet', 'chestplate', 'leggings', 'boots'][i]}`)), (c, e) => replace(c, e, 'slot.weapon.mainhand', 0, 'iron_sword')],
  'an armor stand in armour': ['armor_stand', undefined, (c, e) => replace(c, e, 'slot.armor.head', 0, 'iron_helmet'), (c, e) => replace(c, e, 'slot.weapon.mainhand', 0, 'iron_sword')],
  'a chest minecart with items': ['chest_minecart', undefined, (c, e) => put(e, 3, 'stone', 5)],
  'a chest boat with items': ['chest_boat', undefined, (c, e) => put(e, 3, 'stone', 5)],
  'a hopper minecart with items': ['hopper_minecart', undefined, (c, e) => put(e, 1, 'stone', 5)],
  'a boat with a zombie in it': ['boat', undefined, (c, e) => part(e, 'rideable').addRider(beside(c, 'zombie'))],
  'a pig with a rider': ['pig', undefined, (c, e) => e.triggerEvent('minecraft:on_saddled'), (c, e) => c.note('rides', part(e, 'rideable').addRider(beside(c, 'cow')))],
  'a warden angry at a cow': ['warden', undefined, (c, e) => e.applyDamage(1, { cause: 'entityAttack', damagingEntity: beside(c, 'cow') })],
  'a wolf angry at a sheep': ['wolf', undefined, (c, e) => e.applyDamage(1, { cause: 'entityAttack', damagingEntity: beside(c, 'pig') })],
  'an evoker beside a villager': ['evocation_illager', undefined, (c) => beside(c, 'villager_v2')],
  'a villager zombie being cured': ['zombie_villager_v2', undefined, (c, e) => e.triggerEvent('villager_converted')],
  'a librarian': ['villager_v2', 'minecraft:spawn_librarian'],
  'a captain of a raid': ['pillager', 'minecraft:promote_to_illager_captain'],
  'a captain of a patrol': ['pillager', 'minecraft:promote_to_patrol_captain'],
  'a primed creeper': ['creeper', 'minecraft:start_exploding_forced'],
  'a charged creeper': ['creeper', 'minecraft:become_charged'],
  'a poisoned cow': ['cow', undefined, (c, e) => e.addEffect('poison', 2000, { amplifier: 1 })],
  'a burning cow': ['cow', undefined, (c, e) => (e.addEffect('fire_resistance', 2000), e.setOnFire(100, true))],
  'a hurt cow': ['cow', undefined, (c, e) => e.applyDamage(3)],
  'an ageing calf': ['cow', 'minecraft:entity_born'],
  'a shulker on a wall': ['shulker', undefined],
  'a bee that left its hive': ['bee', 'minecraft:exited_hive'],
  'a rabbit in the snow': ['rabbit', 'in_snow'],
  'a creaking of a heart': ['creaking', 'minecraft:entity_spawned_by_creaking_heart'],
  'a drowned that spawned by itself': ['drowned', 'minecraft:entity_spawned'],
  'an oxidized golem': ['copper_golem', 'minecraft:from_player_oxidized'],
};
const pen = (c) => c.fill([-2, 0, -2], [2, 3, 2], 'glass').fill([-1, 0, -1], [1, 2, 1], 'air');
if (shared.many) {
  // Every kind so many times, 200 a tick, spread over 20 x 20 chunks.
  const all = shared.many.flatMap((kind) => Array.from({ length: shared.times }, () => kind));
  const events = shared.events ?? {};
  scenarios.many = {
    ticks: Math.ceil(all.length / 200) + 12,
    each(c, t) {
      for (const [i, kind] of all.slice((t - 2) * 200, (t - 1) * 200).entries()) {
        if (t < 2) return;
        const n = (t - 2) * 200 + i;
        const x = -158 + 3 * ((n * 37) % 105) + 0.5;
        const z = -158 + 3 * (Math.floor((n * 37) / 105) % 105) + 0.5;
        const one = c.dimension.spawnEntity(`minecraft:${kind}`, { x, y: -60, z }, events[kind] ? { spawnEvent: events[kind] } : undefined);
        one.addTag('many');
      }
    },
  };
} else {
  for (const kind of shared.kinds)
    for (const [how, event] of [['plain'], ['young', 'minecraft:entity_born'], ['named']])
      scenarios[`${kind}, ${how}`] = {
        ticks: TICKS,
        build: pen,
        at: {
          2(c) {
            const { x, y, z } = c.at([0.5, 0, 0.5]);
            const before = new Set(c.entities([[-3, 0, -3], [3, 3, 3]]).map((e) => e.id));
            c.run(how === 'named' ? `summon ${kind} Census ${x} ${y} ${z}` : `summon ${kind} ${x} ${y} ${z}${event ? ` 0 0 ${event}` : ''}`);
            const all = c.entities([[-3, 0, -3], [3, 3, 3]]).filter((e) => !before.has(e.id));
            (all.find((e) => e.typeId.startsWith(`minecraft:${kind}`)) ?? all[0])?.addTag(`${kind}, ${how}`);
          },
        },
      };
  for (const [name, [kind, event, ...acts]] of Object.entries(CASES))
    scenarios[name] = {
      ticks: TICKS,
      build: pen,
      at: {
        [TICKS - 60]: (c) => {
          c.one = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 0, 0.5]), event ? { spawnEvent: event } : undefined);
          c.one.addTag(name);
        },
        ...Object.fromEntries(acts.map((act, i) => [TICKS - 56 + 3 * i, (c) => act(c, c.one)])),
      },
    };
}
