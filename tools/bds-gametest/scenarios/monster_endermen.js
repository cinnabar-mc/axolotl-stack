// The enderman: how far it keeps a target, where a chase teleports it, whose stare counts, how often it teleports
// under which roof and light, and what it does with the block it carries.
const night = 18000;
const rules = { naturalRegeneration: false };
const eye = (mob) => ({ x: mob.location.x, y: mob.location.y + 2.55, z: mob.location.z });

const provoked = async (a, player, at) => {
  const mob = a.spawn('enderman', at, { label: 'enderman' });
  await a.wait(1);
  for (let i = 0; i < 20 && !mob.target; i++) {
    player.attackEntity(mob);
    await a.wait(2);
  }
  a.note('provoked', !!mob.target);
  return mob;
};

// The mob goes back to the middle after each teleport, so that every attempt starts at one place.
const counted = ({ time = night, light, roof, seconds = 60, weather }) => ({
  time, rules, ticks: seconds * 20, size: [16, 12, 16],
  build: (a) => {
    if (light !== undefined) a.fill([0, 0, 0], [15, 0, 15], `light_block_${light}`);
    if (roof) a.fill([0, 5, 0], [15, 5, 15], roof);
  },
  run: async (a) => {
    if (weather) a.run(`weather ${weather} 1000000`, false);
    a.home = a.middle([8, 0, 8]);
    a.mob = a.spawn('enderman', [8, 0, 8], { label: 'enderman' });
    a.note('light', a.block([8, 0, 8]).getLightLevel?.() ?? null);
    a.note('sky', a.block([8, 0, 8]).getSkyLightLevel?.() ?? null);
  },
  each: (a) => {
    const { mob, home } = a;
    if (!mob?.isValid) return;
    const { x, y, z } = mob.location;
    if (a.before && Math.hypot(x - a.before.x, z - a.before.z) > 1.5 || Math.abs(y - home.y) > 1) {
      a.note('teleported', a.local(mob.location));
      mob.teleport(home);
      a.before = home;
    } else a.before = mob.location;
  },
});

const roofs = { none: undefined, glass: 'glass', leaves: 'oak_leaves', slab: 'smooth_stone_slab', stone: 'stone' };

export const scenarios = {
  // Read from the mob itself: it may teleport out of its arena.
  ...Object.fromEntries([30, 40, 50, 60, 63, 65, 70].map((far) => [`keeps a target ${far} away`, {
    time: night, rules, repeat: 5, size: [90, 6, 8],
    run: async (a) => {
      const player = a.player([4, 0, 4]);
      player.addEffect('resistance', 20000, { amplifier: 10, showParticles: false });
      const mob = await provoked(a, player, [2, 0, 4]);
      const from = mob.location;
      player.teleport({ x: from.x + far, y: from.y, z: from.z });
      for (let i = 0; i < 12 && mob.isValid; i++) {
        const { x, y, z } = mob.location;
        const at = player.location;
        a.note('apart', [Math.round(Math.hypot(x - at.x, y - at.y, z - at.z) * 100) / 100, !!mob.target]);
        await a.wait(1);
      }
    },
  }])),
  // Too slow to walk, so that each tick is one roll from one place. A target high up lifts the aim off the
  // ground, where it cannot fail.
  ...Object.fromEntries([[20, 0], [33, 0], [47, 0], [33, 15], [33, 33]].map(([far, up]) => [`held ${far} from one ${up} up`, {
    time: night, rules, ticks: 1000, repeat: 4, size: [64, 38, 16],
    build: (a) => up && a.fill([11 + far, up - 1, 7], [13 + far, up - 1, 9], 'stone'),
    run: async (a) => {
      const player = a.player([4, 0, 8]);
      player.addEffect('resistance', 20000, { amplifier: 10, showParticles: false });
      const mob = await provoked(a, player, [6, 0, 8]);
      mob.addEffect('slowness', 20000, { amplifier: 250, showParticles: false });
      const home = a.middle([12, 0, 8]);
      player.teleport(a.middle([12 + far, up, 8]));
      mob.teleport(home);
      await a.wait(2);
      a.note('held');
      while (mob.isValid && a.t < 990) {
        const { x, y, z } = mob.location;
        if (Math.hypot(x - home.x, z - home.z) > 1) {
          a.note('teleported', [...a.local(mob.location), !!mob.target]);
          mob.teleport(home);
        }
        await a.wait(1);
      }
      a.note('target', !!mob.target);
    },
  }])),
  'chases from 45': {
    time: night, rules, repeat: 6, size: [64, 14, 16],
    run: async (a) => {
      const player = a.player([4, 0, 8]);
      player.addEffect('resistance', 20000, { amplifier: 10, showParticles: false });
      const mob = await provoked(a, player, [6, 0, 8]);
      player.teleport(a.middle([60, 0, 8]));
      for (let i = 0; i < 25; i++) {
        mob.teleport(a.middle([12, 0, 8]));
        a.note('from');
        const from = mob.location;
        await a.until(() => !mob.isValid || Math.hypot(mob.location.x - from.x, mob.location.z - from.z) > 6, 40);
        await a.wait(1);
        if (!mob.isValid) break;
      }
    },
  },
  // Who looks: the near one, the far one, both, none.
  ...Object.fromEntries([['far', false, true], ['near', true, false], ['both', true, true], ['none', false, false]].map(([name, near, far]) => [`stared at by ${name}`, {
    time: night, rules, repeat: 6, ticks: 120, size: [16, 6, 16],
    run: async (a) => {
      a.mob = a.spawn('enderman', [8, 0, 3], { label: 'enderman' });
      a.lookers = [[a.player([8, 0, 7], { label: 'near' }), near], [a.player([11, 0, 13], { label: 'far' }), far]];
    },
    each: (a) => {
      if (!a.mob?.isValid) return;
      for (const [player, looks] of a.lookers ?? []) {
        const at = eye(a.mob);
        const { x, y, z } = player.location;
        player.lookAtLocation(looks ? at : { x: 2 * x - at.x, y: y + 1, z: 2 * z - at.z + 2 });
      }
    },
  }])),
  ...Object.fromEntries(Object.entries(roofs).flatMap(([name, roof]) => [
    [`noon under ${name}`, { ...counted({ time: 6000, roof }), repeat: 4 }],
  ])),
  ...Object.fromEntries([0, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15].map((light) => [`night in light ${light}`, { ...counted({ light }), repeat: light > 11 ? 6 : 3 }])),
  ...Object.fromEntries([['cactus', 'stone'], ['cactus', 'sand'], ['dandelion', 'stone'], ['dandelion', 'grass_block'], ['grass_block', 'stone'], ['grass_block', 'smooth_stone_slab'],
    ['grass_block', 'glass'], ['grass_block', 'oak_leaves'], ['grass_block', 'water']].map(([carried, floor]) => [`${carried} over ${floor}`, {
    time: night, rules, ticks: 2400, repeat: 6, size: [16, 6, 16], blocks: [[0, 0, 0], [15, 2, 15]],
    // A roof keeps them from leaving over the walls.
    build: (a) => {
      a.fill([0, -1, 0], [15, -1, 15], floor === 'water' ? 'glass' : floor);
      a.fill([0, 4, 0], [15, 4, 15], 'stone');
    },
    run: async (a) => {
      a.mobs = [];
      for (let i = 0; i < 12; i++) {
        const mob = a.spawn('enderman', [2 + 4 * (i % 4), 0, 3 + 4 * Math.floor(i / 4)]);
        a.wear(mob, 'Mainhand', carried);
        a.mobs.push(mob);
      }
    },
    each: (a) => {
      for (const mob of a.mobs ?? []) {
        if (!mob.isValid) continue;
        const { x, y, z } = mob.location;
        const [lx, ly, lz] = a.local({ x, y, z });
        if (lx < 0 || lz < 0 || lx > 16 || lz > 16 || ly > 2.5) mob.teleport(a.middle([8, 0, 8]));
        if (a.t % 40 === 20 && !mob.runCommand(`testfor @s[hasitem={item=${carried},location=slot.weapon.mainhand}]`).successCount)
          a.wear(mob, 'Mainhand', carried);
      }
    },
  }]).filter(([name]) => !name.endsWith('water'))),
};
