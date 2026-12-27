// Wild mounts: where their temper starts, what food adds, how long they carry a player, what a throw adds, and what tames.
import { attempt, board, has, rider, save, spot, tame } from './lib.js';

const KINDS = ['horse', 'donkey', 'mule', 'llama', 'trader_llama', 'zombie_horse'];
const FOOD = { llama: 'wheat', trader_llama: 'wheat', zombie_horse: 'red_mushroom' };
// Pens of 6 x 6 in an arena of 32 x 32, a mount in each.
const PENS = [];
for (const x of [2, 13, 24]) for (const z of [2, 13, 24]) PENS.push([x, z]);

// Every ride of a mount until it is tame: [tick it began, tick it ended, tamed].
const rides = (kind) => ({
  size: [32, 6, 32],
  repeat: 4,
  build: (a) => {
    for (const at of [10, 21]) {
      a.fill([at, 0, 0], [at, 3, 31], 'barrier');
      a.fill([0, 0, at], [31, 3, at], 'barrier');
    }
  },
  run: async (a) => {
    const seats = [];
    for (const [x, z] of PENS) {
      const mount = await a.grown(kind, [x + 2, 0, z + 2], { label: 'mount' });
      seats.push([mount, a.player([x, 0, z])]);
    }
    await a.wait(5);
    save(a, `${kind}${a.serial}before`, [0, 0, 0], [31, 5, 31]);
    await Promise.all(seats.map(async ([mount, player], n) => {
      const all = [];
      for (let ride = 0; ride < 25; ride++) {
        board(mount, player);
        const from = a.t;
        await a.wait(1);
        if (!rider(mount)) break;
        const path = [];
        while (rider(mount) && !has(mount, 'is_tamed') && a.t < 2300) {
          if (path.length < 60) path.push(spot(a, mount, 3));
          await a.wait(1);
        }
        const tamed = has(mount, 'is_tamed');
        all.push([from, a.t, tamed]);
        if (ride === 0) {
          a.note('path', [n, path]);
          // The temper right after the first throw.
          if (!tamed) save(a, `${kind}${a.serial}after${n}`, [PENS[n][0] - 2, 0, PENS[n][1] - 2], [PENS[n][0] + 7, 5, PENS[n][1] + 7]);
        }
        if (tamed || a.t >= 2300) break;
        await a.wait(8);
      }
      a.note('rides', [n, all]);
    }));
  },
});

// One food at a time, the temper saved between.
const fed = (kind, foods) => ({
  run: async (a) => {
    const player = a.player([2, 0, 2]);
    const mount = await a.grown(kind, [8, 0, 8], { label: 'mount' });
    await a.wait(5);
    let n = 0;
    const whole = [[0, 0, 0], [15, 5, 15]];
    save(a, `${kind}fed${a.serial}n${n}`, ...whole);
    for (const food of foods) for (let i = 0; i < 2; i++) {
      a.hold(player, a.item(food, 10));
      await a.wait(3);
      const took = player.interactWithEntity(mount);
      await a.wait(3);
      const left = attempt(() => player.getComponent('minecraft:inventory').container.getItem(0)?.amount) ?? 0;
      save(a, `${kind}fed${a.serial}n${++n}`, ...whole);
      a.note('fed', [food, took, 10 - left, n, rider(mount)]);
      if (rider(mount)) (attempt(() => mount.getComponent('minecraft:rideable').ejectRiders()), await a.wait(5));
      await a.wait(12);
    }
    // To the top, then hurt: does it still eat?
    a.hold(player, a.item(FOOD[kind] ?? 'wheat', 64));
    for (let i = 0; i < 45; i++) (player.interactWithEntity(mount), await a.wait(2), attempt(() => mount.getComponent('minecraft:rideable').ejectRiders()), await a.wait(1));
    a.note('wheat eaten', 64 - (attempt(() => player.getComponent('minecraft:inventory').container.getItem(0)?.amount) ?? 0));
    save(a, `${kind}fed${a.serial}full`, ...whole);
    mount.applyDamage(8);
    await a.wait(20);
    a.note('hurt', [mount.getComponent('minecraft:health').currentValue]);
    a.hold(player, a.item(FOOD[kind] ?? 'wheat', 10));
    await a.wait(2);
    a.note('click', player.interactWithEntity(mount));
    await a.wait(3);
    a.note('hurt and fed', [mount.getComponent('minecraft:health').currentValue, 10 - (attempt(() => player.getComponent('minecraft:inventory').container.getItem(0)?.amount) ?? 0), rider(mount)]);
  },
});
const HORSE_FOOD = ['wheat', 'sugar', 'apple', 'carrot', 'golden_carrot', 'golden_apple', 'enchanted_golden_apple', 'hay_block', 'saddle'];

export const scenarios = {
  ...Object.fromEntries(KINDS.map((kind) => [`rides ${kind}`, rides(kind)])),
  ...Object.fromEntries(KINDS.map((kind) => [`fed ${kind}`, { repeat: 2, ...fed(kind, kind.includes('llama') ? ['wheat', 'hay_block'] : kind === 'zombie_horse' ? ['red_mushroom', 'saddle'] : HORSE_FOOD) }])),
};
