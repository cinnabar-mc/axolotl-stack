// Explosions of a creeper: in water and on land, near and far, on every difficulty; who answers for one a player lit;
// what a charged one and a skeleton's arrow leave.
const rules = { naturalRegeneration: false };
const places = { land: null, water: 'water' };

const blast = (difficulty, liquid, far) => ({
  difficulty, rules, ticks: 60, size: [14, 6, 12], repeat: 2,
  blocks: [[0, 0, 3], [3, 1, 8]],
  build: (a) => {
    if (liquid) a.fill([0, 0, 0], [13, 1, 11], liquid);
    // A row of planks beside it: do blocks break?
    a.fill([1, 0, 4], [1, 1, 7], 'oak_planks');
  },
  run: async (a) => {
    a.player([3 + far, 0, 5], { look: [3, 1, 5] });
    a.spawn('cow', [3, 0, 5 + far], { label: 'cow' });
    const creeper = a.spawn('creeper', [3, 0, 5], { label: 'creeper' });
    await a.wait(5);
    creeper.triggerEvent('minecraft:start_exploding_forced');
  },
});

export const scenarios = {
  ...Object.fromEntries(['Easy', 'Normal', 'Hard'].flatMap((difficulty) => Object.entries(places).flatMap(([place, liquid]) =>
    [1, 2, 3, 4].map((far) => [`${difficulty} ${place} ${far}`, blast(difficulty, liquid, far)])))),
  // Does the player who lit it get the kill? A zombie at its last health leaves experience only to a player's kill.
  ...Object.fromEntries([true, false].map((lit) => [`lit by ${lit ? 'flint' : 'event'}`, {
    rules, ticks: 100, repeat: 6, time: 18000,
    run: async (a) => {
      const player = a.player([12, 0, 5]);
      const creeper = a.spawn('creeper', [4, 0, 5], { label: 'creeper' });
      const zombie = a.spawn('husk', [4, 0, 7], { label: 'victim' });
      zombie.addEffect('slowness', 2000, { amplifier: 10 });
      creeper.addEffect('slowness', 2000, { amplifier: 10 });
      zombie.getComponent('minecraft:health').setCurrentValue(4);
      a.hold(player, 'flint_and_steel');
      await a.wait(3);
      if (lit) a.note('interacts', player.interactWithEntity(creeper));
      else creeper.triggerEvent('minecraft:start_exploding_forced');
    },
  }])),
  // Heads of a charged one, a disc from an arrow.
  ...Object.fromEntries(['zombie', 'skeleton', 'creeper', 'wither_skeleton', 'husk', 'stray', 'piglin'].map((kind) => [`charged beside ${kind}`, {
    rules, ticks: 70, repeat: 2, time: 18000,
    run: async (a) => {
      for (const [n, place] of [[5, 0, 7], [7, 0, 5], [3, 0, 5]].entries()) {
        const victim = a.spawn(kind, place, { label: `victim${n}` });
        victim.addEffect('slowness', 2000, { amplifier: 10 });
      }
      const creeper = a.spawn('creeper', [5, 0, 5], { label: 'creeper' });
      creeper.triggerEvent('minecraft:become_charged');
      await a.wait(3);
      creeper.triggerEvent('minecraft:start_exploding_forced');
    },
  }])),
  ...Object.fromEntries(['skeleton', 'stray', 'bogged', 'parched'].map((kind) => [`shot by ${kind}`, {
    rules, ticks: 300, repeat: 2, time: 18000,
    run: async (a) => {
      const player = a.player([1, 0, 8]);
      player.addEffect('resistance', 20000, { amplifier: 10 });
      a.spawn(kind, [13, 0, 8], { label: 'archer' });
      const creeper = a.spawn('creeper', [7, 0, 8], { label: 'creeper' });
      creeper.addEffect('slowness', 2000, { amplifier: 10 });
      creeper.getComponent('minecraft:health').setCurrentValue(1);
    },
  }])),
  // One that bobs at the surface: from which height on does it hurt?
  ...Object.fromEntries([1, 2, 3].map((deep) => [`bobbing in ${deep} deep`, {
    difficulty: 'Hard', rules, ticks: 90, repeat: 24, size: [10, 8, 6],
    build: (a) => a.fill([0, 0, 0], [9, deep - 1, 5], 'water'),
    run: async (a) => {
      const cow = a.spawn('cow', [7, 0, 2], { label: 'cow' });
      cow.addEffect('resistance', 200, { amplifier: 3 });
      const creeper = a.spawn('creeper', [2, 0, 2], { label: 'creeper' });
      await a.wait(3 + (a.serial * 7) % 23);
      creeper.triggerEvent('minecraft:start_exploding_forced');
    },
  }])),
  'killed by a player': {
    rules, ticks: 30, time: 18000,
    run: async (a) => {
      const player = a.player([4, 0, 5]);
      a.hold(player, 'iron_sword');
      const victim = a.spawn('husk', [6, 0, 5], { label: 'victim' });
      victim.getComponent('minecraft:health').setCurrentValue(1);
      await a.wait(3);
      player.attackEntity(victim);
    },
  },
  // The tick it takes its target and that of its first step.
  'first step': {
    rules, ticks: 60, repeat: 6, time: 18000,
    run: async (a) => {
      a.player([1, 0, 8]);
      a.spawn('creeper', [12, 0, 8], { label: 'creeper' });
    },
  },
};
