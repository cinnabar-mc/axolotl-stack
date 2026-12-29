// Piglins, brutes, hoglins, zoglins and zombified piglins. See docs/research/nether-mobs-bds-1.26.71.md.
const NIGHT = { time: 18000 };
const sturdy = (player) => { player.addEffect('minecraft:regeneration', 20000, { amplifier: 255, showParticles: false }); player.addEffect('minecraft:health_boost', 20000, { amplifier: 50, showParticles: false }); return player; };
const still = (mob) => mob.addEffect('minecraft:slowness', 20000, { amplifier: 255, showParticles: false });
const scenarios = {};
// The arenas are in the overworld, where these mobs turn after 300 ticks: asked again and again to stop that,
// they start over and never do.
const PIG = ['piglin', 'piglin_brute', 'hoglin'];
const alive = (a) => { if (a.t % 200 === 150) for (const mob of a.dimension.getEntities({ location: a.at([-3, -4, -3]), volume: { x: a.size[0] + 5, y: 30, z: a.size[2] + 5 } })) if (PIG.includes(mob.typeId.slice(10))) mob.triggerEvent('stop_zombification_event'); };
const piglin = (a, at, { event = 'spawn_adult_melee', label = 'piglin', rested = true } = {}) => {
  const mob = a.spawn('piglin', at, { label, spawnEvent: event });
  if (rested) mob.triggerEvent('attack_cooldown_complete_event');
  return mob;
};
const hoglin = (a, at, { event = 'spawn_adult', label = 'hoglin' } = {}) => a.spawn('hoglin', at, { label, spawnEvent: event });

// Who hunts and who flees, by numbers. `b` are babies.
for (const [p, pb, h, hb] of [[1, 0, 1, 0], [1, 0, 2, 0], [1, 0, 3, 0], [2, 0, 1, 0], [3, 0, 1, 0], [2, 0, 2, 0], [3, 0, 2, 0], [2, 0, 3, 0], [1, 0, 1, 3], [1, 3, 1, 0], [1, 0, 0, 1], [2, 0, 0, 2]])
  scenarios[`hunt ${p}+${pb} piglins ${h}+${hb} hoglins`] = {
    ...NIGHT, repeat: 2, ticks: 400, size: [32, 8, 16], each: alive,
    run: async (a) => {
      for (let i = 0; i < p; i++) piglin(a, [12, 0, 4 + 3 * i]);
      for (let i = 0; i < pb; i++) piglin(a, [11, 0, 3 + 3 * i], { event: 'spawn_baby', label: 'baby_piglin', rested: false });
      for (let i = 0; i < h; i++) hoglin(a, [19, 0, 4 + 3 * i]);
      for (let i = 0; i < hb; i++) hoglin(a, [20, 0, 3 + 3 * i], { event: 'spawn_baby', label: 'baby_hoglin' });
      await a.wait(399);
    },
  };
// How soon a group knows of a friend: the friend comes at tick 100, 20 blocks off and frozen.
scenarios['late friend'] = {
  ...NIGHT, repeat: 8, ticks: 220, size: [32, 8, 16],
  run: async (a) => {
    piglin(a, [6, 0, 8]); hoglin(a, [11, 0, 8]);
    await a.wait(60 + (a.serial % 8) * 3);
    a.note('friend');
    still(piglin(a, [29, 0, 8], { label: 'friend' }));
    await a.wait(130);
  },
};
const place = (a, at, block) => { if (block === 'soul_fire') a.set([at[0], -1, at[2]], 'soul_sand'); a.set(at, block); };
for (const [mob, block, far, up] of [
  ...[4, 6, 7, 8, 9, 10].map((d) => ['hoglin', 'warped_fungus', d, 0]), ['hoglin', 'warped_fungus', 4, 4], ['hoglin', 'warped_fungus', 4, 5], ['hoglin', 'portal', 5, 0], ['hoglin', 'respawn_anchor', 5, 0],
  ['piglin', 'soul_fire', 5, 0], ['piglin', 'soul_lantern', 5, 0], ['piglin', 'soul_torch', 5, 0], ['piglin', 'soul_campfire', 5, 0], ['piglin', 'soul_torch', 8, 0], ['piglin', 'soul_torch', 9, 0], ['piglin', 'warped_fungus', 5, 0]])
  scenarios[`${mob} avoids ${block} ${far} ${up}`] = {
    ...NIGHT, repeat: 2, ticks: 260, size: [32, 8, 32], each: alive,
    run: async (a) => {
      const it = mob === 'hoglin' ? hoglin(a, [16, 0, 16], { label: 'mob' }) : piglin(a, [16, 0, 16], { label: 'mob' });
      still(it);
      await a.wait(20);
      if (up) a.fill([16 + far, 0, 16], [16 + far, up - 1, 16], 'stone');
      place(a, [16 + far, up, 16], block);
      it.removeEffect('minecraft:slowness');
      a.note('placed');
      await a.wait(235);
    },
  };
for (const [mob, block] of [['hoglin', 'warped_fungus'], ['piglin', 'soul_torch']])
  scenarios[`${mob} chasing past ${block}`] = {
    ...NIGHT, repeat: 3, ticks: 500, size: [32, 8, 32], each: alive,
    run: async (a) => {
      sturdy(a.player([26, 0, 16]));
      if (mob === 'hoglin') hoglin(a, [16, 0, 16], { label: 'mob' }); else piglin(a, [16, 0, 16], { label: 'mob' });
      await a.wait(30);
      place(a, [20, 0, 20], block);
      a.note('placed');
      await a.wait(465);
    },
  };
for (const [enemy, far] of [['zombie_pigman', 3], ['zombie_pigman', 5], ['zombie_pigman', 6], ['zombie_pigman', 7], ['zoglin', 5]])
  for (const armed of [false, true])
    scenarios[`piglin meets ${enemy} ${far}${armed ? ' hunting' : ''}`] = {
      ...NIGHT, repeat: 2, ticks: 260, size: [32, 8, 32], each: alive,
      run: async (a) => {
        const pig = piglin(a, [16, 0, 16], { rested: armed }); still(pig);
        // The player stands beside the way out, so that hunting it is not fleeing.
        if (armed) sturdy(a.player([16, 0, 8]));
        await a.wait(40);
        const foe = a.spawn(enemy, [16 + far, 0, 16], { label: 'foe', spawnEvent: enemy === 'zoglin' ? 'minecraft:as_adult' : 'spawn_adult' });
        still(foe); pig.removeEffect('minecraft:slowness');
        a.note('foe');
        await a.wait(215);
      },
    };
// From how far each kind is fled: the foe stands still, the mob faces it or turns its back.
for (const [mob, foe] of [['piglin', 'zombie_pigman'], ['piglin', 'zoglin'], ['hoglin', 'piglin']])
  for (const [way, turn] of [['toward', -90], ['aside', 0], ['away', 90]]) for (const far of [3, 3.5, 4.5, 5.5, 6.5, 7.5, 9.5, 10.5])
    scenarios[`sees ${mob} ${foe} ${way} ${far}`] = {
      ...NIGHT, ticks: 60, size: [32, 8, 16],
      run: async (a) => {
        const it = mob === 'piglin' ? piglin(a, [12, 0, 8], { label: 'mob', rested: false }) : hoglin(a, [12, 0, 8], { label: 'mob' });
        still(it);
        await a.wait(10);
        const make = (z) => {
          const other = foe === 'piglin' ? piglin(a, [12, 0, z], { label: 'foe' }) : a.spawn(foe, [12, 0, z], { label: 'foe', spawnEvent: foe === 'zoglin' ? 'minecraft:as_adult' : 'spawn_adult' });
          still(other); other.teleport(a.at([12.5 + far, 0, z + 0.5])); return other;
        };
        make(8); if (foe === 'piglin') make(9);
        await a.wait(foe === 'piglin' ? 12 : 2);
        it.teleport(a.at([12.5, 0, 8.5]), { rotation: { x: 0, y: turn } });
        it.removeEffect('minecraft:slowness'); a.note('free');
        await a.wait(30);
      },
    };
// The same of mobs from elsewhere, whose definitions say 6, 6, 8, 6 and 8: is it a rule of the goal?
for (const [mob, foe] of [['creeper', 'cat'], ['skeleton', 'wolf'], ['villager_v2', 'zombie'], ['spider', 'armadillo'], ['wandering_trader', 'zombie']])
  for (const far of [2.5, 3.5, 3.9, 4.5, 5.5, 7.5])
    scenarios[`others ${mob} ${foe} ${far}`] = {
      ...NIGHT, repeat: 2, ticks: 100, size: [32, 8, 16],
      run: async (a) => {
        const it = a.spawn(mob, [12, 0, 8], { label: 'mob' }); still(it);
        await a.wait(10);
        const other = a.spawn(foe, [12, 0, 11], { label: 'foe' }); still(other); other.teleport(a.at([12.5 + far, 0, 8.5]));
        await a.wait(2);
        it.removeEffect('minecraft:slowness'); a.note('free');
        await a.wait(70);
      },
    };
// A wooden door in a wall between hunter and player; in `gone` the player leaves once it stands open.
for (const mob of ['piglin', 'piglin_brute', 'zombie_pigman'])
  for (const way of ['through', 'gone'])
    scenarios[`door ${mob} ${way}`] = {
      ...NIGHT, repeat: 3, ticks: 400, size: [16, 5, 9], blocks: [[8, 0, 4], [8, 1, 4]], each: alive,
      build: (a) => { a.fill([8, 0, 0], [8, 4, 8], 'stone'); a.set([8, 0, 4], 'wooden_door', { upper_block_bit: false, 'minecraft:cardinal_direction': 'south' }); a.set([8, 1, 4], 'wooden_door', { upper_block_bit: true, 'minecraft:cardinal_direction': 'south' }); a.set([8, 1, 3], 'glass'); a.set([8, 1, 5], 'glass'); },
      run: async (a) => {
        const player = sturdy(a.player([13, 0, 4]));
        const it = mob === 'piglin' ? piglin(a, [2, 0, 4], { label: 'mob' }) : a.spawn(mob, [2, 0, 4], { label: 'mob' });
        await a.wait(2);
        it.applyDamage(1, { cause: 'entityAttack', damagingEntity: player });
        if (way === 'gone') {
          await a.until(() => a.block([8, 0, 4]).permutation.getState('open_bit'), 300);
          a.note('gone'); player.setGameMode('Creative');
        }
        await a.wait(1);
        await a.until(() => a.t >= 398, 400);
      },
    };
// Gold: thrown down, or handed over by a player `far` away (0: nobody there).
for (const far of [0, 3, 8, 9, 10, 11, 12, 14, 20])
  scenarios[`barter thrown player ${far}`] = {
    ...NIGHT, repeat: 5, ticks: 330, size: [32, 8, 9], each: alive,
    run: async (a) => {
      const pig = piglin(a, [6, 0, 4], { rested: false }); still(pig);
      if (far) { const player = a.player([6 + far, 0, 4]); a.wear(player, 'Head', 'golden_helmet'); }
      await a.wait(10);
      a.note('gold'); a.dimension.spawnItem(a.item('gold_ingot'), a.middle([6, 0, 4]));
      await a.wait(300);
    },
  };
for (const side of [[0, 3], [3, 0], [0, -3]])
  scenarios[`barter handed ${side}`] = {
    ...NIGHT, repeat: 4, ticks: 230, size: [16, 8, 9], each: alive,
    run: async (a) => {
      const pig = piglin(a, [6, 0, 4], { rested: false }); still(pig);
      const player = a.player([6 + side[0], 0, 4 + side[1]]); a.wear(player, 'Head', 'golden_helmet');
      a.hold(player, 'gold_ingot'); await a.wait(5);
      player.lookAtEntity(pig); a.note('gold', player.interactWithEntity(pig));
      await a.wait(220);
    },
  };
scenarios['barter two players'] = {
  ...NIGHT, repeat: 4, ticks: 230, size: [16, 8, 9], each: alive,
  run: async (a) => {
    const pig = piglin(a, [6, 0, 4], { rested: false }); still(pig);
    const giver = a.player([10, 0, 4], { label: 'giver' }); const other = a.player([6, 0, 2], { label: 'nearer' });
    for (const p of [giver, other]) a.wear(p, 'Head', 'golden_helmet');
    a.hold(giver, 'gold_ingot'); await a.wait(5);
    giver.lookAtEntity(pig); a.note('gold', giver.interactWithEntity(pig));
    await a.wait(220);
  },
};
// Anger: who joins, by whether they rest from an earlier fight.
for (const rested of [true, false])
  for (const mob of ['piglin', 'hoglin', 'piglin_brute', 'zombie_pigman'])
    scenarios[`anger ${mob} ${rested ? 'rested' : 'resting'}`] = {
      ...NIGHT, repeat: 2, ticks: 300, size: [32, 8, 9], each: alive,
      run: async (a) => {
        const make = (at, label) => {
          const it = mob === 'piglin' ? piglin(a, at, { label, rested }) : a.spawn(mob, at, { label, ...(mob === 'hoglin' || mob === 'zombie_pigman' ? { spawnEvent: 'spawn_adult' } : {}) });
          if (mob === 'hoglin' && !rested) it.triggerEvent('escaped_event');
          still(it); return it;
        };
        const hit = make([4, 0, 4], 'hit'); make([8, 0, 2], 'near'); make([17, 0, 4], 'far'); make([26, 0, 4], 'beyond');
        const player = a.player([1, 0, 4], { mode: 'Survival' });
        a.wear(player, 'Head', 'golden_helmet'); sturdy(player);
        await a.wait(20);
        a.note('hit'); player.attackEntity(hit);
        await a.wait(270);
      },
    };
// How long the rest after a spawn or a flight is.
scenarios['rest'] = {
  ...NIGHT, repeat: 3, ticks: 2450, size: [16, 5, 16], each: alive,
  run: async (a) => { for (let i = 0; i < 30; i++) still(piglin(a, [1 + (i % 7) * 2, 0, 1 + Math.floor(i / 7) * 2], { rested: false })); await a.wait(2440); },
};
scenarios['rest hoglins'] = {
  ...NIGHT, repeat: 3, ticks: 340, size: [16, 5, 16],
  run: async (a) => { for (let i = 0; i < 20; i++) { const h = hoglin(a, [1 + (i % 5) * 3, 0, 1 + Math.floor(i / 5) * 3]); still(h); h.triggerEvent('escaped_event'); } await a.wait(330); },
};
// They turn after 300 ticks; what stays of one that was persistent and of one that was not.
for (const mob of PIG)
  for (const persistent of [true, false])
    scenarios[`turns ${mob} ${persistent ? 'persistent' : 'plain'}`] = {
      ...NIGHT, ticks: 420, repeat: 2, size: [16, 6, 16],
      run: async (a) => {
        const player = a.player([14, 0, 14], { mode: 'Creative' });
        a.spawn(mob, [4, 0, 4], { label: 'adult', initialPersistence: persistent, ...(mob === 'piglin_brute' ? {} : { spawnEvent: 'spawn_adult' }) });
        if (mob !== 'piglin_brute') a.spawn(mob, [8, 0, 4], { label: 'baby', initialPersistence: persistent, spawnEvent: 'spawn_baby' });
        await a.wait(340);
        a.note('player leaves');
        player.disconnect(); a.players.length = 0;
        await a.wait(70);
      },
    };
// Somebody far off (128 blocks and more): with nobody in the world at all BDS takes no mob away. Play it with
// `turns`.
scenarios['turns watcher'] = {
  ...NIGHT, ticks: 420, size: [16, 6, 16],
  run: async (a) => { a.player([8, 0, 8], { mode: 'Creative' }).teleport(a.at([8, 0, 500])); await a.wait(415); },
};
// What a mob that nothing keeps does without players near: the control for the rows above.
scenarios['turns control'] = {
  ...NIGHT, ticks: 200, repeat: 2, size: [16, 6, 16],
  run: async (a) => {
    const player = a.player([14, 0, 14], { mode: 'Creative' });
    for (const [mob, x] of [['zombie_pigman', 3], ['piglin', 6], ['zoglin', 9]]) { a.spawn(mob, [x, 0, 4], { label: `plain ${mob}`, initialPersistence: false }); a.spawn(mob, [x, 0, 9], { label: `kept ${mob}` }); }
    await a.wait(60); a.note('player leaves'); player.disconnect(); a.players.length = 0;
    await a.wait(130);
  },
};
scenarios['brute goes home'] = {
  ...NIGHT, repeat: 5, ticks: 1000, size: [48, 5, 9], each: alive,
  run: async (a) => { const b = a.spawn('piglin_brute', [4, 0, 4], { label: 'brute' }); await a.wait(5); b.teleport(a.middle([42, 0, 4])); a.note('away'); await a.wait(990); },
};
scenarios['brute walled off'] = {
  ...NIGHT, repeat: 3, ticks: 900, size: [48, 5, 9], each: alive, build: (a) => a.fill([30, 0, 0], [30, 5, 8], 'stone'),
  run: async (a) => { const b = a.spawn('piglin_brute', [4, 0, 4], { label: 'brute' }); await a.wait(5); b.teleport(a.middle([42, 0, 4])); a.note('away'); await a.wait(890); },
};
export { scenarios };
