// The copper golem's clock of oxidation. A stage of the vanilla golem lasts 25,200 to 27,600 seconds: play this with
// `docs/research/golems-bds-1.26.71/clock_run.py`, whose golem has 30 to 40. `away`: its chunks are not loaded from tick 100 to 1,000.
import { world } from '@minecraft/server';

const LEVELS = { unoxidized: 'default', exposed: 'exposed', weathered: 'weathered' };
export const scenarios = {};
for (const away of [false, true]) for (const [level, event] of Object.entries(LEVELS)) scenarios[`${away ? 'away' : 'here'} ${level}`] = {
  limit: 2300, size: [12, 8, 12],
  run: async (a) => {
    const at = { x: a.origin.x, y: a.origin.y, z: a.origin.z };
    const golems = () => a.dimension.getEntities({ type: 'minecraft:copper_golem', location: a.at([-3, -4, -3]), volume: { x: 18, y: 12, z: 18 } });
    // The rows of every tick are not needed: only the notes are.
    a.read = () => {};
    for (let i = 0; i < 24; i++) a.dimension.spawnEntity('minecraft:copper_golem', a.middle([(i % 6) * 2, 0, Math.floor(i / 6) * 3]), { initialPersistence: true, spawnEvent: `minecraft:from_player_${event}` }).addEffect('slowness', 999999, { amplifier: 200 });
    const born = a.t, turned = {};
    const look = () => { for (const one of golems()) if (turned[one.id] === undefined && one.getProperty('minecraft:oxidation_level') !== level) turned[one.id] = a.t - born; };
    if (away) {
      await a.wait(100);
      world.tickingAreaManager.removeTickingArea(`gt${a.serial}`);
      await a.wait(400);
      let there = true;
      try { there = Boolean(a.dimension.getBlock(at)); } catch { there = false; }
      a.note('loaded while away', there);
      await a.wait(500);
      await world.tickingAreaManager.createTickingArea(`gt${a.serial}`, { dimension: a.dimension, from: a.at([-16, 0, -16]), to: a.at([31, 0, 31]) });
      a.note('back', [golems().length, a.t - born]);
      for (let t = 0; t < 900; t++) { look(); await a.wait(1); }
    } else for (let t = 0; t < 900; t++) { look(); await a.wait(1); }
    a.note('turned', Object.values(turned));
  },
};
