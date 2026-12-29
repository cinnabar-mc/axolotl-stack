// Bees: the hive, pollen, flowers that poison, the sting.
const quiet = { rules: { naturalRegeneration: false } };
const HIVE = [12, 1, 8];
// Facing west, towards the bees.
const hive = (a, at = HIVE) => a.set(at, 'beehive', { direction: 1, honey_level: 0 });
const bee = async (a, at, label = 'bee') => {
  const one = a.spawn('bee', at, { label, spawnEvent: 'minecraft:spawn_adult' });
  await a.wait(2);
  return one;
};

const home = (event, more = {}) => ({
  ...quiet, blocks: [HIVE, HIVE], repeat: 3, ticks: 3000, ...more,
  build: (a) => { hive(a); more.also?.(a); },
  run: async (a) => {
    const one = await bee(a, more.from ?? [4, 1, 8]);
    one.triggerEvent(event);
    a.note('sent', event);
    await more.then?.(a);
  },
});

// A bee with pollen held still so high over the crop's own block.
const CROPS = {
  wheat: ['wheat', { growth: 0 }], carrots: ['carrots', { growth: 0 }], potatoes: ['potatoes', { growth: 0 }], beetroot: ['beetroot', { growth: 0 }],
  melon_stem: ['melon_stem', { growth: 0 }], pumpkin_stem: ['pumpkin_stem', { growth: 0 }], torchflower_crop: ['torchflower_crop', { growth: 0 }],
  pitcher_crop: ['pitcher_crop', { growth: 0 }], sweet_berry_bush: ['sweet_berry_bush', { growth: 0 }], cave_vines: ['cave_vines', {}],
  nether_wart: ['nether_wart', { age: 0 }], sapling: ['oak_sapling', {}], bamboo: ['bamboo', {}], sugar_cane: ['reeds', { age: 0 }], cocoa: ['cocoa', { age: 0 }],
};
const FLOORS = { sweet_berry_bush: 'dirt', sapling: 'dirt', bamboo: 'dirt', sugar_cane: 'sand', nether_wart: 'soul_sand' };
const pollen = (crop, up, ticks = 1500) => ({
  ...quiet, size: [5, 6, 5], ticks, blocks: [[2, 1, 2], [2, 1, 2]], repeat: 2,
  build: (a) => {
    if (crop === 'cave_vines') a.set([2, 2, 2], 'stone');
    else a.set([2, 0, 2], FLOORS[crop] ?? 'farmland');
    a.set([2, 1, 2], ...CROPS[crop]);
  },
  each: (a) => a.pin?.(),
  run: async (a) => {
    const one = await bee(a, [1, 3, 1]);
    const to = a.at([2.5, 1 + up, 2.5]);
    a.pin = () => { if (one.isValid) one.teleport(to); };
    one.triggerEvent('collected_nectar');
    a.note('pollen');
  },
});

const sting = (difficulty) => ({
  ...quiet, difficulty, repeat: 3, ticks: 1500,
  run: async (a) => {
    const player = a.player([8, 0, 8]);
    const one = await bee(a, [8, 1, 10]);
    player.attackEntity(one);
    a.note('hit');
  },
});

const feed = (flower) => ({
  ...quiet, repeat: 2, ticks: 200,
  run: async (a) => {
    const player = a.player([8, 0, 8]);
    const one = await bee(a, [8, 1, 9]);
    a.hold(player, a.item(flower, 3));
    await a.wait(1);
    a.note('fed', player.interactWithEntity(one));
    await a.wait(1);
    a.note('left', a.carried(player));
  },
});

// Who opens the hive, and whether a bee 5 blocks beside it minds.
const broken = (act) => ({
  ...quiet, repeat: 2, ticks: 120,
  build: (a) => hive(a),
  each: (a) => a.pin?.(),
  run: async (a) => {
    a.owner = a.player([12, 0, 13]);
    const one = await bee(a, [7, 1, 8]);
    a.pin = () => { if (one.isValid) one.teleport(a.middle([7, 1, 8])); };
    await a.wait(5);
    a.note('act');
    await act(a);
  },
});

export const scenarios = {
  'home with nectar': home('collected_nectar'),
  'home for shelter': home('find_hive_event', { ticks: 1400 }),
  'home from 15': home('collected_nectar', { size: [32, 10, 16], from: [27, 1, 8], ticks: 600 }),
  // How long one stays, without and with nectar.
  stays: home('find_hive_event', { repeat: 33, ticks: 760, size: [16, 6, 16] }),
  'stays with nectar': home('collected_nectar', { repeat: 33, ticks: 2560, size: [16, 6, 16] }),
  // Four bees and room for three.
  full: {
    ...quiet, blocks: [HIVE, HIVE], repeat: 2, ticks: 900, build: (a) => hive(a),
    run: async (a) => { for (let i = 0; i < 4; i++) (await bee(a, [5, 1, 6 + i], `bee${i}`)).triggerEvent('collected_nectar'); },
  },
  // The way out is closed.
  blocked: home('find_hive_event', {
    ticks: 1500,
    then: async (a) => {
      await a.until(() => !a.present.has('bee'), 400);
      a.set([11, 1, 8], 'stone');
      a.note('closed');
      await a.wait(900);
      a.set([11, 1, 8], 'air');
      a.note('opened');
    },
  }),
  'night outside': { ...home('minecraft:exited_hive', { ticks: 1500 }), time: 18000 },
  'day outside': home('minecraft:exited_hive', { ticks: 400 }),
  flower: {
    ...quiet, repeat: 4, ticks: 2400, size: [16, 6, 16], build: (a) => { hive(a); a.set([4, 0, 8], 'grass_block'); a.set([4, 1, 8], 'dandelion'); },
    blocks: [HIVE, HIVE], run: async (a) => { await bee(a, [6, 1, 8]); },
  },
  ...Object.fromEntries(Object.keys(CROPS).map((crop) => [`pollen ${crop}`, pollen(crop, crop === 'cave_vines' ? 0 : 1)])),
  ...Object.fromEntries([0.2, 1.9, 2.1, 2.9, 3.1].map((up) => [`pollen wheat from ${up}`, pollen('wheat', up)])),
  // Over one crop after the other, `stay` ticks each: how many does one load of pollen grow, and does it grow one twice?
  ...Object.fromEntries([[1, 1], [2, 1], [14, 1], [14, 14], [1, 14]].map(([crops, over]) => [`pollen row ${crops} from ${over}`, {
    ...quiet, size: [32, 6, 5], ticks: 2400, repeat: 2, blocks: [[2, 1, 2], [1 + 2 * crops, 1, 2]],
    build: (a) => { for (let i = 0; i < crops; i++) { a.set([2 + 2 * i, 0, 2], 'farmland'); a.set([2 + 2 * i, 1, 2], 'wheat', { growth: 0 }); } },
    each: (a) => a.pin?.(),
    run: async (a) => {
      const one = await bee(a, [1, 3, 1]);
      // `over`: between two visits of a crop it is that many places on, so 1 never leaves the first of one crop.
      a.pin = () => { if (one.isValid) one.teleport(a.at([2.5 + 2 * (Math.floor(a.t / (over === 14 ? 170 : 10)) % (over === 14 && crops === 1 ? 2 : crops)), 2.1, 2.5])); };
      one.triggerEvent('collected_nectar');
    },
  }])),
  // The event again: does that load it again?
  'pollen again': {
    ...quiet, size: [5, 6, 5], ticks: 900, repeat: 2, blocks: [[2, 1, 2], [2, 1, 2]],
    build: (a) => { a.set([2, 0, 2], 'farmland'); a.set([2, 1, 2], 'wheat', { growth: 0 }); },
    each: (a) => a.pin?.(),
    run: async (a) => {
      const one = await bee(a, [1, 3, 1]);
      a.pin = () => { if (one.isValid) one.teleport(a.at([2.5, 2.1, 2.5])); };
      for (let i = 0; i < 4; i++) {
        one.triggerEvent('minecraft:exited_hive');
        await a.wait(2);
        one.triggerEvent('collected_nectar');
        await a.wait(200);
      }
    },
  },
  ...Object.fromEntries(['Easy', 'Normal', 'Hard'].map((difficulty) => [`sting ${difficulty}`, sting(difficulty)])),
  ...Object.fromEntries(['wither_rose', 'open_eyeblossom', 'poppy'].map((flower) => [`feed ${flower}`, feed(flower)])),
  // Others of its kind, one inside and one outside of 20 blocks.
  anger: {
    ...quiet, size: [48, 8, 16], ticks: 100, repeat: 3, each: (a) => a.pin?.(),
    run: async (a) => {
      const player = a.player([4, 0, 8]);
      const bees = [];
      for (const [i, x] of [6, 15, 24, 27, 32].entries()) bees.push([await bee(a, [x, 1, 8], `bee${i}`), x]);
      a.pin = () => bees.forEach(([one, x]) => one.isValid && one.teleport(a.middle([x, 1, 8])));
      await a.wait(3);
      player.attackEntity(bees[0][0]);
      a.note('hit');
    },
  },
  'broken by the player': broken(async (a) => { a.owner.setGameMode('Creative'); a.owner.teleport(a.middle([12, 0, 10])); await a.wait(2); a.note('broke', a.owner.breakBlock(a.at(HIVE))); await a.wait(20); a.note('hive', a.block(HIVE).typeId); }),
  'broken by a command': broken(async (a) => { a.run(`setblock ${a.text(HIVE)} air destroy`); }),
  'broken by an explosion': broken(async (a) => { a.dimension.createExplosion(a.middle([13, 1, 8]), 2, { breaksBlocks: true }); }),
};
