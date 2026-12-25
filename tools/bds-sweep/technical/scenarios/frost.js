// For #211: which water Frost Walker I and II turn to ice around a player who walks, and how that ice ages and melts by
// day, by night and in the dark.
import { EnchantmentTypes, EquipmentSlot, ItemStack } from '@minecraft/server';

const P = 'BDSSweep';
export const options = { players: [P], stand: [[8.5, -60, 2.5]], settle: 60, first: [8, 8], time: 'noon' };
export const scenarios = {};
let shift = 0;
// One letter a cell: `.` water, 0 to 3 the age of the ice, `#` anything else.
const map = (c) => {
  const rows = [];
  for (let x = -6; x <= 6; x++) {
    let row = '';
    for (let z = 0; z <= 16; z++) {
      const text = c.describe([x, -1, z]);
      row += text.startsWith('water') ? '.' : text.startsWith('frosted_ice') ? text.match(/age=(\d)/)[1] : '#';
    }
    rows.push(row);
  }
  return rows;
};
const scene = (name, level, time, ticks, { cover, walk } = {}) => {
  const start = shift;
  shift += ticks + 2;
  scenarios[name] = {
    origin: [8, -60, 8],
    shift: start,
    ticks,
    at: {
      0(c) {
        c.fill([-7, -2, -1], [7, 6, 17], 'air').fill([-7, -3, -1], [7, -1, 17], 'stone').fill([-6, -2, 0], [6, -1, 16], 'water');
        if (cover) c.fill([-7, 6, -1], [7, 6, 17], cover).fill([-7, 0, 17], [7, 6, 17], cover);
        c.run(`time set ${time}`);
        c.run(`tp ${P} ${c.at([0, 0, -2]).x + 0.5} ${c.at([0, 0, -2]).y} ${c.at([0, 0, -2]).z + 0.5}`);
        const boots = new ItemStack('minecraft:diamond_boots', 1);
        if (level) boots.getComponent('minecraft:enchantable').addEnchantment({ type: EnchantmentTypes.get('frost_walker'), level });
        c.player(P).getComponent('minecraft:equippable').setEquipment(EquipmentSlot.Feet, boots);
        c.order(P, 'look 0 0');
      },
      20: (c) => c.order(P, `move ${walk ?? 1} 0`),
      60(c) {
        c.order(P, 'move 0 0');
        // The ice alone from here on.
        c.run(`tp ${P} ${c.at([0, 0, -4]).x + 0.5} ${c.at([0, 0, -4]).y} ${c.at([0, 0, -4]).z + 0.5}`);
      },
    },
    each(c, t) {
      if (t < 19) return;
      if (t < 61) c.change('player', ['x', 'y', 'z'].map((axis) => Math.round((c.player(P).location[axis] - c.origin[axis]) * 1e3) / 1e3));
      c.change('ice', map(c));
    },
  };
};
scene('no enchantment', 0, 'noon', 80);
scene('Frost Walker I, by day', 1, 'noon', 1200);
scene('Frost Walker II, by day', 2, 'noon', 1200);
scene('Frost Walker II, by night', 2, 'midnight', 1600);
scene('Frost Walker II, under a stone roof by day', 2, 'noon', 1600, { cover: 'stone' });
