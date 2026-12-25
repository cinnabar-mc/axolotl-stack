// What V2 to V6 left of minecarts and boats (M11), and who boards and gets out (M10 of the technical list).
//   board   every kind of mob beside an empty minecart and an empty boat: whether it gets in, after how long, and again after it was put out; grown ones and children;
//           a cart that comes past at 0.1 to 0.4; an activator rail under a cart with a mob; how many a boat takes
//   meet    two carts on one rail at each pair of speeds; a chest, hopper and TNT minecart against a plain one; one that stands
//   hopper  a hopper minecart and items at 0 to 1.6 blocks from its middle, beside, over and under it; a chest one to three blocks above it
//   power   a TNT minecart set off at speeds from 0 to 0.4, in a block of dirt: how much is gone; by a hit, by fire, by another explosion
import { system } from '@minecraft/server';
import { shared } from './shared.js';

const { mode } = shared;
const round = (n, digits = 4) => Math.round(n * 10 ** digits) / 10 ** digits;
const off = (c, { x, y, z }) => [round(x - c.origin.x), round(y - c.origin.y), round(z - c.origin.z)];
const RAIL = (kind = 'rail') => `${kind} ["rail_direction"=1]`;
const seated = (e) => e?.isValid && (e.getComponent('minecraft:rideable')?.getRiders() ?? []).map((one) => one.typeId.slice(10));
const layouts = { board: { spacing: 8, columns: 14 }, meet: { spacing: 16, columns: 7 }, hopper: { spacing: 6, columns: 16 }, power: { spacing: 24, columns: 5, y: -40 } };
export const options = { settle: 40, first: [8, 8], time: 'midnight', rules: ['naturalregeneration false'], ...layouts[mode] };
export const scenarios = {};

if (mode === 'board') {
  const GROWN = { cow: 'minecraft:ageable_grow_up', pig: 'minecraft:spawn_adult', sheep: 'minecraft:ageable_grow_up', chicken: 'minecraft:spawn_adult', wolf: 'minecraft:ageable_grow_up', cat: 'minecraft:ageable_grow_up',
    horse: 'minecraft:spawn_adult', llama: 'minecraft:spawn_adult', zombie: 'minecraft:as_adult', husk: 'minecraft:as_adult', drowned: 'minecraft:as_adult', fox: 'minecraft:ageable_grow_up', goat: 'minecraft:ageable_grow_up', camel: 'minecraft:spawn_adult' };
  const KINDS = ['cow', 'pig', 'sheep', 'chicken', 'wolf', 'cat', 'horse', 'llama', 'camel', 'fox', 'goat', 'rabbit', 'bee', 'parrot', 'frog', 'turtle', 'squid', 'cod', 'axolotl', 'dolphin', 'bat', 'zombie', 'husk', 'drowned', 'skeleton', 'creeper', 'spider', 'cave_spider', 'enderman', 'witch',
    'slime', 'magma_cube', 'blaze', 'silverfish', 'endermite', 'guardian', 'shulker', 'piglin', 'hoglin', 'ravager', 'pillager', 'vindicator', 'evocation_illager', 'vex', 'phantom', 'villager_v2', 'wandering_trader', 'iron_golem', 'snow_golem', 'copper_golem', 'allay', 'armadillo', 'sniffer', 'warden', 'strider', 'polar_bear', 'panda', 'breeze'];
  const pen = (c) => c.fill([-2, 0, -2], [2, 5, 2], 'glass').fill([-1, 0, -1], [1, 4, 1], 'air');
  for (const vehicle of ['minecart', 'boat'])
    for (const kind of KINDS)
      scenarios[`${kind} beside a ${vehicle}`] = {
        ticks: 420,
        build: (c) => (pen(c), vehicle === 'minecart' && c.run(`setblock ${c.text([0, 0, 0])} ${RAIL()}`)),
        at: {
          0: (c) => (c.summon(vehicle, [0, 0, 0]), ([c.vehicle] = c.entities([[-1, 0, -1], [1, 3, 1]]))),
          // Its box reaches into the vehicle's from the start.
          10(c) {
            const { x, y, z } = c.at([1.2, 0, 0.5]);
            c.run(`summon ${kind === 'villager_v2' ? 'villager' : kind} ${x} ${y} ${z} 90 0 ${GROWN[kind] ?? ''}`.trim());
            c.mob = c.entities([[-1, 0, -1], [1, 4, 1]]).find((e) => e !== c.vehicle && e.typeId === `minecraft:${kind}`);
            c.note('there', !!c.mob);
          },
        },
        each(c, t) {
          if (t < 10) return;
          const on = seated(c.vehicle);
          c.change('in it', on === false ? 'gone' : on);
          if (on?.length && c.since === undefined) c.since = t;
          // Put out once, 60 ticks after it got in.
          if (c.since !== undefined && t === c.since + 60) (c.note('put out', on), c.vehicle.getComponent('minecraft:rideable')?.ejectRiders());
          if (t % 20 === 0 && c.mob?.isValid) c.change('mob at', off(c, c.mob.location).map((n) => round(n, 1)));
        },
      };
  for (const speed of [0.05, 0.1, 0.2, 0.3, 0.4])
    for (const kind of ['cow', 'zombie'])
      scenarios[`a cart comes at ${speed}, a ${kind} on the rail`] = {
        ticks: 160,
        build(c) { for (let x = -3; x <= 3; x++) c.run(`setblock ${c.text([x, 0, 4])} ${RAIL()}`); },
        at: {
          0: (c) => (c.summon('minecart', [-3, 0, 4]), c.summon(kind, [1, 0, 4], `0 0 ${GROWN[kind]}`), (c.all = c.entities([[-3, 0, 3], [3, 3, 5]]))),
          2: (c) => ((c.vehicle = c.all.find((e) => e.typeId === 'minecraft:minecart')), (c.mob = c.all.find((e) => e !== c.vehicle)), c.mob?.addEffect('slowness', 2000, { amplifier: 254, showParticles: false })),
          10: (c) => c.vehicle?.applyImpulse({ x: speed, y: 0, z: 0 }),
        },
        each: (c) => (c.change('in it', seated(c.vehicle) || []), c.vehicle?.isValid && c.change('cart', off(c, c.vehicle.location)), c.mob?.isValid && c.change('mob', off(c, c.mob.location))),
      };
  for (const [name, rail, power] of [['an activator rail with power', 'activator_rail', true], ['an activator rail without', 'activator_rail', false], ['a detector rail', 'detector_rail', false]])
    scenarios[`a pig in a cart on ${name}`] = {
      ticks: 200,
      build: (c) => (c.run(`setblock ${c.text([0, 0, 0])} ${RAIL(rail)}`), pen(c), c.run(`setblock ${c.text([0, 0, 0])} ${RAIL(rail)}`)),
      at: {
        0: (c) => (c.summon('minecart', [0, 0, 0]), ([c.vehicle] = c.entities([[-1, 0, -1], [1, 3, 1]]))),
        5: (c) => c.vehicle.getComponent('minecraft:rideable').addRider(c.dimension.spawnEntity('minecraft:pig', c.vehicle.location)),
        40: (c) => power && c.set([0, -1, 0], 'redstone_block'),
      },
      each: (c) => (c.change('in it', seated(c.vehicle) || []), c.change('rail', c.describe([0, 0, 0]))),
    };
  scenarios['a boat and five pigs'] = {
    ticks: 300,
    build: pen,
    at: { 0: (c) => (c.summon('boat', [0, 0, 0]), ([c.vehicle] = c.entities([[-1, 0, -1], [1, 3, 1]]))), 10: (c) => { for (let i = 0; i < 5; i++) c.summon('pig', [1, 0, i % 3 - 1], '0 0 minecraft:spawn_adult'); } },
    each: (c) => c.change('in it', seated(c.vehicle) || []),
  };
}

if (mode === 'meet') {
  const pair = (name, kinds, speeds, push = 20) => {
    scenarios[name] = {
      ticks: 120,
      build(c) { for (let x = -6; x <= 6; x++) c.run(`setblock ${c.text([x, 0, 0])} ${RAIL()}`); },
      at: {
        0(c) {
          c.carts = [[-4, kinds[0]], [4, kinds[1]]].map(([x, kind]) => (c.summon(kind, [x, 0, 0]), c.entities([[x, 0, 0], [x, 1, 0]]).find((e) => e.typeId === `minecraft:${kind}`)));
        },
        [push]: (c) => c.carts.forEach((cart, i) => speeds[i] && cart?.applyImpulse({ x: speeds[i], y: 0, z: 0 })),
      },
      each: (c, t) => t > push - 3 && c.carts.forEach((cart, i) => c.change(`cart ${i}`, cart?.isValid ? [...off(c, cart.location).slice(0, 2), round(cart.getVelocity().x)] : 'gone')),
    };
  };
  for (const a of [0.1, 0.2, 0.3, 0.4]) for (const b of [0, -0.1, -0.2, -0.3, -0.4]) pair(`${a} against ${b}`, ['minecart', 'minecart'], [a, b]);
  for (const kind of ['chest_minecart', 'hopper_minecart', 'tnt_minecart', 'command_block_minecart']) (pair(`a minecart at 0.4 against a ${kind} that stands`, ['minecart', kind], [0.4, 0]), pair(`a ${kind} at 0.4 against a minecart that stands`, [kind, 'minecart'], [0.4, 0]));
  // One behind the other, the faster one from behind.
  for (const [a, b] of [[0.4, 0.1], [0.4, 0.2], [0.3, 0.2]]) pair(`${a} behind ${b}`, ['minecart', 'minecart'], [a, b]);
}

if (mode === 'hopper') {
  const reach = (name, [dx, dy, dz], more = {}) => {
    scenarios[name] = {
      ticks: 60,
      build: (c) => (c.fill([-2, 0, -2], [3, 4, 2], 'air'), c.run(`setblock ${c.text([0, 0, 0])} ${RAIL()}`), more.build?.(c)),
      at: {
        0: (c) => (c.summon('hopper_minecart', [0, 0, 0]), (c.cart = c.entities([[0, 0, 0], [0, 1, 0]]).find((e) => e.typeId === 'minecraft:hopper_minecart'))),
        10(c) {
          if (more.no_item) return;
          const { x, y, z } = c.cart.location;
          c.item1 = c.dimension.spawnItem(c.item('stone', 5), { x: x + dx, y: y + dy, z: z + dz });
          c.item1.clearVelocity();
        },
      },
      each(c, t) {
        if (t < 9) return;
        const box = c.cart?.isValid && c.cart.getComponent('minecraft:inventory')?.container;
        c.change('holds', box ? Array.from({ length: box.size }, (_, i) => box.getItem(i)?.amount ?? 0) : 'gone');
        c.change('item', c.item1?.isValid ? [...off(c, c.item1.location), c.stackOf(c.item1)] : 'gone');
        more.each?.(c, t);
      },
    };
  };
  for (let d = 0; d <= 1.61; d += 0.1) (reach(`an item ${round(d, 1)} along the rail`, [d, 0.1, 0]), reach(`an item ${round(d, 1)} beside it`, [0, 0.1, d]));
  for (let h = -0.5; h <= 2.01; h += 0.25) reach(`an item ${round(h, 2)} above its feet`, [0, h, 0]);
  for (const height of [1, 2, 3])
    reach(`a chest ${height} above it`, [0, 0, 0], {
      no_item: true, build: (c) => (c.set([0, height, 0], 'chest'), c.put([0, height, 0], 0, 'stone', 5)),
      each: (c) => c.change('chest', c.container([0, height, 0])?.getItem(0)?.amount ?? 0),
    });
  for (const block of ['hopper', 'chest', 'dropper']) reach(`it stands over a ${block} two below`, [0, 0, 0], {
    no_item: true, build: (c) => (c.set([0, -2, 0], block)), each: (c, t) => (t === 12 && c.cart.getComponent('minecraft:inventory').container.setItem(0, c.item('stone', 5)), c.change('below', c.container([0, -2, 0])?.getItem(0)?.amount ?? 0)),
  });
}

if (mode === 'power') {
  const gone = (c) => {
    let n = 0;
    for (let x = -7; x <= 7; x++) for (let y = -7; y <= 7; y++) for (let z = -7; z <= 7; z++) if (c.block([x, y, z])?.typeId === 'minecraft:air') n++;
    return n;
  };
  const blast = (name, act, { speed = 0, ticks = 160, kind = 'tnt_minecart' } = {}) => {
    // Counting 3,375 blocks takes a while: one scene every third tick.
    const count = ticks + 3 * Object.keys(scenarios).length;
    scenarios[name] = {
      ticks: count + 2,
      // A tunnel through a block of dirt.
      build(c) {
        c.fill([-7, -7, -7], [7, 7, 7], 'dirt').fill([-7, 0, 0], [7, 1, 0], 'air');
        for (let x = -7; x <= 7; x++) c.run(`setblock ${c.text([x, 0, 0])} ${RAIL()}`);
      },
      at: {
        0(c) {
          c.summon(kind, [speed ? -6 : 0, 0, 0]);
          c.cart = c.entities([[-7, 0, 0], [7, 1, 0]]).find((e) => e.typeId === `minecraft:${kind}`);
        },
        10: (c) => speed && c.cart.applyImpulse({ x: speed, y: 0, z: 0 }),
        [speed ? 10 + Math.floor(4 / Math.min(speed, 0.4)) : 20]: act,
        // Before it, 30 cells of the tunnel are open or hold rails.
        [count]: (c) => c.note('open after', gone(c)),
      },
      each: (c) => c.change('cart', c.cart?.isValid ? [...off(c, c.cart.location).slice(0, 2), round(c.cart.getVelocity().x)] : `gone at ${system.currentTick - (c.began ??= system.currentTick - c.t)}`),
    };
  };
  const powered = (c) => { for (let x = -7; x <= 7; x++) (c.run(`setblock ${c.text([x, -1, 0])} redstone_block`), c.run(`setblock ${c.text([x, 0, 0])} activator_rail ["rail_direction"=1,"rail_data_bit"=true]`)); };
  for (const speed of [0, 0.1, 0.2, 0.3, 0.4]) for (const n of [1, 2]) blast(`lit by a rail at ${speed}, ${n}`, powered, { speed });
  for (const n of [1, 2]) {
    blast(`killed, ${n}`, (c) => c.cart.kill());
    blast(`set on fire, ${n}`, (c) => c.cart.setOnFire(20), { ticks: 260 });
    blast(`hurt by an explosion, ${n}`, (c) => c.cart.applyDamage(5, { cause: 'entityExplosion' }));
    blast(`hurt by a hit of 1, ${n}`, (c) => c.cart.applyDamage(1, { cause: 'entityAttack' }));
    blast(`plain TNT, ${n}`, (c) => c.dimension.spawnEntity('minecraft:tnt', c.at([0.5, 0, 0.5])), { kind: 'minecart' });
    blast(`an explosion of 3, ${n}`, (c) => (c.cart.remove(), c.dimension.createExplosion(c.at([0.5, 0.5, 0.5]), 3, { breaksBlocks: true })));
    blast(`an explosion of 4, ${n}`, (c) => (c.cart.remove(), c.dimension.createExplosion(c.at([0.5, 0.5, 0.5]), 4, { breaksBlocks: true })));
  }
}
