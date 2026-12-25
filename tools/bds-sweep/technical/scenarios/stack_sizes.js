// B1: the stack size of every item: `/give` of 65 to an empty inventory, and what lies in the slots afterwards; beside
// it what BDS's script API says of the item.
import { ItemStack } from '@minecraft/server';
import { shared } from './shared.js';

const P = 'BDSSweep';
const PER_TICK = 6;
export const options = { players: [P], stand: [[8.5, -60, 8.5]], settle: 40, first: [8, 8] };
export const scenarios = {
  stack_sizes: {
    ticks: Math.ceil(shared.items.length / PER_TICK) + 2,
    build: (c) => c.run(`gamemode survival ${P}`),
    each(c, t) {
      const box = c.player(P).getComponent('minecraft:inventory').container;
      for (const item of shared.items.slice(t * PER_TICK, (t + 1) * PER_TICK)) {
        box.clearAll();
        const given = c.run(`give ${P} ${item} 65`, false);
        const counts = [];
        const other = new Set();
        for (let i = 0; i < box.size; i++) {
          const held = box.getItem(i);
          if (!held) continue;
          counts.push(held.amount);
          if (held.typeId !== item) other.add(held.typeId);
        }
        let says;
        try {
          says = new ItemStack(item, 1).maxAmount;
        } catch (error) {
          says = `${error}`.slice(0, 80);
        }
        // The first slot's count, how many slots, the count of the last one, the API's word.
        c.note(item, [counts[0] ?? 0, counts.length, counts.at(-1) ?? 0, says, given, ...other]);
      }
      box.clearAll();
    },
  },
};
