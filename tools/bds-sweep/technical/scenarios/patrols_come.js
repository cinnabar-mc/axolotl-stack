import { shared } from './shared.js';
// Backlog B5: when a patrol comes, how many and where, on BDS 1.26.71. The vanilla spawn rule with its clock set to seconds and its world age to
// one minute (patrols_come.py); everything else in it is vanilla. One survival player on open ground at midnight. Every pillager is noted and removed.
export const options = { players: ['BDSSweep'], stand: [[8.5, -60, 8.5]], settle: 1, first: [8, 8], areas: [], time: 'midnight', rules: ['naturalregeneration false', 'domobspawning true'] };
const PHASES = shared.phases;
export const scenarios = {
  patrols: {
    origin: [8, -60, 8],
    ticks: 1500,
    build: (c) => c.run('effect BDSSweep resistance infinite 255 true'),
    at: Object.fromEntries(PHASES.map(([t, level]) => [t, (c) => (c.run(`difficulty ${level}`), c.note('difficulty', level))])),
    each(c, t) {
      const who = c.player('BDSSweep');
      if (!who) return;
      if (t % 20 === 0) who.teleport(c.at([0.5, 0, 0.5]));
      const here = c.dimension.getEntities({ excludeTypes: ['minecraft:player'] });
      c.others ??= {};
      here.forEach((e) => (c.others[e.typeId.slice(10)] = (c.others[e.typeId.slice(10)] ?? 0) + 1));
      if (t % 400 === 399) (c.note('others so far', c.others), (c.others = {}));
      const patrol = here.filter((e) => e.typeId === 'minecraft:pillager');
      if (patrol.length)
        c.note('patrol', patrol.map((e) => [e.location.x - 8, e.location.y + 60, e.location.z - 8].map((n) => Math.round(n * 100) / 100).concat(e.hasComponent('minecraft:is_illager_captain'))));
      here.forEach((e) => e.remove());
    },
  },
};
