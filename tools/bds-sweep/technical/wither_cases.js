// What each set of the `wither_half` group plays, a wither a cell (the runner reads how many off these lines):
// blocks: 5
// half: 6
// targets: 10
// harms: 7
// ends: 8
// places: 9
// pads: 10
// backs: 6
// roses: 4
// crowds: 8
// dashes: 8
// slams: 10
import { world } from '@minecraft/server';

const attempt = (read) => { try { return read(); } catch (error) { return `! ${String(error).slice(0, 80)}`; } };
const short = (name) => name.replace(/^minecraft:/, '');
const round = (n) => Math.round(n * 1e3) / 1e3;
const type = (c, spot) => { const b = attempt(() => c.block(spot)); return typeof b === 'string' || !b ? 'unloaded' : short(b.typeId); };

// ----- blocks: what a hurt wither breaks ------------------------------------------------------------------------------
const WORDS = [
  'stone obsidian crying_obsidian ancient_debris netherite_block reinforced_deepslate bedrock barrier allow deny border_block command_block chain_command_block repeating_command_block end_portal_frame end_portal end_gateway portal structure_block structure_void jigsaw light_block_15 water lava ender_chest enchanting_table respawn_anchor glass',
  'moving_block invisible_bedrock iron_block diamond_block anvil dirt oak_log white_wool chest mob_spawner trial_spawner vault heavy_core sculk_catalyst sculk_shrieker budding_amethyst bee_nest iron_bars ice packed_ice cobweb hard_glass flowing_water flowing_lava dragon_egg conduit beacon lodestone oak_leaves',
].map((line) => line.split(' '));
const RING = [];
for (let y = 0; y < 4; y++) for (const [x, z] of [[-1, -1], [0, -1], [1, -1], [1, 0], [1, 1], [0, 1], [-1, 1]]) RING.push([x, y, z]);
// A cube of stone round the wither, 9 wide and 9 high, that it is held in the middle of.
const HOLD = [12, 20, 0];
const hold = (w, c) => w.teleport(c.at([HOLD[0] + 0.5, HOLD[1], HOLD[2] + 0.5]));
const ring = (words) => ({
  act: {
    ...Object.fromEntries(Array.from({ length: 60 }, (_, i) => [225 + i, (c, w) => hold(w, c)])),
    238: (c, w) => (hold(w, c), words.forEach((word, i) => { const [x, y, z] = RING[i]; c.run(`setblock ${c.text([HOLD[0] + x, HOLD[1] + y, HOLD[2] + z])} ${word}`, false); })),
    239: (c, w) => (hold(w, c), c.note('stood', words.map((word, i) => type(c, RING[i].map((n, k) => n + HOLD[k]))))),
    240: (c, w) => (hold(w, c), c.note('blow', w.applyDamage(10))),
  },
  each(c, t) {
    if (t > 239 && t < 285) words.forEach((word, i) => c.change(`${word}`, type(c, RING[i].map((n, k) => n + HOLD[k]))));
  },
});
const cube = (blows, of = 'stone') => ({
  act: {
    ...Object.fromEntries(Array.from({ length: 140 }, (_, i) => [225 + i, (c, w) => (hold(w, c), blows.includes(225 + i) && c.note('blow', w.applyDamage(10)))])),
    236(c, w) {
      c.fill([HOLD[0] - 4, HOLD[1] - 3, -4], [HOLD[0] + 4, HOLD[1] + 6, 4], of);
      c.fill([HOLD[0], HOLD[1], 0], [HOLD[0], HOLD[1] + 3, 0], 'air');
      hold(w, c);
    },
  },
  each(c, t) {
    if (t < 239 || t > 365) return;
    const open = [];
    for (let y = -3; y <= 6; y++) for (let x = -4; x <= 4; x++) for (let z = -4; z <= 4; z++) if (type(c, [HOLD[0] + x, HOLD[1] + y, z]) === 'air') open.push([x, y, z]);
    c.change('open', [open.length, ...[0, 1, 2].flatMap((k) => [Math.min(...open.map((o) => o[k])), Math.max(...open.map((o) => o[k]))])]);
  },
});

// ----- half: the fall, the burst, the dash ----------------------------------------------------------------------------
const holes = (c, [x0, y0, z0], [x1, y1, z1], of) => {
  // Layer by layer what is no longer there: how many, and between which corners.
  const rows = [];
  for (let y = y0; y <= y1; y++) {
    const gone = [];
    for (let x = x0; x <= x1; x++) for (let z = z0; z <= z1; z++) if (type(c, [x, y, z]) !== of) gone.push([x, z]);
    if (gone.length) rows.push([y, gone.length, Math.min(...gone.map((g) => g[0])), Math.max(...gone.map((g) => g[0])), Math.min(...gone.map((g) => g[1])), Math.max(...gone.map((g) => g[1]))]);
  }
  return rows;
};
const deep = (of, top = of) => ({
  stand: [0.5, 45, 0.5], wither: [12.5, 45, 0.5], down: 0.45, ticks: 1000,
  build: (c) => (c.fill([-6, 0, -12], [28, 40, 12], of), c.fill([-6, 41, -12], [28, 44, 12], top)),
  each(c, t) {
    if (t === 239 || t === 420 || t === 999) c.note('holes', holes(c, [-6, 0, -12], [28, 44, 12], '').map((row) => row).length && [of, top].map((kind) => holes(c, kind === top ? [-6, 41, -12] : [-6, 0, -12], kind === top ? [28, 44, 12] : [28, 40, 12], kind)));
  },
});
// The arena is filled round the wither once it is at half health: a dash has to go through.
const through = (of) => ({
  down: 0.45, ticks: 1100,
  act: {
    460(c, w) {
      const x = Math.floor(w.location.x - c.origin.x);
      const z = Math.floor(w.location.z);
      c.note('walled', [x, z]);
      for (const [low, high] of [[[-24, 0, -24], [24, 9, -1]], [[-24, 0, 0], [24, 9, 24]]]) c.fill(low, high, of);
      c.fill([x - 2, 0, z - 2], [x + 2, 7, z + 2], 'air');
      c.fill([-1, 0, -1], [1, 3, 1], 'air');
    },
  },
  each(c, t, w) {
    if (t < 461 || !w?.isValid) return;
    const fast = c.was ? Math.hypot(w.location.x - c.was.x, w.location.z - c.was.z) > 0.6 : false;
    c.was = { ...w.location };
    if (fast || c.fast || t === 461 || t === 1099) c.note('holes', holes(c, [-24, 0, -24], [24, 9, 24], of));
    c.fast = fast;
  },
});

// ----- targets: whom it attacks, one kind a cell; the player watches in creative mode from afar ---------------------------
const near = (kind) => ({
  name: `${kind}`, mode: 'creative', stand: [40.5, 0, 0.5], ticks: 700,
  build: (c) => c.fill([-8, 0, -8], [8, 0, 8], 'stone'),
  act: {
    225(c) {
      c.mob = c.dimension.spawnEntity(`minecraft:${kind}`, c.at([0.5, 1, 0.5]));
      attempt(() => c.mob.addEffect('slowness', 20000, { amplifier: 255 }));
      attempt(() => c.mob.addEffect('fire_resistance', 20000, { amplifier: 1 }));
    },
    230: (c, w) => c.note('blow', w.applyDamage(40)),
  },
  each: (c, t) => c.mob && t % 5 === 0 && c.change('mob', c.mob.isValid ? [round(c.mob.location.x - c.origin.x), round(c.mob.location.y - c.origin.y), round(c.mob.location.z), attempt(() => c.mob.getComponent('minecraft:health').currentValue)] : 'gone'),
});

// ----- harms: what hurts it before and after half health, what effects take, whether its armour stays ---------------------
const CAUSES = 'entityAttack projectile entityExplosion blockExplosion fire fireTick lava magma drowning freezing fall flyIntoWall contact magic wither suffocation lightning stalactite stalagmite thorns sonicBoom maceSmash campfire starve temperature void override anvil fallingBlock ramAttack'.split(' ');
const EFFECTS = 'speed slowness haste mining_fatigue strength instant_health instant_damage jump_boost nausea regeneration resistance fire_resistance water_breathing invisibility blindness night_vision hunger weakness poison wither health_boost absorption saturation levitation fatal_poison conduit_power slow_falling bad_omen darkness infested oozing weaving wind_charged'.split(' ');
const still = (from, to, more = {}) => ({ ...Object.fromEntries(Array.from({ length: to - from }, (_, i) => [from + i, (c, w, h, n) => (hold(w, c), more[from + i]?.(c, w, h, n))])) });
const list = (names, from, step, does) => Object.fromEntries(names.map((name, i) => [from + i * step, (c, w, h) => does(c, w, h, name)]));
const struck = (c, w, h, cause) => { const before = h.currentValue; const took = attempt(() => w.applyDamage(20, { cause })); c.note('cause', [cause, took, round(before - h.currentValue)]); };
const touched = (c, w, h, effect) => { const before = h.currentValue; attempt(() => w.addEffect(effect, 200, { amplifier: 0 })); c.note('effect', [effect, attempt(() => !!w.getEffect(effect)), round(h.currentValue - before)]); };
const SHOTS = 'arrow thrown_trident snowball egg ender_pearl small_fireball fireball wind_charge_projectile breeze_wind_charge_projectile splash_potion xp_bottle wither_skull wither_skull_dangerous fireworks_rocket ice_ball llama_spit shulker_bullet dragon_fireball'.split(' ');
const shot = (c, w, h, kind) => {
  const { x, y, z } = w.location;
  const one = attempt(() => c.dimension.spawnEntity(`minecraft:${kind}`, { x: x - 3, y: y + 1.5, z }));
  if (typeof one === 'string') return c.note('shot', [kind, one]);
  const shoot = attempt(() => one.getComponent('minecraft:projectile').shoot({ x: 1.5, y: 0, z: 0 }));
  c.note('shot', [kind, shoot ?? null]);
  c.shots = (c.shots ?? []).concat({ kind, one });
};
const shots = (c) => {
  for (const { kind, one } of c.shots ?? []) c.change(`shot ${kind}`, one.isValid ? [round(one.location.x - c.origin.x), round(one.location.y - c.origin.y), round(one.getVelocity().x)] : 'gone');
};
const quiet = { mode: 'creative', stand: [40.5, 0, 0.5] };

// ----- ends: how it dies, what it leaves, what its skulls do to a player -------------------------------------------------
const mortal = {
  mortal: true, stand: [0.5, 0, 0.5], ticks: 420,
  each(c, t, w, name) {
    const who = c.player(name);
    if (!who) return;
    const effect = attempt(() => who.getEffect('wither'));
    c.change('wither effect', effect && typeof effect !== 'string' ? [effect.amplifier, t % 20 ? '' : effect.duration] : null);
    if (effect && typeof effect !== 'string' && !c.told) c.note('effect lasts', [effect.duration, effect.amplifier]), (c.told = true);
    if (!effect) c.told = false;
    if (t % 40 === 0) who.addEffect('instant_health', 1, { amplifier: 20 });
  },
};
const strike = (kind) => ({
  ticks: 1500, name: `a blue skull hit back ${kind}`,
  each(c, t, w, name) {
    const who = c.player(name);
    if (!who || t < 210) return;
    for (const one of c.dimension.getEntities({ type: 'minecraft:wither_skull_dangerous', location: who.location, maxDistance: 7 })) {
      const { x, y, z } = one.location;
      const v = one.getVelocity();
      if (c.struck?.has(one.id)) { c.note('turned', [round(x - c.origin.x), round(y - c.origin.y), round(z), round(v.x), round(v.y), round(v.z)]); continue; }
      c.struck = (c.struck ?? new Set()).add(one.id);
      c.note('before', [round(x - c.origin.x), round(y - c.origin.y), round(z), round(v.x), round(v.y), round(v.z)]);
      if (kind === 'by hand') c.order(name, 'attack-named minecraft:wither_skull_dangerous');
      else if (kind === 'by applyDamage') c.note('took', attempt(() => one.applyDamage(1, { cause: 'entityAttack', damagingEntity: who })));
      else {
        const ball = c.dimension.spawnEntity('minecraft:snowball', { x: x - v.x * 4, y: y - v.y * 4 + 0.1, z: z - v.z * 4 });
        const m = Math.hypot(v.x, v.y, v.z);
        ball.getComponent('minecraft:projectile').shoot({ x: (v.x / m) * 2.2, y: (v.y / m) * 2.2, z: (v.z / m) * 2.2 });
      }
    }
  },
});
const killed = (how, more = {}) => ({
  ...quiet, name: `dies ${how}`, ticks: 520,
  act: { ...still(225, 240), 240: (c, w, h, name) => (how === 'by /kill' ? c.run(`kill @e[type=wither,x=${c.origin.x},y=-60,z=0,r=60]`) : w.applyDamage(1e4, how === 'by a player' ? { cause: 'entityAttack', damagingEntity: c.player(name) } : { cause: 'entityAttack' })) },
  ...more,
});
const eaten = (kind, floor) => ({
  ...near(kind), name: `kills a ${kind} on ${floor}`, build: (c) => c.fill([-8, 0, -8], [8, 0, 8], floor),
});

// The player stands on a pad of one block, which the skulls that come for it hit: what each explosion took, and which skull it was.
const pad = (of) => ({
  name: `a pad of ${of}`, stand: [0.5, 6, 0.5], ticks: 1100,
  build(c) {
    c.fill([-3, 0, -3], [3, 3, 3], 'bedrock').fill([-3, 4, -3], [3, 5, 3], of);
    if (of === 'water' || of === 'lava') c.fill([-4, 4, -4], [4, 5, 4], 'bedrock').fill([-3, 5, -3], [3, 5, 3], of).fill([0, 5, 0], [0, 5, 0], 'bedrock');
  },
  each(c, t) {
    if (t < 210) return;
    let left = 0;
    for (let x = -3; x <= 3; x++) for (let z = -3; z <= 3; z++) for (let y = 4; y <= 5; y++) if (type(c, [x, y, z]).replace('flowing_', '') === of) left++;
    c.change('left', left);
    if (t % 300 === 0) c.fill([-3, 5, -3], [3, 5, 3], of).fill([-3, 4, -3], [3, 4, 3], of === 'water' || of === 'lava' ? 'bedrock' : of);
  },
});
// The player looks at the wither, and hits every blue skull that comes near back at it.
const back = (kind, down) => ({
  ticks: 1700, down, name: `hit back at it ${kind}${down ? ', past half' : ''}`,
  each(c, t, w, name) {
    const who = c.player(name);
    if (!who || t < 210 || !w?.isValid) return;
    const eye = who.getHeadLocation();
    const [dx, dy, dz] = [w.location.x - eye.x, w.location.y + (kind.includes('head') ? 3 : 1.2) - eye.y, w.location.z - eye.z];
    if (t % 3 === 0) c.order(name, `look ${Math.round((Math.atan2(-dx, dz) * 180) / Math.PI)} ${Math.round((-Math.atan2(dy, Math.hypot(dx, dz)) * 180) / Math.PI)}`);
    for (const one of c.dimension.getEntities({ type: 'minecraft:wither_skull_dangerous', location: who.location, maxDistance: 9 })) {
      const { x, y, z } = one.location;
      const v = one.getVelocity();
      const m = Math.hypot(v.x, v.y, v.z);
      const seen = (c.struck ??= new Set()).has(one.id);
      c.note(seen ? 'turned' : 'before', [round(x - c.origin.x), round(y - c.origin.y), round(z), round(v.x), round(v.y), round(v.z), round(who.getRotation().y), round(who.getRotation().x)]);
      if (seen) continue;
      if (kind.startsWith('by hand')) {
        if (Math.hypot(x - eye.x, y - eye.y, z - eye.z) > 3.6) continue;
        c.order(name, 'attack-named minecraft:wither_skull_dangerous');
      } else {
        const ball = c.dimension.spawnEntity(`minecraft:${kind.slice(3)}`, { x: x + v.x * 3.5, y: y + v.y * 3.5 - 0.05, z: z + v.z * 3.5 });
        ball.getComponent('minecraft:projectile').shoot({ x: -v.x / m, y: -v.y / m, z: -v.z / m });
      }
      c.struck.add(one.id);
    }
  },
});

// More than one to attack: golems that cannot die beside the player, or alone while the player watches in creative mode.
const crowd = (golems, watched, more = {}) => ({
  ...(watched ? { mode: 'creative', stand: [40.5, 0, 0.5] } : {}), name: `${golems} golems${watched ? '' : ' and the player'}${more.down ? ', past half' : ''}`, ticks: 1700, ...more,
  each(c, t) {
    if (t === 205)
      for (let i = 0; i < golems; i++) {
        const one = c.dimension.spawnEntity('minecraft:iron_golem', c.at([-6 + 5 * i, 0, 6.5]));
        one.addEffect('resistance', 20000, { amplifier: 10 });
        one.addEffect('slowness', 20000, { amplifier: 255 });
      }
  },
});

// What a dash breaks: a wall of each block across its way, eight high: beside the wither, which then does not see the player
// and does not dash, or behind the player.
const wall = (of, behind) => ({
  name: `a wall of ${of}${behind ? ' behind the player' : ''}`, down: 0.45, ticks: behind ? 1000 : 720,
  act: { 458: (c, w) => {
    const [dx, dz] = [0.5 - (w.location.x - c.origin.x), 0.5 - w.location.z];
    const x = Math.abs(dx) > Math.abs(dz);
    const at = behind ? Math.floor(0.5 + 4 * Math.sign(x ? dx : dz)) : Math.floor(x ? w.location.x - c.origin.x + 4 * Math.sign(dx) : w.location.z + 4 * Math.sign(dz));
    c.wall = x ? [[at, 0, -20], [at, 7, 20]] : [[-20, 0, at], [20, 7, at]];
    c.fill(...c.wall, of);
    c.note('walled', c.wall);
  } },
  each(c, t) {
    if (!c.wall || t % 4) return;
    let left = 0;
    for (let y = 0; y < 8; y++) for (let k = -20; k <= 20; k++) if (type(c, c.wall[0][0] === c.wall[1][0] ? [c.wall[0][0], y, k] : [k, y, c.wall[0][2]]) === of) left++;
    c.change('left', left);
  },
});

export const CASES = {
  dashes: ['obsidian', 'end_stone', 'ancient_debris', 'iron_block', 'ender_chest', 'netherite_block', 'water', 'crying_obsidian'].map((of) => wall(of)),
  slams: [...['obsidian', 'crying_obsidian', 'netherite_block', 'reinforced_deepslate', 'end_stone', 'bedrock', 'ender_chest', 'stone'].map((of) => wall(of, true)),
    { name: 'a mortal player, past half', ...mortal, down: 0.45, ticks: 900 }, { name: 'a mortal player, past half, again', ...mortal, down: 0.45, ticks: 900 }],
  crowds: [crowd(1), crowd(1), crowd(3), crowd(3), crowd(1, true), crowd(3, true), crowd(3, false, { down: 0.45 }), crowd(6)],
  pads: ['stone', 'obsidian', 'netherite_block', 'ancient_debris', 'reinforced_deepslate', 'water', 'lava', 'end_stone', 'oak_planks', 'crying_obsidian'].map(pad),
  backs: [back('by hand'), back('by hand at the head'), back('by hand', 0.45), back('by snowball'), back('by arrow'), back('by hand')],
  roses: [eaten('cow', 'grass_block'), eaten('pig', 'stone'), eaten('sheep', 'soul_sand'), eaten('villager_v2', 'netherrack')],
  blocks: [
    { name: 'ring one', ...ring(WORDS[0]), ticks: 300 }, { name: 'ring two', ...ring(WORDS[1]), ticks: 300 },
    { name: 'one blow in stone', ...cube([240]), ticks: 380 }, { name: 'a blow every ten ticks in stone', ...cube([240, 250, 260, 270, 280, 290, 300]), ticks: 380 },
    { name: 'one blow in obsidian', ...cube([240], 'obsidian'), ticks: 380 },
  ],
  half: [
    { name: 'on deep stone', ...deep('stone') }, { name: 'on deep stone under dirt', ...deep('stone', 'dirt') }, { name: 'on deep obsidian', ...deep('obsidian') },
    { name: 'through stone', ...through('stone') }, { name: 'through obsidian', ...through('obsidian') }, { name: 'through planks', ...through('oak_planks') },
  ],
  targets: ['cow', 'villager_v2', 'ghast', 'zombie', 'iron_golem', 'armor_stand', 'creeper', 'phantom', 'bat', 'enderman'].map(near),
  harms: [
    { ...quiet, name: 'causes, whole', ticks: 640, act: still(225, 630, list(CAUSES, 240, 12, struck)) },
    { ...quiet, name: 'causes, past half', ticks: 760, down: 0.45, act: { ...still(380, 750, list(CAUSES, 385, 12, struck)) } },
    { ...quiet, name: 'effects', ticks: 640, act: still(225, 630, { 230: (c, w) => w.applyDamage(60), ...list(EFFECTS, 240, 11, touched) }) },
    { ...quiet, name: 'shots, whole', ticks: 700, act: still(225, 690, list(SHOTS, 240, 25, shot)), each: shots },
    { ...quiet, name: 'shots, past half', ticks: 860, down: 0.45, act: still(380, 850, list(SHOTS, 390, 25, shot)), each: shots },
    { ...quiet, name: 'shots, healed over half', ticks: 860, down: 0.45, act: still(380, 850, { 384: (c, w, h) => (h.setCurrentValue(440), c.note('healed', h.currentValue)), ...list(SHOTS, 390, 25, shot) }), each: shots },
    { ...quiet, name: 'nothing happens to it', ticks: 860, down: 0.8 },
  ],
  ends: [
    { name: 'a mortal player', ...mortal }, { ...strike('by hand') }, { ...strike('by applyDamage') }, { ...strike('by a snowball') },
    killed('by /kill'), killed('by itself'), killed('by a player'), eaten('chicken', 'grass_block'),
  ],
  places: [
    { ...quiet, name: 'nobody to attack', ticks: 1200 },
    { name: 'the player behind a wall', ticks: 1000, build: (c) => c.fill([-2, 0, -2], [2, 4, 2], 'bedrock').fill([-1, 0, -1], [1, 3, 1], 'air') },
    { name: 'the player on a tower of 20', ticks: 1000, stand: [0.5, 20, 0.5], build: (c) => c.fill([0, 0, 0], [0, 19, 0], 'bedrock') },
    { name: 'the player 60 off', ticks: 1000, wither: [60.5, 0, 0.5] },
    { name: 'the player under a roof', ticks: 1000, build: (c) => c.fill([-20, 5, -20], [20, 5, 20], 'bedrock') },
    { name: 'started 7 ticks later', ticks: 800, wait: 7 },
    { name: 'built', ticks: 800, none: true, build: (c) => c.fill([8, 0, 0], [8, 0, 0], 'soul_sand').fill([8, 1, -1], [8, 1, 1], 'soul_sand') },
    { name: 'the player walks', ticks: 1000, free: true, each: (c, t, w, name) => t % 60 === 0 && c.order(name, t % 240 < 120 ? 'move 1 0' : 'move -1 0') },
    { name: 'a cow beside the player', ticks: 1000, each: (c, t) => { if (t === 225) c.dimension.spawnEntity('minecraft:iron_golem', c.at([4.5, 0, 6.5])).addEffect('resistance', 20000, { amplifier: 10 }); } },
  ],
};
void world;
