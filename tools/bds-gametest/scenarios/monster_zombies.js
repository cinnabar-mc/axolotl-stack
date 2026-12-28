// Zombies and their kin: the young look for a mount, eggs are stomped, spears go to and fro, a drowned's hit throws
// in water, and a wall one can look through keeps every biter off.
const rules = { naturalRegeneration: false };
const night = 18000;
const tough = (player) => (player.addEffect('resistance', 20000, { amplifier: 10, showParticles: false }), player);
const cell = (a, [x, y, z], wall = 'barrier') => {
  a.fill([x - 1, y, z - 1], [x + 1, y + 2, z + 1], wall);
  a.fill([x, y, z], [x, y + 2, z], 'air');
};
const jockeys = { zombie: 'minecraft:as_baby_jockey', husk: 'minecraft:as_baby_jockey', drowned: 'minecraft:as_baby_jockey' };
const biters = ['zombie', 'husk', 'drowned', 'zombie_villager_v2', 'spider', 'cave_spider', 'silverfish', 'endermite', 'enderman', 'wither_skeleton'];

const spear = (mob, item, moves) => ({
  time: night, rules, ticks: 500, repeat: 2, size: [32, 6, 16],
  run: async (a) => {
    const player = tough(a.player([4, 0, 8]));
    const one = await a.grown(mob, [24, 0, 8], { label: 'mob' });
    a.wear(one, 'Mainhand', item);
    if (!moves) return;
    // Up and down a line, across the way it comes.
    for (let i = 0; i < 24; i++) {
      player.moveToLocation(a.middle([4, 0, i % 2 ? 2 : 13]));
      await a.wait(20);
    }
  },
});

export const scenarios = {
  // A mount at each distance, or none; the tick it sets off, how near it gets on, how often it looks.
  ...Object.fromEntries(Object.entries(jockeys).flatMap(([kind, event]) => [3, 7, 12, 15, 18].map((far) => [`${kind} finds a chicken at ${far}`, {
    time: night, rules, ticks: 260, repeat: 3, size: [32, 5, 8],
    build: (a) => cell(a, [4 + far, 0, 4], 'air'),
    run: async (a) => {
      const chicken = await a.grown('chicken', [4 + far, 0, 4], { label: 'chicken' });
      chicken.addEffect('slowness', 2000, { amplifier: 10 });
      a.spawn(kind, [4, 0, 4], { label: 'baby', spawnEvent: event });
    },
  }]))),
  ...Object.fromEntries([['cow', 'cow'], ['horse', 'horse'], ['pig', 'pig'], ['spider', 'spider'], ['zombie_horse', 'zombie_horse']].map(([name, mount]) => [`zombie finds a ${name}`, {
    time: night, rules, ticks: 260, repeat: 2, size: [16, 5, 8],
    run: async (a) => {
      const one = await a.grown(mount, [10, 0, 4], { label: 'mount' });
      one.addEffect('slowness', 2000, { amplifier: 10 });
      a.spawn('zombie', [4, 0, 4], { label: 'baby', spawnEvent: 'minecraft:as_baby_jockey' });
    },
  }])),
  // No mount until tick N: after how many failed searches has it given up?
  ...Object.fromEntries([10, 30, 60, 100, 200, 300, 390, 420, 500].map((late) => [`zombie finds a late chicken ${late}`, {
    time: night, rules, repeat: 4, size: [16, 5, 8],
    run: async (a) => {
      a.spawn('zombie', [4, 0, 4], { label: 'baby', spawnEvent: 'minecraft:as_baby_jockey' });
      await a.wait(late);
      const chicken = await a.grown('chicken', [9, 0, 4], { label: 'chicken' });
      chicken.addEffect('slowness', 2000, { amplifier: 10 });
      a.note('chicken');
      await a.wait(120);
    },
  }])),
  ...Object.fromEntries(['zombie', 'husk', 'drowned', 'zombie_villager_v2'].map((kind) => [`${kind} stomps eggs`, {
    time: night, rules, ticks: 900, repeat: 3, size: [16, 6, 16], blocks: [[7, 0, 7], [7, 0, 7]],
    build: (a) => {
      a.fill([5, -1, 5], [9, -1, 9], 'sand');
      a.set([7, 0, 7], 'turtle_egg', { turtle_egg_count: 'four_egg' });
    },
    run: async (a) => {
      await a.grown(kind, [3, 0, 7], { label: 'mob' });
    },
  }])),
  ...Object.fromEntries(['zombie', 'husk', 'zombie_villager_v2'].flatMap((mob) => [false, true].map((moves) => [`${mob} with a spear at ${moves ? 'a walking' : 'a still'} player`, spear(mob, 'iron_spear', moves)]))),
  // Two targets in a line: does the spear hit both?
  'zombie with a spear at two in a row': {
    time: night, rules, ticks: 400, repeat: 3, size: [32, 6, 8],
    run: async (a) => {
      tough(a.player([4, 0, 4], { label: 'front' }));
      tough(a.player([3, 0, 4], { label: 'back' }));
      const one = await a.grown('zombie', [24, 0, 4], { label: 'mob' });
      a.wear(one, 'Mainhand', 'iron_spear');
    },
  },
  // Whom else does it hit? Others stand between and behind.
  ...Object.fromEntries(['cow', 'zombie', 'villager_v2', 'iron_golem', 'armor_stand'].map((kind) => [`zombie with a spear past a ${kind}`, {
    time: night, rules, ticks: 300, repeat: 3, size: [20, 6, 5],
    run: async (a) => {
      tough(a.player([4, 0, 2]));
      for (const [n, z] of [1, 3].entries()) {
        const near = await a.grown(kind, [5, 0, z], { label: `near${n}` });
        for (const effect of ['slowness', 'resistance', 'weakness']) near.addEffect(effect, 2000, { amplifier: 20 });
      }
      const one = await a.grown('zombie', [14, 0, 2], { label: 'mob' });
      a.wear(one, 'Mainhand', 'iron_spear');
    },
  }])),
  // Both sink side by side: a hit in deep water, off the floor.
  'drowned hits a sinking player': {
    time: night, rules, ticks: 160, repeat: 6, size: [12, 22, 8],
    build: (a) => a.fill([0, 0, 0], [11, 20, 7], 'water'),
    run: async (a) => {
      tough(a.player([4, 18, 4]));
      a.spawn('drowned', [5.6, 18, 4], { label: 'mob', spawnEvent: 'minecraft:as_adult' });
    },
  },
  // Both held at a thin pane, well within reach of each other, once it has its target: with the pane, then without.
  ...Object.fromEntries(biters.filter((kind) => !/enderman|spider|silverfish/.test(kind)).concat(['bogged', 'parched', 'skeleton', 'stray']).map((kind) => [`${kind} at a pane`, {
    time: night, rules, size: [7, 5, 7],
    build: (a) => {
      a.fill([1, 0, 1], [5, 3, 5], 'stone');
      a.fill([2, 0, 3], [4, 3, 3], 'air');
    },
    run: async (a) => {
      const player = tough(a.player([2, 0, 3]));
      const mob = await a.grown(kind, [4, 0, 3], { label: 'mob' });
      if (['bogged', 'parched', 'skeleton', 'stray'].includes(kind)) {
        a.wear(mob, 'Mainhand', 'air');
        mob.triggerEvent('minecraft:melee_mode');
      }
      const half = { wither_skeleton: 0.36, endermite: 0.2 }[kind] ?? 0.3;
      const hold = async (ticks) => {
        for (let i = 0; i < ticks && mob.isValid; i++) {
          player.teleport(a.at([3.12, 0, 3.5]));
          mob.teleport(a.at([3.6 + half, 0, 3.5]));
          await a.wait(1);
        }
      };
      a.note('target', await a.until(() => mob.isValid && mob.target, 100));
      a.fill([3, 0, 3], [3, 3, 3], 'glass_pane');
      await a.wait(1);
      a.note('pane');
      await hold(100);
      a.note('kept', !!mob.target);
      a.fill([3, 0, 3], [3, 3, 3], 'air');
      a.note('open');
      await hold(100);
    },
  }])),
  ...Object.fromEntries(['water', null].map((liquid) => [`drowned hits a player in ${liquid ?? 'air'}`, {
    time: night, rules, ticks: 200, repeat: 4, size: [12, 6, 8],
    build: (a) => liquid && a.fill([0, 0, 0], [11, 3, 7], liquid),
    run: async (a) => {
      tough(a.player([4, 0, 4]));
      a.spawn('drowned', [7, 0, 4], { label: 'mob', spawnEvent: 'minecraft:as_adult' });
    },
  }])),
  ...Object.fromEntries(biters.flatMap((kind) => ['glass_pane', null].map((wall) => [`${kind} ${wall ? 'behind glass' : 'in the open'}`, {
    time: night, rules, ticks: 160, size: [7, 5, 7],
    // The mob and the player stand in one row, the pane between them touches both.
    build: (a) => {
      a.fill([1, 0, 1], [5, 3, 5], 'barrier');
      a.fill([2, 0, 3], [4, 3, 3], 'air');
      if (wall) a.fill([3, 0, 2], [3, 3, 4], wall);
    },
    run: async (a) => {
      const player = tough(a.player([2, 0, 3]));
      const mob = await a.grown(kind, [4, 0, 3], { label: 'mob' });
      for (let i = 0; i < 10 && kind === 'enderman'; i++) { player.attackEntity(mob); await a.wait(5); }
    },
  }]))),
};
