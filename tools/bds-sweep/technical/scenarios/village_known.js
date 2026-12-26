// What makes a place known to a village: that one of its villagers stands near it, or that it lies inside the bounds? And does it stay known when that one is gone?
// A founder is held beside its bed (bounds 31 west to 33 east of it). Another one, held 20 blocks to the east of a free bed, so out of its own reach, gets that bed if the village knows it
// (`village_pool`). Who has which bed is read out of the saved village (`village_known.py`).
import { bed, villager } from './village.js';

export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 5, time: '2000', areas: [], rules: ['dodaylightcycle false', 'domobspawning false'] };
export const scenarios = {};
const hold = (e) => e.addEffect('slowness', 20000, { amplifier: 254, showParticles: false });
const at = (c, x, z = 0) => c.entities([[x - 1, 0, z - 1], [x + 2, 3, z + 2]]).find((e) => e.typeId === 'minecraft:villager_v2');
// [free bed at x, who saw it and what became of that one].
const CASES = {
  'outside the bounds, nobody saw it': [45, null, [40, 60]],
  'inside the bounds, nobody saw it': [27, null, [-110, 60]],
  'inside, one that saw it was killed': [27, 'killed', [40, -60]],
  'inside, one that saw it went away': [27, 'away', [-110, -60]],
};
for (const [name, [x, fate, [dx, dz]]] of Object.entries(CASES)) {
  scenarios[name] = {
    origin: [8 + dx, -60, 8 + dz],
    ticks: 1800,
    build(c) {
      bed(c, [0, 0, 2]);
      villager(c, [0, 0, 0]);
      bed(c, [x - 1, 0, 0]);
      if (fate) (bed(c, [x - 1, 0, 3]), villager(c, [x - 3, 0, 0]));
      else villager(c, [x + 20, 0, 0]);
    },
    at: {
      0: (c) => [0, x - 3, x + 20].forEach((where) => at(c, where) && hold(at(c, where))),
      400(c) {
        if (!fate) return;
        const seer = at(c, x - 3);
        c.note('the one that saw it', seer ? fate : 'not there');
        if (fate === 'killed') seer?.kill();
        else seer?.teleport(c.at([0.5, 0, -4]));
      },
      // The far one comes only now.
      600: (c) => fate && villager(c, [x + 20, 0, 0]),
      603: (c) => fate && at(c, x + 20) && hold(at(c, x + 20)),
    },
    each(c, t) {
      if (t % 50) return;
      c.change('villagers at', c.entities([[-6, 0, -8], [68, 4, 8]]).filter((e) => e.typeId === 'minecraft:villager_v2').map((e) => Math.round(e.location.x - c.origin.x)));
    },
  };
}
