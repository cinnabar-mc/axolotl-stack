// Blaze, ghast and their fireballs. Played with tools/bds-gametest/harness.py; results in
// docs/research/nether-mobs-bds-1.26.71.md.
const NIGHT = { time: 18000 };
const sturdy = (player) => player.addEffect('minecraft:regeneration', 20000, { amplifier: 255, showParticles: false });
const roof = (a, y = a.size[1]) => a.fill([0, y, 0], [a.size[0] - 1, y, a.size[2] - 1], 'barrier');
const scenarios = {};

// Where a blaze flies for a target `far` away and `up` over (or under) its own floor.
for (const far of [5, 15, 30])
  for (const [where, up] of [['level', 0], ['above', 8], ['below', -8]])
    scenarios[`blaze hover ${far} ${where}`] = {
      ...NIGHT, repeat: 2, ticks: 700, size: [40, 24, 16],
      build: (a) => {
        if (up > 0) a.fill([2 + far, up - 1, 7], [2 + far, up - 1, 9], 'barrier');
        if (up < 0) a.fill([0, 7, 0], [4, 7, 15], 'barrier');
      },
      run: async (a) => {
        const player = a.player([2 + far, Math.max(up, 0), 8]);
        sturdy(player);
        a.spawn('blaze', [2, up < 0 ? 8 : 0, 8], { label: 'blaze' });
        await a.wait(699);
      },
    };
// Nobody to look at: how it falls.
scenarios['blaze fall alone'] = {
  ...NIGHT, repeat: 3, ticks: 200,
  run: async (a) => { a.spawn('blaze', [8, 18, 8], { label: 'blaze' }); await a.wait(199); },
};
// Beside its target.
scenarios['blaze melee'] = {
  ...NIGHT, repeat: 6, ticks: 600, size: [5, 8, 5],
  run: async (a) => {
    sturdy(a.player([1, 0, 2]));
    a.spawn('blaze', [3, 0, 2], { label: 'blaze' });
    await a.wait(599);
  },
};
// What makes on_hurt fire: a hit without damage, a player's, a cow's, `damage`.
scenarios['blaze hurt'] = {
  ...NIGHT, repeat: 2, ticks: 260,
  run: async (a) => {
    const player = a.player([2, 0, 8], { mode: 'Creative' });
    const blaze = a.spawn('blaze', [8, 0, 8], { label: 'blaze' });
    const from = (name, owner) => {
      const thrown = a.dimension.spawnEntity(`minecraft:${name}`, { ...blaze.location, x: blaze.location.x - 1.5, y: blaze.location.y + 1 });
      const p = thrown.getComponent('minecraft:projectile');
      if (owner) p.owner = owner;
      p.shoot({ x: 1, y: 0, z: 0 });
    };
    for (const [what, act] of [
      ['egg of player', () => from('egg', player)], ['egg of nobody', () => from('egg')],
      ['snowball of player', () => from('snowball', player)], ['snowball of nobody', () => from('snowball')],
      ['damage 0', () => a.run(`damage @e[type=blaze,x=${a.at([0, 0, 0]).x},y=-60,z=${a.at([0, 0, 0]).z},dx=16,dy=9,dz=16] 0`, false)],
      ['applyDamage 1', () => blaze.applyDamage(1)],
      ['fist', () => player.attackEntity(blaze)],
    ]) { a.note(what); act(); await a.wait(30); }
  },
};
// The same from mobs, and with what a player really throws and shoots.
scenarios['blaze hurt by'] = {
  ...NIGHT, repeat: 2, ticks: 420,
  run: async (a) => {
    const player = a.player([2, 0, 8], { mode: 'Survival' });
    player.addEffect('minecraft:resistance', 20000, { amplifier: 255 });
    const blaze = a.spawn('blaze', [6, 0, 8], { label: 'blaze', spawnEvent: 'nether:none' });
    blaze.addEffect('minecraft:regeneration', 20000, { amplifier: 5 });
    const golem = a.spawn('iron_golem', [14, 0, 14], { label: 'golem' });
    golem.addEffect('minecraft:slowness', 20000, { amplifier: 255 });
    const shot = (name, owner) => {
      const thrown = a.dimension.spawnEntity(`minecraft:${name}`, { ...blaze.location, x: blaze.location.x - 1.5, y: blaze.location.y + 1 });
      const p = thrown.getComponent('minecraft:projectile'); p.owner = owner; p.shoot({ x: 1, y: 0, z: 0 });
    };
    for (const [what, act] of [
      ['arrow of golem', () => shot('arrow', golem)], ['arrow of player', () => shot('arrow', player)],
      ['snowball thrown', () => { a.hold(player, a.item('snowball', 4)); player.lookAtLocation({ ...blaze.location, y: blaze.location.y + 1.5 }); player.useItemInSlot(0); }],
      ['damage by golem', () => blaze.applyDamage(1, { cause: 'entityAttack', damagingEntity: golem })],
      ['damage by player', () => blaze.applyDamage(1, { cause: 'entityAttack', damagingEntity: player })],
      ['magic', () => blaze.applyDamage(1, { cause: 'magic' })], ['fall', () => blaze.applyDamage(1, { cause: 'fall' })],
      ['fist', () => player.attackEntity(blaze)],
      ['golem hits', () => { golem.removeEffect('minecraft:slowness'); golem.teleport({ ...blaze.location, x: blaze.location.x + 1.5 }); }],
    ]) { a.note(what); act(); await a.wait(40); }
  },
};
scenarios['blaze in water'] = {
  ...NIGHT, ticks: 120, size: [5, 8, 5],
  build: (a) => a.fill([0, 0, 0], [4, 0, 4], 'water'),
  run: async (a) => { a.spawn('blaze', [2, 0, 2], { label: 'blaze' }); await a.wait(119); },
};

scenarios['ghast alone'] = {
  ...NIGHT, repeat: 3, ticks: 1200, size: [40, 24, 40], build: (a) => roof(a),
  run: async (a) => { a.spawn('ghast', [20, 10, 20], { label: 'ghast' }); await a.wait(1199); },
};
// Pillars leave ways a point can be seen through but the box does not fit.
scenarios['ghast among pillars'] = {
  ...NIGHT, repeat: 2, ticks: 1200, size: [40, 24, 40],
  build: (a) => { roof(a); for (let x = 7; x < 40; x += 13) for (let z = 7; z < 40; z += 13) if (x !== 20 || z !== 20) a.fill([x, 0, z], [x, 23, z], 'stone'); },
  run: async (a) => { a.spawn('ghast', [18, 10, 17], { label: 'ghast' }); await a.wait(1199); },
};
scenarios['ghast shoots'] = {
  ...NIGHT, repeat: 3, ticks: 500, size: [40, 24, 16], build: (a) => roof(a),
  run: async (a) => {
    sturdy(a.player([4, 0, 8]));
    a.spawn('ghast', [28, 8, 8], { label: 'ghast' });
    await a.wait(499);
  },
};
scenarios['ghast in water'] = {
  ...NIGHT, ticks: 700, size: [8, 14, 8], build: (a) => a.fill([0, 0, 0], [7, 12, 7], 'water'),
  run: async (a) => { a.fill([0, 13, 0], [7, 13, 7], 'barrier'); a.spawn('ghast', [4, 1, 4], { label: 'ghast' }); await a.wait(699); },
};
scenarios['golem ghast blaze'] = {
  ...NIGHT, repeat: 3, ticks: 200,
  run: async (a) => {
    a.spawn('iron_golem', [2, 0, 8], { label: 'golem' });
    a.spawn('ghast', [8, 0, 8], { label: 'ghast' });
    await a.wait(100);
    a.spawn('blaze', [13, 0, 13], { label: 'blaze' });
    await a.wait(99);
  },
};

// BDS lets no script summon a fireball: a ghast (or a blaze) shoots one at a player, and that one is taken
// where the scenario wants it and sent off again.
const shoot = (a, name, from, velocity, owner) => {
  const ball = a.dimension.spawnEntity(`minecraft:${name}`, a.at(from));
  a.label(ball, name);
  const p = ball.getComponent('minecraft:projectile');
  if (owner) p.owner = owner;
  p.shoot(velocity);
  return ball;
};
const borrow = async (a, name) => {
  const bait = a.player([1, 0, a.size[2] - 2], { label: 'bait' });
  const shooter = a.spawn(name === 'fireball' ? 'ghast' : 'blaze', [a.size[0] - 6, 1, a.size[2] - 5], { label: 'shooter' });
  let ball;
  await a.until(() => ([ball] = a.dimension.getEntities({ type: `minecraft:${name}`, location: a.at([0, 0, 0]), volume: { x: a.size[0], y: 24, z: a.size[2] } })).length, 300);
  a.label(ball, 'ball');
  bait.disconnect();
  a.players.splice(a.players.indexOf(bait), 1);
  return { ball, shooter };
};
const resend = (a, ball, from, velocity, owner) => {
  ball.teleport(a.at(from));
  const p = ball.getComponent('minecraft:projectile');
  if (owner !== undefined) p.owner = owner;
  p.shoot(velocity);
  a.note('resent', from);
};
const BALLS = ['fireball', 'small_fireball'];
for (const name of BALLS) {
  for (const [way, yaw, pitch] of [['back', -90, 0], ['side', -45, 0], ['up', -90, -40], ['across', 0, -10]])
    scenarios[`${name} hit ${way}`] = {
      ...NIGHT, repeat: 2, size: [32, 16, 32],
      run: async (a) => {
        const { ball, shooter } = await borrow(a, name);
        const player = a.player([4, 0, 8]);
        const turn = (yaw * Math.PI) / 180, tilt = (pitch * Math.PI) / 180;
        const look = { x: -Math.sin(turn) * Math.cos(tilt), y: -Math.sin(tilt), z: Math.cos(turn) * Math.cos(tilt) };
        const aim = () => { const eye = player.getHeadLocation(); player.lookAtLocation({ x: eye.x + look.x * 50, y: eye.y + look.y * 50, z: eye.z + look.z * 50 }); };
        resend(a, ball, [15, 9, 8.5], { x: 0, y: 0, z: 0 }, shooter);
        aim();
        await a.wait(5);
        aim();
        resend(a, ball, [12, 1.2, 8.5], { x: -0.8, y: 0, z: 0 });
        await a.until(() => !ball.isValid || ball.location.x - player.location.x < 3, 40);
        a.note('view', player.getViewDirection());
        a.note('hit', player.attackEntity(ball));
        await a.wait(1);
        a.note('owner', ball.isValid ? a.labels.get(ball.getComponent('minecraft:projectile').owner?.id) ?? 'none' : 'gone');
        await a.wait(10);
      },
    };
  for (const hit of ['arrow', 'snowball', 'egg'])
    scenarios[`${name} met by ${hit}`] = {
      ...NIGHT, repeat: 2, size: [32, 16, 32],
      run: async (a) => {
        const { ball, shooter } = await borrow(a, name);
        const player = a.player([1, 0, 1]);
        await a.wait(2);
        resend(a, ball, [15, 3.2, 8.5], { x: -0.1, y: 0, z: 0 }, shooter);
        shoot(a, hit, [12.5, 3.35, 8.5], { x: 1.2, y: 0.02, z: 0 }, player);
        await a.wait(20);
        a.note('owner', ball.isValid ? a.labels.get(ball.getComponent('minecraft:projectile').owner?.id) ?? 'none' : 'gone');
      },
    };
  // Who the ball belongs to, and whom it meets.
  for (const owner of ['player', 'shooter', 'nobody'])
    for (const victim of name === 'fireball' ? ['ghast', 'cow', 'happy_ghast', 'iron_golem'] : ['cow', 'ghast'])
      scenarios[`${name} of ${owner} on ${victim}`] = {
        ...NIGHT, size: [32, 16, 32],
        run: async (a) => {
          const { ball, shooter } = await borrow(a, name);
          const player = a.player([1, 0, 1]);
          const other = a.spawn(victim, [18, 0, 5], { label: 'victim' });
          await a.wait(2);
          resend(a, ball, [12, 0.6, 5.5], { x: 0.8, y: 0, z: 0 }, { player, shooter, nobody: null }[owner]);
          await a.wait(25);
          a.note('victim', other.isValid);
        },
      };
  // Somebody beside its way: does he push it?
  scenarios[`${name} passes a cow`] = {
    ...NIGHT, size: [32, 16, 32],
    run: async (a) => {
      const { ball, shooter } = await borrow(a, name);
      a.spawn('ghast', [12, 0, 6], { label: 'beside' });
      await a.wait(2);
      // The box of the ghast begins 0.1 beside that of the ball, then they overlap by nothing.
      resend(a, ball, [6, 1.2, 6.5 + 2.01 + (name === 'fireball' ? 0.6 : 0.26)], { x: 0.4, y: 0, z: 0 }, shooter);
      await a.wait(40);
    },
  };
}
// A real shot, hit back by the player onto the ghast that shot it.
scenarios['ghast gets its own'] = {
  ...NIGHT, repeat: 6, ticks: 300, size: [40, 16, 16], build: (a) => roof(a),
  run: async (a) => {
    const player = a.player([4, 0, 8]);
    sturdy(player);
    const ghast = a.spawn('ghast', [20, 1, 8], { label: 'ghast' });
    for (let i = 0; i < 290 && ghast.isValid; i++) {
      const [ball] = a.dimension.getEntities({ type: 'minecraft:fireball', location: player.location, maxDistance: 5 });
      player.lookAtLocation({ x: ghast.location.x, y: ghast.location.y + 2, z: ghast.location.z });
      if (ball && !ball.hit) { a.note('hit', player.attackEntity(ball)); await a.wait(12); }
      await a.wait(1);
    }
  },
};
// The height a blaze draws: a target high up, so that neither floor nor ceiling cuts the way short. Without
// `mode_switcher` it has no attack and only hovers. A cow and a ghast as targets show what is measured from where.
for (const target of ['cow', 'ghast', 'chicken'])
  scenarios[`blaze heights over ${target}`] = {
    ...NIGHT, repeat: target === 'cow' ? 33 : 7, ticks: 1200, size: [16, 60, 16],
    build: (a) => a.fill([2, 29, 6], [6, 29, 10], 'barrier'),
    run: async (a) => {
      for (const y of [30, 33]) for (const [low, high] of [[[1, y, 5], [1, y, 11]], [[7, y, 5], [7, y, 11]], [[2, y, 5], [6, y, 5]], [[2, y, 11], [6, y, 11]]]) a.fill(low, high, 'glass');
      const other = a.spawn(target, [4, 30, 8], { label: 'target' });
      other.addEffect('minecraft:slowness', 20000, { amplifier: 255, showParticles: false });
      const blaze = a.spawn('blaze', [12, 30, 8], { label: 'blaze', spawnEvent: 'nether:none' });
      await a.wait(2);
      blaze.applyDamage(1, { cause: 'entityAttack', damagingEntity: other });
      await a.wait(1190);
    },
  };
scenarios['ghast halls'] = {
  ...NIGHT, repeat: 12, ticks: 1200, size: [48, 38, 48],
  run: async (a) => { a.fill([0, 38, 0], [47, 38, 47], 'barrier'); a.spawn('ghast', [24, 18, 24], { label: 'ghast' }); await a.wait(1199); },
};
for (const block of ['stone', 'ice', 'glass', 'farmland', 'soul_sand', 'grass_path', 'sand'])
  scenarios[`ghast inside ${block}`] = {
    ...NIGHT, ticks: 330, size: [16, 12, 16],
    run: async (a) => {
      const ghast = a.spawn('ghast', [8, 3, 8], { label: 'ghast' });
      await a.wait(2);
      a.fill([0, 0, 0], [15, 11, 15], block);
      await a.wait(320);
    },
  };
// The same, and late in every hundred ticks the target goes up and down slower than the blaze follows: how far it
// has to come back before the blaze turns is the width of the band the blaze is content with.
scenarios['blaze follows'] = {
  ...NIGHT, repeat: 10, ticks: 800, size: [16, 60, 16],
  build: (a) => a.fill([3, 29, 7], [5, 29, 9], 'barrier'),
  run: async (a) => {
    const other = a.spawn('cow', [4, 30, 8], { label: 'target' });
    const blaze = a.spawn('blaze', [12, 30, 8], { label: 'blaze', spawnEvent: 'nether:none' });
    await a.wait(2);
    blaze.applyDamage(1, { cause: 'entityAttack', damagingEntity: other });
    for (let i = 0; i < 790; i++) {
      const into = a.t % 100, up = into < 50 ? 0 : into < 70 ? (into - 50) * 0.03 : into < 95 ? 0.6 - (into - 70) * 0.03 : 0;
      other.teleport(a.at([4.5, 31 + up, 8.5]));
      await a.wait(1);
    }
  },
};
// Snowballs and eggs as a player throws them. (Sent off by a script as in `blaze hurt` they are put down to
// themselves and not to their owner, and tell nothing of a throw.)
for (const mob of ['blaze', 'pillager'])
  for (const thrown of ['snowball', 'egg'])
    for (const mode of ['Survival', 'Creative'])
      scenarios[`${mob} pelted ${thrown} ${mode}`] = {
        ...NIGHT, repeat: 2, ticks: 130, size: [16, 8, 9],
        run: async (a) => {
          const player = a.player([3, 0, 4], { mode });
          player.addEffect('minecraft:resistance', 20000, { amplifier: 255 });
          const it = a.spawn(mob, [6, 0, 4], { label: 'mob', spawnEvent: mob === 'blaze' ? 'nether:none' : 'minecraft:spawn_as_patrol_follower' });
          it.addEffect('minecraft:slowness', 20000, { amplifier: 255 });
          a.hold(player, a.item(thrown, 16)); await a.wait(5);
          for (let n = 0; n < 3; n++) {
            player.lookAtLocation({ x: it.location.x, y: it.location.y + 1.3, z: it.location.z }); await a.wait(2);
            a.note('throws', player.useItemInSlot(0)); await a.wait(30);
          }
        },
      };
// The same at a ball that hangs in the air before the player, or comes at him.
for (const name of BALLS)
  for (const thrown of ['snowball', 'egg'])
    for (const speed of [0, 0.2])
      scenarios[`${name} pelted by ${thrown} at ${speed}`] = {
        ...NIGHT, repeat: 2, size: [32, 16, 32],
        run: async (a) => {
          const { ball, shooter } = await borrow(a, name);
          const player = a.player([4, 0, 8]); a.hold(player, a.item(thrown, 16));
          await a.wait(3);
          resend(a, ball, [speed ? 11 : 8, 1.2, 8.5], { x: -speed, y: 0, z: 0 }, shooter);
          player.lookAtLocation(a.at([9, name === 'fireball' ? 1.75 : 1.5, 8.5])); await a.wait(2);
          a.note('view', player.getViewDirection()); a.note('throws', player.useItemInSlot(0));
          await a.wait(12);
          a.note('owner', ball.isValid ? a.labels.get(ball.getComponent('minecraft:projectile').owner?.id) ?? 'none' : 'gone');
        },
      };
export { scenarios };
