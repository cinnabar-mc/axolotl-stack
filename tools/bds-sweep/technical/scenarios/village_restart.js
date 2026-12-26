// Does a village still know its places after the server was stopped? As in `village_known.js`: a founder held beside its bed, and one that saw two free beds 27 blocks away and is killed or moved off
// at tick 400. The server stops at 600. In the second session two more come, out of reach of every bed: with all three beds known everybody has one, with those forgotten that only
// the other one saw at most two of the three have. The beds taken are read at the stop and at the end (`village_restart.py`).
import { bed, villager } from './village.js';
import { shared } from './shared.js';

export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 5, time: '2000', areas: [], rules: ['dodaylightcycle false', 'domobspawning false'], stop: 600, back: true };
export const scenarios = {};
const hold = (e) => e?.addEffect('slowness', 20000, { amplifier: 254, showParticles: false });
const at = (c, x, z = 0) => c.entities([[x - 1, 0, z - 1], [x + 2, 3, z + 2]]).find((e) => e.typeId === 'minecraft:villager_v2');
// [the free beds, what became of the one that saw them (none: the founder sees them itself), the cell].
const CASES = {
  'one that saw them was killed': [[[27, 0], [27, 3]], 'killed', [40, 60]],
  'one that saw them went away': [[[27, 0], [27, 3]], 'away', [-110, 60]],
  'the founder sees them itself': [[[1, 5], [1, 8]], null, [40, -60]],
  'nobody ever saw them': [[[27, 0], [27, 3]], null, [-110, -60]],
};
for (const [name, [beds, fate, [dx, dz]]] of Object.entries(CASES)) {
  scenarios[name] = {
    origin: [8 + dx, -60, 8 + dz],
    ticks: 1300,
    build(c) {
      bed(c, [0, 0, 2]);
      villager(c, [0, 0, 0]);
      for (const [x, z] of beds) bed(c, [x - 1, 0, z]);
      if (fate) villager(c, [24, 0, 0]);
    },
    at: {
      0: (c) => [0, 24].forEach((x) => hold(at(c, x))),
      400(c) {
        if (!fate) return;
        const seer = at(c, 24);
        c.note('the one that saw them', seer ? fate : 'not there');
        if (fate === 'killed') seer?.kill();
        else seer?.teleport(c.at([0.5, 0, -4]));
      },
    },
    each(c, t) {
      if (shared.session === 2) {
        if (t === 40) (villager(c, [47, 0, 0]), villager(c, [51, 0, 0]));
        if (t === 43) [47, 51].forEach((x) => hold(at(c, x)));
      }
      if (t % 50 === 0) c.change('villagers at', c.entities([[-6, 0, -8], [68, 4, 10]]).filter((e) => e.typeId === 'minecraft:villager_v2').map((e) => Math.round(e.location.x - c.origin.x)));
    },
  };
}
