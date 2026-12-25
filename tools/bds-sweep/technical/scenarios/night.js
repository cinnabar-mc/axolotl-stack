// Villagers: one evening, night and morning of a villager with a bed 6 blocks away: its box, actor data, health and
// place. The clock runs; once it has slept for 300 ticks it is set to a quarter of a minute before sunrise.
import { bed, villager, villagers } from './village.js';

export const options = { players: ['BDSSweep'], stand: [[8.5, -60, -1.5, 0, 0]], settle: 40, time: '11600', rules: ['dodaylightcycle true'], first: [8, 8] };
export const scenarios = {
  night: {
    ticks: 2600,
    build(c) {
      bed(c, [6, 0, 0]);
      c.set([0, 0, 3], 'fletching_table');
      villager(c, [0, 0, 0]);
    },
    at: {
      0(c) {
        [c.one] = villagers(c, [[-8, 0, -8], [14, 4, 14]]);
        c.one.nameTag = 'sleeper';
        c.run('damage @e[name=sleeper] 6 override');
      },
    },
    blocks: { foot: [6, 0, 0], head: [7, 0, 0] },
    states: ['occupied_bit'],
    each(c, t) {
      if (t < 1 || !c.one.isValid) return;
      const { x, y, z } = c.one.location;
      const at = [x - c.origin.x, y - c.origin.y, z - c.origin.z].map((n) => Math.round(n * 1e3) / 1e3);
      if (t % 20 === 0 || at[1] !== c.high) c.change('at', at);
      c.high = at[1];
      c.change('health', c.one.getComponent('minecraft:health').currentValue);
      c.change('yaw', at[1] > 0.1 ? Math.round(c.one.getRotation().y) : null);
      const asleep = at[1] > 0.1 && at[0] > 5;
      if (asleep) c.slept = (c.slept ?? 0) + 1;
      if (c.slept === 300) {
        c.slept++;
        c.mark('morning');
        c.run('time set 23700');
      }
      if (t % 100 === 0) c.note('clock', c.dimension.runCommand('time query daytime').successCount);
    },
  },
};
