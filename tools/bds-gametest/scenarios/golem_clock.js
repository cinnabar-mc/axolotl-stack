// The copper golem's clock of oxidation, 21 to 23 minutes a stage: play it alone (`--limit 32000 --timeout 2400`).
// `away`: its chunks are not loaded from tick 200 on, and again at 28,400, after the longest stage there is.
import { world } from '@minecraft/server';

const LEVELS = { unoxidized: 'default', exposed: 'exposed', weathered: 'weathered' };
const END = 28400;
export const scenarios = {};
for (const away of [false, true]) for (const [level, event] of Object.entries(LEVELS)) scenarios[`${away ? 'away' : 'here'} ${level}`] = {
  limit: 32000, size: [12, 8, 12],
  run: async (a) => {
    const all = [];
    for (let i = 0; i < 24; i++) all.push(a.dimension.spawnEntity('minecraft:copper_golem', a.middle([(i % 6) * 2, 0, Math.floor(i / 6) * 3]), { initialPersistence: true, spawnEvent: `minecraft:from_player_${event}` }));
    const born = a.t, turned = {};
    for (const one of all) one.addEffect('slowness', 999999, { amplifier: 200 });
    const look = () => {
      all.forEach((one, i) => { if (turned[i] === undefined && one.isValid && one.getProperty('minecraft:oxidation_level') !== level) turned[i] = [a.t - born, one.getProperty('minecraft:oxidation_level')]; });
    };
    // The rows of every tick are not needed: only the notes are.
    a.read = () => {};
    if (away) {
      await a.wait(200);
      world.tickingAreaManager.removeTickingArea(`gt${a.serial}`);
      await a.wait(400);
      a.note('loaded while away', all.filter((one) => one.isValid).length);
      await a.wait(END - 600);
      await world.tickingAreaManager.createTickingArea(`gt${a.serial}`, { dimension: a.dimension, from: a.at([-16, 0, -16]), to: a.at([31, 0, 31]) });
      a.note('back', all.filter((one) => one.isValid).length);
      for (let t = 0; t < 600; t++) {
        for (const one of a.dimension.getEntities({ type: 'minecraft:copper_golem', location: a.at([-3, -4, -3]), volume: { x: 18, y: 12, z: 18 } }))
          if (turned[one.id] === undefined && one.getProperty('minecraft:oxidation_level') !== level) turned[one.id] = [a.t - born, one.getProperty('minecraft:oxidation_level')];
        await a.wait(1);
      }
    } else while (a.t - born < END) { look(); await a.wait(1); }
    a.note('turned', Object.values(turned));
  },
};
