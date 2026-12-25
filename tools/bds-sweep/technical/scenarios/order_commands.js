// X1: where in a tick impulse and chain command blocks run (see order_commands.py). Every block counts `seq` up and notes it with the tick `now`.
import { world } from '@minecraft/server';
import { shared } from './shared.js';

const { part } = shared;
const board = () => world.scoreboard.getObjective('t') ?? world.scoreboard.addObjective('t', 't');
const read = (name) => {
  try {
    return board().getScore(name);
  } catch (error) {
    return undefined;
  }
};
const zero = (c, names) => names.forEach((name) => c.run(`scoreboard players set ${name} t 0`));
const load = (c, name, at) => c.run(`structure load tech:${name} ${c.text(at)}`);
const next = (c, t) => (c.run('scoreboard players set seq t 0'), c.run(`scoreboard players set now t ${t}`));
export const scenarios = {};
export const options = { settle: 40, rules: ['sendcommandfeedback false'], areas: [[0, 16, 79, 63]] };

if (part === 'power') {
  const { at, instruments, names, origin, first, last, shift } = shared;
  const ticks = Array.from({ length: last - first + 1 }, (_, i) => first + i);
  // Layers of eight by eight over the machines, two blocks apart.
  const place = (i) => [2 * (i % 8), 14 + 3 * Math.floor(i / 64), 2 * Math.floor((i % 64) / 8)];
  const WAYS = ['block0', 'block4', 'lever0', 'lever4', 'repeater0', 'repeater4', 'block-later0', 'block-later4'];
  const way = (i) => [2 + 6 * (i % 2), 22, 1 + 4 * Math.floor(i / 2)];
  scenarios.power = {
    origin,
    ticks: 140,
    build(c) {
      board();
      zero(c, ['seq', 'now', 'armed', 'ready', 'direct', ...instruments.flatMap((who) => names.map((name) => `${who}.${name}`))]);
      zero(c, ticks.flatMap((tick) => names.map((name) => `imp${tick}.${name}`)));
      load(c, 'see_block_here', [8, 0, 15]);
      load(c, 'see_block_west', [-8, 0, 8]);
      load(c, 'see_block_east', [24, 0, 8]);
      c.set([6, 0, 1], 'unpowered_repeater', { 'minecraft:cardinal_direction': 'west', repeater_delay: 1 });
      c.set(at.lamp, 'redstone_lamp');
      c.set([1, 0, 4], 'piston', { facing_direction: 1 });
      c.set(at.left, 'stone');
      c.set(at.furnace, 'furnace');
      c.set([7, 0, 4], 'hopper', { facing_direction: 0 });
      c.fill([9, 0, 3], [12, 0, 5], 'glass');
      c.set([10, 0, 4], 'air');
      c.set(at.water, 'air');
      for (const name of ['wheat1', 'wheat2', 'wheat3']) {
        const [x, y, z] = at[name];
        c.set([x, y - 1, z], 'farmland', { moisturized_amount: 7 });
        c.set([x, y, z], 'wheat', { growth: 0 });
      }
      c.set(at.plate, 'wooden_pressure_plate');
      ticks.forEach((tick, i) => load(c, `imp${tick}`, place(i)));
      WAYS.forEach((name, i) => {
        const [x, y, z] = way(i);
        load(c, name, [x, y, z]);
        c.set([x + 1, y - 1, z], 'stone');
        c.set([x + 2, y - 1, z], 'stone');
        if (name.startsWith('lever')) c.set([x + 1, y, z], 'lever', { lever_direction: 'up_north_south', open_bit: false });
        // It leads west, into the block.
        if (name.startsWith('repeater')) c.set([x + 1, y, z], 'unpowered_repeater', { 'minecraft:cardinal_direction': 'east', repeater_delay: 0 });
      });
    },
    at: {
      [4 + shift](c) {
        c.run('scoreboard players set armed t 1');
        c.set(at.coral, 'tube_coral_block');
        c.set(at.sand, 'sand');
        c.set([5, 0, 1], 'redstone_block');
        c.set([0, 0, 4], 'redstone_block');
        c.put(at.furnace, 0, 'raw_iron', 1);
        c.put(at.furnace, 1, 'coal', 1);
        c.drop([7, 3, 4], 'stone');
        c.set([10, 0, 4], 'water');
        c.set([10, 1, 4], 'glass');
        c.summon('tnt', at.tnt);
        c.run('gamerule randomtickspeed 400');
        c.drop([10, 2, 1], 'stone');
        c.run('scoreboard players set ready t 1');
      },
      // An even and an odd tick: the circuit works every second one.
      ...Object.fromEntries([80, 111].map((tick) => [tick, (c) => {
        c.note('power', tick);
        WAYS.forEach((name, i) => {
          const [x, y, z] = way(i);
          if (name.startsWith('block')) c.set([x + 1, y, z], 'redstone_block');
          if (name.startsWith('lever')) c.set([x + 1, y, z], 'lever', { lever_direction: 'up_north_south', open_bit: true });
          if (name.startsWith('repeater')) c.set([x + 2, y, z], 'redstone_block');
        });
      }])),
      96: (c) => WAYS.forEach((name, i) => {
        const [x, y, z] = way(i);
        if (name.startsWith('block')) c.set([x + 1, y, z], 'air');
        if (name.startsWith('lever')) c.set([x + 1, y, z], 'lever', { lever_direction: 'up_north_south', open_bit: false });
        if (name.startsWith('repeater')) c.set([x + 2, y, z], 'air');
      }),
    },
    each(c, t) {
      if (t > 0) c.change('order', ['script', 'function', 'block_here', 'block_west', 'block_east'].map((who) => [read(`order.${who}`), who]).sort((a, b) => a[0] - b[0]).map((x) => x[1]).join(' '));
      for (const name of names) for (const who of instruments) {
        const seen = read(`${who}.${name}`);
        if (seen) c.change(`${name} ${who}`, seen);
      }
      for (const tick of ticks) {
        const runs = read(`imp${tick}.runs`);
        // [runs, tick it ran in, its turn, the repeating block's turn, what it saw]
        if (runs) c.change(`impulse powered at ${tick}`, [runs, read(`imp${tick}.now`), names.filter((name) => read(`imp${tick}.${name}`))]);
        if (runs && read(`imp${tick}.now`) === t - 1) c.change(`turn of ${tick}`, [read(`imp${tick}.seq`), 'here', read('order.block_here')]);
      }
      for (const name of WAYS.flatMap((way) => [way, `${way}c`, `${way}d`])) {
        const runs = read(`${name}.runs`);
        if (runs) c.change(name, [runs, read(`${name}.now`), read(`${name}.seq`)]);
      }
      next(c, t);
      // The tick after its power is known, each block gets its own.
      const i = ticks.indexOf(t);
      if (i >= 0) c.set([place(i)[0], place(i)[1] - 1, place(i)[2]], 'redstone_block');
      c.run('function tech/see_script');
    },
  };
}
if (part === 'eight') {
  const { spots, set } = shared;
  const KINDS = ['every', 'fifth', 'impulse'];
  Object.assign(options, { stop: 160, first: [32, 32] });
  scenarios.eight = {
    origin: [32, -60, 32],
    ticks: 240,
    build(c) {
      board();
      zero(c, ['seq', 'now']);
      KINDS.forEach((kind, k) => {
        for (const n of set) load(c, `${kind}${n}`, [spots[n][0] + (k === 1 ? 1 : 0), spots[n][1], spots[n][2] + (k === 2 ? 1 : 0)]);
      });
      c.note('set in the order', set);
    },
    each(c, t) {
      for (const kind of KINDS) {
        const all = spots.map((_, n) => [read(`${kind}${n}.seq`), n, read(`${kind}${n}.now`)]);
        const latest = Math.max(...all.map(([, , now]) => now ?? -1));
        if (latest < 0 || latest !== t - 1) continue;
        const ran = all.filter(([, , now]) => now === latest).sort((a, b) => a[0] - b[0]).map(([, n]) => n);
        c.change(`${kind} order`, ran.join(' '));
      }
      next(c, t);
      // The impulse blocks get their power in one tick, every 20 ticks, in the order of their numbers.
      const power = (name) => spots.forEach(([x, y, z]) => c.set([x, y - (y ? 1 : 0), z + (y ? 1 : 2)], name));
      if (t % 20 === 5) power('redstone_block');
      if (t % 20 === 15) power('air');
    },
  };
}
if (part === 'few') {
  // A chunk each, the blocks set in the order of their numbers.
  Object.assign(options, { areas: [[16, 16, 159, 47]] });
  for (let count = 2; count < 10; count++) {
    const names = Array.from({ length: count }, (_, n) => `few${count}-${n}`);
    scenarios[`${count} blocks`] = {
      origin: [16 * count, -60, 32],
      ticks: 100,
      build: (c) => (board(), zero(c, ['seq', 'now']), names.forEach((name, n) => load(c, name, [1 + 4 * (n % 4), 0, 1 + 4 * Math.floor(n / 4)]))),
      each(c, t) {
        const ran = names.filter((name) => read(`${name}.now`) === t - 1);
        if (ran.length) c.note('order', ran.sort((a, b) => read(`${a}.seq`) - read(`${b}.seq`)).map((name) => +name.split('-')[1]).join(' '));
        // One counter for all chunks.
        if (count === 9) next(c, t);
      },
    };
  }
}
if (part === 'border') {
  // The border lies between x 47 and 48: 15 and 16 of a cell at 32.
  scenarios.border = {
    origin: [32, -60, 32],
    ticks: 240,
    build(c) {
      board();
      zero(c, ['seq', 'now']);
      // The head and one chain block here, two over there; and the other way round.
      [0, 1, 2, 3].forEach((n) => (load(c, `east${n}`, [14 + n, 0, 4]), load(c, `west${n}`, [17 - n, 0, 8])));
      load(c, 'here', [8, 0, 12]);
      load(c, 'there', [24, 0, 12]);
    },
    each(c, t) {
      const all = ['here', 'there', ...[0, 1, 2, 3].flatMap((n) => [`east${n}`, `west${n}`])];
      if (t > 1) c.change('order', all.filter((name) => read(`${name}.now`) === t - 1).sort((a, b) => read(`${a}.seq`) - read(`${b}.seq`)).join(' '));
      next(c, t);
    },
  };
}
