// Creative block picks: every block whose own name /give refuses, placed by /setblock and picked by a creative player with
// an empty inventory, without and with the block's data: what lands where, and which slot is selected then. Eight
// players share the blocks.
import { BlockPermutation } from '@minecraft/server';
import { PLACES, options, shifts, sweep } from './clicks.js';
import { shared } from './shared.js';

export { options };
const LENGTH = 18;
const CELL = [0, 0, 2];
// The floors tried in turn until the block stands; stone closes every side but the player's.
const FLOORS = ['stone', 'grass_block', 'farmland', 'sand', 'soul_sand', 'end_stone', 'redstone_block'];
// What stands on or hangs from another side than its first state says.
const STATES = { wall_banner: ' ["facing_direction"=2]' };
// What only stays lit, or unlit, over power.
const POWERED = ['lit_redstone_lamp', 'unlit_redstone_torch', 'powered_repeater'];
const is = (c, block) => c.describe(CELL).split('[')[0] === block;
const lay = (c, block, floor) => {
  c.fill([-2, 0, 1], [2, 2, 1], 'air').fill([-1, 0, 2], [1, 2, 3], 'stone');
  c.run(`setblock ${c.text(CELL)} air`, false);
  c.run(`setblock ${c.text([0, -1, 2])} ${floor}`, false);
  try {
    c.dimension.runCommand(`setblock ${c.text(CELL)} ${block}${STATES[block] ?? ''}`);
    c.how = '/setblock';
  } catch (error) {
    // /setblock does not know the name: a script may.
    c.how = 'script';
    try {
      c.block(CELL).setPermutation(BlockPermutation.resolve(`minecraft:${block}`));
    } catch (refusal) {
      c.how = 'refused by /setblock and the script API';
    }
  }
};
const inventory = (c, player) => c.player(player).getComponent('minecraft:inventory').container;
const empty = (c, player) => {
  inventory(c, player).clearAll();
  c.player(player).selectedSlotIndex = 0;
};
// [slot, item, amount, its name and lore when it has any] of all that is there, and the slot selected when not the first.
const got = (c, player) => {
  const box = inventory(c, player);
  const out = [];
  for (let slot = 0; slot < box.size; slot++) {
    const stack = box.getItem(slot);
    if (stack) out.push([slot, stack.typeId.replace('minecraft:', ''), stack.amount, ...(stack.nameTag || stack.getLore().length ? [[stack.nameTag ?? '', ...stack.getLore()]] : [])]);
  }
  const at = c.player(player).selectedSlotIndex;
  return at ? [...out, `selected ${at}`] : out;
};
const scenarios = shifts('picks', shared.blocks, LENGTH, (c) => c.fill([-2, -1, -2], [2, -1, 4], 'stone'), (c, block, k, player) => {
  if (k === 0) {
    sweep(c);
    empty(c, player);
    c.floor = POWERED.includes(block) ? FLOORS.length - 1 : 0;
    lay(c, block, FLOORS[c.floor]);
  }
  // A block that does not stand is tried on the next floor.
  if (k > 0 && k < 7 && !c.how.startsWith('refused') && !is(c, block) && c.floor + 1 < FLOORS.length) lay(c, block, FLOORS[++c.floor]);
  if (k === 7) {
    c.there = c.describe(CELL);
    c.order(player, `pick ${c.text(CELL)} 0`);
  }
  if (k === 12) {
    c.plain = got(c, player);
    empty(c, player);
    c.order(player, `pick ${c.text(CELL)} 1`);
  }
  if (k === 17) c.note(block, { block: c.there, by: c.how, plain: c.plain, 'with data': got(c, player), ...(c.describe(CELL) === c.there ? {} : { then: c.describe(CELL) }) });
});
for (const [i, scenario] of Object.values(scenarios).entries()) {
  const { build } = scenario;
  scenario.build = (c) => {
    build(c);
    c.run(`gamemode creative ${options.players[i]}`, false);
    c.run(`tp ${options.players[i]} ${PLACES[i][0] + 0.5} -60 ${PLACES[i][1] + 0.5}`);
  };
}
export { scenarios };
