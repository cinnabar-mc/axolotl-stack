// How many of the piglins that won a hunt dance, and how long: only the wire tells (the flags CELEBRATING and
// CELEBRATING_SPECIAL). Play with `--observer .../bds-sweep-client`; `dances.py` reads the capture.
const scenarios = {};
const PENS = [];
for (let x = 1; x < 46; x += 12) for (let z = 1; z < 46; z += 12) PENS.push([x, z]);
scenarios['hunts won'] = {
  time: 18000, ticks: 1000, size: [48, 6, 48],
  build: (a) => { for (const i of [12, 24, 36]) { a.fill([i, 0, 0], [i, 5, 47], 'glass'); a.fill([0, 0, i], [47, 5, i], 'glass'); } },
  each: (a) => { if (a.t % 200 === 150) for (const mob of a.dimension.getEntities({ location: a.at([24, 0, 24]), maxDistance: 60, families: ['piglin'] })) mob.triggerEvent('stop_zombification_event'); },
  run: async (a) => {
    a.observer([24, 8, 24]);
    await a.wait(60);
    for (let round = 0; round < 3; round++) {
      a.mark(`round ${round}`);
      for (const [x, z] of PENS) {
        for (const [i, k] of [[0, 0], [2, 0], [0, 2], [2, 2]]) a.spawn('piglin', [x + i, 0, z + k], { spawnEvent: 'spawn_adult_melee' }).triggerEvent('attack_cooldown_complete_event');
        a.spawn('hoglin', [x + 6, 0, z + 6], { spawnEvent: 'spawn_adult' }).applyDamage(38);
      }
      await a.wait(295);
      for (const mob of a.dimension.getEntities({ location: a.at([24, 0, 24]), maxDistance: 60, excludeTypes: ['minecraft:player'] })) mob.remove();
      await a.wait(5);
    }
  },
};
// Many quick hunts for the chance alone: each round a new pair of hunters in every pen and a hoglin on its last legs.
scenarios['quick hunts'] = {
  ...scenarios['hunts won'], ticks: 1060, each: undefined,
  run: async (a) => {
    a.observer([24, 8, 24]);
    await a.wait(60);
    for (let round = 0; round < 14; round++) {
      a.mark(`round ${round}`);
      for (const [x, z] of PENS) {
        for (const i of [0, 2]) a.spawn('piglin', [x + i, 0, z], { spawnEvent: 'spawn_adult_melee' }).triggerEvent('attack_cooldown_complete_event');
        a.spawn('hoglin', [x + 4, 0, z + 1], { spawnEvent: 'spawn_adult' }).applyDamage(38);
      }
      await a.wait(65);
      for (const mob of a.dimension.getEntities({ location: a.at([24, 0, 24]), maxDistance: 60, excludeTypes: ['minecraft:player'] })) mob.remove();
      await a.wait(4);
    }
  },
};
export { scenarios };
