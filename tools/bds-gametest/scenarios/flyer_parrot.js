// Parrots: getting on and off a shoulder, following, tagging along.
const quiet = { rules: { naturalRegeneration: false } };

const tamed = async (a, at, player, label = 'parrot') => {
  const parrot = a.spawn('parrot', at, { label });
  a.check(parrot.getComponent('minecraft:tameable').tame(player), 'not tamed');
  await a.wait(2);
  return parrot;
};
const riding = (parrot) => parrot.getComponent('minecraft:riding')?.entityRidingOn !== undefined;
// Up on the shoulder, however it takes: the owner stands on it, and off again.
const perched = async (a, player, at) => {
  const parrot = await tamed(a, at, player);
  if (!(await a.until(() => riding(parrot), 1200))) a.note('never up');
  a.note('up');
  return parrot;
};

// The owner does something `after` ticks from when the parrot got up.
const shake = (act, { after = 60, mode = 'Survival', build, watch = 100, repeat = 2, up = 0 } = {}) => ({
  ...quiet, repeat, build,
  run: async (a) => {
    const player = a.player([8, up, 8], { mode });
    a.owner = player;
    a.parrot = await perched(a, player, [8, up, 8]);
    if (!riding(a.parrot)) return;
    await a.wait(after);
    a.note('act', riding(a.parrot));
    await act(a, player);
    await a.wait(watch);
  },
});

// Takes the floor, so many eighths of a block high, from under the owner.
const fall = (eighths, after = 60) => {
  const whole = Math.floor(eighths / 8);
  const layers = eighths % 8;
  return shake(async (a) => {
    a.run(`fill ${a.text([7, 0, 7])} ${a.text([9, whole, 9])} air`);
  }, {
    after, repeat: 2, up: whole + 1,
    build: (a) => {
      if (whole) a.fill([7, 0, 7], [9, whole - 1, 9], 'stone');
      if (layers) for (let x = 7; x < 10; x++) for (let z = 7; z < 10; z++) a.set([x, whole, z], 'snow_layer', { height: layers });
    },
  });
};
// A pit so deep, full of water at once.
const pit = (deep, block = 'water') => shake(async (a) => { a.fill([7, 0, 7], [9, deep - 1, 9], block); }, {
  build: (a) => {
    a.fill([6, 0, 6], [10, deep - 1, 10], 'stone');
    a.fill([7, 0, 7], [9, deep - 1, 9], 'air');
  },
});

export const scenarios = {
  // When a standing parrot comes to an owner who does nothing.
  ...Object.fromEntries([1, 3, 6, 12, 15, 17, 20].map((away) => [`comes from ${away}`, {
    ...quiet, ticks: 700, repeat: 3, size: [32, 8, 16],
    run: async (a) => {
      const player = a.player([4, 0, 8]);
      const parrot = await tamed(a, [4 + away, 0, 8], player);
      a.note('sits', parrot.getComponent('minecraft:is_sitting') !== undefined);
      if (parrot.hasComponent('minecraft:is_sitting')) player.interactWithEntity(parrot);
      a.note('told');
    },
  }])),
  stay: shake(async () => {}, { watch: 400 }),
  jump: shake(async (a, player) => { player.jump(); }, { repeat: 4 }),
  'jump at once': shake(async (a, player) => { player.jump(); }, { after: 1, repeat: 4 }),
  sneak: shake(async (a, player) => { player.isSneaking = true; }),
  walk: shake(async (a, player) => { player.moveToLocation({ x: 13, y: 0, z: 8 }); player.navigateToLocation?.(a.middle([13, 0, 8])); }),
  sprint: shake(async (a, player) => { player.navigateToLocation(a.middle([13, 0, 8]), 1); player.isSprinting = true; }),
  hit: shake(async (a, player) => { player.applyDamage(1); }, { repeat: 4 }),
  'hit at once': shake(async (a, player) => { player.applyDamage(1); }, { after: 1, repeat: 4 }),
  'water 1': pit(1),
  'water 2': pit(2),
  'water 3': pit(3),
  spectator: shake(async (a, player) => { player.setGameMode('Spectator'); }),
  fly: shake(async (a, player) => { player.fly(); }, { mode: 'Creative' }),
  glide: shake(async (a, player) => { a.wear(player, 'Chest', 'elytra'); player.teleport(a.middle([8, 7, 8])); await a.wait(3); a.note('glide', player.glide()); }),
  sleep: {
    ...shake(async (a, player) => {
      a.set([10, 0, 8], 'bed', { direction: 0, head_piece_bit: false });
      a.set([10, 0, 9], 'bed', { direction: 0, head_piece_bit: true });
      a.note('used', player.interactWithBlock({ x: 10, y: 0, z: 9 }));
      a.dimension.getBlock(a.at([10, 0, 9]));
      a.note('used at', player.interactWithBlock(a.at([10, 0, 9])));
      await a.wait(5);
      a.note('sleeps', player.isSleeping);
    }), time: 18000,
  },
  teleport: shake(async (a, player) => { player.teleport(a.middle([3, 0, 3])); }),
  'hit the parrot': shake(async (a) => { a.note('took', a.parrot.applyDamage(2)); }),
  'feed the parrot': shake(async (a, player) => { a.hold(player, 'cookie'); await a.wait(1); a.note('took', player.interactWithEntity(a.parrot)); await a.wait(2); a.note('left', a.carried(player)); }),
  dies: shake(async (a, player) => { player.kill(); }),
  ...Object.fromEntries([2, 4, 6, 8, 12, 16, 24, 32, 48].map((n) => [`fall ${n}`, fall(n)])),
  ...Object.fromEntries([1, 10, 18, 22].map((after) => [`fall 32 after ${after}`, fall(32, after)])),
  // Three for two shoulders.
  three: {
    ...quiet, ticks: 900, repeat: 2,
    run: async (a) => {
      const player = a.player([8, 0, 8]);
      for (const x of [6, 8, 10]) await tamed(a, [x, 0, 8], player);
    },
  },
  // Somebody else walks up to it, its owner there or gone.
  ...Object.fromEntries([true, false].map((there) => [`stranger, owner ${there ? 'there' : 'gone'}`, {
    ...quiet, ticks: 400, repeat: 2,
    run: async (a) => {
      const owner = a.player([1, 0, 1], { label: 'owner' });
      const parrot = await tamed(a, [8, 0, 8], owner);
      a.player([8, 0, 8], { label: 'stranger' });
      if (!there) owner.disconnect();
      a.note('here', parrot.isValid);
    },
  }])),
  'wild on a player': { ...quiet, ticks: 200, repeat: 2, run: async (a) => { a.player([8, 0, 8]); a.spawn('parrot', [8, 0, 8], { label: 'parrot' }); } },
  // Tamed by seeds as players do it; then its owner comes; then it is told to stand.
  'tamed by seeds': {
    ...quiet, ticks: 700, repeat: 3,
    run: async (a) => {
      const player = a.player([8, 0, 5]);
      const parrot = a.spawn('parrot', [8, 0, 7], { label: 'parrot' });
      a.hold(player, a.item('wheat_seeds', 64));
      for (let n = 1; n < 60 && !parrot.getComponent('minecraft:tameable')?.isTamed; n++) {
        await a.wait(2);
        player.interactWithEntity(parrot);
      }
      a.note('tamed', [parrot.hasComponent('minecraft:is_tamed'), parrot.isSitting ?? null]);
      await a.wait(150);
      player.teleport(parrot.location);
      a.note('close');
      await a.wait(100);
      a.hold(player, a.item('dirt', 1));
      await a.wait(1);
      a.note('told', player.interactWithEntity(parrot));
    },
  },
  // How it follows: from there, until it is beside its owner.
  ...Object.fromEntries([4, 6, 11, 13, 16, 19, 22, 26, 30].map((away) => [`follow ${away}`, {
    ...quiet, ticks: 300, repeat: 3, size: [48, 12, 16],
    run: async (a) => {
      const player = a.player([4, 0, 8]);
      await tamed(a, [4, 0, 5], player);
      player.teleport(a.middle([5 + away, 0, 8]));
      a.note('gone');
    },
  }])),
  // From how far a pet teleports instead, the parrot and those that walk. The owner is there at once.
  ...Object.fromEntries(['parrot', 'wolf', 'cat'].flatMap((kind) => [11.5, 12.5, 14.5, 15.5, 15.9, 16.1, 16.5].map((away) => [`edge ${kind} ${away}`, {
    ...quiet, ticks: 60, repeat: 2, size: [32, 8, 16],
    run: async (a) => {
      const player = a.player([4, 0, 8]);
      const pet = await a.grown(kind, [4, 0, 8], { label: 'pet' });
      pet.getComponent('minecraft:tameable').tame(player);
      await a.wait(1);
      player.teleport(a.at([4.5 + away, 0, 8.5]));
      pet.teleport(a.middle([4, 0, 8]));
      a.note('gone');
    },
  }]))),
  // A wild one and a cow that cannot leave.
  ...Object.fromEntries([5, 12, 19, 21].map((away) => [`tags along ${away}`, {
    ...quiet, ticks: 900, repeat: 3, size: [32, 10, 16],
    each: (a) => { if (a.cow?.isValid) a.cow.teleport(a.middle([3 + away, 0, 8])); },
    run: async (a) => {
      a.cow = a.spawn('cow', [3 + away, 0, 8], { label: 'cow' });
      a.spawn('parrot', [3, 0, 8], { label: 'parrot' });
    },
  }])),
  'wild alone': { ...quiet, ticks: 2400, repeat: 4, size: [32, 16, 32], run: async (a) => { a.spawn('parrot', [16, 0, 16], { label: 'parrot' }); } },
};
