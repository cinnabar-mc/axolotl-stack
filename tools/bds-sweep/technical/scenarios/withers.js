// The wither (M15), one after the other in the same place, two creative players 30 and 70 blocks away, on
// bedrock: it digs through anything else and falls out of the flat world.
//   grows     summoned and built of soul sand and skulls: its health every tick, the burst, which blocks it takes
//   fights    a golem 20 blocks away that cannot die: how high and how near it hovers, every skull with its place, speed and tick
//   half      brought under half its health: what comes, whether arrows still hurt it, where it hovers then
//   breaks    a hurt beside one block of each kind: which break, and when
//   dies      killed: how long it lies, what is left
import { system, world } from '@minecraft/server';

export const options = {
  players: ['BDSSweep', 'BDSWatch'], stand: [[-22, -60, 8, -90, 0], [-62, -60, 8, -90, 0]], settle: 20, time: 'noon', areas: [[-32, -48, 95, 63]], rules: ['mobgriefing true', 'naturalregeneration false'],
};
export const scenarios = {};
const round = (n) => Math.round(n * 1000) / 1000;
const born = [];
world.afterEvents.entitySpawn.subscribe(({ entity, cause }) => born.push([entity, cause]));
const at = (c, { x, y, z }) => [round(x - c.origin.x - 0.5), round(y - c.origin.y), round(z - c.origin.z - 0.5)];
const health = (e) => round(e?.getComponent('minecraft:health')?.currentValue ?? -1);
let shift = 0;
const add = (name, ticks, { build = () => {}, acts = {}, each = () => {}, summon = true, grown = true }) => {
  scenarios[name] = {
    origin: [8, -60, 8],
    unloaded: true,
    shift,
    ticks,
    at: {
      0(c) {
        for (const e of c.dimension.getEntities()) if (e.typeId !== 'minecraft:player') e.remove();
        for (const y of [-4, 0, 8, 16, 24]) c.fill([-20, y, -20], [20, y + (y < 0 ? 3 : 7), 20], y < 0 ? 'bedrock' : 'air');
        for (const name of options.players) c.run(`gamemode creative ${name}`, false);
        build(c);
      },
      10: (c) => summon && c.summon('wither', [0, 0, 0]),
      12: (c) => ([c.wither] = c.dimension.getEntities({ type: 'minecraft:wither' })),
      ...Object.fromEntries(Object.entries(acts).map(([t, act]) => [Number(t) + (grown ? 260 : 0), act])),
    },
    each(c, t) {
      if (!c.wither) return;
      const come = born.splice(0).filter(([e]) => e.isValid && !['minecraft:player', 'minecraft:wither'].includes(e.typeId));
      for (const [e, cause] of come) {
        const v = e.getVelocity();
        c.note(e.typeId.slice(10), [cause, ...at(c, e.location), round(v.x), round(v.y), round(v.z), c.stackOf(e)]);
      }
      if (c.wither.isValid) {
        c.change('wither', [...at(c, c.wither.location), health(c.wither)]);
        c.change('yaw', round(c.wither.getRotation().y));
        c.change('target', c.wither.target?.typeId.slice(10) ?? '');
      } else c.change('wither', 'gone');
      each(c, t);
    },
  };
  shift += ticks + 10;
};
// What is left of a floor and a wall of stone around it, by how far each missing block was.
const count = (c) => {
  const gone = [];
  for (let x = -9; x <= 9; x++) for (let y = -4; y <= 9; y++) for (let z = -9; z <= 9; z++) if ((y < 0 || Math.abs(x) === 9 || Math.abs(z) === 9) && c.block([x, y, z])?.typeId === 'minecraft:air') gone.push([x, y, z]);
  return gone.length > 400 ? [gone.length] : gone;
};
const box = (c) => c.fill([-9, -4, -9], [9, 9, 9], 'stone').fill([-8, 0, -8], [8, 9, 8], 'air');
add('grows, summoned', 320, { grown: false, build: box, acts: { 5: (c) => c.note('standing', count(c).length), 300: (c) => c.note('taken by the burst', count(c)) } });
add('grows, built', 340, {
  grown: false, build: box, summon: false,
  acts: {
    12(c) {
      c.fill([0, 0, 0], [0, 0, 0], 'soul_sand').fill([-1, 1, 0], [1, 1, 0], 'soul_sand');
      for (const x of [-1, 0]) c.run(`setblock ${c.text([x, 2, 0])} wither_skeleton_skull ["facing_direction"=1]`);
      c.run(`setblock ${c.text([1, 2, 0])} wither_skeleton_skull ["facing_direction"=1]`);
    },
    14: (c) => (([c.wither] = c.dimension.getEntities({ type: 'minecraft:wither' })), c.note('built', !!c.wither)),
    // A setblock may not build one; then the golem's way is a dispenser that sets the last skull.
    20(c) {
      if (c.wither) return;
      c.run(`setblock ${c.text([1, 2, 0])} air`);
      c.run(`setblock ${c.text([1, 3, 0])} dispenser ["facing_direction"=0]`);
      c.put([1, 3, 0], 0, 'wither_skeleton_skull');
      c.set([1, 4, 0], 'redstone_block');
    },
    30: (c) => c.wither ?? (([c.wither] = c.dimension.getEntities({ type: 'minecraft:wither' })), c.note('built by a dispenser', !!c.wither)),
  },
});
const golem = (c) => {
  c.summon('iron_golem', [14, 0, 0]);
  [c.golem] = c.dimension.getEntities({ type: 'minecraft:iron_golem' });
  c.golem.addEffect('slowness', 20000, { amplifier: 254, showParticles: false });
};
const watched = (c) => {
  if (!c.golem?.isValid) return void (c.golem && c.change('golem', 'gone'));
  c.change('golem', [...at(c, c.golem.location), health(c.golem)]);
  if (health(c.golem) < 60) c.golem.getComponent('minecraft:health').resetToMaxValue();
};
add('fights a golem', 1600, { acts: { 0: golem }, each: watched });
add('fights a golem under half its health', 1400, {
  acts: {
    0: golem,
    20: (c) => c.note('hurt', c.wither.applyDamage(health(c.wither) * 0.55, { cause: 'override' })),
    ...Object.fromEntries([100, 140, 180, 220].map((t) => [t, (c) => {
      const { x, y, z } = c.wither.location;
      c.note('arrow at', health(c.wither));
      const arrow = c.dimension.spawnEntity('minecraft:arrow', { x, y: y + 5, z });
      arrow.applyImpulse({ x: 0, y: -1.5, z: 0 });
    }])),
  },
  each: watched,
});
// Blocks in a ring at its feet, one kind each: hurt at 0, 40 and 80.
const KINDS = ['stone', 'obsidian', 'bedrock', 'reinforced_deepslate', 'barrier', 'allow', 'deny', 'border_block', 'crying_obsidian', 'chest', 'glass', 'water', 'end_portal_frame', 'command_block', 'light_block_15'];
const ring = (n) => [[-1, 0, -1], [0, 0, -1], [1, 0, -1], [-1, 0, 0], [1, 0, 0], [-1, 0, 1], [0, 0, 1], [1, 0, 1], [-1, 1, -1], [0, 1, -1], [1, 1, -1], [-1, 1, 0], [1, 1, 0], [-1, 1, 1], [0, 1, 1], [1, 1, 1]][n];
add('hurt among blocks', 300, {
  acts: {
    0(c) {
      c.wither.addEffect('slowness', 20000, { amplifier: 254, showParticles: false });
      c.wither.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 0.5 });
      KINDS.forEach((kind, n) => c.run(`setblock ${c.text(ring(n))} ${kind}`, false));
      c.note('laid', KINDS.map((_, n) => c.describe(ring(n))));
    },
    5: (c) => c.note('hurt', c.wither.applyDamage(5, { cause: 'entityAttack' })),
    60: (c) => c.note('hurt', c.wither.applyDamage(5, { cause: 'entityAttack' })),
  },
  each: (c, t) => t > 262 && KINDS.forEach((_, n) => c.change(`block ${n}`, c.describe(ring(n)))),
});
add('hurt among blocks without mob griefing', 300, {
  build: (c) => c.run('gamerule mobgriefing false'),
  acts: {
    0: (c) => (c.wither.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 0.5 }), KINDS.slice(0, 1).forEach(() => c.set([1, 0, 0], 'stone'))),
    5: (c) => c.note('hurt', c.wither.applyDamage(5, { cause: 'entityAttack' })), 39: (c) => c.run('gamerule mobgriefing true'),
  },
  each: (c, t) => t > 262 && c.change('stone', c.describe([1, 0, 0])),
});
add('dies', 700, { acts: { 20: (c) => c.note('killed', c.wither.applyDamage(100000, { cause: 'override' })) } });
