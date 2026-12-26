// Whom a brute picks, when babies find a mount, and a clutch of turtle eggs under a zombified piglin.
const NIGHT = { time: 18000 };
const still = (mob) => mob.addEffect('minecraft:slowness', 20000, { amplifier: 255, showParticles: false });
const alive = (a) => { if (a.t % 200 === 150) for (const mob of a.dimension.getEntities({ location: a.at([8, 0, 8]), maxDistance: 30 })) if (/piglin|hoglin/.test(mob.typeId)) mob.triggerEvent('stop_zombification_event'); };
const scenarios = {};
for (const first of ['both', 'wither', 'player'])
  scenarios[`brute picks ${first}`] = {
    ...NIGHT, repeat: 3, ticks: 200, size: [24, 8, 9], each: alive, rules: { mobGriefing: false },
    run: async (a) => {
      const brute = a.spawn('piglin_brute', [3, 0, 4], { label: 'brute' }); still(brute);
      const wither = () => still(a.spawn('wither', [8, 0, 4], { label: 'wither' }));
      const player = () => { const p = a.player([13, 0, 4]); p.addEffect('minecraft:resistance', 20000, { amplifier: 255 }); return p; };
      if (first !== 'wither') player(); if (first !== 'player') wither();
      await a.wait(60); a.note('second');
      if (first === 'wither') player(); if (first === 'player') wither();
      await a.wait(130);
    },
  };
scenarios['babies mount'] = {
  ...NIGHT, repeat: 3, ticks: 500, size: [16, 6, 16], each: alive,
  run: async (a) => {
    for (let i = 0; i < 24; i++) a.spawn('piglin', [1 + (i % 6) * 2, 0, 1 + Math.floor(i / 6) * 2], { label: `piglin${i}`, spawnEvent: 'spawn_baby' });
    for (let i = 0; i < 6; i++) still(a.spawn('hoglin', [2 + i * 2, 0, 12], { label: `mount${i}`, spawnEvent: 'spawn_baby' }));
    await a.wait(495);
  },
};
for (const far of [1, 4, 8, 11])
  scenarios[`eggs ${far}`] = {
    ...NIGHT, repeat: 3, ticks: 900, size: [16, 6, 9], blocks: [[2 + far, 0, 4], [2 + far, 0, 4]],
    build: (a) => { a.fill([0, -1, 0], [15, -1, 8], 'sand'); a.set([2 + far, 0, 4], 'turtle_egg', { turtle_egg_count: 'four_egg' }); },
    run: async (a) => { a.spawn('zombie_pigman', [2, 0, 4], { label: 'pigman', spawnEvent: 'spawn_adult' }); await a.wait(895); },
  };
export { scenarios };
