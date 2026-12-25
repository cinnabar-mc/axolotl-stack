// B3: rare drops, counted: ten thousand times what `/loot ... mine` gives for a block and a tool with Fortune, one call at
// a time, into a barrel; and what `/setblock ... air destroy`, TNT and a creeper leave in experience.
import { EnchantmentTypes, ItemStack } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 5.5, 0, 0]], settle: 40, first: [8, 8] };
const CELL = [0, 0, 0];
const BARREL = [3, 0, 0];
const CALLS = 250;
const hold = (c, tool, fortune, silk) => {
  const box = c.player(P).getComponent('minecraft:inventory').container;
  box.clearAll();
  if (!tool) return;
  const stack = new ItemStack(`minecraft:${tool}`, 1);
  const enchants = stack.getComponent('minecraft:enchantable');
  if (fortune) enchants.addEnchantment({ type: EnchantmentTypes.get('fortune'), level: fortune });
  if (silk) enchants.addEnchantment({ type: EnchantmentTypes.get('silk_touch'), level: 1 });
  box.setItem(0, stack);
};
const lay = (c, { block, floor, more = [] }) => {
  c.fill([-1, -1, -1], [1, 3, 1], 'air');
  c.fill([-1, -1, -1], [1, -1, 1], floor ?? 'stone');
  for (const [at, text] of more) c.run(`setblock ${c.text(at)} ${text}`, false);
  c.run(`setblock ${c.text(CELL)} ${block}`, false);
};
export const scenarios = {
  drops: {
    ticks: shared.cases.length * (Math.ceil(shared.samples / CALLS) + 4) + 10,
    build(c) {
      c.run(`gamemode survival ${P}`);
      c.order(P, 'select 0');
      c.set(BARREL, 'barrel');
    },
    each(c) {
      c.n ??= 0;
      const now = shared.cases[c.n];
      if (!now) return void (c.over = true);
      if (!c.left) {
        lay(c, now);
        hold(c, now.tool, now.fortune, now.silk);
        c.counts = {};
        c.left = shared.samples;
        c.rest = 2;
        return;
      }
      if (c.rest-- > 0) return;
      const box = c.container(BARREL);
      const line = `execute as ${P} at @s run loot insert ${c.text(BARREL)} mine ${c.text(CELL)} mainhand`;
      for (let i = 0; i < CALLS && c.left > 0; i++, c.left--) {
        c.dimension.runCommand(line);
        let got = '';
        if (box.emptySlotsCount < box.size) {
          const stacks = {};
          for (let slot = 0; slot < 6; slot++) {
            const stack = box.getItem(slot);
            if (stack) stacks[stack.typeId.slice(10)] = (stacks[stack.typeId.slice(10)] ?? 0) + stack.amount;
          }
          got = Object.keys(stacks).sort().map((name) => `${name}@${stacks[name]}`).join('+');
          box.clearAll();
        }
        c.counts[got] = (c.counts[got] ?? 0) + 1;
      }
      if (!c.left) {
        c.note(now.name, { block: c.describe(CELL), counts: c.counts });
        c.n++;
      }
    },
    over: (c) => c.over,
  },
};
