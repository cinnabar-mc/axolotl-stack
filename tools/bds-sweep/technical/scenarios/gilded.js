// M8: what turns a piglin on a player: no gold, gold worn in each place or only held, a screen opened and a guarded block broken by hand,
// by TNT, by a piston and by command, always 4 blocks from a grown piglin that cannot walk. Under 300 ticks, so that it stays one.
import { hold, options, play, spawn } from './acts.js';
import { shared } from './shared.js';

export { options };
const scenes = [];
const CELL = [1, 0, 1];
const wear = (c, p, slot, item) => c.run(`replaceitem entity ${p} slot.${slot} 0 ${item}`, false);
const SLOTS = ['armor.head', 'armor.chest', 'armor.legs', 'armor.feet', 'weapon.offhand'];
const scene = (name, { gold = ['armor.head', 'golden_helmet'], block, tool, acts = {}, more, kind = 'piglin', event, free, only, immune }) =>
  (only || !shared.only) &&
  scenes.push({
    name,
    build(c, p) {
      hold(c, p, tool);
      for (const slot of SLOTS) wear(c, p, slot, 'air');
      if (gold) wear(c, p, ...gold);
      // The setup's full resistance keeps every hunter off a player.
      c.run(`effect ${p} clear`, false);
      c.run(`effect ${p} instant_health 1 10 true`, false);
      c.run(`effect ${p} health_boost infinite 50 true`, false);
      if (immune) c.run(`effect ${p} resistance infinite 255 true`, false);
      if (block) c.run(`setblock ${c.text(CELL)} ${block}`, false);
      more?.(c, p);
      c.one = spawn(c, kind, 0.5, 5.5, { still: !free });
      if (event) c.one.triggerEvent(event);
    },
    acts: { 2: (c, p) => c.order(p, 'resync'), ...acts },
    watch(c, p, say) {
      say('target', c.one.isValid ? c.one.target?.typeId.slice(10) ?? 'none' : 'gone');
      if (c.one.isValid) say('is', ['angry', 'attack_cooldown', 'is_shaking'].filter((name) => c.one.hasComponent(`minecraft:${name}`)));
      if (shared.only && c.one.isValid) say('health', Math.round(c.player(p).getComponent('minecraft:health').currentValue));
      if (block) say('block', c.describe(CELL).split('[')[0]);
    },
  });
scene('no gold', { gold: null, only: true });
// Why a fresh one lets the player be: the same, free to walk, rested, angry; and somebody who surely hunts, for the reading of its target.
scene('no gold, a husk', { gold: null, kind: 'husk', only: true });
scene('no gold, a husk, full resistance', { gold: null, kind: 'husk', immune: true, only: true });
scene('no gold, it can walk', { gold: null, free: true, only: true });
for (const event of ['attack_cooldown_complete_event', 'become_angry_event']) scene(`no gold, ${event}`, { gold: null, event, free: true, only: true });
scene('a wither skeleton', { free: true, only: true, more: (c) => (c.prey = spawn(c, 'wither_skeleton', -2.5, 5.5)) });
scene('a brute', { kind: 'piglin_brute', free: true, only: true });
scene('no gold, struck by the player', { gold: null, free: true, only: true, acts: { 40: (c, p) => c.one.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.player(p) }) } });
for (const [slot, item] of [['armor.head', 'golden_helmet'], ['armor.chest', 'golden_chestplate'], ['armor.legs', 'golden_leggings'], ['armor.feet', 'golden_boots']]) scene(`wears ${item}`, { gold: [slot, item] });
scene('holds a golden sword', { gold: null, tool: 'golden_sword' });
scene('a golden helmet in the other hand', { gold: ['weapon.offhand', 'golden_helmet'] });
const AT = 60;
for (const block of ['chest', 'trapped_chest', 'ender_chest', 'barrel', 'undyed_shulker_box', 'copper_chest', 'furnace', 'hopper', 'dispenser', 'brewing_stand', 'crafting_table', 'enchanting_table', 'anvil', 'beacon', 'stone'])
  scene(`opens ${block}`, { block, acts: { [AT]: (c, p) => c.order(p, `use-on ${c.text(CELL)} 2`) } });
scene('opens its inventory', { acts: { [AT]: (c, p) => c.order(p, 'open-inventory'), 160: (c, p) => c.order(p, 'close-inventory') } });
scene('opens a cart with a chest', { more: (c) => (c.cart = c.dimension.spawnEntity('minecraft:chest_minecart', c.at([1.5, 0, 1.5]))), acts: { [AT]: (c, p) => c.order(p, `interact-named ${c.cart.id}`), 250: (c) => c.cart.remove() } });
for (const [block, tool, ticks] of [['gold_block', 'diamond_pickaxe', 14], ['gilded_blackstone', 'diamond_pickaxe', 8], ['nether_gold_ore', 'diamond_pickaxe', 14], ['chest', 'diamond_axe', 12], ['stone', 'diamond_pickaxe', 8]])
  scene(`breaks ${block}`, { block, tool, acts: { [AT]: (c, p) => c.order(p, `mine ${c.text(CELL)} 2 ${ticks}`), 120: (c, p) => c.order(p, 'stop') } });
scene('gold_block, by command', { block: 'gold_block', acts: { [AT]: (c) => c.run(`setblock ${c.text(CELL)} air destroy`) } });
scene('gold_block, by an explosion', { block: 'gold_block', acts: { [AT]: (c) => c.dimension.createExplosion(c.at([1.5, 0.5, 2.6]), 3, { breaksBlocks: true }) } });
scene('gold_block, by the player’s TNT', { block: 'gold_block', acts: { [AT]: (c, p) => c.dimension.createExplosion(c.at([1.5, 0.5, 2.6]), 3, { breaksBlocks: true, source: c.player(p) }) } });
scene('gold_block, pushed by a piston', { block: 'gold_block', more: (c) => c.run(`setblock ${c.text([0, 0, 1])} air`), acts: { [AT]: (c) => (c.run(`setblock ${c.text([2, 0, 1])} piston ["facing_direction"=4]`), c.run(`setblock ${c.text([3, 0, 1])} redstone_block`)) } });
export const scenarios = play('gilded', scenes.flatMap((s) => Array.from({ length: shared.times }, (_, i) => ({ ...s, name: `${s.name}, ${i}` }))), 260);
