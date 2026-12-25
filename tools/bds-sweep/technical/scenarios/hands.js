// M4: what a player's hand does to a mob: food for a hurt one, a young one and one ready to breed; dyes, also on another's
// pet; buckets with fish; bones; shears and bowls; a name tag; and two clicks in one tick. The scenes that are drawn
// by lot (taming, the colours of lambs) are played `TIMES` times.
import { ItemStack } from '@minecraft/server';
import { PLAYERS } from './clicks.js';
import { click, hold, options, play, round, spawn } from './acts.js';
import { shared } from './shared.js';

export { options };
const scenes = [];
const part = (one, name) => (one?.isValid ? one.getComponent(`minecraft:${name}`) : undefined);
const facts = (one) => {
  if (!one?.isValid) return 'gone';
  const out = { health: round(part(one, 'health')?.currentValue ?? 0) };
  for (const flag of ['is_baby', 'is_tamed', 'is_sheared', 'is_saddled', 'is_chested']) if (part(one, flag)) out[flag.slice(3)] = true;
  for (const value of ['color', 'variant', 'mark_variant', 'skin_id']) if (part(one, value)?.value) out[value] = part(one, value).value;
  if (one.nameTag) out.name = one.nameTag;
  if (part(one, 'sitting') ?? one.isSitting) out.sits = true;
  const owner = part(one, 'tameable')?.tamedToPlayer?.name;
  if (owner) out.owner = PLAYERS.indexOf(owner) >= 0 ? 'a player' : owner;
  return out;
};
const watch = (c, player, say) => {
  for (const [name, one] of c.mobs) say(name, facts(one));
  const others = c.dimension.getEntities({ location: c.at([0.5, 0, 2.5]), maxDistance: 6, excludeTypes: ['minecraft:player', 'minecraft:xp_orb'] }).filter((e) => !c.mobs.some(([, own]) => own.isValid && own.id === e.id));
  say('new', others.map((e) => (e.typeId === 'minecraft:item' ? c.stackOf(e) : `${e.typeId.slice(10)} ${JSON.stringify(facts(e))}`)).sort());
  const carried = c.carried(player);
  say('carried', carried);
};
const scene = (name, build, acts) => scenes.push({ name, build, acts, watch });
const one = (c) => c.one;
const hurt = (c, by) => part(c.one, 'health').setCurrentValue(part(c.one, 'health').currentValue - by);
const food = { cow: 'wheat', pig: 'carrot', chicken: 'wheat_seeds', sheep: 'wheat', wolf: 'beef', cat: 'cod', horse: 'golden_apple', donkey: 'hay_block', llama: 'hay_block', rabbit: 'dandelion', turtle: 'seagrass', goat: 'wheat', hoglin: 'crimson_fungus',
  strider: 'warped_fungus', camel: 'cactus', fox: 'sweet_berries', bee: 'poppy', panda: 'bamboo', axolotl: 'tropical_fish_bucket', frog: 'slime_ball', sniffer: 'torchflower_seeds', armadillo: 'spider_eye', mooshroom: 'wheat', happy_ghast: 'snowball', parrot: 'wheat_seeds' };
for (const [kind, item] of Object.entries(food)) {
  // Three feeds each: the hurt grown one, the young one and one that is whole.
  scene(`${kind}, grown and hurt, fed ${item} three times`, (c, p) => (hold(c, p, [item, item.includes('bucket') ? 1 : 8]), (c.one = spawn(c, kind, 0.5, 2.5)), hurt(c, Math.min(5, part(c.one, 'health').currentValue - 1))),
    { ...click(6, one), ...click(16, one), ...click(26, one) });
  scene(`${kind}, young, fed ${item} twice`, (c, p) => (hold(c, p, [item, item.includes('bucket') ? 1 : 8]), (c.one = spawn(c, kind, 0.5, 2.5, { event: 'minecraft:entity_born' }))), { ...click(6, one), ...click(16, one) });
}
for (const [kind, item, event] of [['sheep', 'blue_dye'], ['sheep', 'lapis_lazuli'], ['sheep', 'white_dye'], ['sheep', 'shears'], ['sheep', 'name_tag'], ['wolf', 'bone'], ['mooshroom', 'shears'], ['mooshroom', 'bowl'], ['mooshroom', 'bucket'], ['cow', 'bucket'], ['goat', 'bucket'],
  ['snow_golem', 'shears'], ['pig', 'saddle'], ['iron_golem', 'iron_ingot'], ['creeper', 'flint_and_steel'], ['armadillo', 'brush'], ['cow', 'glow_ink_sac'], ['villager_v2', 'name_tag'], ['horse', 'saddle'], ['donkey', 'chest'], ['llama', 'chest'], ['zombie', 'golden_apple']])
  scene(`${item} on a ${kind}, twice`, (c, p) => (hold(c, p, [item, 1]), (c.one = spawn(c, kind, 0.5, 2.5, { event }))), { ...click(6, one), ...click(16, one) });
// Buckets: with a free slot and without, in creative.
for (const kind of ['cod', 'salmon', 'tropicalfish', 'pufferfish', 'axolotl', 'tadpole'])
  for (const [how, amount, full, mode] of [['one bucket', 1, false, 'survival'], ['two buckets', 2, false, 'survival'], ['two buckets, no free slot', 2, true, 'survival'], ['two buckets, creative', 2, false, 'creative']])
    scene(`${kind}, ${how}`, (c, p) => {
      hold(c, p, ['water_bucket', 1]);
      const box = c.player(p).getComponent('minecraft:inventory').container;
      if (full) for (let slot = 1; slot < 36; slot++) box.setItem(slot, new ItemStack('minecraft:dirt', 64));
      if (amount === 2 && !full) box.setItem(1, new ItemStack('minecraft:water_bucket', 1));
      c.run(`gamemode ${mode} ${p}`, false);
      c.one = spawn(c, kind, 0.5, 2.5);
      c.one.nameTag = 'Fish';
    }, click(6, one));
// A pet of its own and of another: hurt, dyed, hit, sent to sit.
for (const kind of ['wolf', 'cat']) {
  const pet = (c, p, owner) => ((c.one = spawn(c, kind, 0.5, 2.5)), part(c.one, 'tameable').tame(c.player(owner ?? p)));
  const other = (p) => PLAYERS[(PLAYERS.indexOf(p) + 1) % PLAYERS.length];
  scene(`its own ${kind}, clicked twice`, (c, p) => (hold(c, p), pet(c, p)), { ...click(10, one), ...click(30, one) });
  scene(`its own ${kind}, sitting, is hurt`, (c, p) => (hold(c, p), pet(c, p)), { ...click(10, one), 30: (c) => c.one.applyDamage(1, { cause: 'fall' }) });
  scene(`its own ${kind}, dyed`, (c, p) => (hold(c, p, ['blue_dye', 2]), pet(c, p)), click(10, one));
  scene(`another's ${kind}, dyed`, (c, p) => (hold(c, p, ['blue_dye', 2]), pet(c, p, other(p))), click(10, one));
  scene(`another's ${kind}, clicked`, (c, p) => (hold(c, p), pet(c, p, other(p))), click(10, one));
}
// Two clicks in one tick: a bucket and a second bucket, two feeds.
scene('two feeds in one tick', (c, p) => (hold(c, p, ['wheat', 8]), (c.one = spawn(c, 'cow', 0.5, 2.5))), { 6: (c, p) => (c.order(p, `interact-named ${c.one.id}`), c.order(p, `interact-named ${c.one.id}`)) });
scene('two shears in one tick', (c, p) => (hold(c, p, ['shears', 1]), (c.one = spawn(c, 'sheep', 0.5, 2.5))), { 6: (c, p) => (c.order(p, `interact-named ${c.one.id}`), c.order(p, `interact-named ${c.one.id}`)) });
scene('two bowls in one tick', (c, p) => (hold(c, p, ['bowl', 4]), (c.one = spawn(c, 'mooshroom', 0.5, 2.5))), { 6: (c, p) => (c.order(p, `interact-named ${c.one.id}`), c.order(p, `interact-named ${c.one.id}`)) });
for (let i = 0; i < shared.times; i++) {
  scene(`taming a wolf, ${i}`, (c, p) => (hold(c, p, ['bone', 16]), (c.one = spawn(c, 'wolf', 0.5, 2.5))), Object.assign({}, ...Array.from({ length: 12 }, (_, n) => click(6 + 4 * n, one))));
  for (const [first, second] of [[0, 14], [11, 4], [0, 15], [14, 4], [1, 5]])
    scene(`lambs of ${first} and ${second}, ${i}`, (c, p) => {
      hold(c, p, ['wheat', 8]);
      for (const [colour, x] of [[first, 0], [second, 1.2]]) part(spawn(c, 'sheep', x, 2.5, { still: false }), 'color').value = colour;
    }, { ...click(4, (c) => c.mobs[0][1]), ...click(8, (c) => c.mobs[1][1]) });
}
export const scenarios = play('hands', scenes, 100);
