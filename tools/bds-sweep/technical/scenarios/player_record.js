// One player with everything a player's record can hold, and a guest with little (`player_record.py`). What did not come about is noted.
import { world } from '@minecraft/server';
import { bed } from './village.js';
import { shared } from './shared.js';

const P = 'BDSSweep';
const G = 'BDSGuest';
// The third has nothing but a respawn anchor in the Nether.
const A = 'BDSAnchor';
export const options = { players: [P, G, A], stand: [[8.5, -60, 8.5, 0, 0], [12.5, -60, 8.5, 0, 0], [14.5, -60, 8.5, 0, 0]], settle: 20, time: 'midnight', areas: [], rules: ['naturalregeneration false', 'showcoordinates true', 'mobgriefing false'] };
export const scenarios = {};
const box = (c, name = P) => c.player(name).getComponent('minecraft:inventory').container;
const attempt = (c, what, act) => {
  try {
    const answer = act();
    if (answer !== undefined) c.note(what, answer);
  } catch (error) {
    c.note(`${what}: not done`, `${error}`.slice(0, 200));
  }
};
// Beside the special ones: what fills the other slots.
const PLAIN = ['cobblestone 64', 'oak_planks 33', 'torch 21', 'bread 5', 'iron_ingot 17', 'redstone 60', 'ender_pearl 11', 'snowball 16', 'white_wool 3', 'blue_wool 4', 'oak_log 9', 'coal 40', 'string 2', 'feather 8', 'bucket 3', 'water_bucket 1', 'egg 7', 'saddle 1', 'name_tag 2', 'lead 4', 'compass 1', 'clock 1', 'glass 50', 'ladder 13'];
scenarios.player = {
  origin: [8, -60, 8],
  ticks: 900,
  at: {
    0(c) {
      for (const name of [P, G, A]) (c.run(`gamemode survival ${name}`, false), c.run(`clear ${name}`, false));
      bed(c, [3, 0, 3]);
      c.fill([-4, 0, -4], [-2, 0, -4], 'stone');
      c.summon('wolf', [-3, 0, 0]);
      c.summon('cow', [-3, 0, -2], '0 0 minecraft:ageable_grow_up Boosted');
    },
    10(c) {
      const loot = (slot, table) => c.run(`loot replace entity ${P} ${slot} loot "tech/${table}"`);
      loot('slot.hotbar 0', 'pickaxe');
      loot('slot.armor.head 0', 'helmet');
      loot('slot.armor.feet 0', 'boots');
      loot('slot.inventory 0', 'book');
      const put = (slot, what) => c.run(`replaceitem entity ${P} ${slot} ${what}`);
      put('slot.armor.chest 0', 'diamond_chestplate');
      put('slot.armor.legs 0', 'golden_leggings');
      put('slot.weapon.offhand 0', 'shield');
      put('slot.inventory 1', 'arrow 10 6');
      put('slot.inventory 2', 'potion 1 8');
      put('slot.enderchest 0', 'emerald 5');
      put('slot.enderchest 13', 'diamond_sword 1');
      put('slot.enderchest 26', 'cake 1');
      put('slot.hotbar 4', 'empty_map 1');
      c.order(P, 'select 4');
      c.run(`structure load tech:gear ${c.text([6, 0, 0])}`);
      // The guest's.
      for (const [slot, what] of [['slot.hotbar 0', 'stone_axe'], ['slot.hotbar 1', 'apple 3'], ['slot.inventory 5', 'dirt 12'], ['slot.armor.feet 0', 'leather_boots']]) c.run(`replaceitem entity ${G} ${slot} ${what}`);
    },
    20(c) {
      attempt(c, 'the named sword', () => {
        const sword = c.item('iron_sword');
        sword.nameTag = 'Thorn';
        sword.setLore(['A line of lore']);
        box(c).setItem(1, sword);
      });
      attempt(c, 'the shulker box', () => {
        c.set([6, 0, 3], 'undyed_shulker_box');
        const held = c.container([6, 0, 3]);
        held.setItem(0, c.item('diamond', 5));
        held.setItem(13, c.item('golden_apple', 2));
        held.setItem(26, c.item('arrow', 64));
      });
      attempt(c, 'the bundle holds', () => {
        const bundle = c.container([6, 0, 0]).getItem(0);
        box(c).setItem(13, bundle);
        return bundle?.typeId;
      });
      c.order(P, 'use');
    },
    24: (c) => (c.run(`setblock ${c.text([6, 0, 3])} air destroy`), c.run(`setblock ${c.text([7, 0, 0])} air destroy`)),
    26(c) {
      // What fell off goes to the player as it is.
      const fallen = c.entities([[4, -1, -2], [9, 2, 5]]).filter((e) => e.typeId === 'minecraft:item');
      fallen.forEach((e, n) => attempt(c, `picked up ${n}`, () => {
        const stack = e.getComponent('minecraft:item').itemStack;
        box(c).setItem(14 + n, stack);
        e.remove();
        return stack.typeId;
      }));
      attempt(c, 'the wolf', () => {
        const wolf = c.entities([[-6, 0, -4], [2, 3, 4]]).find((e) => e.typeId === 'minecraft:wolf');
        const tamed = wolf.getComponent('minecraft:tameable').tame(c.player(P));
        wolf.nameTag = 'Rex';
        return tamed;
      });
      // Beside the bed: from further off it is out of reach.
      c.run(`tp ${P} ${c.text([2, 0, 2])} -45 30`);
    },
    32: (c) => c.order(P, `use-on ${c.text([3, 0, 3])} 1`),
    // The empty map once more, with the stacks as BDS has them.
    70: (c) => (c.order(P, 'select 4'), c.order(P, 'resync')),
    80: (c) => c.order(P, 'use'),
    110: (c) => (c.note('the map', c.carried(P)[4] ?? 'gone'), c.order(P, 'select 2')),
    40(c) {
      const carried = box(c);
      const plain = [...PLAIN];
      for (let slot = 0; slot < carried.size; slot++) {
        if (carried.getItem(slot) || !plain.length) continue;
        const [name, amount] = plain.shift().split(' ');
        carried.setItem(slot, c.item(name, Number(amount)));
      }
      c.note('carries', c.carried(P));
      c.order(P, 'stop-sleeping');
      c.run(`tag ${P} add marked`);
      for (const recipe of ['stick', 'chest', 'furnace', 'oak_planks']) c.run(`recipe give ${P} minecraft:${recipe}`, false);
      c.run(`xp 7L ${P}`);
      c.run(`xp 10 ${P}`);
      c.run(`effect ${P} hunger 20 80 true`);
      c.order(P, 'select 2');
      c.run('time set noon');
      c.run('effect @e[name=Boosted] health_boost 1000 2');
      c.run('effect @e[name=Boosted] absorption 1000 1');
      c.run(`spawnpoint ${G} 20 -60 30`);
    },
    160: (c) => (c.run(`effect ${P} hunger 0`, false), c.player(P).getComponent('minecraft:health').setCurrentValue(13), c.run(`execute in nether run tickingarea add 32 80 32 47 80 47 nether`)),
    100: (c) => c.run('damage @e[name=Boosted] 11 override'),
    240: (c) => c.run(`execute in nether run fill 36 80 36 44 80 44 stone`),
    244: (c) => c.run(`execute in nether run fill 36 81 36 44 84 44 air`, false),
    246: (c) => c.run(`execute in nether run tp ${A} 40.5 81 38.5 90 30`),
    // Once its player is there: the client learns of the block by its update.
    340: (c) => c.run('execute in nether run setblock 38 81 38 respawn_anchor ["respawn_anchor_charge"=4]'),
    250: (c) => c.run(`execute in nether run tp ${P} 40.5 81 40.5 90 10`),
    360: (c) => c.order(A, 'use-on 38 81 38 5'),
    400: (c) => (c.run(`effect ${P} speed infinite 1`), c.run(`effect ${P} health_boost 1000 2`), c.run(`effect ${P} absorption 1000 1`)),
    420(c) {
      const player = c.player(P);
      attempt(c, 'stands', () => [player.dimension.id, player.location.x, player.location.y, player.location.z]);
      attempt(c, 'health, level', () => [player.getComponent('minecraft:health').currentValue, player.level, player.xpEarnedAtCurrentLevel]);
      for (const name of [P, G, A]) attempt(c, `respawn point of ${name}`, () => { const at = c.player(name).getSpawnPoint(); return at ? [at.dimension.id, at.x, at.y, at.z] : 'none'; });
      attempt(c, 'the cow', () => { const h = c.entities([[-8, 0, -8], [4, 3, 6]]).find((e) => e.nameTag === 'Boosted')?.getComponent('minecraft:health'); return h && [h.currentValue, h.effectiveMax, h.defaultValue]; });
      c.note('carries at the end', c.carried(P));
      c.order(P, 'open-inventory');
    },
    // Three of a stack into the grid, two of another onto the cursor.
    440: (c) => c.order(P, 'request place 3 hotbar:5 grid:28 ;'),
    450: (c) => c.order(P, 'request take 2 hotbar:6 cursor:0 ;'),
    470: (c) => shared.mode === 'left' && c.order(P, 'quit'),
    [shared.mode === 'left' ? 880 : 500]: (c) => c.note('who is there', world.getAllPlayers().map((player) => player.name)),
  },
};
if (shared.mode !== 'left') scenarios.player.ticks = 505;
