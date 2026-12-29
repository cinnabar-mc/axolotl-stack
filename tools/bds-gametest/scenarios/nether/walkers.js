// Strider, magma cube, and what the walkers of the Nether hit. See docs/research/nether-mobs-bds-1.26.71.md.
const NIGHT = { time: 18000 };
const sturdy = (p) => { p.addEffect('minecraft:regeneration', 20000, { amplifier: 255, showParticles: false }); p.addEffect('minecraft:health_boost', 20000, { amplifier: 50, showParticles: false }); return p; };
const still = (mob) => mob.addEffect('minecraft:slowness', 20000, { amplifier: 255, showParticles: false });
const scenarios = {};
// A lake of lava `deep` blocks deep from x = `from` on; the shore is one block higher than its bed.
const lake = (a, from = 0, deep = 2) => {
  const [x, , z] = a.size;
  if (from) a.fill([0, 0, 0], [from - 1, deep - 1, z - 1], 'stone');
  a.fill([from, 0, 0], [x - 1, deep - 1, z - 1], 'lava');
};
const strider = (a, at, event = 'spawn_adult', label = 'strider') => a.spawn('strider', at, { label, spawnEvent: event });

for (const [name, y] of [['sunk', 0], ['level', 2], ['dropped', 7]])
  scenarios[`strider ${name}`] = {
    ...NIGHT, repeat: 2, ticks: 300, size: [16, 10, 16], build: (a) => lake(a, 0, 3),
    run: async (a) => { still(strider(a, [8, y, 8])); await a.wait(299); },
  };
// On its own: lava only, land with lava some way off, land without a way to the lava.
scenarios['strider strolls lava'] = { ...NIGHT, repeat: 4, ticks: 900, size: [32, 8, 32], build: (a) => lake(a), run: async (a) => { strider(a, [16, 2, 16]); await a.wait(899); } };
for (const far of [4, 8, 12, 15, 18])
  scenarios[`strider lava ${far} away`] = { ...NIGHT, repeat: 3, ticks: 500, size: [32, 8, 16], build: (a) => lake(a, 6 + far), run: async (a) => { strider(a, [5, 2, 8]); await a.wait(499); } };
scenarios['strider walled off'] = {
  ...NIGHT, repeat: 3, ticks: 500, size: [32, 8, 16], build: (a) => { lake(a, 14); a.fill([10, 2, 0], [10, 6, 15], 'stone'); },
  run: async (a) => { strider(a, [5, 2, 8]); await a.wait(499); },
};
// Which it prefers: lava and land side by side, and a player with fungus across either.
for (const [name, from] of [['lava', 0], ['land', 32], ['shore', 16]])
  scenarios[`strider tempted ${name}`] = {
    ...NIGHT, repeat: 3, ticks: 300, size: [32, 8, 16], build: (a) => { if (from < 32) lake(a, from); else a.fill([0, 0, 0], [31, 1, 15], 'stone'); a.set([16, 1, 8], 'stone'); a.set([11, 1, 8], 'stone'); },
    run: async (a) => {
      const s = strider(a, name === 'shore' ? [22, 2, 8] : [23, 2, 8]);
      const player = a.player(name === 'shore' ? [11, 2, 8] : [16, 2, 8]); player.addEffect('minecraft:fire_resistance', 20000);
      await a.wait(20); a.hold(player, 'warped_fungus'); a.note('fungus'); await a.wait(275);
    },
  };
// Does it ever walk to lava? A lake a block under the land, a pool beside it, one it stands next to; nobody near.
for (const [name, build] of [
  ['lake below', (a) => { a.fill([0, 0, 0], [31, 2, 31], 'stone'); a.fill([20, 0, 0], [31, 1, 31], 'lava'); a.fill([20, 2, 0], [31, 2, 31], 'air'); }],
  ['pool', (a) => { a.fill([0, 0, 0], [31, 2, 31], 'stone'); a.fill([20, 1, 14], [23, 2, 18], 'lava'); }],
  ['next to it', (a) => { a.fill([0, 0, 0], [31, 2, 31], 'stone'); a.fill([17, 1, 10], [23, 2, 22], 'lava'); }]])
  for (const event of ['spawn_adult', 'spawn_baby'])
    scenarios[`strider seeks ${name} ${event}`] = { ...NIGHT, repeat: 3, ticks: 900, size: [32, 9, 32], build, run: async (a) => { strider(a, [16, 3, 16], event); await a.wait(899); } };
const mount = async (a, at, look) => {
  const s = strider(a, at); s.triggerEvent('minecraft:on_saddled');
  const player = a.player(at, { mode: 'Survival' }); player.addEffect('minecraft:fire_resistance', 20000);
  await a.wait(3);
  a.note('ride', s.getComponent('minecraft:rideable').addRider(player));
  player.lookAtLocation(a.at(look)); await a.wait(3);
  return { s, player };
};
for (const [name, build, at, look] of [
  ['on lava', (a) => lake(a), [3, 2, 8], [200, 3, 8.5]],
  ['on land', (a) => a.fill([0, 0, 0], [47, 1, 15], 'stone'), [3, 2, 8], [200, 3, 8.5]],
  ['ashore', (a) => { lake(a); a.fill([20, 0, 0], [47, 1, 15], 'stone'); }, [3, 2, 8], [200, 3, 8.5]],
  ['up a shore', (a) => { lake(a); a.fill([20, 0, 0], [47, 2, 15], 'stone'); }, [3, 2, 8], [200, 3, 8.5]],
  ['into lava', (a) => { lake(a); a.fill([0, 0, 0], [15, 1, 15], 'stone'); }, [3, 2, 8], [200, 3, 8.5]],
])
  scenarios[`strider ridden ${name}`] = {
    ...NIGHT, repeat: 2, ticks: 230, size: [48, 9, 16], build,
    run: async (a) => {
      const { s, player } = await mount(a, at, look);
      await a.wait(20); a.hold(player, 'warped_fungus_on_a_stick'); a.note('stick');
      const n = a.t;
      while (a.t < n + 200) { player.lookAtLocation(a.at(look)); await a.wait(1); }
    },
  };
scenarios['strider boosted'] = {
  ...NIGHT, repeat: 2, ticks: 900, size: [16, 9, 16], build: (a) => lake(a),
  run: async (a) => {
    const { player } = await mount(a, [8, 2, 8], [200, 3, 8.5]);
    a.hold(player, 'warped_fungus_on_a_stick');
    const wear = () => { try { return player.getComponent('minecraft:equippable').getEquipment('Mainhand')?.getComponent('minecraft:durability')?.damage; } catch { return null; } };
    const n = a.t; let last = null;
    while (a.t < n + 880) {
      // Round and round, so that it never meets a wall.
      const turn = (a.t - n) / 25; player.lookAtLocation(a.at([8.5 + Math.cos(turn) * 100, 3, 8.5 + Math.sin(turn) * 100]));
      const into = a.t - n;
      if ([40, 100, 200, 300, 380, 420, 500].includes(into)) a.note('use', player.useItemInSlot(0));
      const now = wear(); if (now !== last) { a.note('damage', now); last = now; }
      await a.wait(1);
    }
  },
};
scenarios['strider boost worn out'] = {
  ...NIGHT, ticks: 460, size: [16, 9, 16], build: (a) => lake(a),
  run: async (a) => {
    const { s, player } = await mount(a, [8, 2, 8], [200, 3, 8.5]);
    const stick = a.item('warped_fungus_on_a_stick'); const d = stick.getComponent('minecraft:durability'); d.damage = d.maxDurability - 1; a.hold(player, stick);
    await a.wait(5); a.note('wear', d.damage + '/' + d.maxDurability); a.note('use', player.useItemInSlot(0)); await a.wait(5); a.note('held', a.carried(player)); await a.wait(400); a.note('use', player.useItemInSlot(0)); await a.wait(5); a.note('held', a.carried(player));
  },
};
scenarios['strider panics'] = {
  ...NIGHT, repeat: 3, ticks: 200, size: [32, 8, 32], build: (a) => lake(a),
  run: async (a) => { const s = strider(a, [16, 2, 16]); await a.wait(30); a.note('hit'); s.applyDamage(1, { cause: 'entityAttack', damagingEntity: s }); await a.wait(160); },
};
scenarios['strider jockeys'] = {
  ...NIGHT, ticks: 60, size: [16, 8, 16], build: (a) => lake(a),
  run: async (a) => {
    a.fill([7, 2, 7], [7, 2, 7], 'stone'); a.player([7, 3, 7], { mode: 'Creative' }); await a.wait(2);
    strider(a, [4, 2, 4], 'spawn_adult_piglin_jockey', 'with_pigman'); strider(a, [11, 2, 11], 'spawn_adult_parent_jockey', 'with_baby');
    await a.wait(50);
  },
};

// Magma cubes: what a touch costs, by size and by kind; how it floats; whether it minds water.
for (const size of ['small', 'medium', 'large'])
  for (const victim of ['player', 'iron_golem'])
    scenarios[`magma ${size} on ${victim}`] = {
      ...NIGHT, repeat: 2, ticks: 200, size: [6, 6, 6],
      run: async (a) => {
        const it = victim === 'player' ? sturdy(a.player([2, 0, 2])) : a.spawn(victim, [2, 0, 2], { label: 'golem' });
        if (victim !== 'player') still(it);
        await a.wait(3);
        a.spawn('magma_cube', [2, 0, 3], { label: 'cube', spawnEvent: `spawn_${size}` });
        await a.wait(195);
      },
    };
for (const liquid of ['water', 'lava'])
  for (const size of ['small', 'medium', 'large'])
    scenarios[`magma ${size} in ${liquid}`] = {
      ...NIGHT, repeat: 2, ticks: 300, size: [8, 10, 8], build: (a) => a.fill([0, 0, 0], [7, 5, 7], liquid),
      run: async (a) => { a.spawn('magma_cube', [4, 1, 4], { label: 'cube', spawnEvent: `spawn_${size}` }); await a.wait(295); },
    };
scenarios['magma beside water'] = {
  ...NIGHT, repeat: 8, ticks: 1200, size: [16, 8, 16], build: (a) => { a.fill([0, 0, 0], [7, 0, 15], 'stone'); a.fill([8, 0, 0], [15, 0, 15], 'water'); },
  run: async (a) => { a.spawn('magma_cube', [4, 1, 8], { label: 'cube', spawnEvent: 'spawn_small' }); await a.wait(1195); },
};

// The hit of each: cadence, damage, how the player flies, and what stands between that it hits past (as the
// melee-sight sweep of 1.26.51 did it: a frozen mob less than 0.8 blocks from the player).
const HITTERS = { piglin: 'spawn_adult_melee', baby_hoglin: 'spawn_baby', hoglin: 'spawn_adult', piglin_brute: undefined, zoglin: 'minecraft:as_adult', baby_zoglin: 'minecraft:as_baby', zombie_pigman: 'spawn_adult', wither_skeleton: undefined };
const hitter = (a, name, at) => { const mob = a.spawn(name.replace('baby_', ''), at, { label: 'mob', ...(HITTERS[name] ? { spawnEvent: HITTERS[name] } : {}) }); if (name === 'piglin') mob.triggerEvent('attack_cooldown_complete_event'); return mob; };
for (const name of Object.keys(HITTERS)) {
  scenarios[`hits ${name}`] = {
    ...NIGHT, repeat: 3, ticks: 260, size: [16, 8, 16],
    run: async (a) => {
      const player = sturdy(a.player([8, 0, 8])); const mob = hitter(a, name, [6, 0, 8]);
      if (name === 'zombie_pigman') mob.applyDamage(1, { cause: 'entityAttack', damagingEntity: player });
      await a.wait(255);
    },
  };
  // Mob on the left, the player right of it; blocks go at [8, y, 8].
  for (const [what, blocks] of Object.entries({
    open: [], 'stone corner': [[0, 'stone'], [1, 'stone']], 'glass corner': [[0, 'glass'], [1, 'glass']], 'stone feet': [[0, 'stone']], 'stone head': [[1, 'stone']], 'slab feet': [[0, 'smooth_stone_slab']], 'slab head': [[1, 'smooth_stone_slab']] }))
    scenarios[`sight ${name} ${what}`] = {
      ...NIGHT, ticks: 200, size: [16, 8, 16],
      run: async (a) => {
        // Around the corner of the block's cell, as in the older sweep.
        const from = a.at([8.78 - 1, 0, 8.5]), to = a.at([8.6, 0, 9.32]);
        const player = sturdy(a.player([8, 0, 9])); player.teleport(to);
        const mob = hitter(a, name, [7, 0, 8]); still(mob); mob.teleport(from);
        await a.wait(2); mob.applyDamage(1, { cause: 'entityAttack', damagingEntity: player });
        await a.wait(30);
        for (const [y, block] of blocks) a.set([8, y, 8], block);
        a.note('placed');
        const n = a.t;
        while (a.t < n + 160) { if (a.t % 5 === 0) { mob.teleport(from); player.teleport(to); } await a.wait(1); }
      },
    };
}
// Where an arrow still hits: the collision box, the wider hit box, beyond both.
for (const [name, event, points] of [['hoglin', 'spawn_adult', [[0, 0.7], [0, 1.55], [0, 1.9], [0.85, 0.7], [0.85, 1.55], [1.2, 0.7]]], ['zoglin', 'minecraft:as_adult', [[0, 1.55], [0.85, 0.7], [1.2, 0.7]]], ['hoglin', 'spawn_baby', [[0, 0.4], [0, 0.95], [0.45, 0.4], [0.65, 0.4]]]])
  for (const [side, up] of points)
    scenarios[`arrow at ${name} ${event} ${side} ${up}`] = {
      ...NIGHT, repeat: 2, ticks: 40, size: [16, 8, 16],
      run: async (a) => {
        const mob = a.spawn(name, [8, 0, 8], { label: 'mob', spawnEvent: event }); still(mob); await a.wait(3); mob.teleport(a.at([8.5, 0, 8.5]), { rotation: { x: 0, y: 0 } }); await a.wait(3);
        const arrow = a.dimension.spawnEntity('minecraft:arrow', a.at([8.5 + side, up, 3])); arrow.getComponent('minecraft:projectile').shoot({ x: 0, y: 0.03, z: 2 });
        await a.wait(20);
      },
    };
// Inside stone, everybody who breathes air.
for (const mob of ['cow', 'pig', 'creeper', 'piglin', 'piglin_brute', 'hoglin', 'spider', 'villager_v2', 'witch', 'enderman', 'magma_cube', 'strider', 'zoglin', 'blaze', 'zombie', 'skeleton', 'wither_skeleton', 'zombie_pigman', 'drowned', 'guardian', 'turtle', 'axolotl', 'iron_golem', 'wolf', 'ghast'])
  scenarios[`buried ${mob}`] = {
    ...NIGHT, ticks: 100, size: [16, 8, 16],
    run: async (a) => { const it = a.spawn(mob, [8, 0, 8], { label: 'mob' }); still(it); await a.wait(20); a.note('buried'); a.fill([0, 0, 0], [15, 7, 15], 'stone'); await a.wait(75); },
  };
// Which part of a ghast has to be under water: the room is as high as the ghast, so it cannot float.
for (const [name, layers, extra] of [['1 deep', 1], ['2 deep', 2], ['3 deep', 3], ['4 deep', 4], ['only kelp in water at its feet', 0, true]])
  scenarios[`ghast breath ${name}`] = {
    ...NIGHT, ticks: 340, size: [7, 5, 7],
    run: async (a) => {
      a.fill([0, 4, 0], [6, 4, 6], 'barrier'); a.spawn('ghast', [3, 0, 3], { label: 'ghast' });
      await a.wait(2);
      if (layers) a.fill([0, 0, 0], [6, layers - 1, 6], 'water');
      if (extra) for (let x = 0; x < 7; x++) for (let z = 0; z < 7; z++) { a.set([x, layers, z], 'kelp'); const b = a.block([x, 3, z]); if (b.canContainLiquid?.('Water')) b.setWaterlogged(true); }
      a.note('head block', [a.block([3, 3, 3]).typeId, a.block([3, 3, 3]).isWaterlogged]);
      await a.wait(330);
    },
  };
// One block of water under a ceiling that keeps each from floating up.
for (const [mob, high] of [['cow', 2], ['pig', 1], ['creeper', 2], ['witch', 2], ['iron_golem', 3], ['hoglin', 2], ['happy_ghast', 4], ['villager_v2', 2], ['horse', 2], ['enderman', 3]])
  scenarios[`wades ${mob}`] = {
    ...NIGHT, ticks: 340, size: [6, 6, 6],
    run: async (a) => {
      a.fill([0, high, 0], [5, high, 5], 'barrier'); still(a.spawn(mob, [2, 0, 2], { label: 'mob' }));
      await a.wait(2); a.fill([0, 0, 0], [5, 0, 5], 'water'); await a.wait(335);
    },
  };
// A straight lane: the boost's own speed, on lava and on land, and how it begins and ends.
for (const [name, ground] of [['lava', null], ['land', 'stone']])
  scenarios[`strider lane ${name}`] = {
    ...NIGHT, repeat: 2, ticks: 480, size: [112, 9, 9], build: (a) => a.fill([0, 0, 0], [111, 1, 8], ground ?? 'lava'),
    run: async (a) => {
      const { s, player } = await mount(a, [3, 2, 4], [2000, 3, 4.5]);
      a.hold(player, 'warped_fungus_on_a_stick');
      const eyes = () => player.lookAtLocation(a.at([2000, 3, 4.5]));
      const until = async (t) => { while (a.t < t) { eyes(); await a.wait(1); } };
      await until(60);
      a.note('use', player.useItemInSlot(0));
      await until(180);
      // Back to the start for the rest of the boost.
      s.teleport(a.at([3.5, s.location.y - a.origin.y, 4.5])); a.note('back');
      await until(300);
      s.teleport(a.at([3.5, s.location.y - a.origin.y, 4.5])); a.note('back');
      await until(470);
    },
  };
// The other mob with a boost, to see whether the factor is the strider's alone.
scenarios['pig lane'] = {
  ...NIGHT, repeat: 2, ticks: 200, size: [80, 9, 9],
  run: async (a) => {
    const pig = await a.grown('pig', [3, 0, 4], { label: 'strider' }); pig.triggerEvent('minecraft:on_saddled');
    const player = a.player([3, 0, 4]); await a.wait(3);
    a.note('ride', pig.getComponent('minecraft:rideable').addRider(player)); await a.wait(3);
    a.hold(player, 'carrot_on_a_stick');
    while (a.t < 195) { player.lookAtLocation(a.at([2000, 1.6, 4.5])); if (a.t === 80) a.note('use', player.useItemInSlot(0)); await a.wait(1); }
  },
};
scenarios['strider brings a piglin'] = {
  ...NIGHT, repeat: 5, ticks: 30, size: [16, 8, 16], build: (a) => lake(a),
  run: async (a) => {
    a.fill([7, 2, 7], [7, 2, 7], 'stone'); a.player([7, 3, 7], { mode: 'Creative' }); await a.wait(2);
    strider(a, [4, 2, 4], 'spawn_adult_piglin_jockey', 'carrier'); strider(a, [11, 2, 11], 'spawn_adult_parent_jockey', 'parent');
    await a.wait(20);
  },
};
// What a wall does to a player, and whether a pillager's on_hurt minds who hits it as the blaze's does.
scenarios['player in stone'] = {
  ...NIGHT, repeat: 2, ticks: 120, size: [16, 8, 16],
  run: async (a) => { a.player([8, 0, 8]); await a.wait(80); a.note('buried'); a.fill([0, 0, 0], [15, 7, 15], 'stone'); await a.wait(38); },
};
scenarios['pillager told'] = {
  ...NIGHT, repeat: 2, ticks: 170, size: [16, 8, 16],
  run: async (a) => {
    const player = a.player([2, 0, 8], { mode: 'Creative' });
    const golem = a.spawn('iron_golem', [14, 0, 14], { label: 'golem' }); still(golem);
    for (const [what, by] of [['golem', golem], ['nobody', null], ['player', player]]) {
      const it = a.spawn('pillager', [8, 0, 8], { label: what, spawnEvent: 'minecraft:spawn_as_patrol_follower' });
      still(it); await a.wait(10); a.note(what);
      it.applyDamage(1, by ? { cause: 'entityAttack', damagingEntity: by } : undefined); await a.wait(30); it.remove();
    }
  },
};
for (const mob of ['vex', 'blaze', 'magma_cube', 'zombie_pigman', 'cow'])
  scenarios[`small ball on ${mob}`] = { ...NIGHT, ticks: 30, size: [16, 8, 9], run: async (a) => { a.spawn(mob, [8, 0, 4], { label: 'victim' }); await a.wait(5); a.set([13, 0, 4], 'dispenser', { facing_direction: 4 }); a.block([13, 0, 4]).getComponent('minecraft:inventory').container.addItem(a.item('fire_charge', 4)); await a.wait(2); a.set([14, 0, 4], 'redstone_block'); await a.wait(20); } };
export { scenarios };
