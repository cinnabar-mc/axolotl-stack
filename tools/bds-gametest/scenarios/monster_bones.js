// Skeletons, slimes and small biters: what breath, ladders, scaffolding, powder snow, roofs and names do to them.
const rules = { naturalRegeneration: false };
const night = 18000;
const all = ['bogged', 'cave_spider', 'creeper', 'drowned', 'enderman', 'endermite', 'husk', 'parched', 'silverfish', 'skeleton', 'slime', 'spider', 'stray', 'zombie', 'zombie_villager_v2'];
const boned = ['skeleton', 'stray', 'bogged', 'parched', 'drowned', 'zombie_villager_v2'];
const mobFor = async (a, kind, at, label = 'mob') => (kind === 'slime' ? a.spawn(kind, at, { label, spawnEvent: 'spawn_medium' }) : a.grown(kind, at, { label }));
const strong = (mob) => {
  const health = mob.getComponent('minecraft:health');
  health.setCurrentValue(health.effectiveMax);
  mob.addEffect('fire_resistance', 20000, { showParticles: false });
};

export const scenarios = {
  // Under water and in a block, in a shaft it cannot leave.
  ...Object.fromEntries(all.flatMap((kind) => [['water', 4], ['stone', 3], ['ice', 3], ['farmland', 3], ['grass_path', 3], ['glass', 3], ['kelp', 4]].map(([block, high]) => [`${kind} inside ${block}`, {
    time: night, rules, ticks: 460, size: [7, 7, 7],
    build: (a) => {
      a.fill([1, 0, 1], [5, 5, 5], 'barrier');
      a.fill([2, 0, 2], [4, 4, 4], block === 'water' || block === 'kelp' ? 'water' : 'air');
    },
    run: async (a) => {
      const mob = await mobFor(a, kind, [3, 0, 3]);
      strong(mob);
      if (block === 'water') return;
      if (block === 'kelp') { a.fill([2, 0, 2], [4, 3, 4], 'kelp'); return; }
      a.fill([2, 0, 2], [4, high, 4], block);
    },
  }]))),
  // Walled in at a known tick: when does the first hit come?
  ...Object.fromEntries(['zombie', 'creeper'].flatMap((kind) => [20, 21, 22, 23, 24, 25, 26, 27, 28, 29].map((at) => [`${kind} walled in at ${at}`, {
    time: night, rules, ticks: 80, size: [7, 7, 7],
    build: (a) => { a.fill([1, 0, 1], [5, 5, 5], 'barrier'); a.fill([3, 0, 3], [3, 4, 3], 'air'); },
    run: async (a) => {
      strong(await mobFor(a, kind, [3, 0, 3]));
      await a.wait(at);
      a.fill([3, 0, 3], [3, 3, 3], 'stone');
      a.note('walled');
    },
  }]))),
  // A pen of ladders, a player to want outside.
  ...Object.fromEntries(all.map((kind) => [`${kind} in a pen of ladders`, {
    time: night, rules, ticks: 400, size: [14, 9, 9],
    build: (a) => {
      a.fill([1, 0, 2], [5, 3, 6], 'stone');
      a.fill([2, 0, 3], [4, 3, 5], 'air');
      for (let y = 0; y < 4; y++) for (let i = 3; i < 6; i++) {
        a.set([2, y, i], 'ladder', { facing_direction: 5 });
        a.set([4, y, i], 'ladder', { facing_direction: 4 });
      }
    },
    run: async (a) => {
      const player = a.player([10, 0, 4]);
      player.addEffect('resistance', 20000, { amplifier: 10 });
      strong(await mobFor(a, kind, [3, 0, 4]));
    },
  }])),
  // It burns in the open: where does it stop under a wide roof, how deep in?
  ...Object.fromEntries(boned.map((kind) => [`${kind} flees the sun`, {
    time: 1000, rules, ticks: 300, repeat: 4, size: [16, 6, 16],
    build: (a) => a.fill([0, 3, 0], [8, 3, 15], 'stone'),
    run: async (a) => {
      const mob = await a.grown(kind, [11, 0, 8], { label: 'mob' });
      mob.addEffect('resistance', 20000, { amplifier: 10, showParticles: false });
    },
  }])),
  'light under a roof': {
    time: 1000, rules, size: [16, 6, 16],
    build: (a) => a.fill([0, 3, 0], [12, 3, 15], 'stone'),
    run: async (a) => {
      await a.wait(20);
      for (let x = 0; x < 16; x++) a.note('light', [x, a.block([x, 0, 8]).getLightLevel?.(), a.block([x, 0, 8]).getSkyLightLevel?.()]);
    },
  },
  ...Object.fromEntries(['skeleton', 'stray', 'bogged', 'silverfish', 'endermite', 'zombie'].map((kind) => [`${kind} in powder snow`, {
    time: night, rules, ticks: 560, repeat: 3, size: [7, 7, 7],
    build: (a) => {
      a.fill([1, 0, 1], [5, 5, 5], 'barrier');
      a.fill([2, 0, 2], [4, 1, 4], 'powder_snow');
      a.fill([2, 2, 2], [4, 5, 4], 'air');
    },
    run: async (a) => {
      const mob = await a.grown(kind, [3, 2, 3], { label: 'mob' });
      mob.nameTag = 'Bones';
    },
  }])),
  // The stray a skeleton became: does it fight, and how?
  'a new stray fights': {
    time: night, rules, repeat: 4, size: [14, 7, 7],
    build: (a) => {
      a.fill([1, 0, 2], [3, 2, 4], 'barrier');
      a.fill([2, 0, 3], [2, 1, 3], 'powder_snow');
      a.fill([2, 2, 3], [2, 2, 3], 'air');
    },
    run: async (a) => {
      const bones = await a.grown('skeleton', [2, 0, 3], { label: 'skeleton' });
      await a.until(() => !bones.isValid, 460);
      a.note('stray');
      a.fill([1, 0, 2], [3, 2, 4], 'air');
      a.player([11, 0, 3]).addEffect('resistance', 2000, { amplifier: 10 });
      await a.wait(200);
      for (const one of a.dimension.getEntities({ type: 'minecraft:stray', location: a.at([-3, -1, -3]), volume: { x: 20, y: 8, z: 14 } }))
        a.note('has', one.getComponents().map((c) => c.typeId));
    },
  },
  ...Object.fromEntries(['silverfish', 'endermite', 'spider'].map((kind) => [`${kind} in scaffolding`, {
    time: night, rules, ticks: 300, size: [9, 9, 7],
    build: (a) => {
      a.fill([1, 0, 1], [5, 6, 5], 'barrier');
      a.fill([3, 0, 3], [3, 5, 3], 'scaffolding');
      a.fill([4, 0, 3], [4, 5, 3], 'air');
      a.fill([4, 5, 3], [4, 5, 3], 'stone');
    },
    run: async (a) => {
      const player = a.player([4, 6, 3]);
      player.addEffect('resistance', 20000, { amplifier: 10 });
      a.spawn(kind, [3, 0, 3], { label: 'mob' });
    },
  }])),
  ...Object.fromEntries(['small', 'medium', 'large'].flatMap((size) => [['slime', 'water'], ['magma_cube', 'lava'], ['slime', 'lava']].map(([kind, liquid]) => [`${size} ${kind} floats in ${liquid}`, {
    time: night, rules, ticks: 300, size: [12, 8, 12],
    build: (a) => {
      a.fill([0, 0, 0], [11, 3, 11], 'stone');
      a.fill([2, 0, 2], [9, 3, 9], liquid);
    },
    run: async (a) => {
      const mob = a.spawn(kind, [5, 0, 5], { label: 'mob', spawnEvent: kind === 'slime' ? `spawn_${size}` : `minecraft:spawn_${size}` });
      mob.addEffect('fire_resistance', 20000, { showParticles: false });
    },
  }]))),
  // Nobody near: without a name it is gone at once.
  ...Object.fromEntries(['enderman', 'zombie_villager_v2', 'zombie'].flatMap((kind) => [null, 'script', 'tag'].map((name) => [`${kind} ${name ? `named by ${name}` : 'unnamed'} and alone`, {
    time: night, rules, ticks: 260, size: [10, 6, 10],
    run: async (a) => {
      const player = a.player([1, 0, 1], { mode: 'Creative' });
      const mob = a.spawn(kind, [6, 0, 6], { label: 'mob', initialPersistence: false });
      await a.wait(1);
      if (name === 'script') mob.nameTag = 'Bob';
      if (name === 'tag') {
        const tag = a.item('name_tag');
        tag.nameTag = 'Bob';
        a.hold(player, tag);
        a.note('tagged', player.interactWithEntity(mob));
      }
      await a.wait(5);
      a.note('there', mob.isValid);
      player.teleport({ x: player.location.x + 20000, y: 100, z: player.location.z });
    },
  }]))),
};
