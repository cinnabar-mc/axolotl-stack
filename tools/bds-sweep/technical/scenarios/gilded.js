// M8: what turns a piglin on a player: no gold, gold worn in each place or only held, a screen opened and a guarded block broken by hand,
// by TNT, by a piston and by command, always 4 blocks from a grown piglin. Under 300 ticks, so that it stays one.
import { hold, options, play, spawn } from './acts.js';
import { shared } from './shared.js';

export { options };
const scenes = [];
const CELL = [1, 0, 1];
const wear = (c, p, slot, item) => c.run(`replaceitem entity ${p} slot.${slot} 0 ${item}`, false);
const SLOTS = ['armor.head', 'armor.chest', 'armor.legs', 'armor.feet', 'weapon.offhand'];
const scene = (name, { gold = ['armor.head', 'golden_helmet'], block, tool, acts = {}, more, kind = 'piglin', event, only, immune, cell = CELL }) =>
  (!shared.only || shared.only === (only === 'broken' ? only : only ? 'gold' : 'touch')) &&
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
      if (block) c.run(`setblock ${c.text(cell)} ${block}`, false);
      more?.(c, p);
      c.near = false;
      c.blows = 0;
      c.health = 0;
      c.one = spawn(c, kind, 0.5, 5.5, { still: false });
      // Arrows miss: these come with a sword.
      if (shared.only === 'broken') {
        for (let i = 0; i < 60 && c.one.runCommand('testfor @s[hasitem={item=crossbow,location=slot.weapon.mainhand}]').successCount; i++) {
          c.one.remove();
          c.one = spawn(c, kind, 0.5, 5.5, { still: false });
        }
      }
      if (event) c.one.triggerEvent(event);
    },
    acts: { 2: (c, p) => c.order(p, 'resync'), ...acts },
    watch(c, p, say) {
      // What a script reads as a mob's target stays empty: it comes, and it hurts.
      const who = c.player(p);
      const { x, z } = c.one.isValid ? c.one.location : who.location;
      say('stands', c.one.isValid);
      if (!c.near && Math.hypot(x - who.location.x, z - who.location.z) < 2) say('comes', (c.near = true));
      const health = who.getComponent('minecraft:health').currentValue;
      if (health < c.health - 0.5) say('hurts', (c.blows += 1));
      c.health = health;
      if (c.one.isValid) say('is', ['angry', 'attack_cooldown', 'is_shaking'].filter((name) => c.one.hasComponent(`minecraft:${name}`)));
      if (block) say('block', c.describe(cell).split('[')[0]);
    },
  });
scene('no gold', { gold: null, only: true });
// Why a fresh one lets the player be: the same, rested, angry; and somebody who surely hunts.
scene('no gold, a husk', { gold: null, kind: 'husk', only: true });
scene('no gold, a husk, full resistance', { gold: null, kind: 'husk', immune: true, only: true });
for (const event of ['attack_cooldown_complete_event', 'become_angry_event']) scene(`no gold, ${event}`, { gold: null, event, only: true });
scene('a wither skeleton', { only: true, more: (c) => (c.prey = spawn(c, 'wither_skeleton', -2.5, 5.5)) });
scene('a brute', { kind: 'piglin_brute', only: true });
scene('no gold, struck by the player', { gold: null, only: true, acts: { 40: (c, p) => c.one.applyDamage(1, { cause: 'entityAttack', damagingEntity: c.player(p) }) } });
for (const [slot, item] of [['armor.head', 'golden_helmet'], ['armor.chest', 'golden_chestplate'], ['armor.legs', 'golden_leggings'], ['armor.feet', 'golden_boots']]) scene(`wears ${item}`, { gold: [slot, item] });
scene('holds a golden sword', { gold: null, tool: 'golden_sword' });
scene('a golden helmet in the other hand', { gold: ['weapon.offhand', 'golden_helmet'] });
const AT = 30;
for (const block of ['chest', 'trapped_chest', 'ender_chest', 'barrel', 'undyed_shulker_box', 'copper_chest', 'furnace', 'hopper', 'dispenser', 'brewing_stand', 'crafting_table', 'enchanting_table', 'anvil', 'beacon', 'stone'])
  scene(`opens ${block}`, { block, acts: { [AT]: (c, p) => c.order(p, `use-on ${c.text(CELL)} 2`) } });
scene('opens its inventory', { acts: { [AT]: (c, p) => c.order(p, 'open-inventory'), 120: (c, p) => c.order(p, 'close-inventory') } });
scene('opens a cart with a chest', { more: (c) => (c.cart = c.dimension.spawnEntity('minecraft:chest_minecart', c.at([1.5, 0, 1.5]))), acts: { [AT]: (c, p) => c.order(p, `interact-named ${c.cart.id}`), 170: (c) => c.cart.remove() } });
// Each in a cell of its own: BDS goes on breaking what is put where a player mined last.
for (const [block, tool, ticks, cell] of [['gold_block', 'diamond_pickaxe', 14, [-1, 0, 1]], ['gilded_blackstone', 'diamond_pickaxe', 8, [-2, 0, 1]], ['nether_gold_ore', 'diamond_pickaxe', 14, [-1, 0, 2]], ['chest', 'diamond_axe', 12, [-2, 0, 2]], ['stone', 'diamond_pickaxe', 8, [2, 0, 2]]])
  scene(`breaks ${block}`, { block, tool, cell, acts: { [AT]: (c, p) => c.order(p, `mine ${c.text(cell)} 2 ${ticks}`), [AT + 20]: (c, p) => c.order(p, 'release'), [AT + 24]: (c, p) => c.order(p, 'stop') } });
scene('gold_block, by command', { block: 'gold_block', acts: { [AT]: (c) => c.run(`setblock ${c.text(CELL)} air destroy`) } });
// Inside the chest and so small that nobody else feels it.
for (const [who, source] of [['nobody', false], ['the player', true]])
  scene(`chest, blown up by ${who}`, { block: 'chest', acts: { [AT]: (c, p) => c.dimension.createExplosion(c.at([1.5, 0.5, 1.5]), 1, { breaksBlocks: true, source: source ? c.player(p) : undefined }) } });
const ways = {
  'by hand': { tool: 'diamond_pickaxe', acts: { [AT]: (c, p) => c.order(p, `mine ${c.text([-1, 0, 1])} 2 14`), [AT + 20]: (c, p) => c.order(p, 'release'), [AT + 24]: (c, p) => c.order(p, 'stop') }, cell: [-1, 0, 1] },
  'by /setblock destroy': { acts: { [AT]: (c) => c.run(`setblock ${c.text(CELL)} air destroy`) } },
  'by /setblock': { acts: { [AT]: (c) => c.run(`setblock ${c.text(CELL)} air`) } },
  'by a piston, which moves it': { acts: { [AT]: (c) => c.fill([1, -2, 1], [1, -2, 1], 'redstone_block').run(`setblock ${c.text([1, -1, 1])} piston ["facing_direction"=1]`) } },
  'not at all': {},
};
for (const [name, more] of Object.entries(ways)) scene(`gold_block, ${name}`, { block: 'gold_block', only: 'broken', ...more });
// Anger and the sense for blocks reach 16 blocks, and the players stand 20 apart: only these three have a scene at a time.
// The others wear gold, or a piglin goes for them.
const APART = [0, 3, 5];
const every = Array.from({ length: shared.times }, (_, i) => scenes.map((s) => ({ ...s, name: `${s.name}, ${i}` }))).flat();
const list = [];
while (every.length) for (let i = 0; i < 8; i++) list.push((APART.includes(i) && every.shift()) || { name: '-', build: (c, p) => wear(c, p, 'armor.head', 'golden_helmet'), watch: () => {} });
export const scenarios = play('gilded', list, 180);
