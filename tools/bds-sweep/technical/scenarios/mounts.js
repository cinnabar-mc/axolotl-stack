// Ridden mounts (M10). Eight scripted riders, each on a strip of its own, play their scenes one after the other; every tick has the mount's place, speed and
// yaw, and how its rider sits. The riders report a place three blocks off on every axis, which BDS does not take: what is read is BDS's own movement.
//   steer   every mount, every key and pair of keys held 60 ticks from rest, then none
//   ground  forward over a slab, a block, a wall, stairs, an edge, water, ice, honey, soul sand, a fence, ...
//   off     getting off, by the button and by sneaking, with walls, a ceiling, an edge, water and lava around the mount
//   on      a click at a mount from 1 to 8 blocks, through glass, turned away
//   seats   one to five riders on what has more than one seat; the first gets off
//   falls   a rider and its mount fall 3 to 20 blocks; a mount that dies; a rider that gets off on the way down
//   temper  rides on untamed mounts until each is tame
//   report  a reported place a little off, at rest and while it walks
//   silent  a client that stops sending while its keys are held
import { shared } from './shared.js';

const RIDERS = Array.from({ length: 8 }, (_, n) => `Rider${n}`);
const MODE = shared.mode;
const WIDTH = 32;
const lane = (n) => [8, -60, 16 + WIDTH * n];
export const options = {
  players: RIDERS, stand: RIDERS.map((_, n) => { const [x, y, z] = lane(n); return [x - 3.5, y, z + 0.5, -90, 0]; }), settle: 60,
  areas: [[-24, 0, 119, 143], [-24, 144, 119, 271]], rules: ['naturalregeneration false', 'fallDamage true'],
};
export const scenarios = {};

// How each comes grown, tame and saddled: its spawn event, further events, its equipment, and what its rider holds.
const MOUNTS = {
  horse: { spawn: 'minecraft:spawn_tame_adult', gear: 'slot.saddle 0 saddle' },
  donkey: { spawn: 'minecraft:spawn_tame_adult', gear: 'slot.saddle 0 saddle' },
  mule: { spawn: 'minecraft:spawn_tame_adult', gear: 'slot.saddle 0 saddle' },
  zombie_horse: { spawn: 'minecraft:spawn_tame_adult', gear: 'slot.saddle 0 saddle' },
  skeleton_horse: { spawn: 'minecraft:entity_spawned' },
  camel: { spawn: 'minecraft:spawn_adult', events: ['minecraft:camel_saddled'], gear: 'slot.saddle 0 saddle' },
  camel_husk: { spawn: 'minecraft:entity_spawned', events: ['minecraft:camel_husk_saddled'], gear: 'slot.saddle 0 saddle' },
  strider: { spawn: 'minecraft:spawn_adult', events: ['minecraft:on_saddled'], gear: 'slot.saddle 0 saddle', hold: 'warped_fungus_on_a_stick' },
  pig: { spawn: 'minecraft:spawn_adult', events: ['minecraft:on_saddled'], gear: 'slot.saddle 0 saddle', hold: 'carrot_on_a_stick' },
  happy_ghast: { spawn: 'minecraft:spawn_adult', events: ['minecraft:on_harnessed'], gear: 'slot.armor.body 0 white_harness' },
  nautilus: { spawn: 'minecraft:spawn_tame_adult', events: ['minecraft:on_saddled'], gear: 'slot.saddle 0 saddle' },
  zombie_nautilus: { spawn: 'minecraft:spawn_tame', events: ['minecraft:on_saddled'], gear: 'slot.saddle 0 saddle' },
  llama: { spawn: 'minecraft:spawn_tame_adult' },
  boat: {}, minecart: {},
};
const round = (value, digits = 4) => Math.round(value * 10 ** digits) / 10 ** digits;
const off = (c, { x, y, z }) => [round(x - c.origin.x - 0.5), round(y - c.origin.y), round(z - c.origin.z - 0.5)];
const riding = (e) => e.getComponent('minecraft:rideable') ?? e.getComponent('rideable');
const tracks = (c, t) => {
  if (!c.mount?.isValid) return void (c.mount && c.change('mount', 'gone'));
  const v = c.mount.getVelocity();
  c.change('mount', [...off(c, c.mount.location), round(v.x), round(v.y), round(v.z)]);
  c.change('yaw', round(c.mount.getRotation().y, 2));
  const rider = c.player(c.rider);
  if (!rider) return;
  const [m, r] = [c.mount.location, rider.location];
  c.change('rider', [round(r.x - m.x, 3), round(r.y - m.y, 3), round(r.z - m.z, 3)]);
};
// A mark that says whose it is: every client gets the marks of all.
const say = (c, label) => c.mark(`@${c.rider} ${label}`);
const keys = (forward, side) => (c) => c.order(c.rider, `move ${forward} ${side}`);
// A mount in the middle of the block at `offset`, looking along `yaw`, equipped, and the scene's rider on it.
const summon = (kind, offset = [0, 0, 0], yaw = -90) => (c) => {
  const [x, y, z] = [c.origin.x + offset[0] + 0.5, c.origin.y + offset[1], c.origin.z + offset[2] + 0.5];
  const { spawn = '' } = MOUNTS[kind];
  c.run(`summon ${kind} ${x} ${y} ${z} ${yaw} 0 ${spawn}`.trim());
  c.mount = c.dimension.getEntities({ type: `minecraft:${kind}`, location: { x, y, z }, maxDistance: 4, closest: 1 })[0];
};
const equip = (kind) => (c) => {
  const { events = [], gear, hold } = MOUNTS[kind];
  for (const event of events) c.mount.triggerEvent(event);
  const { x, y, z } = c.mount.location;
  if (gear) c.run(`replaceitem entity @e[type=${kind},x=${x},y=${y},z=${z},r=3,c=1] ${gear}`, false);
  c.run(`replaceitem entity ${c.rider} slot.weapon.mainhand 0 ${hold ?? 'air'}`, false);
  c.note('movement', round(c.mount.getComponent('minecraft:movement')?.defaultValue ?? 0, 6));
};
const sit = (c) => c.note('rides', riding(c.mount)?.addRider(c.player(c.rider)) ?? 'no seat');
const clear = (c) => {
  for (const e of c.dimension.getEntities({ location: c.at([-30, -10, -WIDTH / 2 + 1]), volume: { x: 142, y: 80, z: WIDTH - 3 } }))
    if (e.typeId !== 'minecraft:player') e.remove();
};
const START = 40;
// Scenes follow each other on a strip: `acts` count from START on, when the mount stands with its rider on it. `lanes` are those a scene may be played on.
const clocks = RIDERS.map(() => 0);
const scene = (name, ticks, { kind, lanes = [0, 1, 2, 3, 4, 5, 6, 7], build, at = {}, from = [0, 0, 0], yaw = -90, seated = true, report = 'ride server 3000 3000 3000', each = tracks, more = {} }) => {
  const n = lanes.reduce((best, other) => (clocks[other] < clocks[best] ? other : best));
  const rider = RIDERS[n];
  const acts = {
    0(c) {
      Object.assign(c, { rider });
      clear(c);
      c.run(`effect ${rider} clear`, false);
      for (const effect of ['instant_health 1 20', 'fire_resistance 60 0', 'water_breathing 60 0'].slice(0, MODE === 'steer' ? 3 : 1)) c.run(`effect ${rider} ${effect} true`, false);
      for (const line of ['move 0 0', 'sprint off', 'sneak off', 'held-flags none', report, `ride yaw ${yaw * 1000} 0`, `look ${yaw} 0`]) c.order(rider, line);
    },
    2: (c) => build?.(c),
    4: (c) => c.run(`tp ${rider} ${c.text([from[0] - 3.5, from[1], from[2] + 0.5])} ${yaw} 0`),
    10: summon(kind, from, yaw),
    14: equip(kind),
    ...(seated ? { 22: sit } : {}),
  };
  for (const [t, act] of Object.entries(at)) acts[START + Number(t)] = act;
  scenarios[name] = { origin: lane(n), unloaded: true, shift: clocks[n], ticks: START + ticks, at: acts, each: (c, t) => t >= START - 6 && each(c, t), ...more };
  clocks[n] += START + ticks + 4;
};
const level = (c) => (c.fill([-6, 0, -6], [60, 12, 6], 'air').fill([-6, -1, -6], [60, -1, 6], 'grass_block'), c.fill([-6, -3, -6], [60, -2, 6], 'dirt'));

if (MODE === 'steer') {
  const KEYS = {
    'forward': [1, 0], 'back': [-1, 0], 'left': [0, 1], 'right': [0, -1], 'forward and left': [1, 1], 'back and left': [-1, 1],
  };
  const basin = (liquid, top) => (c) => {
    // Once a strip: glass around, the liquid inside.
    if (c.dimension.getBlock(c.at([4, top - 1, 0])).typeId === `minecraft:${liquid}`) return;
    for (let x = -8; x < 88; x += 32) c.fill([x, -3, -7], [x + 31, top, 7], 'glass');
    for (let x = -7; x < 87; x += 32) c.fill([x, -2, -6], [Math.min(x + 31, 86), top - 1, 6], liquid);
  };
  const steer = (kind, where, more) => {
    const add = (name, press, extra = {}) =>
      scene(`${kind}${where}, ${name}`, 120, { kind, ...more, at: { 0: (c) => (say(c, name), press(c)), 60: (c) => (keys(0, 0)(c), c.order(c.rider, 'sprint off')), ...extra } });
    for (const [name, [forward, side]] of Object.entries(KEYS)) add(name, keys(forward, side));
    add('forward, sprinting', (c) => (keys(1, 0)(c), c.order(c.rider, 'sprint on')));
    add('forward, looks 90 aside at 20', keys(1, 0), { 20: (c) => c.order(c.rider, 'look 0 0') });
    add('no key, looks 90 aside', (c) => c.order(c.rider, 'look 0 0'));
    if (more.free) {
      add('forward, looks up 45', (c) => (c.order(c.rider, 'look -90 -45'), keys(1, 0)(c)));
      add('forward, looks down 45', (c) => (c.order(c.rider, 'look -90 45'), keys(1, 0)(c)));
      add('jump held', (c) => c.order(c.rider, 'jump 40'));
      add('forward, jump held', (c) => (keys(1, 0)(c), c.order(c.rider, 'jump 40')));
    }
  };
  const dry = [0, 1, 2, 3, 4, 5];
  for (const kind of ['horse', 'donkey', 'mule', 'zombie_horse', 'skeleton_horse', 'camel', 'camel_husk', 'strider', 'pig', 'nautilus']) steer(kind, '', { lanes: dry });
  steer('happy_ghast', '', { lanes: dry, free: true });
  for (const kind of ['nautilus', 'zombie_nautilus']) steer(kind, ' in water', { lanes: [6], build: basin('water', 10), from: [0, 4, 0], free: true });
  steer('strider', ' on lava', { lanes: [7], build: basin('lava', 0) });
  // The item that leads it in no hand, and in the hand with no key held.
  for (const kind of ['pig', 'strider']) {
    scene(`${kind}, nothing in the hand, forward`, 100, { kind, lanes: dry, at: { '-10': (c) => c.run(`replaceitem entity ${c.rider} slot.weapon.mainhand 0 air`, false), 0: keys(1, 0) } });
    scene(`${kind}, no key`, 100, { kind, lanes: dry });
    scene(`${kind}, the item used at 20`, 400, { kind, lanes: dry, at: { 20: (c) => (say(c, 'boost'), c.order(c.rider, 'use')), 60: (c) => c.order(c.rider, 'use') } });
  }
}

if (MODE === 'ground') {
  const GROUND = {
    slab: (c) => c.fill([6, 0, -4], [40, 0, 4], 'smooth_stone_slab'),
    block: (c) => c.fill([6, 0, -4], [40, 0, 4], 'stone'),
    'two blocks': (c) => c.fill([6, 0, -4], [12, 1, 4], 'stone'),
    'a block and a slab': (c) => (c.fill([6, 0, -4], [40, 0, 4], 'stone'), c.fill([6, 1, -4], [40, 1, 4], 'smooth_stone_slab')),
    stairs: (c) => { for (let i = 0; i < 5; i++) (c.run(`fill ${c.text([6 + i, i, -4])} ${c.text([6 + i, i, 4])} oak_stairs ["weirdo_direction"=0]`), c.fill([7 + i, i, -4], [24, i, 4], 'stone')); },
    fence: (c) => c.fill([6, 0, -4], [6, 0, 4], 'oak_fence'),
    carpet: (c) => c.fill([6, 0, -4], [40, 0, 4], 'white_carpet'),
    'one down': (c) => c.fill([6, -1, -4], [40, -1, 4], 'air'),
    'two down': (c) => c.fill([6, -2, -4], [40, -1, 4], 'air'),
    water: (c) => c.fill([6, -2, -4], [16, -1, 4], 'water'),
    ice: (c) => c.fill([4, -1, -4], [50, -1, 4], 'ice'),
    'blue ice': (c) => c.fill([4, -1, -4], [50, -1, 4], 'blue_ice'),
    slime: (c) => c.fill([4, -1, -4], [50, -1, 4], 'slime'),
    honey: (c) => c.fill([4, -1, -4], [50, -1, 4], 'honey_block'),
    'soul sand': (c) => c.fill([4, -1, -4], [50, -1, 4], 'soul_sand'),
    web: (c) => c.fill([6, 0, -4], [8, 2, 4], 'web'),
    berries: (c) => c.fill([6, 0, -4], [16, 0, 4], 'sweet_berry_bush'),
    'one block over the head': (c) => c.fill([6, 2, -4], [12, 2, 4], 'stone'),
  };
  for (const kind of ['horse', 'camel', 'strider', 'pig', 'skeleton_horse'])
    for (const [name, lay] of Object.entries(GROUND))
      scene(`${kind}, ${name}`, 110, { kind, build: (c) => (level(c), lay(c)), at: { 0: (c) => (say(c, name), keys(1, 0)(c)), 80: keys(0, 0) } });
}

if (MODE === 'off') {
  // Around the mount in [0, 0, 0], which looks east: right is south (+z), left north, behind west.
  const wall = (c, side, distance = 1) => {
    const [low, high] = { right: [[-3, 0, distance], [3, 2, distance + 1]], left: [[-3, 0, -distance - 1], [3, 2, -distance]],
      behind: [[-distance - 1, 0, -3], [-distance, 2, 3]], ahead: [[distance, 0, -3], [distance + 1, 2, 3]] }[side];
    c.fill(low, high, 'stone');
  };
  const pit = (depth) => (c) => c.fill([-3, -depth, 1], [3, -1, 5], 'air');
  const AROUND = {
    open: () => {},
    'wall right': (c) => wall(c, 'right'),
    'wall left': (c) => wall(c, 'left'),
    'walls right and left': (c) => (wall(c, 'right'), wall(c, 'left')),
    'walls right, left and behind': (c) => ['right', 'left', 'behind'].forEach((side) => wall(c, side)),
    'walls all around': (c) => ['right', 'left', 'behind', 'ahead'].forEach((side) => wall(c, side)),
    'walls two blocks away all around': (c) => ['right', 'left', 'behind', 'ahead'].forEach((side) => wall(c, side, 2)),
    'ceiling of 1 right': (c) => c.fill([-3, 1, 1], [3, 1, 5], 'stone'),
    'ceiling of 1.5 right': (c) => c.run(`fill ${c.text([-3, 1, 1])} ${c.text([3, 1, 5])} smooth_stone_slab ["minecraft:vertical_half"="top"]`),
    'one up right': (c) => c.fill([-3, 0, 1], [3, 0, 5], 'stone'),
    'two up right': (c) => c.fill([-3, 0, 1], [3, 1, 5], 'stone'),
    'one down right': pit(1),
    'two down right': pit(2),
    'three down right': pit(3),
    'four down right': (c) => (c.fill([-3, -4, 1], [3, -4, 5], 'air'), pit(3)(c)),
    'water right': (c) => c.fill([-3, -1, 1], [3, -1, 5], 'water'),
    'lava right': (c) => c.fill([-3, -1, 1], [3, -1, 5], 'lava'),
    'cactus right': (c) => (c.fill([-3, -1, 1], [3, -1, 5], 'sand'), [-2, 0, 2].forEach((x) => c.set([x, 0, 2], 'cactus'))),
  };
  const where = (c, t) => {
    const at = c.player(c.rider)?.location;
    if (!at) return;
    c.change('rider at', off(c, at));
    c.change('seated', !!riding(c.mount)?.getRiders().length);
  };
  const leave = (kind, name, build, { yaw = -90, way = (c) => c.order(c.rider, 'dismount') } = {}) =>
    scene(`${kind}, ${name}`, 34, { kind, yaw, build: (c) => (level(c), build(c)), each: where, at: { 0: (c) => (c.note('mount at', [...off(c, c.mount.location), round(c.mount.getRotation().y, 2)]), say(c, name), way(c)) } });
  for (const kind of ['horse', 'pig', 'camel', 'strider', 'boat', 'minecart', 'nautilus', 'happy_ghast']) {
    // A happy ghast is four blocks wide: the walls would stand in it.
    for (const [name, build] of Object.entries(kind === 'happy_ghast' ? {} : AROUND)) leave(kind, name, build);
    for (const yaw of [0, 45, 90, 180]) leave(kind, `open, it looks to ${yaw}`, () => {}, { yaw });
    leave(kind, 'open, the rider looks aside', () => {}, { way: (c) => (c.order(c.rider, 'look 0 0'), c.order(c.rider, 'dismount')) });
    leave(kind, 'open, by sneaking', () => {}, { way: (c) => c.order(c.rider, 'sneak on') });
    leave(kind, 'open, asked by the server', () => {}, { way: (c) => riding(c.mount).ejectRiders() });
  }
}

if (MODE === 'on') {
  const seen = (c) => c.change('on it', !!riding(c.mount)?.getRiders().length);
  // The rider stands `distance` west of the mount's middle and clicks at it.
  const click = (kind, name, distance, { build = () => {}, look = '-90 10', game = 'survival', held = 'air' } = {}) =>
    scene(`${kind}, ${name}`, 24, {
      kind, seated: false, each: seen, build: (c) => (level(c), build(c)),
      at: {
        '-20': (c) => (c.run(`gamemode ${game} ${c.rider}`, false), c.run(`replaceitem entity ${c.rider} slot.weapon.mainhand 0 ${held}`, false)),
        '-4': (c) => c.mount.teleport({ x: c.origin.x + 0.5, y: c.origin.y, z: c.origin.z + 0.5 }),
        '-16': (c) => c.run(`tp ${c.rider} ${round(c.origin.x + 0.5 - distance)} ${c.origin.y}.0 ${c.origin.z + 0.5} -90 0`),
        '-10': (c) => c.order(c.rider, `look ${look}`),
        0: (c) => (c.note('apart', round(c.mount.location.x - c.player(c.rider).location.x, 3)), say(c, name), c.order(c.rider, `interact-named ${c.mount.id}`)),
        12: (c) => riding(c.mount)?.ejectRiders(),
      },
    });
  for (const kind of ['horse', 'pig', 'boat', 'minecart']) {
    for (let distance = 1.5; distance <= 8.01; distance += 0.5) click(kind, `from ${distance}`, distance);
    for (const distance of [5, 5.5, 6, 6.5, 7]) click(kind, `from ${distance}, creative`, distance, { game: 'creative' });
    click(kind, 'from 2, turned away', 2, { look: '90 0' });
    click(kind, 'from 2, a lead in the hand', 2, { held: 'lead' });
    for (const [name, build] of Object.entries({
      glass: (c) => c.fill([-2, 0, -2], [-2, 2, 2], 'glass'), stone: (c) => c.fill([-2, 0, -2], [-2, 3, 2], 'stone'), 'a slab': (c) => c.fill([-2, 0, -2], [-2, 0, 2], 'smooth_stone_slab'),
      'one block': (c) => c.fill([-2, 0, -2], [-2, 0, 2], 'stone'), 'a fence': (c) => c.fill([-2, 0, -2], [-2, 0, 2], 'oak_fence'), leaves: (c) => c.fill([-2, 0, -2], [-2, 2, 2], 'oak_leaves'), 'tall grass': (c) => c.fill([-2, 0, -2], [-2, 0, 2], 'short_grass'),
    })) click(kind, `from 3, ${name} between`, 3, { build });
  }
}

if (MODE === 'falls') {
  const hurt = (c, t) => {
    tracks(c, t);
    const health = (e) => round(e?.getComponent('minecraft:health')?.currentValue ?? -1);
    c.change('health', [c.mount?.isValid ? health(c.mount) : 'gone', health(c.player(c.rider))]);
    c.change('seated', c.mount?.isValid && !!riding(c.mount)?.getRiders().length);
  };
  // A platform that goes from under it.
  const drop = (kind, height, name = `falls ${height}`, more = {}) =>
    scene(`${kind}, ${name}`, 90, {
      kind, from: [0, height, 0], each: hurt, build: (c) => (level(c), c.fill([-6, height - 1, -4], [4, height - 1, 4], 'stone')),
      at: { 0: (c) => (say(c, name), c.fill([-6, height - 1, -4], [4, height - 1, 4], 'air')), ...more },
    });
  for (const kind of ['horse', 'donkey', 'skeleton_horse', 'camel', 'pig', 'strider', 'llama', 'nautilus', 'boat', 'minecart'])
    for (const height of [3, 4, 5, 6, 8, 10, 15]) drop(kind, height);
  for (const kind of ['horse', 'pig']) {
    drop(kind, 10, 'falls 10, gets off after 6 ticks', { 6: (c) => c.order(c.rider, 'dismount') });
    scene(`${kind}, dies under its rider`, 60, { kind, each: hurt, at: { 0: (c) => (say(c, 'dies'), c.mount.kill()) } });
    scene(`${kind}, is hurt under its rider`, 60, { kind, each: hurt, at: { 0: (c) => (say(c, 'hurt'), c.mount.applyDamage(2, { cause: 'entityAttack', damagingEntity: c.player(RIDERS.find((name) => name !== c.rider)) })) } });
    scene(`${kind}, its rider is hurt`, 60, { kind, each: hurt, at: { 0: (c) => (say(c, 'rider hurt'), c.player(c.rider).applyDamage(2, { cause: 'entityAttack', damagingEntity: c.mount })) } });
  }
}

if (MODE === 'temper') {
  // Untamed mounts, ridden again and again until they are tame: how long each ride lasts and which one tames.
  for (let n = 0; n < 5; n++)
    for (const [kind, spawn] of [['horse', 'minecraft:spawn_adult'], ['donkey', 'minecraft:spawn_adult'], ['llama', 'minecraft:spawn_adult'], ['mule', 'minecraft:spawn_adult'], ['zombie_horse', 'minecraft:spawn_adult'], ['horse fed 3 apples', 'minecraft:spawn_adult'], ['llama fed 2 wheat', 'minecraft:spawn_adult'], ['horse fed 10 sugar', 'minecraft:spawn_adult']]) {
      const [name] = kind.split(' ');
      const [, amount, food] = kind.match(/fed (\d+) (\w+)/) ?? [];
      scene(`${kind} ${n}`, 1300, {
        kind: name, seated: false,
        at: {
          '-30': (c) => {
            c.mount?.remove();
            c.run(`summon ${name} ${c.origin.x + 0.5} ${c.origin.y} ${c.origin.z + 0.5} -90 0 ${spawn}`);
            [c.mount] = c.dimension.getEntities({ type: `minecraft:${name}`, location: c.at([0, 0, 0]), maxDistance: 5 });
            c.fill([-2, 0, -2], [3, 3, 2], 'barrier').fill([-1, 0, -1], [2, 2, 1], 'air');
            c.run(`tp ${c.rider} ${c.text([-0.5, 0, 0.5])} -90 0`);
            c.run(`replaceitem entity ${c.rider} slot.weapon.mainhand 0 air`, false);
            if (food) c.run(`replaceitem entity ${c.rider} slot.weapon.mainhand 0 ${food.replace('apples', 'apple')} ${amount}`, false);
          },
          // It stays without a saddle.
          '-26': () => {},
          0: (c) => (c.wait = 0),
        },
        each(c, t) {
          if (t < START || !c.mount?.isValid || c.done) return;
          const tame = c.mount.getComponent('minecraft:is_tamed') !== undefined;
          const on = !!riding(c.mount)?.getRiders().length;
          c.change('on it', on);
          c.change('tame', tame);
          if (tame) return void (c.done = true);
          if (food && c.fed !== Number(amount)) {
            if (t % 8 === 0) (c.order(c.rider, `interact-named ${c.mount.id}`), (c.fed = (c.fed ?? 0) + 1));
            return;
          }
          if (on) return void (c.wait = t + 8);
          if (t >= c.wait) ((c.wait = t + 12), c.order(c.rider, `interact-named ${c.mount.id}`));
        },
        more: { over: (c) => c.done },
      });
    }
}

if (MODE === 'report') {
  // What the client says of its mount's place: so many thousandths off, on the three axes.
  const OFF = { '0.05 ahead': [50, 0, 0], '0.1 ahead': [100, 0, 0], '0.15 ahead': [150, 0, 0], '0.3 ahead': [300, 0, 0], '0.5 ahead': [500, 0, 0], '0.7 ahead': [700, 0, 0], '1 ahead': [1000, 0, 0], '3 ahead': [3000, 0, 0],
    '0.05 aside': [0, 0, 50], '0.3 aside': [0, 0, 300], '1 aside': [0, 0, 1000], '0.05 up': [0, 50, 0], '0.3 up': [0, 300, 0], '1 up': [0, 1000, 0] };
  for (const kind of ['horse', 'camel', 'strider', 'happy_ghast'])
    for (const [name, [x, y, z]] of Object.entries(OFF))
      for (const walks of [false, true])
        scene(`${kind}, ${name}${walks ? ', walking' : ''}`, 80, {
          kind, report: 'ride server 0 0 0',
          at: { 0: (c) => (say(c, name), c.order(c.rider, `ride server ${x} ${y} ${z}`), walks && keys(1, 0)(c)), 60: (c) => (c.order(c.rider, 'ride server 0 0 0'), keys(0, 0)(c)) },
        });
}

if (MODE === 'silent') {
  for (const kind of ['horse', 'camel', 'strider', 'pig', 'happy_ghast', 'boat'])
    for (const ticks of [1, 2, 5, 10, 20, 40, 80])
      scene(`${kind}, silent for ${ticks}`, 160, { kind, at: { 0: (c) => (say(c, 'forward'), keys(1, 0)(c)), 30: (c) => (say(c, `silent ${ticks}`), c.order(c.rider, `pause ${ticks}`)), 130: keys(0, 0) } });
}

if (MODE === 'seats') {
  // One to five riders, one after the other; then the first gets off, and the next holds forward.
  const everybody = (c, act) => RIDERS.slice(0, 5).forEach((name, n) => act(name, n));
  const seats = (c) => {
    const riders = riding(c.mount)?.getRiders() ?? [];
    c.change('riders', riders.map((r) => [r.name ?? r.typeId.slice(10), ...['x', 'y', 'z'].map((axis) => round(r.location[axis] - c.mount.location[axis], 3))]));
    tracks(c);
  };
  for (const kind of ['boat', 'camel', 'happy_ghast', 'camel_husk', 'horse'])
    scene(`${kind}, five want on`, 420, {
      kind, seated: false, lanes: [0], each: seats, build: level,
      at: {
        '-34': (c) => everybody(c, (name, n) => (c.run(`tp ${name} ${c.text([-2.5, 0, n - 1.5])} -90 0`), c.order(name, 'ride server 3000 3000 3000'), c.order(name, 'move 0 0'))),
        ...Object.fromEntries([0, 1, 2, 3, 4].map((n) => [20 * n, (c) => (say(c, `${n} gets on`), c.note(`${n} gets on`, riding(c.mount).addRider(c.player(RIDERS[n]))))])),
        120: (c) => (say(c, 'the first holds forward'), c.order(RIDERS[0], 'move 1 0')),
        150: (c) => c.order(RIDERS[0], 'move 0 0'),
        170: (c) => (say(c, 'the second holds forward'), c.order(RIDERS[1], 'move 1 0')),
        200: (c) => c.order(RIDERS[1], 'move 0 0'),
        220: (c) => (say(c, 'the first gets off'), c.order(RIDERS[0], 'dismount')),
        250: (c) => (say(c, 'the second holds forward again'), c.order(RIDERS[1], 'move 1 0')),
        280: (c) => c.order(RIDERS[1], 'move 0 0'),
        300: (c) => (say(c, 'the first gets on again'), c.note('the first gets on again', riding(c.mount).addRider(c.player(RIDERS[0])))),
        340: (c) => everybody(c, (name) => c.order(name, 'dismount')),
        380: (c) => c.note('left', riding(c.mount).getRiders().length),
      },
    });
}
